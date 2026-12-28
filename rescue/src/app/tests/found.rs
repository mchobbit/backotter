//! Backups found on this computer's disks (scan.rs; docs/design/backup-store.md;
//! rescue-screens.md, "Type a location"): one dialog with a row per disk
//! (the first chosen) and the field, the password tried on each machine
//! there, Which machine? when it opens more than one, a typed address
//! instead, a typed machine folder taken as its repo/, and an old stick's
//! folder read read-only as bko-stick-restore reads it.

use super::*;

const ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";
const OLD_ID: &str = "root-6c1f0a2e-77b4-4e0b-9d55-1f2e3a4b5c6d";
const S1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const S2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const S3: &str = "3333333333333333333333333333333333333333333333333333333333333333";

/// An old stick's folder on disk, shaped as the Gigastone's
/// (`backups/machines/root-UUID/` with `layouts/` and `layout.json`): its
/// directory, the layouts' paths.
struct OldFolder {
    dir: PathBuf,
}

impl Drop for OldFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl OldFolder {
    fn new(n: &str) -> OldFolder {
        let dir = std::env::temp_dir().join(format!("bko-rescue-old-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let m = dir.join("backups/machines").join(OLD_ID);
        fs::create_dir_all(m.join("layouts")).unwrap();
        fs::create_dir_all(m.join("repo")).unwrap();
        fs::write(dir.join("backotter-backup.json"), "{}").unwrap();
        fs::write(m.join("repo/config"), "x").unwrap();
        fs::write(m.join("layouts/20261120-005900.json"), r#"{"saved":"A","storage":{"luks_headers":[]}}"#).unwrap();
        fs::write(m.join("layouts/20261121-005900.json"), r#"{"saved":"B","storage":{"luks_headers":[]}}"#).unwrap();
        fs::write(m.join("layout.json"), r#"{"saved":"C"}"#).unwrap();
        fs::write(m.join("README.txt"), format!("Machine:     thinkpad, Void Linux\nChecked snapshot: {S2}\n")).unwrap();
        OldFolder { dir }
    }

    fn machine(&self) -> PathBuf {
        self.dir.join("backups/machines").join(OLD_ID)
    }

    /// Every file under it: its path, bytes and mtime.
    fn files(&self) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
        fn walk(d: &Path, out: &mut Vec<(PathBuf, Vec<u8>, std::time::SystemTime)>) {
            let mut es: Vec<_> = fs::read_dir(d).unwrap().map(|e| e.unwrap().path()).collect();
            es.sort();
            for p in es {
                let m = fs::symlink_metadata(&p).unwrap();
                if m.is_dir() {
                    walk(&p, out);
                } else {
                    out.push((p.clone(), fs::read(&p).unwrap(), m.modified().unwrap()));
                }
            }
        }
        let mut v = Vec::new();
        walk(&self.dir, &mut v);
        v
    }

    /// Its machine as bko-store scan lists it.
    fn json(&self) -> String {
        let m = self.machine();
        let m = m.display();
        format!(
            r#"{{"id":"{OLD_ID}","layout":"old-stick","repo":"{m}/repo","hostname":"thinkpad","os":"Void Linux","finished":true,"backups":3,"checked":null,"newest":"2026-11-22T01:00:00Z",
"checked_snapshot":"{S2}","layout_json":"{m}/layout.json","layouts":[{{"stamp":"20261120-005900","path":"{m}/layouts/20261120-005900.json"}},{{"stamp":"20261121-005900","path":"{m}/layouts/20261121-005900.json"}}]}}"#
        )
    }
}

/// An old stick's snapshots: of /mnt/bko-src, with the stick's own
/// hostname, the newest not checked by README.txt.
fn old_snapshots() -> Vec<u8> {
    let one = |id: &str, t: &str| format!(r#"{{"time":"{t}","tree":"ee","paths":["/mnt/bko-src"],"hostname":"bko-stick","tags":[],"summary":{{"total_bytes_processed":61000000000}},"id":"{id}"}}"#);
    format!("[{},{},{}]", one(S1, "2026-11-20T01:00:00Z"), one(S2, "2026-11-21T01:00:00Z"), one(S3, "2026-11-22T01:00:00Z")).into_bytes()
}

/// Two stores: lovelace and babbage on a WD disk, and OLD (an old
/// stick's folder) on a Gigastone, when given.
fn scan_doc(old: Option<&OldFolder>) -> String {
    let wd = format!(
        r#"{{"device":"/dev/sdb4","fstype":"btrfs","label":"BKOBACKUP","top":"/run/bko-store/sdb4","mounted_here":true,
"disk":{{"name":"/dev/sdb","model":"WD Elements 25A3","serial":"WX12","size_bytes":4000787030016,"tran":"usb"}},
"machines":[{{"id":"{ID}","layout":"store","repo":"/run/bko-store/sdb4/backotter/machines/{ID}/repo","hostname":"lovelace","os":"Debian GNU/Linux 13 (trixie)","finished":true,"backups":2,"checked":1,"newest":"2026-11-22T01:00:00Z","newest_checked":"2026-11-21T01:00:00Z"}},
{{"id":"babbage-1","layout":"store","repo":"/run/bko-store/sdb4/backotter/machines/babbage-1/repo","hostname":"babbage","os":"Fedora 45","finished":true,"backups":2,"checked":2,"newest":null}}]}}"#
    );
    let gs = old.map(|o| {
        format!(
            r#",{{"device":"/dev/sdc4","fstype":"btrfs","label":"BKOBACKUP","top":"{}","mounted_here":true,
"disk":{{"name":"/dev/sdc","model":"Gigastone","serial":"GS1","size_bytes":512110190592,"tran":"usb"}},"machines":[{}]}}"#,
            o.dir.display(),
            o.json()
        )
    });
    format!(r#"{{"format":"bko-store-scan","schema":1,"stores":[{wd}{}],"skipped":[]}}"#, gs.unwrap_or_default())
}

/// The fake system, with bko-store on PATH answering its DOC, and
/// rustic-bko answering a repository whose path holds a key of REPOS as
/// its value says: None, a wrong password; Some, that `snapshots --json`
/// (anything else as the fixture's); `REPO_ERROR` or `TIMED_OUT`, every
/// call failing so.
/// Each scan takes the next of the DOCs, the last one again once they
/// are used up (a drive plugged in between two looks).  One that starts
/// "exit 1: " is a scan that failed, the rest its words; "timeout" is one
/// stopped at its time limit.
///
/// The last says that it is the FreeBSD stick, which has no bko-store.
struct Scanning(Fake, VecDeque<String>, Vec<(String, Option<Vec<u8>>)>, bool);

/// A repository rustic-bko can't read: exit 1, words that are no
/// other code's (repo_error).
const REPO_ERROR: &[u8] = b"!repo_error";
/// A repository whose every call runs out of time (repo_unreachable).
const TIMED_OUT: &[u8] = b"!timed_out";

impl Sys for Scanning {
    fn start(&mut self, c: Cmd) -> Box<dyn sys::Job> {
        // bko-store's calls, and the FreeBSD stick's `bko-holt store` ones.
        let holt = self.3 && c.prog.ends_with("bko-holt") && c.args.first().is_some_and(|a| a == "store");
        if holt || c.prog.ends_with(scan::PROGRAM) {
            self.0.seen.borrow_mut().ran.push((c.line(), c.env.clone(), None));
            let next = c.args.get(usize::from(holt)).is_some_and(|a| a == "scan") && self.1.len() > 1;
            let doc = if next { self.1.pop_front() } else { self.1.front().cloned() }.unwrap_or_default();
            return Box::new(Ready(match doc.strip_prefix("exit 1: ") {
                Some(e) if c.line().contains(" scan ") => Output { code: Some(1), stderr: e.as_bytes().to_vec(), ..Output::default() },
                _ if doc == "timeout" => Output { timed_out: true, stderr: b"noise".to_vec(), ..Output::default() },
                _ => ok(doc.into_bytes()),
            }));
        }
        if c.prog.ends_with("rustic-bko") {
            let line = c.line();
            for (k, a) in &self.2 {
                if !line.contains(k.as_str()) {
                    continue;
                }
                match a {
                    None => {
                        self.0.seen.borrow_mut().ran.push((line.clone(), c.env.clone(), None));
                        return Box::new(Ready(Output { code: Some(1), stderr: fixture("rustic/shared/09-wrong-config/stderr"), ..Output::default() }));
                    }
                    Some(b) if b == REPO_ERROR => {
                        self.0.seen.borrow_mut().ran.push((line.clone(), c.env.clone(), None));
                        return Box::new(Ready(Output { code: Some(1), stderr: b"error: the pack index is damaged".to_vec(), ..Output::default() }));
                    }
                    Some(b) if b == TIMED_OUT => {
                        self.0.seen.borrow_mut().ran.push((line.clone(), c.env.clone(), None));
                        return Box::new(Ready(Output { code: None, timed_out: true, ..Output::default() }));
                    }
                    Some(b) if line.ends_with("snapshots --json") => {
                        self.0.seen.borrow_mut().ran.push((line.clone(), c.env.clone(), None));
                        return Box::new(Ready(ok(b.clone())));
                    }
                    Some(_) => {}
                }
            }
        }
        self.0.start(c)
    }
    fn shell(&mut self) {
        self.0.shell()
    }
    fn now(&self) -> i64 {
        self.0.now()
    }
    fn read(&self, p: &Path, m: usize) -> Option<Vec<u8>> {
        self.0.read(p, m)
    }
    fn which(&self, n: &str) -> Option<PathBuf> {
        if n == scan::PROGRAM {
            if self.3 {
                return None;
            }
            return Some(PathBuf::from("/fake/bin").join(n));
        }
        self.0.which(n)
    }
    fn ports(&self) -> Option<Vec<sys::Port>> {
        self.0.ports()
    }
    fn reachable(&mut self, h: &str, p: u16, ms: u64) -> bool {
        self.0.reachable(h, p, ms)
    }
    fn run_base(&self) -> PathBuf {
        self.0.run_base()
    }
    fn pending_base(&self) -> PathBuf {
        self.0.pending_base()
    }
    fn sleep_ms(&mut self, _: u64) {}
    fn start_load(&mut self, c: Cmd, how: sys::How, e: &Path, s: &Path) -> Result<Box<dyn sys::Running>, sys::NotStarted> {
        self.0.start_load(c, how, e, s)
    }
    fn attach(&mut self, pid: Option<u32>, e: &Path, s: &Path, u: Option<&str>) -> Result<Box<dyn sys::Running>, String> {
        self.0.attach(pid, e, s, u)
    }
    fn alive(&self, p: u32) -> bool {
        self.0.alive(p)
    }
    fn proc_start(&self, p: u32) -> Option<String> {
        self.0.proc_start(p)
    }
    fn exists(&self, p: &Path) -> bool {
        self.0.exists(p)
    }
    fn read_tail(&self, p: &Path, m: usize) -> Option<Vec<u8>> {
        self.0.read_tail(p, m)
    }
    fn room(&self, d: &Path) -> Option<(u64, u64)> {
        self.0.room(d)
    }
    fn real_path(&self, p: &Path) -> Option<PathBuf> {
        self.0.real_path(p)
    }
}

/// A stick with no settings (Type a location by itself), its scan
/// answering DOC, rustic-bko the `shared` fixture (lovelace and babbage)
/// but where REPOS says.
fn scanning(doc: String, repos: Vec<(String, Option<Vec<u8>>)>) -> T {
    scanning_with("stick-missing", "shared", None, vec![doc], repos)
}

/// The same with bko-holt's scenario HOLT (its stick document STICK when
/// given), rustic-bko's fixture RUSTIC, and the scans' DOCS in turn.
fn scanning_with(holt: &str, rustic: &str, stick: Option<String>, docs: Vec<String>, repos: Vec<(String, Option<Vec<u8>>)>) -> T {
    scanning_on(LINUX, holt, rustic, stick, docs, repos)
}

fn scanning_on(wh: Where, holt: &str, rustic: &str, stick: Option<String>, docs: Vec<String>, repos: Vec<(String, Option<Vec<u8>>)>) -> T {
    let t = tt(holt, rustic);
    let base = t.base.0.clone();
    let fake = Fake {
        base: base.clone(),
        holt: holt.into(),
        version: None,
        no_fit: false,
        stick,
        rustic: rustic.into(),
        config: None,
        seen: t.seen.clone(),
        tools: vec!["bko-holt", "rustic-bko", "ckbcomp", "loadkeys"],
        disks: "app-lovelace".into(),
        in_turn: false,
        copy: None,
        luks: None,
        snaplayout: None,
        snapshots: None,
        tokens: None,
        keys: None,
    };
    let app = App::new(Box::new(Scanning(fake, docs.into(), repos, wh.os == Os::FreeBsd)), Session::new(&base).unwrap(), Opts { holt: None, rustic: "rustic-bko".into(), dry_run: false }, wh);
    T { app, seen: t.seen, base: t.base }
}

/// lovelace's own backups, babbage's password another.
fn lovelace_only() -> Vec<(String, Option<Vec<u8>>)> {
    vec![(format!("machines/{ID}/repo"), Some(fixture("rustic/lovelace/02-snapshots/stdout"))), ("machines/babbage-1/repo".into(), None)]
}

#[test]
fn a_disk_found_is_one_row_chosen_and_the_password_finds_its_machine() {
    let mut t = scanning(scan_doc(None), lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [s::LOCATION_TITLE, s::PASSWORD_TITLE, "Which backup?"], "one dialog, the password, no Which machine?");
    let found = ui.text(s::LOCATION_TITLE, 0);
    let flat = ui.flat(s::LOCATION_TITLE, 0);
    assert!(flat.contains("its BACKOTTER partition, which holds its settings, is missing."), "{found}");
    assert!(found.contains("(*) WD Elements 25A3, 4.00 TB: backups of lovelace and babbage"), "a row per disk, the first chosen: {found}");
    assert!(flat.contains("Or type the address of your backup, as written on the sheet from when the backups were set up:"), "{found}");
    assert!(found.contains("For example:  sftp://nas.local/backotter/lovelace"), "{found}");
    assert!(!found.contains("< Back >"), "the first screen: no Back");
    let pw = ui.flat(s::PASSWORD_TITLE, 0);
    assert!(pw.contains("The backups on WD Elements 25A3, 4.00 TB are kept in this folder: /run/bko-store/sdb4"), "{pw}");
    let r = ran(&t);
    assert!(r.iter().any(|l| l.ends_with("bko-store scan --json")), "{r:?}");
    for m in [ID, "babbage-1"] {
        let repo = format!("/run/bko-store/sdb4/backotter/machines/{m}/repo");
        assert!(r.iter().any(|l| l.contains("rustic-bko") && l.contains(&repo) && l.ends_with("cat config")), "the password tried on {m}: {r:?}");
    }
    assert!(!r.iter().any(|l| l.contains("babbage-1/repo") && l.ends_with("snapshots --json")), "{r:?}");
    let loc = t.app.target().unwrap();
    assert_eq!(loc.place.url, format!("/run/bko-store/sdb4/backotter/machines/{ID}/repo"));
    assert_eq!(t.app.host.as_deref(), Some("lovelace"));
    let snap = ui.text("Which backup?", 0);
    assert!(snap.contains("lovelace's backups, newest first:"), "{snap}");
    ui.golden(s::LOCATION_TITLE, 0, "found");
}

/// babbage's backups alone, from the `shared` fixture.
fn babbage_snapshots() -> Vec<u8> {
    let v = crate::json::parse(&String::from_utf8(fixture("rustic/shared/02-snapshots/stdout")).unwrap()).unwrap();
    let only: Vec<crate::json::Value> = v.as_array().unwrap().iter().filter(|x| x.get_str("hostname") == Some("babbage")).cloned().collect();
    crate::json::Value::Arr(only).compact().into_bytes()
}

#[test]
fn a_password_that_opens_two_machines_asks_which() {
    let mut t = scanning(scan_doc(None), vec![(format!("machines/{ID}/repo"), Some(fixture("rustic/lovelace/02-snapshots/stdout"))), ("machines/babbage-1/repo".into(), Some(babbage_snapshots()))]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, P, P, Pick(1), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [s::LOCATION_TITLE, s::PASSWORD_TITLE, s::WHICH_TITLE, "Which backup?"]);
    let w = ui.text(s::WHICH_TITLE, 0);
    assert!(w.contains("The password opens the backups of 2 machines on this disk."), "{w}");
    assert!(w.contains("lovelace ") && w.contains("babbage "), "{w}");
    assert_eq!(t.app.target().unwrap().place.url, "/run/bko-store/sdb4/backotter/machines/babbage-1/repo");
    assert_eq!(t.app.host.as_deref(), Some("babbage"));
    ui.golden(s::WHICH_TITLE, 0, "found-which");
}

/// Audit 2026-12-23 F13: the password opens lovelace's backups, and
/// babbage's can't be read (repo_error).  Which machine? comes all the
/// same, lovelace to choose, babbage named with why, never chosen.
#[test]
fn one_opened_and_one_failed_names_the_failed_one() {
    let mut t = scanning(scan_doc(None), vec![(format!("machines/{ID}/repo"), Some(fixture("rustic/lovelace/02-snapshots/stdout"))), ("machines/babbage-1/repo".into(), Some(REPO_ERROR.to_vec()))]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, P, Pick(1), Pick(0), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [s::LOCATION_TITLE, s::PASSWORD_TITLE, s::WHICH_TITLE, s::WHICH_TITLE, "Which backup?"], "never straight to lovelace's backups");
    let w = ui.text(s::WHICH_TITLE, 0);
    let flat = ui.flat(s::WHICH_TITLE, 0);
    assert!(flat.contains("The password opens the backups of 1 machine on this disk.  Also here, babbage's backups couldn't be read"), "{flat}");
    assert!(w.contains("( ) lovelace   14 backups") && w.contains("( ) babbage    couldn't be read (repo_error)"), "{w}");
    assert!(flat.contains("babbage: rustic-bko couldn't read them (repo_error)."), "its why, under the list: {flat}");
    // babbage's row is never taken: Which machine? again.
    assert_eq!(t.app.store_machine, Some(0));
    assert_eq!(t.app.target().unwrap().place.url, format!("/run/bko-store/sdb4/backotter/machines/{ID}/repo"));
    assert_eq!(t.app.host.as_deref(), Some("lovelace"));
    ui.golden(s::WHICH_TITLE, 0, "found-which-failed");
}

/// Audit 2026-12-23 F13: a timeout and an address that can't be used are
/// named too, each with its own why.
#[test]
fn a_timeout_and_an_unusable_address_are_named_too() {
    let doc = scan_doc(None).replace(r#""repo":"/run/bko-store/sdb4/backotter/machines/babbage-1/repo""#, r#""repo":"/run/bko-store/sdb4/backotter/machines/babbage 1/repo""#);
    assert!(doc.contains("babbage 1/repo"));
    let mut t = scanning(doc, vec![(format!("machines/{ID}/repo"), Some(TIMED_OUT.to_vec()))]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    // None opened: the first failure's help, as before.
    assert_eq!(ui.titles().last().map(String::as_str), Some("Problem: the backups can't be reached"), "{:?}", ui.titles());
    let why: Vec<(usize, &str, &str)> = t.app.store_failed.clone();
    assert_eq!(why, [(0, "timeout", s::STORE_TIMED_OUT), (1, "place", s::STORE_PLACE)]);
    // lovelace's opens beside babbage's address: Which machine? names it.
    let doc = scan_doc(None).replace(r#""repo":"/run/bko-store/sdb4/backotter/machines/babbage-1/repo""#, r#""repo":"/run/bko-store/sdb4/backotter/machines/babbage 1/repo""#);
    let mut t = scanning(doc, lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles().last().map(String::as_str), Some(s::WHICH_TITLE), "{:?}", ui.titles());
    assert!(ui.text(s::WHICH_TITLE, 0).contains("( ) babbage    couldn't be read (place)"), "{}", ui.text(s::WHICH_TITLE, 0));
    assert!(ui.flat(s::WHICH_TITLE, 0).contains("babbage: their address on this disk can't be used (place)."), "{}", ui.flat(s::WHICH_TITLE, 0));
}

/// The store's two machines, at addresses that can't be used where
/// UNUSABLE says (lovelace's, babbage's).
fn unusable(lovelace: bool, babbage: bool) -> String {
    let mut doc = scan_doc(None);
    if lovelace {
        doc = doc.replace(&format!("machines/{ID}/repo\""), &format!("machines/{ID} x/repo\""));
        assert!(doc.contains(" x/repo"));
    }
    if babbage {
        doc = doc.replace("machines/babbage-1/repo\"", "machines/babbage 1/repo\"");
        assert!(doc.contains("babbage 1/repo"));
    }
    doc
}

/// Audit 2026-12-23 F13, review: no machine's address can be used, so the
/// password was tried on none: no try counted, the password kept, and
/// Which machine? names each (none to choose), never a wrong password.
#[test]
fn no_address_that_can_be_used_is_no_wrong_password() {
    let mut t = scanning(unusable(true, true), vec![]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), Pick(0), Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [s::LOCATION_TITLE, s::PASSWORD_TITLE, s::WHICH_TITLE, s::WHICH_TITLE, s::PASSWORD_TITLE], "{:?}", ui.titles());
    assert!(ran(&t).iter().all(|l| !l.contains("rustic-bko")), "tried on none: {:?}", ran(&t));
    assert_eq!(t.app.tries, 0);
    let which = ui.flat(s::WHICH_TITLE, 0);
    assert!(which.contains(&s::which_store_none_text(false, &["lovelace", "babbage"])), "{which}");
    assert!(which.contains("lovelace: their address on this disk can't be used (place).") && which.contains("babbage: their address"), "{which}");
    // OK on a row that can't be chosen: why, and Which machine? again.
    assert_eq!(t.app.store_failed.len(), 2);
    let again = ui.flat(s::PASSWORD_TITLE, 1);
    assert!(again.contains(s::PASSWORD_KEPT) && !again.contains("Tries so far"), "the password kept, no try: {again}");
}

/// One machine says the password isn't theirs, the other's address can't
/// be used: a try counted (the password wiped), and Which machine? names
/// the other.
#[test]
fn a_wrong_password_beside_an_unusable_address_names_it() {
    let mut t = scanning(unusable(false, true), vec![(format!("machines/{ID}/repo"), None)]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [s::LOCATION_TITLE, s::PASSWORD_TITLE, s::WHICH_TITLE, s::PASSWORD_TITLE], "{:?}", ui.titles());
    assert_eq!(t.app.tries, 1);
    let which = ui.flat(s::WHICH_TITLE, 0);
    assert!(which.contains(&s::which_store_none_text(true, &["babbage"])), "{which}");
    assert!(ui.text(s::WHICH_TITLE, 0).contains("( ) babbage   couldn't be read (place)"), "{}", ui.text(s::WHICH_TITLE, 0));
    assert!(ui.flat(s::PASSWORD_TITLE, 1).contains("Tries so far: 1"), "{}", ui.flat(s::PASSWORD_TITLE, 1));
}

/// Audit 2026-12-23 F13, review: one column for the names of those opened
/// and those that couldn't be read, however long.
#[test]
fn which_machine_lines_up_a_longer_failed_name() {
    let doc = unusable(false, true).replace(r#""hostname":"babbage""#, r#""hostname":"babbage-analytical""#);
    let mut t = scanning(doc, lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let w = ui.text(s::WHICH_TITLE, 0);
    let row = |k: &str| w.lines().find(|l| l.contains(k)).unwrap_or_else(|| panic!("{k}: {w}")).to_string();
    let (a, b) = (row("( ) lovelace"), row("( ) babbage-analytical"));
    assert_eq!(a.find("14 backups"), b.find("couldn't be read"), "{w}");
    assert!(b.contains("babbage-analytical   couldn't be read (place)"), "{w}");
}

#[test]
fn a_password_no_machine_takes_is_asked_again() {
    let mut t = scanning(scan_doc(None), vec![(format!("machines/{ID}/repo"), None), ("machines/babbage-1/repo".into(), None)]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(b"nope".to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [s::LOCATION_TITLE, s::PASSWORD_TITLE, s::PASSWORD_TITLE]);
    assert_eq!(t.app.tries, 1);
    assert!(t.app.location.is_none() && t.app.store.is_some());
}

#[test]
fn an_address_typed_beside_the_list_is_taken() {
    let mut t = scanning(scan_doc(None), vec![]);
    let mut ui = Shots::new(script(&[&start(), &[P, Reply::Text("nas.local:x".into()), Reply::Text(format!("sftp://nas.local/srv/backotter/machines/{ID}/")), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let again = ui.flat(s::LOCATION_TITLE, 1);
    assert!(again.contains("That isn't an address bko-rescue can use."), "{again}");
    assert!(again.contains("[nas.local:x"), "what was typed stays: {again}");
    let loc = t.app.location.clone().expect("taken");
    assert_eq!(loc.url, format!("sftp://nas.local/srv/backotter/machines/{ID}/repo"));
    assert!(t.app.store.is_none());
    assert_eq!(ran(&t).iter().filter(|l| l.contains("bko-store")).count(), 1, "looked for once a session");
}

#[test]
fn nothing_found_is_the_field_alone() {
    let mut t = scanning(r#"{"format":"bko-store-scan","schema":1,"stores":[],"skipped":[]}"#.to_string(), vec![]);
    let mut ui = Shots::new(script(&[&start(), &[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), [s::LOCATION_TITLE]);
    let text = ui.text(s::LOCATION_TITLE, 0);
    assert!(!text.contains("found") && !text.contains("failed") && !text.contains(s::BTN_LOOK_AGAIN), "{text}");
}

#[test]
fn a_scan_that_failed_says_so_and_looks_again() {
    for (doc, why) in [
        ("not json", "its answer isn't JSON (exit 0)"),
        (r#"{"format":"bko-store-scan","schema":9}"#, "not of schema 1"),
        ("exit 1: bko-store: lsblk failed: no such device\n", "bko-store: lsblk failed: no such device"),
        ("exit 1: Traceback (most recent call last):\n  File \"x\"\nValueError: bad time\n\n", "all the same: ValueError: bad time"),
        // Nothing on stderr.
        ("exit 1: ", "its answer isn't JSON (exit 1)"),
        ("timeout", "it took too long, and was stopped"),
    ] {
        let mut t = scanning(doc.to_string(), vec![]);
        let mut ui = Shots::new(script(&[&start(), &[P, B(B_TRY), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        assert_eq!(ui.titles(), [s::LOCATION_TITLE, s::LOCATION_TITLE], "{doc}");
        for n in 0..2 {
            let flat = ui.flat(s::LOCATION_TITLE, n);
            assert!(flat.contains("Looking for backups on this computer's disks failed, so there may be some all the same: ") && flat.contains(why), "{flat}");
            assert!(flat.contains("For example:") && flat.contains("< Look again >") && flat.contains("< Shell >"), "the field and every button still fit: {flat}");
        }
        // Its mounts released before it looks again.
        let r: Vec<String> = ran(&t).into_iter().filter(|l| l.contains("bko-store")).map(|l| l.split(' ').nth(1).unwrap().to_string()).collect();
        assert_eq!(r[..3], ["scan", "release", "scan"], "{doc}");
        if doc.contains("lsblk") {
            ui.golden(s::LOCATION_TITLE, 0, "location-scan-failed");
        }
    }
}

/// The most the screen has to say at once: why it came up, a long reason
/// from the scan and an address it can't use.
#[test]
fn a_failed_scans_long_reason_leaves_the_field_and_its_help() {
    let mut t = scanning(format!("exit 1: {}\n", "word ".repeat(100)), vec![]);
    let mut ui = Shots::new(script(&[&start(), &[P, Reply::Text("nas.local:x".into()), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let flat = ui.flat(s::LOCATION_TITLE, 1);
    for want in ["is missing.", "there may be some all the same: word word", "never in the address.", "[nas.local:x", "rest:http://10.0.0.5:8000/lovelace", "Keyboard: ", "< Look again >", "< Shell >"] {
        assert!(flat.contains(want), "{want}: {}", ui.text(s::LOCATION_TITLE, 1));
    }
}

#[test]
fn disks_the_scan_couldnt_look_in_are_named_when_nothing_is_found() {
    let with = |stores: &str, skipped: &str| format!(r#"{{"format":"bko-store-scan","schema":1,"stores":[{stores}],"skipped":[{skipped}]}}"#);
    let one = |d: &str| format!(r#"{{"device":"/dev/{d}","why":"can't read superblock"}}"#);
    let shown = |doc: String| {
        let mut t = scanning(doc, vec![]);
        let mut ui = Shots::new(script(&[&start(), &[P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.flat(s::LOCATION_TITLE, 0)
    };
    let flat = shown(with("", &one("sdc1")));
    assert!(flat.contains("No backups were found here, but these couldn't be searched: sdc1."), "{flat}");
    assert!(flat.contains("< Look again >"), "{flat}");
    let many: Vec<String> = ["sdc1", "sdd1", "mapper/x", "sdf1", "sdg1"].iter().map(|d| one(d)).collect();
    let flat = shown(with("", &many.join(",")));
    assert!(flat.contains("couldn't be searched: sdc1, sdd1, mapper/x and 2 more."), "{flat}");
    // Something found: the list as ever, nothing beside it.
    let flat = shown(scan_doc(None).replace(r#""skipped":[]"#, &format!(r#""skipped":[{}]"#, one("sdc1"))));
    assert!(flat.contains(s::FOUND_TEXT) && !flat.contains("searched") && !flat.contains("< Look again >"), "{flat}");
}

#[test]
fn a_typed_machine_folder_is_its_repository() {
    let mut t = tt("stick-missing", "shared");
    let mut ui = Shots::new(script(&[&start(), &[Reply::Text(format!("sftp://nas.local/srv/backotter/machines/{ID}/")), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let loc = t.app.location.clone().expect("taken");
    assert_eq!(loc.url, format!("sftp://nas.local/srv/backotter/machines/{ID}/repo"));
    assert_eq!(loc.host.as_deref(), Some("nas.local"));
}

#[test]
fn the_scans_mounts_but_the_chosen_ones_are_released_and_looked_for_again() {
    let mut t = scanning(scan_doc(None), lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let repo = format!("/run/bko-store/sdb4/backotter/machines/{ID}/repo");
    t.app.release_stores();
    let r = ran(&t);
    assert!(r.iter().any(|l| l.ends_with(&format!("bko-store release --keep {repo}"))), "{r:?}");
    assert!(t.app.found.is_none(), "looked for again if Type a location comes back");
    assert_eq!(t.app.rescan_pick.as_deref(), Some("/dev/sdb4"));
    assert_eq!(t.app.target().unwrap().place.url, repo, "the repository stays the target");
    // Looked for again: the row chosen is chosen again.
    t.app.found_pick = None;
    let mut ui = Shots::new(script(&[&[P, Reply::Quit]]));
    t.app.step = Step::Location;
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(t.app.found_pick, Some(0));
    assert_eq!(ran(&t).iter().filter(|l| l.ends_with("bko-store scan --json")).count(), 2);
    // A typed address: nothing kept.  A session that didn't look: nothing run.
    t.app.store = None;
    t.app.location = repo::place("sftp://nas.local/srv/backotter/machines/x/repo");
    t.app.release_stores();
    assert!(ran(&t).last().is_some_and(|l| l.ends_with("bko-store release")), "{:?}", ran(&t));
    let n = ran(&t).len();
    t.app.release_stores();
    assert_eq!(ran(&t).len(), n);
}

/// The Gigastone's case: an old stick's folder, read read-only as
/// bko-stick-restore reads it (backup-store.md's open question 2).
#[test]
fn an_old_sticks_folder_is_read_without_a_write() {
    let old = OldFolder::new("read");
    let before = old.files();
    let repo = format!("{}/repo", old.machine().display());
    let mut t = scanning(scan_doc(Some(&old)), vec![(repo.clone(), Some(old_snapshots()))]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(1), Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let found = ui.text(s::LOCATION_TITLE, 0);
    assert!(found.contains("Gigastone, 512 GB: backups of thinkpad"), "{found}");
    assert_eq!(ui.titles(), [s::LOCATION_TITLE, s::PASSWORD_TITLE, "Which backup?"]);
    // Every snapshot of thinkpad's, whatever hostname the stick gave
    // them; the one newer than README.txt's checked one is unchecked
    // (holt-json.md's open question 46), so nothing is chosen first.
    let snap = ui.text("Which backup?", 0);
    assert!(snap.contains("thinkpad's backups, newest first:"), "{snap}");
    assert!(snap.contains(s::NONE_ROW), "{snap}");
    assert_eq!(t.app.snaps.iter().map(|x| x.unchecked()).collect::<Vec<_>>(), [true, false, false]);
    // Its layout: the one saved no later than the snapshot, copied into
    // the session; load names the snapshot ID:/mnt/bko-src.
    let mut none = Shots::new([]);
    for (id, want) in [(S2, "B"), (S3, "B"), (S1, "A")] {
        t.app.snap = Some(id.to_string());
        let p = t.app.layout_file(&mut none).expect("a layout");
        assert!(p.starts_with(&t.base.0), "in the session's directory: {}", p.display());
        let v = crate::json::parse(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v.get_str("saved"), Some(want), "{id}");
        assert!(t.app.layout_note.as_deref().is_some_and(|n| n.contains("old layout")), "{:?}", t.app.layout_note);
        let l = t.app.full_load(holt_args::Stage::Plan, false).unwrap();
        assert_eq!(l.snapshot.as_deref(), Some(format!("{id}:/mnt/bko-src").as_str()));
        assert_eq!(l.repo.as_deref(), Some(repo.as_str()));
    }
    // Not one bko-holt snapshot-layout (the snapshot's system.json is the
    // installed system's), and nothing but reads on the repository.
    let r = ran(&t);
    assert!(!r.iter().any(|l| l.contains("snapshot-layout")), "{r:?}");
    for l in r.iter().filter(|l| l.contains(&repo)) {
        assert!(l.ends_with("cat config") || l.ends_with("snapshots --json"), "{l}");
    }
    assert_eq!(old.files(), before, "the old folder is never written");
    // No layout saved at all: said, nothing else.
    fs::remove_dir_all(old.machine().join("layouts")).unwrap();
    fs::remove_file(old.machine().join("layout.json")).unwrap();
    t.app.forget_layout();
    if let Some(st) = t.app.store.as_mut() {
        st.machines[0].layouts.clear();
        st.machines[0].layout = None;
    }
    match t.app.layout_file(&mut none) {
        Err(layout::LayoutErr::None(n)) => assert_eq!(n.what, s::LAYOUT_OLD_NONE),
        x => panic!("{x:?}"),
    }
}

/// A folder bko-stick-backup moved to the one layout (backup-store.md):
/// the old stick's snapshots in it (of /mnt/bko-src) are read as the old
/// folder's were, its layout saved with them and load naming them
/// `ID:/mnt/bko-src`; its own (of /) by their ID.  A snapshot of no one
/// path can't be chosen.
#[test]
fn a_moved_folders_old_snapshots_are_read_as_an_old_sticks() {
    const S4: &str = "4444444444444444444444444444444444444444444444444444444444444444";
    const S5: &str = "5555555555555555555555555555555555555555555555555555555555555555";
    let old = OldFolder::new("moved");
    let repo = format!("{}/repo", old.machine().display());
    let doc = scan_doc(Some(&old)).replace(r#""layout":"old-stick""#, r#""layout":"store""#);
    let one = |id: &str, t: &str, paths: &str| format!(r#"{{"time":"{t}","tree":"ee","paths":{paths},"hostname":"thinkpad","tags":[],"id":"{id}"}}"#);
    let snaps = format!(
        "[{},{},{},{}]",
        one(S1, "2026-11-20T01:00:00Z", r#"["/mnt/bko-src"]"#),
        one(S2, "2026-11-21T01:00:00Z", r#"["/mnt/bko-src"]"#),
        one(S4, "2026-12-08T01:00:00Z", r#"["/"]"#),
        one(S5, "2026-12-09T01:00:00Z", r#"["/","/home"]"#)
    );
    let mut t = scanning(doc, vec![(repo.clone(), Some(snaps.into_bytes()))]);
    // The newest (two paths) is blocked: OK on it says why and stays.
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(1), Sec(PASSWORD.to_vec()), P, P, Pick(0), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [s::LOCATION_TITLE, s::PASSWORD_TITLE, "Which backup?", "Which backup?"]);
    assert!(ui.notice("Which backup?", 0).contains("holds no one folder"), "{}", ui.notice("Which backup?", 0));
    assert!(t.app.snap.is_none());
    assert!(!t.app.store_found().unwrap().old, "a folder of the one layout");
    let mut none = Shots::new([]);
    for (id, want) in [(S2, "B"), (S1, "A")] {
        t.app.snap = Some(id.to_string());
        t.app.forget_layout();
        let p = t.app.layout_file(&mut none).expect("a layout");
        let v = crate::json::parse(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v.get_str("saved"), Some(want), "{id}");
        let l = t.app.full_load(holt_args::Stage::Plan, false).unwrap();
        assert_eq!(l.snapshot.as_deref(), Some(format!("{id}:/mnt/bko-src").as_str()));
    }
    assert!(!ran(&t).iter().any(|l| l.contains("snapshot-layout")), "an old snapshot's system.json is never asked: {:?}", ran(&t));
    // The folder's own backup, of /: by its ID alone.
    t.app.snap = Some(S4.to_string());
    assert_eq!(t.app.snap_arg().as_deref(), Some(S4));
    assert!(!t.app.snap_from_old_folder());
}

// ---- A machine's backup drive, by its file system (drive.rs) ----

const DRIVE_UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";

/// stick-three with lovelace's backups on a local drive as bko-backup
/// names it (`repository.drive`, `url` null), its members as DRIVE says.
fn drive_stick(drive: &str) -> String {
    stick_with(r#""repository":{"kind":"sftp","url":"sftp://nas.local/backotter/lovelace"}"#, &format!(r#""repository":{{"kind":"local","url":null,"drive":{drive}}}"#))
}

fn lovelace_drive(label: &str, serial: &str, fstype: &str, id: &str) -> String {
    format!(r#"{{"uuid":"{DRIVE_UUID}","label":"{label}","serial":"{serial}","fstype":"{fstype}","path":"backotter/machines/{id}/repo"}}"#)
}

/// No store on any disk.
pub(super) fn nothing_found() -> String {
    r#"{"format":"bko-store-scan","schema":1,"stores":[],"skipped":[]}"#.to_string()
}

#[test]
fn a_machines_drive_is_found_by_its_uuid_and_opened_read_only() {
    let stick = drive_stick(&lovelace_drive("BKO BACKUP", "OTHER", "ext4", ID));
    let mut t = scanning_with("stick-three", "lovelace", Some(stick), vec![scan_doc(None)], lovelace_only());
    t.seen.borrow_mut().links.push((PathBuf::from(format!("/dev/disk/by-uuid/{DRIVE_UUID}")), PathBuf::from("/dev/sdb4")));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Sec(PASSWORD.to_vec()), P, P, Back, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    // The drive found at once: no screen of its own; Back from the
    // password is Machine.
    assert_eq!(ui.titles(), [s::MACHINE_TITLE, s::PASSWORD_TITLE, "Which backup?", s::PASSWORD_TITLE, s::MACHINE_TITLE]);
    let m = ui.flat(s::MACHINE_TITLE, 0);
    assert!(m.contains("lovelace") && !m.contains("can't be chosen: its"), "{m}");
    let repo = format!("/run/bko-store/sdb4/backotter/machines/{ID}/repo");
    let pw = ui.flat(s::PASSWORD_TITLE, 0);
    assert!(pw.contains("lovelace's backups are on WD Elements 25A3, 4.00 TB, read without being changed, in this folder:"), "{pw}");
    let r = ran(&t);
    assert_eq!(r.iter().filter(|l| l.ends_with("bko-store scan --json")).count(), 1, "{r:?}");
    let opened: Vec<&String> = r.iter().filter(|l| l.contains("rustic-bko")).collect();
    assert!(opened.len() >= 2 && opened.iter().all(|l| l.contains(&format!("--repository {repo} ")) && (l.ends_with("cat config") || l.ends_with("snapshots --json"))), "only read: {opened:?}");
    // The stick's repository ID is checked as any other's: it matched.
    assert_eq!(t.app.target().map(|x| x.repository_id), Some(Some("fb1e7ec987523d2c".to_string())));
    // Released before the disks are planned, the drive's mount is kept.
    let at = t.app.drive_at.clone().expect("found");
    assert_eq!((at.place.url.as_str(), at.by_uuid, at.device.as_str()), (repo.as_str(), true, "/dev/sdb4"));
    t.app.release_stores();
    assert!(ran(&t).iter().any(|l| l.ends_with(&format!("bko-store release --keep {repo}"))), "{:?}", ran(&t));
    assert!(t.app.drive_at.is_some(), "its mount kept");
    // Another target since, the drive's mount released with the rest:
    // looked for again next time.
    t.app.found = Some(Vec::new());
    t.app.location = crate::app::repo::place("/mnt/elsewhere");
    t.app.release_stores();
    assert!(ran(&t).iter().any(|l| l.ends_with("bko-store release --keep /mnt/elsewhere")), "{:?}", ran(&t));
    assert!(t.app.drive_at.is_none());
    ui.golden(s::PASSWORD_TITLE, 0, "password-drive");
}

#[test]
fn a_drive_not_plugged_in_is_asked_for_then_found_by_its_label() {
    // No /dev/disk/by-uuid link: its label, serial and type are the WD's.
    let stick = drive_stick(&lovelace_drive("BKOBACKUP", "wx12", "btrfs", ID));
    let mut t = scanning_with("stick-three", "lovelace", Some(stick), vec![nothing_found(), scan_doc(None)], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, B(B_TRY), P, Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [s::MACHINE_TITLE, s::DRIVE_TITLE, s::PASSWORD_TITLE, "Which backup?"]);
    let d = ui.flat(s::DRIVE_TITLE, 0);
    assert!(d.contains("lovelace's backups are on the drive labelled BKOBACKUP (btrfs, serial wx12), which isn't plugged in, or which this computer can't read."), "{d}");
    assert!(d.contains("Plug it in, then choose Look again.  bko-rescue only reads it: nothing on it is changed."), "{d}");
    assert!(!d.contains("encrypted"), "its file system was on the disk itself (a serial): {d}");
    let text = ui.text(s::DRIVE_TITLE, 0);
    assert!(text.contains("< Look again >") && text.contains("< Type a location >") && text.contains("< Back >"), "{text}");
    // Look again: the scan's mounts released, the disks looked at anew.
    let r = ran(&t);
    let scans: Vec<usize> = r.iter().enumerate().filter(|(_, l)| l.ends_with("bko-store scan --json")).map(|(i, _)| i).collect();
    let release = r.iter().position(|l| l.ends_with("bko-store release")).expect("released");
    assert!(scans.len() == 2 && scans[0] < release && release < scans[1], "{r:?}");
    let at = t.app.drive_at.clone().expect("found");
    assert_eq!((at.by_uuid, at.place.url.clone()), (false, format!("/run/bko-store/sdb4/backotter/machines/{ID}/repo")));
    ui.golden(s::DRIVE_TITLE, 0, "drive-missing");
}

const LUKS_UUID: &str = "5a5a5a5a-0000-4000-8000-000000000005";

/// stick-three with lovelace's drive encrypted: its file system in the LUKS
/// container LUKS_UUID (`luks_uuid`).
fn locked_stick() -> String {
    let d = lovelace_drive("BKOBACKUP", "", "btrfs", ID);
    drive_stick(&format!(r#"{},"luks_uuid":"{LUKS_UUID}"}}"#, d.strip_suffix('}').unwrap()))
}

/// The link FROM to DEV, as udev makes it.
fn link(t: &T, from: &str, dev: &str) {
    t.seen.borrow_mut().links.push((PathBuf::from(from), PathBuf::from(dev)));
}

/// STICK's drive plugged in, its container on sdb1; the scans' DOCS in turn.
fn plugged_in(stick: String, docs: Vec<String>) -> T {
    let t = scanning_with("stick-three", "lovelace", Some(stick), docs, lovelace_only());
    link(&t, &format!("/dev/disk/by-uuid/{LUKS_UUID}"), "/dev/sdb1");
    t
}

pub(super) fn locked_drive(docs: Vec<String>) -> T {
    plugged_in(locked_stick(), docs)
}

#[test]
fn a_locked_drive_says_how_to_unlock_it_then_is_found() {
    // QA 7: plugged in, its LUKS container locked, so only that is here:
    // never "isn't plugged in".
    let mut t = locked_drive(vec![nothing_found(), nothing_found(), uuid_doc(DRIVE_UUID, true, false, "")]);
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, B(B_TRY), P, Reply::Shell]]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    ui.done();
    assert_eq!(ui.titles(), [s::MACHINE_TITLE, s::DRIVE_TITLE, s::DRIVE_TITLE]);
    let d = ui.flat(s::DRIVE_TITLE, 1);
    assert!(d.contains("lovelace's backups are on the drive labelled BKOBACKUP (encrypted, btrfs).  It is plugged in (/dev/sdb1), but locked."), "{d}");
    assert!(!d.contains("isn't plugged in"), "{d}");
    // The commands, each on a line of its own: read-only, the header too.
    let text = ui.text(s::DRIVE_TITLE, 1);
    for c in ["  blockdev --setro /dev/sdb1 ", "  cryptsetup open --readonly /dev/sdb1 bko-sdb1 "] {
        assert!(text.lines().any(|l| l.contains(c)), "{c}: {text}");
    }
    assert!(text.contains("< Look again >") && text.contains("< Shell >"), "{text}");
    assert!(t.app.drive_at.is_none() && !ran(&t).iter().any(|l| l.contains("rustic-bko")));
    // Unlocked in the shell: looked for anew after it, and found.
    link(&t, &format!("/dev/disk/by-uuid/{DRIVE_UUID}"), "/dev/dm-0");
    link(&t, "/dev/mapper/bko-sdb1", "/dev/dm-0");
    let mut found = Shots::new(script(&[&[P, Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut found), Exit::Quit);
    found.done();
    assert_eq!(found.titles(), [s::PASSWORD_TITLE, "Which backup?"]);
    assert!(t.app.drive_at.as_ref().is_some_and(|a| a.by_uuid));
    // Every scan's mounts let go before the next, and before the shell.
    let r = ran(&t);
    let stores: Vec<bool> = r.iter().filter(|l| l.contains("bko-store ")).map(|l| l.ends_with("bko-store scan --json")).collect();
    assert_eq!(stores, [true, false, true, false, true], "{r:?}");
    ui.golden(s::DRIVE_TITLE, 0, "drive-locked");
}

#[test]
fn a_locked_drives_passphrase_is_typed_on_its_own_keyboard() {
    // In the shell, so the layout is offered before the screen that says
    // so, not first at the password.
    let german = locked_stick().replacen(r#""keyboard":null"#, r#""keyboard":{"canonical":{"layout":"de","variant":null,"from":"xkb"}}"#, 1);
    let mut t = plugged_in(german, vec![nothing_found()]);
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Reply::Yes, Reply::Shell]]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    ui.done();
    assert_eq!(ui.titles(), [s::MACHINE_TITLE, s::OFFER_TITLE, s::DRIVE_TITLE]);
    assert_eq!(t.seen.borrow().layouts, ["-layout de"]);
}

#[test]
fn a_drive_unlocked_with_lvm_in_it_says_how_to_start_its_group() {
    // Opened as the screen says, but its file system is on an LV, which
    // nothing on the stick starts by itself.
    let mut t = locked_drive(vec![nothing_found()]);
    link(&t, "/dev/mapper/bko-sdb1", "/dev/dm-0");
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, B(B_LOCATION), Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles()[..3], [s::MACHINE_TITLE, s::DRIVE_TITLE, s::LOCATION_TITLE]);
    let d = ui.flat(s::DRIVE_TITLE, 0);
    assert!(d.contains("It is plugged in (/dev/sdb1) and unlocked, but the file system they are on isn't there yet."), "{d}");
    let text = ui.text(s::DRIVE_TITLE, 0);
    for c in ["  pvs /dev/mapper/bko-sdb1 ", "  vgchange -ay --config activation/read_only_volume_list=NAME NAME "] {
        assert!(text.lines().any(|l| l.contains(c)), "{c}: {text}");
    }
    ui.golden(s::DRIVE_TITLE, 0, "drive-unlocked");
}

#[test]
fn an_encrypted_drive_that_isnt_plugged_in() {
    // Its container isn't here either: said as any other, with no word on
    // unlocking it yet.
    let mut t = scanning_with("stick-three", "lovelace", Some(locked_stick()), vec![nothing_found()], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let d = ui.flat(s::DRIVE_TITLE, 0);
    assert!(d.contains("lovelace's backups are on the drive labelled BKOBACKUP (encrypted, btrfs), which isn't plugged in"), "{d}");
    assert!(!d.contains("cryptsetup"), "{d}");
    // A backup from before the container was named: no disk's serial is all
    // that tells it may be encrypted, and that it may be here, locked.
    let older = drive_stick(&lovelace_drive("BKOBACKUP", "", "btrfs", ID));
    let mut t = scanning_with("stick-three", "lovelace", Some(older), vec![nothing_found()], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let d = ui.flat(s::DRIVE_TITLE, 0);
    assert!(d.contains("on the drive labelled BKOBACKUP (btrfs), which isn't plugged in") && d.contains("If it is encrypted, unlock it first"), "{d}");
    let text = ui.text(s::DRIVE_TITLE, 0);
    for c in ["  blockdev --setro DEVICE ", "  cryptsetup open --readonly DEVICE bko-drive "] {
        assert!(text.lines().any(|l| l.contains(c)), "{c}: {text}");
    }
    ui.golden(s::DRIVE_TITLE, 0, "drive-maybe-locked");
}

#[test]
fn a_locked_drive_in_plain_mode() {
    let mut t = locked_drive(vec![nothing_found()]);
    let mut pl = Plain::new(FakeLine::typed("1\ns\n"), Lines::Utf8);
    assert_eq!(t.app.run(&mut pl), Exit::Shell);
    let out = pl.into_line().out;
    assert!(out.contains("It is plugged in (/dev/sdb1), but locked."), "{out}");
    assert!(out.contains("\n  blockdev --setro /dev/sdb1\n  cryptsetup open --readonly /dev/sdb1 bko-sdb1\n"), "{out}");
}

#[test]
fn a_drive_here_without_the_backups_or_left_by_back() {
    // The UUID names sdb4, which holds lovelace's folder under another ID
    // only: said, never another drive by its hints; Type a location lists
    // what was found.
    let stick = drive_stick(&lovelace_drive("BKOBACKUP", "WX12", "btrfs", "moved-away"));
    let mut t = scanning_with("stick-three", "lovelace", Some(stick.clone()), vec![scan_doc(None)], lovelace_only());
    t.seen.borrow_mut().links.push((PathBuf::from(format!("/dev/disk/by-uuid/{DRIVE_UUID}")), PathBuf::from("/dev/sdb4")));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, B(B_LOCATION), Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [s::MACHINE_TITLE, s::DRIVE_TITLE, s::LOCATION_TITLE, s::MACHINE_TITLE]);
    let d = ui.flat(s::DRIVE_TITLE, 0);
    assert!(d.contains("the drive labelled BKOBACKUP (btrfs, serial WX12) is plugged in (WD Elements 25A3, 4.00 TB), but lovelace's backups aren't on it where the stick's settings say"), "{d}");
    assert!(ui.text(s::LOCATION_TITLE, 0).contains("WD Elements 25A3, 4.00 TB: backups of lovelace and babbage"));
    assert!(t.app.drive_at.is_none() && !ran(&t).iter().any(|l| l.contains("rustic-bko")));
    // Back from the drive's screen: Machine; a stick with no bko-store:
    // it can't look, and says so.
    let mut t = scanning_with("stick-three", "lovelace", Some(stick), vec![scan_doc(None)], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), [s::MACHINE_TITLE, s::DRIVE_TITLE, s::MACHINE_TITLE]);
    let stick = drive_stick(&lovelace_drive("BKOBACKUP", "WX12", "btrfs", ID));
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), B(B_LOCATION), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), [s::MACHINE_TITLE, s::DRIVE_TITLE, s::LOCATION_TITLE]);
    let d = ui.text(s::DRIVE_TITLE, 0);
    assert!(ui.flat(s::DRIVE_TITLE, 0).contains("this stick can't look for backups on other drives."), "{d}");
    assert!(!d.contains("Look again"), "{d}");
}

#[test]
fn an_older_backups_private_path_is_read_as_before() {
    // A system.json from before the drive was named (BB10's proof,
    // finding 1): bko-backup's own path, no drive.  The machine can be
    // chosen, nothing is looked for, and the password goes to that path
    // as it always did (its help then offers Type a location).
    let old = format!("/run/bko-backup/target/backotter/machines/{ID}/repo");
    let stick = stick_with(r#""repository":{"kind":"sftp","url":"sftp://nas.local/backotter/lovelace"}"#, &format!(r#""repository":{{"kind":"local","url":"{old}"}}"#));
    let mut t = scanning_with("stick-three", "lovelace", Some(stick), vec![scan_doc(None)], vec![]);
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles()[..2], [s::MACHINE_TITLE, s::PASSWORD_TITLE]);
    assert!(ui.flat(s::PASSWORD_TITLE, 0).contains("lovelace's backups are kept in this folder:"), "{}", ui.flat(s::PASSWORD_TITLE, 0));
    let r = ran(&t);
    assert!(!r.iter().any(|l| l.contains("bko-store")), "{r:?}");
    assert!(r.iter().any(|l| l.contains("rustic-bko") && l.contains(&format!("--repository {old} "))), "{r:?}");
    assert!(t.app.drive_at.is_none());
}

/// The WD's store as a scan from 2026-12-22 lists it: its file system's
/// UUID U and whether its mount is read-only; and, with COPY, a second
/// device sdc4 with the same UUID holding the same machines (a dd copy).
fn uuid_doc(u: &str, read_only: bool, copy: bool, skipped: &str) -> String {
    let wd = scan_doc(None);
    let at = r#""label":"BKOBACKUP","top":"/run/bko-store/sdb4","mounted_here":true,"#;
    let mut d = wd.replace(at, &format!(r#""label":"BKOBACKUP","uuid":"{u}","top":"/run/bko-store/sdb4","mounted_here":{read_only},"read_only":{read_only},"#));
    if copy {
        let start = d.find(r#"{"device":"/dev/sdb4""#).unwrap();
        let end = d.rfind(r#"],"skipped""#).unwrap();
        let st = d[start..end].replace("sdb4", "sdc4").replace("WD Elements 25A3", "WD Elements copy");
        d.insert_str(end, &format!(",{st}"));
    }
    d.replace(r#""skipped":[]"#, &format!(r#""skipped":[{skipped}]"#))
}

#[test]
fn a_drive_and_its_copy_are_never_chosen_between() {
    // BB10 review: a dd copy of the drive (its UUID, its repository ID)
    // beside it: which holds the newest backups can't be told.
    let stick = drive_stick(&lovelace_drive("BKOBACKUP", "WX12", "btrfs", ID));
    let mut t = scanning_with("stick-three", "lovelace", Some(stick.clone()), vec![uuid_doc(DRIVE_UUID, true, true, "")], lovelace_only());
    t.seen.borrow_mut().links.push((PathBuf::from(format!("/dev/disk/by-uuid/{DRIVE_UUID}")), PathBuf::from("/dev/sdb4")));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), [s::MACHINE_TITLE, s::DRIVE_TITLE, s::MACHINE_TITLE]);
    let d = ui.flat(s::DRIVE_TITLE, 0);
    assert!(d.contains("2 drives plugged in are the drive labelled BKOBACKUP (btrfs, serial WX12), or copies of it"), "{d}");
    assert!(d.contains("WD Elements 25A3, 4.00 TB") && d.contains("WD Elements copy, 4.00 TB") && d.contains("Unplug all but the one"), "{d}");
    assert!(t.app.drive_at.is_none() && !ran(&t).iter().any(|l| l.contains("rustic-bko")));
    // A copy the scan couldn't read: the same.
    let skipped = r#"{"device":"/dev/sdc4","uuid":"1B2C3D4E-0000-4000-8000-000000000001","why":"a copy of /dev/sdb4's filesystem"}"#;
    let mut t = scanning_with("stick-three", "lovelace", Some(stick.clone()), vec![uuid_doc(DRIVE_UUID, true, false, skipped)], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let d = ui.flat(s::DRIVE_TITLE, 0);
    assert!(d.contains("2 drives plugged in") && d.contains("/dev/sdc4"), "{d}");
    // Only the copy, unreadable: why it can't be read.
    let doc = r#"{"format":"bko-store-scan","schema":1,"stores":[],"skipped":[{"device":"/dev/sdb4","uuid":"1b2c3d4e-0000-4000-8000-000000000001","why":"mount: wrong fs type"}]}"#;
    let mut t = scanning_with("stick-three", "lovelace", Some(stick), vec![doc.to_string()], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let d = ui.flat(s::DRIVE_TITLE, 0);
    assert!(d.contains("is plugged in (/dev/sdb4), but this computer can't read it without changing it (mount: wrong fs type)"), "{d}");
}

#[test]
fn a_drive_found_by_its_hints_or_mounted_read_write_is_said_so() {
    // Its UUID isn't here (another file system has its label and serial),
    // and the drive was mounted read-write from the shell.
    let stick = drive_stick(&lovelace_drive("BKOBACKUP", "WX12", "btrfs", ID));
    let mut t = scanning_with("stick-three", "lovelace", Some(stick.clone()), vec![uuid_doc("9f9f9f9f-0000-4000-8000-000000000009", false, false, "")], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles()[..2], [s::MACHINE_TITLE, s::PASSWORD_TITLE]);
    let pw = ui.flat(s::PASSWORD_TITLE, 0);
    assert!(!pw.contains("read without being changed"), "{pw}");
    assert!(pw.contains("The drive was mounted read-write, not by bko-rescue."), "{pw}");
    assert!(pw.contains(&format!("This drive was found by its label and serial, not by its file system (the stick names UUID {DRIVE_UUID})")), "{pw}");
    let at = t.app.drive_at.clone().expect("found");
    assert_eq!((at.by_uuid, at.read_only), (false, false));
    // By its UUID, read-only: neither said.
    let mut t = scanning_with("stick-three", "lovelace", Some(stick), vec![uuid_doc(DRIVE_UUID, true, false, "")], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let pw = ui.flat(s::PASSWORD_TITLE, 0);
    assert!(pw.contains("read without being changed") && !pw.contains("found by its label"), "{pw}");
}

/// A backup bko-stick-backup merged from several paths (the ESPs nothing
/// mounts, the inactive ZFS boot environments, raw volumes' images) is one
/// of `/`: it can be chosen, and bko-holt gets it by its ID alone, in a
/// moved folder too.  What a stopped run left of a merge isn't listed.
#[test]
fn a_backup_merged_from_several_paths_can_be_chosen() {
    const S4: &str = "4444444444444444444444444444444444444444444444444444444444444444";
    const S5: &str = "5555555555555555555555555555555555555555555555555555555555555555";
    const S6: &str = "6666666666666666666666666666666666666666666666666666666666666666";
    let old = OldFolder::new("merged");
    let repo = format!("{}/repo", old.machine().display());
    let doc = scan_doc(Some(&old)).replace(r#""layout":"old-stick""#, r#""layout":"store""#);
    let one = |id: &str, t: &str, label: &str, paths: &str, tags: &str| {
        format!(r#"{{"time":"{t}","tree":"ee","label":"{label}","paths":{paths},"hostname":"thinkpad","tags":{tags},"id":"{id}"}}"#)
    };
    let snaps = format!(
        "[{},{},{},{}]",
        one(S1, "2026-11-20T01:00:00Z", "", r#"["/mnt/bko-src"]"#, "[]"),
        one(S4, "2026-12-08T01:00:00Z", "", r#"["/","/.bko-holt/raw/pve/vm-101-disk-0.img","/run/bko-be","/run/bko-esp"]"#, "[]"),
        one(S5, "2026-12-09T01:00:00Z", "", r#"["/run/bko-esp"]"#, r#"["bko-unchecked"]"#),
        one(S6, "2026-12-09T02:00:00Z", "bko-raw", r#"["/.bko-holt/raw/pve/vm-101-disk-0.img"]"#, r#"["bko-unchecked"]"#)
    );
    let mut t = scanning(doc, vec![(repo, Some(snaps.into_bytes()))]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(1), Sec(PASSWORD.to_vec()), P, P, Pick(0), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let list = ui.text("Which backup?", 0);
    assert!(list.contains("44444444") && list.contains("11111111"), "{list}");
    assert!(!list.contains("55555555") && !list.contains("66666666") && !list.contains("unchecked") && !list.contains("couldn't be read"), "{list}");
    assert_eq!(ui.titles().iter().filter(|x| *x == "Which backup?").count(), 1, "{:?}", ui.titles());
    assert_eq!(t.app.snap.as_deref(), Some(S4), "the first row");
    assert_eq!(t.app.snap_arg().as_deref(), Some(S4));
    assert!(!t.app.snap_from_old_folder());
    t.app.layout = Some("/x/layout.json".into());
    assert_eq!(t.app.full_load(holt_args::Stage::Plan, false).unwrap().snapshot.as_deref(), Some(S4));
}

// ---- The FreeBSD stick: `bko-holt store scan` ----
// (The tests' names begin with the promise: docs/design/stick-promises.md.)

const BSD: Where = Where { os: Os::FreeBsd, ssh: false, serial: false };

/// The FreeBSD stick's own partition 4, as bko-holt says it.
fn slice4_doc() -> String {
    let top = "/var/run/bko-store/da0s4";
    format!(
        r#"{{"format":"bko-store-scan","schema":1,"stores":[{{"device":"/dev/da0s4","fstype":"ufs","label":"BKOBACKUP","top":"{top}","mounted_here":true,"read_only":true,
"disk":{{"name":"/dev/da0","model":"SanDisk Ultra","serial":"S1","size_bytes":61530439680,"tran":"usb"}},
"machines":[{{"id":"{ID}","layout":"store","repo":"{top}/backotter/machines/{ID}/repo","hostname":"lovelace","os":"FreeBSD 15.1","finished":true,"backups":2,"checked":1,"newest":"2026-11-22T01:00:00Z"}},
{{"id":"babbage-1","layout":"store","repo":"{top}/backotter/machines/babbage-1/repo","hostname":"babbage","os":"MidnightBSD 4.1","finished":true,"backups":2,"checked":2,"newest":null}}]}}],"skipped":[]}}"#
    )
}

fn on_the_stick(docs: Vec<String>) -> T {
    scanning_on(BSD, "stick-missing", "shared", None, docs, lovelace_only())
}

fn stores_calls(t: &T) -> Vec<String> {
    ran(t).into_iter().filter(|l| l.contains("bko-holt store ")).map(|l| l.split_once("store ").unwrap().1.to_string()).collect()
}

#[test]
fn w23_the_freebsd_sticks_own_backups_are_listed_by_computer() {
    let mut t = on_the_stick(vec![slice4_doc()]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let flat = ui.flat(s::LOCATION_TITLE, 0);
    assert!(flat.contains("Backups found on this stick:") && !flat.contains("this computer's disks"), "{flat}");
    assert!(flat.contains("backups of lovelace and babbage"), "{flat}");
    let snap = ui.text("Which backup?", 0);
    assert!(snap.contains("lovelace's backups, newest first:"), "{snap}");
    assert_eq!(t.app.target().unwrap().place.url, format!("/var/run/bko-store/da0s4/backotter/machines/{ID}/repo"), "the path is the scan's");
    ui.golden(s::LOCATION_TITLE, 0, "found-freebsd");
}

#[test]
fn a_stick_with_backups_doesnt_say_it_has_none() {
    // No machine in its settings, and backups on its partition 4.
    let doc = String::from_utf8(fixture("scenarios/stick-missing/02-stick/stdout")).unwrap().replace(r#""state":"missing""#, r#""state":"ok""#);
    let none = r#"{"format":"bko-store-scan","schema":1,"stores":[],"skipped":[]}"#.to_string();
    for (found, says) in [(slice4_doc(), false), (none, true)] {
        let mut t = scanning_on(BSD, "stick-missing", "shared", Some(doc.clone()), vec![found], lovelace_only());
        let mut ui = Shots::new(script(&[&start(), &[P, Reply::Quit]]));
        t.app.run(&mut ui);
        let flat = ui.flat(s::LOCATION_TITLE, 0);
        assert_eq!(flat.contains(s::LOCATION_EMPTY), says, "{flat}");
    }
}

#[test]
fn the_freebsd_stick_is_given_back_at_the_end_but_not_under_a_restore() {
    let picked = || {
        let mut t = on_the_stick(vec![slice4_doc()]);
        let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, P, Reply::Quit]]));
        t.app.run(&mut ui);
        t.app.release_stores();
        assert!(stores_calls(&t).last().unwrap().starts_with("release --keep /var/run/bko-store/da0s4/"), "kept for the restore");
        t
    };
    // The end of the session: a backup can start.
    let mut t = picked();
    t.app.release_at_end();
    assert_eq!(stores_calls(&t).last().unwrap(), "release");
    let n = stores_calls(&t).len();
    t.app.release_at_end();
    assert_eq!(stores_calls(&t).len(), n, "once");
    // A restore that goes on without this screen reads it.
    let mut t = picked();
    let n = stores_calls(&t).len();
    t.app.session.keep = Some(Some(std::process::id()));
    t.app.release_at_end();
    assert_eq!(stores_calls(&t).len(), n);
    t.app.session.keep = None;
}

#[test]
fn the_freebsd_stick_is_given_back_for_a_shell_and_looked_for_again() {
    // From the list, and from the look itself.
    for at in [&[P, Reply::Shell][..], &[Reply::Shell]] {
        let mut t = on_the_stick(vec![slice4_doc()]);
        let mut ui = Shots::new(script(&[&start(), at]));
        assert_eq!(t.app.run(&mut ui), Exit::Shell);
        assert_eq!(stores_calls(&t), ["scan --json", "release"]);
    }
    let mut t = on_the_stick(vec![slice4_doc()]);
    let mut ui = Shots::new(script(&[&start(), &[P, Reply::Shell]]));
    t.app.run(&mut ui);
    let mut ui = Shots::new(script(&[&[P, Reply::Quit]]));
    t.app.run(&mut ui);
    assert_eq!(stores_calls(&t).last().unwrap(), "scan --json");
}

#[test]
fn n13_a_damaged_partition_4_is_said_and_not_taken_for_no_backups() {
    let words = "partition 4 of this stick is damaged or can't be read, and BackOtter can't repair it";
    let mut t = on_the_stick(vec![format!("exit 1: bko-holt store: its start is damaged\n{words}\n")]);
    let mut ui = Shots::new(script(&[&start(), &[P, Reply::Quit]]));
    t.app.run(&mut ui);
    let flat = ui.flat(s::LOCATION_TITLE, 0);
    assert!(flat.contains("Looking for backups on this stick failed, so there may be some all the same: ") && flat.contains(words), "{flat}");
}

#[test]
fn n13_a_failed_or_partial_look_never_stands_beside_none_has_been_backed_up() {
    // A stick that knows no machine: its settings are there and good.
    let doc = String::from_utf8(fixture("scenarios/stick-missing/02-stick/stdout")).unwrap().replace(r#""state":"missing""#, r#""state":"ok""#);
    let failed = "exit 1: bko-holt store: partition 4 can't be read; it may hold backups: if this stick had backups, don't type YES\n".to_string();
    let skipped = r#"{"format":"bko-store-scan","schema":1,"stores":[],"skipped":[{"device":"/dev/da0s4","why":"mount: Input/output error"}]}"#.to_string();
    for (found, says) in [(failed, "it may hold backups"), (skipped, "da0s4")] {
        let mut t = scanning_on(BSD, "stick-missing", "shared", Some(doc.clone()), vec![found], lovelace_only());
        let mut ui = Shots::new(script(&[&start(), &[P, Reply::Quit]]));
        t.app.run(&mut ui);
        let flat = ui.flat(s::LOCATION_TITLE, 0);
        assert!(flat.contains(says) && !flat.contains("none has been backed up"), "{flat}");
    }
}

#[test]
fn w23_a_stick_that_knows_machines_shows_its_own_backups_on_the_first_screen() {
    let mut t = scanning_on(BSD, "stick-three", "lovelace", None, vec![slice4_doc(), slice4_doc()], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(3), Sec(PASSWORD.to_vec()), P, P, P, Back, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let first = ui.text(s::MACHINE_TITLE, 0);
    assert!(first.contains("On this stick: backups of lovelace and babbage"), "{first}");
    assert!(ui.titles().contains(&"Which backup?".to_string()), "{:?}", ui.titles());
    assert!(ran(&t).iter().any(|l| l.contains(&format!("--repository /var/run/bko-store/da0s4/backotter/machines/{ID}/repo "))), "{:?}", ran(&t));
    // Back again: the same row is chosen.
    assert!(ui.text(s::MACHINE_TITLE, 1).contains("(*) On this stick: "), "{}", ui.text(s::MACHINE_TITLE, 1));
    ui.golden(s::MACHINE_TITLE, 0, "machine-freebsd-stick");
    // A look that a running backup kept out: Look again, there, finds them.
    let busy = "exit 1: bko-holt store: a backup to this stick, or another look for backups, is running on another console: look again when it has ended\n";
    let mut t = scanning_on(BSD, "stick-three", "lovelace", None, vec![busy.into(), slice4_doc()], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[P, B(B_TRY), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let (first, then) = (ui.text(s::MACHINE_TITLE, 0), ui.text(s::MACHINE_TITLE, 1));
    assert!(first.contains("< Look again >") && !first.contains("On this stick: "), "{first}");
    assert!(then.contains("On this stick: ") && !then.contains("Look again"), "{then}");
    // A look that failed is said there too; and a shell gets partition 4.
    let mut t = scanning_on(BSD, "stick-three", "lovelace", None, vec!["exit 1: bko-holt store: it can't be read\n".into()], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[P, Reply::Shell]]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    let flat = ui.flat(s::MACHINE_TITLE, 0);
    assert!(flat.contains("Looking for backups on this stick failed, so there may be some all the same: "), "{flat}");
    assert_eq!(stores_calls(&t).last().unwrap(), "release");
}

#[test]
fn the_freebsd_stick_offers_no_look_again_for_a_drive_it_never_looks_at() {
    let stick = drive_stick(&lovelace_drive("BKOBACKUP", "WX12", "ext4", ID));
    let mut t = scanning_on(BSD, "stick-three", "lovelace", Some(stick), vec![nothing_found()], lovelace_only());
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let flat = ui.flat(s::DRIVE_TITLE, 0);
    assert!(flat.contains("this stick can't look for backups on other drives.") && flat.contains("mount it there"), "{flat}");
    assert!(!flat.contains("Look again"), "{flat}");
}

#[test]
fn the_pipes_end_gives_the_freebsd_stick_back_too() {
    let mut t = on_the_stick(vec![slice4_doc()]);
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, P, Reply::Quit]]));
    t.app.run(&mut ui);
    crate::pipe::run::end(&mut t.app);
    assert_eq!(stores_calls(&t).last().unwrap(), "release", "the chosen repository's too");
}

/// The other BSDs' sticks have no backups of their own: nothing looks.
#[test]
fn another_bsds_stick_looks_for_nothing() {
    for os in [Os::OpenBsd, Os::NetBsd, Os::DragonFly, Os::Illumos] {
        let mut t = scanning_on(Where { os, ssh: false, serial: false }, "stick-missing", "shared", None, vec![slice4_doc()], vec![]);
        if let Some(store) = t.app.looker() {
            // (This test's system has a bko-store: only that one counts.)
            assert!(!store.stick_only(), "{os:?}");
        }
        assert!(!t.app.stick_mounted);
        t.app.release_at_end();
        assert!(stores_calls(&t).is_empty(), "{os:?}");
    }
}
