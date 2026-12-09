//! Backups found on this computer's disks (scan.rs; docs/design/backup-store.md):
//! the list before Type a location's field, a choice of it opened as its
//! repository, an old stick's folder that can't be chosen, Type an address
//! and back to the list, and a typed machine folder taken as its repo/.

use super::*;

const ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";

fn scan_doc() -> String {
    format!(
        r#"{{"format":"bko-store-scan","schema":1,"stores":[{{"device":"/dev/sdb4","fstype":"btrfs","label":"BKOBACKUP","top":"/run/bko-store/sdb4","mounted_here":true,
"disk":{{"name":"/dev/sdb","model":"WD Elements 25A3","serial":"WX12","size_bytes":4000787030016,"tran":"usb"}},
"machines":[{{"id":"{ID}","layout":"store","repo":"/run/bko-store/sdb4/backotter/machines/{ID}/repo","hostname":"lovelace","os":"Debian GNU/Linux 13 (trixie)","finished":true,"backups":2,"checked":1,"newest":"2026-11-22T01:00:00Z","newest_checked":"2026-11-21T01:00:00Z"}},
{{"id":"root-1234","layout":"old-stick","repo":"/run/bko-store/sdb4/backups/machines/root-1234/repo","hostname":"babbage","os":"Fedora 45","finished":true,"backups":3,"checked":null,"newest":null}}]}}],"skipped":[]}}"#
    )
}

/// The fake system, with bko-store on PATH answering DOC.
struct Scanning(Fake, String);

impl Sys for Scanning {
    fn start(&mut self, c: Cmd) -> Box<dyn sys::Job> {
        if c.prog.ends_with(scan::PROGRAM) {
            self.0.seen.borrow_mut().ran.push((c.line(), c.env.clone(), None));
            return Box::new(Ready(ok(self.1.clone().into_bytes())));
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
    fn start_load(&mut self, c: Cmd, how: sys::How, e: &Path, s: &Path) -> Result<Box<dyn sys::Running>, String> {
        self.0.start_load(c, how, e, s)
    }
    fn attach(&mut self, e: &Path, s: &Path) -> Result<Box<dyn sys::Running>, String> {
        self.0.attach(e, s)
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
}

/// A stick with no settings (Type a location by itself), its scan
/// answering DOC, rustic-bko answering the `shared` fixture (lovelace and
/// babbage).
fn scanning(doc: String) -> T {
    let t = tt("stick-missing", "shared");
    let base = t.base.0.clone();
    let fake = Fake {
        base: base.clone(),
        holt: "stick-missing".into(),
        version: None,
        no_fit: false,
        stick: None,
        rustic: "shared".into(),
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
    let app = App::new(Box::new(Scanning(fake, doc)), Session::new(&base).unwrap(), Opts { holt: None, rustic: "rustic-bko".into(), dry_run: false }, LINUX);
    T { app, seen: t.seen, base: t.base }
}

#[test]
fn a_backup_found_on_a_disk_is_opened_as_its_repository() {
    let mut t = scanning(scan_doc());
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let found = ui.text(s::FOUND_TITLE, 0);
    let flat = ui.flat(s::FOUND_TITLE, 0);
    assert!(flat.contains("its BACKOTTER partition, which holds its settings, is missing."), "{found}");
    assert!(flat.contains("Backups found on this computer's disks:"), "{found}");
    assert!(found.contains("lovelace: 2 backups, newest 22 Nov 2026; 4.00 TB WD"), "{found}");
    assert!(found.contains("babbage: in a stick's old layout"), "{found}");
    assert!(found.contains("< Type an address >") && !found.contains("< Back >"), "the first screen: no Back");
    let r = ran(&t);
    assert!(r.iter().any(|l| l.ends_with("bko-store scan --json")), "{r:?}");
    let repo = format!("/run/bko-store/sdb4/backotter/machines/{ID}/repo");
    assert!(r.iter().any(|l| l.contains("rustic-bko") && l.contains(&repo)), "the machine's repository is opened: {r:?}");
    assert_eq!(t.app.host.as_deref(), Some("lovelace"), "its hostname, so no Which machine? (the repository has two)");
    assert!(!ui.titles().iter().any(|x| x == "Which machine?"), "{:?}", ui.titles());
    let snap = ui.text("Which backup?", 0);
    assert!(snap.contains("lovelace's backups, newest first:"), "{snap}");
    ui.golden(s::FOUND_TITLE, 0, "found");
}

#[test]
fn an_old_sticks_folder_is_listed_but_not_chosen_and_typing_comes_back_to_the_list() {
    let mut t = scanning(scan_doc());
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(1), B(B_TYPE_ADDRESS), B(B_FOUND), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let n = ui.notice(s::FOUND_TITLE, 0);
    assert!(n.contains("old layout"), "{n}");
    let input = ui.text(s::LOCATION_TITLE, 0);
    assert!(input.contains("< Found backups >") && input.contains("[      "), "{input}");
    assert_eq!(ui.titles().iter().filter(|x| *x == s::FOUND_TITLE).count(), 3, "{:?}", ui.titles());
    assert_eq!(ran(&t).iter().filter(|l| l.contains("bko-store")).count(), 1, "looked for once a session");
    assert!(t.app.location.is_none());
}

#[test]
fn nothing_found_or_an_answer_it_cant_read_is_the_field_alone() {
    for doc in [r#"{"format":"bko-store-scan","schema":1,"stores":[],"skipped":[]}"#.to_string(), "not json".to_string(), r#"{"format":"bko-store-scan","schema":9}"#.to_string()] {
        let mut t = scanning(doc.clone());
        let mut ui = Shots::new(script(&[&start(), &[P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        assert_eq!(ui.titles(), [s::LOCATION_TITLE], "{doc}");
        assert!(!ui.text(s::LOCATION_TITLE, 0).contains("Found backups"), "{doc}");
    }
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
    let mut t = scanning(scan_doc());
    let mut ui = Shots::new(script(&[&start(), &[P, Pick(0), Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let repo = format!("/run/bko-store/sdb4/backotter/machines/{ID}/repo");
    t.app.release_stores();
    let r = ran(&t);
    assert!(r.iter().any(|l| l.ends_with(&format!("bko-store release --keep {repo}"))), "{r:?}");
    assert!(t.app.found.is_none(), "looked for again if Type a location comes back");
    assert_eq!(t.app.rescan_pick.as_deref(), Some(repo.as_str()));
    // Looked for again: the row chosen is chosen again.
    t.app.found_pick = None;
    let mut ui = Shots::new(script(&[&[P, Reply::Quit]]));
    t.app.step = Step::Location;
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(t.app.found_pick, Some(0));
    assert_eq!(ran(&t).iter().filter(|l| l.ends_with("bko-store scan --json")).count(), 2);
    // A typed address: nothing kept.  A session that didn't look: nothing run.
    t.app.location = repo::place("sftp://nas.local/srv/backotter/machines/x/repo");
    t.app.release_stores();
    assert!(ran(&t).last().is_some_and(|l| l.ends_with("bko-store release")), "{:?}", ran(&t));
    let n = ran(&t).len();
    t.app.release_stores();
    assert_eq!(ran(&t).len(), n);
}
