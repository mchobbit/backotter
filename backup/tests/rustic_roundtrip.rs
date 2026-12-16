//! BB2's round trip (docs/design/bko-backup.md, build steps): the driver
//! against a real rustic-bko, named by `BKO_BACKUP_TEST_RUSTIC` (the
//! bundle's, or bko-bin's `linux/rustic-bko`); without it each test says
//! so and passes.  A local repository: init, probe, the snapshot format
//! (`--as-path /`, `--add-file`, tags, excludes with T), dump, check,
//! tag (new IDs found by the first), forget by ID, key add, prune, a
//! partial backup (as a user who can't read a file), and open question
//! 19's way out of a damaged pack (the pack taken out, `repair index`,
//! the next backup uploads the blobs again).  Run step 14's read of the
//! packs a prune wrote (`check_packs`, rustic-bko 0.12.0+backotter.10):
//! a real prune that repacks, the packs it wrote read and only those, a
//! damaged one planted, and a named pack that isn't there.  Then probes
//! of rest-servers
//! played by a small HTTP server here: a login whose password must stay
//! out of every line, a 404, a 401, and no server.

#![allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "one round trip, step after step, as the run makes them"
)]

use bko_backup::rustic::{
    AddFile, Backup, Cache, Dumped, Glob, Probe, ReadData, Repo, Rustic, TagChange, UNCHECKED,
};
use bko_holt::testutil::TempDir;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const PW: &str = "correct horse battery";

/// The round trip's stop flag (bko-backup's signal handlers set one).
static STOP: AtomicBool = AtomicBool::new(false);

fn rustic_bko() -> Option<PathBuf> {
    let p = std::env::var_os("BKO_BACKUP_TEST_RUSTIC").map(PathBuf::from);
    if p.is_none() {
        eprintln!("BKO_BACKUP_TEST_RUSTIC is not set: no rustic-bko to run, nothing tested");
    }
    p
}

fn write(p: &Path, bytes: &[u8]) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, bytes).unwrap();
}

fn private(p: &Path, bytes: &[u8]) {
    write(p, bytes);
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn driver(exe: &Path, t: &Path, pw: &Path, repo: Repo) -> Rustic {
    let mut r = Rustic::new(exe, &t.join("run"), pw, repo, Cache::Dir(t.join("cache"))).unwrap();
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(t.join("rustic.log"))
        .unwrap();
    r.log_to(log);
    r
}

fn bytes(d: Dumped) -> Vec<u8> {
    match d {
        Dumped::Bytes(b) => b,
        Dumped::NotInTree => panic!("not in the snapshot"),
    }
}

/// The biggest file under DIR (a local repository's data pack).
fn biggest(dir: &Path) -> PathBuf {
    let mut best: Option<(u64, PathBuf)> = None;
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let m = e.metadata().unwrap();
            if m.is_dir() {
                todo.push(e.path());
            } else if best.as_ref().is_none_or(|(n, _)| m.len() > *n) {
                best = Some((m.len(), e.path()));
            }
        }
    }
    best.unwrap().1
}

#[test]
fn local_round_trip() {
    let Some(exe) = rustic_bko() else { return };
    let t = TempDir::new("bkob-bb2");
    let tp = t.path();
    let pw = tp.join("password");
    private(&pw, PW.as_bytes());
    // A ':' in the path, as a drive label may put one there.
    let repo = tp.join("store:2/repo");
    let r = driver(&exe, tp, &pw, Repo::local(&repo).unwrap());

    let version = r.gate().unwrap();
    eprintln!("rustic-bko: {version}");
    assert!(version.contains("+backotter."), "{version}");

    // Nothing there yet.
    assert_eq!(r.probe(), Probe::NoConfig);
    let config = r.init().unwrap();
    assert_eq!(r.probe(), Probe::Opens(config.clone()));
    assert_eq!(r.cat_config().unwrap(), config);
    let bad = tp.join("bad-password");
    private(&bad, b"wrong");
    let wrong = driver(&exe, tp, &bad, Repo::local(&repo).unwrap());
    assert_eq!(wrong.probe(), Probe::WrongPassword);
    assert_eq!(r.snapshots().unwrap(), []);

    // The tree T, backed up as /.
    let tree = tp.join("tree");
    write(&tree.join("etc/hostname"), b"otter\n");
    write(&tree.join("srv/big/blob"), &vec![7u8; 100_000]);
    write(&tree.join("home/u/.bashrc"), b"u's\n");
    write(&tree.join(".bko-backup-snap/1/x"), b"a snapshot's\n");
    write(&tree.join("odd [1]*/f"), b"odd\n");
    // A path that ends in a space, left out whole; its namesake kept.
    write(&tree.join("srv/a /f"), b"spaced\n");
    write(&tree.join("srv/a/f"), b"plain\n");
    write(&tree.join("var/cache/backotter/rustic/c"), b"cache\n");
    // Data that doesn't compress, so the biggest pack is a data pack.
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let noise: Vec<u8> = (0..3_000_000)
        .map(|_| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 56) as u8
        })
        .collect();
    write(&tree.join("var/lib/noise"), &noise);
    let sys = tp.join("ram/system.json");
    private(&sys, br#"{"format":"backotter-system","schema":1}"#);
    let hdr = tp.join("ram/d/nvme0n1p3.img");
    private(&hdr, &[0x4c; 16384]);
    let b = Backup {
        tree: tree.clone(),
        host: "otter".into(),
        tags: vec!["excluded:/srv/big".into()],
        globs: vec![
            Glob::Contents("/srv/big".into()),
            Glob::ContentsOfEach("/home".into()),
            Glob::Whole("/.bko-backup-snap".into()),
            Glob::Contents("/var/cache/backotter/rustic".into()),
            Glob::Whole("/srv/a ".into()),
        ],
        add_files: vec![
            AddFile {
                at: "/.bko-holt/system.json".into(),
                file: sys.clone(),
            },
            AddFile {
                at: "/.bko-holt/luks-headers/nvme0n1p3.img".into(),
                file: hdr.clone(),
            },
        ],
    };
    let saved = r.backup(&b).unwrap();
    assert!(!saved.partial, "{:?}", saved.warnings);
    let s1 = saved.snapshot.clone();
    assert_eq!(s1.paths, ["/"]);
    assert_eq!(s1.hostname, "otter");
    assert_eq!(s1.tags, [UNCHECKED, "excluded:/srv/big"]);
    assert_eq!(s1.error_count, 0);
    let listed = r.snapshots().unwrap();
    assert_eq!(listed, std::slice::from_ref(&s1));

    // What a read-back reads, byte for byte; what was left out.
    let id = &s1.id;
    assert_eq!(
        bytes(r.dump(id, "/.bko-holt/system.json", 1 << 20).unwrap()),
        std::fs::read(&sys).unwrap()
    );
    assert_eq!(
        bytes(
            r.dump(id, "/.bko-holt/luks-headers/nvme0n1p3.img", 1 << 20)
                .unwrap()
        ),
        std::fs::read(&hdr).unwrap()
    );
    assert_eq!(
        bytes(r.dump(id, "/etc/hostname", 1024).unwrap()),
        b"otter\n"
    );
    assert_eq!(bytes(r.dump(id, "/odd [1]*/f", 1024).unwrap()), b"odd\n");
    assert_eq!(bytes(r.dump(id, "/srv/a/f", 1024).unwrap()), b"plain\n");
    for gone in [
        "/srv/big/blob",
        "/home/u/.bashrc",
        "/.bko-backup-snap",
        "/var/cache/backotter/rustic/c",
        "/srv/a /f",
    ] {
        assert_eq!(
            r.dump(id, gone, 1 << 20).unwrap(),
            Dumped::NotInTree,
            "{gone}"
        );
    }
    // The folders themselves are kept (a directory dumps as a tar).
    for kept in ["/srv/big", "/home/u", "/var/cache/backotter/rustic"] {
        assert!(
            !bytes(r.dump(id, kept, 1 << 20).unwrap()).is_empty(),
            "{kept}"
        );
    }
    // Over its limit: refused, not cut short.
    assert!(
        r.dump(id, "/.bko-holt/luks-headers/nvme0n1p3.img", 100)
            .is_err()
    );

    let c = r.check(std::slice::from_ref(id), ReadData::All).unwrap();
    assert!(c.passed, "{:?}", c.findings);
    let c = r
        .check(std::slice::from_ref(id), ReadData::Subset { n: 2, m: 7 })
        .unwrap();
    assert!(c.passed, "{:?}", c.findings);

    // Tags: each change saves the snapshot anew, found by its first ID.
    let s2 = r
        .tag(id, &TagChange::Add(vec!["partial:2".into()]))
        .unwrap();
    assert_ne!(s2.id, s1.id);
    assert_eq!(s2.original.as_deref(), Some(s1.id.as_str()));
    let s3 = r
        .tag(&s2.id, &TagChange::Remove(vec![UNCHECKED.into()]))
        .unwrap();
    assert_eq!(s3.tags, ["excluded:/srv/big", "partial:2"]);
    assert_eq!(s3.first_id(), s1.id);
    assert_eq!(r.snapshots().unwrap().len(), 1);

    // A second backup, forgotten by its ID.
    let other = r.backup(&b).unwrap().snapshot;
    assert_eq!(r.snapshots().unwrap().len(), 2);
    r.forget(std::slice::from_ref(&other.id)).unwrap();
    assert_eq!(r.snapshots().unwrap(), std::slice::from_ref(&s3));
    r.prune().unwrap();

    // A second key: the recovery words' password opens the repository.
    let words = tp.join("run/recovery");
    private(
        &words,
        b"abandon ability able about above absent absorb abstract absurd abuse access accident",
    );
    r.key_add(&words).unwrap();
    let by_words = driver(&exe, tp, &words, Repo::local(&repo).unwrap());
    assert_eq!(by_words.cat_config().unwrap(), config);

    // The stop flag set (bko-backup is stopping): no call runs.
    let mut stopping = driver(&exe, tp, &pw, Repo::local(&repo).unwrap());
    stopping.stop_on(&STOP);
    STOP.store(true, Ordering::SeqCst);
    let f = stopping.backup(&b).unwrap_err();
    assert!(f.interrupted(), "{f}");
    assert_eq!(r.snapshots().unwrap(), std::slice::from_ref(&s3));

    // A file it can't read: saved, partial (as root everything reads).
    if bko_holt::sys::euid() != 0 {
        let locked = tree.join("etc/shadow");
        write(&locked, b"secret\n");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let p = r.backup(&b).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(p.partial);
        assert!(p.snapshot.error_count > 0);
        assert!(
            p.warnings.iter().any(|w| w.contains("etc/shadow")),
            "{:?}",
            p.warnings
        );
        assert!(p.snapshot.has_tag(UNCHECKED));
        r.forget(&[p.snapshot.id]).unwrap();
    }

    // Open question 19: a damaged pack.  The check names it; taken out of
    // the repository, `repair index` drops it from the index, a check
    // then finds the blobs missing, and the next backup uploads them
    // again.
    let pack = biggest(&repo.join("data"));
    let name = pack.file_name().unwrap().to_str().unwrap().to_string();
    let mut f = std::fs::OpenOptions::new().write(true).open(&pack).unwrap();
    std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(200)).unwrap();
    f.write_all(b"BKO-DAMAGE").unwrap();
    drop(f);
    let c = r.check(&[], ReadData::All).unwrap();
    assert!(!c.passed);
    assert!(
        c.findings.damaged().iter().any(|p| name.starts_with(p)),
        "{:?}",
        c.findings
    );
    let whole = r.list_packs().unwrap();
    assert!(whole.contains(&name), "{whole:?}");
    std::fs::rename(&pack, tp.join("damaged-pack")).unwrap();
    r.repair_index().unwrap();
    let c = r.check(&[], ReadData::None).unwrap();
    assert!(!c.passed);
    assert!(c.findings.missing_blobs > 0, "{:?}", c.findings);
    let again = r.backup(&b).unwrap();
    eprintln!(
        "the backup after a pack was taken out: partial {} (warnings: {:?})",
        again.partial, again.warnings
    );
    let c = r.check(&[], ReadData::All).unwrap();
    assert!(c.passed, "{:?}", c.findings);

    // The log has every call, and never the password.
    let log = std::fs::read_to_string(tp.join("rustic.log")).unwrap();
    assert!(log.contains(" -P "), "{log}");
    assert!(log.contains("rustic-bko exited 0"));
    assert!(!log.contains(PW));
    assert!(!log.contains("abandon ability"));
    assert!(!log.contains(&format!("-r {}", repo.display())));
}

fn b64(s: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in s.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= c.len() {
                out.push(char::from(A[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A rest-server, read only, for REPO under `/m/`; every request needs
/// AUTH (`user:password`) when given; `/gone/...` answers 404 and
/// `/locked/...` 401.
fn rest_server(repo: PathBuf, auth: Option<String>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let want = auth.map(|a| format!("Basic {}", b64(a.as_bytes())));
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let _ = serve(s, &repo, want.as_deref());
        }
    });
    port
}

fn serve(s: TcpStream, repo: &Path, want: Option<&str>) -> std::io::Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (mut auth, mut range) = (None, None);
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.trim().split_once(": ") {
            match k.to_ascii_lowercase().as_str() {
                "authorization" => auth = Some(v.to_string()),
                "range" => range = Some(v.to_string()),
                _ => {}
            }
        }
    }
    let mut w = s;
    let mut reply = |code: &str, body: &[u8]| -> std::io::Result<()> {
        write!(
            w,
            "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )?;
        if method != "HEAD" {
            w.write_all(body)?;
        }
        w.flush()
    };
    if path.starts_with("/locked/") || want.is_some_and(|x| auth.as_deref() != Some(x)) {
        return reply("401 Unauthorized", b"");
    }
    let Some(rel) = path.strip_prefix("/m/") else {
        return reply("404 Not Found", b"");
    };
    let p = repo.join(rel.trim_end_matches('/'));
    if rel.ends_with('/') {
        // A type's listing, rest-server's v2 (data/'s subfolders flat).
        let mut items = Vec::new();
        let mut todo = vec![p];
        while let Some(d) = todo.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let m = e.metadata()?;
                if m.is_dir() {
                    todo.push(e.path());
                } else {
                    items.push(format!(
                        r#"{{"name":"{}","size":{}}}"#,
                        e.file_name().to_string_lossy(),
                        m.len()
                    ));
                }
            }
        }
        return reply("200 OK", format!("[{}]", items.join(",")).as_bytes());
    }
    let mut file = p;
    if !file.exists() {
        // data/ID is data/XX/ID on disk.
        if let Some(id) = rel.strip_prefix("data/") {
            file = repo.join("data").join(&id[..2.min(id.len())]).join(id);
        }
    }
    let Ok(mut f) = std::fs::File::open(&file) else {
        return reply("404 Not Found", b"");
    };
    let mut body = Vec::new();
    f.read_to_end(&mut body)?;
    if let Some((a, b)) = range
        .as_deref()
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.split_once('-'))
    {
        let a: usize = a.parse().unwrap_or(0);
        let b: usize = b.parse().unwrap_or(body.len().saturating_sub(1));
        let part = body
            .get(a..=b.min(body.len().saturating_sub(1)))
            .unwrap_or(&[])
            .to_vec();
        return reply("206 Partial Content", &part);
    }
    reply("200 OK", &body)
}

#[test]
fn rest_probes() {
    let Some(exe) = rustic_bko() else { return };
    let t = TempDir::new("bkob-bb2-rest");
    let tp = t.path();
    let pw = tp.join("password");
    private(&pw, PW.as_bytes());
    let repo = tp.join("repo");
    let local = driver(&exe, tp, &pw, Repo::local(&repo).unwrap());
    let config = local.init().unwrap();

    // A login whose password needs percent-encoding, from its 0600 file.
    let login_pw = "p@ss/w:rd%";
    let port = rest_server(repo.clone(), Some(format!("bko:{login_pw}")));
    let state = tp.join("state");
    bko_backup::state::write_file(
        &state,
        "rest-url",
        format!(
            "rest:http://bko:{}@127.0.0.1:{port}/m\n",
            bko_backup::rustic::redact::percent_encode(login_pw.as_bytes())
        )
        .as_bytes(),
    )
    .unwrap();
    let r = driver(
        &exe,
        tp,
        &pw,
        Repo::rest_login(&state.join("rest-url")).unwrap(),
    );
    assert_eq!(r.probe(), Probe::Opens(config.clone()));

    // Without the login's password (the URL's user only): the server
    // refuses, which rustic-bko's REST backend takes for "no config".
    let nopw = driver(
        &exe,
        tp,
        &pw,
        Repo::rest(&format!("rest:http://bko@127.0.0.1:{port}/m")).unwrap(),
    );
    assert_eq!(nopw.probe(), Probe::NoConfig);
    let open = rest_server(repo.clone(), None);
    for (path, want) in [("gone/x", Probe::NoConfig), ("locked/x", Probe::NoConfig)] {
        let d = driver(
            &exe,
            tp,
            &pw,
            Repo::rest(&format!("rest:http://127.0.0.1:{open}/{path}")).unwrap(),
        );
        assert_eq!(d.probe(), want, "{path}");
    }
    // No server at all (a port just closed): unreachable, after
    // rustic-bko's backoff (about 31 s).
    let closed = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let d = driver(
        &exe,
        tp,
        &pw,
        Repo::rest(&format!("rest:http://127.0.0.1:{closed}/m")).unwrap(),
    );
    match d.probe() {
        Probe::Unreachable(why) => assert!(why.contains("127.0.0.1"), "{why}"),
        other => panic!("{other:?}"),
    }

    // The login's password, raw or encoded, is in no line of the log.
    let log = std::fs::read_to_string(tp.join("rustic.log")).unwrap();
    assert!(log.contains("cat config"));
    assert!(!log.contains(login_pw), "{log}");
    assert!(!log.contains("p%40ss"), "{log}");
}

/// LEN bytes no other SEED repeats (an LCG): data that doesn't compress.
fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..len)
        .map(|_| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 56) as u8
        })
        .collect()
}

/// Writes IDS, one a line, to FILE (as the run records them in
/// state).
fn pack_list(file: &Path, ids: &[String]) {
    let mut text = ids.join("\n");
    text.push('\n');
    private(file, text.as_bytes());
}

/// Flips bytes in the middle of the pack file at P.
fn damage(p: &Path) -> Vec<u8> {
    let good = std::fs::read(p).unwrap();
    let mut bad = good.clone();
    let mid = bad.len() / 2;
    for b in &mut bad[mid..mid + 16] {
        *b ^= 0x55;
    }
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(p, bad).unwrap();
    good
}

fn pack_file(repo: &Path, id: &str) -> PathBuf {
    repo.join("data").join(&id[..2]).join(id)
}

/// Run step 14: list packs before the prune and after it, read the packs
/// it wrote (and no other) with `check_packs`.  rustic-bko's own prune
/// defaults, as the run gives it.
#[test]
fn prune_then_read_its_packs() {
    use bko_backup::rustic::PackTrouble;
    use bko_backup::rustic::parse::added_packs;
    let Some(exe) = rustic_bko() else { return };
    let t = TempDir::new("bkob-bb-packs");
    let tp = t.path();
    let pw = tp.join("password");
    private(&pw, PW.as_bytes());
    let repo = tp.join("repo");
    let r = driver(&exe, tp, &pw, Repo::local(&repo).unwrap());
    r.init().unwrap();

    // A big base every snapshot keeps; S1 adds f (forgotten later) and g;
    // S2 drops f, keeps g, adds h.  After S1 goes, the pack holding f and
    // g is mostly unused: the prune repacks g's blob into a pack of its
    // own writing.
    let tree = tp.join("tree");
    write(&tree.join("base"), &noise(1, 30_000_000));
    let b = Backup {
        tree: tree.clone(),
        host: "otter".into(),
        tags: vec![],
        globs: vec![],
        add_files: vec![],
    };
    let s0 = r.backup(&b).unwrap().snapshot;
    write(&tree.join("f"), &noise(2, 2_500_000));
    write(&tree.join("g"), &noise(3, 300_000));
    let s1 = r.backup(&b).unwrap().snapshot;
    std::fs::remove_file(tree.join("f")).unwrap();
    write(&tree.join("h"), &noise(4, 300_000));
    let s2 = r.backup(&b).unwrap().snapshot;

    let before = r.list_packs().unwrap();
    r.forget(std::slice::from_ref(&s1.id)).unwrap();
    r.prune().unwrap();
    let after = r.list_packs().unwrap();
    let new = added_packs(&before, &after);
    eprintln!(
        "packs: {} before the prune, {} after, {} it wrote",
        before.len(),
        after.len(),
        new.len()
    );
    assert!(
        !new.is_empty(),
        "the prune repacked nothing: {before:?} {after:?}"
    );
    let ids: Vec<_> = r.snapshots().unwrap().into_iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&s0.id) && ids.contains(&s2.id));

    // Clean: the packs it wrote pass.  Only the run's snapshot's trees
    // are checked (a kept `bko-damaged` one's would fail every read).
    let trees = vec![s2.id.clone()];
    let list = tp.join("state/read-packs");
    pack_list(&list, &new);
    let c = r.check_packs(&trees, &list).unwrap();
    assert!(c.passed, "{:?}", c.findings);

    // Only those are read: the base's pack (there before the prune and
    // after it) damaged, they still pass; the whole read fails.
    let kept = after
        .iter()
        .filter(|p| before.contains(p))
        .max_by_key(|p| std::fs::metadata(pack_file(&repo, p)).unwrap().len())
        .unwrap()
        .clone();
    let good = damage(&pack_file(&repo, &kept));
    let c = r.check_packs(&trees, &list).unwrap();
    assert!(c.passed, "the kept pack was read: {:?}", c.findings);
    let c = r.check(&[], ReadData::All).unwrap();
    assert!(!c.passed);
    assert!(c.findings.damaged().iter().any(|p| kept.starts_with(p)));
    std::fs::write(pack_file(&repo, &kept), good).unwrap();

    // Each pack the prune wrote, damaged in turn, fails, and is named.
    for id in &new {
        let good = damage(&pack_file(&repo, id));
        let c = r.check_packs(&trees, &list).unwrap();
        assert!(!c.passed, "{id}");
        assert!(
            c.findings.damaged().iter().any(|p| id.starts_with(p)),
            "{id}: {:?}",
            c.findings
        );
        std::fs::write(pack_file(&repo, id), good).unwrap();
    }
    assert!(r.check_packs(&trees, &list).unwrap().passed);

    // A named pack the index hasn't fails by its whole ID, as
    // `NotIndexed` (a stale list: a whole read owed), not damage; one the
    // index has and the repository lost fails as damage.
    let ghost = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string();
    let mut with_ghost = new.clone();
    with_ghost.push(ghost.clone());
    pack_list(&list, &with_ghost);
    let c = r.check_packs(&trees, &list).unwrap();
    assert!(!c.passed);
    assert!(
        c.findings
            .packs
            .iter()
            .any(|p| p.id == ghost && p.kind == PackTrouble::NotIndexed),
        "{:?}",
        c.findings
    );
    assert_eq!(c.findings.not_indexed(), [ghost.as_str()]);
    assert!(c.findings.damaged().is_empty(), "{:?}", c.findings);
    // The packs there before the prune: one it repacked is only marked
    // for deletion (still listed, no longer indexed), so a state older
    // than the prune naming it is stale, never damage.
    pack_list(&list, &before);
    let c = r.check_packs(&trees, &list).unwrap();
    assert!(c.findings.damaged().is_empty(), "{:?}", c.findings);
    assert!(
        c.findings
            .not_indexed()
            .iter()
            .all(|p| before.iter().any(|b| b == p))
    );
    if before.iter().all(|p| after.contains(p)) {
        assert!(!c.passed);
        assert!(!c.findings.not_indexed().is_empty(), "{:?}", c.findings);
    }
    pack_list(&list, &new);
    let lost = pack_file(&repo, &new[0]);
    std::fs::rename(&lost, tp.join("lost-pack")).unwrap();
    let c = r.check_packs(&trees, &list).unwrap();
    assert!(!c.passed);
    assert!(
        c.findings.damaged().contains(&new[0].as_str()),
        "{:?}",
        c.findings
    );
    std::fs::rename(tp.join("lost-pack"), &lost).unwrap();

    // A list naming nothing, or a word that isn't a whole ID: refused,
    // not passed.
    private(&list, b"\n");
    assert!(r.check_packs(&trees, &list).is_err());
    private(&list, &new[0].as_bytes()[..8]);
    assert!(r.check_packs(&trees, &list).is_err());
    assert!(r.check_packs(&trees, Path::new("read-packs")).is_err());
    pack_list(&list, &new);
    assert!(r.check_packs(&[], &list).is_err());

    // The repository restores as it was: every snapshot reads in full.
    let c = r.check(&[], ReadData::All).unwrap();
    assert!(c.passed, "{:?}", c.findings);
    assert_eq!(
        bytes(r.dump(&s2.id, "/g", 1 << 20).unwrap()),
        noise(3, 300_000)
    );
}
