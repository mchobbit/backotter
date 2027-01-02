//! The app's flows on the scripted Ui and a fake system (rescue-tui.md,
//! "Testing", App logic): each screen's way on, Back from each, every
//! failure path here, the secrets' files, the dry-run lock; and golden
//! screens of each screen at 80x24 (`tests/screens/app-*.txt`) and plain
//! mode's transcripts (`tests/screens/app-plain-*.txt`), under
//! BKO_RESCUE_GOLDEN as the widgets' goldens are.
//!
//! The fake system answers from testvm/rescue's fixtures: bko-holt from
//! a scenario's recorded calls (`scenarios/stick-*`), rustic-bko from
//! `rustic/NAME` (make-app-fixtures.py), so the pty runs and these see
//! the same documents.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::*;
use crate::plain::tests::FakeLine;
use crate::plain::Plain;
use crate::screen::Canvas;
use crate::term::out::Lines;
use crate::testkit::golden;
use crate::ui::{Reply, Scripted};
use crate::widgets::Dialog;

const FIX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../testvm/rescue");
const PASSWORD: &[u8] = b"correct horse";
const WORDS: &[u8] = b"legal winner thank year wave sausage worth useful legal winner thank yellow";

fn fixture(rel: &str) -> Vec<u8> {
    let p = format!("{FIX}/{rel}");
    fs::read(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// An api document V with `fit_per_disk` in its features, as a bko-holt
/// with `--fit SRC=...` (RT10n) writes it; anything else as it is.
fn with_fit(v: Vec<u8>) -> Vec<u8> {
    let t = String::from_utf8_lossy(&v).to_string();
    if t.contains("fit_per_disk") || !t.contains("\"features\":[") {
        return v;
    }
    t.replacen("\"features\":[", "\"features\":[\"fit_per_disk\",", 1).into_bytes()
}

/// A Restore's load: its command line, its environment's additions, how
/// it was started.
type Started = (String, Vec<(String, String)>, sys::How);

/// A command line, its environment's additions, its stdin.
type Ran = (String, Vec<(String, String)>, Option<Vec<u8>>);

/// What the fake system saw.
#[derive(Default)]
struct Seen {
    ran: Vec<Ran>,
    shells: usize,
    /// The password files rustic-bko was given, with their mode.
    password_files: Vec<(PathBuf, u32)>,
    reachable: VecDeque<bool>,
    layouts: Vec<String>,
    /// The layout on the console, by ckbcomp's arguments for the map
    /// loadkeys loaded last; `half` after a loadkeys that failed.
    console: String,
    /// The layouts, by those arguments, ckbcomp can't compile, and those
    /// loadkeys fails on half way.
    no_compile: Vec<&'static str>,
    no_load: Vec<&'static str>,
    /// What start_load gives in place of a load.
    no_start: Option<sys::NotStarted>,
    /// systemd runs here (`new_unit`, systemctl), and what `systemctl
    /// show` says, a question each.
    systemd: Option<VecDeque<String>>,
    /// run.json as it was when each of the Restore's loads was started.
    run_json: Vec<String>,
    /// The unit each load followed was said to run in.
    attached: Vec<Option<String>>,
    /// bko-holt isn't found for this many lookups (then it is: the
    /// shell fixed PATH).
    holt_hidden: usize,
    /// The scenario calls that answered `load`, in order.
    loads: Vec<String>,
    /// The plans' `problems`, in place of the scenario's, where it has any.
    problems: Option<&'static str>,
    /// The Restore's loads: (command line, its environment, how), in order.
    started: Vec<Started>,
    /// The pids SIGTERM went to.
    terms: Vec<u32>,
    /// The pid of the load started last, from its events' start.
    load_pid: Option<u64>,
    /// The system says no pid for a load it starts (systemctl's no answer).
    no_main_pid: bool,
    /// A load says nothing (it still reads the layout).
    silent: bool,
    /// What a load does in place of the scenario's: these events and exit
    /// 1, or it doesn't start.
    load_says: Option<Result<Vec<u8>, String>>,
    /// What the next loads do in place of the scenario's, in order: these
    /// events and this exit (None: the scenario's).
    next_say: VecDeque<Option<(String, i32)>>,
    /// bko-holt's lock, when not the load's own (a lock naming another).
    lock: Option<String>,
    /// Paths that are there (the stick's partition).
    exists: Vec<PathBuf>,
    /// Restarts and power offs run.
    offs: Vec<String>,
    /// Each load's --luks-header-dir, in order (None: it had none).
    header_dirs: Vec<Option<String>>,
    /// Each load's `--wipe-secret` files (holt_args), left out of the match.
    wipe_secrets: Vec<Vec<String>>,
    /// The stick's partition's room, statvfs's (free, cluster), when not
    /// 1 GiB in 4 KiB clusters; with `room_unread`, none can be read.
    room: Option<(u64, u64)>,
    room_unread: bool,
    /// The partitions the kernel lists, with their FAT identity
    /// (pending.rs; docs/design/rescue-ram.md, L2).
    parts: Vec<(PathBuf, pending::FatId)>,
    /// The copy made at boot's source.json, when there is one.
    source: Option<String>,
    /// mount, or umount, fails.
    mount_fails: bool,
    umount_fails: bool,
    /// The partitions as they are once mount runs (a stick swapped
    /// between the check and the mount).
    parts_on_mount: Option<Vec<(PathBuf, pending::FatId)>>,
    /// ssh-keyscan's output (None: it finds nothing, exit 1).
    scan: Option<Vec<u8>>,
    /// /etc/ssh/ssh_known_hosts, when the fake has one.
    global_known: Option<Vec<u8>>,
    /// rustic-bko's ssh checks host keys strictly against the fake's
    /// known_hosts (`Fake::known_hosts`).
    strict: bool,
    /// The server takes only a key: rustic-bko without OPENDAL_KEY is
    /// refused.
    needs_key: bool,
    /// The rest-server wants a login: rustic-bko finds no repository but
    /// at this address, from its environment (`Cmd::repo_file`).
    rest_address: Option<String>,
    /// `ssh-keygen -y` can't read the key without a passphrase.
    key_has_passphrase: bool,
    /// The key files `ssh-keygen -y` was given: path, mode, bytes.
    keys_checked: Vec<(PathBuf, u32, Vec<u8>)>,
    /// Links `real_path` resolves (udev's `/dev/disk/by-uuid/UUID`).
    links: Vec<(PathBuf, PathBuf)>,
    /// Review's plans (a load with `--only-disk`) as this makes them of
    /// the scenario's: its argument, how many came before.
    review_plan: Option<fn(usize, String) -> String>,
    review_plans: usize,
    /// Every plan problem as this makes it of the scenario's (what another
    /// bko-holt would say).
    problem: Option<fn(&mut Value)>,
    /// The processes that are there (`alive`), each with its start time
    /// (`proc_start`; None: it can't be read).
    procs: Vec<(u32, Option<&'static str>)>,
    /// What a load attached to (an earlier bko-rescue's) still writes
    /// after what its events file holds; `!gone PID` among them: that
    /// process ends there, between two looks.
    to_come: Vec<String>,
    /// What happens before each look at run.json, one a look, in order.
    on_look: VecDeque<OnLook>,
    /// Events a load writes besides its recorded ones: each before the
    /// first line that has the text named with it.
    besides: Vec<(&'static str, String)>,
    /// The same for every load before Review's.
    disks_plan: Option<fn(usize, String) -> String>,
    /// The status documents as this makes them of the scenario's (recorded
    /// before `marks.snapshot`).
    status: Option<fn(String) -> String>,
    /// The same for Try again's alone (with `--only-disk`).
    try_status: Option<fn(String) -> String>,
    /// The next status documents, in turn, each as this makes it; then as
    /// recorded.
    next_status: VecDeque<Box<dyn Fn(String) -> String>>,
    /// Loads the scenario has no call for: the argv, and the call (SCENARIO/
    /// CALL) that answers it.
    more: Vec<(String, &'static str)>,
    /// bko-holt's log (`Sys::file_mark`), in the RUN_DIR that its api
    /// document names, which each load makes longer.
    load_log: Option<(u64, u64, u64)>,
    /// What the next looks at it find instead, in order.
    log_looks: VecDeque<Option<(u64, u64, u64)>>,
}

/// Something another bko-rescue does while the app looks on.
type OnLook = Box<dyn FnOnce(&RefCell<Seen>)>;

/// ssh-keyscan's answer for nas.local, as OpenSSH 10 writes it.
const SCAN: &[u8] = b"# nas.local:22 SSH-2.0-OpenSSH_10.0p2 Debian-7+deb13u4\n\
nas.local ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQC5IpCnbgmGbV\n\
nas.local ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlz\n\
nas.local ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIE7/zRGVYVVYlPbBrBwPOFYV\n";
const NAS_ED25519: &str = "nas.local ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIE7/zRGVYVVYlPbBrBwPOFYV";
const FINGERPRINT: &str = "SHA256:Xm3q9V0b6kTq2r1cJ8YwZ4hL5dN7pF0sA2uE9gK1oRw";

struct Fake {
    base: PathBuf,
    holt: String,
    /// bko-holt's answers to --version and stick, when not the scenario's.
    version: Option<String>,
    /// Its api document as written: the recorded ones are from before
    /// RT10n, so `fit_per_disk` is added to their features unless this is
    /// set (a stick whose bko-holt has no `--fit`).
    no_fit: bool,
    stick: Option<String>,
    rustic: String,
    /// rustic-bko's `cat config`, when not the fixture's.
    config: Option<Vec<u8>>,
    seen: Rc<RefCell<Seen>>,
    tools: Vec<&'static str>,
    /// The scenario bko-holt's `load` calls are answered from (RT12), by
    /// their argv as fake-bko-holt answers them, and its `stick --copy`
    /// (the layout, written to OUT).
    disks: String,
    /// Calls answered in turn, as fake-bko-holt's FAKE_BKO_HOLT_STATE does:
    /// the first matching one not answered yet, then the last again.
    in_turn: bool,
    /// `stick --copy`'s exit and document, when not the scenario's (its
    /// OUT is still written, with stick-layouts' dump).
    copy: Option<(i32, String)>,
    /// `luks-headers`' answer: these files written to DIR as bko-holt
    /// writes them, and its document; or an exit and a document of its
    /// own (DIR not made).
    luks: Option<Luks>,
    /// `snapshot-layout`'s answer (open question 15): asked only when the
    /// api document lists it (`version`), else a call panics.
    snaplayout: Option<SnapAns>,
    /// rustic-bko's `snapshots --json`, when not the fixture's.
    snapshots: Option<Vec<u8>>,
    /// The plans' `tokens`, in place of the scenario's (`[]`).
    tokens: Option<&'static str>,
    /// The plans' `keys`, in place of lovelace's one group (`LOVELACE_KEYS`).
    keys: Option<&'static str>,
}

/// lovelace's plans' `keys`, as recorded: cryptroot and cryptsrv, one group.
const LOVELACE_KEYS: &str = r#"[{"group": "cryptroot", "kind": "luks", "names": ["cryptroot", "cryptsrv"], "devices": ["sda3", "sdb1"], "holds": ["/", "/srv"], "unlock": "passphrase", "given": false, "new_ok": true, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": true}]"#;

#[derive(Clone)]
enum Luks {
    Files(Vec<(String, Vec<u8>)>),
    Says(i32, String),
}

#[derive(Clone)]
enum SnapAns {
    /// Exit 0: this layout written to OUT, the document bko-holt writes
    /// for the snapshot and machine asked, keeping N headers.
    Own(Vec<u8>, u64),
    /// Exit 0, a document of its own (OUT still written with this).
    Odd(Vec<u8>, String),
    /// An exit and a document; OUT not written.
    Says(i32, String),
}

/// A scenario's events file as fake-bko-holt streams it: its lines but
/// comments, `sleep` and `delay`.
fn event_lines(b: &[u8]) -> VecDeque<String> {
    String::from_utf8_lossy(b)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("sleep ") && !l.starts_with("delay "))
        .map(str::to_string)
        .collect()
}

/// A Restore's load, from a scenario's call: its events a few lines a
/// look, its exit once they are all read; a stop ends it as bko-holt's
/// does (stopping, end 5).
struct FakeLoad {
    lines: VecDeque<String>,
    exit: Option<i32>,
    stderr: Vec<u8>,
    seen: Rc<RefCell<Seen>>,
    pid: Option<u32>,
    detached: bool,
}

impl sys::Running for FakeLoad {
    fn read(&mut self, buf: &mut Vec<u8>, _max: usize) -> bool {
        if self.seen.borrow().silent {
            return true;
        }
        for _ in 0..25 {
            match self.lines.pop_front() {
                Some(l) if l.starts_with("!gone ") => {
                    let pid: u32 = l[6..].parse().unwrap();
                    self.seen.borrow_mut().procs.retain(|(p, _)| *p != pid);
                    break;
                }
                Some(l) => {
                    buf.extend_from_slice(l.as_bytes());
                    buf.push(b'\n');
                }
                None => break,
            }
        }
        self.lines.is_empty()
    }
    fn ended(&mut self, _pid: Option<u32>) -> Option<Option<i32>> {
        self.lines.is_empty().then_some(self.exit)
    }
    fn pid(&self) -> Option<u32> {
        self.pid
    }
    fn term(&mut self, pid: u32) -> bool {
        self.seen.borrow_mut().terms.push(pid);
        self.lines.clear();
        self.lines.push_back(r#"{"event":"stopping","signal":"SIGTERM"}"#.into());
        self.lines.push_back(r#"{"event":"end","exit":5,"stopped":true,"secs":1.0}"#.into());
        self.exit = Some(5);
        true
    }
    fn stderr(&self) -> Vec<u8> {
        self.stderr.clone()
    }
    fn detached(&self) -> bool {
        self.detached
    }
    fn kill(&mut self) {
        self.lines.clear();
        self.exit = None;
    }
}

/// Copy a tree (the stick's partition, as a mount showed it).
fn copy_tree(from: &Path, to: &Path) {
    let Ok(rd) = fs::read_dir(from) else { return };
    fs::create_dir_all(to).unwrap();
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_tree(&p, &to.join(e.file_name()));
        } else {
            fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

/// The first call (by name) in scenario directory DIR whose argv matches
/// A, as fake-bko-holt picks one without a state file.
fn find_call(dir: &str, a: &[String]) -> Option<PathBuf> {
    let mut calls: Vec<PathBuf> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.join("argv").is_file()).collect();
    calls.sort();
    calls.into_iter().find(|c| {
        let want: Vec<String> = fs::read_to_string(c.join("argv")).unwrap().lines().map(str::to_string).collect();
        want.len() == a.len() && want.iter().zip(a).all(|(w, x)| glob(w.as_bytes(), x.as_bytes()))
    })
}

/// fnmatch's `*` and `?`, as fake-bko-holt matches a call's argv.
fn glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => glob(&p[1..], s) || (!s.is_empty() && glob(p, &s[1..])),
        (Some(b'?'), Some(_)) => glob(&p[1..], &s[1..]),
        (Some(a), Some(b)) if a == b => glob(&p[1..], &s[1..]),
        _ => false,
    }
}

/// bko-holt's log, as the fake has it.
const FAKE_LOG: &str = "==== bko-holt load /run/bko-rescue/layout.json --json --through close\n# ---- partition ----\nwipefs --all /dev/vdb\n";


struct Ready(Output);

impl sys::Job for Ready {
    fn poll(&mut self) -> Option<Output> {
        Some(self.0.clone())
    }
    fn kill(&mut self) {}
}

fn ok(stdout: Vec<u8>) -> Output {
    Output { code: Some(0), stdout, ..Output::default() }
}

impl Fake {
    /// The api document it answers --version with.
    fn api_doc(&self) -> Vec<u8> {
        self.version.clone().map(String::into_bytes).unwrap_or_else(|| fixture(&format!("scenarios/{}/01-version/stdout", self.holt)))
    }
    /// The features that lists.
    fn api_features(&self) -> Vec<String> {
        let v = self.api_doc();
        let v = if self.no_fit { v } else { with_fit(v) };
        let doc = std::str::from_utf8(&v).ok().and_then(|t| crate::json::parse(t.trim()).ok());
        doc.map(|d| d.arr_at(&["features"]).iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    }

    /// The first flag of A a bko-holt with these features would refuse as
    /// an unknown argument, by bko-holt's history (holt-json.md's open
    /// question 50: a bko-holt listing a later feature had the flag
    /// already), as fake-bko-holt's `refused_flag`.
    fn refused_flag(&self, a: &[String]) -> Option<String> {
        let f = self.api_features();
        let has = |names: &[&str]| names.iter().any(|n| f.iter().any(|x| x == n));
        a.iter().enumerate().find_map(|(i, x)| {
            let ok = match x.as_str() {
                "--ssh-key" => has(&["ssh_key"]),
                "--repo-file" => has(&["repo_file"]),
                "--wipe-secret" => has(&["wipe_secret", "stick_boot_default"]),
                "--only-disk" => has(&["only_disk", "open_stage", "fit_per_disk"]),
                "--fit" => has(&["fit_per_disk"]) && (!a.get(i + 1).is_some_and(|v| v.ends_with("=fill-lv")) || has(&["fit_fill_lv"])),
                _ => true,
            };
            (!ok).then(|| x.clone())
        })
    }

    fn answer(&mut self, c: &Cmd, stdin: Option<&[u8]>) -> Output {
        let prog = c.prog.file_name().unwrap().to_string_lossy().to_string();
        let a: Vec<String> = c.args.iter().map(|x| x.to_string_lossy().to_string()).collect();
        if prog == "bko-holt" && a[0] != "--version" {
            if let Some(flag) = self.refused_flag(&a) {
                panic!("fake: this bko-holt's api lists nothing that takes {flag}, so it refuses it as an unknown argument: {a:?}");
            }
        }
        match prog.as_str() {
            "bko-holt" => match a[0].as_str() {
                "--version" => {
                    let v = self.api_doc();
                    ok(if self.no_fit { v } else { with_fit(v) })
                }
                "stick" if a.get(1).map(String::as_str) == Some("--copy") && self.copy.is_some() => {
                    let (code, doc) = self.copy.clone().unwrap();
                    write_new(Path::new(&a[3]), &fixture("scenarios/stick-layouts/03-copy/out")).unwrap();
                    Output { code: Some(code), stdout: doc.into_bytes(), ..Output::default() }
                }
                "stick" if a.get(1).map(String::as_str) == Some("--copy") => {
                    // The layout's copy: the disks scenario's recorded
                    // call, else the stick's (a refusal), writing its OUT.
                    for scen in [self.disks.clone(), self.holt.clone()] {
                        if let Some(c) = find_call(&format!("{FIX}/scenarios/{scen}"), &a) {
                            if let Ok(b) = fs::read(c.join("out")) {
                                write_new(Path::new(&a[3]), &b).unwrap();
                            }
                            let code = fs::read_to_string(c.join("exit")).ok().and_then(|x| x.trim().parse().ok()).unwrap_or(0);
                            return Output { code: Some(code), stdout: fs::read(c.join("stdout")).unwrap_or_default(), ..Output::default() };
                        }
                    }
                    Output { code: Some(98), stderr: format!("fake: no stick --copy call matches {a:?}").into_bytes(), ..Output::default() }
                }
                "stick" => {
                    let doc = self.stick.clone().map(String::into_bytes).unwrap_or_else(|| fixture(&format!("scenarios/{}/02-stick/stdout", self.holt)));
                    let state_ok = String::from_utf8_lossy(&doc).contains(r#""state":"ok","partition""#);
                    Output { code: Some(if state_ok { 0 } else { 1 }), stdout: doc, ..Output::default() }
                }
                "recovery-words" => {
                    let typed = String::from_utf8_lossy(stdin.unwrap_or(b"")).to_string();
                    for call in ["03-recovery-good", "04-recovery-unknown", "05-recovery-checksum", "06-recovery-count"] {
                        let want = String::from_utf8(fixture(&format!("scenarios/stick-three/{call}/stdin"))).unwrap();
                        if want.split_whitespace().eq(typed.split_whitespace()) {
                            let out = fixture(&format!("scenarios/stick-three/{call}/stdout"));
                            if call == "03-recovery-good" {
                                write_new(Path::new(&a[1]), &fixture(&format!("scenarios/stick-three/{call}/out"))).unwrap();
                                return ok(out);
                            }
                            return Output { code: Some(1), stdout: out, ..Output::default() };
                        }
                    }
                    Output { code: Some(2), stderr: b"no such words".to_vec(), ..Output::default() }
                }
                "luks-headers" => match self.luks.clone() {
                    Some(Luks::Files(files)) => {
                        let dir = PathBuf::from(&a[2]);
                        assert!(!dir.exists(), "DIR is new: {a:?}");
                        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
                        let version = crate::json::parse(&String::from_utf8(fixture(&format!("scenarios/{}/01-version/stdout", self.holt))).unwrap()).unwrap().get_str("version").unwrap().to_string();
                        let snap = a.iter().position(|x| x == "--snapshot").map(|i| a[i + 1].clone()).unwrap_or_else(|| "latest".into());
                        let rows: Vec<String> = files
                            .iter()
                            .map(|(f, b)| {
                                let p = dir.join(f);
                                write_new(&p, b).unwrap();
                                format!(r#"{{"device":"vda5","label":null,"file":"{f}","path":"{}","from":"{snap}:/.bko-holt/luks-headers/{f}","bytes":{},"sha256":"{}"}}"#, p.display(), b.len(), "ab".repeat(32))
                            })
                            .collect();
                        let doc = format!(
                            r#"{{"format":"bko-holt-luks-headers","schema":1,"version":"{version}","generated":"2026-11-26T10:00:00Z","dry_run":false,"layout":"{}","dir":"{}","snapshot":"{snap}","repo_dir":"/.bko-holt/luks-headers","headers":[{}]}}"#,
                            a[1],
                            a[2],
                            rows.join(",")
                        );
                        ok(format!("{doc}\n").into_bytes())
                    }
                    Some(Luks::Says(code, doc)) => Output { code: Some(code), stdout: doc.into_bytes(), ..Output::default() },
                    None => panic!("a luks-headers call for a layout that kept none: {a:?}"),
                },
                "snapshot-layout" => {
                    let arg = |f: &str| a.iter().position(|x| x == f).map(|i| a[i + 1].clone());
                    let version = crate::json::parse(&String::from_utf8(fixture(&format!("scenarios/{}/01-version/stdout", self.holt))).unwrap()).unwrap().get_str("version").unwrap().to_string();
                    let out = PathBuf::from(&a[1]);
                    assert!(!out.exists(), "OUT is new: {a:?}");
                    match self.snaplayout.clone() {
                        Some(SnapAns::Own(body, n)) => {
                            write_new(&out, &body).unwrap();
                            let snap = arg("--snapshot").unwrap();
                            let id = arg("--install-id").unwrap_or_else(|| "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90".into());
                            let doc = format!(
                                r#"{{"format":"bko-holt-snapshot-layout","schema":1,"version":"{version}","generated":"2026-11-26T10:00:00Z","dry_run":false,"snapshot":"{snap}","from":"{snap}:/.bko-holt/system.json","install_id":"{id}","sequence":40,"written":null,"out":"{}","bytes":{},"sha256":"{}","system_sha256":"{}","luks_headers":{n}}}"#,
                                out.display(),
                                body.len(),
                                "ab".repeat(32),
                                "cd".repeat(32)
                            );
                            ok(format!("{doc}\n").into_bytes())
                        }
                        Some(SnapAns::Odd(body, doc)) => {
                            write_new(&out, &body).unwrap();
                            ok(doc.replace("VERSION", &version).into_bytes())
                        }
                        Some(SnapAns::Says(code, doc)) => Output { code: Some(code), stdout: doc.replace("VERSION", &version).into_bytes(), ..Output::default() },
                        None => panic!("a snapshot-layout call from a bko-holt whose api doesn't list it: {a:?}"),
                    }
                }
                "report-bug" => {
                    let unredacted = a.contains(&"--no-redact".to_string());
                    let text = if unredacted { "NOT redacted\n" } else { "a redacted report\nhost-1\n" };
                    write_new(Path::new(&a[2]), text.as_bytes()).unwrap();
                    ok(b"Wrote it.\n".to_vec())
                }
                "load" => match self.call_seen(&a) {
                    Some(c) => {
                        let code = fs::read_to_string(c.join("exit")).ok().and_then(|x| x.trim().parse().ok()).unwrap_or(0);
                        let mut stdout = fs::read(c.join("stdout")).unwrap_or_default();
                        if let Some(t) = self.tokens {
                            stdout = String::from_utf8(stdout).unwrap().replace("\"tokens\":[]", &format!("\"tokens\":{t}")).into_bytes();
                        }
                        if let Some(k) = self.keys {
                            stdout = String::from_utf8(stdout).unwrap().replace(LOVELACE_KEYS, k).into_bytes();
                        }
                        if let Some(p) = self.seen.borrow().problems {
                            let t = String::from_utf8(stdout).unwrap();
                            stdout = match (t.split_once("\"problems\": [{"), t.split_once("}], \"notes\"")) {
                                (Some((a, _)), Some((_, b))) => format!("{a}\"problems\": [{p}], \"notes\"{b}"),
                                _ => t,
                            }
                            .into_bytes();
                        }
                        let mut seen = self.seen.borrow_mut();
                        if let Some(f) = seen.problem {
                            let mut v = crate::json::parse(&String::from_utf8(stdout).unwrap()).unwrap();
                            v.get_mut("problems").and_then(Value::as_array_mut).into_iter().flatten().for_each(f);
                            stdout = v.compact().into_bytes();
                        }
                        if let (Some(f), true) = (seen.review_plan, a.iter().any(|x| x == "--only-disk")) {
                            stdout = f(seen.review_plans, String::from_utf8(stdout).unwrap()).into_bytes();
                            seen.review_plans += 1;
                        }
                        if let (Some(f), false) = (seen.disks_plan, a.iter().any(|x| x == "--only-disk")) {
                            stdout = f(0, String::from_utf8(stdout).unwrap()).into_bytes();
                        }
                        if let (Some(f), true) = (seen.status, a.windows(2).any(|w| w == ["--only", "status"])) {
                            stdout = f(String::from_utf8(stdout).unwrap()).into_bytes();
                        }
                        if let (Some(f), true) = (seen.try_status, a.windows(2).any(|w| w == ["--only", "status"]) && a.iter().any(|x| x == "--only-disk")) {
                            stdout = f(String::from_utf8(stdout).unwrap()).into_bytes();
                        }
                        if a.windows(2).any(|w| w == ["--only", "status"]) {
                            if let Some(f) = seen.next_status.pop_front() {
                                stdout = f(String::from_utf8(stdout).unwrap()).into_bytes();
                            }
                        }
                        Output { code: Some(code), stdout, ..Output::default() }
                    }
                    None => Output { code: Some(98), stderr: format!("fake: no call of {} matches {a:?}", self.disks).into_bytes(), ..Output::default() },
                },
                _ => Output { code: Some(2), ..Output::default() },
            },
            "ssh-keyscan" => match self.seen.borrow().scan.clone() {
                Some(b) => ok(b),
                None => Output { code: Some(1), ..Output::default() },
            },
            "ssh-keygen" if a[0] == "-F" => {
                let file = PathBuf::from(&a[3]);
                let text = if file == Path::new(hostkey::GLOBAL) { self.seen.borrow().global_known.clone().unwrap_or_default() } else { fs::read(&file).unwrap_or_default() };
                let mut out = String::new();
                for (i, l) in String::from_utf8_lossy(&text).lines().enumerate() {
                    if l.split_whitespace().next().is_some_and(|n| n.split(',').any(|x| x == a[1])) {
                        out.push_str(&format!("# Host {} found: line {} \n{l}\n", a[1], i + 1));
                    }
                }
                Output { code: Some(if out.is_empty() { 1 } else { 0 }), stdout: out.into_bytes(), ..Output::default() }
            }
            "ssh-keygen" if a[0] == "-l" => {
                let line = fs::read_to_string(&a[4]).unwrap();
                assert!(line.ends_with('\n') && line.lines().count() == 1, "one key: {line:?}");
                let host = line.split_whitespace().next().unwrap();
                ok(format!("256 {FINGERPRINT} {host} (ED25519)\n").into_bytes())
            }
            "ssh-keygen" if a[0] == "-y" => {
                assert_eq!(a[1..4], ["-P", "", "-f"], "never a passphrase but the empty one");
                let f = PathBuf::from(&a[4]);
                let mode = fs::metadata(&f).map(|m| m.permissions().mode() & 0o777).unwrap_or(0);
                let mut seen = self.seen.borrow_mut();
                seen.keys_checked.push((f.clone(), mode, fs::read(&f).unwrap_or_default()));
                if seen.key_has_passphrase {
                    return Output { code: Some(255), stderr: b"Load key: incorrect passphrase supplied to decrypt private key\n".to_vec(), ..Output::default() };
                }
                ok(b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGNsaWVudA== root@x\n".to_vec())
            }
            "rustic-bko" => {
                let env: BTreeMap<String, String> = c.env.iter().cloned().collect();
                if let Some(ep) = env.get("OPENDAL_ENDPOINT") {
                    assert_eq!(a[1], "opendal:sftp", "{a:?}");
                    let host = ep.strip_prefix("ssh://").and_then(|h| h.rsplit_once(':')).map(|(h, _)| h.to_string()).unwrap();
                    let (strict, needs_key) = (self.seen.borrow().strict, self.seen.borrow().needs_key);
                    let known = self.known_hosts().and_then(|k| fs::read_to_string(k).ok()).unwrap_or_default();
                    if strict && !known.lines().any(|l| l.split_whitespace().next() == Some(host.as_str())) {
                        let e = format!("failed to connect to the remote host: No ED25519 host key is known for {host} and you have requested strict checking.\nHost key verification failed.\n");
                        return Output { code: Some(1), stderr: e.into_bytes(), ..Output::default() };
                    }
                    if needs_key && !env.get("OPENDAL_KEY").is_some_and(|k| Path::new(k).is_file()) {
                        let e = format!("failed to connect to the remote host: root@{host}: Permission denied (publickey,password).\n");
                        return Output { code: Some(1), stderr: e.into_bytes(), ..Output::default() };
                    }
                }
                if let Some(want) = self.seen.borrow().rest_address.clone() {
                    let given = c.repo_file.as_ref().map(|f| {
                        assert_eq!(fs::metadata(f).unwrap().permissions().mode() & 0o777, 0o600);
                        fs::read_to_string(f).unwrap()
                    });
                    assert_eq!(given.is_some(), !a.contains(&"--repository".to_string()), "{a:?}");
                    if given != Some(want) {
                        // As rustic-bko says of a 401 (its REST backend).
                        return Output { code: Some(1), stderr: b"error: No repository config file found for `rest:http://REDACTED`.\n".to_vec(), ..Output::default() };
                    }
                }
                let pf = PathBuf::from(&a[a.iter().position(|x| x == "--password-file").unwrap() + 1]);
                let mode = fs::metadata(&pf).map(|m| m.permissions().mode() & 0o777).unwrap_or(0);
                self.seen.borrow_mut().password_files.push((pf.clone(), mode));
                let pw = fs::read(&pf).unwrap_or_default();
                if pw != PASSWORD && pw != WORDS {
                    return Output { code: Some(1), stderr: fixture(&format!("rustic/{}/09-wrong-config/stderr", self.rustic)), ..Output::default() };
                }
                let call = if a.contains(&"cat".to_string()) { "01-config" } else { "02-snapshots" };
                if let (Some(c), "01-config") = (&self.config, call) {
                    return ok(c.clone());
                }
                if let (Some(c), "02-snapshots") = (&self.snapshots, call) {
                    return ok(c.clone());
                }
                ok(fixture(&format!("rustic/{}/{call}/stdout", self.rustic)))
            }
            "ckbcomp" => {
                let x = a.join(" ");
                let mut seen = self.seen.borrow_mut();
                seen.layouts.push(x.clone());
                if seen.no_compile.contains(&x.as_str()) {
                    return Output { code: Some(1), stderr: b"Couldn't find file \"symbols/x\"\n".to_vec(), ..Output::default() };
                }
                ok(format!("# {x}\nkeymaps 0-127\n").into_bytes())
            }
            "mount" if a.iter().any(|x| x.starts_with("ro")) => panic!("a read-only mount of the stick: bko-holt stick --copy gives the layout"),
            "mount" if self.seen.borrow().mount_fails => Output { code: Some(32), stderr: b"mount: /x: can't read superblock on /dev/sdd3.\n".to_vec(), ..Output::default() },
            "umount" if self.seen.borrow().umount_fails => Output { code: Some(32), stderr: b"umount: /x: target is busy.\n".to_vec(), ..Output::default() },
            "umount" => {
                // What was written there (a restore log) is on the stick.
                let m = PathBuf::from(a.last().unwrap());
                if m.join("backotter").is_dir() {
                    copy_tree(&m.join("backotter"), &self.base.join("stick/backotter"));
                }
                let _ = fs::remove_dir_all(PathBuf::from(a.last().unwrap()).join("backotter/machines"));
                let _ = fs::remove_dir(PathBuf::from(a.last().unwrap()).join("backotter"));
                ok(Vec::new())
            }
            "mount" => {
                let swap = self.seen.borrow_mut().parts_on_mount.take();
                if let Some(p) = swap {
                    self.seen.borrow_mut().parts = p;
                }
                ok(Vec::new())
            }
            "loadkeys" => {
                let map = fs::read_to_string(&a[0]).unwrap();
                let x = map.lines().next().and_then(|l| l.strip_prefix("# ")).unwrap();
                let mut seen = self.seen.borrow_mut();
                if seen.no_load.contains(&x) {
                    seen.console = "half".into();
                    return Output { code: Some(1), stderr: b"KDSKBENT: Invalid argument\n".to_vec(), ..Output::default() };
                }
                seen.console = x.to_string();
                ok(Vec::new())
            }
            "systemctl" => {
                assert!(a.len() == 3 && a[..2] == ["show", "--property=LoadState,ActiveState,Job"], "{a:?}");
                let said = self.seen.borrow_mut().systemd.as_mut().and_then(VecDeque::pop_front);
                ok(said.unwrap_or_else(|| panic!("the fake's systemd has no more answers: {a:?}")).into_bytes())
            }
            "gzip" => {
                let f = PathBuf::from(a.last().unwrap());
                let mut gz = b"gzip:".to_vec();
                gz.extend(fs::read(&f).unwrap());
                write_new(&PathBuf::from(format!("{}.gz", f.display())), &gz).unwrap();
                fs::remove_file(&f).unwrap();
                ok(Vec::new())
            }
            "reboot" | "poweroff" | "shutdown" => {
                self.seen.borrow_mut().offs.push(format!("{prog} {}", a.join(" ")).trim().to_string());
                ok(Vec::new())
            }
            p => panic!("the fake runs no {p}"),
        }
    }

    /// call(), its --luks-header-dir and every --wipe-secret (the
    /// session's secret files, as many as it holds then) left out of the
    /// match and kept as seen.
    fn call_seen(&mut self, a: &[String]) -> Option<PathBuf> {
        let mut a = a.to_vec();
        let at = a.iter().position(|x| x == "--luks-header-dir");
        self.seen.borrow_mut().header_dirs.push(at.map(|i| a[i + 1].clone()));
        if let Some(i) = at {
            a.drain(i..i + 2);
        }
        let mut wiped = Vec::new();
        while let Some(i) = a.iter().position(|x| x == "--wipe-secret") {
            wiped.push(a[i + 1].clone());
            a.drain(i..i + 2);
        }
        self.seen.borrow_mut().wipe_secrets.push(wiped);
        // The scenarios were recorded with --repo: --repo-file is matched in
        // its place.
        for x in a.iter_mut().filter(|x| *x == "--repo-file") {
            *x = "--repo".into();
        }
        // And with sdb2 as what `problems` is about.
        let about = self.seen.borrow().problems.and_then(|p| crate::json::parse(p).ok()?.get_str("dev").map(str::to_string));
        for x in a.iter_mut().filter(|x| about.as_deref().is_some_and(|d| x.as_str() == d)) {
            *x = "sdb2".into();
        }
        self.call(&a)
    }

    /// The scenario's call that answers load's argv `a`.
    fn call(&mut self, a: &[String]) -> Option<PathBuf> {
        let dir = format!("{FIX}/scenarios/{}", self.disks);
        let mut calls: Vec<PathBuf> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.join("argv").is_file()).collect();
        calls.sort();
        let fits = |want: Vec<&str>| want.len() == a.len() && want.iter().zip(a).all(|(w, x)| glob(w.as_bytes(), x.as_bytes()));
        let mut hits: Vec<PathBuf> = calls.into_iter().filter(|c| fits(fs::read_to_string(c.join("argv")).unwrap().lines().collect())).collect();
        if hits.is_empty() {
            let seen = self.seen.borrow();
            hits = seen.more.iter().filter(|(argv, _)| fits(argv.split(' ').collect())).map(|(_, c)| PathBuf::from(format!("{FIX}/scenarios/{c}"))).collect();
        }
        let name = |c: &PathBuf| c.file_name().unwrap().to_string_lossy().to_string();
        let mut seen = self.seen.borrow_mut();
        let c = if self.in_turn { hits.iter().find(|c| !seen.loads.contains(&name(c))).or(hits.last()).cloned() } else { hits.first().cloned() }?;
        seen.loads.push(name(&c));
        Some(c)
    }
}

impl Sys for Fake {
    fn start(&mut self, c: Cmd) -> Box<dyn sys::Job> {
        let stdin = c.stdin.as_ref().map(|s| s.expose().to_vec());
        self.seen.borrow_mut().ran.push((c.line(), c.env.clone(), stdin.clone()));
        let o = self.answer(&c, stdin.as_deref());
        Box::new(Ready(o))
    }
    fn start_load(&mut self, c: Cmd, how: sys::How, _events: &Path, _stderr: &Path) -> Result<Box<dyn sys::Running>, sys::NotStarted> {
        self.seen.borrow_mut().started.push((c.line(), c.env.clone(), how));
        let now = fs::read_to_string(self.base.join("run.json")).unwrap_or_default();
        self.seen.borrow_mut().run_json.push(now);
        if let Some(e) = self.seen.borrow().no_start.clone() {
            return Err(e);
        }
        if let Some(log) = self.seen.borrow_mut().load_log.as_mut() {
            log.2 += 100;
        }
        let a: Vec<String> = c.args.iter().map(|x| x.to_string_lossy().to_string()).collect();
        if let Some(flag) = self.refused_flag(&a) {
            panic!("fake: this bko-holt's api lists nothing that takes {flag}, so it refuses it as an unknown argument: {a:?}");
        }
        let call = self.call_seen(&a);
        let says = self.seen.borrow().load_says.clone().transpose()?;
        let next = self.seen.borrow_mut().next_say.pop_front().flatten();
        let (lines, exit, stderr) = match &call {
            Some(_) if next.is_some() => {
                let (events, exit) = next.unwrap();
                (event_lines(events.as_bytes()), exit, Vec::new())
            }
            _ if says.is_some() => (event_lines(&says.unwrap_or_default()), 1, Vec::new()),
            Some(d) => {
                let mut lines = event_lines(&fs::read(d.join("events")).unwrap_or_default());
                for (at, l) in &self.seen.borrow().besides {
                    if let Some(i) = lines.iter().position(|x| x.contains(at)) {
                        lines.insert(i, l.clone());
                    }
                }
                let exit = fs::read_to_string(d.join("exit")).ok().and_then(|x| x.trim().parse().ok()).unwrap_or(0);
                (lines, exit, fs::read(d.join("stderr")).unwrap_or_default())
            }
            None => (VecDeque::new(), 98, format!("fake: no call of {} matches {a:?}", self.disks).into_bytes()),
        };
        let pid = lines.front().and_then(|l| crate::json::parse(l).ok()).and_then(|v| v.get_u64("pid"));
        self.seen.borrow_mut().load_pid = pid;
        let pid = pid.map(|p| p as u32).filter(|_| !self.seen.borrow().no_main_pid);
        Ok(Box::new(FakeLoad { lines, exit: Some(exit), stderr, seen: self.seen.clone(), pid, detached: how == sys::How::Detached }))
    }
    fn attach(&mut self, pid: Option<u32>, events: &Path, stderr: &Path, unit: Option<&str>) -> Result<Box<dyn sys::Running>, String> {
        self.seen.borrow_mut().attached.push(unit.map(str::to_string));
        let mut lines = event_lines(&fs::read(events).map_err(|e| e.to_string())?);
        let to_come: Vec<String> = self.seen.borrow_mut().to_come.drain(..).collect();
        lines.extend(to_come);
        let of = lines.front().and_then(|l| crate::json::parse(l).ok()).and_then(|v| v.get_u64("pid"));
        // The file as it is once the load ended, and its process gone.
        let whole: String = lines.iter().filter(|l| !l.starts_with('!')).map(|l| format!("{l}\n")).collect();
        fs::write(events, whole).map_err(|e| e.to_string())?;
        lines.extend(of.map(|p| format!("!gone {p}")));
        let stderr = fs::read(stderr).map_err(|e| e.to_string())?;
        // Not ours to reap: its exit status can't be had.
        Ok(Box::new(FakeLoad { lines, exit: None, stderr, seen: self.seen.clone(), pid, detached: true }))
    }
    fn new_unit(&mut self) -> Option<String> {
        let s = self.seen.borrow();
        s.systemd.as_ref().map(|_| format!("bko-rescue-load-411-{}", s.started.len() + 1))
    }
    fn alive(&self, pid: u32) -> bool {
        self.seen.borrow().procs.iter().any(|(p, _)| *p == pid)
    }
    fn proc_start(&self, pid: u32) -> Option<String> {
        self.seen.borrow().procs.iter().find(|(p, _)| *p == pid).and_then(|(_, at)| at.map(str::to_string))
    }
    fn exists(&self, path: &Path) -> bool {
        let s = self.seen.borrow();
        s.exists.iter().any(|p| p == path) || (path.starts_with(&self.base) && path.exists()) || (path == Path::new(hostkey::GLOBAL) && s.global_known.is_some())
    }
    fn known_hosts(&self) -> Option<PathBuf> {
        Some(self.base.join("home/.ssh/known_hosts"))
    }
    fn read_tail(&self, path: &Path, max: usize) -> Option<Vec<u8>> {
        if path == Path::new("/run/bko-holt/log/load.log") {
            return Some(FAKE_LOG.as_bytes().to_vec());
        }
        let b = fs::read(path).ok()?;
        Some(b[b.len().saturating_sub(max)..].to_vec())
    }
    fn file_mark(&self, path: &Path) -> Option<(u64, u64, u64)> {
        let api = crate::json::parse(&String::from_utf8(self.api_doc()).unwrap()).unwrap();
        if path != Path::new(api.get_str("run_dir").unwrap()).join("log/load.log") {
            return None;
        }
        let mut s = self.seen.borrow_mut();
        let log = s.load_log;
        s.log_looks.pop_front().unwrap_or(log)
    }
    fn shell(&mut self) {
        self.seen.borrow_mut().shells += 1;
    }
    fn now(&self) -> i64 {
        time::parse_rfc3339("2026-11-23T14:26:30Z").unwrap().0
    }
    fn read(&self, path: &Path, max: usize) -> Option<Vec<u8>> {
        if path.starts_with(time::zoneinfo_dir()) {
            return None;
        }
        if path == Path::new("/run/bko-holt/load.lock") {
            let s = self.seen.borrow();
            return s.lock.clone().or_else(|| s.load_pid.map(|p| format!(r#"{{"pid": {p}, "start": null}}"#))).map(String::into_bytes);
        }
        if path == Path::new(sys::RAM_COPY_SOURCE) {
            return self.seen.borrow().source.clone().map(String::into_bytes).filter(|b| b.len() <= max);
        }
        if path == self.base.join("run.json") {
            let next = self.seen.borrow_mut().on_look.pop_front();
            if let Some(f) = next {
                f(&self.seen);
            }
        }
        fs::read(path).ok().filter(|b| b.len() <= max)
    }
    fn which(&self, name: &str) -> Option<PathBuf> {
        if name == "bko-holt" {
            let mut s = self.seen.borrow_mut();
            if s.holt_hidden > 0 {
                s.holt_hidden -= 1;
                return None;
            }
        }
        if name == "systemctl" {
            return self.seen.borrow().systemd.as_ref().map(|_| PathBuf::from("/fake/bin/systemctl"));
        }
        self.tools.contains(&name).then(|| PathBuf::from("/fake/bin").join(name))
    }
    fn ports(&self) -> Option<Vec<sys::Port>> {
        Some(vec![
            sys::Port { name: "enp3s0".into(), carrier: Some(false), has_address: Some(false) },
            sys::Port { name: "enp4s0".into(), carrier: Some(true), has_address: Some(false) },
        ])
    }
    fn reachable(&mut self, _: &str, _: u16, _: u64) -> bool {
        self.seen.borrow_mut().reachable.pop_front().unwrap_or(true)
    }
    fn run_base(&self) -> PathBuf {
        self.base.clone()
    }
    fn pending_base(&self) -> PathBuf {
        self.base.join("pending")
    }
    fn sleep_ms(&mut self, _: u64) {}
    fn room(&self, _: &Path) -> Option<(u64, u64)> {
        let s = self.seen.borrow();
        (!s.room_unread).then(|| s.room.unwrap_or((1 << 30, 4096)))
    }
    fn partitions(&self) -> Vec<PathBuf> {
        self.seen.borrow().parts.iter().map(|(p, _)| p.clone()).collect()
    }
    fn fat_id(&self, dev: &Path) -> Option<pending::FatId> {
        self.seen.borrow().parts.iter().find(|(p, _)| p == dev).map(|(_, id)| id.clone())
    }
    fn real_path(&self, path: &Path) -> Option<PathBuf> {
        self.seen.borrow().links.iter().find(|(l, _)| l == path).map(|(_, t)| t.clone())
    }
}

fn scratch() -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    // /tmp on macOS (development only), as on Linux: its own TMPDIR is
    // some 50 bytes long, and the screens would elide paths Linux's show.
    // The name is short for the same reason: the Done screen says the log's
    // path at length only while this directory's has at most 35 characters.
    // With a 7-digit PID and a 3-digit count, that is a TMPDIR of up to 18.
    let tmp = if cfg!(target_os = "macos") { PathBuf::from("/tmp") } else { std::env::temp_dir() };
    let d = tmp.join(format!("bkor-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&d);
    fs::DirBuilder::new().mode(0o700).create(&d).unwrap();
    d
}

const LINUX: Where = Where { os: Os::Linux, ssh: false, serial: false };

/// A test's directory, removed when the test ends (after the app's
/// session, declared before it, is wiped).
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct T {
    app: App,
    seen: Rc<RefCell<Seen>>,
    base: Scratch,
}

fn t_with(holt: &str, rustic: &str, wh: Where, dry_run: bool, f: impl FnOnce(&mut Fake)) -> T {
    let base = scratch();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut fake = Fake {
        base: base.clone(),
        holt: holt.into(),
        version: None,
        no_fit: false,
        stick: None,
        rustic: rustic.into(),
        config: None,
        seen: seen.clone(),
        tools: vec!["bko-holt", "rustic-bko", "ckbcomp", "loadkeys", "mount", "umount", "gzip", "reboot", "poweroff"],
        disks: "app-lovelace".into(),
        in_turn: false,
        copy: None,
        luks: None,
        snaplayout: None,
        snapshots: None,
        tokens: None,
        keys: None,
    };
    f(&mut fake);
    let session = Session::new(&base).unwrap();
    let app = App::new(Box::new(fake), session, Opts { holt: None, rustic: "rustic-bko".into(), dry_run }, wh);
    T { app, seen, base: Scratch(base) }
}

fn tt(holt: &str, rustic: &str) -> T {
    t_with(holt, rustic, LINUX, false, |_| {})
}

/// The scripted Ui, with each dialog's screen kept (UTF-8 colour, as the
/// goldens are) and its kind and title.  OK on a radio's blocked row also
/// keeps the screen the full screen's runner then shows: that row
/// focused, its why as the notice (`notices`).  A view's lines and a
/// message's text are kept whole too (`lists`).
struct Shots {
    inner: Scripted,
    shots: Vec<(String, Canvas)>,
    notices: Vec<(String, Canvas)>,
    lists: Vec<(String, Vec<String>)>,
}

impl Shots {
    fn new(r: impl IntoIterator<Item = Reply>) -> Shots {
        Shots { inner: Scripted::new(r), shots: Vec::new(), notices: Vec::new(), lists: Vec::new() }
    }

    fn shot(&mut self, title: &str, mut d: Dialog) {
        self.shots.push((title.to_string(), d.canvas()));
    }

    /// The lines of the last view or message titled `title`.
    fn list(&self, title: &str) -> &[String] {
        &self.lists.iter().rev().find(|(t, _)| t == title).unwrap_or_else(|| panic!("no {title:?}: {:?}", self.titles())).1
    }

    /// The text of the n-th message titled `title`, what is off the screen too.
    fn whole(&self, title: &str, n: usize) -> String {
        self.lists.iter().filter(|(t, _)| t == title).nth(n).unwrap_or_else(|| panic!("no {title:?} {n}: {:?}", self.titles())).1.join(" ")
    }

    /// The screen of the n-th dialog titled `title`, as text.
    fn text(&self, title: &str, n: usize) -> String {
        let c = &self.shots.iter().filter(|(t, _)| t == title).nth(n).unwrap_or_else(|| panic!("no {title:?} {n}: {:?}", self.titles())).1;
        c.dump(Lines::Utf8, true).lines().take(24).collect::<Vec<_>>().join("\n")
    }

    /// Its prose as one line: the box's borders gone, rows joined by a
    /// space, so a phrase the wrap broke is still found.
    fn flat(&self, title: &str, n: usize) -> String {
        let t = self.text(title, n);
        let rows: Vec<String> = t
            .lines()
            .map(|l| l.trim_matches(|c: char| c == ' ' || "│┌┐└┘─".contains(c)).trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        rows.join(" ")
    }

    /// The button the n-th dialog titled `title` starts on.
    fn focused(&self, title: &str, n: usize) -> String {
        let d = self.shots.iter().filter(|(t, _)| t == title).nth(n).unwrap().1.dump(Lines::Utf8, true);
        let rows: Vec<&str> = d.lines().collect();
        (0..24).flat_map(|i| rows[i].chars().zip(rows[25 + i].chars())).filter(|(_, a)| *a == 'D').map(|(c, _)| c).collect()
    }

    fn titles(&self) -> Vec<String> {
        self.shots.iter().map(|(t, _)| t.clone()).collect()
    }

    fn golden(&self, title: &str, n: usize, name: &str) {
        golden_canvas(&self.shots.iter().filter(|(t, _)| t == title).nth(n).unwrap().1, name);
    }

    /// The n-th blocked row's notice screen under `title`, as text.
    fn notice(&self, title: &str, n: usize) -> String {
        let c = &self.notices.iter().filter(|(t, _)| t == title).nth(n).unwrap_or_else(|| panic!("no notice on {title:?} {n}")).1;
        c.dump(Lines::Utf8, true).lines().take(24).collect::<Vec<_>>().join("\n")
    }

    fn notice_golden(&self, title: &str, n: usize, name: &str) {
        golden_canvas(&self.notices.iter().filter(|(t, _)| t == title).nth(n).unwrap().1, name);
    }

    fn done(&self) {
        assert!(self.inner.replies.is_empty(), "replies left: {:?}", self.inner.replies);
    }
}

/// A screen's golden: UTF-8 colour, then ASCII mono.
fn golden_canvas(c: &Canvas, name: &str) {
    let mut s = c.dump(Lines::Utf8, true);
    s.push_str(&c.dump(Lines::Ascii, false).lines().take(24).collect::<Vec<_>>().join("\n"));
    s.push('\n');
    golden(&format!("tests/screens/app-{name}.txt"), &s);
}

impl Ui for Shots {
    fn menu(&mut self, d: &crate::ui::Menu) -> Answer<usize> {
        self.shot(d.chrome.title.as_str(), Dialog::menu(d));
        self.inner.menu(d)
    }
    fn radio(&mut self, d: &Radio) -> Answer<usize> {
        self.shot(d.chrome.title.as_str(), Dialog::radio(d));
        let a = self.inner.radio(d);
        if let Answer::Ok(i) = a {
            if let Some((_, why)) = d.blocked.iter().find(|(b, _)| *b == i) {
                let mut r = d.clone();
                r.chosen = Some(i);
                let mut n = Dialog::radio(&r);
                n.notice = Some(why.clone());
                self.notices.push((d.chrome.title.as_str().to_string(), n.canvas()));
            }
        }
        a
    }
    fn radio_live(&mut self, d: &Radio, moved: &mut dyn FnMut(usize)) -> Answer<usize> {
        self.inner.moves.pop_front().unwrap_or_default().into_iter().for_each(moved);
        self.radio(d)
    }
    fn input(&mut self, d: &Input) -> Answer<String> {
        self.shot(d.chrome.title.as_str(), Dialog::input(d));
        self.inner.input(d)
    }
    fn password(&mut self, d: &Password) -> Answer<crate::secret::Secret> {
        self.shot(d.chrome.title.as_str(), Dialog::password(d));
        self.inner.password(d)
    }
    fn yes_no(&mut self, d: &Question) -> Answer<bool> {
        self.shot(d.chrome.title.as_str(), Dialog::question(d));
        self.lists.push((d.chrome.title.as_str().to_string(), d.text.as_str().lines().map(str::to_string).collect()));
        self.inner.yes_no(d)
    }
    fn message(&mut self, d: &Message) -> Answer<()> {
        self.shot(d.chrome.title.as_str(), Dialog::message(d));
        self.lists.push((d.chrome.title.as_str().to_string(), d.text.as_str().lines().map(str::to_string).collect()));
        self.inner.message(d)
    }
    fn view(&mut self, d: &TextView) -> Answer<()> {
        self.shot(d.chrome.title.as_str(), Dialog::view(d));
        self.lists.push((d.chrome.title.as_str().to_string(), d.lines.iter().map(|l| l.as_str().to_string()).collect()));
        self.inner.view(d)
    }
    fn progress(&mut self, d: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
        self.inner.progress(d, tick)
    }
    fn words(&mut self, d: &Words) -> Answer<crate::secret::Secret> {
        self.shot(d.chrome.title.as_str(), Dialog::words(d));
        self.inner.words(d)
    }
    fn full_screen(&self) -> bool {
        true
    }
    fn passphrase(&mut self, d: &crate::ui::Passphrase) -> Answer<Vec<crate::secret::Secret>> {
        self.shot(d.chrome.title.as_str(), Dialog::passphrase(d));
        self.inner.passphrase(d)
    }
    fn review(&mut self, d: &crate::ui::Review, typed: &mut Vec<String>) -> Answer<()> {
        self.shot(d.chrome.title.as_str(), Dialog::review(d, typed));
        self.inner.review(d, typed)
    }
    fn cycle(&mut self, d: &crate::ui::Cycle) -> Answer<Vec<usize>> {
        self.shot(d.chrome.title.as_str(), Dialog::cycle(d));
        self.inner.cycle(d)
    }
    fn choose(&mut self, d: &crate::ui::Choose) -> Answer<crate::ui::Chosen> {
        self.shot(d.chrome.title.as_str(), Dialog::choose(d));
        self.inner.choose(d)
    }
}

use Reply::{Back, Button as B, Ok as P, Pick, Secret as Sec};

/// The two runs before the first screen: --version and stick.
fn start() -> Vec<Reply> {
    vec![P, P]
}

fn script(parts: &[&[Reply]]) -> Vec<Reply> {
    parts.iter().flat_map(|p| p.iter().cloned()).collect()
}

fn ran(t: &T) -> Vec<String> {
    t.seen.borrow().ran.iter().map(|(l, _, _)| l.clone()).collect()
}

#[test]
fn machine_password_snapshot_and_on() {
    let mut t = tt("stick-three", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password", "Which backup?", "Where each disk goes"]);
    let r = ran(&t);
    assert_eq!(r[0], "/fake/bin/bko-holt --version --json");
    assert_eq!(r[1], "/fake/bin/bko-holt stick --json");
    let dir = t.app.session.dir.clone();
    let pw = dir.join("password").display().to_string();
    assert_eq!(r[2], format!("/fake/bin/rustic-bko --repository opendal:sftp --password-file {pw} --no-progress cat config"));
    assert_eq!(r[3], format!("/fake/bin/rustic-bko --repository opendal:sftp --password-file {pw} --no-progress snapshots --json"));
    let env = &t.seen.borrow().ran[2].1;
    assert!(env.contains(&("OPENDAL_ENDPOINT".into(), "ssh://nas.local:22".into())) && env.contains(&("OPENDAL_ROOT".into(), "/backotter/lovelace".into())), "{env:?}");
    assert!(env.contains(&("OPENDAL_KNOWN_HOSTS_STRATEGY".into(), "strict".into())) && !env.iter().any(|(k, _)| k == "OPENDAL_KEY"), "{env:?}");
    assert!(t.seen.borrow().password_files.iter().all(|(p, m)| p.starts_with(&dir) && *m == 0o600));
    assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    assert!(!t.seen.borrow().ran.iter().any(|(l, _, _)| l.contains("correct horse")), "never in argv");
    assert_eq!(t.app.snap.as_deref().map(|s| &s[..8]), Some("a7f3c901"));
    let machine = ui.text("Which machine is this?", 0);
    assert!(machine.contains("( ) lovelace   Debian 13      newest backup 22 Nov 2026 01:00 UTC"), "{machine}");
    assert!(machine.contains("( ) hopper     FreeBSD 15.0   newest backup 18 Nov 2026 01:00 UTC"), "{machine}");
    let snap = ui.text("Which backup?", 0);
    assert!(snap.contains("(*) 22 Nov 2026 02:00 UTC+01:00    61.2 GB   newest       a7f3c901"), "{snap}");
    assert!(snap.contains("( ) 01 Oct 2026 02:00 UTC+02:00    58.9 GB   monthly      5d2e90af"), "{snap}");
    assert!(snap.contains("Times are lovelace's offset from UTC, as each backup recorded it."), "{snap}");
    ui.golden("Which machine is this?", 0, "machine");
    ui.golden("The backup password", 0, "password");
    ui.golden("Which backup?", 0, "snapshot");
    drop(t.app);
    assert!(!dir.exists(), "the session's files are wiped and its directory gone");
}

#[test]
fn two_wrong_passwords_then_the_hint() {
    let mut t = tt("stick-three", "lovelace");
    let wrong = || Sec(b"wrong one".to_vec());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), wrong(), P, wrong(), P, wrong(), P, Sec(PASSWORD.to_vec()), P, P, Back, Sec(Vec::new()), P, P, Pick(1), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let first = ui.flat("The backup password", 1);
    assert!(first.contains("That password didn't open the backups.  Check Caps Lock") && !first.contains("hint"), "{first}");
    assert!(first.contains("Tries so far: 1"));
    let second = ui.flat("The backup password", 2);
    assert!(second.contains("either") && second.contains("Your hint, saved when the backups were set up:"), "{second}");
    assert!(second.contains("\"the boat's name, then the year we moved\""), "{second}");
    let third = ui.flat("The backup password", 3);
    assert!(third.contains("A layout with Y and Z swapped is a usual cause.") && third.contains("Tries so far: 3"), "{third}");
    // Back from Snapshot: the password kept, an empty field uses it.
    let back = ui.flat("The backup password", 4);
    assert!(back.contains("press Enter in the empty field"), "{back}");
    assert_eq!(t.app.snap.as_deref().map(|s| &s[..8]), Some("3be04d2a"));
    ui.golden("The backup password", 1, "password-wrong-1");
    ui.golden("The backup password", 2, "password-wrong-2");
    // Each wrong password's file was wiped before the next was written.
    let files: Vec<PathBuf> = t.seen.borrow().password_files.iter().map(|(p, _)| p.clone()).collect();
    assert!(files.iter().all(|p| p.ends_with("password")));
}

#[test]
fn the_recovery_key() {
    let mut t = tt("stick-three", "lovelace");
    let swapped = b"winner legal thank year wave sausage worth useful legal winner thank yellow".to_vec();
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), B(B_RECOVERY), Sec(swapped), P, Sec(WORDS.to_vec()), P, P, P, Back, Back, Back, Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let seen = t.seen.borrow();
    let rec: Vec<_> = seen.ran.iter().filter(|(l, _, _)| l.contains("recovery-words")).collect();
    assert_eq!(rec.len(), 2);
    let out = t.app.session.dir.join("recovery-password");
    assert_eq!(rec[0].0, format!("/fake/bin/bko-holt recovery-words {} --json", out.display()));
    assert_eq!(rec[1].2.as_deref(), Some(WORDS), "the words on a pipe, never in argv");
    assert!(!rec[1].0.contains("legal"));
    let again = ui.flat("Recovery key", 1);
    assert!(again.contains("The 12 words don't add up: one is wrong, or two are swapped."), "{again}");
    // The recovery key's password went to rustic-bko as a file of ours.
    assert!(seen.password_files.iter().any(|(p, m)| *p == out && *m == 0o600));
    ui.golden("Recovery key", 0, "recovery");
    // Back from Snapshot went to the password screen, then Machine.
    assert_eq!(ui.titles().iter().filter(|x| *x == "The backup password").count(), 3);
}

#[test]
fn no_route_shows_the_network_screen() {
    let mut t = tt("stick-three", "lovelace");
    // The check before Repository, Try again's 16 looks over 30 s, then
    // a route on the second Try again.
    t.seen.borrow_mut().reachable.extend(std::iter::repeat_n(false, 17).chain([true]));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), B(B_TRY), P, B(B_TRY), P, Back, B(B_BY_HAND), Reply::Ok, Reply::Shell]]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    ui.done();
    assert_eq!(t.app.step, Step::Network, "the shell comes back to the same screen");
    assert_eq!(ui.titles(), ["Which machine is this?", "No network", "No network", "The backup password", "No network", "Setting the address by hand", "No network"]);
    let net = ui.text("No network", 0);
    assert!(net.contains("Port 1   no cable plugged in"), "{net}");
    assert!(ui.flat("No network", 0).contains("lovelace's backups are on nas.local, which this computer can't reach."), "{net}");
    assert!(net.contains("Port 1   no cable plugged in") && net.contains("(enp4s0)"), "{net}");
    ui.golden("No network", 0, "network");
}

#[test]
fn a_stick_with_no_settings_types_a_location() {
    let mut t = tt("stick-missing", "shared");
    let mut ui = Shots::new(script(&[&start(), &[Reply::Text("nas.local/backotter".into()), Reply::Text("sftp://nas.local/backotter/shared".into()), Sec(PASSWORD.to_vec()), P, P, Pick(1), Pick(0), Back, Back, Back, Back, Reply::Text("sftp://u:pw@nas/x".into()), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let first = ui.text("Where is the backup?", 0);
    assert!(ui.flat("Where is the backup?", 0).contains("its BACKOTTER partition, which holds its settings, is missing."), "{first}");
    assert!(first.contains("[                "), "{first}");
    assert!(!first.contains("< Back >"), "the first screen has no Back");
    let bad = ui.flat("Where is the backup?", 1);
    assert!(bad.contains("That isn't an address bko-rescue can use."), "{bad}");
    assert!(ui.flat("Where is the backup?", 3).contains("That isn't an address"), "a password in it is refused too");
    let which = ui.text("Which machine?", 0);
    assert!(which.contains("These backups are of 2 machines.") && which.contains("lovelace   2 backups, newest 22 Nov 2026 02:00 UTC+01:00"), "{which}");
    assert_eq!(t.app.step, Step::Location);
    let snap = ui.text("Which backup?", 0);
    assert!(snap.contains("babbage's backups, newest first:") && snap.contains("21 Nov 2026 03:00 UTC-05:00"), "{snap}");
    ui.golden("Where is the backup?", 0, "location-missing");
    ui.golden("Which machine?", 0, "which");
}

#[test]
fn type_a_location_from_machine_has_back() {
    let mut t = tt("stick-three", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &[B(B_LOCATION), Back, Reply::Plain]]));
    assert_eq!(t.app.run(&mut ui), Exit::Plain);
    let loc = ui.text("Where is the backup?", 0);
    assert!(loc.contains("< Back >") && !loc.contains("missing"), "{loc}");
    assert_eq!(t.app.step, Step::Machine);
    ui.golden("Where is the backup?", 0, "location");
}

#[test]
fn another_repository_is_a_problem_never_a_switch() {
    let mut t = tt("stick-three", "mismatch");
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_FIX), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let p = ui.text("Problem: these aren't this machine's backups", 0);
    assert!(ui.flat("Problem: these aren't this machine's backups", 0).contains("What happened: These aren't the backups the stick knows for lovelace"), "{p}");
    assert!(p.contains("Your backup is safe: nothing in it has been changed."), "{p}");
    assert!(p.contains("< Another machine >") && p.contains("< Type a location >") && p.contains("< Report >"), "{p}");
    assert!(!ran(&t).iter().any(|l| l.contains("snapshots")), "no backups read from a repository that isn't the stick's");
    assert_eq!((t.app.step, t.app.history.len()), (Step::Machine, 0));
    assert!(t.app.password.is_none(), "the password went with the machine");
    ui.golden("Problem: these aren't this machine's backups", 0, "problem-mismatch");
}

#[test]
fn rustics_failures_each_have_their_help() {
    for (err, title, golden_name) in [
        ("ssh: connect to host nas.local port 22: Connection refused", "Problem: the backups can't be reached", "problem-unreachable"),
        ("No repository config file found for `x`. Please check the repository.", "Problem: no backups at that address", "problem-not-found"),
        ("failed to connect to the remote host: root@nas.local: Permission denied (publickey,password).", "Problem: the server refused the login", "problem-login"),
        ("Host key verification failed.", "Problem: the server's key couldn't be checked", "problem-key-unknown"),
        ("thread 'main' panicked at x", "Problem: the backups couldn't be read", "problem-error"),
    ] {
        let mut t = tt("stick-three", "lovelace");
        let stderr = err.as_bytes().to_vec();
        struct Failing(Fake, Vec<u8>);
        impl Sys for Failing {
            fn start(&mut self, c: Cmd) -> Box<dyn sys::Job> {
                if c.prog.ends_with("rustic-bko") {
                    return Box::new(Ready(Output { code: Some(1), stderr: self.1.clone(), ..Output::default() }));
                }
                self.0.start(c)
            }
            fn shell(&mut self) {}
            fn now(&self) -> i64 {
                self.0.now()
            }
            fn read(&self, p: &Path, m: usize) -> Option<Vec<u8>> {
                self.0.read(p, m)
            }
            fn which(&self, n: &str) -> Option<PathBuf> {
                self.0.which(n)
            }
            fn ports(&self) -> Option<Vec<sys::Port>> {
                None
            }
            fn reachable(&mut self, _: &str, _: u16, _: u64) -> bool {
                true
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
        }
        let base = t.base.0.clone();
        let fake = Fake { base: base.clone(), holt: "stick-three".into(), version: None, no_fit: false, stick: None, rustic: "lovelace".into(), disks: "app-lovelace".into(), config: None, seen: t.seen.clone(), tools: vec!["bko-holt", "rustic-bko"], in_turn: false, copy: None, luks: None, snaplayout: None, snapshots: None, tokens: None, keys: None };
        t.app = App::new(Box::new(Failing(fake, stderr)), Session::new(&base).unwrap(), Opts { holt: None, rustic: "rustic-bko".into(), dry_run: false }, LINUX);
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_RAW), Reply::Ok, Back, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit, "{title}");
        let p = ui.flat(title, 0);
        assert!(p.contains("Your backup is safe") && p.contains("< Raw output >"), "{p}");
        let raw = ui.text("What the program said", 0);
        assert!(raw.contains(&err[..20]), "{raw}");
        ui.golden(title, 0, golden_name);
        // Back from the help: the password screen again.
        assert_eq!(ui.titles().last().map(String::as_str), Some("The backup password"));
    }
}

#[test]
fn a_report_and_its_unredacted_twin() {
    let mut t = tt("stick-three", "mismatch");
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_REPORT), P, B(1), Reply::Ok, B(2), Reply::Text("no".into()), Reply::Text("yes".into()), P, Reply::Ok, Back, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let r = ran(&t);
    let reports = t.base.0.join("reports");
    let first = reports.join("bko-report-20261123-142630.txt");
    let second = reports.join("bko-report-20261123-142630-UNREDACTED.txt");
    let strip = t.app.session.path("strip");
    assert!(r.contains(&format!("/fake/bin/bko-holt report-bug --output {} --strip-file {}", first.display(), strip.display())), "{r:#?}");
    assert!(r.contains(&format!("/fake/bin/bko-holt report-bug --output {} --no-redact", second.display())), "{r:#?}");
    assert!(!strip.exists(), "the strip file is wiped after");
    let mnt = t.app.session.path("mnt");
    assert!(r.iter().any(|l| l == &format!("/fake/bin/mount -t vfat -o rw,nosuid,nodev,noexec /dev/sdc3 {}", mnt.display())), "{r:#?}");
    assert!(r.iter().filter(|l| l.starts_with("/fake/bin/umount")).count() == 2);
    let saved = ui.flat("Report saved", 0);
    assert!(saved.contains("backotter/reports/bko-report-20261123-142630.txt") && saved.contains("github.com/mchobbit/backotter/issues"), "{saved}");
    assert!(saved.contains("< Advanced >") && saved.contains("< View it >"), "{saved}");
    let view = ui.text("The report", 0);
    assert!(view.contains("a redacted report"), "{view}");
    let adv = ui.text("Advanced: a report that isn't redacted", 0);
    assert!(adv.contains("To make it, type YES:  [     ]") && adv.contains("GitHub issues are public"), "{adv}");
    let again = ui.flat("Advanced: a report that isn't redacted", 1);
    assert!(again.contains("Type YES to make it, or Esc to go back."), "{again}");
    // Report saved again after View it, then with both.
    let both = ui.flat("Report saved", 2);
    assert!(both.contains("-UNREDACTED.txt") && both.contains("don't attach it to an issue") && !both.contains("< Advanced >"), "{both}");
    ui.golden("Report saved", 0, "report-saved");
    ui.golden("Advanced: a report that isn't redacted", 0, "report-advanced");
    ui.golden("Report saved", 2, "report-saved-both");
}

/// The stick's `backotter/reports` as the save mounts it (the fake's
/// mount is a directory of the session's), with FILES there first.
fn reports_on_stick(t: &T, files: &[&str]) -> PathBuf {
    let mnt = t.app.session.path("mnt");
    fs::DirBuilder::new().mode(0o700).create(&mnt).unwrap();
    let d = mnt.join("backotter/reports");
    fs::create_dir_all(&d).unwrap();
    for f in files {
        fs::write(d.join(f), b"an older report\n").unwrap();
    }
    d
}

#[test]
fn a_report_keeps_the_five_newest_pairs() {
    let mut t = tt("stick-three", "mismatch");
    let old = [
        "bko-report-20261101-090000.txt",
        "bko-report-20261101-090000-UNREDACTED.txt",
        "bko-report-20261102-090000.txt",
        "bko-report-20261103-090000.txt",
        "bko-report-20261103-090000-UNREDACTED.txt",
        "bko-report-20261104-090000.txt",
        "bko-report-20261105-090000.txt",
        "bko-report-20261106-090000.txt",
        "notes.txt",
    ];
    let dir = reports_on_stick(&t, &old);
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_REPORT), P, Reply::Ok, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    // The fake's umount copies the partition as it was left to stick/.
    let _ = dir;
    let on = t.base.0.join("stick/backotter/reports");
    let mut left: Vec<String> = fs::read_dir(&on).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    left.sort();
    // Six pairs with the new one: the two oldest (a pair and a lone
    // report) go; the new one and four older stay, and notes.txt.
    assert_eq!(
        left,
        [
            "bko-report-20261103-090000-UNREDACTED.txt",
            "bko-report-20261103-090000.txt",
            "bko-report-20261104-090000.txt",
            "bko-report-20261105-090000.txt",
            "bko-report-20261106-090000.txt",
            "bko-report-20261123-142630.txt",
            "notes.txt",
        ]
    );
    let saved = ui.flat("Report saved", 0);
    assert!(saved.contains("backotter/reports/bko-report-20261123-142630.txt") && saved.contains("keeps its 5 newest reports, so the 2 oldest were removed"), "{saved}");
    ui.golden("Report saved", 0, "report-saved-pruned");
}

#[test]
fn a_report_under_a_wrong_clock_removes_nothing() {
    // A report stamped 2099 (a clock set ahead) and six real pairs: the new
    // one (2026-11-23) isn't the latest, so none go (holt-json.md's open
    // question 20).
    let mut t = tt("stick-three", "mismatch");
    let mut old: Vec<String> = (1..=6).map(|d| format!("bko-report-202611{d:02}-090000.txt")).collect();
    old.push("bko-report-20990101-000000.txt".into());
    old.push("bko-report-20990101-000000-UNREDACTED.txt".into());
    let names: Vec<&str> = old.iter().map(String::as_str).collect();
    reports_on_stick(&t, &names);
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_REPORT), P, Reply::Ok, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let on = t.base.0.join("stick/backotter/reports");
    let mut left: Vec<String> = fs::read_dir(&on).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    left.sort();
    old.push("bko-report-20261123-142630.txt".into());
    old.sort();
    assert_eq!(left, old);
    let saved = ui.flat("Report saved", 0);
    assert!(saved.contains("backotter/reports/bko-report-20261123-142630.txt") && saved.contains("stamped 2099-01-01 00:00:00 UTC, later than this one (2026-11-23 14:26:30 UTC)") && saved.contains("So the older reports stayed"), "{saved}");
    assert!(!saved.contains("were removed") && !saved.contains("was removed"), "{saved}");
    ui.golden("Report saved", 0, "report-saved-clock");
}

#[test]
fn a_report_that_would_leave_under_22_mib_stays_in_ram() {
    // The report (25 bytes) and the folder it makes take a 4 KiB cluster
    // each: 22 MiB and two clusters free saves it, a byte less doesn't.
    for (free, saved) in [((22 << 20) + 2 * 4096, true), ((22 << 20) + 2 * 4096 - 1, false), (4096, false)] {
        let mut t = tt("stick-three", "mismatch");
        t.seen.borrow_mut().room = Some((free, 4096));
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_REPORT), P, Reply::Ok, Back, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let text = ui.flat("Report saved", 0);
        let on = t.base.0.join("stick/backotter/reports/bko-report-20261123-142630.txt");
        assert_eq!(on.is_file(), saved, "{free}: {text}");
        if saved {
            assert!(text.contains("The report is on this stick"), "{text}");
        } else if free == 4096 {
            assert!(text.contains("in this computer's memory only") && text.contains("it needs 0.1 MiB, and the stick's BACKOTTER partition has 0.0 MiB free.  To make room, copy files you don't need off the stick's BACKOTTER partition"), "{text}");
        } else {
            assert!(text.contains("in this computer's memory only") && text.contains("it would leave the stick's BACKOTTER partition 21.9 MiB free, and the restore logs need 22.0 MiB there"), "{text}");
            assert!(text.contains("< Shell >"), "{text}");
        }
    }
    // statvfs failing: the copy goes ahead.
    let mut t = tt("stick-three", "mismatch");
    t.seen.borrow_mut().room_unread = true;
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_REPORT), P, Reply::Ok, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(t.base.0.join("stick/backotter/reports/bko-report-20261123-142630.txt").is_file());
}

#[test]
fn a_dry_run_locks_and_reports_stay_in_ram() {
    // bko-holt confirms the lock: no_commit true in its api document.
    let version = String::from_utf8(fixture("scenarios/stick-three/01-version/stdout")).unwrap().replace(r#""no_commit":false"#, r#""no_commit":true"#);
    let mut t = t_with("stick-three", "mismatch", LINUX, true, |f| f.version = Some(version));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_REPORT), P, Reply::Ok, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let seen = t.seen.borrow();
    for (l, env, _) in seen.ran.iter().filter(|(l, _, _)| l.starts_with("/fake/bin/bko-holt")) {
        assert!(env.contains(&("BKO_HOLT_NO_COMMIT".to_string(), "1".to_string())), "{l}: lock 2");
        assert!(!l.contains("--commit"), "{l}: lock 1");
    }
    assert!(!seen.ran.iter().any(|(l, _, _)| l.contains("mount")), "a dry run writes nothing to the stick");
    let saved = ui.flat("Report saved", 0);
    assert!(saved.contains("in this computer's memory only") && saved.contains("This is a dry run"), "{saved}");
    // No golden: its text names the test's own temporary directory.
    // Without the lock confirmed, it stops before the first screen.
    let mut t = t_with("stick-three", "lovelace", LINUX, true, |_| {});
    let mut ui = Shots::new(script(&[&[P], &[Reply::Shell]]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    let p = ui.flat("Problem: this stick's bko-holt", 0);
    assert!(p.contains("didn't confirm its lock"), "{p}");
}

/// stick-three's api document with each of OUT taken out of its features
/// and each of IN added; `no_commit` true when DRY.
fn api_with(out: &[&str], add: &[&str], dry: bool) -> String {
    let mut v = String::from_utf8(fixture("scenarios/stick-three/01-version/stdout")).unwrap();
    for f in out {
        let q = format!("\"{f}\",");
        assert!(v.contains(&q), "{f} in stick-three's api");
        v = v.replacen(&q, "", 1);
    }
    for f in add {
        v = v.replacen("\"features\":[", &format!("\"features\":[\"{f}\","), 1);
    }
    if dry {
        v = v.replace(r#""no_commit":false"#, r#""no_commit":true"#);
    }
    v
}

/// Open question 50: a bko-holt without a flag every restore here passes
/// (`--only-disk`; `--wipe-secret` in a run that may write) is refused at
/// the start, before a machine is chosen, never as an unknown argument
/// once the plans begin; one from before the feature was named that has
/// the flag (it lists a later feature) is taken.
#[test]
fn a_bko_holt_without_a_flag_every_restore_passes_stops_at_the_start() {
    let three = ["only_disk", "wipe_secret", "ssh_key"];
    for (out, add, dry, lacks) in [
        (&three[..], &[][..], false, Some("(--only-disk)")),
        (&three[..], &[][..], true, Some("(--only-disk)")),
        (&["wipe_secret", "ssh_key"][..], &[][..], false, Some("(--wipe-secret)")),
        // A dry run never passes --wipe-secret.
        (&["wipe_secret", "ssh_key"][..], &[][..], true, None),
        // Named before the features were: open_stage or fit_per_disk says
        // --only-disk, stick_boot_default --wipe-secret.
        (&three[..], &["open_stage", "stick_boot_default"][..], false, None),
        (&three[..], &["fit_per_disk", "stick_boot_default"][..], false, None),
        (&three[..], &["fit_per_disk"][..], false, Some("(--wipe-secret)")),
    ] {
        let version = api_with(out, add, dry);
        let mut t = t_with("stick-three", "lovelace", LINUX, dry, |f| {
            f.version = Some(version);
            f.no_fit = true;
        });
        let mut ui = Shots::new(if lacks.is_some() { vec![P, Reply::Quit] } else { script(&[&start(), &[Reply::Quit]]) });
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let r = ran(&t);
        match lacks {
            Some(flag) => {
                let p = ui.flat("Problem: this stick's bko-holt", 0);
                assert!(p.contains("older than this bko-rescue") && p.contains(flag) && p.contains("nothing has been written"), "{out:?} {add:?} dry {dry}: {p}");
                // Nothing but --version ran: Try again asks it again.
                assert!(r.iter().all(|l| l == "/fake/bin/bko-holt --version --json"), "{r:?}");
            }
            None => {
                assert_eq!(ui.titles(), ["Which machine is this?"], "{out:?} {add:?} dry {dry}");
                assert!(r.iter().any(|l| l == "/fake/bin/bko-holt stick --json"), "{r:?}");
            }
        }
    }
    let version = api_with(&three, &[], false);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.version = Some(version);
        f.no_fit = true;
    });
    let mut ui = Shots::new([P, Reply::Quit]);
    t.app.run(&mut ui);
    ui.golden("Problem: this stick's bko-holt", 0, "holt-lacks-only-disk");
}

/// Open question 50: a bko-holt without `ssh_key` can't restore from an
/// sftp server: Repository says so before the host key, a password or a
/// plan, and nothing is run for that address; another machine's REST
/// server goes on.
#[test]
fn a_bko_holt_without_ssh_key_stops_an_sftp_address_at_repository() {
    let version = api_with(&["ssh_key"], &[], false);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.version = Some(version));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Back, Pick(1), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), ["Which machine is this?", "Problem: this stick can't restore from an sftp server", "Which machine is this?", "The backup password"]);
    let p = ui.flat("Problem: this stick can't restore from an sftp server", 0);
    assert!(p.contains("lovelace's backups are at sftp://nas.local/backotter/lovelace") && p.contains("(--ssh-key)") && p.contains("< Type a location >"), "{p}");
    assert!(!p.contains("Try again"), "{p}");
    ui.golden("Problem: this stick can't restore from an sftp server", 0, "holt-no-sftp");
    let r = ran(&t);
    assert_eq!(r, ["/fake/bin/bko-holt --version --json", "/fake/bin/bko-holt stick --json"], "no keyscan, no rustic-bko, no plan");
    // With ssh_key, the same machine goes on to its password.
    let mut t = tt("stick-three", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password"]);
}

/// Open question 50's last guard, behind Start's and Repository's: a
/// command line this bko-holt would refuse is never run.  Disks' plan (a
/// load with --ssh-key, here past a Repository that let it through) stops
/// on one problem screen that names the flag, Back goes back; each
/// feature `needs` names has its own words.
#[test]
fn a_command_line_this_bko_holt_would_refuse_gets_one_problem_screen() {
    let mut t = tt("stick-three", "lovelace");
    t.app.holt = Some("/fake/bin/bko-holt".into());
    t.app.version = Some("0.3.0".into());
    t.app.holt_ssh_key = false;
    let mut l = holt_args::Load::new(Path::new("/r/layout.json"), holt_args::Stage::Plan);
    l.repo = Some("sftp://nas.local/backotter/lovelace".into());
    l.ssh_key = Some("/run/bko-rescue/s-1-0/key".into());
    let mut ui = Shots::new([Back]);
    let r = t.app.holt_doc(&mut ui, &l, "bko-holt-plan", "Planning", "Planning the restore.");
    assert!(matches!(r, Err(Go::Back)), "{r:?}");
    let title = "Problem: this stick's bko-holt is older than its bko-rescue";
    assert_eq!(ui.titles(), [title]);
    let p = ui.flat(title, 0);
    assert!(p.contains("needs bko-holt to restore from an sftp server (--ssh-key)") && p.contains("didn't run it"), "{p}");
    assert!(!p.contains("Try again"), "{p}");
    assert!(ran(&t).is_empty(), "nothing run: {:?}", ran(&t));
    // With ssh_key it would run: the guard asks nothing else of this load.
    t.app.holt_ssh_key = true;
    assert_eq!(t.app.holt_lack(&HoltCmd::Load(&l)), None);
    for f in ["only_disk", "wipe_secret", "ssh_key", "repo_file", "fit_per_disk", "fit_fill_lv"] {
        assert_ne!(s::lacks_words(f), s::LACKS_OTHER, "{f}");
        assert!(s::lacks_words(f).contains("(--"), "{f}: the flag named");
    }
}

#[test]
fn bko_holt_missing_too_old_or_two_sticks() {
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.tools = vec!["rustic-bko"]);
    let mut ui = Shots::new([B(B_LOCATION), Reply::Quit]);
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(ui.flat("Problem: this stick's bko-holt", 0).contains("it isn't here"));
    assert!(ui.flat("Where is the backup?", 0).contains("couldn't say which machines"));
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.version = Some("bko-holt 0.2.6\n".into()));
    let mut ui = Shots::new([P, Reply::Quit]);
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(ui.flat("Problem: this stick's bko-holt", 0).contains("too old for this bko-rescue"));
    ui.golden("Problem: this stick's bko-holt", 0, "holt-too-old");
    // One without stick --copy is too old too: said at the start, not on Disks.
    let api = String::from_utf8(fixture("scenarios/stick-three/01-version/stdout")).unwrap();
    let old = api.replace(r#""stick_copy":[1],"#, "");
    assert_ne!(old, api);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.version = Some(old));
    let mut ui = Shots::new([P, Reply::Quit]);
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(ui.flat("Problem: this stick's bko-holt", 0).contains("too old for this bko-rescue"));
    let two = String::from_utf8(fixture("scenarios/stick-missing/02-stick/stdout")).unwrap().replace(r#""state":"missing""#, r#""state":"two_sticks""#);
    let mut t = t_with("stick-missing", "lovelace", LINUX, false, |f| f.stick = Some(two));
    let mut ui = Shots::new(script(&[&start(), &[B(B_TRY), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(ui.text("Two BackOtter sticks", 0).contains("< Retry >"));
    // Linux's guard (bko-holt stick's two_sticks_linux) says which reason;
    // illumos' one reason keeps its own words.
    let doc = String::from_utf8(fixture("scenarios/stick-missing/02-stick/stdout")).unwrap();
    let why = "sdc (where /cdrom is) has no partition 3: the image was copied by a tool that copies files (Rufus in ISO mode, Ventoy), not written raw, or it was started from a CD";
    let copy = "an identical copy of this stick is plugged in: /dev/sdd (29 GiB, Ultra Fit, serial 4C530001), beside /dev/sdc (32 GiB, Cruzer Blade); which of them this system came from can't be told: unplug all but the one to use, and start the computer from it again";
    let two = doc.replace(r#""state":"missing""#, r#""state":"two_sticks""#).replace(why, copy);
    assert!(two.contains(copy) && two.contains("two_sticks"));
    for (wh, linux) in [(LINUX, true), (Where { os: Os::Illumos, ssh: false, serial: false }, false)] {
        let two = two.clone();
        let mut t = t_with("stick-missing", "lovelace", wh, false, |f| f.stick = Some(two));
        let mut ui = Shots::new(script(&[&start(), &[P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let m = ui.flat("Two BackOtter sticks", 0);
        assert_eq!(m.contains("bko-holt says: an identical copy of this stick is plugged in: /dev/sdd"), linux, "{m}");
        assert_eq!(m.contains("made from the same image"), !linux, "{m}");
        if linux {
            assert!(m.contains("start the computer again from that stick"), "{m}");
            ui.golden("Two BackOtter sticks", 0, "two-sticks-linux");
        }
    }
}

#[test]
fn this_computer_and_machines_that_cant_be_chosen() {
    let mut t = tt("stick-this-computer", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &[Reply::Quit]]));
    t.app.run(&mut ui);
    let m = ui.text("Which machine is this?", 0);
    assert!(m.contains("(*) lovelace   Debian 13      backed up from this computer"), "{m}");
    assert!(ui.flat("Which machine is this?", 0).contains("lovelace was backed up from this computer"), "{m}");
    ui.golden("Which machine is this?", 0, "machine-here");
    let mut t = tt("stick-failing", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &[Reply::Quit]]));
    t.app.run(&mut ui);
    let m = ui.flat("Which machine is this?", 0);
    assert!(m.contains("can't be chosen: its settings on the stick fail"), "{m}");
    ui.golden("Which machine is this?", 0, "machine-failing");
}

/// lovelace's backup names German: the keyboard offer.
fn german_stick() -> String {
    String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap().replacen(
        r#""keyboard":null"#,
        r#""keyboard":{"canonical":{"layout":"de","variant":"nodeadkeys","from":"xkb"},"desktop":[{"source":"kxkbrc","layouts":[{"layout":"de","variant":"nodeadkeys"},{"layout":"us","variant":null}]}]}"#,
        1,
    )
}

#[test]
fn the_keyboard_offer_and_the_keyboard_screen() {
    let stick = german_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Yes, B(B_KEYBOARD), Pick(3), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let offer = ui.flat("Keyboard for the password", 0);
    assert!(offer.contains("lovelace used a German keyboard (de, nodeadkeys) when it was backed up.") && offer.contains("< Switch to German >"), "{offer}");
    assert!(offer.contains("Its desktop also had English (US)."), "{offer}");
    let pw = ui.flat("The backup password", 0);
    assert!(pw.contains("Keyboard: German (de, nodeadkeys), from lovelace's backup."), "{pw}");
    let kb = ui.text("Keyboard layout", 0);
    assert!(kb.contains("(*) de nodeadkeys   German, no dead keys            lovelace's"), "{kb}");
    assert!(kb.contains("Try it here:  ["), "{kb}");
    // The scripted Ui moves no focus: the offer's switch, then OK's.
    assert_eq!(t.seen.borrow().layouts, ["-layout de -variant nodeadkeys", "-layout gb"]);
    assert_eq!(t.app.keyboard.set, Xkb { layout: "gb".into(), variant: None });
    ui.golden("Keyboard for the password", 0, "keyboard-offer");
    ui.golden("Keyboard layout", 0, "keyboard");
    // Shown once per machine: Back and on again doesn't repeat it.
    let stick = german_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::No, Back, Pick(0), Reply::Quit]]));
    t.app.run(&mut ui);
    assert_eq!(ui.titles().iter().filter(|x| *x == "Keyboard for the password").count(), 1);
    // Over ssh: no offer, no < Keyboard >, the client's layout.
    let stick = german_stick();
    let ssh = Where { os: Os::Linux, ssh: true, serial: false };
    let mut t = t_with("stick-three", "lovelace", ssh, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Quit]]));
    t.app.run(&mut ui);
    let pw = ui.flat("The backup password", 0);
    assert!(pw.contains("The keyboard layout is your own computer's.") && !pw.contains("< Keyboard >"), "{pw}");
    assert!(!ui.text("Which machine is this?", 0).contains("Keyboard"));
    // Where the stick can't change it (the BSDs until the table, Haiku).
    let stick = german_stick();
    let bsd = Where { os: Os::FreeBsd, ssh: false, serial: false };
    let mut t = t_with("stick-three", "lovelace", bsd, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(ui.flat("The backup password", 0).contains("lovelace's backup names German (de, nodeadkeys): set it by hand"));
}

/// lovelace's backup with `keyboard` as `json` (BB7b: `at_setup` is the
/// layout `bko-backup setup` recorded the password was typed on).
fn keyboard_stick(json: &str) -> String {
    stick_with(r#""keyboard":null"#, &format!(r#""keyboard":{json}"#))
}

/// Where `row` starts on the Keyboard screen's text.
fn row_at(kb: &str, row: &str) -> usize {
    kb.find(row).unwrap_or_else(|| panic!("no row {row:?}:\n{kb}"))
}

#[test]
fn the_offer_takes_setups_keyboard_first_then_the_machines() {
    // Setup's French first, though the machine's own and its desktop are
    // German: the password was typed on French.
    let stick = keyboard_stick(
        r#"{"at_setup":{"layout":"fr","variant":null},"canonical":{"layout":"de","variant":"nodeadkeys","from":"xkb"},"desktop":[{"source":"kxkbrc","layouts":[{"layout":"de","variant":"nodeadkeys"},{"layout":"us","variant":null}]}]}"#,
    );
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Yes, B(B_KEYBOARD), Pick(4), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let offer = ui.flat("Keyboard for the password", 0);
    assert!(offer.contains("lovelace used a French (AZERTY) keyboard (fr) when it was backed up.") && offer.contains("< Switch to French (AZERTY) >"), "{offer}");
    assert!(offer.contains("Its desktop also had German (de, nodeadkeys), English (US)."), "{offer}");
    let pw = ui.flat("The backup password", 0);
    assert!(pw.contains("Keyboard: French (AZERTY) (fr), from lovelace's backup."), "{pw}");
    // The Keyboard screen: set now (setup's), then the machine's own, then
    // its desktop's, each lovelace's; then the rest.
    let kb = ui.text("Keyboard layout", 0);
    let fr = row_at(&kb, "(*) fr ");
    let de = row_at(&kb, "( ) de nodeadkeys ");
    let us = row_at(&kb, "( ) us ");
    let gb = row_at(&kb, "( ) gb ");
    assert!(fr < de && de < us && us < gb, "{kb}");
    for row in ["(*) fr ", "( ) de nodeadkeys ", "( ) us "] {
        assert!(kb[row_at(&kb, row)..].lines().next().unwrap().contains("lovelace's"), "{row}: {kb}");
    }
    assert_eq!(t.seen.borrow().layouts, ["-layout fr", "-layout gb"]);
    ui.golden("Keyboard for the password", 0, "keyboard-offer-at-setup");
    ui.golden("Keyboard layout", 0, "keyboard-at-setup");

    // The other order: setup's German, the machine's own French.
    let stick = keyboard_stick(r#"{"at_setup":{"layout":"de","variant":"nodeadkeys"},"canonical":{"layout":"fr","variant":null,"from":"xkb"}}"#);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Yes, B(B_KEYBOARD), Pick(4), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let offer = ui.flat("Keyboard for the password", 0);
    assert!(offer.contains("lovelace used a German keyboard (de, nodeadkeys) when it was backed up.") && offer.contains("< Switch to German >"), "{offer}");
    assert!(!offer.contains("Its desktop also had"), "{offer}");
    assert!(ui.flat("The backup password", 0).contains("Keyboard: German (de, nodeadkeys), from lovelace's backup."));
    let kb = ui.text("Keyboard layout", 0);
    let de = row_at(&kb, "(*) de nodeadkeys ");
    let fr = row_at(&kb, "( ) fr ");
    let us = row_at(&kb, "( ) us ");
    assert!(de < fr && fr < us, "{kb}");
    assert!(kb[fr..].lines().next().unwrap().contains("lovelace's"), "{kb}");
    assert!(!kb[us..].lines().next().unwrap().contains("lovelace's"), "{kb}");
    assert_eq!(t.seen.borrow().layouts, ["-layout de -variant nodeadkeys", "-layout gb"]);

    // Where the stick can't change it, the line names setup's layout.
    let stick = keyboard_stick(r#"{"at_setup":{"layout":"fr","variant":null},"canonical":{"layout":"de","variant":null,"from":"xkb"}}"#);
    let bsd = Where { os: Os::FreeBsd, ssh: false, serial: false };
    let mut t = t_with("stick-three", "lovelace", bsd, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(ui.flat("The backup password", 0).contains("lovelace's backup names French (AZERTY) (fr): set it by hand"));
}

#[test]
fn no_setup_keyboard_offers_the_machines_own() {
    // autoreviewed: original kept
    // No `at_setup` (a backup bko-store or an older tool wrote), null, or
    // "ssh" (typed on another computer's keyboard): the machine's German.
    for at in ["", r#""at_setup":null,"#, r#""at_setup":"ssh","#, r#""at_setup":{"layout":"F R","variant":null},"#] {
        let stick = keyboard_stick(&format!(r#"{{{at}"canonical":{{"layout":"de","variant":null,"from":"xkb"}},"desktop":[{{"source":"kxkbrc","layouts":[{{"layout":"fr","variant":null}}]}}]}}"#));
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Yes, B(B_KEYBOARD), Pick(4), Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit, "{at}");
        ui.done();
        let offer = ui.flat("Keyboard for the password", 0);
        assert!(offer.contains("lovelace used a German keyboard (de) when it was backed up.") && offer.contains("< Switch to German >"), "{at}: {offer}");
        assert!(offer.contains("Its desktop also had French (AZERTY) (fr)."), "{at}: {offer}");
        assert!(ui.flat("The backup password", 0).contains("Keyboard: German (de), from lovelace's backup."), "{at}");
        let kb = ui.text("Keyboard layout", 0);
        assert!(row_at(&kb, "(*) de ") < row_at(&kb, "( ) fr "), "{at}: {kb}");
        assert_eq!(t.seen.borrow().layouts[0], "-layout de", "{at}");
    }
    // Neither: no offer, and the line says the backup doesn't say.
    let stick = keyboard_stick(r#"{"at_setup":"ssh","canonical":null}"#);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Quit]]));
    t.app.run(&mut ui);
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password"]);
}

const L_US: &str = "-layout us";
const L_DE: &str = "-layout de";
const L_FR: &str = "-layout fr";
/// Their rows on the Keyboard screen while US is set and no machine chosen.
const R_US: usize = 0;
const R_DE: usize = 2;
const R_FR: usize = 4;

/// The Keyboard screen from Machine, with US set, ckbcomp failing on
/// NO_COMPILE's layouts and loadkeys on NO_LOAD's: the focus over MOVES,
/// then REPLIES, from the Keyboard screen on.
fn keyboard_tried(no_compile: &[&'static str], no_load: &[&'static str], moves: &[&[usize]], replies: &[Reply]) -> (T, Shots) {
    let mut t = tt("stick-three", "lovelace");
    {
        let mut s = t.seen.borrow_mut();
        s.console = L_US.into();
        s.no_compile = no_compile.to_vec();
        s.no_load = no_load.to_vec();
    }
    let mut ui = Shots::new(script(&[&start(), &[B(B_KEYBOARD)], replies, &[Reply::Quit]]));
    ui.inner.moves = moves.iter().map(|m| m.to_vec()).collect();
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    (t, ui)
}

/// QA 35: a layout that can't be loaded leaves the one there was, whatever
/// the focus loaded on its way there.
#[test]
fn a_layout_that_fails_leaves_the_one_there_was() {
    let failed = "French (AZERTY) (fr) couldn't be loaded, so the keyboard is as it was.";
    for (no_compile, no_load, moves) in [
        // German loaded on the way, French not even compiled.
        (&[L_FR][..], &[][..], &[1, R_DE, 3, R_FR][..]),
        // French's keys loaded in part, with or without German before.
        (&[][..], &[L_FR][..], &[1, R_DE, 3, R_FR][..]),
        (&[][..], &[L_FR][..], &[][..]),
    ] {
        let (t, ui) = keyboard_tried(no_compile, no_load, &[moves], &[Pick(R_FR), P]);
        let m = ui.flat("The layout didn't load", 0);
        assert!(m.contains(failed), "{m}");
        assert_eq!(t.seen.borrow().console, L_US, "as the message says: {no_compile:?} {no_load:?} {moves:?}");
        assert_eq!(t.app.keyboard.set, Xkb::of(&keyboard::US));
        assert!(ui.flat("Which machine is this?", 1).contains("Keyboard: English (US)."));
    }
    // Nothing loaded before it: nothing to put back.
    let (t, _) = keyboard_tried(&[L_FR], &[], &[&[]], &[Pick(R_FR), P]);
    assert_eq!(t.seen.borrow().layouts, [L_FR]);
    // The offer's layout, loaded in part.
    let stick = german_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    t.seen.borrow_mut().no_load = vec!["-layout de -variant nodeadkeys"];
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Yes, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(ui.flat("The layout didn't load", 0).contains("so the keyboard is as it was."));
    assert_eq!(t.seen.borrow().console, L_US);
    assert!(ui.flat("The backup password", 0).contains("Keyboard: English (US)."));
}

/// QA 35: the one there was can't be loaded either: the message says which
/// one the keyboard has, or that it isn't known, and so do the screens.
#[test]
fn a_layout_that_cant_be_put_back_is_said() {
    // German is what is left, after OK on French and after Back.
    for (replies, name) in [(&[Pick(R_FR), P][..], "French (AZERTY) (fr)"), (&[Back, P][..], "English (US)")] {
        let (t, ui) = keyboard_tried(&[L_FR, L_US], &[], &[&[R_DE, R_FR]], replies);
        let m = ui.flat("The layout didn't load", 0);
        assert!(m.contains(&format!("{name} couldn't be loaded, and the keyboard isn't as it was: it is set to German (de) now.")), "{m}");
        assert_eq!(t.seen.borrow().console, L_DE);
        assert_eq!(t.app.keyboard.set, Xkb { layout: "de".into(), variant: None });
        assert!(ui.flat("Which machine is this?", 1).contains("Keyboard: German (de)."));
    }
    // French's keys loaded in part: not known, until a layout loads.
    let (t, ui) = keyboard_tried(&[L_US], &[L_FR], &[&[R_DE]], &[Pick(R_FR), P]);
    let m = ui.flat("The layout didn't load", 0);
    assert!(m.contains("French (AZERTY) (fr) couldn't be loaded, and the keyboard isn't as it was: it is set to an unknown layout now."), "{m}");
    assert_eq!(t.seen.borrow().console, "half");
    assert!(ui.flat("Which machine is this?", 1).contains("Keyboard: an unknown layout."));
    let (t, ui) = keyboard_tried(&[L_US], &[L_FR], &[&[R_DE], &[]], &[Pick(R_FR), P, B(B_KEYBOARD), Pick(R_DE)]);
    let kb = ui.text("Keyboard layout", 1);
    assert!(kb.contains("(*) us              English (US)") && !kb.contains("unknown"), "{kb}");
    assert_eq!((t.seen.borrow().console.as_str(), t.app.keyboard.set.name().as_str()), (L_DE, "German (de)"));
    assert!(ui.flat("Which machine is this?", 2).contains("Keyboard: German (de)."));
    // Back then keeps what the focus loaded: there is nothing to go back to.
    let (t, ui) = keyboard_tried(&[L_US], &[L_FR], &[&[R_DE], &[R_DE]], &[Pick(R_FR), P, B(B_KEYBOARD), Back]);
    assert_eq!(ui.titles().iter().filter(|x| *x == "The layout didn't load").count(), 1);
    assert_eq!((t.seen.borrow().console.as_str(), t.app.keyboard.set.name().as_str()), (L_DE, "German (de)"));
}

/// Back and Esc put the layout there was back, as before; R_US by itself
/// is loaded again, even though it is the one set.
#[test]
fn back_from_the_keyboard_screen_puts_the_layout_back() {
    let (t, ui) = keyboard_tried(&[], &[], &[&[1, R_DE]], &[Back]);
    assert_eq!(t.seen.borrow().layouts, ["-layout de -variant nodeadkeys", L_DE, L_US]);
    assert_eq!((t.seen.borrow().console.as_str(), t.app.keyboard.set.name().as_str()), (L_US, "English (US)"));
    assert!(ui.flat("Which machine is this?", 1).contains("Keyboard: English (US)."));
    let (t, _) = keyboard_tried(&[], &[], &[&[]], &[Pick(R_US)]);
    assert_eq!(t.seen.borrow().layouts, [L_US]);
}

#[test]
fn plain_mode_transcripts() {
    for (name, typed) in [
        ("machine-password", "1\nwrong\nwrong again\ncorrect horse\n1\nl\n"),
        ("recovery", "1\n\nu\nharv qqqq\nlega winn thank year wave saus wort usef legal winn than yell\ny\n2\nl\n"),
    ] {
        let mut t = tt("stick-three", "lovelace");
        let mut pl = Plain::new(FakeLine::typed(typed), Lines::Utf8);
        let r = t.app.run(&mut pl);
        let out = pl.into_line().out;
        assert!(matches!(r, Exit::Done(0) | Exit::Quit), "{name}: {r:?}\n{out}");
        assert!(!out.contains('\x1b'), "no escape sequences at all");
        golden(&format!("tests/screens/app-plain-{name}.txt"), &out);
        if name == "recovery" {
            assert!(out.contains("Word 2, qqqq, isn't the start of any recovery word."), "{out}");
            assert!(out.contains("  1 legal      2 winner     3 thank      4 year"), "{out}");
        } else {
            assert!(out.contains("Your hint, saved when the backups were set up:"), "{out}");
            assert!(!out.contains("correct horse") && !out.contains("wrong again"), "nothing typed for a password shows");
        }
    }
}

#[test]
fn back_and_the_history() {
    // Machine -> Repository -> Back -> Machine; Machine has no Back.
    let mut t = tt("stick-three", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &[Pick(1), Back, Back, Pick(0), Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password", "Which machine is this?", "Which machine is this?", "The backup password", "Which machine is this?"]);
    let pw = ui.text("The backup password", 0);
    assert!(pw.contains("babbage's backups are kept on 10.0.0.5, at") && pw.contains("rest:http://10.0.0.5:8000/babbage"), "{pw}");
}

/// stick-three's document with `from` replaced by `to` once.
fn stick_with(from: &str, to: &str) -> String {
    let doc = String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap();
    assert!(doc.contains(from), "{from}");
    doc.replacen(from, to, 1)
}

#[test]
fn an_id_that_cant_be_checked_stops_as_a_mismatch_does() {
    // The repository's config has no readable id; then the stick's own is
    // too short to compare.  Neither lists a backup.
    for (config, stick) in [(Some(b"{\"version\":2}".to_vec()), None), (None, Some(stick_with(r#""repository_id":"fb1e7ec987523d2c""#, r#""repository_id":"fb1e""#)))] {
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
            f.config = config;
            f.stick = stick;
        });
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        let p = ui.flat("Problem: these aren't this machine's backups", 0);
        assert!(p.contains("The stick couldn't check these are lovelace's backups"), "{p}");
        assert!(!ran(&t).iter().any(|l| l.contains("snapshots")), "no backups read from a repository not checked");
    }
    // A typed address names no ID: nothing to check, on to the list.
    assert_eq!(repo::id_check(None, None), repo::IdCheck::NoneKept);
}

#[test]
fn a_machine_whose_address_cant_be_opened_is_blocked() {
    for bad in ["s3:bucket/lovelace", "sftp://bko:secret@nas.local/backotter/lovelace", "sftp:nas.local:/backotter/lovelace"] {
        let stick = stick_with(r#""url":"sftp://nas.local/backotter/lovelace""#, &format!(r#""url":"{bad}""#));
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let m = ui.flat("Which machine is this?", 0);
        assert!(m.contains("lovelace   can't be chosen: its backups' address isn't usable"), "{bad}: {m}");
        // OK on it stays on Machine: no repository is opened.
        assert_eq!(ui.titles(), ["Which machine is this?", "Which machine is this?"], "{bad}");
        assert!(!ran(&t).iter().any(|l| l.contains("rustic-bko")), "{bad}");
    }
}

#[test]
fn try_again_looks_for_bko_holt_again() {
    let mut t = tt("stick-three", "lovelace");
    // The first start's look: not there; Try again's: it is.
    t.seen.borrow_mut().holt_hidden = 1;
    let mut ui = Shots::new(script(&[&[B(B_TRY)], &start(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Problem: this stick's bko-holt", "Which machine is this?"]);
}

#[test]
fn a_report_isnt_made_without_its_strip_file() {
    let mut t = tt("stick-three", "mismatch");
    // Something in the strip file's place that can't be replaced.
    let strip = t.app.session.path("strip");
    fs::create_dir(&strip).unwrap();
    fs::write(strip.join("x"), b"x").unwrap();
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_REPORT), Reply::Ok, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let m = ui.flat("The report couldn't be made", 0);
    assert!(m.contains("couldn't be written, so no report was made"), "{m}");
    assert!(!ran(&t).iter().any(|l| l.contains("report-bug")), "never a report with the hint left in");
    fs::remove_dir_all(&strip).unwrap();
}

#[test]
fn a_dry_run_says_so_on_every_screen() {
    let version = String::from_utf8(fixture("scenarios/stick-three/01-version/stdout")).unwrap().replace(r#""no_commit":false"#, r#""no_commit":true"#);
    let mut t = t_with("stick-three", "mismatch", LINUX, true, |f| f.version = Some(version.clone()));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_REPORT), P, Reply::Ok, Back, Back, B(B_LOCATION), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(ui.shots.len() >= 5, "{:?}", ui.titles());
    for (title, c) in &ui.shots {
        let top = c.dump(Lines::Utf8, false).lines().next().unwrap_or("").to_string();
        assert!(top.starts_with(" BackOtter rescue   DRY RUN: nothing will be written"), "{title}: {top}");
    }
    ui.golden("Which machine is this?", 0, "machine-dry-run");
    // Plain mode: a line before each title.
    let mut t = t_with("stick-three", "lovelace", LINUX, true, |f| f.version = Some(version));
    let mut pl = Plain::new(FakeLine::typed("t\n"), Lines::Utf8);
    t.app.run(&mut pl);
    let out = pl.into_line().out;
    assert!(out.contains("DRY RUN: nothing will be written\nWhich machine is this?\n"), "{out}");
    assert!(out.contains("DRY RUN: nothing will be written\nWhere is the backup?\n"), "{out}");
}

#[test]
fn plain_mode_uses_the_kept_password_from_its_menu() {
    let mut t = tt("stick-three", "lovelace");
    // The password, Back from Snapshot, Enter alone, p: the kept one.
    let mut pl = Plain::new(FakeLine::typed("1\ncorrect horse\nb\n\np\n1\n"), Lines::Utf8);
    assert_eq!(t.app.run(&mut pl), Exit::Quit);
    let out = pl.into_line().out;
    let flat = out.replace('\n', " ");
    assert!(out.contains("Type the backup password, or press Enter alone for other choices:"), "{out}");
    assert!(flat.contains("The password typed before is kept: press Enter alone, then p, to use it again."), "{out}");
    assert!(out.contains("p) use the password typed before"), "{out}");
    assert!(!out.contains("empty field"), "{out}");
    let opened = ran(&t).iter().filter(|l| l.ends_with("cat config")).count();
    assert_eq!(opened, 2, "opened twice, with one password typed");
    assert_eq!(t.app.snap.as_deref().map(|s| &s[..8]), Some("a7f3c901"));
}

#[test]
fn a_variant_the_stick_hasnt_offers_its_base_layout() {
    let stick = stick_with(r#""keyboard":null"#, r#""keyboard":{"canonical":{"layout":"de","variant":"neo","from":"xkb"}}"#);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Yes, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let offer = ui.flat("Keyboard for the password", 0);
    assert!(offer.contains("lovelace used a German keyboard (de, neo) when it was backed up."), "{offer}");
    assert!(offer.contains("This stick has German, but not its \"neo\" variant"), "{offer}");
    assert_eq!(t.seen.borrow().layouts, ["-layout de"], "the base layout, no variant");
    assert_eq!(t.app.keyboard.set, Xkb { layout: "de".into(), variant: None });
    // A layout the stick hasn't at all: no offer.
    let stick = stick_with(r#""keyboard":null"#, r#""keyboard":{"canonical":{"layout":"zz","variant":"neo","from":"xkb"}}"#);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Quit]]));
    t.app.run(&mut ui);
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password"]);
}

#[test]
fn the_offer_is_once_per_machine_with_no_install_id_too() {
    let stick = german_stick().replacen(r#""install_id":"0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90""#, r#""install_id":"""#, 1);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::No, Back, Pick(0), Reply::Quit]]));
    t.app.run(&mut ui);
    assert_eq!(ui.titles().iter().filter(|x| *x == "Keyboard for the password").count(), 1);
}

// ---- RT12: Disks, Passphrases, Resume, Review ----

use super::disks::{B_DONE, B_KEEP, B_SHRINK};
use super::review::{B_ADVANCED, B_COMMANDS, B_GO_ON, B_START_AGAIN, B_UNDO};
use Reply::{Choices, Secrets, Serials};

/// Machine, the password, the newest backup: up to Disks' first plan.
fn to_disks() -> Vec<Reply> {
    script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), P]])
}

fn disks_t(scenario: &str, dry_run: bool) -> T {
    let s = scenario.to_string();
    let version = dry_run.then(|| String::from_utf8(fixture("scenarios/app-dry/01-version/stdout")).unwrap());
    t_with("stick-three", "lovelace", LINUX, dry_run, move |f| {
        f.disks = s;
        f.version = version;
    })
}

/// The one run Review confirmed.
fn only_run(t: &T) -> holt_args::Load {
    assert_eq!(t.app.reviewed.len(), 1, "{:#?}", t.app.reviewed);
    t.app.reviewed[0].clone()
}

fn holt_lines(t: &T) -> Vec<(String, Vec<(String, String)>)> {
    t.seen.borrow().ran.iter().filter(|(l, _, _)| l.starts_with("/fake/bin/bko-holt load")).map(|(l, e, _)| (l.clone(), e.clone())).collect()
}

#[test]
fn lovelace_from_disks_to_review() {
    let mut t = disks_t("app-lovelace", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        // Old disk 1's list, the Crucial, much bigger: keep the sizes.
        &[Pick(0), Pick(0), Pick(0), P],
        // OK: the plan with both named, the status.
        &[B(B_DONE), P, P],
        // The passphrase: two that differ, then two the same.
        &[Secrets(vec![pass.clone(), b"two wordz".to_vec()]), Secrets(vec![pass.clone(), pass.clone()]), P],
        // Review: a wrong serial, then the right ones.
        &[P, Serials(vec!["000000".into(), "xk7hpl".into()]), Serials(vec!["F3A9C1".into(), "XK7HPL".into()])],
        &[P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(
        ui.titles()[3..],
        [
            "Where each disk goes",
            "Old disk 1 of 2: where does it go?",
            "This disk is much bigger",
            "Where each disk goes",
            "Passphrase 1 of 1",
            "Passphrase 1 of 1",
            "Ready to restore",
            "Ready to restore",
            "Problem: the restore stopped at \"Make partitions\""
        ]
    );
    let d = ui.text("Where each disk goes", 0);
    assert!(d.contains("Old disk 1: Samsung SSD 870 EVO 500GB, 500 GB, the system"), "{d}");
    assert!(d.contains("-> no disk chosen yet"), "{d}");
    assert!(ui.flat("Where each disk goes", 0).contains("-> the same disk, found by its serial WD-WCC4M5XK7HPL"), "{d}");
    assert!(d.contains("Not offered:  SanDisk Ultra, 32.0 GB: this stick, never a target"), "{d}");
    let one = ui.text("Old disk 1 of 2: where does it go?", 0);
    assert!(one.contains("(*) CT1000P3PSSD8           1.00 TB  serial 2318E6F3A9C1"), "{one}");
    assert!(one.contains("500 GB bigger: left free"), "{one}");
    assert!(one.contains("( ) KINGSTON SA400S37480G    480 GB  serial 50026B7782A1F3C4"), "{one}");
    assert!(one.contains("has data: 1 partition, ext4 \"photos\", 312 GB used"), "{one}");
    assert!(one.contains("20.0 GB smaller: / would shrink from 465 GB to 445 GB"), "{one}");
    assert!(one.contains("Already used:  WDC WD20EFRX-68EUZN0, for old disk 2"), "{one}");
    let chosen = ui.text("Where each disk goes", 1);
    assert!(chosen.contains("-> CT1000P3PSSD8, 1.00 TB, serial 2318E6F3A9C1") && chosen.contains("chosen by you"), "{chosen}");
    assert!(ui.flat("Passphrase 1 of 1", 1).contains("The two didn't match"), "the mismatch is said");
    let review = ui.text("Ready to restore", 0);
    assert!(review.contains("ERASED  1.00 TB  CT1000P3PSSD8          2318E6F3A9C1"), "{review}");
    assert!(review.contains("ERASED  2.00 TB  WDC WD20EFRX-68EUZN0   WD-WCC4M5XK7HPL"), "{review}");
    assert!(ui.flat("Ready to restore", 0).contains("Restore lovelace (Debian 13) from the backup of 22 Nov 2026 02:00 UTC+01:00, 61.2 GB."), "{review}");
    assert!(ui.flat("Ready to restore", 1).contains("isn't the end of its serial"), "the wrong serial is named");
    // Every run's arguments: the key file is the session's, 0600, never
    // in argv; Review's plan names both disks to erase; nothing commits.
    let dir = t.app.session.dir.clone();
    let key = dir.join("k0");
    assert_eq!(fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read(&key).unwrap(), pass);
    let lines = holt_lines(&t);
    assert!(lines.iter().all(|(l, e)| !l.contains("--commit") && !l.contains("two words") && e.is_empty()), "{lines:#?}");
    let review_plan = &lines.last().unwrap().0;
    assert!(review_plan.contains(&format!("--key-file cryptroot={} --key-file cryptsrv={}", key.display(), key.display())), "{review_plan}");
    assert!(review_plan.contains("--map sda=/dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1 --map sdb=/dev/disk/by-id/ata-WDC_WD20EFRX-68EUZN0_WD-WCC4M5XK7HPL"), "{review_plan}");
    assert!(review_plan.contains("--erase /dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1 --erase /dev/disk/by-id/ata-WDC_WD20EFRX-68EUZN0_WD-WCC4M5XK7HPL"), "{review_plan}");
    assert!(review_plan.contains(" --through plan "), "{review_plan}");
    // Review's plan names each disk to confirm --only-disk, so bko-holt
    // leaves every other disk alone (approved 2026-12-09 by the user);
    // Disks' plans and the status before Review name none.
    let only = "--erase /dev/disk/by-id/ata-WDC_WD20EFRX-68EUZN0_WD-WCC4M5XK7HPL --only-disk /dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1 --only-disk /dev/disk/by-id/ata-WDC_WD20EFRX-68EUZN0_WD-WCC4M5XK7HPL --snapshot ";
    assert!(review_plan.contains(only), "{review_plan}");
    assert!(lines[..lines.len() - 1].iter().all(|(l, _)| !l.contains("--only-disk")), "{lines:#?}");
    // The run Review confirmed: its arguments, --through close, the
    // plan's hash, --commit.
    let run = only_run(&t);
    let words: Vec<String> = holt_args::argv(&HoltCmd::Load(&run), false).iter().map(|x| x.to_string_lossy().to_string()).collect();
    let w = words.join(" ");
    let sha = t.app.plan.as_ref().unwrap().plan_sha256.clone();
    assert!(w.contains("--through close") && w.ends_with("--commit") && w.contains(&format!("--expect-plan {sha}")), "{w}");
    assert!(w.contains(only), "the run names the same disks: {w}");
    let dry: Vec<String> = holt_args::argv(&HoltCmd::Load(&run), true).iter().map(|x| x.to_string_lossy().to_string()).collect();
    assert!(!dry.iter().any(|x| x == "--commit") && dry.iter().any(|x| x == "--erase"), "a dry run: --erase, never --commit");
    // The layout: bko-holt's copy off the stick, the session's own file,
    // once; nothing mounted for it.
    let layout = dir.join("layout.json");
    let r = ran(&t);
    let copies: Vec<&String> = r.iter().filter(|l| l.contains(" stick --copy ")).collect();
    assert_eq!(copies, [&format!("/fake/bin/bko-holt stick --copy 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 {} --json", layout.display())], "{r:#?}");
    assert!(!r.iter().any(|l| l.contains("mount")), "{r:#?}");
    assert_eq!(fs::read(&layout).unwrap(), fixture("scenarios/stick-layouts/03-copy/out"));
    assert_eq!(fs::metadata(&layout).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(lines.iter().all(|(l, _)| l.starts_with(&format!("/fake/bin/bko-holt load {} --json", layout.display()))), "{lines:#?}");
    ui.golden("Where each disk goes", 0, "disks");
    ui.golden("Old disk 1 of 2: where does it go?", 0, "one-disk");
    ui.golden("This disk is much bigger", 0, "much-bigger");
    ui.golden("Where each disk goes", 1, "disks-chosen");
    ui.golden("Passphrase 1 of 1", 0, "passphrase");
    ui.golden("Ready to restore", 0, "review");
    drop(t.app);
    assert!(!key.exists() && !dir.exists(), "the key file is wiped with the session");
}

#[test]
fn the_kingstons_offer_then_review_says_the_shrink() {
    let mut t = disks_t("app-lovelace", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        // Old disk 1's list, the Kingston: the offer's second plan.
        &[Pick(0), Pick(1), P, B(B_SHRINK), P],
        &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[B(B_COMMANDS), P, Serials(vec!["A1F3C4".into(), "XK7HPL".into()]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let offer = ui.flat("This disk is a little smaller", 0);
    assert!(offer.contains("KINGSTON SA400S37480G, is 480 GB: 20.0 GB smaller"), "{offer}");
    assert!(offer.contains("/ will shrink from 465 GB to 445 GB, by 4.3 %"), "{offer}");
    assert!(offer.contains("Space used on /: 41.7 GB, so it fits with room to spare, not counting any snapshots."), "{offer}");
    let screen = ui.text("This disk is a little smaller", 0);
    assert!(screen.contains("< Shrink the system partition >") && screen.contains("< Another disk >"), "{screen}");
    assert_eq!(t.app.fit, vec![("sda".to_string(), holt_args::Fit::Pct(5), false)]);
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("/ (the system partition) shrinks by 4.3 %, 465 GB to 445 GB."), "{review}");
    assert!(review.contains("The encrypted disks open with the passphrase you typed."), "{review}");
    let cmds = ui.text("Every command, in order", 0);
    assert!(cmds.contains("# ---- partition ----") && cmds.contains("wipefs --all /dev/sda"), "{cmds}");
    let lines = holt_lines(&t);
    assert!(lines.iter().filter(|(l, _)| !l.contains("--only status")).skip(1).all(|(l, _)| l.contains("--fit sda=5")), "{lines:#?}");
    assert!(!lines.iter().any(|(l, _)| l.contains("--fit-largest") || l.contains("--fit sdb")), "old disk 1's fit alone: {lines:#?}");
    let run = only_run(&t);
    assert_eq!(run.fit, vec![("sda".to_string(), holt_args::Fit::Pct(5))]);
    // A shrink agreed: bko-holt takes no --reformat with --fit, so Review
    // offers no Advanced.
    assert!(!ui.text("Ready to restore", 0).contains("< Advanced >"), "{}", ui.text("Ready to restore", 0));
    ui.golden("This disk is a little smaller", 0, "offer-smaller");
    ui.golden("Ready to restore", 0, "review-fit");
    ui.golden("Every command, in order", 0, "commands");
}

/// The Crucial, much bigger: / grown to fill it (`--fit sda=fill`,
/// RT10n), and Review says so.
#[test]
fn the_crucial_grown_to_fill_then_review_says_so() {
    let mut t = disks_t("app-lovelace", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        // Old disk 1's list, the Crucial: grow, its second plan
        // (--fit sda=fill), then the overview's.
        &[Pick(0), Pick(0), Pick(1), P, P],
        &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let one = ui.flat("Old disk 1 of 2: where does it go?", 0);
    assert!(one.contains("500 GB bigger: left free, or / grows (you choose)"), "{one}");
    let big = ui.flat("This disk is much bigger", 0);
    assert!(big.contains("Or the system partition (/) can grow to fill it:") && big.contains("New size:    965 GB"), "{big}");
    let rows = ui.text("This disk is much bigger", 0);
    assert!(rows.contains("(*) Keep the old sizes, and leave 500 GB free") && rows.contains("( ) Grow / to 965 GB, to fill the disk"), "keeping is chosen at first: {rows}");
    assert_eq!(t.app.fit, vec![("sda".to_string(), holt_args::Fit::Fill, true)]);
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("/ grows from 465 GB to 965 GB, to fill the disk, as you chose."), "{review}");
    let lines = holt_lines(&t);
    assert!(lines.iter().filter(|(l, _)| !l.contains("--only status")).skip(1).all(|(l, _)| l.contains("--fit sda=fill")), "{lines:#?}");
    ui.golden("Ready to restore", 0, "review-grow");
}

/// The Crucial, much bigger, where bko-holt says / keeps its size
/// (`grow.mount_stays`: the ext4 in cryptroot didn't fill its device):
/// every screen names sda3 as what grows, and says / stays, Review too.
#[test]
fn a_grow_that_leaves_the_mount_its_size_names_the_partition() {
    let mut t = disks_t("app-lovelace-stays", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(1), P, P],
        &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let one = ui.flat("Old disk 1 of 2: where does it go?", 0);
    assert!(one.contains("500 GB bigger: left free, or sda3 grows (you choose)") && !one.contains("or / grows"), "{one}");
    let big = ui.flat("This disk is much bigger", 0);
    assert!(big.contains("Or the largest partition (sda3) can grow to fill it:"), "{big}");
    assert!(big.contains("The system partition (/) keeps its size: bko-holt says dm-0: the ext4 was 373 GiB in a 433 GiB device, so it keeps that size and the spare room grows."), "{big}");
    let rows = ui.text("This disk is much bigger", 0);
    assert!(rows.contains("( ) Grow sda3 to 965 GB, to fill the disk"), "{rows}");
    // No grow.lv in its plan (an older bko-holt): no third row.
    assert!(!rows.contains("Grow sda3 and"), "{rows}");
    assert_eq!(t.app.fit, vec![("sda".to_string(), holt_args::Fit::Fill, true)]);
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("sda3 grows from 465 GB to 965 GB, to fill the disk, as you chose.  / keeps its size: the new room is left inside sda3."), "{review}");
    assert!(!review.contains("/ grows"), "{review}");
}

/// app-lovelace-lv (holt-json.md's open question 37): sda3 holds LVM
/// inside its LUKS, / the linear LV vg/root.  FILL_LV: the stick's
/// bko-holt lists `fit_fill_lv`.
fn lv_t(fill_lv: bool) -> T {
    let version = fill_lv.then(|| String::from_utf8(fixture("scenarios/app-lovelace-lv/01-version/stdout")).unwrap());
    t_with("stick-three", "lovelace", LINUX, false, move |f| {
        f.disks = "app-lovelace-lv".into();
        f.version = version;
    })
}

/// The Crucial, much bigger, sda3 holding LVM: the third row grows sda3
/// and / (vg/root) with it (`--fit sda=fill-lv`), and Review says so.
#[test]
fn the_crucial_grown_with_its_lv_then_review_says_so() {
    let mut t = lv_t(true);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        // Old disk 1's list, the Crucial: the third row, its second plan
        // (--fit sda=fill-lv), then the overview's.
        &[Pick(0), Pick(0), Pick(2), P, P],
        &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(t.app.fit_fill_lv);
    let one = ui.flat("Old disk 1 of 2: where does it go?", 0);
    assert!(one.contains("500 GB bigger: left free, or / grows (you choose)"), "{one}");
    let big = ui.flat("This disk is much bigger", 0);
    assert!(big.contains("Or the largest partition (sda3) can grow to fill it, and the system partition (/, LVM's vg/root inside LUKS on sda3) with it:"), "{big}");
    assert!(big.contains("Grown alone, sda3 leaves / its size: the new room stays free in vg."), "{big}");
    let rows = ui.text("This disk is much bigger", 0);
    assert!(rows.contains("(*) Keep the old sizes, and leave 500 GB free") && rows.contains("( ) Grow sda3 to 965 GB, to fill the disk"), "{rows}");
    assert!(rows.contains("( ) Grow sda3 and / (vg/root) to fill the disk: / to 948 GB"), "{rows}");
    assert_eq!(t.app.fit, vec![("sda".to_string(), holt_args::Fit::FillLv, true)]);
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("sda3 grows from 465 GB to 965 GB, to fill the disk, and / (vg/root) from 448 GB to 948 GB with it, as you chose."), "{review}");
    let lines = holt_lines(&t);
    assert!(lines.iter().filter(|(l, _)| !l.contains("--only status")).skip(1).all(|(l, _)| l.contains("--fit sda=fill-lv")), "{lines:#?}");
    ui.golden("This disk is much bigger", 0, "much-bigger-lv");
    ui.golden("Ready to restore", 0, "review-grow-lv");
}

/// The third row's other branches (app-lovelace-lv): the partition-only
/// Grow beside it still `--fit sda=fill`; a third row its second plan
/// refuses (the row goes, bko-holt's reason said as why / keeps its
/// size); an LV bko-holt says can't grow (`grow.lv.possible` false: no
/// third row, its why); a
/// stick's bko-holt without `fit_fill_lv` (the screen as before, word for
/// word); and a plan with no `grow.lv` (an older bko-holt: the same).
#[test]
fn the_lv_rows_branches() {
    let run = |fill_lv: bool, picks: Vec<Reply>| {
        let mut t = lv_t(fill_lv);
        let mut ui = Shots::new(script(&[&to_disks(), &picks]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        (t, ui)
    };
    // The partition-only Grow: fill, as before.
    let (t, _) = run(true, vec![Pick(0), Pick(0), Pick(1), P, P, Reply::Quit]);
    assert_eq!(t.app.fit, vec![("sda".to_string(), holt_args::Fit::Fill, true)]);
    assert!(holt_lines(&t).iter().skip(1).all(|(l, _)| l.contains("--fit sda=fill") && !l.contains("fill-lv")));
    // The Crucial 2 TB: the third row chosen, its second plan refuses it.
    let (t, ui) = run(true, vec![Pick(0), Pick(1), Pick(2), P, Back, Reply::Quit]);
    // Back on the list, the refused third row's disk says sda3 grows, as
    // with no third row (rescue-screens.md), the others / as before.
    let after = ui.flat("Old disk 1 of 2: where does it go?", 1);
    assert!(after.contains("1.50 TB bigger: left free, or sda3 grows (you choose)"), "{after}");
    assert!(!after.contains("1.50 TB bigger: left free, or / grows"), "{after}");
    let again = ui.flat("This disk is much bigger", 1);
    assert!(again.contains("The system partition (/) keeps its size: bko-holt says vg/root is the origin of a snapshot, and version 1 grows a linear LV"), "{again}");
    assert!(!again.contains("the volume group vg grows by"), "{again}");
    let rows = ui.text("This disk is much bigger", 1);
    assert!(rows.contains("( ) Grow sda3 to") && !rows.contains("Grow sda3 and"), "the row goes: {rows}");
    assert!(t.app.fit.is_empty() && t.app.map.is_empty(), "{:?}", t.app.fit);
    assert!(holt_lines(&t).iter().any(|(l, _)| l.contains("--fit sda=fill-lv")), "the second plan ran");
    // The Crucial 4 TB: the LV can't grow; no third row, and why.
    let (t, ui) = run(true, vec![Pick(0), Pick(2), Reply::Quit]);
    let big = ui.flat("This disk is much bigger", 0);
    assert!(big.contains("Or the largest partition (sda3) can grow to fill it:"), "{big}");
    assert!(big.contains("The system partition (/) keeps its size: bko-holt says the ext4 on vg/root was 400 GiB in a 417 GiB LV at the backup, so it keeps its size."), "{big}");
    let rows = ui.text("This disk is much bigger", 0);
    assert!(rows.contains("( ) Grow sda3 to") && !rows.contains("Grow sda3 and"), "{rows}");
    assert!(!holt_lines(&t).iter().any(|(l, _)| l.contains("--fit")), "no second plan for a row not offered");
    // No fit_fill_lv on the stick: the screen as before, word for word.
    let (t, ui) = run(false, vec![Pick(0), Pick(0), Reply::Quit]);
    assert!(!t.app.fit_fill_lv);
    let one = ui.flat("Old disk 1 of 2: where does it go?", 0);
    assert!(one.contains("500 GB bigger: left free, or sda3 grows (you choose)"), "{one}");
    let big = ui.flat("This disk is much bigger", 0);
    assert!(big.contains("Or the largest partition (sda3) can grow to fill it:") && big.contains("Old size:    465 GB") && big.contains("New size:    965 GB"), "{big}");
    assert!(!big.contains("vg/root") && big.contains("keeps its size: bko-holt says the volume group vg grows by"), "{big}");
    assert!(!ui.text("This disk is much bigger", 0).contains("Grow sda3 and"));
}

/// A disk bko-holt can't resize onto (holt-json.md's open question 36):
/// its row and text give the space used at the backup where the plan has
/// it (`sizes[].used_bytes`), and nothing more where it is null.
#[test]
fn cant_resize_says_the_space_used_where_the_plan_gives_it() {
    let src = plan::Pair { source: plan::Source { name: "sda".into(), size_bytes: 500_107_862_016, ..Default::default() }, target: None };
    let size = |used: Option<u64>| plan::Size { source: "sda".into(), verdict: "cant_resize".into(), mount: Some("/".into()), used_bytes: used, why: Some("bko-holt doesn't resize a pool.".into()), ..Default::default() };
    let disk = |z: plan::Size| plan::Disk { node: "sde".into(), size_bytes: 400_088_457_216, sizes: vec![z], ..Default::default() };
    let (row, why) = super::disks::size_line_for_test(&src, &disk(size(Some(41_700_000_000))), true);
    assert_eq!(row.as_deref(), Some("too small: / can't be made smaller here; 41.7 GB in use at the backup"));
    assert_eq!(why.as_deref(), Some("bko-holt doesn't resize a pool.  /: 41.7 GB in use at the backup.  Choose another disk."));
    // bko-holt's reasons mostly have no full stop of their own.
    let why_of = |w: &str| super::disks::size_line_for_test(&src, &disk(plan::Size { why: Some(w.into()), ..size(None) }), true).1;
    assert_eq!(why_of("SteamOS with --fit isn't restored in version 1").as_deref(), Some("SteamOS with --fit isn't restored in version 1.  Choose another disk."));
    let (row, why) = super::disks::size_line_for_test(&src, &disk(size(None)), true);
    assert_eq!(row.as_deref(), Some("too small: / can't be made smaller here"));
    assert_eq!(why.as_deref(), Some("bko-holt doesn't resize a pool.  Choose another disk."));
}

/// The size branches a hand-set plan reaches (app-lovelace-edge): a Grow
/// the second plan refuses (the row goes, bko-holt's reason said), a
/// grow bko-holt says isn't possible (Keep alone), a shrink past 99 %
/// only `--fit sda=fill` takes (the user decides, fill passed), and an
/// older bko-holt's `beyond_limit` (another disk only).
#[test]
fn the_size_branches_past_the_usual() {
    let run = |picks: Vec<Reply>| {
        let mut t = disks_t("app-lovelace-edge", false);
        let mut ui = Shots::new(script(&[&to_disks(), &picks]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        (t, ui)
    };
    // The Crucial: Grow chosen, its second plan refuses it.
    let (t, ui) = run(vec![Pick(0), Pick(0), Pick(1), P, Reply::Quit]);
    let one = ui.flat("Old disk 1 of 2: where does it go?", 0);
    assert!(one.contains("500 GB bigger: left free, or / grows (you choose)"), "{one}");
    // The rows past the first, as the list draws them (it scrolls).
    let p = t.app.plan.clone().unwrap();
    let row = |node: &str| super::disks::size_line_for_test(&p.disks[0], p.candidates.iter().find(|c| c.node == node).unwrap(), true);
    assert_eq!(row("nvme1n1"), (Some("1.50 TB bigger: left free".to_string()), None));
    assert_eq!(row("sdd"), (Some("much smaller: / would shrink from 465 GB to 3.70 GB, 99.2 %".to_string()), None));
    assert_eq!(row("sde"), (Some("much smaller: / would shrink from 465 GB to 1.70 GB, 99.6 %".to_string()), None));
    let again = ui.flat("This disk is much bigger", 1);
    assert!(again.contains("The system partition (/) can't grow to fill it: --fit sda=fill: the layout it fits isn't one load can read back"), "{again}");
    let rows = ui.text("This disk is much bigger", 1);
    assert!(rows.contains("(*) Keep the old sizes") && !rows.contains("Grow"), "the row goes: {rows}");
    assert!(t.app.fit.is_empty() && t.app.map.is_empty(), "{:?}", t.app.fit);
    assert!(holt_lines(&t).iter().any(|(l, _)| l.contains("--fit sda=fill")), "the second plan ran");
    // The Crucial 2 TB: bko-holt says it can't grow; Keep alone, and why.
    let (t, ui) = run(vec![Pick(0), Pick(1), Reply::Quit]);
    let big = ui.flat("This disk is much bigger", 0);
    assert!(big.contains("can't grow to fill it: --fit sda=fill: sda3 holds LUKS, and the dump doesn't say what was opened on it"), "{big}");
    assert!(!ui.text("This disk is much bigger", 0).contains("Grow"));
    assert!(!holt_lines(&t).iter().any(|(l, _)| l.contains("--fit")), "no second plan for a grow not offered");
    // The Kingston 8 GB: past 99 %, the user decides, and fill does it.
    let (t, ui) = run(vec![Pick(0), Pick(2), P, Pick(0), P, Reply::Quit]);
    let decide = ui.flat("This disk is much smaller: you decide", 0);
    assert!(decide.contains("To fit, the system partition (/) would shrink by 99.2 %:") && decide.contains("New size:    3.70 GB"), "{decide}");
    let rows = ui.text("This disk is much smaller: you decide", 0);
    assert!(rows.contains("( ) Shrink / to 3.70 GB and restore onto KINGSTON SA400S37008G"), "{rows}");
    assert_eq!(t.app.fit, vec![("sda".to_string(), holt_args::Fit::Fill, true)]);
    let lines = holt_lines(&t);
    assert!(lines.iter().skip(1).all(|(l, _)| l.contains("--fit sda=fill")), "{lines:#?}");
    // The Toshiba 4 GB, an older bko-holt's beyond_limit: another disk only.
    let (t, ui) = run(vec![Pick(0), Pick(3), Reply::Quit]);
    let decide = ui.flat("This disk is much smaller: you decide", 0);
    assert!(decide.contains(s::BEYOND_LIMIT), "{decide}");
    let rows = ui.text("This disk is much smaller: you decide", 0);
    assert!(rows.contains("Choose another disk") && !rows.contains("Shrink"), "{rows}");
    assert!(t.app.fit.is_empty() && holt_lines(&t).len() == 1, "no second plan");
}

/// A stick whose bko-holt lists no `fit_per_disk` (no `--fit`): no size
/// changes, said, never a usage error.  The Kingston can't be taken; the
/// Crucial keeps the old sizes, with no Grow.
#[test]
fn a_bko_holt_without_fit_keeps_the_sizes() {
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.no_fit = true;
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[Pick(0), Pick(1), Pick(0), Pick(0), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(!t.app.fit_per_disk);
    let big = ui.flat("This disk is much bigger", 0);
    assert!(big.contains("can't grow to fill it: this stick's bko-holt can't change partition sizes (it has no --fit)."), "{big}");
    let rows = ui.text("This disk is much bigger", 0);
    assert!(rows.contains("(*) Keep the old sizes") && !rows.contains("Grow"), "{rows}");
    let one = ui.flat("Old disk 1 of 2: where does it go?", 0);
    assert!(one.contains("500 GB bigger: left free") && !one.contains("or / grows"), "{one}");
    assert!(t.app.fit.is_empty() && t.app.map.len() == 1, "{:?} {:?}", t.app.fit, t.app.map);
    assert!(!holt_lines(&t).iter().any(|(l, _)| l.contains("--fit")), "no --fit ever passed");
    // Its Kingston row is refused with the reason, as the list's others.
    let p = t.app.plan.clone().unwrap();
    let k = p.candidates.iter().find(|c| c.node == "sda").unwrap();
    let (_, why) = super::disks::size_line_for_test(&p.disks[0], k, false);
    assert_eq!(why.as_deref(), Some(s::NO_FIT_SMALLER));
}

#[test]
fn too_small_for_the_data_and_the_users_decision() {
    let mut t = disks_t("app-lovelace-small", false);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        // The Transcend can't be taken (the app checks too); the WDC 320
        // GB opens the decision, OK with nothing chosen says so.
        &[Pick(0), Pick(1), Pick(0), P, Pick(0), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let one = ui.text("Old disk 1 of 2: where does it go?", 0);
    assert!(one.contains("much smaller: / would shrink from 465 GB to 285 GB, 38.7 %"), "{one}");
    assert!(one.contains("too small: / uses 41.7 GB; the most it could get is 28.9 GB"), "{one}");
    let decide = ui.flat("This disk is much smaller: you decide", 0);
    assert!(decide.contains("To fit, the system partition (/) would shrink by 38.7 %:") && decide.contains("New size:    285 GB") && decide.contains("Space used:  41.7 GB at the backup"), "{decide}");
    let rows = ui.text("This disk is much smaller: you decide", 0);
    assert!(rows.contains("( ) Shrink / to 285 GB and restore onto WDC WD3200AAKX") && rows.contains("( ) Choose another disk"), "nothing chosen at first: {rows}");
    assert_eq!(t.app.fit, vec![("sda".to_string(), holt_args::Fit::Pct(39), true)], "the user's decision");
    assert_eq!(t.app.map.len(), 1);
    ui.golden("Old disk 1 of 2: where does it go?", 0, "too-small");
    ui.golden("This disk is much smaller: you decide", 0, "decide");
}

#[test]
fn recorded_debian13_resumes_on_the_disks_it_made() {
    // The recorded plan and the status after its partition stage: this
    // session's records show the disks were made, and status says Go on.
    let mut t = disks_t("app-rec-debian13", false);
    let pass = b"for md1".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![pass.clone()]), P],
        // Neither has a serial: each its size and kernel name, which tell
        // the two alike apart.
        &[B(B_GO_ON), P, Serials(vec!["12.9 GB".into(), "12.9gb".into()]), Serials(vec!["12.9 GB vdb".into(), "12.9gb VDC".into()]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let d = ui.text("Where each disk goes", 0);
    assert!(d.contains("Old disk 1: vda, 12.9 GB, the system") && d.contains("-> vdb, 12.9 GB, no serial"), "{d}");
    assert!(ui.flat("Where each disk goes", 0).contains("vda, 23.6 GB: holds the system running now, never a target"), "{d}");
    let pp = ui.flat("Passphrase 1 of 1", 0);
    assert!(pp.contains("type the passphrase given the first time"), "a resume asks once: {pp}");
    assert!(!ui.text("Passphrase 1 of 1", 0).contains("Type it again"), "one field");
    let r = ui.text("A restore was started here before", 0);
    assert!(r.contains("[x] Make partitions") && r.contains("[ ] Set up encryption"), "{r}");
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("Nothing is erased: the restore goes on from \"Set up encryption\""), "{review}");
    let r = ui.text("Ready to restore", 0);
    assert!(r.contains("goes on 12.9 GB  vdb ") && r.contains("no serial: type 12.9 GB vdb") && r.contains("no serial: type 12.9 GB vdc"), "{r}");
    assert!(review.contains("A disk with no serial of its own is confirmed by its size and name here instead, as its row shows: 12.9 GB vdb."), "{review}");
    let wrong = ui.flat("Ready to restore", 1);
    assert!(wrong.contains("Disk 1 has no serial of its own: type 12.9 GB vdb, its size and name."), "the size alone isn't it: {wrong}");
    let stages: Vec<holt_args::Stage> = t.app.reviewed.iter().map(|l| l.stage.clone()).collect();
    let want: Vec<holt_args::Stage> = ["assemble", "format", "mount", "restore", "boot", "close"].iter().map(|x| holt_args::Stage::Only(x.to_string())).collect();
    assert_eq!(stages, want, "Go on: each stage from status's next, alone");
    let run = t.app.reviewed[0].clone();
    assert!(t.app.reviewed.iter().all(|l| l.erase.is_empty()), "Go on erases nothing");
    assert_eq!(t.seen.borrow().loads, ["10-plan", "11-plan", "14-status", "15-status", "13-plan"]);
    assert!(run.commit && run.expect_plan.is_some());
    ui.golden("Where each disk goes", 0, "disks-recorded");
    ui.golden("A restore was started here before", 0, "resume");
    ui.golden("Ready to restore", 0, "review-go-on");
}

#[test]
fn advanced_changes_a_filesystem_and_clears_the_serials() {
    let mut t = disks_t("app-lovelace", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[B(B_ADVANCED), Choices(vec![0, 0, 1]), P],
        // Again: XFS shown chosen; Undo all puts every row back.
        &[B(B_ADVANCED), B(B_UNDO), Choices(vec![0, 0, 0]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(ui.text("Advanced: restore onto another filesystem", 1).contains("/srv       ext4    ->  XFS      changed"), "{}", ui.text("Advanced: restore onto another filesystem", 1));
    let undone = ui.text("Advanced: restore onto another filesystem", 2);
    assert!(undone.contains("/srv       ext4    ->  ext4     as it was"), "Undo all: {undone}");
    assert!(t.app.reformat.is_empty(), "{:?}", t.app.reformat);
    assert!(!holt_lines(&t).last().unwrap().0.contains("--reformat"));
    let adv = ui.text("Advanced: restore onto another filesystem", 0);
    assert!(adv.contains("/          ext4    ->  ext4     as it was"), "{adv}");
    assert!(adv.contains("/boot      ext4    ->  ext4     can't change: see below"), "{adv}");
    assert!(adv.contains("/srv       ext4    ->  ext4     as it was"), "{adv}");
    let after = ui.flat("Ready to restore", 1);
    assert!(after.contains("/srv is made as XFS, not ext4."), "{after}");
    assert!(holt_lines(&t).iter().any(|(l, _)| l.contains("--reformat /srv=xfs")));
    ui.golden("Advanced: restore onto another filesystem", 0, "advanced-fs");
}

#[test]
fn a_dry_run_from_disks_to_review_never_commits() {
    let mut t = disks_t("app-lovelace", true);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[Serials(vec!["F3A9C1".into(), "XK7HPL".into()]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    // Every screen's bko-holt command went through holt_args: lock 1, no
    // --commit; lock 2, BKO_HOLT_NO_COMMIT=1.
    let seen = t.seen.borrow();
    let holt: Vec<_> = seen.ran.iter().filter(|(l, _, _)| l.starts_with("/fake/bin/bko-holt")).collect();
    assert!(holt.len() >= 8, "{holt:#?}");
    for (l, env, _) in &holt {
        assert!(!l.contains("--commit"), "{l}: lock 1");
        assert!(env.contains(&("BKO_HOLT_NO_COMMIT".to_string(), "1".to_string())), "{l}: lock 2");
    }
    assert!(holt.last().unwrap().0.contains("--erase"), "a dry run's Review passes --erase (J6)");
    let run = only_run(&t);
    assert!(run.commit, "Restore asks for --commit");
    let a: Vec<String> = holt_args::argv(&HoltCmd::Load(&run), true).iter().map(|x| x.to_string_lossy().to_string()).collect();
    assert!(!a.contains(&"--commit".to_string()) && a.contains(&"--expect-plan".to_string()), "{a:?}");
    let r = ui.text("Ready to restore", 0);
    assert!(r.contains("< Show what would happen >") && r.contains("DRY RUN: nothing will be written"), "{r}");
    // The Restore's run: a direct child, under the lock, no --commit.
    let started = &seen.started;
    assert_eq!(started.len(), 1, "{started:#?}");
    assert!(!started[0].0.contains("--commit") && started[0].0.contains("--through close"), "{}", started[0].0);
    assert!(started[0].1.contains(&("BKO_HOLT_NO_COMMIT".to_string(), "1".to_string())) && started[0].2 == sys::How::Child);
}

#[test]
fn plain_mode_disks_transcripts() {
    for (name, scen, typed) in [
        (
            "disks",
            "app-lovelace",
            // Disks: old disk 1, the Crucial, keep (Enter alone), these
            // are right; the passphrase twice; the serials; restore.
            "1\ncorrect horse\n1\n1\n1\n\no\ntwo words\ntwo words\nf3a9c1\nxk7hpl\nr\nl\n",
        ),
        ("too-small", "app-lovelace-small", "1\ncorrect horse\n1\n1\n2\n1\n\n1\nb\n"),
    ] {
        let mut t = disks_t(scen, false);
        let mut pl = Plain::new(FakeLine::typed(typed), Lines::Utf8);
        let r = t.app.run(&mut pl);
        let out = pl.into_line().out;
        assert!(matches!(r, Exit::Done(0) | Exit::Quit), "{name}: {r:?}\n{out}");
        assert!(!out.contains('\x1b'), "no escape sequences at all");
        assert!(!out.contains("two words") && !out.contains("correct horse"), "nothing typed for a secret shows");
        golden(&format!("tests/screens/app-plain-{name}.txt"), &out);
        if name == "disks" {
            assert!(out.contains("  1) change where old disk 1 goes   2) change where old disk 2 goes"), "{out}");
            assert!(out.contains("serial 2 3 1 8 E 6 F 3 A 9 C 1"), "{out}");
            assert!(out.contains("Disk 1 confirmed.") && out.contains("Disk 2 confirmed."), "{out}");
        } else {
            assert!(out.contains("/ holds 41.7 GB; the most it could get on this disk is 28.9 GB."), "{out}");
        }
    }
}

/// lovelace's stick, its keyboard German and its start-up prompt US (RT10l's
/// `boot_prompt`, as rescue-screens.md's mock has it: Debian without
/// console-setup).
fn german_boot_stick() -> String {
    String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap().replacen(
        r#""keyboard":null"#,
        r#""keyboard":{"canonical":{"layout":"de","variant":null,"from":"xkb"},"boot_prompt":{"where":"initramfs","us_fallback":true,"native":null},"desktop":[]}"#,
        1,
    )
}

#[test]
fn the_keyboard_at_start_up_is_offered_before_the_passphrase() {
    let stick = german_boot_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        // German for the password, then on to Disks.
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        // Back from the offer: Disks, not Snapshot.
        &[Back, P, B(B_DONE), P, P],
        // The offer again; switch.
        &[Reply::Yes, Secrets(vec![pass.clone(), pass.clone()]), P, P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let titles = ui.titles();
    let at = titles.iter().position(|x| x == "Keyboard for the disk passphrase").expect("offered");
    assert_eq!(titles[at + 1], "Where each disk goes", "Esc is Back, to Disks: {titles:?}");
    assert_eq!(titles.iter().filter(|x| *x == "Keyboard for the disk passphrase").count(), 2);
    let q = ui.flat("Keyboard for the disk passphrase", 0);
    assert!(q.contains("When lovelace starts, it asks for the disk passphrase before its German layout is loaded, so the keyboard acts as English (US) there."), "{q}");
    assert!(q.contains("With English (US) on a German keyboard, Y and Z are swapped and most symbols move."), "{q}");
    assert!(q.contains("< Switch to English (US) >") && q.contains("< Keep German >"), "{q}");
    let pp = ui.flat("Passphrase 1 of 1", 0);
    assert!(pp.contains("Keyboard: English (US), as at lovelace's start-up prompt."), "{pp}");
    assert_eq!(t.app.keyboard.set, keyboard::Xkb::of(&keyboard::US));
    assert!(t.seen.borrow().layouts.last().is_some_and(|l| l == "-layout us"), "{:?}", t.seen.borrow().layouts);
    ui.golden("Keyboard for the disk passphrase", 0, "boot-keyboard");
}

/// lovelace's stick with two start-up prompts (holt-json.md's open
/// question 34): cryptroot asked by the initramfs in US, cryptsrv by the
/// running system in German.
fn two_prompts_stick() -> String {
    String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap().replacen(
        r#""keyboard":null"#,
        r#""keyboard":{"canonical":{"layout":"de","variant":null,"from":"xkb"},"boot_prompt":{"where":"initramfs","builder":"initramfs-tools","native":null,"us_fallback":null,"why":"two start-up prompts in different layouts","xkb":null},"prompts":[{"kind":"luks","name":"cryptroot","uuid":null,"device":"sda3","where":"initramfs","xkb":{"layout":"us","variant":null}},{"kind":"luks","name":"cryptsrv","uuid":null,"device":"sdb1","where":"system","xkb":{"layout":"de","variant":null}}],"desktop":[]}"#,
        1,
    )
}

/// lovelace's two containers as two keys, each its own passphrase.
const TWO_KEYS: &str = r#"[{"group": "cryptroot", "kind": "luks", "names": ["cryptroot"], "devices": ["sda3"], "holds": ["/"], "unlock": "passphrase", "given": false, "new_ok": true, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": false}, {"group": "cryptsrv", "kind": "luks", "names": ["cryptsrv"], "devices": ["sdb1"], "holds": ["/srv"], "unlock": "passphrase", "given": false, "new_ok": true, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": false}]"#;

#[test]
fn each_passphrase_gets_its_own_prompts_layout() {
    let stick = two_prompts_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.stick = Some(stick);
        f.keys = Some(TWO_KEYS);
    });
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        // US for /, then German for /srv.
        &[Reply::Yes, Secrets(vec![pass.clone(), pass.clone()])],
        &[Reply::Yes, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let titles = ui.titles();
    assert_eq!(titles.iter().filter(|x| *x == "Keyboard for the disk passphrase").count(), 2, "{titles:?}");
    let first = ui.flat("Keyboard for the disk passphrase", 0);
    assert!(first.contains("When lovelace starts, it asks for the passphrase for / before its German layout is loaded, so the keyboard acts as English (US) there."), "{first}");
    let second = ui.flat("Keyboard for the disk passphrase", 1);
    assert!(second.contains("When lovelace starts, it asks for the passphrase for /srv with the keyboard acting as German (de).  This stick is set to English (US)."), "{second}");
    assert!(second.contains("< Switch to German (de) >") && second.contains("< Keep English (US) >"), "{second}");
    assert!(ui.flat("Passphrase 1 of 2", 0).contains("Keyboard: English (US), as at lovelace's start-up prompt."));
    assert!(ui.flat("Passphrase 2 of 2", 0).contains("Keyboard: German (de), as at lovelace's start-up prompt."));
    let layouts = t.seen.borrow().layouts.clone();
    assert_eq!(layouts.iter().rev().take(2).cloned().collect::<Vec<_>>(), ["-layout de", "-layout us"], "{layouts:?}");
    ui.golden("Keyboard for the disk passphrase", 1, "boot-keyboard-second");
}

#[test]
fn one_passphrase_at_two_layouts_is_said_not_offered() {
    let stick = two_prompts_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.stick = Some(stick));
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        &[Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(!ui.titles().iter().any(|x| x == "Keyboard for the disk passphrase"), "{:?}", ui.titles());
    let pp = ui.flat("Passphrase 1 of 1", 0);
    assert!(pp.contains("Keyboard: German (de).  lovelace asks for this passphrase at start-up in English (US), then in German (de): plain letters and digits that type the same in each are the safest."), "{pp}");
}

/// lovelace's stick with one container asked twice (holt-json.md's open
/// question 47): GRUB's cryptodisk prompt in US, then the initramfs's in
/// German.
fn grub_twice_stick() -> String {
    String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap().replacen(
        r#""keyboard":null"#,
        r#""keyboard":{"canonical":{"layout":"de","variant":null,"from":"console"},"boot_prompt":{"where":"grub","builder":"mkinitcpio","native":null,"us_fallback":null,"why":"two start-up prompts in different layouts","xkb":null},"prompts":[{"kind":"luks","name":"cryptroot","uuid":null,"device":"sda3","where":"grub","xkb":{"layout":"us","variant":null}},{"kind":"luks","name":"cryptroot","uuid":null,"device":"sda3","where":"initramfs","xkb":{"layout":"de","variant":null}}],"desktop":[]}"#,
        1,
    )
}

const ROOT_KEY: &str = r#"[{"group": "cryptroot", "kind": "luks", "names": ["cryptroot"], "devices": ["sda3"], "holds": ["/"], "unlock": "passphrase", "given": false, "new_ok": true, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": false}]"#;

/// Open question 47: a new passphrase with characters on other keys at
/// GRUB's US prompt and the initramfs's German one is warned of, naming
/// them; Type another asks again, and one that types the same goes on.
#[test]
fn a_passphrase_whose_keys_differ_is_warned_of() {
    let stick = grub_twice_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.stick = Some(stick);
        f.keys = Some(ROOT_KEY);
    });
    let moving = "Zebra@home".as_bytes().to_vec();
    let plain = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        // Warned; Type another; one that types the same in both.
        &[Reply::Secrets(vec![moving.clone(), moving.clone()]), Reply::Yes],
        &[Reply::Secrets(vec![plain.clone(), plain.clone()]), Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let titles = ui.titles();
    assert!(!titles.iter().any(|x| x == "Keyboard for the disk passphrase"), "{titles:?}");
    assert_eq!(titles.iter().filter(|x| *x == "Keys that differ at start-up").count(), 1, "{titles:?}");
    let w = ui.flat("Keys that differ at start-up", 0);
    assert!(w.contains("lovelace asks for this passphrase at start-up in English (US), then in German (de).  These characters in it are on other keys in one than in the other: @ and Z"), "{w}");
    assert!(w.contains("Typed with the same keys each time, it unlocks at one prompt and not at the other."), "{w}");
    assert!(w.contains("< Type another >") && w.contains("< Keep this one >"), "{w}");
    assert!(!w.contains("Zebra") && !w.contains("home"), "only the moved characters, never the passphrase: {w}");
    let again = ui.flat("Passphrase 1 of 1", 1);
    assert!(again.contains("Type another passphrase, or the same one again and then Keep this one."), "{again}");
    assert!(again.contains("lovelace asks for this passphrase at start-up in English (US), then in German (de)"), "the line stays: {again}");
    assert_eq!(t.app.keys.len(), 1);
    ui.golden("Keys that differ at start-up", 0, "passphrase-keys-differ");
}

/// Open question 47: warned, not refused: Keep this one takes it.
#[test]
fn a_passphrase_whose_keys_differ_may_be_kept() {
    let stick = grub_twice_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.stick = Some(stick);
        f.keys = Some(ROOT_KEY);
    });
    let moving = b"yes (really)".to_vec();
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        &[Reply::Secrets(vec![moving.clone(), moving.clone()]), Reply::No, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(ui.flat("Keys that differ at start-up", 0).contains("on other keys in one than in the other: (, ) and y."));
    assert_eq!(ui.titles().last().map(String::as_str), Some("Keys that differ at start-up"), "on, not asked again");
    assert_eq!(t.app.keys.len(), 1, "kept");
}

/// Review of open question 47: characters US has no key for are named
/// apart, by their codes too, and Type another is urged for them.
#[test]
fn a_passphrase_us_cant_type_is_told_apart() {
    let stick = grub_twice_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.stick = Some(stick);
        f.keys = Some(ROOT_KEY);
    });
    let gruss = "Gr\u{fc}\u{df}e y".as_bytes().to_vec();
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        &[Reply::Secrets(vec![gruss.clone(), gruss.clone()]), Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let w = ui.flat("Keys that differ at start-up", 0);
    assert!(w.contains("These characters in it have no key in English (US): \u{df} (U+00DF) and \u{fc} (U+00FC).  These others are on other keys in one than in the other: y."), "{w}");
    assert!(w.contains("At the English (US) prompt it can't be typed at all, so it never unlocks there: type another without them."), "{w}");
    assert!(!w.contains("Gr") && !w.contains("may be more"), "{w}");
}

/// Review of open question 47: Quit on the warning writes no key file.
#[test]
fn quit_on_the_keys_warning_keeps_no_key() {
    let stick = grub_twice_stick();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.stick = Some(stick);
        f.keys = Some(ROOT_KEY);
    });
    let moving = b"Zebra@home".to_vec();
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        &[Reply::Secrets(vec![moving.clone(), moving.clone()]), Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles().last().map(String::as_str), Some("Keys that differ at start-up"));
    assert!(t.app.keys.is_empty());
    assert!(!t.app.session.dir.join("k0").exists(), "no key file");
}

/// Review of open question 47: only a new passphrase is warned of; one a
/// kept header asks (typed once, the disk's own) is taken as typed.
#[test]
fn a_kept_headers_passphrase_is_not_warned_of() {
    let stick = grub_twice_stick();
    const KEPT: &str = r#"[{"group": "cryptroot", "kind": "luks_kept_header", "names": ["cryptroot"], "devices": ["sda3"], "holds": ["/"], "unlock": "passphrase", "given": false, "new_ok": false, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": false}]"#;
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.stick = Some(stick);
        f.keys = Some(KEPT);
    });
    let moving = b"Zebra@home".to_vec();
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        &[Reply::Secrets(vec![moving.clone()]), Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let titles = ui.titles();
    assert!(!titles.iter().any(|x| x == "Keys that differ at start-up"), "{titles:?}");
    assert!(ui.flat("Passphrase 1 of 1", 0).contains("only the passphrase it had opens it"));
    assert_eq!(fs::read(t.app.session.dir.join("k0")).unwrap(), moving, "taken");
}

/// Review of open question 34: a key `prompts` doesn't name isn't asked at
/// start-up (here /srv's, opened later), even though `boot_prompt` says US:
/// no offer for it, and its line says so.
#[test]
fn a_key_no_prompt_asks_gets_no_offer() {
    let stick = String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap().replacen(
        r#""keyboard":null"#,
        r#""keyboard":{"canonical":{"layout":"de","variant":null,"from":"xkb"},"boot_prompt":{"where":"initramfs","us_fallback":true,"native":null},"prompts":[{"kind":"luks","name":"cryptroot","uuid":null,"device":"sda3","where":"initramfs","xkb":{"layout":"us","variant":null}}],"desktop":[]}"#,
        1,
    );
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.stick = Some(stick);
        f.keys = Some(TWO_KEYS);
    });
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        // US for /; nothing offered for /srv.
        &[Reply::Yes, Secrets(vec![pass.clone(), pass.clone()]), Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let titles = ui.titles();
    assert_eq!(titles.iter().filter(|x| *x == "Keyboard for the disk passphrase").count(), 1, "{titles:?}");
    let pp = ui.flat("Passphrase 2 of 2", 0);
    assert!(pp.contains("Keyboard: English (US).  lovelace doesn't ask for this passphrase at start-up: it is typed later, in whichever layout is set then."), "{pp}");
}

/// Review of open question 34: bko-holt groups keys by kind and group, so a
/// LUKS container and a ZFS root both named `tank` are two keys, each
/// offered its own layout.
#[test]
fn same_group_other_kind_is_offered_again() {
    let stick = String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap().replacen(
        r#""keyboard":null"#,
        r#""keyboard":{"canonical":{"layout":"de","variant":null,"from":"xkb"},"boot_prompt":{"where":"initramfs","us_fallback":null,"native":null,"xkb":null},"prompts":[{"kind":"luks","name":"tank","uuid":null,"device":"sda3","where":"initramfs","xkb":{"layout":"us","variant":null}},{"kind":"zfs","name":"tank","uuid":null,"device":null,"where":"system","xkb":{"layout":"de","variant":null}}],"desktop":[]}"#,
        1,
    );
    const KEYS: &str = r#"[{"group": "tank", "kind": "luks", "names": ["tank"], "devices": ["sda3"], "holds": ["/"], "unlock": "passphrase", "given": false, "new_ok": true, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": false}, {"group": "tank", "kind": "zfs", "names": ["tank"], "devices": [], "holds": ["/srv"], "unlock": "passphrase", "given": false, "new_ok": true, "min_bytes": 8, "max_bytes": 512, "shared_at_boot": false}]"#;
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.stick = Some(stick);
        f.keys = Some(KEYS);
    });
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Pick(0), P],
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        &[Reply::Yes, Secrets(vec![pass.clone(), pass.clone()])],
        &[Reply::Yes, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let titles = ui.titles();
    assert_eq!(titles.iter().filter(|x| *x == "Keyboard for the disk passphrase").count(), 2, "{titles:?}");
    assert!(ui.flat("Keyboard for the disk passphrase", 1).contains("< Switch to German (de) >"));
}

#[test]
fn start_again_asks_the_passphrase_twice_and_wipes_first() {
    let mut t = disks_t("app-rec-debian13", false);
    let (once, new) = (b"for md1".to_vec(), b"a new one".to_vec());
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![once.clone()]), P],
        // Start again: the containers are made anew, so twice.
        &[B(B_START_AGAIN), Secrets(vec![new.clone(), new.clone()])],
        &[P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(!ui.text("Passphrase 1 of 1", 0).contains("Type it again"), "the resume's: once");
    let pp = ui.text("Passphrase 1 of 1", 1);
    assert!(pp.contains("Type it again") && ui.flat("Passphrase 1 of 1", 1).contains("You will type it every time the computer starts"), "{pp}");
    let dir = t.app.session.dir.clone();
    assert_eq!(fs::read(dir.join("k0")).unwrap(), new, "the new one is on file");
    // Review: Start again's wiping run, every disk ERASED, no remaking.
    let r = ui.text("Ready to restore", 0);
    assert!(r.contains("ERASED  12.9 GB  vdb") && r.contains("ERASED  12.9 GB  vdc") && !r.contains("WRITTEN"), "{r}");
    assert!(ui.flat("Ready to restore", 0).contains("These disks will be ERASED"), "{r}");
    assert_eq!(t.seen.borrow().loads, ["10-plan", "11-plan", "14-status", "15-status", "12-plan"]);
    let review_plan = holt_lines(&t).last().unwrap().0.clone();
    // A plan, --through plan (`--only partition` would be that stage's dry
    // run under --json), every target to be erased.
    assert!(review_plan.contains(" --through plan ") && review_plan.matches(" --erase ").count() == 2, "{review_plan}");
    // The runs: nothing open, so --only partition, then --through close,
    // each with --erase, --commit and the plan's hash.
    let sha = t.app.plan.as_ref().unwrap().plan_sha256.clone();
    let stages: Vec<holt_args::Stage> = t.app.reviewed.iter().map(|l| l.stage.clone()).collect();
    assert_eq!(stages, [holt_args::Stage::Only("partition".into()), holt_args::Stage::Through("close".into())]);
    for l in &t.app.reviewed {
        assert!(l.commit && l.erase.len() == 2 && l.expect_plan.as_deref() == Some(sha.as_str()), "{l:?}");
        let dry: Vec<String> = holt_args::argv(&HoltCmd::Load(l), true).iter().map(|x| x.to_string_lossy().to_string()).collect();
        assert!(!dry.contains(&"--commit".to_string()), "{dry:?}");
    }
    // Something open: --only close comes first.
    let l = t.app.full_load(holt_args::Stage::Plan, true).unwrap();
    let runs = t.app.runs_of(&l, &sha, true);
    assert_eq!(runs.first().map(|r| r.stage.clone()), Some(holt_args::Stage::Only("close".into())));
    assert_eq!(runs.len(), 3);
}

#[test]
fn only_start_again_after_a_stopped_copy() {
    let mut t = disks_t("app-rec-debian13-again", false);
    let (once, new) = (b"for md1".to_vec(), b"a new one".to_vec());
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![once.clone()]), P],
        // Go on isn't there: its button number does nothing.
        &[B(B_GO_ON), B(B_START_AGAIN), Secrets(vec![new.clone(), new.clone()])],
        &[P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let r = ui.flat("A restore was started here before", 0);
    assert!(r.contains("It can't be gone on with: vdb: this session's restore began there"), "{r}");
    assert!(!r.contains("< Go on >") && r.contains("< Start again >"), "{r}");
    assert!(ui.text("A restore was started here before", 0).contains("[ ] Copy your files back"), "{}", ui.text("A restore was started here before", 0));
    // Its open container: ours_busy is what --only close lets go of.
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("No problems found."), "{review}");
    let stages: Vec<holt_args::Stage> = t.app.reviewed.iter().map(|l| l.stage.clone()).collect();
    assert_eq!(stages, [holt_args::Stage::Only("close".into()), holt_args::Stage::Only("partition".into()), holt_args::Stage::Through("close".into())]);
    ui.golden("A restore was started here before", 0, "resume-only-again");
}

#[test]
fn the_size_screens_other_rows() {
    for grow in [false, true] {
        let mut t = disks_t("app-lovelace-sizes", false);
        let mut ui = Shots::new(script(&[
            &to_disks(),
            // Old disk 1: the Kingston 200 GB (64.5 % smaller: past
            // --fit-largest's 50 %, the user decides on --fit sda=65's
            // second plan, and chooses another disk), the Toshiba (can't
            // be taken), then the Samsung 525 GB's offer.
            &[Pick(0), Pick(1), P, Pick(1), Pick(2), Pick(0), P],
            &[B(if grow { B_SHRINK } else { B_KEEP }), P, Reply::Quit],
        ]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        // Each time back, the list shows the row last picked; a long
        // line wraps, never cut.
        let one = ui.flat("Old disk 1 of 2: where does it go?", 0);
        assert!(one.contains("25.0 GB bigger: / would grow from 465 GB to 490 GB (you choose)"), "{one}");
        let one = ui.flat("Old disk 1 of 2: where does it go?", 1);
        assert!(one.contains("KINGSTON SA400S37200G    200 GB  serial 50026B7682B05D11") && one.contains("much smaller: / would shrink from 465 GB to 165 GB, 64.5 %"), "{one}");
        let one = ui.flat("Old disk 1 of 2: where does it go?", 2);
        assert!(one.contains("too small: / can't be made smaller here; 41.7 GB in use at the backup"), "{one}");
        // Since RT10n, a shrink past 50 % whose data fits is the user's
        // decision, not "can't yet".
        let decide = ui.flat("This disk is much smaller: you decide", 0);
        assert!(decide.contains("Shrink / to 165 GB and restore onto KINGSTON SA400S37200G") && !decide.contains("99 %"), "{decide}");
        let offer = ui.text("This disk is a little bigger", 0);
        assert!(offer.contains("< Grow the system partition >") && offer.contains("< Keep the old sizes >"), "{offer}");
        assert_eq!(t.app.map.len(), 1);
        if grow {
            assert_eq!(t.app.fit, vec![("sda".to_string(), holt_args::Fit::Pct(6), false)]);
        } else {
            assert!(t.app.fit.is_empty(), "kept: {:?}", t.app.fit);
            ui.golden("Old disk 1 of 2: where does it go?", 0, "one-disk-sizes");
            ui.golden("Old disk 1 of 2: where does it go?", 2, "one-disk-cant-resize");
            ui.golden("This disk is a little bigger", 0, "offer-bigger");
            ui.golden("This disk is much smaller: you decide", 0, "decide-past-half");
        }
    }
}

#[test]
fn a_layout_bko_holt_wont_copy_is_said_in_its_words() {
    // stick-three's lovelace: today's system.json, with no layout in it
    // (recorded: bko-holt's no_layout refusal).
    let mut t = disks_t("stick-three", false);
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let p = ui.flat("Problem: the old disks' layout isn't here", 0);
    assert!(p.contains("bko-holt couldn't copy the layout off the BACKOTTER partition:") && p.contains("carries no disk layout"), "{p}");
    assert!(!p.contains("bko-holt stick --copy:"), "bko-holt named once: {p}");
    // no_layout: the stick holds none, the backup does (open question 16).
    // Room is offered only where bko-holt's words say room was short:
    // this one has no layout_left_out, and no stick takes a system_too_big.
    assert!(p.contains("This stick holds no copy of it") && p.contains("Restore with another stick"), "{p}");
    assert!(p.contains("If bko-holt's words say the stick had no room for it, then") && !p.contains("Or, while the machine still runs"), "{p}");
    assert!(!p.contains("Choose the machine on the first screen"), "{p}");
    assert!(!t.app.session.path("layout.json").exists(), "nothing left for load");
    assert!(t.app.layout.is_none());
    assert!(!ran(&t).iter().any(|l| l.contains("bko-holt load")), "no plan without a layout");
}

#[test]
fn a_layout_the_backup_tool_left_out_is_said_plainly() {
    // A system.json the backup tool wrote without its layout, for the
    // stick's room (holt-json.md's open question 16): bko-holt's no_layout
    // in its words, and the Disks screen's own why and what to do.
    let doc = String::from_utf8(fixture("scenarios/stick-three/08-copy/stdout")).unwrap();
    let old = "carries no disk layout: it has no \\\"layout\\\", where the backup tool puts the bko-holt dump";
    assert!(doc.contains(old), "{doc}");
    let left = doc.replace(old, "carries no disk layout: the backup tool left it out, as the stick had no room for it at this machine's last backup (with it, the file was 20.0 MiB). The backup holds the layout; this stick can't restore the machine's disks until it comes from the backup");
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.copy = Some((1, left.clone()));
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let p = ui.flat("Problem: the old disks' layout isn't here", 0);
    assert!(p.contains("the stick had no room for it") && p.contains("The backup holds the layout"), "{p}");
    assert!(p.contains("This stick holds no copy of it") && p.contains("can't take it from the backup yet"), "{p}");
    assert!(p.contains("Restore with another stick") && p.contains("write a newer image to it"), "{p}");
    assert!(t.app.layout.is_none() && !ran(&t).iter().any(|l| l.contains("bko-holt load")), "no plan without a layout");
    // Left out as too big for any stick: the same words, which offer room
    // only where bko-holt's say the stick had none.
    let huge = doc.replace(old, "carries no disk layout: the backup tool left it out, as with it the file was 70.0 MiB, over the 64.0 MiB a stick's bko-holt reads. The backup holds the layout; this stick can't restore the machine's disks until it comes from the backup");
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.copy = Some((1, huge.clone()));
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let p = ui.flat("Problem: the old disks' layout isn't here", 0);
    assert!(p.contains("over the 64.0 MiB") && p.contains("If bko-holt's words say the stick had no room for it, then"), "{p}");
    // Another refusal (a checksum gone bad since) keeps the general words.
    let bad = doc.replace("\"code\":\"no_layout\"", "\"code\":\"machine_not_ok\"");
    assert!(bad != doc);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.copy = Some((1, bad.clone()));
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let p = ui.flat("Problem: the old disks' layout isn't here", 0);
    assert!(p.contains("Choose the machine on the first screen") && !p.contains("This stick holds no copy of it"), "{p}");
}

#[test]
fn a_copy_that_isnt_as_bko_holt_says_is_wiped() {
    // A stick-copy document with OUT written, but not as it says: another
    // size, another machine, or an exit that isn't 0.
    let good = String::from_utf8(fixture("scenarios/stick-layouts/03-copy/stdout")).unwrap();
    let bytes = fixture("scenarios/stick-layouts/03-copy/out").len();
    let other = "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6";
    for (code, doc) in [
        (0, good.replace(&format!("\"bytes\":{bytes}"), &format!("\"bytes\":{}", bytes - 1))),
        (0, good.replace("0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90\",\"path\"", &format!("{other}\",\"path\""))),
        (1, good.clone()),
    ] {
        assert!(code != 0 || doc != good, "the document is changed");
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
            f.disks = "app-lovelace".into();
            f.copy = Some((code, doc.clone()));
        });
        let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let p = ui.flat("Problem: the old disks' layout isn't here", 0);
        assert!(p.contains(super::strings::LAYOUT_NOT_WRITTEN), "{p}");
        assert!(!t.app.session.path("layout.json").exists(), "wiped: {code} {doc}");
        assert!(t.app.layout.is_none());
        assert!(!ran(&t).iter().any(|l| l.contains("bko-holt load")), "no plan without a layout");
    }
    // As it says: taken.
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.copy = Some((0, good.clone()));
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(t.app.layout.is_some() && t.app.session.path("layout.json").exists());
}

/// stick-layouts' copy document saying its layout kept N LUKS2 headers.
fn copy_with_headers(n: u64) -> String {
    let good = String::from_utf8(fixture("scenarios/stick-layouts/03-copy/stdout")).unwrap();
    assert!(!good.contains("luks_headers"), "recorded before open question 12");
    good.replace("\"system_sha256\"", &format!("\"luks_headers\":{n},\"system_sha256\""))
}

fn headers_t(luks: Luks) -> T {
    t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.copy = Some((0, copy_with_headers(2)));
        f.luks = Some(luks);
    })
}

const HEADER_FILES: [&str; 2] = ["luks2-header-bc000000-0000-4000-8000-00000000000a.img", "luks2-header-bc000000-0000-4000-8000-00000000000c.img"];

/// The key given on Log in (holt-json.md's open question 49): every
/// bko-holt run that reaches the sftp repository passes the session's copy
/// as --ssh-key, the boot stage wipes it with the other secrets
/// (--wipe-secret), and once the secrets are wiped no run passes it.
#[test]
fn the_sftp_key_goes_to_every_holt_run_that_reads_the_backup() {
    let files: Vec<(String, Vec<u8>)> = HEADER_FILES.iter().map(|f| (f.to_string(), format!("LUKS header {f}").into_bytes())).collect();
    let mut t = headers_t(Luks::Files(files));
    let key = t.app.session.bytes_file("ssh-key", b"-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();
    t.app.ssh_key = Some(key.clone());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let r = ran(&t);
    let arg = format!(" --ssh-key {} ", key.display());
    let fetch = r.iter().find(|l| l.contains(" luks-headers ")).expect("a fetch");
    assert!(fetch.contains(&arg), "{fetch}");
    let loads: Vec<&String> = r.iter().filter(|l| l.contains("bko-holt load") && l.contains(" --repo ")).collect();
    assert!(!loads.is_empty() && loads.iter().all(|l| l.contains(&arg)), "{r:#?}");
    let mut run = t.app.full_load(holt_args::Stage::Through("close".into()), true).unwrap();
    assert_eq!(run.ssh_key.as_deref(), Some(key.as_path()));
    assert!(run.wipe_secrets.contains(&key), "{:?}", run.wipe_secrets);
    run.commit = true;
    let words: Vec<String> = holt_args::argv(&holt_args::HoltCmd::Load(&run), false).iter().map(|x| x.to_string_lossy().to_string()).collect();
    let at = |w: &str| words.iter().enumerate().filter(|(_, x)| *x == w).map(|(i, _)| words[i + 1].clone()).collect::<Vec<_>>();
    assert_eq!(at("--ssh-key"), [key.display().to_string()]);
    assert!(at("--wipe-secret").contains(&key.display().to_string()), "{words:?}");
    // A repository that isn't sftp gets none; after the wipe, none.
    assert_eq!(t.app.ssh_key_for("/srv/restic"), None);
    t.app.secrets_wiped = true;
    assert_eq!(t.app.full_load(holt_args::Stage::Only("boot".into()), true).unwrap().ssh_key, None);
}

#[test]
fn kept_headers_are_fetched_before_the_first_plan() {
    let files: Vec<(String, Vec<u8>)> = HEADER_FILES.iter().map(|f| (f.to_string(), format!("LUKS header {f}").into_bytes())).collect();
    let mut t = headers_t(Luks::Files(files.clone()));
    // The fetch's gauge, the plan's; then Back to Snapshot, another
    // backup: its headers fetched again.
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), P, P, Back, Pick(1), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let dir = t.app.session.dir.clone();
    let (layout, h, pw) = (dir.join("layout.json"), dir.join("h"), dir.join("password"));
    let r = ran(&t);
    let fetches: Vec<&String> = r.iter().filter(|l| l.contains(" luks-headers ")).collect();
    assert_eq!(fetches.len(), 2, "{r:#?}");
    let first = format!("/fake/bin/bko-holt luks-headers {} {} --repo sftp://nas.local/backotter/lovelace --password-file {} --snapshot ", layout.display(), h.display(), pw.display());
    assert!(fetches[0].starts_with(&first) && fetches[0].ends_with(" --json"), "{}", fetches[0]);
    assert!(fetches[0].contains("--snapshot a7f3c901"), "the newest backup's: {}", fetches[0]);
    assert!(fetches[1].starts_with(&first) && fetches[0] != fetches[1], "another snapshot's: {}", fetches[1]);
    // Before the first plan, which (as every load) names the directory.
    let at = |pat: &str| r.iter().position(|l| l.contains(pat)).unwrap();
    assert!(at(" luks-headers ") < at("bko-holt load"), "{r:#?}");
    let dirs = t.seen.borrow().header_dirs.clone();
    assert!(!dirs.is_empty() && dirs.iter().all(|d| d.as_deref() == Some(h.to_str().unwrap())), "{dirs:?}");
    let l = t.app.full_load(holt_args::Stage::Plan, true).unwrap();
    assert_eq!(l.luks_header_dir.as_deref(), Some(h.as_path()));
    // bko-holt's files, private, kept for the session; then wiped with it.
    assert_eq!(fs::metadata(&h).unwrap().permissions().mode() & 0o777, 0o700);
    for (f, b) in &files {
        assert_eq!(&fs::read(h.join(f)).unwrap(), b);
        assert_eq!(fs::metadata(h.join(f)).unwrap().permissions().mode() & 0o777, 0o600);
    }
    // Another machine or snapshot: gone, fetched again when needed.
    t.app.forget_disks();
    assert!(!h.exists() && t.app.headers.is_none());
    // The layout too: another snapshot's may differ (open question 15).
    assert!(t.app.layout.is_none() && !layout.exists() && t.app.full_load(holt_args::Stage::Plan, true).is_none());
    drop(t.app);
    assert!(!dir.exists(), "the session's directory is gone, the headers' with it");
}

#[test]
fn headers_that_cant_be_fetched_stop_on_disks() {
    // bko-holt's refusal, in its words; nothing planned, nothing left.
    let refusal = r#"{"format":"bko-holt-error","schema":1,"version":"VERSION","generated":"2026-11-26T10:00:00Z","dry_run":false,"exit":1,"code":"header_mismatch","text":"bko-holt luks-headers: vda5's LUKS2 header (a7f3c901:/.bko-holt/luks-headers/x.img) isn't the header the dump kept: its SHA-256 isn't the one the dump recorded"}"#;
    let version = crate::json::parse(&String::from_utf8(fixture("scenarios/stick-three/01-version/stdout")).unwrap()).unwrap().get_str("version").unwrap().to_string();
    for (luks, words) in [
        (Luks::Says(1, format!("{}\n", refusal.replace("VERSION", &version))), "vda5's LUKS2 header (a7f3c901:/.bko-holt/luks-headers/x.img) isn't the header the dump kept"),
        // One header where two were kept: not as the layout says.
        (Luks::Files(vec![(HEADER_FILES[0].to_string(), b"LUKS".to_vec())]), super::strings::HEADERS_NOT_WRITTEN),
    ] {
        let mut t = headers_t(luks);
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let p = ui.flat("Problem: the encryption headers couldn't be fetched", 0);
        assert!(p.contains("bko-holt was asked for the old disks' encryption headers, and said:") && p.contains(words), "{p}");
        assert!(!p.contains("bko-holt luks-headers:"), "bko-holt named once: {p}");
        // The stick's copy (this bko-holt asks no snapshot for its own): a
        // mismatch says to choose the newest backup, other failures don't.
        assert_eq!(p.contains("choose the newest backup"), words != super::strings::HEADERS_NOT_WRITTEN, "{p}");
        assert!(!t.app.session.path("h").exists() && t.app.headers.is_none(), "nothing left");
        assert!(!ran(&t).iter().any(|l| l.contains("bko-holt load")), "no plan without the headers");
    }
}

#[test]
fn a_cancelled_fetch_leaves_no_header() {
    // Back on the fetch's gauge: bko-holt killed before its own undo, its
    // files (the fake writes them at once) wiped by bko-rescue (oq12 review).
    let files: Vec<(String, Vec<u8>)> = HEADER_FILES.iter().map(|f| (f.to_string(), b"LUKS".to_vec())).collect();
    let mut t = headers_t(Luks::Files(files));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), Back, Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(ran(&t).iter().any(|l| l.contains(" luks-headers ")), "{:#?}", ran(&t));
    assert!(!t.app.session.path("h").exists() && t.app.headers.is_none(), "nothing left");
    assert!(!ran(&t).iter().any(|l| l.contains("bko-holt load")), "no plan");
}

#[test]
fn a_layout_that_kept_none_fetches_nothing() {
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.copy = Some((0, copy_with_headers(0)));
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(t.app.layout.is_some() && t.app.layout_headers == 0);
    assert!(!ran(&t).iter().any(|l| l.contains(" luks-headers ")), "the fake panics on one");
    assert!(t.seen.borrow().header_dirs.iter().all(Option::is_none));
}

#[test]
fn problems_inside_disks_go_back_to_disks() {
    // The Kingston's second plan fails: its Back is the overview.
    let mut t = disks_t("app-lovelace-trouble", false);
    let mut ui = Shots::new(script(&[&to_disks(), &[Pick(0), Pick(1), P, Back, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let titles = ui.titles();
    assert_eq!(titles[titles.len() - 2..], ["Problem: bko-holt couldn't plan the restore", "Where each disk goes"], "{titles:?}");
    assert_eq!(t.app.step, Step::Disks);
    // A key this stick can't ask for: said, never skipped; Back is Disks.
    let mut t = disks_t("app-lovelace-trouble", false);
    let mut ui = Shots::new(script(&[&to_disks(), &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Back, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let titles = ui.titles();
    assert_eq!(titles[titles.len() - 1], "Where each disk goes", "{titles:?}");
    let k = ui.flat("Problem: a disk this stick can't unlock", 0);
    assert!(k.contains("The encrypted container cryptroot needs a key this bko-rescue can't ask for.") && k.contains("key file kept on another disk"), "{k}");
    assert!(t.app.keys.is_empty() && !titles.iter().any(|x| x.starts_with("Passphrase")));
}

#[test]
fn a_plan_problem_at_review_has_its_help_and_fix() {
    let mut t = disks_t("app-lovelace-changed", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // Restore: the problem's help screen; its fix goes to Disks.
        &[Serials(vec!["F3A9C1".into(), "XK7HPL".into()]), B(20), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("Problem: --expect-plan"), "{review}");
    let help = ui.text("Problem: the plan has a problem", 0);
    assert!(ui.flat("Problem: the plan has a problem", 0).contains("a command or a disk's identity changed since the plan was reviewed"), "{help}");
    assert!(help.contains("< Go back and change it >"), "{help}");
    assert_eq!(ui.titles().last().map(String::as_str), Some("Where each disk goes"));
    assert_eq!(t.app.step, Step::Disks);
    assert_eq!(t.app.history.last(), Some(&Step::Snapshot), "Passphrases and Review gone from the history");
    assert!(t.app.serials.is_empty() && t.app.reviewed.is_empty());
    ui.golden("Problem: the plan has a problem", 0, "review-problem");
}

#[test]
fn a_disk_left_alone_in_the_way_blocks_the_restore_with_bko_holts_why() {
    // Review's plan names both targets --only-disk; bko-holt refuses it:
    // the Kingston, left alone, has cryptsrv open on it (bystander_touched,
    // approved 2026-12-09 by the user).  Restore is blocked, bko-holt's
    // words are shown, Try again plans again (still there), and the fix
    // goes back to Disks.  Nothing is ever run.
    let mut t = disks_t("app-lovelace-bystander", false);
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // Restore: the help; Try again: Review plans again, still blocked.
        &[serials(), B(B_TRY), P],
        // Back on the help: Review again; then the fix: Disks.
        &[serials(), Back, P, serials(), B(B_FIX), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("Problem: /dev/mapper/cryptsrv (sdb1 of the layout) is here already"), "{review}");
    assert!(review.contains("Not touched: the KINGSTON SA400S37480G, this stick."), "{review}");
    let title = "Problem: a disk left alone is in the way";
    let help = ui.flat(title, 0);
    assert!(help.contains("The restore would still touch the KINGSTON SA400S37480G, which it leaves alone.  bko-holt says: /dev/mapper/cryptsrv (sdb1 of the layout) is here already, as dm-0 on /dev/sda, which is left alone (--only-disk)"), "{help}");
    assert!(help.contains("disconnect that disk, then plan again") && help.contains("Disconnect that disk, then Try again."), "{help}");
    let h = ui.text(title, 0);
    assert!(h.contains("< Go back and change it >") && h.contains("< Try again >") && h.contains("< Back >"), "{h}");
    assert_eq!(ui.titles().iter().filter(|x| *x == title).count(), 3, "{:?}", ui.titles());
    assert_eq!(ui.titles().iter().filter(|x| *x == "Ready to restore").count(), 3, "planned again each time: {:?}", ui.titles());
    assert_eq!(ui.titles().last().map(String::as_str), Some("Where each disk goes"));
    assert_eq!(t.app.step, Step::Disks);
    assert!(t.app.reviewed.is_empty() && t.app.serials.is_empty() && t.app.restore.is_none());
    let lines = holt_lines(&t);
    assert!(t.seen.borrow().started.is_empty(), "nothing run");
    let reviews: Vec<&String> = lines.iter().map(|(l, _)| l).filter(|l| l.contains("--only-disk")).collect();
    assert_eq!(reviews.len(), 3, "{lines:#?}");
    assert!(
        reviews.iter().all(|l| l.contains("--only-disk /dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1 --only-disk /dev/disk/by-id/ata-WDC_WD20EFRX-68EUZN0_WD-WCC4M5XK7HPL ")),
        "{reviews:#?}"
    );
    // Disks again plans without it: every disk there is a candidate.
    assert!(!lines.last().unwrap().0.contains("--only-disk"), "{lines:#?}");
    ui.golden("Ready to restore", 0, "review-bystander");
    ui.golden(title, 0, "help-bystander");
}

/// Review's plans of app-lovelace, the WDC at sdb with no serial (so its
/// size and kernel name confirm it, `2.00 TB sdb`): the first with a plan
/// problem whose way on is Try again; the next, after it, another disk at
/// sdb, another model of the same rounded size, with no serial either.
fn sdb_swapped(n: usize, doc: String) -> String {
    let mut v = crate::json::parse(&doc).unwrap();
    for c in v.get_mut("candidates").and_then(Value::as_array_mut).unwrap() {
        if c.get_str("node") == Some("sdb") {
            c.put("serial", Value::Null);
            if n > 0 {
                c.put("model", "ST2000DM008-2UB102");
                c.put("size_bytes", 2_000_000_000_000u64);
            }
        }
    }
    if n == 0 {
        v.put("ok", false);
        v.put("problems", Value::Arr(vec![Value::Obj(vec![("code".into(), "something_odd".into()), ("text".into(), "something odd, try again".into())])]));
    }
    v.compact()
}

/// Audit 2026-12-23 F11: a confirmation typed on Review is kept only for
/// its own disk.  After a plan problem's Try again, the plan puts another
/// disk at sdb (another model, the same rounded size, no serial): its
/// row's `2.00 TB sdb`, typed for the disk before, is asked again, and
/// Enter on Restore is refused; the Crucial's, the same disk, is kept.
#[test]
fn a_confirmation_typed_for_another_disk_is_asked_again_after_a_replan() {
    let mut t = disks_t("app-lovelace", false);
    t.seen.borrow_mut().review_plan = Some(sdb_swapped);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // Review: both typed; the problem's Try again plans again.
        &[Serials(vec!["F3A9C1".into(), "2.00 TB sdb".into()]), B(B_TRY), P],
        &[Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let first = ui.text("Ready to restore", 0);
    assert!(first.contains("WDC WD20EFRX-68EUZN0") && first.contains("2.00 TB sdb"), "{first}");
    let again = ui.text("Ready to restore", 1);
    assert!(again.contains("ST2000DM008-2UB102"), "the other disk: {again}");
    let row = |name: &str| again.lines().find(|l| l.contains(name)).unwrap_or_default().to_string();
    assert!(row("CT1000P3PSSD8").contains("[<A9C1 ]"), "the Crucial's, the same disk, kept: {again}");
    assert!(row("ST2000DM008-2UB102").contains(&format!("[{:16}]", "")), "typed for the disk before, not kept: {again}");
    assert_eq!(t.app.serials.iter().map(|x| x.value.as_str()).collect::<Vec<_>>(), ["F3A9C1"], "only the Crucial's kept");
    assert!(t.app.reviewed.is_empty() && t.app.restore.is_none() && t.seen.borrow().started.is_empty(), "never a restore");
    assert_eq!(t.seen.borrow().review_plans, 2);
}

/// Audit 2026-12-23 F11: the bystander's help says to disconnect a disk,
/// then Try again: whatever disk was pulled, every confirmation is typed
/// again (Enter on Restore with nothing typed is refused).
#[test]
fn the_bystanders_try_again_clears_every_confirmation() {
    let mut t = disks_t("app-lovelace-bystander", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[Serials(vec!["F3A9C1".into(), "XK7HPL".into()]), B(B_TRY), P],
        &[Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let again = ui.text("Ready to restore", 1);
    assert_eq!(again.matches(&format!("[{:6}]", "")).count(), 2, "nothing kept: {again}");
    assert_eq!(ui.titles().iter().filter(|x| *x == "Problem: a disk left alone is in the way").count(), 1, "{:?}", ui.titles());
    assert!(t.app.serials.is_empty() && t.app.reviewed.is_empty());
}

/// Audit 2026-12-23 F11: Shell may change the disks: every confirmation
/// typed on Review goes, and Review asks for them again.
#[test]
fn shell_clears_every_confirmation() {
    let mut t = disks_t("app-lovelace", false);
    t.seen.borrow_mut().review_plan = Some(sdb_swapped);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // Review: both typed; Shell from the problem's help.
        &[Serials(vec!["F3A9C1".into(), "2.00 TB sdb".into()]), Reply::Shell],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    ui.done();
    assert!(t.app.serials.is_empty(), "{:?}", t.app.serials);
    assert_eq!(t.app.step, Step::Review);
}

#[test]
fn an_unread_lv_may_come_back_empty_when_the_user_says_so() {
    let mut t = disks_t("app-lovelace-empty", false);
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // The first LV's problem; No: the same problem again.
        &[serials(), B(20), Reply::No, P, serials(), B(20), Reply::Yes],
        // Planned again with it: the second LV's, and yes.
        &[P, serials(), B(20), Reply::Yes],
        // No problem left: the run is Review's.
        &[P, serials(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("thin LV vg0/vm-101-disk-0 (8 GiB) wasn't active") && help.contains("< It may come back empty >"), "{help}");
    let q = ui.flat("Come back empty?", 0);
    assert!(q.contains("Let vg0/vm-101-disk-0 come back empty?"), "{q}");
    assert!(ui.flat("Come back empty?", 2).contains("Let vg0/scratch come back empty?"));
    assert_eq!(t.app.accept_empty, ["vg0/vm-101-disk-0", "vg0/scratch"]);
    // Named in what Review shows, and in its run.
    let last = ui.flat("Ready to restore", 3);
    assert!(last.contains("vg0/scratch comes back empty: its content isn't in the backup.") && last.contains("vg0/vm-101-disk-0 comes back empty"), "{last}");
    assert_eq!(only_run(&t).accept_empty, t.app.accept_empty);
    let plans: Vec<String> = holt_lines(&t).into_iter().map(|(l, _)| l).filter(|l| l.contains("--accept-empty")).collect();
    assert!(plans[0].ends_with("--accept-empty vg0/vm-101-disk-0"), "{plans:?}");
    ui.golden("Come back empty?", 0, "review-accept-empty");
    // Another snapshot or machine: asked again.
    t.app.forget_disks();
    assert!(t.app.accept_empty.is_empty());
}

/// A raw volume whose image the backup hasn't (`raw_image_missing` with an
/// `lv`, 2026-12-22): asked about as an unread LV is, in its own words; a
/// yes passes `--accept-empty` on every load after it.  Without an `lv` (a
/// raw partition, a wrong size, a failed listing, a volume that load makes
/// something on) there is no way on.
#[test]
fn a_raw_volume_the_backup_lacks_comes_back_empty_on_a_yes() {
    let lv = "nobara/reserve";
    let problem = |lv: Option<&str>, mount: Option<&str>| plan::Problem {
        code: "raw_image_missing".into(),
        text: "raw volume nobara/reserve: its raw image isn't in snapshot 4444".into(),
        lv: lv.map(str::to_string),
        mount: mount.map(str::to_string),
        ..plan::Problem::default()
    };
    for (mount, reply) in [(None, Reply::No), (None, Reply::Yes), (Some("/data"), Reply::Yes), (Some(""), Reply::Yes)] {
        let mut t = disks_t("app-lovelace", false);
        let yes = matches!(reply, Reply::Yes);
        let mut ui = Shots::new(script(&[&[B(20), reply]]));
        assert!(t.app.review_problem(&mut ui, &problem(Some(lv), mount)) == Go::Stay, "planned again either way");
        ui.done();
        let help = ui.flat("Problem: the plan has a problem", 0);
        assert!(help.contains("< It may come back empty >") && help.contains("restore another backup, one that has it"), "{help}");
        let q = ui.flat("Come back empty?", 0);
        assert!(q.contains("nobara/reserve isn't in this backup, which has no image of it.") && q.contains("If its only copy is on a disk this restore erases, it is lost."), "{q}");
        assert!(q.contains("at its size, EMPTY.") && q.contains("Let nobara/reserve come back empty?") && q.contains("Enter: No | Esc: no"), "{q}");
        assert_eq!(q.contains("The restored fstab still names it, for /data: make its filesystem"), mount == Some("/data"), "{q}");
        assert_eq!(q.contains("fstab"), mount == Some("/data"), "{q}");
        assert_eq!(t.app.accept_empty, if yes { vec![lv.to_string()] } else { Vec::new() });
        t.app.layout = Some("/x/layout.json".into());
        for stage in [holt_args::Stage::Plan, holt_args::Stage::Status, holt_args::Stage::Only("boot".into())] {
            assert_eq!(t.app.full_load(stage, false).unwrap().accept_empty, t.app.accept_empty);
        }
        if mount == Some("/data") {
            ui.golden("Come back empty?", 0, "review-raw-missing");
        }
    }
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[Reply::Back]]));
    t.app.review_problem(&mut ui, &problem(None, None));
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(!help.contains("come back empty") && help.contains(s::REVIEW_PROBLEM_TODO), "{help}");
    // (holt/src/load/rawvol.rs `raw_stack_problems`: its words, whole.)
    let stacked = plan::Problem {
        text: "raw volume nobara/reserve (the origin of thin snapshots): its raw image /.bko-holt/raw/nobara/reserve.img isn't in snapshot 4444, and it can't come back empty, as load makes the LUKS container it had open as data (dm-6) on it: the source must be dumped and backed up again (a dump from an older bko-holt, which didn't count what was open on an LV as using it; dump again)".into(),
        ..problem(None, None)
    };
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[Reply::Back]]));
    t.app.review_problem(&mut ui, &stacked);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("the source must be dumped and backed up again") && help.contains(s::REVIEW_PROBLEM_TODO), "{help}");
    assert!(!help.contains(s::BTN_ACCEPT_EMPTY) && t.app.accept_empty.is_empty(), "{help}");
}

/// A filesystem whose only copy the restore would erase (`only_copy`,
/// audit 2026-12-14 A27) and one bko-holt recognises nothing on
/// (`fs_unrecognised`, A18): each problem's fix asks about that device
/// alone, in plain words, the focus on No; a yes passes `--accept-empty
/// DEV` on every load after it, and Review names it.
#[test]
fn a_filesystem_not_in_the_backup_comes_back_empty_on_a_yes() {
    let mut t = disks_t("app-lovelace-only-copy", false);
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // only_copy's problem; No: the same problem again; then yes.
        &[serials(), B(20), Reply::No, P, serials(), B(20), Reply::Yes],
        // Planned again with it: fs_unrecognised's, and yes.
        &[P, serials(), B(20), Reply::Yes],
        // No problem left: the run is Review's.
        &[P, serials(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("sdb2: its ext4") && help.contains("< It may be erased >"), "{help}");
    assert!(help.contains("If you can do without what is on it, let the restore erase it and make it anew, empty."), "{help}");
    let title = "Erase its only copy?";
    assert_eq!(ui.titles().iter().filter(|x| *x == title).count(), 2, "{:?}", ui.titles());
    let q = ui.flat(title, 0);
    assert!(q.contains("sdb2 (ext4, listed in fstab for /srv/archive) is on the WDC WD20EFRX-68EUZN0 (sdb) right now, and that is its only copy"), "{q}");
    assert!(q.contains("the restore erases sdb2 and makes it anew, EMPTY") && q.contains("Erase sdb2 and restore it empty?"), "{q}");
    // No is the default: Enter and Esc say no.
    assert!(q.contains("< Yes, erase it >") && q.contains("Enter: No | Esc: no"), "{q}");
    let help = ui.flat("Problem: the plan has a problem", 2);
    assert!(help.contains("sda4: nothing bko-holt recognises is on it") && help.contains("< It may come back empty >"), "{help}");
    assert!(help.contains("move its files to a filesystem bko-holt can make"), "{help}");
    let q = ui.flat("Come back empty?", 0);
    assert!(q.contains("sda4 (reiserfs, mounted at /srv/old) holds something bko-holt doesn't recognise, so none of its files are in the backup."), "{q}");
    assert!(q.contains("sda4 comes back EMPTY and is not mounted") && q.contains("fstab still names it") && q.contains("Let sda4 come back empty?"), "{q}");
    assert_eq!(t.app.accept_empty, ["sdb2", "sda4"]);
    // Named in what Review shows, and in its run.
    let last = ui.flat("Ready to restore", 3);
    assert!(last.contains("sdb2 comes back empty: its content isn't in the backup.") && last.contains("sda4 comes back empty"), "{last}");
    assert_eq!(only_run(&t).accept_empty, t.app.accept_empty);
    let plans: Vec<String> = holt_lines(&t).into_iter().map(|(l, _)| l).filter(|l| l.contains("--accept-empty")).collect();
    assert!(plans[0].ends_with("--accept-empty sdb2"), "{plans:?}");
    assert!(plans.last().unwrap().ends_with("--accept-empty sdb2 --accept-empty sda4"), "{plans:?}");
    ui.golden(title, 0, "review-only-copy");
    ui.golden("Come back empty?", 0, "review-fs-unrecognised");
    ui.golden("Problem: the plan has a problem", 0, "help-only-copy");
}

/// The scenario's `only_copy` as bko-holt says it of the other cases: its
/// WHY and WAY, and in its text HOW it came about.
fn only_copy_as(p: &mut Value, why: &str, way: Option<&str>, how: &str) {
    if p.get_str("code") != Some("only_copy") {
        return;
    }
    let (anew, back) = if why == "own_tree" { ("anew, EMPTY", "with it made anew empty") } else { ("anew without those files", "without them") };
    let todo = way.map_or(format!("back it up another way (or copy off what it holds), then give --accept-empty sdb2 to restore onto /dev/sdb {back}"), |w| {
        format!("{w}, then dump and back up again (or copy off what it holds) before restoring onto /dev/sdb, or give --accept-empty sdb2 to restore {back}")
    });
    p.put("text", format!("sdb2: its ext4 \"archive\" is on /dev/sdb2 right now, as the dump found it, but {how}, and the restore would erase it and make it {anew}; {todo}"));
    p.put("why", why);
    p.put("way", way.map_or(Value::Null, Value::from));
}

/// `only_copy` says why the backup hasn't the files (`why`), and how the next
/// one would have them (`way`): the help, the question and Review say what is
/// true of that case, never that a filesystem was mounted nowhere, or that
/// mounting it helps, where it isn't so.  Of a bko-holt that doesn't say, and
/// for `unmounted`, the words are the ones for that; for a word this doesn't
/// know they are true of any.
#[test]
fn the_question_of_an_only_copy_says_why_the_backup_has_not_its_files() {
    const NOWHERE: &str = "it was mounted nowhere when the backup was made, so the backup has none of its files.";
    const MOUNT: &str = "mount it and back up again, or copy off what it holds.";
    const ONE: &str = "mount one of the two elsewhere instead, then back up again, or copy off what it holds.";
    const COPY: &str = "copy off what it holds, or back it up another way";
    const HID: &str = "it was hidden when the dump was made, mounted at /srv/archive, with /dev/sdc1 (ext4 \"new\") mounted over it, so";
    struct Case {
        problem: Option<fn(&mut Value)>,
        title: &'static str,
        /// Why the backup hasn't its files; how to keep them; how it comes
        /// back.
        says: [&'static str; 3],
        change: &'static str,
        golden: Option<&'static str>,
    }
    let empty = "the restore erases sdb2 and makes it anew, EMPTY.";
    let without = "the restore erases sdb2 and makes it anew without them.";
    let comes_empty = "sdb2 comes back empty: its content isn't in the backup.";
    let comes_without = "sdb2 comes back without the files the backup doesn't have.";
    let part = "Erase what the backup lacks?";
    let cases = [
        Case { problem: None, title: "Erase its only copy?", says: [NOWHERE, MOUNT, empty], change: comes_empty, golden: None },
        Case { problem: Some(|p| only_copy_as(p, "unmounted", Some("mount it"), "it was mounted nowhere")), title: "Erase its only copy?", says: [NOWHERE, MOUNT, empty], change: comes_empty, golden: None },
        Case {
            problem: Some(|p| only_copy_as(p, "hidden", Some("mount one of the two elsewhere instead"), &format!("{HID} no backup of files has what is on it: this is its only copy"))),
            title: "Erase its only copy?",
            says: ["that is its only copy: when the backup was made, something else was mounted over it and hid it, so the backup has none of its files.", ONE, without],
            change: comes_without,
            golden: Some("hidden"),
        },
        Case {
            problem: Some(|p| only_copy_as(p, "hidden_part", Some("mount one of the two elsewhere instead"), &format!("{HID} a backup of files has only part of what is on it: this is the only copy of the rest"))),
            title: part,
            says: ["the backup has only part of its files: when it was made, something else was mounted over some of them and hid them.  This is the only copy of the files the backup doesn't have.", ONE, without],
            change: comes_without,
            golden: Some("part"),
        },
        Case {
            problem: Some(|p| only_copy_as(p, "part", Some("mount it whole"), "it was mounted at /mnt/y (only its directory /sub) when the dump was made, and the files beside that nowhere, so no backup of files has those: this is their only copy")),
            title: part,
            says: ["the backup has only part of its files: when it was made, only part of it was mounted.  This is the only copy of the files the backup doesn't have.", "mount it whole, then back up again, or copy off what it holds.", without],
            change: comes_without,
            golden: None,
        },
        // A btrfs with a subvolume that was mounted nowhere.
        Case {
            problem: Some(|p| only_copy_as(p, "part", Some("mount its subvolume @old"), "its subvolume @old was mounted nowhere when the dump was made, so no backup of files has the files in it: this is their only copy")),
            title: part,
            says: ["only part of it was mounted.  This is the only copy of the files the backup doesn't have.", "mount its subvolume @old, then back up again, or copy off what it holds.", without],
            change: comes_without,
            golden: None,
        },
        // No simple way to have it in the next backup.
        Case {
            problem: Some(|p| only_copy_as(p, "hidden", None, &format!("{HID} no backup of files has what is on it: this is its only copy"))),
            title: "Erase its only copy?",
            says: ["something else was mounted over it and hid it", COPY, without],
            change: comes_without,
            golden: None,
        },
        Case {
            problem: Some(|p| only_copy_as(p, "own_tree", None, "the backup of Ubuntu Core is its own tree, the gadget's four partitions only, so no backup of files has what is on it, though it was mounted at /srv/archive when the dump was made: this is its only copy")),
            title: "Erase its only copy?",
            says: [
                "that is its only copy: a backup of this system holds the system's own partitions only, and sdb2 isn't one of them.  So the backup has none of its files, though it was mounted.",
                "copy off what it holds, or back it up another way: a new backup of this system wouldn't have them either.",
                empty,
            ],
            change: comes_empty,
            golden: Some("own-tree"),
        },
        // The same system, and it wasn't mounted: that wouldn't help.
        Case {
            problem: Some(|p| only_copy_as(p, "unmounted", None, "it was mounted nowhere when the dump was made, so no backup of files has what is on it: this is its only copy")),
            title: "Erase its only copy?",
            says: [NOWHERE, "copy off what it holds, or back it up another way: a new backup of this system wouldn't have them, mounted or not.", empty],
            change: comes_empty,
            golden: None,
        },
        // (A way isn't taken from a case it may not be right for.)
        Case {
            problem: Some(|p| only_copy_as(p, "something_new", Some("do this"), "it is not in the backup")),
            title: part,
            says: ["the backup has none of its files, or not all of them.  This is the only copy of the files the backup doesn't have.", COPY, without],
            change: comes_without,
            golden: Some("unknown"),
        },
    ];
    for c in &cases {
        let mut t = disks_t("app-lovelace-only-copy", false);
        t.seen.borrow_mut().problem = c.problem;
        let pass = b"two words".to_vec();
        let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
        let mut ui = Shots::new(script(&[
            &to_disks(),
            &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
            &[serials(), B(20), Reply::Yes],
            &[P, serials(), B(20), Reply::Yes],
            &[P, serials(), P, Reply::Quit],
        ]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        let [why, keep, back] = c.says;
        let q = one_spaced(&ui.flat(c.title, 0));
        // (Longer than the screen: the rest scrolls.)
        let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
        let end = if back == empty { "Erase sdb2 and restore it empty?" } else { "Erase sdb2 and restore it without them?" };
        let keep_so = format!("To keep them, say No{} {keep}", if keep.starts_with("copy off") { " and" } else { "," });
        for says in [why, back, &keep_so, end] {
            assert!(q.contains(&one_spaced(says)), "{says:?}: {q}");
        }
        assert!(help.contains(&format!("Else stop here: {}", keep.split(": ").next().unwrap())), "{help}");
        // Said only where it is so.
        for (q, only, so) in [(&q, "mounted nowhere", why == NOWHERE), (&q, "mount it and back up again", keep == MOUNT), (&help, "Else stop here: mount it and", keep == MOUNT)] {
            assert_eq!(q.contains(only), so, "{only:?}: {q}");
        }
        for q in [&q, &help.split("What can be done:").nth(1).unwrap().to_string()] {
            assert_eq!(q.to_lowercase().contains("empty"), back == empty, "{q}");
        }
        // All of it is on the screen the answer is given on.
        assert!(q.contains("Enter: No | Esc: no") && !q.contains("more"), "{q}");
        let last = ui.flat("Ready to restore", 2);
        assert!(last.contains(c.change), "{last}");
        assert_eq!(last.contains("sdb2 comes back empty"), c.change == comes_empty, "{last}");
        if let Some(name) = c.golden {
            ui.golden(c.title, 0, &format!("review-only-copy-{name}"));
            ui.golden("Problem: the plan has a problem", 0, &format!("help-only-copy-{name}"));
        }
    }
}

/// Two spaces after a full stop are one where the line breaks there.
fn one_spaced(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Several LVs in one `only_copy` (`lvs`, 2026-12-25): the problem's screen
/// lists them, and its fix asks about each in turn, until a No.
#[test]
fn an_only_copy_of_several_lvs_asks_about_each() {
    let own = |dev: &str, why: &str| {
        format!(r#"{{"code": "only_copy", "text": "x", "dev": "{dev}", "target": "sdb", "type": "ext4", "mount": "", "why": "{why}", "way": "mount it whole", "undated": true}}"#)
    };
    let all = [own("pve/vm-100-disk-0", "unmounted"), own("pve/vm-101-disk-0", "unmounted"), own("pve/data", "part")];
    let text = "3 LVs with files that no backup has are on /dev/sdb3 right now: pve/vm-100-disk-0 (ext4), pve/vm-101-disk-0 (ext4), each: it was mounted nowhere; pve/data (ext4): it was mounted in part";
    let json = all[0].replace(r#""text": "x""#, &format!(r#""text": "{text}", "lvs": [{}]"#, all.join(", ")));
    let p = plan::problem(&crate::json::parse(&json).unwrap());
    assert_eq!(p.lvs.len(), 3);
    let names = ["pve/vm-100-disk-0", "pve/vm-101-disk-0", "pve/data"];
    for yes in 0..=3 {
        let mut t = disks_t("app-lovelace", false);
        let mut replies = vec![B(20)];
        replies.extend((0..yes).map(|_| Reply::Yes));
        if yes < 3 {
            replies.push(Reply::No);
        }
        let mut ui = Shots::new(script(&[&replies]));
        assert!(t.app.review_problem(&mut ui, &p) == Go::Stay, "planned again either way");
        ui.done();
        let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
        assert!(names.iter().all(|n| help.contains(n)) && help.contains(&one_spaced(s::ONLY_COPY_LVS_TODO)), "{help}");
        assert_eq!(t.app.accept_empty, names[..yes]);
        assert_eq!(t.app.accept_empty_part, names[2..yes.max(2)]);
        let q = one_spaced(&ui.flat("Erase its only copy?", 0));
        assert!(q.contains("pve/vm-100-disk-0 (ext4) is on") && q.contains("or one that an earlier restore made, empty.") && q.contains("Enter: No | Esc: no"), "{q}");
        if yes == 0 {
            ui.golden("Problem: the plan has a problem", 0, "help-only-copy-lvs");
        }
    }
}

/// Those beside a system that is backed up as its own partitions (2026-12-28, on
/// KDE Linux): mounted they are in no backup either, so nothing says to mount
/// them.  Each has its way through.
#[test]
fn an_only_copy_of_several_lvs_beside_an_own_tree_has_a_way_through() {
    let own = |dev: &str, ty: &str| {
        format!(r#"{{"code": "only_copy", "text": "x", "dev": "{dev}", "target": "sdb", "type": "{ty}", "mount": "", "why": "unmounted", "way": null, "undated": true}}"#)
    };
    // (The last one was mounted, on a group that is on the system's disk too.)
    let data = own("nas/data", "ext4").replace(r#""unmounted""#, r#""own_tree""#);
    let all = [own("nas/vault", "crypto_LUKS"), own("nas/member", "linux_raid_member"), data];
    let json = all[0].replace(r#""undated""#, &format!(r#""lvs": [{}], "undated""#, all.join(", ")));
    let p = plan::problem(&crate::json::parse(&json).unwrap());
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[B(20), Reply::Yes, Reply::Yes, Reply::Yes]]));
    assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
    ui.done();
    let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
    assert!(help.contains(&one_spaced(s::ONLY_COPY_LVS_APART_TODO)) && !help.contains("mount them"), "{help}");
    for (n, dev) in ["nas/vault", "nas/member", "nas/data"].into_iter().enumerate() {
        let q = one_spaced(&ui.flat("Erase its only copy?", n));
        assert!(q.contains(&format!("Erase {dev} and restore it empty?")) && q.contains("Enter: No | Esc: no"), "{q}");
        let never = if dev == "nas/data" { "a new backup of this system wouldn't have them either" } else { "a new backup of this system wouldn't have them, mounted or not" };
        assert!(q.contains(never) && !q.contains("mount it and"), "{dev}: {q}");
    }
    assert_eq!(t.app.accept_empty, ["nas/vault", "nas/member", "nas/data"]);
}

/// One whose old disk may be left out instead (`disks`, 2026-12-28): a second fix
/// asks that, saying that the raw volume's image isn't written then, and a yes
/// goes on every load.  Without `disks` there is no such fix.
#[test]
fn an_only_copys_disk_may_be_left_out_instead() {
    let one = r#"{"code": "only_copy", "text": "nas/vault: its LUKS container is on /dev/sdb1; or give --leave-out-disk sdb", "dev": "nas/vault", "target": "sdb", "type": "crypto_LUKS", "mount": "", "why": "unmounted", "way": null, "disks": ["sdb"], "os": "KDE Linux", "images": [{"name": "nas/blob", "disks": ["sdb"]}]}"#;
    let own = r#"{"code": "only_copy", "text": "x", "dev": "nas/vault", "target": "sdb", "why": "unmounted", "way": null, "disks": ["sdb"]}"#;
    let several = one.replace(r#""way": null"#, &format!(r#""way": null, "lvs": [{own}, {}]"#, own.replace("vault", "data")));
    let title = "Problem: the plan has a problem";
    for json in [one, &several] {
        let p = plan::problem(&crate::json::parse(json).unwrap());
        for yes in [false, true] {
            let mut t = disks_t("app-lovelace", false);
            let mut ui = Shots::new(script(&[&[B(21), if yes { Reply::Yes } else { Reply::No }]]));
            assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
            ui.done();
            let help = one_spaced(&ui.whole(title, 0));
            let buttons = ui.flat(title, 0);
            assert!(buttons.contains("< It may be erased >") && buttons.contains("< Leave the disk out >"), "{buttons}");
            assert!(help.contains(&one_spaced(s::OR_LEAVE_OUT_TODO)), "{help}");
            let q = one_spaced(&ui.flat("Leave a disk out?", 0));
            assert!(q.contains("The backup of this KDE Linux system") && q.contains("only the image of the volume nas/blob"), "{q}");
            assert!(q.contains("so not that image either, which stays in the backup.") && q.contains("Enter: No | Esc: no"), "{q}");
            assert_eq!(t.app.leave_out, if yes { vec!["sdb"] } else { vec![] });
            assert!(t.app.accept_empty.is_empty());
        }
        // The first fix is as it was.
        let mut t = disks_t("app-lovelace", false);
        let mut ui = Shots::new(script(&[&[B(20), Reply::No]]));
        assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
        ui.done();
        assert!(ui.titles().iter().any(|x| x == "Erase its only copy?"), "{:?}", ui.titles());
    }
    let p = plan::problem(&crate::json::parse(&one.replace(r#""disks": ["sdb"], "os""#, r#""os""#)).unwrap());
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[B(20), Reply::No]]));
    assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
    let help = one_spaced(&ui.whole(title, 0));
    assert!(!ui.flat(title, 0).contains("Leave the disk out") && !help.contains("Or leave the old disk out"), "{help}");
}

/// An md array with a partition that nothing mounted (`partitions`), and a closed
/// container on an LV (2026-12-28): each is asked about by its name, and a yes
/// accepts it.  The array's question names the partition and not that the array
/// was mounted nowhere, which another partition of it may have been.
#[test]
fn an_md_arrays_partition_and_a_closed_container_on_an_lv_have_a_way_through() {
    let md = r#"{"code": "only_copy", "text": "md0: its partition md0p2 (ext4) was mounted nowhere", "dev": "md0", "target": "sdb", "type": "", "mount": "", "container": "linux_raid_member", "container_at": "sdb1", "partitions": ["md0p2 (ext4)"]}"#;
    let unread = md.replace(r#""container_at": "sdb1""#, r#""unread": "sdb1 can't be read at byte 0""#);
    let lv = r#"{"code": "only_copy", "text": "nas/vault: its LUKS container is on /dev/sdb1", "dev": "nas/vault", "target": "sdb", "type": "crypto_LUKS", "mount": "", "why": "unmounted", "way": "open it (cryptsetup open) and mount it", "undated": true}"#;
    let part = "Erase what the backup lacks?";
    let its = "Its partition md0p2 (ext4) was mounted nowhere when the backup was made, so the backup has none of the files on it.";
    // On a data disk of a system that is backed up as its own partitions.
    let apart = md.replace(r#""partitions""#, r#""why": "unmounted", "way": null, "partitions""#);
    let on_lv = apart.replace(r#""partitions""#, r#""undated": true, "partitions""#);
    let not_in = "a new backup of this system wouldn't have it, mounted or not.";
    let not_its = "Its partition md0p2 (ext4) isn't the system's own, and the backup holds only what is, so the backup has none of the files on it.";
    let several = apart.replace(r#"["md0p2 (ext4)"]"#, r#"["md0p2 (ext4)", "md0p1 (ext4, mounted at /srv)"]"#);
    for (json, dev, title, says) in [
        (&apart, "md0", part, [not_its, "right now, and that is its only copy.", not_in]),
        (&several, "md0", part, ["Its partitions md0p2 (ext4), md0p1 (ext4, mounted at /srv) aren't the system's own, and the backup holds only what is,", "that is their only copy.", "wouldn't have them, mounted or not."]),
        (&on_lv, "md0", part, ["or one that an earlier restore made.", "This may be its only copy.", not_in]),
        (&md.to_string(), "md0", part, [its, "right now, and that is its only copy.", "Restore md0 without it?"]),
        (&unread, "md0", part, [its, "It isn't known whether md0 is still on", "Restore md0 without it?"]),
        (&lv.to_string(), "nas/vault", "Erase its only copy?", ["nas/vault (crypto_LUKS) is on", "or one that an earlier restore made, empty.", "Erase nas/vault and restore it empty?"]),
    ] {
        let p = plan::problem(&crate::json::parse(json).unwrap());
        for yes in [false, true] {
            let mut t = disks_t("app-lovelace", false);
            let mut ui = Shots::new(script(&[&[B(20), if yes { Reply::Yes } else { Reply::No }]]));
            assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
            ui.done();
            let q = one_spaced(&ui.flat(title, 0));
            for s in says {
                assert!(q.contains(s), "{s:?}: {q}");
            }
            assert!(q.contains("Enter: No | Esc: no") && !q.contains("md0 was mounted nowhere"), "{q}");
            let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
            assert_eq!(q.contains("mount it and back up again"), dev == "md0" && !json.contains("null"), "{q}");
            assert_eq!(help.contains(&one_spaced(s::MD_PARTITIONS_APART_TODO)), json.contains("null"), "{help}");
            let accepted = if yes { vec![dev] } else { vec![] };
            assert_eq!(t.app.accept_empty, accepted);
            assert_eq!(t.app.accept_empty_part, if dev == "md0" { accepted } else { vec![] });
        }
    }
}

/// A ZFS pool with what no backup has (`only_copy` with `datasets`, the one rule,
/// 2026-12-28): one question that names each, and a yes accepts the pool's device.
#[test]
fn a_pools_volumes_and_unmounted_datasets_are_erased_only_on_a_yes() {
    let vm = r#"{"code": "only_copy", "text": "ZFS pool rpool", "dev": "vda3", "target": "sdb", "type": "zfs", "mount": "", "why": "datasets", "way": null, "pool": "rpool", "guid": "7", "datasets": [{"name": "rpool/data/vm-100-disk-0", "kind": "volume", "bytes": 57344}]}"#;
    let old = r#"{"code": "only_copy", "text": "ZFS pool rpool", "dev": "vda3", "target": "sdb", "type": "zfs", "mount": "", "why": "datasets", "way": "mount them", "pool": "rpool", "guid": "7", "datasets": [{"name": "rpool/ROOT/a", "kind": "filesystem", "bytes": 5900000}, {"name": "rpool/ROOT/b", "kind": "filesystem", "bytes": null}], "undated": true}"#;
    let unread = old.replace(r#""undated": true"#, r#""unread": "sdb1 can't be read at byte 0""#);
    let hid = old.replace(r#""bytes": null"#, r#""bytes": null, "hidden": true"#).replace("mount them", "mount them, with nothing over them");
    let beside = |v: &str| v.replace(r#""guid": "7""#, r#""guid": "7", "beside": true"#).replace("mount them", "export the pool on the rescue stick");
    let (shut, shut_vm) = (beside(old), beside(vm));
    for (json, todo, says) in [
        (vm, "Else stop here, and copy off what they hold.", ["A part of ZFS pool rpool is not in the backup (a backup has files, not volumes", "right now, and that is its only copy.", "say No and copy off what it holds.", "Not in the backup: rpool/data/vm-100-disk-0"]),
        (old, "Else stop here: mount them and back up again, or", ["Parts of ZFS pool rpool are not in the backup (they were mounted nowhere when", "or one that an earlier restore made.", "say No and mount them and back up again,", "Not in the backup: rpool/ROOT/a, rpool/ROOT/b"]),
        (&unread, "Else stop here: mount them", ["rpool/ROOT/a, rpool/ROOT/b", "It isn't known whether the pool is still on", "This may be their only copy.", "Restore ZFS pool rpool without"]),
        (&hid, "Else stop here: mount them, with nothing over them", ["(they were mounted nowhere, or hidden by another mount, when", "Restore ZFS pool rpool", "with nothing over them and back up", "rpool/ROOT/b"]),
        (&shut, "Else stop here: export the pool on the rescue stick and back up again", ["not in the backup (the rescue stick that made the backup hadn't opened this pool).", "say No and export the pool", "right now", "rpool/ROOT/b"]),
        (&shut_vm, "Else stop here, and copy off", ["machine's disk, and the rescue stick that made the backup hadn't opened this pool).", "right now", "say No and copy off", "vm-100-disk-0"]),
    ] {
        let p = plan::problem(&crate::json::parse(json).unwrap());
        for yes in [false, true] {
            let mut t = disks_t("app-lovelace", false);
            let mut ui = Shots::new(script(&[&[B(20), if yes { Reply::Yes } else { Reply::No }]]));
            assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
            ui.done();
            let q = one_spaced(&ui.whole("Erase what the backup lacks?", 0));
            for s in says {
                assert!(q.contains(s), "{s:?}: {q}");
            }
            let q = one_spaced(&ui.flat("Erase what the backup lacks?", 0));
            assert!(q.contains("Enter: No | Esc: no"), "{q}");
            let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
            assert!(help.contains(&one_spaced(todo)), "{help}");
            let accepted = if yes { vec!["vda3"] } else { vec![] };
            assert_eq!(t.app.accept_empty, accepted);
            assert_eq!(t.app.accept_empty_part, accepted);
        }
    }
}

/// However many it has: what a yes does and the question come first, and then every
/// name, in the question and not in the problem, where they'd be cut off.
#[test]
fn a_pools_many_volumes_cut_nothing_off_the_question() {
    let all: Vec<String> = (0..300).map(|i| format!("rpool/data/vm-{i}-disk-0")).collect();
    let sets: Vec<String> = all.iter().map(|n| format!(r#"{{"name": "{n}", "kind": "volume", "bytes": 57344}}"#)).collect();
    let text = format!("ZFS pool rpool is on /dev/sdb3 right now, but no backup has its {}", all.join(", "));
    let json = format!(r#"{{"code": "only_copy", "text": "{text}", "dev": "vda3", "target": "sdb", "type": "zfs", "mount": "", "why": "datasets", "way": null, "pool": "rpool", "guid": "7", "datasets": [{}]}}"#, sets.join(", "));
    let p = plan::problem(&crate::json::parse(&json).unwrap());
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[B(20), Reply::No]]));
    assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
    ui.done();
    let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
    assert!(help.contains("it would erase 300 parts of ZFS pool rpool that aren't in the backup."), "{help}");
    let q = one_spaced(&ui.whole("Erase what the backup lacks?", 0));
    let ask = q.find("Restore ZFS pool rpool without what they hold?").unwrap();
    assert!(q.find("If you go on, the restore erases the pool").unwrap() < ask, "{q}");
    let names = q.replace(' ', "");
    for n in &all {
        assert!(names.contains(n), "{n}: {q}");
    }
    assert!(ask < q.find("Not in the backup: rpool/data/vm-0-disk-0,").unwrap(), "{q}");
}

/// An md array whose partitions were mounted, on a system whose backup is its own
/// partitions only: mounting them is no way to keep them.
#[test]
fn an_arrays_mounted_partitions_apart_have_their_own_words() {
    let json = r#"{"code": "only_copy", "text": "x", "dev": "md0", "target": "sdb", "type": "linux_raid_member", "mount": "", "why": "own_tree", "way": null, "partitions": ["md0p1 (ext4, mounted at /media/mine)"]}"#;
    let p = plan::problem(&crate::json::parse(json).unwrap());
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[B(20), Reply::No]]));
    assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
    ui.done();
    let q = one_spaced(&ui.whole("Erase what the backup lacks?", 0));
    assert!(q.contains("isn't the system's own, and the backup holds only what is"), "{q}");
    assert!(q.contains("or back it up another way") && !q.contains("mounted nowhere") && !q.contains("mount it and"), "{q}");
    let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
    assert!(help.contains(&one_spaced(s::MD_PARTITIONS_APART_TODO)), "{help}");
}

/// What bko-holt knows by its name alone (BitLocker, ReiserFS): nothing is made in
/// its place, and mounting it isn't the way to keep it.
#[test]
fn what_bko_holt_does_not_recognise_is_erased_only_on_a_yes() {
    let json = r#"{"code": "only_copy", "text": "x", "dev": "sda3", "target": "sdb", "type": "BitLocker", "mount": "", "why": "unmounted", "way": null, "unrecognised": true}"#;
    let maybe = json.replace(r#""unrecognised""#, r#""undated": true, "unrecognised""#);
    let unread = json.replace(r#""unrecognised""#, r#""unread": "sdb3 can't be read at byte 0", "unrecognised""#);
    for (json, says) in [
        (json, "right now, and that is its only copy."),
        (&maybe, "right now, and this may be its only copy."),
        (&unread, "sdb3 can't be read at byte 0.  This may be its only copy."),
    ] {
        let p = plan::problem(&crate::json::parse(json).unwrap());
        for yes in [false, true] {
            let mut t = disks_t("app-lovelace", false);
            let mut ui = Shots::new(script(&[&[B(20), if yes { Reply::Yes } else { Reply::No }]]));
            assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
            ui.done();
            let q = one_spaced(&ui.flat("Erase its only copy?", 0));
            for s in ["sda3 (BitLocker) held something that bko-holt doesn't recognise, and nothing had it mounted or open", &one_spaced(says), "erases it and puts nothing of it back", "Enter: No | Esc: no"] {
                assert!(q.contains(s), "{s:?}: {q}");
            }
            assert!(!q.contains("anew"), "{q}");
            let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
            let todo = if p.unread.is_some() { s::UNREAD_TODO } else { s::UNMADE_CONTENT_TODO };
            assert!(help.contains(&one_spaced(todo)), "{help}");
            let accepted = if yes { vec!["sda3"] } else { vec![] };
            assert_eq!(t.app.accept_empty, accepted);
            assert_eq!(t.app.accept_empty_gone, accepted);
        }
    }
    // One that was mounted, where a backup is of the system's own partitions.
    let own = json.replace(r#""unmounted""#, r#""own_tree""#);
    let p = plan::problem(&crate::json::parse(&own).unwrap());
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[B(20), Reply::Yes]]));
    assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
    ui.done();
    let q = one_spaced(&ui.whole("Erase its only copy?", 0));
    for s in ["doesn't recognise. A backup of this system holds the system's own partitions only, and sda3 isn't one of them,", "puts nothing of it back"] {
        assert!(q.contains(s), "{s:?}: {q}");
    }
    assert!(!q.contains("anew") && !q.contains("nothing had it mounted"), "{q}");
    let mut seen = t.app.changes(&plan::Plan::default());
    seen.retain(|c| c.contains("sda3"));
    assert_eq!(seen, ["sda3 is erased: what is on it isn't in the backup."]);
}

/// An NTFS or exFAT (the user, 2026-12-28) isn't made anew either, and nothing says to
/// mount it.
#[test]
fn what_backotter_does_not_restore_is_erased_only_on_a_yes() {
    let json = r#"{"code": "only_copy", "text": "x", "dev": "sda3", "target": "sdb", "type": "ntfs", "mount": "", "why": "unmounted", "way": null, "left_empty": true}"#;
    let maybe = json.replace(r#""left_empty""#, r#""undated": true, "left_empty""#);
    for (json, says) in [(json, "right now, and that is its only copy."), (&maybe, "Something like that is on")] {
        let p = plan::problem(&crate::json::parse(json).unwrap());
        let mut t = disks_t("app-lovelace", false);
        let mut ui = Shots::new(script(&[&[B(20), Reply::Yes]]));
        assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
        ui.done();
        let q = one_spaced(&ui.flat("Erase its only copy?", 0));
        for s in ["sda3 (ntfs) is a filesystem that BackOtter doesn't restore, and nothing had it mounted or open", says, "erases it and puts nothing of it back", "copy off what it holds"] {
            assert!(q.contains(s), "{s:?}: {q}");
        }
        assert!(!q.contains("anew") && !q.contains("recognise") && !q.contains("mount it"), "{q}");
        assert_eq!(t.app.accept_empty_gone, ["sda3"]);
    }
    // Something was mounted by FUSE, on FreeBSD: the backup may have it.
    let fuse = maybe.replace(r#""unmounted""#, r#""fuse""#);
    let p = plan::problem(&crate::json::parse(&fuse).unwrap());
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[B(20), Reply::Yes]]));
    assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
    ui.done();
    let q = one_spaced(&ui.flat("Erase its only copy?", 0));
    for s in ["something was mounted by FUSE, and the backup doesn't say from which device, so it isn't known whether the backup has its files.", "and this may be its only copy."] {
        assert!(q.contains(s), "{s:?}: {q}");
    }
    assert!(!q.contains("nothing had it mounted"), "{q}");
}

/// The same of an ext4, an XFS or a btrfs, which bko-holt restores on Linux, and so
/// doesn't call `left_empty`: on FreeBSD it makes none, so none is an earlier restore's.
#[test]
fn what_fuse_may_have_mounted_is_no_earlier_restores() {
    for ty in ["ext4", "xfs", "btrfs"] {
        let json = format!(r#"{{"code": "only_copy", "text": "x", "dev": "vtbd1p1", "target": "vtbd1", "type": "{ty}", "mount": "", "why": "fuse", "way": null, "undated": true}}"#);
        let p = plan::problem(&crate::json::parse(&json).unwrap());
        let mut t = disks_t("app-lovelace", false);
        let mut ui = Shots::new(script(&[&[B(20), Reply::Yes]]));
        assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
        ui.done();
        let q = one_spaced(&ui.flat(s::ONLY_COPY_PART_TITLE, 0));
        for x in [
            &format!("vtbd1p1 ({ty}) is on /dev/vtbd1 right now, and this may be its only copy: when the backup was made, something was mounted by FUSE"),
            "the restore erases vtbd1p1 and leaves its place EMPTY.",
            "say No and copy off what it holds, or back it up another way.",
        ] {
            assert!(q.contains(x), "{x:?}: {q}");
        }
        assert!(!q.contains("earlier restore") && !q.contains("anew") && !q.contains("mount it"), "{q}");
    }
}

/// A btrfs's seed device (`only_copy` with `seed_of`, QA 66): the backup has
/// the files, so the question doesn't say that it has none, but where they
/// go, and that the device comes back empty.
#[test]
fn a_seed_device_comes_back_empty_only_on_a_yes() {
    let mut t = disks_t("app-lovelace-only-copy", false);
    t.seen.borrow_mut().review_plan = Some(|_, p| p.replace(r#""code": "only_copy","#, r#""code": "only_copy", "seed_of": "FS1","#));
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[serials(), B(20), Reply::Yes],
        &[P, serials(), B(20), Reply::Yes],
        &[P, serials(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("Another btrfs is built on this seed device, and the restore can't build it so again."), "{help}");
    let q = ui.flat("Leave the seed device empty?", 0);
    assert!(q.contains("all the files go to the drive that was added, which must have room for them, and sdb2 comes back EMPTY, without its label."), "{q}");
    assert!(q.contains("The backup has the files as that btrfs shows them.") && !q.contains("the backup has none") && q.contains("Enter: No | Esc: no"), "{q}");
    assert_eq!(t.app.accept_empty, ["sdb2", "sda4"]);
    let last = ui.flat("Ready to restore", 2);
    assert!(last.contains("sdb2 comes back empty: its files go to the drive that was added to it."), "{last}");
}

/// Several btrfs on one seed device (`seed_of` names each) are one problem and
/// one yes: the words are of all of them, and where the backup hasn't the files
/// of one, never that they go to the added drives, or that it has none.
#[test]
fn a_seed_device_of_several_is_asked_about_for_all_of_them() {
    let cases: [(fn(&mut Value), &str, &[&str], &str); 2] = [
        (
            |p| {
                if p.get_str("code") == Some("only_copy") {
                    p.put("seed_of", "FS1 FS2");
                }
            },
            "It can put all the files of each on the drive that was added for it, and leave this one empty.",
            &[
                "several btrfs are built on it, and the restore can't build those again.",
                "all the files of each go to the drive that was added for it, which must have room for them, and sdb2 comes back EMPTY, without its label.",
                "The backup has the files as each of them shows them.",
            ],
            "sdb2 comes back empty: its files go to the drives that were added to it.",
        ),
        (
            |p| {
                if p.get_str("code") == Some("only_copy") {
                    p.put("seed_of", "FS1 FS2");
                    p.put("why", "hidden");
                    p.put("way", "unmount what hides it");
                }
            },
            "It can leave this one empty, but the backup doesn't have all the files.",
            &[
                "several btrfs are built on it, and the restore can't build those again.",
                "The backup has none of its files, or not all of them.",
                "this may be the only copy of those it doesn't have.",
                "say No and copy off what it holds, or back it up another way.",
            ],
            "sdb2 comes back empty: its content isn't in the backup.",
        ),
    ];
    for (problem, todo, says, change) in cases {
        let mut t = disks_t("app-lovelace-only-copy", false);
        t.seen.borrow_mut().problem = Some(problem);
        let pass = b"two words".to_vec();
        let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
        let mut ui = Shots::new(script(&[
            &to_disks(),
            &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
            &[serials(), B(20), Reply::Yes],
            &[P, serials(), B(20), Reply::Yes],
            &[P, serials(), P, Reply::Quit],
        ]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
        assert!(help.contains("Several btrfs are built on this seed device") && help.contains(todo), "{help}");
        let q = one_spaced(&ui.flat("Leave the seed device empty?", 0));
        for says in says {
            assert!(q.contains(says), "{says:?}: {q}");
        }
        let last = ui.flat("Ready to restore", 2);
        assert!(last.contains(change), "{last}");
    }
}

/// The same where the backup hasn't the files of what is built on it either, or
/// not all of them (`why`): never that they go to the added drive, and how to
/// keep them.  On a No nothing is accepted.
#[test]
fn a_seed_device_whose_files_the_backup_lacks_is_said_to_be_the_only_copy() {
    fn seed(p: &mut Value, why: &str, way: Option<&str>) {
        if p.get_str("code") == Some("only_copy") {
            p.put("seed_of", "FS1");
            p.put("why", why);
            p.put("way", way.map_or(Value::Null, Value::from));
        }
    }
    let cases: [(fn(&mut Value), [&str; 3]); 4] = [
        (
            |p| seed(p, "hidden", Some("mount one of the two elsewhere instead")),
            [
                "something else was mounted over it and hid it, so the backup has none of its files.",
                "this may be their only copy.",
                "say No, mount one of the two elsewhere instead, then back up again, or copy off what it holds.",
            ],
        ),
        (
            |p| seed(p, "hidden_part", None),
            [
                "so the backup has only part of them.",
                "this may be the only copy of those it doesn't have.",
                "say No and copy off what it holds, or back it up another way.",
            ],
        ),
        (
            |p| seed(p, "own_tree", None),
            [
                "sdb2 isn't one of them, so the backup has none of its files.",
                "this may be their only copy.",
                "or back it up another way: a new backup of this system wouldn't have them either.",
            ],
        ),
        (
            |p| seed(p, "left_out", None),
            [
                "The backup has none of its files, or not all of them.",
                "this may be the only copy of those it doesn't have.",
                "say No and copy off what it holds",
            ],
        ),
    ];
    for (problem, says) in cases {
        for yes in [true, false] {
            let mut t = disks_t("app-lovelace-only-copy", false);
            t.seen.borrow_mut().problem = Some(problem);
            let pass = b"two words".to_vec();
            let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
            let answers = if yes {
                vec![B(20), Reply::Yes, P, serials(), B(20), Reply::Yes, P, serials(), P, Reply::Quit]
            } else {
                vec![B(20), Reply::No, Reply::Quit]
            };
            let mut ui = Shots::new(script(&[
                &to_disks(),
                &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
                &[serials()],
                &answers,
            ]));
            assert_eq!(t.app.run(&mut ui), Exit::Quit);
            ui.done();
            let help = one_spaced(&ui.whole("Problem: the plan has a problem", 0));
            assert!(help.contains("It can leave this one empty, but the backup doesn't have all the files."), "{help}");
            let q = one_spaced(&ui.flat("Leave the seed device empty?", 0));
            for says in ["sdb2 comes back EMPTY, without its label."].iter().chain(&says) {
                assert!(q.contains(says), "{says:?}: {q}");
            }
            assert!(!q.contains("all the files go") && q.contains("Enter: No | Esc: no"), "{q}");
            if yes {
                assert_eq!(t.app.accept_empty, ["sdb2", "sda4"]);
                let last = ui.flat("Ready to restore", 2);
                assert!(last.contains("sdb2 comes back empty: its content isn't in the backup."), "{last}");
            } else {
                assert!(t.app.accept_empty.is_empty());
                assert!(holt_lines(&t).iter().all(|(l, _)| !l.contains("--accept-empty")));
            }
        }
    }
}

/// `/` on a filesystem bko-holt recognises nothing on: no flag takes it,
/// so its problem offers no way through.
#[test]
fn an_unrecognised_root_offers_no_way_through() {
    let mut t = disks_t("app-lovelace-root-unrecognised", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[Serials(vec!["F3A9C1".into(), "XK7HPL".into()]), Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("/ can't be left out, so no flag allows this"), "{help}");
    assert!(!help.contains("come back empty") && help.contains(s::REVIEW_PROBLEM_TODO), "{help}");
    assert!(!ui.titles().iter().any(|x| x == "Come back empty?"), "{:?}", ui.titles());
    assert!(t.app.accept_empty.is_empty() && t.app.reviewed.is_empty());
}

/// An exported ZFS pool with the backed-up pool's name but another GUID,
/// on a disk the restore wipes (`zfs_stale_pool`, audit 2026-12-14 list A,
/// entry 6; A14): the problem's fix asks about that device alone, naming
/// it, the disk it is on, the pool and both GUIDs, in plain words, the focus
/// on No; a yes passes `--accept-empty DEV` on every load after it, and
/// Review names it.
#[test]
fn an_old_pool_not_in_the_backup_is_erased_only_on_a_yes() {
    let mut t = disks_t("app-lovelace-stale-pool", false);
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // zfs_stale_pool's problem; No: the same problem again; then yes.
        &[serials(), B(20), Reply::No, P, serials(), B(20), Reply::Yes],
        // No problem left: the run is Review's.
        &[P, serials(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("sdb2: the exported ZFS pool rpool") && help.contains("< It may be erased >"), "{help}");
    assert!(help.contains("If the old pool holds nothing you need (an old install's leftover, say), let the restore erase it."), "{help}");
    let title = "Erase an old pool?";
    assert_eq!(ui.titles().iter().filter(|x| *x == title).count(), 2, "{:?}", ui.titles());
    let q = ui.flat(title, 0);
    assert!(q.contains("sdb2, on the WDC WD20EFRX-68EUZN0 (sdb) right now, holds an old ZFS pool named rpool (GUID 9999999999999999999)."), "{q}");
    assert!(q.contains("It is not the rpool that the backup has (GUID 15105800815207446011)") && q.contains("the backup has none of its data"), "{q}");
    assert!(q.contains("the restore erases it") && q.contains("Erase the old pool rpool on sdb2?"), "{q}");
    // No is the default: Enter and Esc say no.
    assert!(q.contains("< Yes, erase it >") && q.contains("Enter: No | Esc: no"), "{q}");
    assert_eq!(t.app.accept_empty, ["sdb2"]);
    // Named in what Review shows, and in its run.
    let last = ui.flat("Ready to restore", ui.titles().iter().filter(|x| *x == "Ready to restore").count() - 1);
    assert!(last.contains("sdb2 is erased: the old pool on it isn't in the backup.") && !last.contains("comes back empty") && !last.contains("Problem:"), "{last}");
    assert_eq!(only_run(&t).accept_empty, t.app.accept_empty);
    let plans: Vec<String> = holt_lines(&t).into_iter().map(|(l, _)| l).filter(|l| l.contains("--accept-empty")).collect();
    assert!(!plans.is_empty() && plans.iter().all(|l| l.ends_with("--accept-empty sdb2")), "{plans:?}");
    ui.golden(title, 0, "review-stale-pool");
    ui.golden("Problem: the plan has a problem", 0, "help-stale-pool");
}

/// The same for a pool that wasn't imported when the backup was made
/// (`zfs_not_imported`, QA 2; bko-backup's setup can leave one out), in its
/// own words.
#[test]
fn a_pool_not_in_the_backup_comes_back_empty_on_a_yes() {
    let mut t = disks_t("app-lovelace-stale-pool", false);
    t.seen.borrow_mut().problems =
        Some(r#"{"code": "zfs_not_imported", "text": "ZFS pool tank has labels on disk but wasn't imported when the dump was made", "dev": "sdb2", "pool": "tank", "guid": "900"}"#);
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[serials(), B(20), Reply::No, P, serials(), B(20), Reply::Yes],
        &[P, serials(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("ZFS pool tank has labels on disk") && help.contains("< It may come back empty >"), "{help}");
    assert!(help.contains("If you can do without that pool"), "{help}");
    let q = ui.flat("Restore without a pool?", 0);
    assert!(q.contains("The ZFS pool tank (GUID 900) on sdb2 wasn't imported when the backup was made, so the backup has none of its data."), "{q}");
    assert!(q.contains("come back EMPTY") && q.contains("Restore without the pool tank?"), "{q}");
    assert!(q.contains("< Yes, empty >") && q.contains("Enter: No | Esc: no"), "{q}");
    assert_eq!(t.app.accept_empty, ["sdb2"]);
    let last = ui.flat("Ready to restore", ui.titles().iter().filter(|x| *x == "Ready to restore").count() - 1);
    assert!(last.contains("sdb2 comes back empty: its content isn't in the backup.") && !last.contains("Problem:"), "{last}");
    assert_eq!(only_run(&t).accept_empty, t.app.accept_empty);
}

/// The same where bko-backup left something out (`only_copy` with
/// `left_out`): the disk here is erased, whatever is on it.
#[test]
fn a_disk_is_erased_only_on_a_yes_where_something_was_left_out() {
    let mut t = disks_t("app-lovelace-stale-pool", false);
    t.seen.borrow_mut().problems = Some(
        r#"{"code": "only_copy", "text": "/dev/sdb: it isn't blank", "dev": "/dev/sdb", "target": "sdb", "type": "", "mount": "", "left_out": "sdb2 (ntfs, 300 GiB), ZFS dataset tank/old"}"#,
    );
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[serials(), B(20), Reply::No, P, serials(), B(20), Reply::Yes],
        &[P, serials(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("< It may be erased >") && help.contains("Else stop here, and copy off what it holds."), "{help}");
    let q = ui.flat("Erase this disk?", 0);
    assert!(q.contains("as bko-backup left them out: sdb2 (ntfs, 300 GiB), ZFS dataset tank/old. Everything on the WDC WD20EFRX-68EUZN0 (sdb) will be erased."), "{q}");
    assert!(q.contains("< Yes, erase it >") && q.contains("Enter: No | Esc: no") && q.contains("Go on?"), "{q}");
    assert_eq!(only_run(&t).accept_empty, ["/dev/sdb"]);
    let last = ui.flat("Ready to restore", ui.titles().iter().filter(|x| *x == "Ready to restore").count() - 1);
    assert!(last.contains("/dev/sdb is erased: what is on it may be in no backup.") && !last.contains("Problem:"), "{last}");
    // Asked again once another disk is chosen, or an old one left out:
    // bko-holt refuses the name of a disk that is no target.
    let c = t.app.plan.as_ref().unwrap().candidates[0].clone();
    t.app.map_to("sdb", &c, None);
    assert_eq!(t.app.accept_empty, [""; 0]);
    t.app.accept_empty = vec!["/dev/sdb".into(), "sda4".into()];
    let mut ui = Shots::new(script(&[&[Reply::Yes]]));
    assert!(matches!(t.app.leave_out_question(&mut ui, s::SCR_REVIEW, None, &["sdb".into()]), Ok(true)));
    assert_eq!(t.app.accept_empty, [""; 0]);
}

/// The same for an old pool in a LUKS container on that disk
/// (`zfs_stale_pool` with `container` and `container_at`, review-today
/// P-5): the question says what the pool is in and where; a yes passes
/// `--accept-empty` with the pool's device (dm-3).
#[test]
fn an_old_pool_in_a_luks_container_is_erased_only_on_a_yes() {
    let mut t = disks_t("app-lovelace-stale-pool-luks", false);
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[serials(), B(20), Reply::Yes],
        &[P, serials(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("dm-3: the exported ZFS pool rpool") && help.contains("< It may be erased >"), "{help}");
    let q = ui.flat("Erase an old pool?", 0);
    assert!(
        q.contains("dm-3, in a LUKS container on sdb2, on the WDC WD20EFRX-68EUZN0 (sdb) right now, holds an old ZFS pool named rpool (GUID 9999999999999999999)."),
        "{q}"
    );
    assert!(q.contains("Erase the old pool rpool on dm-3?") && q.contains("Enter: No | Esc: no"), "{q}");
    assert_eq!(t.app.accept_empty, ["dm-3"]);
    let last = ui.flat("Ready to restore", ui.titles().iter().filter(|x| *x == "Ready to restore").count() - 1);
    assert!(last.contains("dm-3 is erased: the old pool on it isn't in the backup.") && !last.contains("Problem:"), "{last}");
    let plans: Vec<String> = holt_lines(&t).into_iter().map(|(l, _)| l).filter(|l| l.contains("--accept-empty")).collect();
    assert!(!plans.is_empty() && plans.iter().all(|l| l.ends_with("--accept-empty dm-3")), "{plans:?}");
}

/// Where it isn't known whether the only copy, or an old pool, is still on
/// a disk the restore wipes (`only_copy`'s and `zfs_stale_pool`'s `unread`,
/// `only_copy`'s `undated`; the user's decision, 2026-12-22): asked about
/// too, saying why it isn't known and never that it is there, the focus on
/// No; a yes passes `--accept-empty DEV`.
#[test]
fn what_may_be_on_a_disk_that_cant_be_read_is_erased_only_on_a_yes() {
    let mut t = disks_t("app-lovelace-may-be-there", false);
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // No: the same problem again; then yes to each of the three.
        &[serials(), B(20), Reply::No, P, serials(), B(20), Reply::Yes],
        &[P, serials(), B(20), Reply::Yes],
        &[P, serials(), B(20), Reply::Yes],
        &[P, serials(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("sdb2 can't be read at byte 0") && help.contains("< It may be erased >"), "{help}");
    assert!(help.contains("copy off what can still be read of that disk, or restore onto another disk."), "{help}");
    let title = "Erase what can't be read?";
    assert_eq!(ui.titles().iter().filter(|x| *x == title).count(), 3, "{:?}", ui.titles());
    let q = ui.flat(title, 0);
    assert!(
        q.contains("It isn't known whether sdb2 (ext4, listed in fstab for /srv/archive) is still on the WDC WD20EFRX-68EUZN0 (sdb): sdb2 can't be read at byte 0 (Input/output error (os error 5))."),
        "{q}"
    );
    assert!(q.contains("this may be the only copy") && q.contains("Erase that disk, and restore sdb2 empty?"), "{q}");
    // No is the default: Enter and Esc say no.
    assert!(q.contains("< Yes, erase it >") && q.contains("Enter: No | Esc: no"), "{q}");
    let q = ui.flat("Erase its only copy?", 0);
    assert!(q.contains("sdb3 (vfat) is on the WDC WD20EFRX-68EUZN0 (sdb) right now.  It can't be told whether that is the old one"), "{q}");
    assert!(q.contains("Enter: No | Esc: no") && !q.contains("that is its only copy"), "{q}");
    let q = ui.flat(title, 2);
    assert!(q.contains("It isn't known whether the old ZFS pool rpool (GUID 9999999999999999999) of dm-3 is still on the WDC WD20EFRX-68EUZN0 (sdb): "), "{q}");
    assert_eq!(t.app.accept_empty, ["sdb2", "sdb3", "dm-3"]);
    assert_eq!(only_run(&t).accept_empty, t.app.accept_empty);
}

/// A LUKS2 volume whose header metadata the backup couldn't read
/// (`luks_unread`, the user's decision, 2026-12-22): the problem's fix asks
/// about that device alone, saying what isn't kept, the focus on No; a yes
/// passes `--accept-luks-defaults DEV` on every load after it, and Review
/// names it.
#[test]
fn a_luks_volume_of_unread_metadata_gets_the_defaults_only_on_a_yes() {
    let mut t = disks_t("app-lovelace-luks-unread", false);
    let pass = b"two words".to_vec();
    let serials = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // luks_unread's problem; No: the same problem again; then yes.
        &[serials(), B(20), Reply::No, P, serials(), B(20), Reply::Yes],
        // No problem left: the run is Review's.
        &[P, serials(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("sda3: the dump couldn't read its LUKS2 header's metadata") && help.contains("< Use the defaults >"), "{help}");
    // The rest under it (pipe.rs reads this help to its end).
    assert!(help.contains("What can be done: If cryptsetup's default encryption settings will do, v more below"), "{help}");
    let title = "Use the default encryption?";
    assert_eq!(ui.titles().iter().filter(|x| *x == title).count(), 2, "{:?}", ui.titles());
    let q = ui.flat(title, 0);
    assert!(q.contains("sda3 is an encrypted volume (LUKS2), and the backup couldn't read how it was made") && q.contains("allow-discards aren't known"), "{q}");
    assert!(q.contains("Make sda3 with cryptsetup's defaults?") && q.contains("Enter: No | Esc: no"), "{q}");
    assert_eq!(t.app.accept_luks_defaults, ["sda3"]);
    assert!(t.app.accept_empty.is_empty());
    let last = ui.flat("Ready to restore", ui.titles().iter().filter(|x| *x == "Ready to restore").count() - 1);
    assert!(last.contains("sda3 is encrypted with cryptsetup's defaults: the backup couldn't read how it was.") && !last.contains("Problem:"), "{last}");
    assert_eq!(only_run(&t).accept_luks_defaults, t.app.accept_luks_defaults);
    let plans: Vec<String> = holt_lines(&t).into_iter().map(|(l, _)| l).filter(|l| l.contains("--accept-luks-defaults")).collect();
    assert!(!plans.is_empty() && plans.iter().all(|l| l.ends_with("--accept-luks-defaults sda3")), "{plans:?}");
    ui.golden(title, 0, "review-luks-unread");
    ui.golden("Problem: the plan has a problem", 0, "help-luks-unread");
    // Another snapshot or machine: asked again.
    t.app.forget_disks();
    assert!(t.app.accept_luks_defaults.is_empty());
}

/// A `luks_unread` the flag can't make (`accept` false): no fix offered.
#[test]
fn a_luks_volume_the_defaults_cannot_make_is_not_offered_them() {
    for (accept, offered) in [(Some(false), false), (Some(true), true), (None, true)] {
        let mut t = disks_t("app-lovelace-luks-unread", false);
        let mut ui = Shots::new(script(&[&[Reply::Back]]));
        let x = plan::Problem { code: plan::LUKS_UNREAD.into(), text: "sda3: no".into(), dev: Some("sda3".into()), accept, ..plan::Problem::default() };
        t.app.review_problem(&mut ui, &x);
        ui.done();
        let help = ui.flat("Problem: the plan has a problem", 0);
        assert_eq!(help.contains("< Use the defaults >"), offered, "{help}");
        assert_eq!(help.contains("let the restore use them"), offered, "{help}");
    }
}

/// A boot area the backup has no copy of (`boot_area_missing`, the user's
/// decision, 2026-12-22): the problem's fix asks about it alone, saying
/// whether the system starts without it and what is left to do, the focus on
/// No; a yes accepts it, and Review names it.
#[test]
fn a_boot_area_the_backup_lacks_is_left_out_only_on_a_yes() {
    let again = "before the first start by UEFI, put its boot loader (EFI/BOOT/BOOTX64.EFI) there";
    let esp = plan::Problem {
        code: plan::BOOT_AREA_MISSING.into(),
        text: "vdb2: this EFI system partition was mounted nowhere, so its files aren't in the backup, and the dump has no copy of it".into(),
        dev: Some("vdb2".into()),
        what: Some("esp".into()),
        why: Some("unread".into()),
        boots: Some("unsure".into()),
        again: Some(again.into()),
        ..plan::Problem::default()
    };
    let title = "Restore without it?";
    for yes in [false, true] {
        let mut t = disks_t("app-lovelace-luks-unread", false);
        let mut ui = Shots::new(script(&[&[B(20), if yes { Reply::Yes } else { Reply::No }]]));
        t.app.review_problem(&mut ui, &esp);
        ui.done();
        let help = ui.flat("Problem: the plan has a problem", 0);
        assert!(help.contains("< Go on without it >") && help.contains("a second try may read it"), "{help}");
        let q = ui.flat(title, 0);
        assert!(q.contains("vdb2 is an EFI system partition") && q.contains("it couldn't be read when the backup was made"), "{q}");
        assert!(q.contains("vdb2 comes back EMPTY.") && q.contains("The restored system MAY NOT START until its boot loader is put back."), "{q}");
        assert!(q.contains(&format!("After the restore, {again}.")) && q.contains("Enter: No | Esc: no"), "{q}");
        ui.golden(title, 0, "review-boot-area");
        if yes {
            assert_eq!(t.app.accept_empty, ["vdb2"]);
            assert_eq!(t.app.accept_empty_boot, [("vdb2".to_string(), Some(again.to_string()))]);
            // Done's lines; one with nothing left to do has none.
            t.app.accept_empty_boot.push(("vdb1".to_string(), None));
            assert_eq!(t.app.boot_areas_again(), [format!("  - vdb2: {again}.")]);
            // Another snapshot or machine: asked again.
            t.app.forget_disks();
        }
        assert!(t.app.accept_empty.is_empty() && t.app.accept_empty_boot.is_empty());
    }
    // The other areas' words.
    for (what, boots, loader, says) in [
        ("esp", "yes", true, "the restore makes x anew with this system's own boot loader."),
        ("boot_code", "yes", false, "The old machine started without it."),
        ("gap", "unsure", false, "The start of the old disk x has boot code"),
        ("boot_areas", "no", false, "THE RESTORED DISK WILL NOT START."),
    ] {
        let mut t = disks_t("app-lovelace-luks-unread", false);
        let mut ui = Shots::new(script(&[&[B(20), Reply::Yes]]));
        let x = plan::Problem { dev: Some("x".into()), what: Some(what.into()), boots: Some(boots.into()), loader, again: None, ..esp.clone() };
        t.app.review_problem(&mut ui, &x);
        ui.done();
        let q = ui.flat(title, 0);
        assert!(q.contains(says) && !q.contains("After the restore,"), "{what}: {q}");
    }
    // Too big to keep: a second try would leave it out too.
    let mut t = disks_t("app-lovelace-luks-unread", false);
    let mut ui = Shots::new(script(&[&[B(20), Reply::Yes]]));
    t.app.review_problem(&mut ui, &plan::Problem { why: Some("too_big".into()), ..esp });
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("copy them off the old machine first") && !help.contains("a second try"), "{help}");
    assert!(ui.flat(title, 0).contains("it was too big to keep"));
    // What is left to do names the new disk's partition: another disk
    // chosen for the old one, and it is asked again; the same one, not.
    let c = |n: &str| plan::Disk { node: n.into(), ..plan::Disk::default() };
    t.app.accept_empty.push("sda4".into());
    t.app.map_to("vdb", &c("da0"), None);
    assert_eq!(t.app.accept_empty, ["sda4"]);
    t.app.accept_empty.push("vdb2".into());
    t.app.accept_empty_boot.push(("vdb2".into(), Some("newfs_msdos /dev/da0p2".into())));
    t.app.map_to("vdb", &c("da0"), None);
    assert_eq!((t.app.accept_empty.len(), t.app.accept_empty_boot.len()), (2, 1));
    t.app.map_to("vdb", &c("da1"), None);
    assert_eq!(t.app.accept_empty, ["sda4"]);
    assert!(t.app.accept_empty_boot.is_empty());
}

/// A disk left out takes what was accepted with it, which bko-holt would
/// refuse as naming nothing; No keeps it.
#[test]
fn leaving_a_disk_out_forgets_what_was_accepted() {
    for yes in [true, false] {
        let mut t = disks_t("app-lovelace-leave-out", false);
        t.app.accept_empty = vec!["sdb1".into(), "dm-3".into()];
        t.app.accept_empty_pools = vec!["dm-3".into()];
        t.app.accept_empty_part = vec!["sdb1".into()];
        t.app.accept_empty_boot = vec![("sdb1".into(), None)];
        t.app.accept_luks_defaults = vec!["sdb2".into()];
        let mut ui = Shots::new(script(&[&[if yes { Reply::Yes } else { Reply::No }]]));
        assert_eq!(t.app.leave_out_question(&mut ui, "Review", None, &["sdb".to_string()]).ok(), Some(yes));
        ui.done();
        assert_eq!(t.app.accept_empty_boot.is_empty(), yes);
        let left = [&t.app.accept_empty, &t.app.accept_empty_pools, &t.app.accept_empty_part, &t.app.accept_luks_defaults].map(Vec::len);
        assert_eq!(left, if yes { [0; 4] } else { [2, 1, 1, 1] });
    }
}

/// An old disk that holds none of the backup (`disk_not_in_backup`, audit
/// 2026-12-14 A6): Disks asks before a disk is chosen for it, the focus on
/// No; Yes leaves it out (`--leave-out-disk sdb` on every load after it, no
/// `--map` for it), and the restore goes on without a disk for it.
#[test]
fn a_disk_with_none_of_the_backup_is_left_out_on_a_yes() {
    let mut t = disks_t("app-lovelace-leave-out", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        // Asked at once: Yes.
        &[Reply::Yes],
        // Planned again without it: old disk 1 onto the Crucial, as it is.
        &[P, Pick(0), Pick(0), Pick(0), P],
        &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // Review: one disk to confirm.
        &[Serials(vec!["F3A9C1".into()]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let title = "Leave a disk out?";
    assert_eq!(ui.titles().iter().filter(|x| *x == title).count(), 1, "asked once: {:?}", ui.titles());
    let q = ui.flat(title, 0);
    assert!(q.contains("The backup of this Ubuntu Core system holds only what is on the system's own partitions.") && q.contains("Old disk 2 (WDC WD20EFRX-68EUZN0, 2.00 TB, /srv) holds none of them"), "{q}");
    assert!(q.contains("nothing is erased or written for it") && q.contains("Leave it out of the restore?"), "{q}");
    // No is the default: Enter and Esc say no.
    assert!(q.contains("Enter: No | Esc: no"), "{q}");
    let d = ui.text("Where each disk goes", 0);
    assert!(d.contains("Old disk 2: WDC WD20EFRX-68EUZN0") && d.contains("-> left out: nothing is erased or written for it"), "{d}");
    assert_eq!(t.app.leave_out, ["sdb"]);
    // Every load after the yes names it, none maps it; none before.
    let lines = holt_lines(&t);
    assert!(!lines[0].0.contains("--leave-out-disk"), "{lines:#?}");
    assert!(lines[1..].iter().all(|(l, _)| l.ends_with(" --leave-out-disk sdb") && !l.contains("--map sdb=")), "{lines:#?}");
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("Old disk 2 (WDC WD20EFRX-68EUZN0) is left out: its files aren't in the backup."), "{review}");
    assert!(!review.contains("WD-WCC4M5XK7HPL"), "one disk to confirm: {review}");
    let run = only_run(&t);
    assert_eq!(run.leave_out_disk, ["sdb"]);
    assert!(run.map.iter().all(|(s, _)| s != "sdb"), "{:?}", run.map);
    ui.golden(title, 0, "disks-leave-out");
    // Another snapshot or machine: asked again.
    t.app.forget_disks();
    assert!(t.app.leave_out.is_empty() && t.app.leave_out_asked.is_empty());
}

/// A volume group that LVM can't make or activate again (the user,
/// 2027-01-01): Disks asks, the focus on No, with bko-holt's reason and all
/// that is missing without the group; Yes gives every load after it
/// `--leave-out-vg`, and Review says what is missing.
#[test]
fn a_volume_group_that_lvm_cant_make_is_left_out_on_a_yes() {
    let mut t = disks_t("app-lovelace-leave-out-vg", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        // Asked at once: Yes.
        &[Reply::Yes],
        &[P, Pick(0), Pick(0), Pick(0), P],
        &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[Serials(vec!["F3A9C1".into(), "XK7HPL".into()]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let title = s::LEAVE_OUT_VG_TITLE;
    assert_eq!(ui.titles().iter().filter(|x| *x == title).count(), 1, "asked once: {:?}", ui.titles());
    let q = ui.flat(title, 0);
    assert!(q.contains("Volume group archive was exported (vgexport) when the dump was made, and LVM activates no volume of such a group."), "{q}");
    for missing in ["its volumes archive/media and archive/old", "what was mounted at /srv/media", "sdb3 is made and left blank", "the backup has nothing of archive/media and archive/old", "gets nofail"] {
        assert!(q.contains(missing), "{missing}: {q}");
    }
    // No is the default: Enter and Esc say no.
    assert!(q.contains("With No, nothing is written here.") && q.contains("Enter: No | Esc: no"), "{q}");
    let lines = holt_lines(&t);
    assert!(!lines[0].0.contains("--leave-out-vg"), "{lines:#?}");
    assert!(lines[1..].iter().all(|(l, _)| l.ends_with(" --leave-out-vg archive")), "{lines:#?}");
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("Volume group archive (UUID Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff, on sdb3) isn't made, so these are missing: its volumes archive/media and archive/old"), "{review}");
    assert_eq!(only_run(&t).leave_out_vg, ["archive"]);
    ui.golden(title, 0, "disks-leave-out-vg");
    // Another snapshot or machine: asked again.
    t.app.forget_disks();
    assert!(t.app.leave_out_vg.is_empty() && t.app.leave_out_vg_asked.is_empty());
}

/// No on Disks: never asked again there, no load has the option, and Review
/// blocks with the problem, whose fix asks again (No: refused still; Yes:
/// planned again without the group).
#[test]
fn a_volume_group_stays_unless_the_user_says_so() {
    let mut t = disks_t("app-lovelace-leave-out-vg", false);
    let pass = b"two words".to_vec();
    let both = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Reply::No],
        &[Pick(0), Pick(0), Pick(0), P],
        &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[both(), B(20), Reply::No, P, both(), B(20), Reply::Yes],
        // The status, then the plan, both without it.
        &[P, P, both(), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles().iter().filter(|x| *x == s::LEAVE_OUT_VG_TITLE).count(), 3, "{:?}", ui.titles());
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("< Leave the group out >") && help.contains("everything else is restored, and nothing of the group"), "{help}");
    let lines = holt_lines(&t);
    let with: Vec<usize> = lines.iter().enumerate().filter(|(_, (l, _))| l.contains("--leave-out-vg")).map(|(i, _)| i).collect();
    assert_eq!(with, [lines.len() - 2, lines.len() - 1], "{lines:#?}");
    assert!(lines[lines.len() - 2].0.contains(" --only status "), "{lines:#?}");
    assert_eq!(only_run(&t).leave_out_vg, ["archive"]);
    ui.golden("Problem: the plan has a problem", 0, "review-leave-out-vg");
}

/// A volume group of bko-holt's `groups`, and a way without it.
fn vg_way(name: &str, uuid: &str, on: &str, mounts: &[&str]) -> plan::VgWay {
    plan::VgWay {
        vgs: vec![uuid.into()],
        groups: vec![plan::Vg { name: name.into(), uuid: uuid.into(), on: vec![on.into()], why: None }],
        mounts: mounts.iter().map(|m| m.to_string()).collect(),
        missing: vec![format!("volume group {name} (on {on}) isn't made"), format!("{on} is made and left blank")],
    }
}

fn two_named_vg0() -> plan::Problem {
    plan::Problem {
        code: "unsupported".into(),
        text: "the source has 2 volume groups named vg0".into(),
        vg: Some("vg0".into()),
        says: Some("the source has 2 volume groups named vg0".into()),
        leave_out_vg: vec![vg_way("vg0", "UUID-A", "sdb1", &["/srv"]), vg_way("vg0", "UUID-B", "sdc1", &[])],
        ..plan::Problem::default()
    }
}

/// Two volume groups with one name: the user picks by device and UUID, then
/// says yes to that one; its UUID is what every load gets.  Back from the
/// list, or No to the one picked, leaves none out.
#[test]
fn of_two_volume_groups_with_one_name_the_user_picks() {
    for (replies, chosen) in [
        (&[Pick(1), Reply::Yes][..], Some("UUID-B")),
        (&[Pick(0), Reply::Yes], Some("UUID-A")),
        (&[Pick(0), Reply::No], None),
        (&[Pick(1), Reply::Back], None),
        (&[Reply::Back], None),
    ] {
        let mut t = disks_t("app-lovelace", false);
        t.app.layout = Some("/x/layout.json".into());
        t.app.accept_empty = vec!["vg0/srv".into()];
        t.app.accept_luks_defaults = vec!["sdb1".into()];
        let mut ui = Shots::new(script(&[replies]));
        assert_eq!(t.app.leave_out_vg_question(&mut ui, "Disks", &two_named_vg0()).ok(), Some(chosen.is_some()));
        ui.done();
        let list = ui.flat(s::WHICH_VG_TITLE, 0);
        for row in ["Leave out the one on sdb1 UUID UUID-A mounted at /srv", "Leave out the one on sdc1 UUID UUID-B nothing of it was mounted"] {
            assert!(list.contains(row), "{row}: {list}");
        }
        let given: Vec<String> = chosen.iter().map(|c| c.to_string()).collect();
        // Every run of load has it, one after a reboot too.
        for stage in [holt_args::Stage::Plan, holt_args::Stage::Status, holt_args::Stage::Through("close".into()), holt_args::Stage::Only("boot".into())] {
            assert_eq!(t.app.full_load(stage, false).unwrap().leave_out_vg, given);
        }
        // Its yes stands for no other answer: what was accepted is asked again.
        assert_eq!(t.app.accept_empty.is_empty(), chosen.is_some());
        assert_eq!(t.app.accept_luks_defaults.is_empty(), chosen.is_some());
        if chosen == Some("UUID-B") {
            let q = ui.flat(s::LEAVE_OUT_VG_TITLE, 0);
            assert!(q.contains("sdc1 is made and left blank") && !q.contains("sdb1 is made"), "only the one picked: {q}");
            ui.golden(s::WHICH_VG_TITLE, 0, "which-vg");
        }
    }
}

/// A volume group that the restored system needs: bko-holt gives no way, so
/// nothing is offered, and Review says why.  Of two with one name, the
/// question names the one that can't be left out.
#[test]
fn a_volume_group_that_the_system_needs_is_not_offered() {
    let needed = plan::Vg { name: "vg0".into(), uuid: "UUID-A".into(), on: vec!["sdb1".into()], why: Some("the restored system's / is on it".into()) };
    let p = plan::Problem { leave_out_vg: Vec::new(), vg_needed: vec![needed.clone()], ..two_named_vg0() };
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[Reply::Back]]));
    t.app.review_problem(&mut ui, &p);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("The restored system needs that volume group, so it can't be left out.") && !help.contains(s::BTN_TO_LEAVE_OUT_VG), "{help}");
    let p = plan::Problem { leave_out_vg: vec![vg_way("vg0", "UUID-B", "sdc1", &[])], vg_needed: vec![needed], ..two_named_vg0() };
    let mut ui = Shots::new(script(&[&[Reply::No]]));
    assert_eq!(t.app.leave_out_vg_question(&mut ui, "Disks", &p).ok(), Some(false));
    ui.done();
    let q = ui.flat(s::LEAVE_OUT_VG_TITLE, 0);
    assert!(q.contains("The one on sdb1 can't be left out: the restored system's / is on it."), "{q}");
}

/// A group left out on Review where a restore was begun: the status is read
/// again with the option, and Resume asks again; where none was, Review goes
/// on.
#[test]
fn leaving_a_group_out_on_review_asks_about_a_begun_restore_again() {
    for begun in [false, true] {
        let mut t = disks_t("app-lovelace-leave-out-vg", false);
        let pass = b"two words".to_vec();
        let mut ui = Shots::new(script(&[
            &to_disks(),
            &[Reply::No, Pick(0), Pick(0), Pick(0), P],
            &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass]), P, P, Reply::Quit],
        ]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        t.app.resume = Some(false);
        if begun {
            t.seen.borrow_mut().status = Some(|d| {
                let v = d.replace(r#""restore_started": false"#, r#""restore_started": true"#);
                assert_ne!(v, d);
                v
            });
        }
        let p = t.app.plan.as_ref().unwrap().vg_to_leave_out().unwrap().clone();
        let mut ui = Shots::new(script(&[&[B(20), Reply::Yes, P]]));
        let go = t.app.review_problem(&mut ui, &p);
        assert!(go == if begun { Go::Swap(super::Step::Resume) } else { Go::Stay }, "begun {begun}");
        ui.done();
        assert!(t.app.resume.is_none());
        let last = holt_lines(&t).last().unwrap().0.clone();
        assert!(last.contains(" --only status ") && last.ends_with(" --leave-out-vg archive"), "{last}");
    }
}

/// A group left out that bko-holt can make after all (a bigger disk chosen
/// since): back in, said on Disks, and asked about afresh if it is refused
/// again.
#[test]
fn a_group_that_can_be_made_after_all_is_back_in() {
    let fits = |vg: &str| plan::Plan { problems: vec![plan::Problem { code: "other".into(), vg: Some(vg.into()), uuid: Some("UUID-A".into()), ..plan::Problem::default() }], ..plan::Plan::default() };
    let mut t = disks_t("app-lovelace", false);
    t.app.leave_out_vg = vec![vg_way("vg0", "UUID-A", "sdb1", &[])];
    t.app.leave_out_vg_asked = vec!["vg0".into()];
    assert!(!t.app.takes_vg_back(&plan::Plan::default()));
    assert!(t.app.takes_vg_back(&fits("vg0")));
    assert!(t.app.leave_out_vg.is_empty() && t.app.leave_out_vg_asked.is_empty());
    assert!(t.app.disks_notice.as_deref().unwrap().contains("Volume group vg0 can be made after all"), "{:?}", t.app.disks_notice);
    assert!(!t.app.takes_vg_back(&fits("vg0")), "once");
}

/// The same on Disks: the next plan has the group again, and as bko-holt
/// refuses it here still, it is asked about again.
#[test]
fn disks_takes_a_group_back_in_by_the_plan() {
    let mut t = disks_t("app-lovelace-leave-out-vg", false);
    t.seen.borrow_mut().disks_plan = Some(|_, p| {
        if !p.contains(r#""code": "vg_left_out""#) {
            return p;
        }
        let v = p.replace(r#""problems": ["#, r#""problems": [{"code": "other", "text": "load can make it", "vg": "archive", "uuid": "U"}, "#);
        assert!(v.contains("load can make it"));
        v
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Yes, P, P, Reply::No, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles().iter().filter(|x| *x == s::LEAVE_OUT_VG_TITLE).count(), 2, "{:?}", ui.titles());
    assert!(t.app.leave_out_vg.is_empty());
    let d = ui.flat("Where each disk goes", 0);
    assert!(d.contains("Volume group archive can be made after all: not left out."), "{d}");
    let given: Vec<bool> = holt_lines(&t).iter().map(|(l, _)| l.contains("--leave-out-vg")).collect();
    assert_eq!(given, [false, true, false]);
}

/// What a restore would erase of a group left out has its own words: nothing is
/// made in its place, and it was not "mounted nowhere".
#[test]
fn the_only_copy_in_a_group_left_out_says_it_is_erased() {
    let p = plan::Problem {
        code: "only_copy".into(),
        text: "sdb3: ...".into(),
        dev: Some("sdb3".into()),
        vg: Some("archive".into()),
        volumes: vec!["archive/media".into(), "archive/old".into()],
        disk: Some("sdb".into()),
        fstype: Some("LVM2_member".into()),
        accept: Some(true),
        ..plan::Problem::default()
    };
    let mut t = disks_t("app-lovelace", false);
    let mut ui = Shots::new(script(&[&[B(20), Reply::Yes]]));
    assert!(t.app.review_problem(&mut ui, &p) == Go::Stay);
    ui.done();
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("If you need what is in that volume group, stop here"), "{help}");
    let q = ui.flat("Erase its only copy?", 0);
    assert!(q.contains("Volume group archive, which you leave out, is now on") && q.contains("The backup has nothing of archive/media, archive/old"), "{q}");
    assert!(q.contains("sdb3 is made and left blank") && !q.contains("mounted nowhere") && !q.contains("EMPTY"), "{q}");
    assert!(q.contains("Enter: No | Esc: no"), "{q}");
    assert_eq!((t.app.accept_empty.clone(), t.app.accept_empty_gone.clone()), (vec!["sdb3".to_string()], vec!["sdb3".to_string()]));
}

/// No on Disks: the disk goes on as before (onto the WD Red here), never
/// asked again there; Review's plan is refused and its problem offers it
/// again (No: refused still; Yes: planned again without it).
#[test]
fn a_disk_with_none_of_the_backup_stays_unless_the_user_says_so() {
    let mut t = disks_t("app-lovelace-leave-out", false);
    let pass = b"two words".to_vec();
    let both = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Reply::No],
        &[Pick(0), Pick(0), Pick(0), P],
        &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        // Restore: the problem's help; its fix asks: No, then Yes.
        &[both(), B(20), Reply::No, P, both(), B(20), Reply::Yes],
        // Planned again without it: one disk to confirm.
        &[P, Serials(vec!["F3A9C1".into()]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let title = "Leave a disk out?";
    assert_eq!(ui.titles().iter().filter(|x| *x == title).count(), 3, "{:?}", ui.titles());
    let help = ui.flat("Problem: the plan has a problem", 0);
    assert!(help.contains("give load --leave-out-disk sdb") && help.contains("< Leave the disk out >"), "{help}");
    assert!(help.contains("If the restored system can do without what is on that disk, leave it out"), "{help}");
    assert!(ui.flat("Ready to restore", 0).contains("Problem: Ubuntu Core: the dump has sdb"));
    assert_eq!(t.app.leave_out, ["sdb"]);
    let lines = holt_lines(&t);
    let with: Vec<usize> = lines.iter().enumerate().filter(|(_, (l, _))| l.contains("--leave-out-disk")).map(|(i, _)| i).collect();
    // Only the last plan, Review's after the yes, and never with sdb mapped.
    assert_eq!(with, [lines.len() - 1], "{lines:#?}");
    let last = &lines.last().unwrap().0;
    assert!(!last.contains("--map sdb=") && !last.contains("--only-disk /dev/disk/by-id/ata-WDC"), "{last}");
    assert_eq!(only_run(&t).leave_out_disk, ["sdb"]);
    ui.golden("Problem: the plan has a problem", 0, "review-leave-out");
}

/// A disk left out on Review, after the passphrases and the status: the typed
/// one that was for its volume alone is gone, with its file and Review's line
/// about it (one that the plan still asks for stays), and the status that Try
/// again compares with doesn't name the disk's target.
#[test]
fn leaving_a_disk_out_on_review_forgets_its_passphrase_and_target() {
    for kept in [false, true] {
        let mut t = disks_t("app-lovelace-leave-out", false);
        t.seen.borrow_mut().review_plan = Some(if kept { |_, p| p } else { |n, p| if n == 0 { p } else { p.replace(&LOVELACE_KEYS.replace(r#""given": false"#, r#""given": true"#), "[]") } });
        let pass = b"two words".to_vec();
        let mut ui = Shots::new(script(&[
            &to_disks(),
            &[Reply::No],
            &[Pick(0), Pick(0), Pick(0), P],
            &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
            &[Serials(vec!["F3A9C1".into(), "XK7HPL".into()]), B(20), Reply::Yes],
            // (Planned twice where a passphrase went.)
            if kept { &[P] } else { &[P, P] },
            &[Serials(vec!["F3A9C1".into()]), P, Reply::Quit],
        ]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        assert_eq!(t.app.leave_out, ["sdb"]);
        assert!(ui.flat("Ready to restore", 0).contains(s::CHANGE_PASSPHRASE));
        assert_eq!(ui.flat("Ready to restore", 1).contains(s::CHANGE_PASSPHRASE), kept);
        assert_eq!(t.app.keys.len(), usize::from(kept));
        assert_eq!(only_run(&t).key_files.is_empty(), !kept);
        // sdb was the source's own disk there.
        let mut st = t.app.status.clone().unwrap();
        assert!(st.ours.is_empty(), "{:?}", st.ours);
        let seen = t.app.seen.clone().unwrap();
        assert!(seen.holds(&st, super::restore::Wipe::Due));
        st.ours.push("sdb".into());
        assert!(!seen.holds(&st, super::restore::Wipe::Due));
    }
}

/// The same where Review's plan has a problem, and so names no keys: that says
/// nothing of the passphrase, which stays.
#[test]
fn a_problem_on_review_forgets_no_passphrase_with_a_disk_left_out() {
    let mut t = disks_t("app-lovelace-leave-out", false);
    t.seen.borrow_mut().review_plan = Some(|_, p| {
        let given = LOVELACE_KEYS.replace(r#""given": false"#, r#""given": true"#);
        let mut p = crate::json::parse(&p.replace(&given, "[]")).unwrap();
        p.put("problems", crate::json::parse(r#"[{"code": "no_such_disk", "text": "there is no disk nvme0n1 here", "dev": "nvme0n1"}]"#).unwrap());
        p.compact()
    });
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Reply::Yes, P, Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P],
        &[Secrets(vec![pass.clone(), pass.clone()]), P, P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(t.app.leave_out, ["sdb"]);
    assert_eq!(t.app.keys.len(), 1, "{:?}", ui.titles());
}

/// A disk left out, its row chosen on Disks: asked again; No takes it back
/// in (planned again without the flag), and Disks doesn't ask on its own
/// again.
#[test]
fn a_disk_left_out_is_taken_back_from_its_row() {
    let mut t = disks_t("app-lovelace-leave-out", false);
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Yes, P, Pick(1), Reply::No, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles().iter().filter(|x| *x == "Leave a disk out?").count(), 2, "{:?}", ui.titles());
    assert!(t.app.leave_out.is_empty());
    let lines = holt_lines(&t);
    assert!(lines[1].0.ends_with(" --leave-out-disk sdb") && !lines.last().unwrap().0.contains("--leave-out-disk"), "{lines:#?}");
    assert!(ui.flat("Where each disk goes", 1).contains("-> the same disk, found by its serial WD-WCC4M5XK7HPL"));
}

/// The scenario's disk to leave out as bko-holt refuses one of which the
/// backup has a raw volume's image: IMAGES.
fn left_out_images(p: &mut Value, images: &[&str]) {
    let on = |n: &&str| crate::json::parse(&format!(r#"{{"name":"{n}","disks":["sdb"]}}"#)).unwrap();
    let (image, that) = if images.len() == 1 { ("image of the raw volume", "that image") } else { ("images of the raw volumes", "those images") };
    p.put("text", format!("Ubuntu Core: the dump has sdb (WDC WD20EFRX-68EUZN0, 1.8 TiB) too, of which the backup has only the {image} {}: its files aren't in the backup (the gadget's four partitions only), so a restore would erase its target and write nothing back but {that}, and the ext4 \"share\" on nas/share, which was mounted at /srv, would come back EMPTY; to leave the disk out (no target, nothing erased or written there, so not {that} either), give load --leave-out-disk sdb", images.join(", ")));
    p.put("images", Value::Arr(images.iter().map(on).collect()));
}

/// Of a disk to leave out the backup may have the image of a raw volume
/// (`disk_not_in_backup`'s `images`): the question, the help and Review say so,
/// and that it isn't written either and stays in the backup; the same when
/// the disk's row asks again, though no plan names it then.  An empty list is
/// said as before.
#[test]
fn a_disk_to_leave_out_says_which_images_stay_in_the_backup() {
    let title = "Leave a disk out?";
    let run = |problem: fn(&mut Value)| {
        let mut t = disks_t("app-lovelace-leave-out", false);
        t.seen.borrow_mut().problem = Some(problem);
        let pass = b"two words".to_vec();
        let both = || Serials(vec!["F3A9C1".into(), "XK7HPL".into()]);
        let mut ui = Shots::new(script(&[
            &to_disks(),
            // No; Review's problem offers it again: yes.
            &[Reply::No],
            &[Pick(0), Pick(0), Pick(0), P],
            &[B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
            &[both(), B(20), Reply::Yes],
            &[P, Serials(vec!["F3A9C1".into()]), P, Reply::Quit],
        ]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        assert_eq!(t.app.leave_out, ["sdb"]);
        ui
    };
    let ui = run(|p| left_out_images(p, &["nas/blob"]));
    let q = one_spaced(&ui.flat(title, 0));
    for says in [
        "Of Old disk 2 (WDC WD20EFRX-68EUZN0, 2.00 TB, /srv) it has only the image of the volume nas/blob, and none of its files, so restoring that disk would erase the disk it goes to and write nothing back but that image.",
        "nothing is erased or written for it, so not that image either, which stays in the backup.",
        "The restored system comes back without its files.",
        "Leave it out of the restore?",
        "Enter: No | Esc: no",
    ] {
        assert!(q.contains(says), "{says:?}: {q}");
    }
    assert!(!q.contains("holds none of them") && !q.contains("more"), "{q}");
    // The same words from Review's problem.
    assert_eq!(q.split("Leave it out").next().unwrap().replace("Disks", ""), one_spaced(&ui.flat(title, 1)).split("Leave it out").next().unwrap().replace("Review", ""));
    let help = one_spaced(&ui.flat("Problem: the plan has a problem", 0));
    assert!(help.contains("leave it out: nothing is erased or written for it. What the backup has an image of isn't written either, and stays in the backup."), "{help}");
    let review = one_spaced(&ui.flat("Ready to restore", 1));
    assert!(review.contains("Old disk 2 (WDC WD20EFRX-68EUZN0) is left out: its files aren't in the backup, and the image of the volume nas/blob isn't written."), "{review}");
    ui.golden(title, 0, "disks-leave-out-image");
    ui.golden("Problem: the plan has a problem", 0, "review-leave-out-image");

    let ui = run(|p| left_out_images(p, &["nas/blob", "nas/more"]));
    let q = one_spaced(&ui.flat(title, 0));
    assert!(q.contains("only the images of the volumes nas/blob and nas/more, and none") && q.contains("so not those images either, which stay in the backup."), "{q}");
    let review = one_spaced(&ui.flat("Ready to restore", 1));
    assert!(review.contains("and the images of the volumes nas/blob and nas/more aren't written."), "{review}");

    // None: the words for a disk with nothing of the backup.
    let ui = run(|p| p.put("images", Value::Arr(Vec::new())));
    let q = ui.flat(title, 0);
    assert!(q.contains("holds none of them") && !q.contains("image"), "{q}");
    assert!(!ui.flat("Ready to restore", 1).contains("image"));

    // Left out, and asked again from its row.
    let mut t = disks_t("app-lovelace-leave-out", false);
    t.seen.borrow_mut().problem = Some(|p| left_out_images(p, &["nas/blob"]));
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Yes, P, Pick(1), Reply::Yes, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let q = ui.flat(title, 1);
    assert!(q.contains("nas/blob") && q.contains("the backup.  The restored system comes back without"), "{q}");
    t.app.forget_disks();
    assert!(t.app.leave_out_images.is_empty());
}

#[test]
fn review_blocks_a_disk_it_cant_show() {
    let mut t = disks_t("app-lovelace-unshown", false);
    let pass = b"two words".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P],
        &[Serials(vec!["XK7HPL".into()]), Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let r = ui.flat("Ready to restore", 0);
    assert!(r.contains("bko-holt's plan writes nvme0n1, which isn't among the disks found here, so it can't be confirmed"), "{r}");
    assert!(ui.flat("Ready to restore", 1).contains("bko-holt's plan writes nvme0n1"), "Restore says why");
    assert!(t.app.reviewed.is_empty(), "never a run");
}

/// A further old disk of `with_own_disks`: its model, serial and mount points.
fn another_own_disk(i: usize) -> (String, String, Vec<String>) {
    match i {
        0 => ("Samsung SSD 980 1TB".into(), "S649NX0T601234K".into(), vec!["/home".into()]),
        1 => ("ST8000VN004-2M2101".into(), "WSD4ABCD".into(), vec!["/data".into()]),
        _ => (format!("ST8000VN{i:03}-2M2101"), format!("WSE{i:05}"), ["photos", "films", "music"].map(|x| format!("/srv/nas/volume-{i}/{x}-of-everyone")).to_vec()),
    }
}

/// Review's plan of app-lovelace with N more old disks, each going back to
/// itself as the WDC does: most of the machine's disks are its own.
fn with_own_disks<const N: usize>(_: usize, doc: String) -> String {
    let mut v = crate::json::parse(&doc).unwrap();
    let pair = v.get_arr("disks").unwrap()[1].clone();
    let there = v.get_arr("candidates").unwrap().iter().find(|c| c.get_str("node") == Some("sdb")).unwrap().clone();
    for i in 0..N {
        let (model, serial, mounts) = another_own_disk(i);
        let node = format!("sdx{i}");
        let (mut pair, mut there) = (pair.clone(), there.clone());
        let old = pair.get_mut("source").unwrap();
        old.put("name", node.as_str());
        old.put("mounts", Value::Arr(mounts.iter().map(|m| Value::from(m.as_str())).collect()));
        there.put("target_of", node.as_str());
        for d in [pair.get_mut("target").unwrap(), &mut there] {
            d.put("node", node.as_str());
            d.put("path", format!("/dev/{node}"));
            d.put("by_id", format!("/dev/disk/by-id/ata-{serial}"));
            d.put("model", model.as_str());
            d.put("serial", serial.as_str());
        }
        v.get_mut("disks").and_then(Value::as_array_mut).unwrap().push(pair);
        v.get_mut("candidates").and_then(Value::as_array_mut).unwrap().push(there);
        v.get_mut("erase").and_then(Value::as_array_mut).unwrap().push(Value::from(format!("/dev/disk/by-id/ata-{serial}")));
    }
    v.compact()
}

/// To Review, and Quit there.
fn to_review_and_quit() -> Vec<Reply> {
    let pass = b"two words".to_vec();
    script(&[
        &to_disks(),
        &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass]), P, P, Reply::Quit],
    ])
}

/// QA of 2026-12-23, number 37: three of the machine's own disks took two
/// lines each, and the changes, the problem line and the disks left alone
/// after them were cut.  One sentence names them all now.
#[test]
fn a_machines_own_disks_share_one_warning_on_review() {
    let mut t = disks_t("app-lovelace", false);
    t.seen.borrow_mut().review_plan = Some(with_own_disks::<2>);
    let mut ui = Shots::new(to_review_and_quit());
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let r = ui.flat("Ready to restore", 0).split_whitespace().collect::<Vec<_>>().join(" ");
    for want in [
        "Anything saved after 22 Nov 2026 on lovelace's own disks is lost: the WDC WD20EFRX-68EUZN0 (/srv), the Samsung SSD 980 1TB (/home) and the ST8000VN004-2M2101 (/data). Changes: The encrypted disks open with the passphrase you typed.",
        "Not touched: the KINGSTON SA400S37480G, this stick. No problems found. No disk is changed before you go on from here. Back is safe.",
    ] {
        assert!(r.contains(want), "{want}: {r}");
    }
    ui.golden("Ready to restore", 0, "review-own-disks");
}

/// app-lovelace's plan with bko-holt's notes: of the two that a restore may run out
/// of room by, the snapshots' first, and another.
fn with_room_notes(_: usize, doc: String) -> String {
    let mut v = crate::json::parse(&doc).unwrap();
    let note = |code: &str, text: &str| crate::json::Obj::new().set("code", code).set("text", text).build();
    let names: Vec<String> = (1..=20).map(|i| format!("timeshift-btrfs/snapshots/2026-11-{i:02}_10-00-01/@home (won't be there: 4 GiB to 5 GiB)")).collect();
    let notes = vec![
        note("snapshots_may_not_fit", &format!("btrfs U: WARNING: not all 20 snapshots may fit: {}.  Restore to a bigger disk to have them all", names.join(", "))),
        note("other", "a note that Review doesn't show"),
        note("live_may_not_fit", "btrfs U: WARNING: the live system may not fit: its files take about 10 GiB"),
    ];
    v.put("notes", Value::Arr(notes));
    v.compact()
}

/// Before anything is erased Review shows, to its end, what bko-holt says of too
/// little room: the live system's first.
#[test]
fn review_shows_the_notes_of_too_little_room() {
    let make = || {
        let t = disks_t("app-lovelace", false);
        t.seen.borrow_mut().review_plan = Some(with_room_notes);
        t
    };
    let mut t = make();
    let mut ui = Shots::new(to_review_and_quit());
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let r = ui.text("Ready to restore", 0);
    assert!(r.contains("WARNING: the live system may not fit") && r.contains("v more below"), "{r}");
    ui.golden("Ready to restore", 0, "review-room");
    self::pipe::room_notes_are_whole(&make);
}

/// app-lovelace's plan with `/` on the WDC, which goes back to itself.
fn own_system_disk(_: usize, doc: String) -> String {
    let mut v = crate::json::parse(&doc).unwrap();
    // The status of the disks comes by here too, and names none.
    if let Some(wdc) = v.get_mut("disks").and_then(Value::as_array_mut).and_then(|d| d.get_mut(1)) {
        wdc.get_mut("source").unwrap().put("mounts", Value::Arr(vec!["/".into()]));
    }
    v.compact()
}

/// A disk is called the system by bko-holt's word for it, also where nothing on
/// it was mounted at `/` (Ubuntu Core, Tiny Hat), and by `/` alone from an older
/// bko-holt.
#[test]
fn a_disk_of_the_systems_backup_is_the_system() {
    let role = |mounts: &[&str], system: Option<bool>| {
        let system = system.map_or(String::new(), |x| format!(r#", "system": {x}"#));
        let doc = format!(r#"{{"schema": 1, "plan_sha256": "{:064}", "disks": [{{"source": {{"name": "sda", "mounts": {mounts:?}{system}}}}}]}}"#, 0);
        let v = crate::json::parse(&doc).unwrap();
        super::disks::role(&plan::read_plan(&v).unwrap().disks[0])
    };
    assert_eq!(role(&["/run/mnt/data", "/writable"], Some(true)), s::ROLE_SYSTEM);
    assert_eq!(role(&["/"], None), s::ROLE_SYSTEM);
    assert_eq!(role(&["/media/photos"], Some(false)), "/media/photos");
    assert_eq!(role(&[], Some(false)), s::ROLE_NOTHING);
}

/// An own disk that held `/` is its machine's "own system disk", on Disks
/// and on Review.
#[test]
fn an_own_disk_with_the_system_is_the_own_system_disk() {
    let mut t = disks_t("app-lovelace", false);
    t.seen.borrow_mut().disks_plan = Some(own_system_disk);
    t.seen.borrow_mut().review_plan = Some(own_system_disk);
    let mut ui = Shots::new(to_review_and_quit());
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    for (title, want) in [
        (s::DISKS_TITLE, "Old disk 2 is lovelace's own system disk. It will be erased and refilled from the 22 Nov 2026 backup: anything saved on it after that is lost."),
        ("Ready to restore", "The WDC WD20EFRX-68EUZN0 is lovelace's own system disk: anything saved on it after 22 Nov 2026 is lost."),
    ] {
        let r = ui.flat(title, 0).split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(r.contains(want), "{want}: {r}");
    }
}

#[test]
fn review_at_its_fullest() {
    // rescue-screens.md's fullest case: three disks, the system disk on
    // the Kingston with a shrink.  Its XFS line isn't there: bko-holt
    // refuses --reformat with --fit-largest, so a shrink and another
    // filesystem can't both be chosen.
    let disk = |node: &str, size: u64, model: &str, serial: &str| plan::Disk { node: node.into(), size_bytes: size, model: Some(model.into()), serial: Some(serial.into()), ..plan::Disk::default() };
    let disks = [
        disk("sda", 480_103_981_056, "KINGSTON SA400S37480G", "50026B7782A1F3C4"),
        disk("nvme0n1", 1_000_204_886_016, "CT1000P3PSSD8", "2318E6F3A9C1"),
        disk("sdb", 2_000_398_934_016, "WDC WD20EFRX-68EUZN0", "WD-WCC4M5XK7HPL"),
    ];
    let rows: Vec<crate::ui::SerialRow> = disks.iter().enumerate().map(|(i, c)| super::review::serial_row(i + 1, s::WORD_ERASED, c).0).collect();
    let text = format!("{}\n\n{}", s::review_head("lovelace", Some("Debian 13"), None, "22 Nov 2026 02:00 CET", Some("61.2 GB"), false), s::REVIEW_ERASE);
    let after = [
        format!("{:<10}{}", s::CHANGES, s::shrinks("/", "4.3", "465 GB", "445 GB", false)),
        format!("{:<10}{}", "", s::CHANGE_PASSPHRASE),
        s::own_disk_review("WDC WD20EFRX-68EUZN0", "lovelace", "/srv", "22 Nov 2026"),
        format!("{}  {}", s::not_touched(s::THIS_STICK), s::NO_PROBLEMS),
        s::NOTHING_CHANGED.to_string(),
    ];
    let mut r = crate::ui::Review {
        chrome: Chrome::ours(s::SCR_REVIEW, s::REVIEW_TITLE),
        text: Clean::text(&text, cap::PROBLEM),
        rows,
        after: Clean::text(&after.join("\n"), cap::PROBLEM),
        blocked: None,
        notice: None,
        plain: Clean::default(),
        buttons: vec![Button::new(s::BTN_RESTORE, None, crate::ui::Act::Ok), Button::other(s::BTN_COMMANDS, Some('c'), 40), Button::back()],
    };
    r.chrome.keys = Some(Clean::ours(s::REVIEW_KEYS));
    let mut ui = Shots::new(Vec::new());
    ui.shot("fullest", Dialog::review(&r, &[]));
    let screen = ui.text("fullest", 0);
    for want in ["50026B7782A1F3C4 [      ]", "2318E6F3A9C1     [      ]", "WD-WCC4M5XK7HPL  [      ]", "shrinks by 4.3 %", "No disk is changed before you go on from here."] {
        assert!(screen.contains(want), "{want}: {screen}");
    }
    ui.golden("fullest", 0, "review-fullest");
    // The backup's mark in the heading takes no row more.
    let marked = s::review_head("lovelace", Some("Debian 13"), Some(s::INCOMPLETE), "22 Nov 2026 02:00 CET", Some("61.2 GB"), false);
    r.text = Clean::text(&format!("{marked}\n\n{}", s::REVIEW_ERASE), cap::PROBLEM);
    ui.shot("marked", Dialog::review(&r, &[]));
    let with = ui.text("marked", 0);
    assert!(with.contains("from the INCOMPLETE backup of"), "{with}");
    assert_eq!(with.lines().skip(5).collect::<Vec<_>>(), screen.lines().skip(5).collect::<Vec<_>>(), "{with}");
}

// ---- RT12 part 2: Restore, Done, Failure ----

use super::restore::{B_CANCEL, B_COMMANDS as B_SHOW, B_FIX as R_FIX, B_HELP, B_LEAVE, B_MISSING, B_RAW as B_RAW_OUT, B_RESTART, B_STOP, B_TO_DO, B_TRY as R_TRY, LogAt};

/// app-rec-*: to Review, its serials typed: up to the Restore's first
/// tick.
fn to_restore(pass: &[u8]) -> Vec<Reply> {
    script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![pass.to_vec(), pass.to_vec()]), P, P],
        &[Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()])],
    ])
}

fn restore_t(scenario: &str, dry_run: bool) -> T {
    // Every call answered in turn, as fake-bko-holt's FAKE_BKO_HOLT_STATE.
    let s = scenario.to_string();
    let version = dry_run.then(|| String::from_utf8(fixture("scenarios/app-dry/01-version/stdout")).unwrap());
    t_with("stick-three", "lovelace", LINUX, dry_run, move |f| {
        f.disks = s;
        f.version = version;
        f.in_turn = true;
    })
}

#[test]
fn a_restore_runs_to_done_and_saves_its_log() {
    let mut t = restore_t("app-rec-restore", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let sha = "d96eb1cb050075fea9a149802f66715587293889b6fbaa05015e53c0edfd54b1";
    let seen = t.seen.borrow();
    // One run: Review's arguments, --through close, the plan's hash,
    // --commit, detached; no BKO_HOLT_NO_COMMIT.
    assert_eq!(seen.started.len(), 1, "{:#?}", seen.started);
    let (line, env, how) = &seen.started[0];
    assert!(line.contains(" --through close ") && line.contains(&format!("--expect-plan {sha}")) && line.ends_with(" --commit"), "{line}");
    assert!(line.matches(" --erase ").count() == 2 && *how == sys::How::Detached && env.is_empty(), "{line} {env:?}");
    let done = ui.text("lovelace is restored", 0);
    assert!(done.contains("[x] Make partitions           [x] Set up RAID and encryption"), "{done}");
    assert!(done.contains("[x] Finish") && done.contains("< Restart >") && done.contains("< Power off >"), "{done}");
    let flat = ui.flat("lovelace is restored", 0);
    assert!(flat.contains("At the next start, type the passphrase you chose for the disks."), "{flat}");
    assert!(flat.contains("The log is on the stick, in lovelace's folder.") && flat.contains("Remove the stick, then press Enter to restart into lovelace."), "{flat}");
    // The log: gzipped, on the stick's partition, mounted read-write for
    // it, in the machine's folder.
    let log = t.base.0.join("stick/backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/restore-logs/20261123T142630Z.log.gz");
    assert_eq!(fs::read(&log).unwrap(), format!("gzip:{FAKE_LOG}").into_bytes());
    assert!(seen.ran.iter().any(|(l, _, _)| l.starts_with("/fake/bin/mount -t vfat -o rw,nosuid,nodev,noexec /dev/sdc3 ")), "the partition mounted read-write for the log");
    assert_eq!(seen.offs, ["reboot"]);
    drop(seen);
    ui.golden("lovelace is restored", 0, "done");
    // Its files are its own again: run.json gone, the session wiped with it.
    assert!(!t.base.0.join("run.json").exists());
    let dir = t.app.session.dir.clone();
    drop(t.app);
    assert!(!dir.exists(), "the session's files wiped once the load is gone");
}

/// Open question 50: a bko-holt without `ssh_key` still restores from a
/// REST server, to Done: Repository lets the address through, and no
/// command line carries --ssh-key.
#[test]
fn a_bko_holt_without_ssh_key_restores_from_a_rest_server_to_done() {
    let stick = String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap();
    assert!(stick.contains("sftp://nas.local/backotter/lovelace"));
    let stick = stick.replacen("sftp://nas.local/backotter/lovelace", "rest:http://10.0.0.5:8000/lovelace", 1);
    let version = api_with(&["ssh_key"], &[], false);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, move |f| {
        f.disks = "app-rec-restore".into();
        f.stick = Some(stick);
        f.version = Some(version);
        f.in_turn = true;
    });
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    assert!(!t.app.holt_ssh_key, "the api read lists no ssh_key");
    let seen = t.seen.borrow();
    assert_eq!(seen.started.len(), 1, "{:#?}", seen.started);
    assert!(seen.started[0].0.contains(" --repo rest:http://10.0.0.5:8000/lovelace ") && seen.started[0].0.ends_with(" --commit"), "{}", seen.started[0].0);
    assert!(seen.ran.iter().map(|(l, _, _)| l).chain(seen.started.iter().map(|(l, _, _)| l)).all(|l| !l.contains("--ssh-key")), "no --ssh-key anywhere");
    assert!(ui.titles().iter().any(|x| x == "lovelace is restored"), "{:?}", ui.titles());
}

#[test]
fn run_from_ram_with_the_stick_pulled_keeps_the_log_pending() {
    // docs/design/rescue-ram.md, R5c: bko-holt stick read the copy made at
    // boot (config_from ram_copy, no partition to write to): the log goes
    // nowhere near a mount, and waits under the pending directory, at its
    // path on the partition.
    let doc = String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap();
    let doc = doc
        .replacen(r#""boot_disk":{"node":"sdc","found_by":"cdrom_mount"}"#, r#""boot_disk":null"#, 1)
        .replacen(r#""dev":"/dev/sdc3"}"#, r#""dev":null},"config_from":"ram_copy""#, 1);
    assert!(doc.contains(r#""config_from":"ram_copy""#) && doc.contains(r#""dev":null"#), "{doc}");
    let mut t = t_with("stick-three", "lovelace", LINUX, false, move |f| {
        f.disks = "app-rec-restore".into();
        f.in_turn = true;
        f.stick = Some(doc);
    });
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    assert!(t.app.stick.as_ref().is_some_and(|st| st.from_ram_copy));
    let rel = "backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/restore-logs/20261123T142630Z.log.gz";
    let pending = t.base.0.join("pending").join(rel);
    assert_eq!(fs::read(&pending).unwrap(), format!("gzip:{FAKE_LOG}").into_bytes());
    assert!(!t.base.0.join("stick").exists());
    let seen = t.seen.borrow();
    assert!(!seen.ran.iter().any(|(l, _, _)| l.contains("/fake/bin/mount ")), "nothing mounted: {:#?}", seen.ran);
    drop(seen);
    let flat = ui.flat("lovelace is restored", 0);
    assert!(flat.contains("The log couldn't be saved on the stick (the stick this system was started from isn't plugged in (it runs from RAM); a copy for it waits in "), "{flat}");
    // The path, wrapped where the screen wraps it.
    assert!(flat.contains("/pending/backotter/machines/") && flat.contains("restore-logs/20261123T142630Z.log.gz).  It is at"), "{flat}");
}

#[test]
fn the_stick_pulled_after_bko_rescue_read_it_keeps_the_log_pending() {
    // bko-rescue starts at boot, the stick in: its document is the
    // stick's (config_from stick, dev /dev/sdc3).  Run from RAM, the stick
    // is pulled before the restore ends: its partition is gone, and the
    // copy made at boot is there, so the log waits under the pending
    // directory, and nothing is mounted (rescue-ram.md, R5c).
    let mut t = restore_t("app-rec-restore", false);
    t.seen.borrow_mut().exists.push(PathBuf::from(super::sys::RAM_COPY_SOURCE));
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    assert!(t.app.stick.as_ref().is_some_and(|st| !st.from_ram_copy && st.dev.as_deref() == Some("/dev/sdc3")));
    let rel = "backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/restore-logs/20261123T142630Z.log.gz";
    assert_eq!(fs::read(t.base.0.join("pending").join(rel)).unwrap(), format!("gzip:{FAKE_LOG}").into_bytes());
    let seen = t.seen.borrow();
    assert!(!seen.ran.iter().any(|(l, _, _)| l.contains("/fake/bin/mount ")), "nothing mounted: {:#?}", seen.ran);
    drop(seen);
    assert!(ui.flat("lovelace is restored", 0).contains("isn't plugged in (it runs from RAM); a copy for it waits in "));
    // The stick still in: saved on it, as before, even with the copy there.
    let mut t = restore_t("app-rec-restore", false);
    t.seen.borrow_mut().exists.extend([PathBuf::from(super::sys::RAM_COPY_SOURCE), PathBuf::from("/dev/sdc3")]);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART), B(super::restore::B_ANYWAY)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    assert!(!t.base.0.join("pending").exists());
    assert!(t.seen.borrow().ran.iter().any(|(l, _, _)| l.contains("/fake/bin/mount ")));
}

/// RT14 (Haiku): bko-holt stops after partitioning for a restart (its
/// `restart_needed`, exit 6).  No Failure: Restart to go on, partitioning
/// ticked and the rest waiting, what to do (the stick left in, Go on after
/// it), and Restart, Shell and Power off; Restart restarts at once, the
/// stick in and nothing asked about it, the session's secrets wiped first.
#[test]
fn a_restart_after_partitioning_offers_restart_and_go_on() {
    let mut t = restore_t("app-rec-restart", false);
    t.seen.borrow_mut().exists.push(PathBuf::from("/dev/sdc3"));
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let titles = ui.titles();
    assert!(titles.iter().any(|x| x == "Restart to go on"), "{titles:?}");
    assert!(!titles.iter().any(|x| x.contains("stopped") || x == "The stick is still in" || x.contains("is restored")), "{titles:?}");
    let text = ui.text("Restart to go on", 0);
    assert!(text.contains("[x] Make partitions") && text.contains("[ ] Make filesystems"), "{text}");
    assert!(text.contains("< Restart >") && text.contains("< Power off >"), "{text}");
    let flat = ui.flat("Restart to go on", 0);
    assert!(flat.contains("Haiku sees new partitions only after a restart") && flat.contains("nothing has failed"), "{flat}");
    // (The stage bko-holt's restart_needed names as next, assemble here,
    // in its plain words: no fixed Make filesystems.)
    assert!(flat.contains("Leave the stick in and press Restart.") && flat.contains("it offers Go on, which carries on from Set up RAID and encryption."), "{flat}");
    let seen = t.seen.borrow();
    assert_eq!(seen.started.len(), 1, "{:#?}", seen.started);
    assert!(seen.started[0].0.contains(" --through close ") && seen.started[0].0.ends_with(" --commit"), "{}", seen.started[0].0);
    assert_eq!(seen.offs, ["reboot"], "at once: no stick question");
    drop(seen);
    assert!(t.app.secrets_wiped && t.app.password.is_none() && t.app.keys.is_empty());
    assert!(!t.base.0.join("run.json").exists(), "the run is over");
}

#[test]
fn restart_with_the_stick_in_asks_first() {
    let mut t = restore_t("app-rec-restore", false);
    t.seen.borrow_mut().exists.push(PathBuf::from("/dev/sdc3"));
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART), Back, B(B_RESTART), B(super::restore::B_ANYWAY)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    assert!(ui.flat("The stick is still in", 0).contains("Remove the stick first, or the computer may start from it again."));
    assert_eq!(t.seen.borrow().offs, ["reboot"], "once, after Restart anyway");
}

#[test]
fn a_dry_run_runs_every_command_as_would_and_writes_nothing() {
    let mut t = restore_t("app-rec-dry", true);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_SHOW), P, B(B_LEAVE)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let seen = t.seen.borrow();
    let (line, env, how) = &seen.started[0];
    assert!(!line.contains("--commit") && line.contains(" --through close ") && line.matches(" --erase ").count() == 2, "lock 1, and J6's --erase: {line}");
    assert!(env.contains(&("BKO_HOLT_NO_COMMIT".to_string(), "1".to_string())) && *how == sys::How::Child, "lock 2, a direct child");
    let done = ui.flat("The dry run of lovelace is done", 0);
    assert!(done.contains("Nothing was written: 92 commands would have run, and none did."), "{done}");
    // The archiver ran read-only (open question 5): its figures.
    assert!(done.contains("Read from the backup, it would restore 31,904 files, 710 MB."), "{done}");
    let screen = ui.text("The dry run of lovelace is done", 0);
    assert!(screen.contains("DRY RUN: nothing will be written") && screen.contains("[~] Make it bootable") && screen.contains("[~] Finish"), "boot and close too (J11): {screen}");
    assert!(!screen.contains("Restart") && !screen.contains("Power off"), "{screen}");
    let cmds = ui.text("The commands that would run", 0);
    assert!(cmds.contains("partition 1/25: "), "{cmds}");
    assert!(cmds.contains("partition 4/25: the new partitions' old content"), "a step without a command says what it does: {cmds}");
    // Nothing went to the stick: no read-write mount, no log.
    assert!(!seen.ran.iter().any(|(l, _, _)| l.contains(" -o rw,")), "{:#?}", seen.ran);
    assert!(!t.base.0.join("stick").exists() && !t.base.0.join("restore-logs").exists());
    drop(seen);
    ui.golden("The dry run of lovelace is done", 0, "dry-done");
}

/// A stick's bko-holt before open question 5: its dry run gives no
/// figures, and Done says nothing of them.
#[test]
fn an_older_dry_run_says_no_figures() {
    let mut t = restore_t("app-rec-dry-older", true);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_SHOW), P, B(B_LEAVE)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let done = ui.flat("The dry run of lovelace is done", 0);
    assert!(done.contains("Nothing was written: 92 commands would have run, and none did.  Your disks are as they were. Show the commands"), "{done}");
    assert!(!done.contains("would restore"), "{done}");
}

#[test]
fn a_dry_run_that_commits_is_stopped_at_once() {
    let mut t = restore_t("app-rec-notdry", true);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let f = ui.flat("Problem: the restore stopped at \"Make partitions\"", 0);
    assert!(f.contains("bko-holt didn't run what was asked for"), "{f}");
    assert!(!ui.titles().iter().any(|x| x.contains("is done")), "never Done");
}

#[test]
fn a_failed_boot_has_its_help_raw_output_and_try_again() {
    let mut t = restore_t("app-rec-fail", false);
    let mut ui = Shots::new(script(&[
        &to_restore(b"for md1"),
        // Failure, Help, Raw output, back twice, then Try again: status,
        // a plan, boot and close alone, Done.
        &[P, B(B_HELP), B(B_RAW_OUT), P, Back, B(R_TRY), P, P, P, P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let title = "Problem: the restore stopped at \"Make it bootable\"";
    let f = ui.text(title, 0);
    assert!(f.contains("[x] Copy your files back      [!] Make it bootable"), "{f}");
    let flat = ui.flat(title, 0);
    assert!(flat.contains("grub-install failed (exit status 1): grub-install: error: efibootmgr failed to register the boot entry: No such file or directory."), "{flat}");
    assert!(flat.contains("Your backup is safe") && flat.contains("restore-logs/20261123T142630Z.log.gz"), "{flat}");
    assert!(f.contains("< Help >") && f.contains("< Try again >") && f.contains("< Power off >"), "{f}");
    let help = ui.flat("Problem: the boot loader couldn't be installed", 0);
    assert!(help.contains("this computer refused the new entry") && help.contains("< Install without an entry >"), "{help}");
    let raw = ui.text("What the command said", 0);
    assert!(raw.contains("Command: chroot /mnt/bko-target grub-install") && raw.contains("Ended with: exit status 1"), "{raw}");
    assert!(ui.titles().iter().any(|x| x == "lovelace is restored"), "{:?}", ui.titles());
    let seen = t.seen.borrow();
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert_eq!(runs.len(), 3, "{runs:#?}");
    assert!(runs[1].contains(" --only boot ") && runs[2].contains(" --only close ") && !runs[1].contains("--erase"), "{runs:#?}");
    // Every run names the disks confirmed on Review --only-disk (Try
    // again's status and plan too: the fixtures' argv).
    assert!(runs.iter().all(|r| r.matches(" --only-disk ").count() == 2), "{runs:#?}");
    assert!(seen.loads.ends_with(&["30-status".to_string(), "13-plan".into(), "31-boot".into(), "32-close".into()]), "{:?}", seen.loads);
    drop(seen);
    ui.golden(title, 0, "failure");
    ui.golden("Problem: the boot loader couldn't be installed", 0, "help-boot");
}

/// The session's secret files (open question 25's wipe).
fn secrets_left(t: &T) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(&t.app.session.dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| sys::is_secret_name(n)).collect();
    v.sort();
    v
}

#[test]
fn the_secrets_go_at_keys_done_and_try_again_passes_none() {
    // holt-json.md's open question 25 (approved 2026-12-10 by the user):
    // the boot stage's keys_done wipes the password and the passphrase
    // files; Try again's status, plan and runs pass none of them, nor
    // --repo or --snapshot, and ask for nothing (bko-holt skips the key
    // steps that ran).
    let mut t = restore_t("app-rec-wiped", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(t.app.secrets_wiped && t.app.password.is_none() && t.app.keys.is_empty());
    assert_eq!(secrets_left(&t), Vec::<String>::new());
    // Review's passphrase screen only: nothing asked again.
    assert_eq!(ui.titles().iter().filter(|x| x.starts_with("Passphrase")).count(), 1, "{:?}", ui.titles());
    assert!(ui.titles().iter().any(|x| x == "lovelace is restored"), "{:?}", ui.titles());
    let seen = t.seen.borrow();
    assert!(seen.loads.ends_with(&["30-status".to_string(), "31-plan".into(), "32-boot".into(), "33-close".into()]), "{:?}", seen.loads);
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert_eq!(runs.len(), 3, "{runs:#?}");
    assert!(runs[0].contains(" --password-file ") && runs[0].contains(" --key-file md1_crypt="), "{runs:#?}");
    // The run hands bko-holt's boot stage every secret file to wipe with
    // its own keys (--wipe-secret): gone before the chroot, whatever this
    // session is doing then.
    let dir = t.app.session.dir.display().to_string();
    assert!(runs[0].ends_with(&format!(" --wipe-secret {dir}/k0 --wipe-secret {dir}/password --commit")), "{runs:#?}");
    for r in &runs[1..] {
        for w in [" --repo ", " --password-file ", " --key-file ", " --snapshot ", " --wipe-secret "] {
            assert!(!r.contains(w), "{w}: {r}");
        }
    }
}

#[test]
fn audit_p1_try_again_after_the_tree_was_unmounted_mounts_and_boots_without_the_copy() {
    // Audit review P-1: the boot stage failed after its key steps (the
    // secrets wiped), then the tree was unmounted from the shell.
    // bko-holt's status gives next mount and Go on's mount, boot, close:
    // the copy is complete.  Try again ran mount, restore, boot, close
    // from next (the whole copy again), and after the wipe refused it;
    // now it runs status's three, with no secret, to Done.
    let mut t = restore_t("app-rec-unmounted", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(t.app.secrets_wiped, "the wipe came");
    assert!(ui.titles().iter().any(|x| x == "lovelace is restored"), "{:?}", ui.titles());
    let seen = t.seen.borrow();
    assert!(seen.loads.ends_with(&["30-status".to_string(), "31-plan".into(), "32-mount".into(), "33-boot".into(), "34-close".into()]), "{:?}", seen.loads);
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert_eq!(runs.len(), 4, "{runs:#?}");
    assert!(runs[1].contains(" --only mount ") && runs[2].contains(" --only boot ") && runs[3].contains(" --only close "), "{runs:#?}");
    assert!(!runs.iter().any(|r| r.contains(" --only restore ")), "{runs:#?}");
    for r in &runs[1..] {
        for w in [" --repo ", " --password-file ", " --key-file ", " --snapshot ", " --erase "] {
            assert!(!r.contains(w), "{w}: {r}");
        }
    }
}

#[test]
fn audit_p1_try_again_after_the_wipe_never_opens() {
    // P-1's neighbour: the tree closed after the wipe, so Go on opens
    // first, which needs md1_crypt's passphrase, wiped.  Try again says
    // so and runs nothing, as before.
    let mut t = restore_t("app-rec-closed-wiped", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(R_TRY), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let m = ui.flat("Nothing to try again", 0);
    assert!(m.contains("open, mount, boot, close") && m.contains("were wiped"), "{m}");
    let seen = t.seen.borrow();
    assert_eq!(seen.started.len(), 1, "nothing more started: {:#?}", seen.started);
    assert!(seen.loads.ends_with(&["30-status".to_string()]), "{:?}", seen.loads);
}

#[test]
fn the_secrets_gone_disks_moved_goes_back_to_the_password() {
    // After the wipe, Try again's plan writes a disk not confirmed: the
    // help's Disks leads to the repository's password, as Review's fixes
    // do then (a new Review needs it), never to Disks with none.
    let mut t = restore_t("app-rec-wiped-moved", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, B(B_FIX), Reply::Quit]]));
    let _ = t.app.run(&mut ui);
    let titles = ui.titles();
    let at = titles.iter().position(|x| x == "Problem: the disks changed").unwrap_or_else(|| panic!("{titles:?}"));
    assert!(t.app.secrets_wiped && t.app.restore.is_none() && t.app.resume.is_none(), "{titles:?}");
    assert_eq!(titles[at + 1..], ["The backup password".to_string()], "{titles:?}");
    let seen = t.seen.borrow();
    assert_eq!(seen.started.len(), 1, "nothing more started: {:#?}", seen.started);
    assert!(seen.loads.ends_with(&["30-status".to_string(), "31-plan".into()]), "{:?}", seen.loads);
}

#[test]
fn the_secrets_gone_install_without_an_entry_passes_none() {
    let mut t = restore_t("app-rec-wiped", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_HELP), B(R_FIX), Reply::Yes, P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(secrets_left(&t), Vec::<String>::new());
    assert!(ui.titles().iter().any(|x| x == "lovelace is restored"), "{:?}", ui.titles());
    let seen = t.seen.borrow();
    assert!(seen.loads.ends_with(&["34-plan".to_string(), "35-boot".into(), "36-close".into()]), "{:?}", seen.loads);
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert!(runs[1].contains(" --only boot ") && runs[1].contains(" --removable --no-nvram ") && !runs[1].contains(" --password-file ") && !runs[1].contains(" --key-file "), "{runs:#?}");
}

#[test]
fn after_the_wipe_a_plan_that_needs_a_key_asks_for_it_once() {
    // bko-holt's keys.done gone (its boot stage would run the key steps
    // again): Try again's plan asks for md1_crypt's passphrase; only that
    // one is asked for, typed once, then the runs pass it, and the next
    // keys_done wipes it again.
    let mut t = restore_t("app-rec-wiped-keys", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, Secrets(vec![b"for md1".to_vec()]), P, P, P, P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let titles = ui.titles();
    assert!(titles.iter().any(|x| x == "lovelace is restored"), "{titles:?}");
    let asked = ui.flat("Passphrase 1 of 1", 1);
    assert!(asked.contains(s::PASS_AFTER_WIPE) && asked.contains(s::LABEL_PASSPHRASE) && !asked.contains(s::LABEL_AGAIN), "{asked}");
    let seen = t.seen.borrow();
    // Boot's keys_done wiped it again: close's run comes from a new plan
    // with no key (RT14 haiku6 rt17e: bko-holt refused a run naming a
    // wiped file, "isn't there").
    assert!(seen.loads.ends_with(&["32-status".to_string(), "33-plan".into(), "33-plan".into(), "34-boot".into(), "35-plan".into(), "36-close".into()]), "{:?}", seen.loads);
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert!(runs[1].contains(" --only boot ") && runs[1].contains(" --key-file md1_crypt=") && !runs[1].contains(" --password-file "), "{runs:#?}");
    assert_eq!(runs.len(), 3, "{runs:#?}");
    for w in [" --repo ", " --password-file ", " --key-file ", " --snapshot ", " --wipe-secret "] {
        assert!(runs[2].contains(" --only close ") && !runs[2].contains(w), "{w}: {runs:#?}");
    }
    // The passphrase typed again goes with the next boot stage's keys.
    assert_eq!(runs[1].matches(" --wipe-secret ").count(), 1, "{runs:#?}");
    assert!(!runs[1].contains("/password "), "{runs:#?}");
    drop(seen);
    assert_eq!(secrets_left(&t), Vec::<String>::new());
    assert!(t.app.keys.is_empty() && t.app.key_retry.is_none());
}

/// The restore whose close needs a new plan after the boot stage's wipe
/// (`after_the_wipe_a_plan_that_needs_a_key_asks_for_it_once`), and that plan
/// (the seventh load with --only-disk that isn't a run) is as PLAN makes it; then MORE.
fn close_needs_a_plan(plan: fn(usize, String) -> String, more: &[Reply]) -> (T, Shots) {
    let mut t = restore_t("app-rec-wiped-keys", false);
    t.seen.borrow_mut().review_plan = Some(plan);
    let to_close = [P, B(R_TRY), P, P, Secrets(vec![b"for md1".to_vec()]), P, P, P, P, P];
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &to_close, more]));
    let end = t.app.run(&mut ui);
    assert_eq!(end, Exit::Quit, "{:#?}", ui.titles());
    ui.done();
    (t, ui)
}

const STOPPED_AT_CLOSE: &str = "Problem: the restore stopped at \"Finish\"";

#[test]
fn a_plan_that_keeps_failing_after_the_wipe_ends_in_failure() {
    // Issue 51 of the code review of 2026-12-31: the plan for the runs left
    // after the wipe failed each time, and Back only made it again, for ever.
    // Now Back is Failure, and its Try again and the problem's work.
    let plan = |n, d| if n >= 6 { "{}".to_string() } else { d };
    let (t, ui) = close_needs_a_plan(plan, &[B(B_TRY), P, Back, B(R_TRY), P, Back, Reply::Quit]);
    let titles = ui.titles();
    assert!(titles.ends_with(&[STOPPED_AT_CLOSE.to_string()]), "{titles:#?}");
    assert_eq!(titles.iter().filter(|x| *x == STOPPED_AT_CLOSE).count(), 2, "{titles:#?}");
    let f = ui.flat(STOPPED_AT_CLOSE, 0);
    assert!(f.contains(s::NO_REST) && f.contains("< Try again >") && f.contains("< Power off >"), "{f}");
    assert!(!titles.iter().any(|x| x == "lovelace is restored"), "{titles:#?}");
    assert_eq!(t.seen.borrow().started.len(), 2, "close never ran");
}

#[test]
fn a_plan_that_works_the_second_time_after_the_wipe_goes_on() {
    let plan = |n, d| if n == 6 { "{}".to_string() } else { d };
    let (_, ui) = close_needs_a_plan(plan, &[B(B_TRY), P, P, Reply::Quit]);
    assert!(ui.titles().ends_with(&["lovelace is restored".to_string()]), "{:#?}", ui.titles());
}

#[test]
fn other_disks_after_the_wipe_end_in_failure() {
    // The same loop, where the plan writes a disk not confirmed.
    let plan = |n, d| if n >= 6 { String::from_utf8(fixture("scenarios/app-rec-wiped-moved/31-plan/stdout")).unwrap() } else { d };
    let (_, ui) = close_needs_a_plan(plan, &[Back, Reply::Quit]);
    assert!(ui.titles().ends_with(&["Problem: the disks changed".to_string(), STOPPED_AT_CLOSE.to_string()]), "{:#?}", ui.titles());
}

#[test]
fn a_passphrase_not_typed_after_the_wipe_ends_in_failure() {
    // And where the plan asks for a passphrase, and Back leaves its screen.
    let plan = |n, d| if n >= 6 { String::from_utf8(fixture("scenarios/app-rec-wiped-keys/31-plan/stdout")).unwrap() } else { d };
    let (_, ui) = close_needs_a_plan(plan, &[Back, Reply::Quit]);
    assert!(ui.titles().ends_with(&["Passphrase 1 of 1".to_string(), "Passphrase 1 of 1".to_string(), STOPPED_AT_CLOSE.to_string()]), "{:#?}", ui.titles());
}

/// Restore logs already in lovelace's folder on the stick, as FILES.
fn logs_on_stick(t: &T, files: &[String]) {
    let mnt = t.app.session.path("mnt");
    fs::DirBuilder::new().mode(0o700).create(&mnt).unwrap();
    let d = mnt.join("backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/restore-logs");
    fs::create_dir_all(&d).unwrap();
    for f in files {
        fs::write(d.join(f), b"an older log\n").unwrap();
    }
}

#[test]
fn a_failed_restore_under_a_wrong_clock_keeps_its_log() {
    // holt-json.md's open question 26: 10 logs on the stick, each later
    // than this computer's clock (it is behind).  The failed restore's log
    // would sort first; none go, it stays, and Failure says the clock
    // looks wrong, with the latest stamp.
    let mut t = restore_t("app-rec-fail", false);
    let old: Vec<String> = (1..=10).map(|d| format!("202612{d:02}T090000Z.log.gz")).collect();
    logs_on_stick(&t, &old);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let on = t.base.0.join("stick/backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/restore-logs");
    let mut left: Vec<String> = fs::read_dir(&on).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    left.sort();
    let mut want = old.clone();
    want.insert(0, "20261123T142630Z.log.gz".into());
    assert_eq!(left, want);
    assert_eq!(fs::read(on.join("20261123T142630Z.log.gz")).unwrap(), format!("gzip:{FAKE_LOG}").into_bytes());
    let title = "Problem: the restore stopped at \"Make it bootable\"";
    let flat = ui.flat(title, 0);
    // The clock's words take the path's rows.
    assert!(flat.contains("The log is on the stick, in lovelace's folder.  A clock looks wrong: another log there is stamped 2026-12-10 09:00:00 UTC, later than this one (2026-11-23 14:26:30 UTC), so none was removed.  If that time is still to come, copy that log off."), "{flat}");
    assert!(!flat.contains("restore-logs/") && flat.contains("copy that log off. < Help >"), "{flat}");
    ui.golden(title, 0, "failure-log-clock");
}

#[test]
fn a_restore_under_a_right_clock_removes_the_oldest_log() {
    // 10 older logs: the new one is the latest, so the oldest goes, and
    // Done says nothing of a clock.  And a log from the future (2099)
    // stops the removal, and Done says so.
    for future in [false, true] {
        let mut t = restore_t("app-rec-restore", false);
        let mut old: Vec<String> = (1..=10).map(|d| format!("202611{d:02}T090000Z.log.gz")).collect();
        if future {
            old.push("20990101T000000Z.log.gz".into());
        }
        logs_on_stick(&t, &old);
        let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART)]]));
        assert_eq!(t.app.run(&mut ui), Exit::Done(0));
        ui.done();
        let on = t.base.0.join("stick/backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/restore-logs");
        let mut left: Vec<String> = fs::read_dir(&on).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        left.sort();
        let mut want = old.clone();
        want.push("20261123T142630Z.log.gz".into());
        want.sort();
        if !future {
            want.remove(0);
        }
        assert_eq!(left, want, "future {future}");
        let flat = ui.flat("lovelace is restored", 0);
        assert!(flat.contains("The log is on the stick, in lovelace's folder."), "{flat}");
        assert_eq!(flat.contains("A clock looks wrong: another log there is stamped 2099-01-01 00:00:00 UTC, later than this one (2026-11-23 14:26:30 UTC), so none was removed.  If that time is still to come, copy that log off."), future, "{flat}");
    }
}

#[test]
fn a_full_done_under_a_wrong_clock_still_says_to_remove_the_stick() {
    // Done with its passphrase line and a TPM2 token's note is 16 rows of
    // the box's 17.  A log from the future (2099): the clock's long words
    // would push "Remove the stick" out of the box, so the short ones
    // show, and the last line is still there.
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-rec-restore".into();
        f.in_turn = true;
        f.tokens = Some(r#"[{"container":"md1_crypt","kind":"systemd-tpm2"}]"#);
    });
    let mut old: Vec<String> = (1..=10).map(|d| format!("202611{d:02}T090000Z.log.gz")).collect();
    old.push("20990101T000000Z.log.gz".into());
    logs_on_stick(&t, &old);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let on = t.base.0.join("stick/backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/restore-logs");
    assert_eq!(fs::read_dir(&on).unwrap().count(), 12, "none removed");
    let title = "lovelace is restored";
    let flat = ui.flat(title, 0);
    assert!(flat.contains("systemd-cryptenroll --tpm2-device=auto DEVICE"), "{flat}");
    assert!(flat.contains("The log is on the stick, in lovelace's folder.  A clock looks wrong, so no old log was removed."), "{flat}");
    assert!(!flat.contains("2099-01-01"), "{flat}");
    assert!(flat.contains("Remove the stick, then press Enter to restart into lovelace. < Restart >"), "{flat}");
    ui.golden(title, 0, "done-log-clock");
}

/// The boot areas restored without, on Done: what is left to do, in full
/// where the box has room.  Where it has none (FreeBSD's commands for two
/// ESPs), one line and a button that shows it; "Remove the stick" is never
/// cut, nor what counts bko-holt's warnings.
#[test]
fn a_full_done_puts_the_boot_areas_behind_a_button() {
    let mut t = restore_t("app-rec-restore", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    let title = "lovelace is restored";
    let again = |n: usize| {
        format!("before the first start by UEFI, put its boot loader there from this rescue system: mount -t msdosfs /dev/da{n}p1 /mnt && mkdir -p /mnt/EFI/BOOT && cp /boot/loader.efi /mnt/EFI/BOOT/BOOTX64.EFI && umount /mnt (as root)")
    };
    let stick = t.app.restore.as_ref().unwrap().log.clone().unwrap();
    let ram = LogAt::Ram { path: "/var/run/bko-rescue/restore-logs/20261123T142630Z.log.gz".into(), why: s::LOG_NO_FOLDER.into() };
    let none = LogAt::None(s::LOG_NOT_READ.into());
    let keys = std::mem::take(&mut t.app.keys);
    for pass in [false, true] {
        t.app.keys = if pass { keys.clone() } else { Vec::new() };
        for log in [&stick, &none, &ram] {
            t.app.restore.as_mut().unwrap().log = Some(log.clone());
            for esps in 0..5 {
                t.app.accept_empty_boot = (0..esps).map(|n| (format!("da{n}p1"), Some(again(n)))).collect();
                // Nothing left to do for it: neither counted nor named.
                t.app.accept_empty_boot.insert(0, ("da9p1".into(), None));
                let short = esps > 1;
                let what = format!("{log:?}, {esps} ESPs, passphrase {pass}");
                let mut ui = Shots::new(script(&[if short { &[B(B_TO_DO), P] } else { &[] }, &[B(B_RESTART)]]));
                t.app.done(&mut ui);
                ui.done();
                let flat = ui.flat(title, 0);
                assert!(flat.contains("Remove the stick, then press Enter to restart into lovelace. < Restart >"), "{what}: {flat}");
                assert_eq!(flat.contains("< To do >"), short, "{what}: {flat}");
                assert_eq!(flat.contains("cp /boot/loader.efi"), !short && esps > 0, "{what}: {flat}");
                assert!(!flat.contains("da9p1"), "{what}: {flat}");
                if short {
                    let more = esps - 1;
                    assert!(flat.contains(&format!("Not in the backup, so still to do: da0p1 and {more} more (see < To do >).")), "{what}: {flat}");
                    let all = ui.flat("Still to do", 0);
                    assert!(all.contains(&format!("- da0p1: {}.", again(0))), "{what}: {all}");
                }
                if pass && esps == 2 && matches!(log, LogAt::Ram { .. }) {
                    ui.golden(title, 0, "done-boot-areas");
                    ui.golden("Still to do", 0, "done-to-do");
                }
            }
        }
    }
}

/// A volume group left out, on Done: what is missing, by the plan that was run,
/// in full where the box has room, else one line and a button that shows it.
#[test]
fn done_says_what_is_missing_with_a_volume_group_left_out() {
    let mut t = restore_t("app-rec-restore", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    let title = "lovelace is restored";
    assert!(!ui.flat(title, 0).contains(s::VGS_MISSING), "none left out");
    for long in [false, true] {
        let mut missing = vec!["volume group archive isn't made, so these are missing: its volume archive/media".to_string()];
        if long {
            missing.extend((0..12).map(|n| format!("the backup has no files of /srv/media/number/{n}")));
        }
        let note = plan::Problem { code: plan::VG_LEFT_OUT.into(), name: Some("archive".into()), missing, ..plan::Problem::default() };
        t.app.plan.as_mut().unwrap().notes = vec![note];
        let mut ui = Shots::new(script(&[if long { &[B(B_MISSING), P] } else { &[] }, &[B(B_RESTART)]]));
        t.app.done(&mut ui);
        ui.done();
        let flat = ui.flat(title, 0);
        assert!(flat.contains("Remove the stick, then press Enter to restart into lovelace. < Restart >"), "{flat}");
        assert_eq!(flat.contains("You left out a volume group: Volume group archive isn't made"), !long, "{flat}");
        assert_eq!(flat.contains("You left volume group archive out, so its volumes aren't there (see < Missing >)."), long, "{flat}");
        assert!(!flat.contains("< To do >"), "{flat}");
        if long {
            let all = ui.flat(s::MISSING_TITLE, 0);
            assert!(all.contains("Volume group archive isn't made") && all.contains("/srv/media/number/0"), "{all}");
        }
        ui.golden(title, 0, if long { "done-vg-missing-long" } else { "done-vg-missing" });
    }
}

#[test]
fn install_without_an_entry_asks_then_runs_boot_and_close() {
    let mut t = restore_t("app-rec-fail", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_HELP), B(R_FIX), Reply::No, B(R_FIX), Reply::Yes, P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let seen = t.seen.borrow();
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert!(runs[1].contains(" --only boot ") && runs[1].contains(" --removable --no-nvram ") && runs[1].ends_with(" --commit"), "{runs:#?}");
    assert!(runs[2].contains(" --only close ") && runs[2].contains(" --removable --no-nvram "), "{runs:#?}");
    assert!(ui.titles().iter().any(|x| x == "lovelace is restored"), "{:?}", ui.titles());
}

#[test]
fn cancel_asks_first_and_stop_signals_the_locks_pid() {
    let mut t = restore_t("app-rec-stop", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[B(B_CANCEL), Back, B(B_CANCEL), B(B_STOP), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let q = ui.text("Stop the restore?", 0);
    assert!(q.contains("< Keep going >    < Stop >") || q.contains("< Keep going >"), "{q}");
    let pid = t.seen.borrow().load_pid.unwrap() as u32;
    assert_eq!(t.seen.borrow().terms, [pid], "SIGTERM once, to load's own pid as its lock names it");
    let title = ui.titles().last().unwrap().clone();
    assert!(title.starts_with("Problem: the restore stopped at \""), "{title}");
    let f = ui.flat(&title, 0);
    assert!(f.contains("Stopped by you.") && f.contains("[!]"), "{f}");
    ui.golden("Stop the restore?", 0, "stop");
}

#[test]
fn a_lock_naming_another_process_isnt_signalled() {
    let mut t = restore_t("app-rec-stop", false);
    t.seen.borrow_mut().lock = Some(r#"{"pid": 1, "start": null}"#.into());
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[B(B_CANCEL), B(B_STOP), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(t.seen.borrow().terms.is_empty(), "no signal");
    assert!(ui.flat("The restore couldn't be asked to stop", 0).contains("names another process"), "{:?}", ui.titles());
}

#[test]
fn a_signal_during_a_detached_restore_keeps_its_files() {
    let mut t = restore_t("app-rec-stop", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let dir = t.app.session.dir.clone();
    assert!(t.base.0.join("run.json").exists(), "run.json says where its files are");
    let rj = fs::read_to_string(t.base.0.join("run.json")).unwrap();
    assert!(rj.contains(&dir.display().to_string()) && rj.contains("events-1"), "{rj}");
    let pid = t.seen.borrow().load_pid.map(|p| p as u32);
    assert_eq!(t.app.session.keep, Some(pid), "kept for load's pid, from its start");
    // A load still running (a pid that is alive: ours, here) keeps them.
    t.app.session.keep = Some(Some(std::process::id()));
    drop(t.app);
    assert!(dir.join("k0").exists() && dir.join("password").exists(), "the key files outlive bko-rescue, as load does");
    sys::wipe_dir(&dir);
}

/// run.json's pid.
fn run_pid(t: &T) -> Option<u64> {
    let b = fs::read_to_string(t.base.0.join("run.json")).unwrap();
    crate::json::parse(b.trim()).unwrap().get_u64("pid")
}

#[test]
fn a_loads_pid_is_recorded_before_its_events_say_it() {
    // The progress screen open, no `start` yet: a second bko-rescue finds
    // the pid already.
    let mut t = restore_t("app-rec-stop", false);
    t.seen.borrow_mut().silent = true;
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let pid = t.seen.borrow().load_pid;
    assert!(pid.is_some() && run_pid(&t) == pid, "{pid:?} {:?}", run_pid(&t));
    assert_eq!(t.app.session.keep, Some(pid.map(|p| p as u32)));
    // And before the load was started it named this run, not one before it.
    let at_start = t.seen.borrow().run_json.concat();
    assert!(at_start.contains("/events-1") && at_start.contains(r#""pid":null"#), "{at_start}");
    // The system said none: from `start`, at the look that reads it (the
    // progress screen, asked to its end, comes back for it).
    let mut t = restore_t("app-rec-stop", false);
    t.seen.borrow_mut().no_main_pid = true;
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let pid = t.seen.borrow().load_pid;
    assert!(pid.is_some() && run_pid(&t) == pid, "{pid:?} {:?}", run_pid(&t));
}

use super::restore::{B_ANYWAY, B_FIRST, B_FOLLOW, B_LOOK};

/// An earlier bko-rescue's session (its pid 990001), its load's EVENTS and
/// run.json with PID, the restore's last run.
fn earlier_session(t: &T, pid: Option<u32>, events: &[u8]) -> PathBuf {
    let dir = t.base.0.join("s-990001-0");
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    for (n, b) in [("password", "pw"), ("k0", "for md1"), ("layout.json", "{}"), ("stderr-1", "")] {
        fs::write(dir.join(n), b).unwrap();
    }
    fs::write(dir.join("events-1"), events).unwrap();
    earlier_run_json(t, pid, Some(0));
    dir
}

/// Its run.json, LEFT runs after the one it names (None: one written
/// before it said so).
fn earlier_run_json(t: &T, pid: Option<u32>, left: Option<u64>) {
    let dir = t.base.0.join("s-990001-0");
    let doc = crate::json::Obj::new()
        .set("format", "bko-rescue-run")
        .set("session", dir.display().to_string())
        .set("events", dir.join("events-1").display().to_string())
        .set("stderr", dir.join("stderr-1").display().to_string())
        .set("pid", pid.map(u64::from))
        .set("host", "lovelace")
        .set_some("steps_left", left)
        .build();
    fs::write(t.base.0.join("run.json"), doc.compact()).unwrap();
}

/// A recorded run's events, with a `keys_done` before their end.
fn with_keys_done(events: &str) -> Vec<u8> {
    let mut e = String::from_utf8(fixture(events)).unwrap();
    let end = e.rfind(r#"{"event":"end""#).unwrap();
    e.insert_str(end, "{\"event\":\"keys_done\",\"stage\":\"boot\",\"n\":2}\n");
    e.into_bytes()
}

/// The processes PIDS are there.
fn there(t: &T, pids: &[u32]) {
    t.seen.borrow_mut().procs = pids.iter().map(|p| (*p, None)).collect();
}

/// What the load of process PID writes once it is followed: a recorded
/// run's EVENTS.
fn follows(seen: &RefCell<Seen>, pid: u32, events: &[u8]) {
    let mut lines: Vec<String> = event_lines(events).into();
    let was = crate::json::parse(&lines[0]).unwrap().get_u64("pid").unwrap();
    lines[0] = lines[0].replacen(&was.to_string(), &pid.to_string(), 1);
    assert_eq!(crate::json::parse(&lines[0]).unwrap().get_u64("pid"), Some(u64::from(pid)));
    seen.borrow_mut().to_come = lines;
}

const STARTED: &[u8] = b"{\"event\":\"start\",\"pid\":990002}\n";
const ENDED: &[u8] = b"{\"event\":\"start\",\"pid\":990002}\n{\"event\":\"end\",\"exit\":0}\n";

#[test]
fn an_earlier_load_that_may_run_keeps_its_files() {
    // Neither run.json nor the events name a pid, and no end came.
    let mut t = tt("stick-three", "lovelace");
    let dir = earlier_session(&t, None, b"");
    let title = "A restore may still be running";
    let mut ui = Shots::new(script(&[&[P, B(B_LOOK), P, B(B_ANYWAY), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [title, title, "Which machine is this?"], "Look again looks again; Go on goes on");
    let f = ui.flat(title, 0);
    assert!(f.contains("a restore of lovelace") && f.contains("password and key files are kept"), "{f}");
    ui.golden(title, 0, "earlier-unknown");
    for n in ["password", "k0", "layout.json", "events-1"] {
        assert!(dir.join(n).exists(), "{n}");
    }
    assert_eq!(fs::read(dir.join("k0")).unwrap(), b"for md1");
    assert!(t.base.0.join("run.json").exists(), "the next look finds it too");
}

#[test]
fn an_earlier_load_that_ended_has_its_files_wiped() {
    for (pid, events) in [(Some(990002), &b""[..]), (Some(990002), STARTED), (None, STARTED), (None, ENDED), (Some(990002), ENDED)] {
        let mut t = tt("stick-three", "lovelace");
        let dir = earlier_session(&t, pid, events);
        let mut ui = Shots::new(script(&[&start(), &[Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        assert_eq!(ui.titles(), ["Which machine is this?"]);
        assert!(!dir.exists() && !t.base.0.join("run.json").exists(), "{pid:?}");
        // Its bko-rescue still there (between two stages' runs, or asking
        // for a passphrase again): it needs them, and wipes them itself.
        let mut t = tt("stick-three", "lovelace");
        there(&t, &[990001]);
        let dir = earlier_session(&t, pid, events);
        let mut ui = Shots::new(script(&[&[P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        assert_eq!(ui.titles(), ["A restore is still running"]);
        assert!(ui.flat("A restore is still running", 0).contains("open in another bko-rescue on this computer (pid 990001)"));
        assert_eq!(fs::read(dir.join("k0")).unwrap(), b"for md1", "{pid:?}");
        assert!(dir.join("password").exists() && t.base.0.join("run.json").exists(), "{pid:?}");
    }
}

#[test]
fn following_a_restore_wipes_its_files_only_once_its_bko_rescue_is_gone() {
    for open in [false, true] {
        let mut t = tt("stick-three", "lovelace");
        there(&t, if open { &[990001, 990002] } else { &[990002] });
        follows(&t.seen, 990002, &with_keys_done("scenarios/app-rec-restore/20-restore/events"));
        let dir = earlier_session(&t, Some(990002), b"");
        let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        assert_eq!(ui.titles().last().unwrap(), "debian13-stack is restored", "{:?}", ui.titles());
        for f in [dir.join("layout.json"), dir.join("k0"), t.base.0.join("run.json")] {
            assert_eq!(f.exists(), open, "{}", f.display());
        }
    }
}

#[test]
fn a_followed_run_that_wasnt_the_last_never_ends_as_done() {
    // Go on's restore stage, its connection dropped: boot and close never
    // ran (2 left), or run.json doesn't say (None: it may have been all).
    for (left, open) in [(Some(2), false), (Some(2), true), (None, false), (None, true)] {
        let mut t = tt("stick-three", "lovelace");
        there(&t, if open { &[990001, 990002] } else { &[990002] });
        follows(&t.seen, 990002, &fixture("scenarios/app-rec-goon/24-restore/events"));
        let dir = earlier_session(&t, Some(990002), b"");
        earlier_run_json(&t, Some(990002), left);
        // Its bko-rescue open: the next is waited for, with nothing to
        // restart or go on with here.
        let then: &[Reply] = if open { &[B(B_LEAVE)] } else { &[B(B_FIRST), P, P, Reply::Quit] };
        let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), P], then]));
        assert_eq!(t.app.run(&mut ui), if open { Exit::Done(0) } else { Exit::Quit });
        ui.done();
        assert_eq!(dir.join("k0").exists(), open);
        if open {
            assert_eq!(ui.titles(), ["A restore is still running"], "{left:?}");
            continue;
        }
        let title = if left.is_some() { "debian13-stack isn't restored yet" } else { "debian13-stack may not be restored yet" };
        assert_eq!(ui.titles(), ["A restore is still running", title, "Which machine is this?"], "{left:?}");
        let text = ui.text(title, 0);
        assert!(text.contains("[x] Copy your files back"), "{text}");
        assert!(!text.contains("< Restart >") && !text.contains("< Power off >") && !text.contains("OK") && text.contains("< Go on >"), "{text}");
        assert!(t.app.restore.is_none());
    }
}

#[test]
fn start_agains_first_close_isnt_shown_as_finish() {
    // It only let go of what was open: the restore begins after it.
    let mut t = tt("stick-three", "lovelace");
    there(&t, &[990002]);
    follows(&t.seen, 990002, &fixture("scenarios/app-rec-goon/26-close/events"));
    earlier_session(&t, Some(990002), b"");
    earlier_run_json(&t, Some(990002), Some(2));
    let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let text = ui.text("debian13-stack isn't restored yet", 0);
    assert!(!text.contains("[x]") && text.contains("[ ] Finish"), "{text}");
}

#[test]
fn the_other_bko_rescues_next_run_is_followed_once_it_begins() {
    let mut t = tt("stick-three", "lovelace");
    there(&t, &[990001, 990002]);
    follows(&t.seen, 990002, &fixture("scenarios/app-rec-goon/25-boot/events"));
    let dir = earlier_session(&t, Some(990002), b"");
    earlier_run_json(&t, Some(990002), Some(1));
    // Not begun yet: it is waited for.
    let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), P, Reply::Shell]]));
    assert_eq!(t.app.run(&mut ui), Exit::Shell);
    ui.done();
    assert_eq!(ui.titles(), ["A restore is still running"]);
    // Its last run: that one's end is the restore's.
    earlier_run_json(&t, Some(990003), Some(0));
    fs::write(dir.join("events-1"), "").unwrap();
    there(&t, &[990001, 990003]);
    follows(&t.seen, 990003, &fixture("scenarios/app-rec-goon/26-close/events"));
    let mut ui = Shots::new(script(&[&[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["debian13-stack is restored"]);
    assert!(dir.join("k0").exists(), "its own bko-rescue's to wipe");
}

#[test]
fn a_followed_runs_successor_is_never_taken_for_it() {
    let running = "A restore is still running";
    // An earlier session whose run.json names 990002, LEFT runs after it;
    // and what its bko-rescue does as it begins its next, 990003, with NEXT
    // after that: events-1 anew, and run.json.
    let two = |procs: &[u32], left, next| {
        let t = tt("stick-three", "lovelace");
        there(&t, procs);
        follows(&t.seen, 990002, &with_keys_done("scenarios/app-rec-goon/25-boot/events"));
        let dir = earlier_session(&t, Some(990002), b"");
        earlier_run_json(&t, Some(990003), Some(next));
        let new = fs::read_to_string(t.base.0.join("run.json")).unwrap();
        earlier_run_json(&t, Some(990002), Some(left));
        let at = dir.clone();
        let begins = move |seen: &RefCell<Seen>| {
            fs::write(at.join("events-1"), "").unwrap();
            fs::write(at.with_file_name("run.json"), new).unwrap();
            follows(seen, 990003, &with_keys_done("scenarios/app-rec-goon/25-boot/events"));
        };
        (t, dir, begins)
    };
    // While the question waits, the restore failed and Try again began its
    // first run, events-1 again: asked anew, not followed as the last.
    let (mut t, dir, begins) = two(&[990001, 990002, 990003], 0, 1);
    follow::after(&t, 1, begins);
    let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), P, B(B_FOLLOW), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [running, running], "its next is waited for");
    assert!(dir.join("k0").exists());
    // The run followed ended, seen late: its bko-rescue began the next and
    // is gone.  That one's files stay, and it is followed.
    let (mut t, dir, begins) = two(&[990002, 990003], 1, 0);
    follow::after(&t, 2, begins);
    let mut ui = Shots::new(script(&[&[P, B(B_FOLLOW), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), [running]);
    assert!(t.app.restore.as_ref().is_some_and(|r| r.run.is_some()));
    for f in [dir.join("k0"), dir.join("layout.json"), t.base.0.join("run.json")] {
        assert!(f.exists(), "{}", f.display());
    }
}

#[test]
fn a_restore_bko_holt_refuses_puts_anothers_run_json_back() {
    // The other one's load runs and holds the lock; or ours doesn't start.
    let sha = "d96eb1cb050075fea9a149802f66715587293889b6fbaa05015e53c0edfd54b1";
    let held = format!("{{\"event\":\"start\",\"format\":\"bko-holt-events\",\"schema\":1,\"version\":\"0.2.6\",\"pid\":990003,\"commit\":true,\"dry_run\":false,\"stages\":[],\"plan_sha256\":\"{sha}\"}}\n{{\"event\":\"failed\",\"stage\":null,\"code\":\"lock_held\",\"pid\":990002,\"text\":\"another load is running\"}}\n{{\"event\":\"end\",\"exit\":1}}\n");
    for (says, runs) in [(Ok(held.into_bytes()), vec![P]), (Err("no".to_string()), vec![])] {
        let mut t = restore_t("app-rec-stop", false);
        let dir = earlier_session(&t, None, b"");
        let was = fs::read(t.base.0.join("run.json")).unwrap();
        t.seen.borrow_mut().load_says = Some(says);
        let mut ui = Shots::new(script(&[&[P, B(B_ANYWAY)], &to_restore(b"for md1")[1..], &runs, &[Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        assert!(ui.titles().last().unwrap().starts_with("Problem: the restore stopped"), "{:?}", ui.titles());
        assert!(t.seen.borrow().run_json.concat().contains(&t.app.session.dir.display().to_string()), "ours, while it ran");
        assert_eq!(fs::read(t.base.0.join("run.json")).unwrap(), was, "the other one's again");
        assert!(dir.join("k0").exists());
    }
}

#[test]
fn a_run_json_of_a_session_that_is_gone_names_nothing() {
    let mut t = tt("stick-three", "lovelace");
    let dir = earlier_session(&t, None, b"");
    fs::remove_dir_all(dir).unwrap();
    let mut ui = Shots::new(script(&[&start(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), ["Which machine is this?"]);
    assert!(!t.base.0.join("run.json").exists());
}

#[test]
fn a_run_json_that_cant_be_written_leaves_none_of_our_own() {
    // An older one of ours names a run that ended: read as this one's, it
    // would have this one's files wiped.  Another session's stays.
    for ours in [true, false] {
        let mut t = restore_t("app-rec-stop", false);
        let mut ui = Shots::new(script(&[&start(), &[Reply::Shell]]));
        assert_eq!(t.app.run(&mut ui), Exit::Shell);
        earlier_session(&t, Some(990002), ENDED);
        let run_json = t.base.0.join("run.json");
        if ours {
            fs::write(&run_json, format!(r#"{{"session":"{}"}}"#, t.app.session.dir.display())).unwrap();
        }
        fs::create_dir(t.base.0.join(format!("run.json.{}", std::process::id()))).unwrap();
        let mut ui = Shots::new(script(&[&to_restore(b"for md1")[2..], &[Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        assert_eq!(run_json.exists(), !ours);
    }
}

#[test]
fn a_restore_systemd_may_have_started_keeps_its_files() {
    let start = |e: sys::NotStarted, then: &[Reply]| {
        let mut t = restore_t("app-rec-restore", false);
        t.seen.borrow_mut().no_start = Some(e);
        t.seen.borrow_mut().systemd = Some(VecDeque::new());
        let mut ui = Shots::new(script(&[&to_restore(b"for md1"), then]));
        let end = loop {
            match t.app.run(&mut ui) {
                Exit::Shell => {}
                e => break e,
            }
        };
        ui.done();
        let dir = t.app.session.dir.clone();
        let run_json = fs::read_to_string(t.base.0.join("run.json")).ok();
        drop(t.app);
        (ui, end, dir, run_json, t.base)
    };
    // systemd doesn't say: the restore may be running, so its files stay
    // for it, and run.json leads the next bko-rescue to them.
    let unsure = sys::NotStarted::Unsure { unit: "bko-rescue-load-411-1".into(), why: "no answer in 60 s".into() };
    let (ui, end, dir, run_json, base) = start(unsure, &[Reply::Shell, Back, B(B_LEAVE)]);
    let title = "Problem: the restore may be running";
    assert_eq!((end, ui.titles().iter().filter(|x| *x == title).count()), (Exit::Done(1), 3), "{:?}", ui.titles());
    let p = ui.flat(title, 0);
    assert!(p.contains("didn't say whether it did (no answer in 60 s).") && p.contains("systemctl status bko-rescue-load-411-1"), "{p}");
    assert!(p.contains("Don't turn the computer off, and don't start another restore."), "{p}");
    assert!(!p.contains("Try again") && !p.contains("Power off") && !p.contains("couldn't be started"), "{p}");
    ui.golden(title, 0, "may-run");
    let rj = run_json.expect("run.json is there");
    assert!(rj.contains(&dir.display().to_string()) && rj.contains("events-1") && rj.contains("\"pid\":null"), "{rj}");
    assert!(dir.join("k0").exists() && dir.join("password").exists(), "wiped under a restore that may be running");
    // That one asks systemd again: it runs, and is followed to its end.
    for f in ["events-1", "stderr-1"] {
        fs::write(dir.join(f), "").unwrap();
    }
    let mut next = t_with("stick-three", "lovelace", LINUX, false, |f| f.base = base.0.clone());
    next.seen.borrow_mut().systemd = Some([String::new(), follow::unit("loaded", "active", "")].into());
    next.seen.borrow_mut().to_come = follow::events_of(super::plan::STAGES, 6401);
    let mut ui = Shots::new(script(&[&[P, P, B(super::restore::B_LOOK), P, P, Reply::Quit]]));
    assert_eq!(next.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), [title, "A restore is still running"]);
    assert!(dir.join("k0").exists() && dir.join("password").exists(), "wiped under a restore that runs");
    next.seen.borrow_mut().systemd = Some([follow::unit("loaded", "active", "")].into());
    let mut ui = Shots::new(script(&[&[P, P, B(super::restore::B_FOLLOW), P, B(B_RESTART)]]));
    assert_eq!(next.app.run(&mut ui), Exit::Done(0));
    assert_eq!(ui.titles(), ["A restore is still running", "debian13-stack is restored"]);
    assert!(!dir.exists() && !base.0.join("run.json").exists());
    // It says the unit isn't there: it didn't start, and nothing is kept.
    let no = sys::NotStarted::No("systemd-run: it failed".into());
    let (ui, end, dir, run_json, _base) = start(no, &[Reply::Quit]);
    assert_eq!((end, run_json, dir.exists()), (Exit::Quit, None, false));
    let p = ui.flat("Problem: the restore stopped at \"Make partitions\"", 0);
    assert!(p.contains("bko-holt couldn't be started: systemd-run: it failed") && p.contains("< Try again >") && p.contains("< Power off >"), "{p}");
}

#[test]
fn plain_mode_restore_transcript() {
    let mut t = restore_t("app-rec-restore", false);
    let typed = "1\ncorrect horse\n1\no\nfor md1\nfor md1\n12.9 GB vdb\n12.9 GB vdc\nr\n";
    // Nothing more typed for an hour: the run goes on to its end.
    let line = FakeLine::new(vec![crate::plain::tests::In::Bytes(typed.as_bytes().to_vec()), crate::plain::tests::In::Pause(3_600_000)]);
    let mut pl = Plain::new(line, Lines::Utf8);
    let r = t.app.run(&mut pl);
    let out = pl.into_line().out;
    assert!(matches!(r, Exit::Quit | Exit::Done(_)), "{r:?}\n{out}");
    assert!(!out.contains('\x1b') && !out.contains("for md1"), "{out}");
    let at = out.find("Choose [r, c, a, b]: Restore").unwrap_or(0);
    // A stage's time is the run's own clock's: the same in every run as N.
    let mut shown = String::new();
    for l in out[at..].lines() {
        let l = match l.find(": done in ") {
            Some(i) => format!("{}: done in N s", &l[..i]),
            None => l.to_string(),
        };
        shown.push_str(&l);
        shown.push('\n');
    }
    golden("tests/screens/app-plain-restore.txt", &shown);
    assert!(out.contains("[x] Copy your files back: done in"), "{out}");
}

#[test]
fn try_again_writes_only_the_disks_confirmed() {
    // Try again's new plan has another disk at vdb (16.1 GB, not the
    // 12.9 GB confirmed): never a run, its help, Back to Failure.
    let mut t = restore_t("app-rec-moved", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(R_TRY), P, P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let help = ui.flat("Problem: the disks changed", 0);
    assert!(help.contains("bko-holt's new plan writes vdb, but its size isn't that of the disk you confirmed on Review."), "{help}");
    assert!(help.contains("< Go back and change it >") && !help.contains("< Try again >"), "{help}");
    let failure = "Problem: the restore stopped at \"Make it bootable\"";
    assert_eq!(ui.titles().iter().filter(|x| *x == failure).count(), 2, "Back: Failure again: {:?}", ui.titles());
    let seen = t.seen.borrow();
    assert_eq!(seen.started.len(), 1, "nothing more started: {:#?}", seen.started);
    assert!(seen.loads.ends_with(&["30-status".to_string(), "13-plan".into()]), "{:?}", seen.loads);
}

#[test]
fn try_again_with_go_on_refused_and_no_next_says_why() {
    // Try again's status after a reboot (open question 41): one target
    // open can't take back, so go_on false, next null and all_done false.
    // The screen gives bko-holt's reason, and nothing more runs.
    let mut t = restore_t("app-rec-nonext", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(R_TRY), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let m = ui.flat("Nothing to try again", 0);
    assert!(m.contains("names no stage to run next") && m.contains("Go on can't run: /dev/vdb: it can't be told from the source machine's own disk"), "{m}");
    let seen = t.seen.borrow();
    assert_eq!(seen.started.len(), 1, "nothing more started: {:#?}", seen.started);
    assert!(seen.loads.ends_with(&["30-status".to_string()]), "{:?}", seen.loads);
}

#[test]
fn try_again_leaves_what_a_person_copied_or_closed_to_them() {
    // Go on refused, with a stage named.  Boot, on files that bko-holt didn't
    // copy: they may be another backup's, so its reasons are shown and nothing
    // runs.  The same for open, which only Go on's stages run.
    fn refused(d: String, next: &str, complete: bool) -> String {
        let mut v = crate::json::parse(&d).unwrap();
        *v.get_mut("next").unwrap() = crate::json::Value::from(next);
        *v.get_mut("marks").unwrap().get_mut("restore_complete").unwrap() = crate::json::Value::from(complete);
        v.compact()
    }
    let by_hand: fn(String) -> String = |d| refused(d, "boot", false);
    let closed: fn(String) -> String = |d| refused(d, "open", false);
    let copied: fn(String) -> String = |d| refused(d, "boot", true);
    for (status, runs) in [(by_hand, false), (closed, false), (copied, true)] {
        let mut t = restore_t("app-rec-nonext", false);
        t.seen.borrow_mut().try_status = Some(status);
        let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(R_TRY), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let said = ui.titles().iter().any(|x| x == "Nothing to try again");
        assert_eq!(said, !runs, "{:?}", ui.titles());
        if !runs {
            ui.done();
            assert!(ui.flat("Nothing to try again", 0).contains("Go on can't run: /dev/vdb"));
            assert_eq!(t.seen.borrow().started.len(), 1, "nothing more started");
        }
    }
}

#[test]
fn audit_la1_try_again_with_go_on_refused_is_never_done() {
    // Audit list A, entry 1: Try again's status after a reboot, a target
    // open can't take back (no serial to tell it from the source's own
    // disk), as bko-holt gives it: next null and all_done true (nothing
    // open could take), beside Go on's refusal.  bko-rescue ended Done
    // here, on a half-restored disk; it shows bko-holt's reason, as with
    // all_done false, and runs nothing.
    let mut t = restore_t("app-rec-nonext-done", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(R_TRY), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(!ui.titles().iter().any(|x| x.ends_with(" is restored")), "{:?}", ui.titles());
    let m = ui.flat("Nothing to try again", 0);
    assert!(m.contains("Go on can't run: /dev/vdb: it can't be told from the source machine's own disk"), "{m}");
    assert!(t.app.restore.as_ref().is_none_or(|r| !matches!(r.end, Some(super::restore::End::Done))), "never Done");
    let seen = t.seen.borrow();
    assert_eq!(seen.started.len(), 1, "nothing more started: {:#?}", seen.started);
    assert!(seen.loads.ends_with(&["30-status".to_string()]), "{:?}", seen.loads);
}

#[test]
fn install_without_an_entry_writes_only_the_disks_confirmed() {
    let mut t = restore_t("app-rec-moved", false);
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_HELP), B(R_FIX), Reply::Yes, P, B(B_FIX), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(ui.flat("Problem: the disks changed", 0).contains("writes vdb, but its size isn't"), "{:?}", ui.titles());
    assert_eq!(t.seen.borrow().started.len(), 1, "no boot run");
    // Back to Disks (its plan first): Review's runs and confirmations are gone.
    assert_eq!(ui.titles().last().map(String::as_str), Some("Where each disk goes"), "{:?}", ui.titles());
    assert!(t.app.reviewed.is_empty() && t.app.confirmed.is_empty() && t.app.serials.is_empty() && t.app.restore.is_none());
}

#[test]
fn go_on_runs_each_stage_and_ticks_what_status_says_is_done() {
    // The recorded status after partition: Go on, each stage from
    // assemble to close alone, to Done with every stage ticked.
    let mut t = restore_t("app-rec-goon", false);
    let pass = b"for md1".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![pass.clone()]), P],
        &[B(B_GO_ON), P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, P, P, P, P, P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let seen = t.seen.borrow();
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert_eq!(runs.len(), 6, "{runs:#?}");
    for (r, st) in runs.iter().zip(["assemble", "format", "mount", "restore", "boot", "close"]) {
        assert!(r.contains(&format!(" --only {st} ")) && r.ends_with(" --commit") && !r.contains("--erase"), "{r}");
    }
    // run.json says how many come after each, for a bko-rescue following.
    let left: Vec<Option<u64>> = seen.run_json.iter().map(|j| crate::json::parse(j).unwrap().get_u64("steps_left")).collect();
    assert_eq!(left, [5, 4, 3, 2, 1, 0].map(Some));
    let done = ui.text("lovelace is restored", 0);
    assert!(done.contains("[x] Make partitions           [x] Set up RAID and encryption"), "partition as status says: {done}");
    assert!(done.contains("[x] Make it bootable") && done.contains("[x] Finish") && !done.contains("[ ]"), "{done}");
}


/// RT14 (Haiku), the review of 602cbef6: Go on's runs are `--only STAGE`,
/// and in the boot that partitioned bko-holt refuses the first of them for
/// a restart (its restart mark: restart_needed, exit 6), as it does a
/// `--through` after partition.  Restart to go on, not a Failure, naming
/// the stage bko-holt gives; nothing else runs.  After the restart Go on
/// is app-rec-goon's (`go_on_runs_each_stage_and_ticks_what_status_says_is_done`).
#[test]
fn go_on_before_the_restart_haiku_needs_offers_restart() {
    let mut t = restore_t("app-rec-goon-restart", false);
    let pass = b"for md1".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![pass.clone()]), P],
        &[B(B_GO_ON), P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, B(B_RESTART)],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let titles = ui.titles();
    assert!(titles.iter().any(|x| x == "Restart to go on") && !titles.iter().any(|x| x.contains("stopped")), "{titles:?}");
    let flat = ui.flat("Restart to go on", 0);
    assert!(flat.contains("it offers Go on, which carries on from Set up RAID and encryption."), "{flat}");
    let seen = t.seen.borrow();
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert_eq!(runs.len(), 1, "{runs:#?}");
    assert!(runs[0].contains(" --only assemble ") && !runs[0].contains("--erase"), "{}", runs[0]);
    assert_eq!(seen.offs, ["reboot"]);
}

#[test]
fn go_on_after_a_reboot_opens_first() {
    // After a reboot mid-copy (J14, RT10o): nothing recorded, the disks
    // ours and not the source's own, status's Go on opens first.  Resume
    // is offered, the passphrase asked once, Review passes over the
    // plan's erase_required, and the runs are status's resume.stages,
    // each alone, never --erase, assemble or format.
    let mut t = restore_t("app-rec-reboot", false);
    let pass = b"for md1".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![pass.clone()]), P],
        &[B(B_GO_ON), P, B(B_COMMANDS), P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, P, P, P, P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(!ui.text("Passphrase 1 of 1", 0).contains("Type it again"), "the resume's: once");
    // Commands (open question 38): open's commands first, under their
    // own heading, from the plan's `open`; then the plan's text.
    let cmds = ui.text("Every command, in order", 0);
    assert!(cmds.contains("# ---- open: Go on runs it first (bko-holt load --only open) ----"), "{cmds}");
    assert!(cmds.contains("# check: /dev/vdb2, read back before it is opened"), "{cmds}");
    let all = super::review::commands_text(t.app.plan.as_ref().unwrap(), true).join("\n");
    let at = |x: &str| all.find(x).unwrap_or_else(|| panic!("{x:?} in {all}"));
    assert!(at("# ---- open: Go on") < at("mdadm --assemble /dev/md/0") && at("mdadm --assemble /dev/md/0") < at("cryptsetup open") && at("cryptsetup open") < at("vgchange --devicesfile ''"), "{all}");
    assert!(at("vgchange --devicesfile ''") < at("# ---- then the plan") && at("# ---- then the plan") < at("# bko-holt load plan for"), "{all}");
    assert!(!all.contains("doesn't list"), "{all}");
    ui.golden("Every command, in order", 0, "commands-go-on");
    let r = ui.flat("A restore was started here before", 0);
    assert!(r.contains("< Go on >") && r.contains("< Start again >"), "{r}");
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("No problems found.") && review.contains("Open the disks"), "{review}");
    let seen = t.seen.borrow();
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert_eq!(runs.len(), 5, "{runs:#?}");
    for (r, st) in runs.iter().zip(["open", "mount", "restore", "boot", "close"]) {
        assert!(r.contains(&format!(" --only {st} ")) && r.ends_with(" --commit") && !r.contains("--erase"), "{r}");
    }
    let done = ui.text("lovelace is restored", 0);
    assert!(done.contains("[x] Make partitions"), "partition as status says: {done}");
    assert!(done.contains("[x] Set up RAID and encryption"), "open on assemble's row: {done}");
    assert!(done.contains("[-] Make filesystems"), "format not run, not ticked: {done}");
    assert!(done.contains("[x] Make it bootable") && done.contains("[x] Finish"), "{done}");
}

/// Nor does what setup left out, which the disks hold right now: none of
/// those runs erases it.
#[test]
fn go_on_after_a_reboot_leaves_what_no_backup_has() {
    let mut t = restore_t("app-rec-reboot", false);
    t.seen.borrow_mut().problems = Some(
        r#"{"code": "only_copy", "text": "/dev/vdb: it isn't blank", "dev": "/dev/vdb", "target": "vdb", "type": "", "mount": "", "left_out": "sda9 (ext4, 1 GiB)"}"#,
    );
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![b"for md1".to_vec()]), P],
        &[B(B_GO_ON), P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, P, P, P, P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("Nothing is erased") && review.contains("No problems found."), "{review}");
    assert!(ui.titles().iter().all(|x| !x.starts_with("Problem")), "{:?}", ui.titles());
    assert_eq!(t.seen.borrow().started.len(), 5);
}

#[test]
fn go_on_after_a_close_opens_first() {
    // In the same session after close, the copy begun (RT10o's review):
    // status's Go on opens first; Review's plan, over every stage, has
    // assemble run again (remake_after_restore), which Go on's runs never
    // do: passed over, so Review offers the run, and the runs are
    // status's resume.stages, never assemble or format.
    let mut t = restore_t("app-rec-closed", false);
    let pass = b"for md1".to_vec();
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![pass.clone()]), P],
        &[B(B_GO_ON), P, B(B_COMMANDS), P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, P, P, P, P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    // A plan without `open` (a bko-holt before open question 38): one line
    // says so, then the plan's text.
    let all = super::review::commands_text(t.app.plan.as_ref().unwrap(), true).join("\n");
    assert!(all.starts_with(s::OPEN_UNLISTED) && !all.contains("mdadm --assemble") && all.contains("# ---- then the plan"), "{all}");
    assert!(ui.text("Every command, in order", 0).contains("# this stick's bko-holt doesn't list those commands in its plan."), "{}", ui.text("Every command, in order", 0));
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("No problems found.") && review.contains("Open the disks"), "{review}");
    let seen = t.seen.borrow();
    let runs: Vec<&str> = seen.started.iter().map(|(l, _, _)| l.as_str()).collect();
    assert_eq!(runs.len(), 5, "{runs:#?}");
    for (r, st) in runs.iter().zip(["open", "mount", "restore", "boot", "close"]) {
        assert!(r.contains(&format!(" --only {st} ")) && r.ends_with(" --commit") && !r.contains("--erase"), "{r}");
    }
}

/// Go on is only for the backup the disks were being filled from: a copy
/// deletes nothing, so another's would leave both backups' files there.
/// When status's `marks.snapshot` is the one chosen, Resume is as ever;
/// when it names none (a reboot forgot it, or an older bko-holt's mark
/// doesn't say), Resume says so, with the date of the one chosen, and
/// Enter there isn't Go on.
#[test]
fn go_on_says_which_backup_it_is_for() {
    let named: fn(String) -> String = |d| {
        let v = d.replace(r#""boot": false}"#, r#""boot": false, "snapshot": "a7f3c9015f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f"}"#);
        assert_ne!(v, d);
        v
    };
    let none: fn(String) -> String = |d| d.replace(r#""boot": false}"#, r#""boot": false, "snapshot": null}"#);
    let title = "A restore was started here before";
    for (scenario, status, known) in [("app-rec-closed", Some(named), true), ("app-rec-closed", None, false), ("app-rec-reboot", Some(none), false)] {
        let mut t = restore_t(scenario, false);
        t.seen.borrow_mut().status = status;
        let pass = b"for md1".to_vec();
        let mut ui = Shots::new(script(&[&to_disks(), &[B(B_DONE), P, P, Secrets(vec![pass]), P], &[B(B_GO_ON), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        let r = ui.flat(title, 0);
        let said = if known {
            "Go on: nothing is erased."
        } else {
            "Go on: only for a restore of the same backup, the one of 22 Nov 2026 02:00 UTC+01:00."
        };
        assert!(r.contains(said) && r.contains("Which backup it was isn't known here.") != known, "{scenario}: {r}");
        assert!(r.contains("Start again: everything on these disks is erased first.") && r.contains("asks for the serials."), "{r}");
        assert_eq!(ui.focused(title, 0), if known { "< Go on >" } else { "< Back >" }, "{scenario}");
        assert!(ui.flat("Ready to restore", 0).contains("No problems found."), "Go on is still there: {scenario}");
        if scenario == "app-rec-reboot" {
            ui.golden(title, 0, "resume-which-backup");
        }
    }
}

/// The disks are being filled from another backup than the one chosen:
/// bko-holt's status has no Go on, so Resume offers Start again alone.  It
/// wipes them first, so what its plan says of that copy, still there as the
/// plan is made (`other_snapshot`, `remake_after_restore`), doesn't block it.
#[test]
fn another_backup_than_the_disks_starts_again() {
    let mut t = disks_t("app-rec-debian13-again", false);
    t.seen.borrow_mut().status = Some(|d| {
        let v = d
            .replace(r#""boot": false}"#, r#""boot": false, "snapshot": "3be04d2a5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f"}"#)
            .replace("vdb: this session's restore began there, and the next stage would make it anew", "the copy on these disks is of another backup (snapshot 3be04d2a, not a7f3c901)");
        assert!(v.contains("snapshot 3be04d2a"), "{v}");
        v
    });
    t.seen.borrow_mut().review_plan = Some(|_, d| {
        let two = r#"{"code": "other_snapshot", "text": "of snapshot 3be04d2a", "disk": "vda", "target": "vdb"}, {"code": "remake_after_restore", "text": "made anew", "disk": "vda", "target": "vdb", "stage": "format"}"#;
        d.replacen(r#""problems": ["#, &format!(r#""problems": [{two}, "#), 1)
    });
    let (once, new) = (b"for md1".to_vec(), b"a new one".to_vec());
    let mut ui = Shots::new(script(&[
        &to_disks(),
        &[B(B_DONE), P, P, Secrets(vec![once]), P],
        &[B(B_GO_ON), B(B_START_AGAIN), Secrets(vec![new.clone(), new])],
        &[P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let r = ui.flat("A restore was started here before", 0);
    assert!(r.contains("It can't be gone on with: the copy on these disks is of another backup (snapshot 3be04d2a, not a7f3c901)."), "{r}");
    assert!(!r.contains("< Go on >") && r.contains("< Start again >"), "{r}");
    let review = ui.flat("Ready to restore", 0);
    assert!(review.contains("No problems found."), "{review}");
    let stages: Vec<holt_args::Stage> = t.app.reviewed.iter().map(|l| l.stage.clone()).collect();
    assert_eq!(stages, [holt_args::Stage::Only("close".into()), holt_args::Stage::Only("partition".into()), holt_args::Stage::Through("close".into())]);
}

/// On FreeBSD an earlier restore's mounts, pool or GELI keep the disk open:
/// bko-holt says so in words of its own (plan.rs `still_open`), with the code
/// that Start again's `--only close` answers.
#[test]
fn start_again_closes_what_freebsd_still_has_open() {
    for held in ["/dev/vdbp3 mounted at /mnt/bko-target", "pool zroot imported", "/dev/vdbp3.eli"] {
        let mut t = disks_t("app-rec-debian13-again", false);
        let said = format!("vda -> /dev/vdb: an earlier restore is still open there ({held}), so it can't be written: run the same with --only close --commit first, then run this again");
        t.seen.borrow_mut().problems = Some(Box::leak(format!(r#"{{"code": "ours_busy", "text": "{said}", "disk": "vda", "target": "vdb"}}"#).into_boxed_str()));
        let (once, new) = (b"for md1".to_vec(), b"a new one".to_vec());
        let mut ui = Shots::new(script(&[
            &to_disks(),
            &[B(B_DONE), P, P, Secrets(vec![once]), P],
            &[B(B_GO_ON), B(B_START_AGAIN), Secrets(vec![new.clone(), new])],
            &[P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, Reply::Quit],
        ]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        let review = ui.flat("Ready to restore", 0);
        assert!(review.contains("No problems found."), "{review}");
        let stages: Vec<holt_args::Stage> = t.app.reviewed.iter().map(|l| l.stage.clone()).collect();
        assert_eq!(stages, [holt_args::Stage::Only("close".into()), holt_args::Stage::Only("partition".into()), holt_args::Stage::Through("close".into())]);
    }
}

/// stick-three's api document as a bko-holt that writes
/// `bko-holt-snapshot-layout` (open question 15) and passes `layouts_since`
/// on (open question 32) says it.
fn version_with_snapshot_layouts() -> String {
    let v = version_without_since();
    assert!(!v.contains("layouts_since"), "recorded before open question 32");
    v.replacen("\"features\":[", "\"features\":[\"layouts_since\",", 1)
}

/// The same, from a bko-holt that doesn't list `layouts_since` (from
/// 134286f up to open question 32: round-20261206, the mybig512 rescue
/// disk).
fn version_without_since() -> String {
    let v = String::from_utf8(fixture("scenarios/stick-three/01-version/stdout")).unwrap();
    assert!(!v.contains("snapshot_layout"), "recorded before open question 15");
    v.replace("\"stick_copy\":[1],", "\"stick_copy\":[1],\"luks_headers\":[1],\"snapshot_layout\":[1],")
}

/// A session whose bko-holt asks each snapshot for its own layout, which
/// answers ANS; the stick's copy keeps 2 headers when it is used.
fn snaplayout_t(ans: SnapAns, luks: Option<Luks>) -> T {
    t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.version = Some(version_with_snapshot_layouts());
        f.copy = Some((0, copy_with_headers(2)));
        f.snaplayout = Some(ans);
        f.luks = luks;
    })
}

/// The no_system_json refusal, as bko-holt writes it (VERSION the api's).
const NO_SYSTEM_JSON: &str = "{\"format\":\"bko-holt-error\",\"schema\":1,\"version\":\"VERSION\",\"generated\":\"2026-11-26T10:00:00Z\",\"dry_run\":false,\"exit\":1,\"code\":\"no_system_json\",\"text\":\"bko-holt snapshot-layout: snapshot 3be04d2a holds no /.bko-holt/system.json: a backup made before the backup tool kept the machine's system.json in each snapshot, so its own layout isn't in it (the archiver said: Node `.bko-holt` not found in tree.)\"}\n";

#[test]
fn an_older_backup_plans_from_its_own_layout_and_headers() {
    // The second backup chosen: its own layout (2 headers kept), its
    // headers from it, then the plan; never the stick's copy.  Back, the
    // newest: its own layout and headers, asked again.
    let layout = fixture("scenarios/stick-layouts/03-copy/out");
    let files: Vec<(String, Vec<u8>)> = HEADER_FILES.iter().map(|f| (f.to_string(), format!("LUKS header {f}").into_bytes())).collect();
    let mut t = snaplayout_t(SnapAns::Own(layout.clone(), 2), Some(Luks::Files(files)));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(1), P, P, P, Back, Pick(0), P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let dir = t.app.session.dir.clone();
    let (out, h, pw) = (dir.join("layout.json"), dir.join("h"), dir.join("password"));
    let r = ran(&t);
    // The stick's copy is read only to compare (the same layout here: no
    // line), after the snapshot's own, and wiped.
    let at0 = |pat: &str| r.iter().position(|l| l.contains(pat)).unwrap_or(usize::MAX);
    assert!(at0(" snapshot-layout ") < at0("stick --copy"), "{r:#?}");
    assert!(!dir.join("stick-layout.json").exists() && t.app.layout_note.is_none());
    assert!(!ui.flat("Where each disk goes", 0).contains("stick's copy"));
    let asks: Vec<&String> = r.iter().filter(|l| l.contains(" snapshot-layout ")).collect();
    assert_eq!(asks.len(), 2, "{r:#?}");
    let first = format!("/fake/bin/bko-holt snapshot-layout {} --repo sftp://nas.local/backotter/lovelace --password-file {} --snapshot ", out.display(), pw.display());
    for a in &asks {
        assert!(a.starts_with(&first) && a.ends_with(" --install-id 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 --json"), "{a}");
    }
    assert!(asks[0].contains("--snapshot 3be04d2a") && asks[1].contains("--snapshot a7f3c901"), "{asks:#?}");
    // Each snapshot's layout, then its headers from the same snapshot,
    // then its plan.
    let fetches: Vec<&String> = r.iter().filter(|l| l.contains(" luks-headers ")).collect();
    assert_eq!(fetches.len(), 2, "{r:#?}");
    assert!(fetches[0].contains("--snapshot 3be04d2a") && fetches[1].contains("--snapshot a7f3c901"), "{fetches:#?}");
    let at = |pat: &str, n: usize| r.iter().enumerate().filter(|(_, l)| l.contains(pat)).nth(n).unwrap().0;
    assert!(at(" snapshot-layout ", 0) < at(" luks-headers ", 0) && at(" luks-headers ", 0) < at("bko-holt load", 0), "{r:#?}");
    assert!(at(" snapshot-layout ", 1) < at(" luks-headers ", 1), "{r:#?}");
    assert!(t.app.layout_own && t.app.layout_for == t.app.snap && t.app.layout_headers == 2);
    assert_eq!(fs::read(&out).unwrap(), layout);
    assert_eq!(fs::metadata(&out).unwrap().permissions().mode() & 0o777, 0o600);
    let l = t.app.full_load(holt_args::Stage::Plan, true).unwrap();
    assert_eq!((l.layout.as_path(), l.luks_header_dir.as_deref()), (out.as_path(), Some(h.as_path())));
    // Another snapshot: the layout goes with the headers.
    t.app.forget_disks();
    assert!(!out.exists() && t.app.layout.is_none() && t.app.layout_for.is_none());
}

#[test]
fn a_backup_without_its_own_layout_uses_the_sticks() {
    // no_system_json: the stick's copy, as before; its headers are a newer
    // backup's, so a mismatch says to choose the newest backup.
    let mismatch = "{\"format\":\"bko-holt-error\",\"schema\":1,\"version\":\"VERSION\",\"generated\":\"2026-11-26T10:00:00Z\",\"dry_run\":false,\"exit\":1,\"code\":\"header_mismatch\",\"text\":\"bko-holt luks-headers: vda5's LUKS2 header isn't the header the dump kept\"}\n";
    let version = crate::json::parse(&version_with_snapshot_layouts()).unwrap().get_str("version").unwrap().to_string();
    let mut t = snaplayout_t(SnapAns::Says(1, NO_SYSTEM_JSON.into()), Some(Luks::Says(1, mismatch.replace("VERSION", &version))));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(1), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let r = ran(&t);
    let at = |pat: &str| r.iter().position(|l| l.contains(pat)).unwrap_or_else(|| panic!("{pat}: {r:#?}"));
    assert!(at(" snapshot-layout ") < at("stick --copy") && at("stick --copy") < at(" luks-headers "), "{r:#?}");
    assert!(!t.app.layout_own);
    let p = ui.flat("Problem: the encryption headers couldn't be fetched", 0);
    assert!(p.contains("so the stick's copy was used") && p.contains("choose the newest backup"), "{p}");
    assert!(!r.iter().any(|l| l.contains("bko-holt load")), "no plan without the headers");
    // A layout that kept none: planned from the stick's copy.
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.version = Some(version_with_snapshot_layouts());
        f.copy = Some((0, copy_with_headers(0)));
        f.snaplayout = Some(SnapAns::Says(1, NO_SYSTEM_JSON.into()));
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[P, Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(t.app.layout.is_some() && !t.app.layout_own && t.app.layout_for == t.app.snap && t.app.layout_none_in_backup);
    assert!(ran(&t).iter().any(|l| l.contains("bko-holt load")), "{:#?}", ran(&t));
    // Disks says the stick's copy is used, and when it was written.
    let d = ui.flat("Where each disk goes", 0);
    assert!(d.contains("This backup holds no disk layout of its own (it was made before backups kept one): the stick's copy is used, written"), "{d}");
    assert!(t.app.holt_since && !d.contains("can't say when"), "{d}");
    // Neither holds one (stick-three's recorded no_layout): a newer backup
    // does, and the words say so.
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "stick-three".into();
        f.version = Some(version_with_snapshot_layouts());
        f.snaplayout = Some(SnapAns::Says(1, NO_SYSTEM_JSON.into()));
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let p = ui.flat("Problem: the old disks' layout isn't here", 0);
    assert!(p.contains("carries no disk layout") && p.contains("This backup holds none of its own") && p.contains("choose a newer backup"), "{p}");
    assert!(!p.contains("can't take it from the backup yet"), "{p}");
}

/// lovelace's backups with the second newest (3be04d2a, 21 Nov 01:00 UTC)
/// tagged `bko-unchecked` (open question 22).
fn snapshots_one_unchecked() -> Vec<u8> {
    let s = String::from_utf8(fixture("rustic/lovelace/02-snapshots/stdout")).unwrap();
    let at = s.match_indices("\"tags\": []").nth(1).unwrap().0;
    let mut out = s.clone();
    out.replace_range(at..at + "\"tags\": []".len(), "\"tags\": [\"weekly\", \"bko-unchecked\"]");
    out.into_bytes()
}

/// stick-three's stick document with lovelace's `layouts_since` SINCE.
fn stick_since(since: &str) -> String {
    let mut v = crate::json::parse(&String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap()).unwrap();
    v.at_mut(&["machines", "0"]).unwrap().put("layouts_since", since);
    v.compact() + "\n"
}

/// stick-three's stick document with lovelace's `layouts_since` null, as a
/// bko-holt from 26a79e4a sends it when system.json has none.
fn stick_since_null() -> String {
    let mut v = crate::json::parse(&String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap()).unwrap();
    v.at_mut(&["machines", "0"]).unwrap().put("layouts_since", crate::json::Value::Null);
    v.compact() + "\n"
}

#[test]
fn an_unchecked_backup_is_marked_and_never_planned_from_the_sticks() {
    // Open question 22: Snapshot marks it; it holds no system.json, and
    // that is a problem screen, never the stick's copy.  Back: the newest,
    // which holds its own.
    let own = String::from_utf8(fixture("scenarios/stick-layouts/03-copy/out")).unwrap();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.version = Some(version_with_snapshot_layouts());
        f.copy = Some((0, copy_with_headers(0)));
        f.snaplayout = Some(SnapAns::Says(1, NO_SYSTEM_JSON.into()));
        f.snapshots = Some(snapshots_one_unchecked());
    });
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(1), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let snap = ui.text("Which backup?", 0);
    // The newest is checked: no row that chooses nothing (open question
    // 28), the focus on the newest as ever.
    assert!(snap.contains("(*) 22 Nov 2026 02:00 UTC+01:00    61.2 GB   newest       a7f3c901"), "{snap}");
    assert!(snap.contains("( ) 21 Nov 2026 02:00 UTC+01:00    61.0 GB   unchecked    3be04d2a"), "{snap}");
    assert!(!snap.contains(s::NONE_ROW), "{snap}");
    let flat = ui.flat("Which backup?", 0);
    assert!(flat.contains("\"unchecked\": the check after that backup failed."), "{flat}");
    assert!(flat.contains("The newest is usually the one you want."), "{flat}");
    let p = ui.flat("Problem: this backup's layout is missing", 0);
    assert!(p.contains("It is marked unchecked") && p.contains("isn't used for this backup") && p.contains("choose another backup"), "{p}");
    let r = ran(&t);
    assert!(r.iter().any(|l| l.contains(" snapshot-layout ")), "{r:#?}");
    assert!(!r.iter().any(|l| l.contains("stick --copy") || l.contains("bko-holt load")), "never the stick's copy: {r:#?}");
    assert!(t.app.layout.is_none());
    // The same list, the newest chosen: its own layout, as ever.
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.version = Some(version_with_snapshot_layouts());
        f.copy = Some((0, copy_with_headers(0)));
        f.snaplayout = Some(SnapAns::Own(own.clone().into_bytes(), 0));
        f.snapshots = Some(snapshots_one_unchecked());
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[P, Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(t.app.layout_own, "{:?}", ui.titles());
    // No backup unchecked: no line under the list.
    let mut t = tt("stick-three", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(!ui.flat("Which backup?", 0).contains("unchecked"));
}

/// lovelace's backups, the first KEEP of them, the newest tagged
/// `bko-unchecked` (open question 28).
fn snapshots_newest_unchecked(keep: usize) -> Vec<u8> {
    use crate::json::Value;
    let mut v = crate::json::parse(&String::from_utf8(fixture("rustic/lovelace/02-snapshots/stdout")).unwrap()).unwrap();
    let snaps = v.at_mut(&["0", "snapshots"]).and_then(Value::as_array_mut).unwrap();
    snaps.truncate(keep);
    snaps[0].put("tags", Value::Arr(vec![Value::Str("bko-unchecked".into())]));
    (v.pretty() + "\n").into_bytes()
}

#[test]
fn a_newest_unchecked_backup_gets_a_row_that_chooses_nothing() {
    // Open question 28, the user's design: the first row "(none: choose a
    // backup)" takes the focus; OK there chooses nothing and says to pick
    // one; every backup stays listed and can be chosen, the newest too.
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.snapshots = Some(snapshots_newest_unchecked(14)));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), Pick(1), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password", "Which backup?", "Which backup?", "Where each disk goes"]);
    let snap = ui.text("Which backup?", 0);
    assert!(snap.contains("(*) (none: choose a backup)"), "{snap}");
    assert!(snap.contains("( ) 22 Nov 2026 02:00 UTC+01:00    61.2 GB   unchecked    a7f3c901"), "{snap}");
    assert!(snap.contains("( ) 21 Nov 2026 02:00 UTC+01:00    61.0 GB                3be04d2a"), "{snap}");
    let flat = ui.flat("Which backup?", 0);
    assert!(flat.contains("The newest is marked unchecked, so none is chosen for you.") && !flat.contains("usually the one you want"), "{flat}");
    assert!(flat.contains("\"unchecked\": the check after that backup failed."), "{flat}");
    // OK on the row: the same screen, its why under the list; nothing chosen.
    let n = ui.notice("Which backup?", 0);
    assert!(n.contains("(*) (none: choose a backup)") && n.contains("This row chooses no backup.  Pick one of the backups under it."), "{n}");
    // Asked again, the focus on the row once more; the second row is the newest.
    assert!(ui.text("Which backup?", 1).contains("(*) (none: choose a backup)"));
    assert_eq!(t.app.snap.as_deref().map(|s| &s[..8]), Some("a7f3c901"));
    ui.golden("Which backup?", 0, "snapshot-unchecked");
    ui.notice_golden("Which backup?", 0, "snapshot-none-chosen");
    // The second newest chosen: the row's offset is taken off.
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.snapshots = Some(snapshots_newest_unchecked(14)));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(2), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password", "Which backup?", "Where each disk goes"]);
    assert_eq!(t.app.snap.as_deref().map(|s| &s[..8]), Some("3be04d2a"));
}

#[test]
fn a_lone_unchecked_backup_gets_the_row_too() {
    // Only one backup, and it unchecked: the row still comes first.
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.snapshots = Some(snapshots_newest_unchecked(1)));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), Pick(1), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let snap = ui.text("Which backup?", 0);
    assert!(snap.contains("(*) (none: choose a backup)"), "{snap}");
    assert!(snap.contains("( ) 22 Nov 2026 02:00 UTC+01:00    61.2 GB   unchecked    a7f3c901"), "{snap}");
    assert!(!snap.contains("3be04d2a") && !snap.contains("more below"), "{snap}");
    assert!(ui.notice("Which backup?", 0).contains("This row chooses no backup."));
    assert_eq!(ui.titles().last().map(String::as_str), Some("Where each disk goes"));
    assert_eq!(t.app.snap.as_deref().map(|s| &s[..8]), Some("a7f3c901"));
}

#[test]
fn plain_mode_says_the_row_chooses_nothing() {
    // Open question 28 in plain mode: the row is 1), the newest 2).
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.snapshots = Some(snapshots_newest_unchecked(3)));
    let mut pl = Plain::new(FakeLine::typed("1\ncorrect horse\n1\n2\n"), Lines::Utf8);
    t.app.run(&mut pl);
    let out = pl.into_line().out;
    assert!(out.contains("  1) (none: choose a backup)\n  2) 22 Nov 2026 02:00 UTC+01:00    61.2 GB   unchecked    a7f3c901"), "{out}");
    assert!(out.contains("Choose [1-4, b]: This row chooses no backup.  Pick one of the backups under it.\nWhich backup?"), "{out}");
    assert_eq!(t.app.snap.as_deref().map(|s| &s[..8]), Some("a7f3c901"));
    let at = out.find("Which backup?").unwrap();
    let end = out.find("Planning").unwrap_or(out.len());
    golden("tests/screens/app-plain-snapshot-unchecked.txt", &out[at..end]);
}

/// lovelace's backups, the I-th tagged TAGS.
fn snapshots_tagged(tagged: &[(usize, &[&str])]) -> Vec<u8> {
    use crate::json::Value;
    let mut v = crate::json::parse(&String::from_utf8(fixture("rustic/lovelace/02-snapshots/stdout")).unwrap()).unwrap();
    let snaps = v.at_mut(&["0", "snapshots"]).and_then(Value::as_array_mut).unwrap();
    for (i, tags) in tagged {
        snaps[*i].put("tags", Value::Arr(tags.iter().map(|t| Value::Str((*t).into())).collect()));
    }
    (v.pretty() + "\n").into_bytes()
}

#[test]
fn a_backup_that_lacks_something_is_marked_and_agreed_to_first() {
    let tags: &[(usize, &[&str])] = &[(0, &["partial:3", "excluded:/home"]), (1, &["degraded:md0"]), (2, &["bko-unchecked", "partial:1"])];
    let app = || t_with("stick-three", "lovelace", LINUX, false, |f| f.snapshots = Some(snapshots_tagged(tags)));
    let first = [Pick(0), Sec(PASSWORD.to_vec()), P, P];
    // The newest: marked in "newest"'s place and still chosen first; No
    // goes back to the list, nothing chosen.
    let mut t = app();
    let mut ui = Shots::new(script(&[&start(), &first, &[Pick(0), Reply::No, Pick(0), Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles()[2..], ["Which backup?", s::GAPS_TITLE, "Which backup?", s::GAPS_TITLE, "Which backup?"]);
    assert!(t.app.snap.is_none());
    let snap = ui.text("Which backup?", 0);
    assert!(snap.contains("(*) 22 Nov 2026 02:00 UTC+01:00    61.2 GB   incomplete   a7f3c901"), "{snap}");
    assert!(snap.contains("( ) 21 Nov 2026 02:00 UTC+01:00    61.0 GB   degraded     3be04d2a"), "{snap}");
    assert!(snap.contains("( ) 20 Nov 2026 02:00 UTC+01:00    60.9 GB   unchecked    d1185e77"), "{snap}");
    assert!(ui.flat("Which backup?", 0).contains(s::MARKED_AFTER), "{snap}");
    let gaps = ui.flat(s::GAPS_TITLE, 0);
    for want in ["The backup of 22 Nov 2026 02:00 UTC+01:00:", "whole when it was made: 3.", "so empty after a restore: /home.", "Choosing it erases nothing yet.", "< Use this backup >", "< Choose another >"] {
        assert!(gaps.contains(want), "{want}: {gaps}");
    }
    ui.golden("Which backup?", 0, "snapshot-incomplete");
    ui.golden(s::GAPS_TITLE, 0, "backup-gaps");
    // Yes: on to Disks.  Back and the same backup: not asked again;
    // another one that lacks something: asked.
    let mut t = app();
    let mut ui = Shots::new(script(&[&start(), &first, &[Pick(0), Reply::Yes, P, Back, Pick(0), P, Back, Pick(1), Reply::Yes, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let disks = "Where each disk goes";
    assert_eq!(ui.titles()[2..], ["Which backup?", s::GAPS_TITLE, disks, "Which backup?", disks, "Which backup?", s::GAPS_TITLE, disks]);
    assert!(ui.flat(s::GAPS_TITLE, 1).contains("\"Restore this PC\" in the stick's boot menu can make it whole."), "{}", ui.text(s::GAPS_TITLE, 1));
    assert_eq!(t.app.snap.as_deref().map(|s| &s[..8]), Some("3be04d2a"));
    // A backup that lacks nothing: no question, no line.
    let mut t = app();
    let mut ui = Shots::new(script(&[&start(), &first, &[Pick(3), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles()[2..], ["Which backup?", disks]);
    let mut t = tt("stick-three", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &first, &[Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(!ui.flat("Which backup?", 0).contains("incomplete"));
}

#[test]
fn a_question_with_every_gap_fits_its_screen() {
    let long = format!("excluded:/{}", "x".repeat(200));
    let tags: &[&str] = &["partial:18446744073709551615", &long, &long, &long, &long, "degraded:md0", "degraded:tank", "restore-refused"];
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.snapshots = Some(snapshots_tagged(&[(0, tags)])));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let flat = ui.flat(s::GAPS_TITLE, 0);
    for want in ["The backup of", "and 1 more.", "md0 and tank.", "stops and says why.", "Use this backup all the same?", "< Choose another >"] {
        assert!(flat.contains(want), "{want}: {}", ui.text(s::GAPS_TITLE, 0));
    }
}

#[test]
fn plain_mode_asks_about_a_backup_that_lacks_something() {
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| f.snapshots = Some(snapshots_tagged(&[(0, &["excluded:/home"])])));
    let mut pl = Plain::new(FakeLine::typed("1\ncorrect horse\n1\nn\n1\ny\n"), Lines::Utf8);
    t.app.run(&mut pl);
    let out = pl.into_line().out;
    assert!(out.contains("  1) 22 Nov 2026 02:00 UTC+01:00    61.2 GB   incomplete   a7f3c901"), "{out}");
    assert_eq!(out.matches("so empty after a restore: /home.").count(), 2, "{out}");
    assert!(out.contains("y) use this backup") && out.contains("n) choose another"), "{out}");
    assert_eq!(t.app.snap.as_deref().map(|s| &s[..8]), Some("a7f3c901"));
}

#[test]
fn review_says_the_backup_is_incomplete_or_degraded() {
    for (tags, want) in [(&["excluded:/home", "degraded:md0"][..], "from the INCOMPLETE backup of 22 Nov 2026"), (&["degraded:md0"][..], "from the DEGRADED backup of 22 Nov 2026")] {
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
            f.disks = "app-lovelace".into();
            f.snapshots = Some(snapshots_tagged(&[(0, tags)]));
        });
        let pass = b"two words".to_vec();
        let mut ui = Shots::new(script(&[
            &start(),
            &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), Reply::Yes, P],
            &[Pick(0), Pick(0), Pick(0), P, B(B_DONE), P, P, Secrets(vec![pass.clone(), pass.clone()]), P, P, Reply::Quit],
        ]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let review = ui.flat("Ready to restore", 0);
        assert!(review.contains(want), "{review}");
    }
}

#[test]
fn a_backup_since_layouts_since_must_hold_its_own() {
    // Open question 22: the stick says lovelace's backups hold their own
    // layout since 21 Nov 00:00 UTC.  The newest (22 Nov) holds none: a
    // problem screen naming that time.  The 20 Nov one holds none: from
    // before, the stick's copy, as ever.
    let since = |snap: usize| {
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
            f.disks = "app-lovelace".into();
            f.version = Some(version_with_snapshot_layouts());
            f.copy = Some((0, copy_with_headers(0)));
            f.snaplayout = Some(SnapAns::Says(1, NO_SYSTEM_JSON.into()));
            f.stick = Some(stick_since("2026-11-21T00:00:00Z"));
        });
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(snap), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        (t, ui)
    };
    let (t, ui) = since(0);
    let p = ui.flat("Problem: this backup's layout is missing", 0);
    assert!(p.contains("though this machine's backups have kept one since 21 Nov 2026 00:00 UTC"), "{p}");
    assert!(!ran(&t).iter().any(|l| l.contains("stick --copy") || l.contains("bko-holt load")), "{:#?}", ran(&t));
    let (t, ui) = since(2);
    assert!(!ui.titles().iter().any(|x| x.starts_with("Problem")), "{:?}", ui.titles());
    assert!(t.app.layout.is_some() && !t.app.layout_own && t.app.layout_none_in_backup);
    // One the stick's bko-holt passed on, yet this can't read: every
    // backup must hold its own (fail closed).
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.version = Some(version_with_snapshot_layouts());
        f.copy = Some((0, copy_with_headers(0)));
        f.snaplayout = Some(SnapAns::Says(1, NO_SYSTEM_JSON.into()));
        f.stick = Some(stick_since("soon"));
    });
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(2), P, Reply::Quit]]));
    t.app.run(&mut ui);
    let p = ui.flat("Problem: this backup's layout is missing", 0);
    assert!(p.contains("since a time this stick can't read"), "{p}");
}

#[test]
fn a_bko_holt_without_layouts_since_says_it_cant_tell() {
    // Open question 32: a stick's bko-holt that doesn't list layouts_since
    // drops the time, so a backup that holds no layout may be one whose
    // check failed.  The stick's copy is still used (as before), and Disks
    // says it can't tell.  A row that has a time anyway (a bko-holt from
    // 26a79e4a, which passes it on unlisted) is judged by it as ever.
    let run = |stick: Option<String>, snap: usize| {
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
            f.disks = "app-lovelace".into();
            f.version = Some(version_without_since());
            f.copy = Some((0, copy_with_headers(0)));
            f.snaplayout = Some(SnapAns::Says(1, NO_SYSTEM_JSON.into()));
            f.stick = stick;
        });
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(snap), P, P, Reply::Quit]]));
        t.app.run(&mut ui);
        (t, ui)
    };
    let (t, ui) = run(None, 0);
    assert!(!t.app.holt_since && t.app.snapshot_layouts);
    assert!(t.app.layout.is_some() && !t.app.layout_own && t.app.layout_none_in_backup);
    assert!(ran(&t).iter().any(|l| l.contains("bko-holt load")), "{:#?}", ran(&t));
    let d = ui.flat("Where each disk goes", 0);
    assert!(d.contains("This backup holds no disk layout of its own: the stick's copy is used, written"), "{d}");
    assert!(d.contains("This stick's bko-holt can't say when this machine's backups began to keep one, so this backup may have been made since then and lost its own"), "{d}");
    assert!(!d.contains("it was made before backups kept one"), "{d}");
    // A time in the row: before it, the stick's copy with the usual words;
    // since it, the problem screen.
    let (t, ui) = run(Some(stick_since("2026-11-21T00:00:00Z")), 2);
    let d = ui.flat("Where each disk goes", 0);
    assert!(t.app.layout_none_in_backup && d.contains("(it was made before backups kept one)") && !d.contains("can't say"), "{d}");
    let (_, ui) = run(Some(stick_since("2026-11-21T00:00:00Z")), 0);
    assert!(ui.flat("Problem: this backup's layout is missing", 0).contains("since 21 Nov 2026 00:00 UTC"));
    // Review of open question 32: a row whose member is null is from a
    // bko-holt that passes the time on (from 26a79e4a), unlisted: it does
    // know there is none, so the usual words, not the unsure ones.
    let (t, ui) = run(Some(stick_since_null()), 0);
    let d = ui.flat("Where each disk goes", 0);
    assert!(!t.app.holt_since && t.app.layout_none_in_backup, "{d}");
    assert!(d.contains("(it was made before backups kept one)") && !d.contains("can't say"), "{d}");
}

#[test]
fn a_backup_at_layouts_since_itself_must_hold_its_own() {
    // Review of open question 22 (a default chosen): the second newest
    // backup's time is 21 Nov 01:00:02 UTC.  At that very second it is
    // "since" (the first snapshot that held its own has that time); one
    // second later it is from before, and the stick's copy serves it.
    let at = |since: &str| {
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
            f.disks = "app-lovelace".into();
            f.version = Some(version_with_snapshot_layouts());
            f.copy = Some((0, copy_with_headers(0)));
            f.snaplayout = Some(SnapAns::Says(1, NO_SYSTEM_JSON.into()));
            f.stick = Some(stick_since(since));
        });
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(1), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        (t, ui)
    };
    let (t, ui) = at("2026-11-21T01:00:02Z");
    let p = ui.flat("Problem: this backup's layout is missing", 0);
    assert!(p.contains("since 21 Nov 2026 01:00 UTC"), "{p}");
    assert!(!ran(&t).iter().any(|l| l.contains("stick --copy") || l.contains("bko-holt load")), "{:#?}", ran(&t));
    let (t, ui) = at("2026-11-21T01:00:03Z");
    assert!(!ui.titles().iter().any(|x| x.starts_with("Problem")), "{:?}", ui.titles());
    assert!(t.app.layout.is_some() && !t.app.layout_own && t.app.layout_none_in_backup);
}

#[test]
fn a_backup_layout_unlike_the_sticks_says_so() {
    // The snapshot's own layout isn't the stick's copy: the backup's is
    // used, and Disks says so.  The same, but unasked (a bko-holt without
    // snapshot_layout): a mismatch's words don't say the backup holds none.
    let stick = String::from_utf8(fixture("scenarios/stick-layouts/03-copy/out")).unwrap();
    let own = stick.replacen("\"hostname\": \"host-1\"", "\"hostname\": \"host-1-older\"", 1);
    assert_ne!(own, stick);
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.version = Some(version_with_snapshot_layouts());
        f.copy = Some((0, copy_with_headers(0)));
        f.snaplayout = Some(SnapAns::Own(own.clone().into_bytes(), 0));
    });
    let mut ui = Shots::new(script(&[&to_disks(), &[P, Reply::Quit]]));
    t.app.run(&mut ui);
    assert!(t.app.layout_own && fs::read(t.app.layout.clone().unwrap()).unwrap() == own.as_bytes());
    let d = ui.flat("Where each disk goes", 0);
    assert!(d.contains("This backup's disk layout differs from the stick's copy; the backup's is used."), "{d}");
    assert!(!t.app.session.path("stick-layout.json").exists());
    // Unasked: the stick's copy; its mismatch doesn't say the backup holds none.
    let mismatch = "{\"format\":\"bko-holt-error\",\"schema\":1,\"version\":\"VERSION\",\"generated\":\"2026-11-26T10:00:00Z\",\"dry_run\":false,\"exit\":1,\"code\":\"header_mismatch\",\"text\":\"bko-holt luks-headers: vda5's LUKS2 header isn't the header the dump kept\"}\n";
    let version = crate::json::parse(&String::from_utf8(fixture("scenarios/stick-three/01-version/stdout")).unwrap()).unwrap().get_str("version").unwrap().to_string();
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-lovelace".into();
        f.copy = Some((0, copy_with_headers(2)));
        f.luks = Some(Luks::Says(1, mismatch.replace("VERSION", &version)));
    });
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(1), P, Reply::Quit]]));
    t.app.run(&mut ui);
    let p = ui.flat("Problem: the encryption headers couldn't be fetched", 0);
    assert!(p.contains("this bko-holt can't read a backup's own") && !p.contains("holds no layout of its own"), "{p}");
}

#[test]
fn a_snapshot_layout_that_cant_be_had_stops_on_disks() {
    // Never the stick's copy for any other failure: bko-holt's words, Try
    // again, Back; nothing planned, nothing left.
    let layout = fixture("scenarios/stick-layouts/03-copy/out");
    let failed = "{\"format\":\"bko-holt-error\",\"schema\":1,\"version\":\"VERSION\",\"generated\":\"2026-11-26T10:00:00Z\",\"dry_run\":false,\"exit\":1,\"code\":\"system_fetch_failed\",\"text\":\"bko-holt snapshot-layout: snapshot a7f3c901's /.bko-holt/system.json couldn't be read: rustic-bko exited 1: The password that has been entered, seems to be incorrect.\"}\n";
    let other = "{\"format\":\"bko-holt-snapshot-layout\",\"schema\":1,\"version\":\"VERSION\",\"generated\":\"2026-11-26T10:00:00Z\",\"dry_run\":false,\"snapshot\":\"a7f3c901\",\"from\":\"a7f3c901:/.bko-holt/system.json\",\"install_id\":\"1c2d3e4f-5a6b-4c7d-8e9f-a0b1c2d3e4f5\",\"sequence\":1,\"written\":null,\"out\":\"/x\",\"bytes\":1,\"sha256\":\"ab\",\"system_sha256\":\"cd\",\"luks_headers\":0}\n";
    for (ans, words) in [
        (SnapAns::Says(1, failed.into()), "seems to be incorrect"),
        (SnapAns::Odd(layout.clone(), other.into()), super::strings::SNAP_LAYOUT_NOT_WRITTEN),
    ] {
        let mut t = snaplayout_t(ans, None);
        let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, P, Pick(0), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let p = ui.flat("Problem: this backup's layout couldn't be read", 0);
        assert!(p.contains("bko-holt was asked for the layout this backup holds, and said:") && p.contains(words), "{p}");
        assert!(!p.contains("bko-holt snapshot-layout:"), "bko-holt named once: {p}");
        let r = ran(&t);
        assert!(!r.iter().any(|l| l.contains("stick --copy") || l.contains("bko-holt load")), "{r:#?}");
        assert!(!t.app.session.path("layout.json").exists() && t.app.layout.is_none(), "nothing left");
    }
}

// ---- Why a stick holds no layout (holt-json.md's open question 18) ----

/// stick-left-out's recorded stick document (a bko-holt that writes each
/// row's `layout`).
fn left_out_doc() -> String {
    String::from_utf8(fixture("scenarios/stick-left-out/02-stick/stdout")).unwrap()
}

/// stick-left-out's recorded row I's `layout`, as compact JSON.
fn left_out_layout(i: usize) -> String {
    let v = crate::json::parse(&left_out_doc()).unwrap();
    v.arr_at(&["machines"])[i].get("layout").unwrap().compact()
}

/// stick-three's stick document, its lovelace carrying LAYOUT as its
/// row's `layout`.
fn stick_three_with(layout: &str) -> String {
    let doc = String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap();
    let hint = "\"password_hint\":\"the boat's name, then the year we moved\"}";
    assert!(doc.contains(hint) && !doc.contains("\"layout\""), "{doc}");
    doc.replacen(hint, &format!("\"password_hint\":\"the boat's name, then the year we moved\",\"layout\":{layout}}}"), 1)
}

#[test]
fn a_machine_whose_stick_holds_no_layout_is_said_before_the_password() {
    use super::stick::OnStick;
    use super::strings as st;
    // The rows as bko-holt recorded them: present, left out (each code,
    // its size), none.
    let doc = crate::json::parse(&left_out_doc()).unwrap();
    let sticks = super::stick::read(&doc, None).unwrap();
    let got: Vec<OnStick> = sticks.machines.iter().map(|m| m.layout.clone()).collect();
    assert_eq!(
        got,
        [
            OnStick::Present,
            OnStick::LeftOut { code: Some("stick_full"), bytes: Some(20 << 20) },
            OnStick::LeftOut { code: Some("system_too_big"), bytes: Some(70 << 20) },
            OnStick::None
        ]
    );
    assert!(sticks.machines.iter().all(super::stick::Machine::ok), "each can be chosen: the backup may hold its layout");
    // A machine whose stick holds its layout: straight on to the password.
    let mut t = tt("stick-left-out", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password"]);
    // Each other reason: the notice, with the advice for it alone.  Back
    // stays on Machine, the focus on the machine picked; Go on goes to the
    // password.
    for (i, says, advice, never) in [
        (1, "as the stick had no room for it at the machine's last backup (with it, the file was 20.0 MiB)", "make room on the stick, or write a newer image to it", "No stick can hold it"),
        (2, "as with it the file was 70.0 MiB, more than a stick's bko-holt reads", "No stick can hold it, so room on this one won't help", "make room"),
        (3, "the file this stick keeps for it (its system.json) carries none, and doesn't say why", "back it up again with this stick plugged in", "make room"),
    ] {
        let mut t = tt("stick-left-out", "lovelace");
        let mut ui = Shots::new(script(&[&start(), &[Pick(i), Back, Pick(i), P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        assert_eq!(ui.titles(), ["Which machine is this?", st::NO_LAYOUT_NOTICE_TITLE, "Which machine is this?", st::NO_LAYOUT_NOTICE_TITLE, "The backup password"]);
        let p = ui.flat(st::NO_LAYOUT_NOTICE_TITLE, 0);
        let name = ["lovelace", "babbage", "hopper", "turing"][i];
        assert!(p.contains(&format!("This stick holds no disk layout for {name}: the")) || p.contains(&format!("This stick holds no disk layout for {name}: its")), "{p}");
        assert!(p.contains(says) && p.contains(advice) && !p.contains(never), "{i}: {p}");
        // This bko-holt reads a backup's own layout (open question 15).
        assert!(p.contains("bko-rescue reads it from the backup you choose"), "{p}");
        // Too big for any stick: another stick is never offered.
        assert!(i != 2 || !p.contains("stick that holds"), "{p}");
        // Back kept the pick: Machine again, its focus on that row.
        let again = ui.text("Which machine is this?", 1);
        assert!(again.contains(&format!("(*) {name}")), "{again}");
        assert_eq!(t.app.machine, Some(i), "chosen once Go on is pressed");
        assert!(!ran(&t).iter().any(|l| l.contains("stick --copy") || l.contains("rustic")), "nothing more is asked before the password: {:?}", ran(&t));
    }
    // A bko-holt that can't read a backup's own layout: this stick can't
    // restore the machine's disks, and the words say so.
    let mut t = t_with("stick-left-out", "lovelace", LINUX, false, |f| {
        f.version = Some(String::from_utf8(fixture("scenarios/stick-three/01-version/stdout")).unwrap());
    });
    let mut ui = Shots::new(script(&[&start(), &[Pick(1), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let p = ui.flat(st::NO_LAYOUT_NOTICE_TITLE, 0);
    assert!(p.contains("can't read a backup's own layout, so this stick can't restore this machine's disks") && !p.contains("reads it from the backup you choose"), "{p}");
    assert!(p.contains("Restore with another stick that holds its layout"), "{p}");
    // Too big for any stick: a newer image, never another stick.
    let mut t = t_with("stick-left-out", "lovelace", LINUX, false, |f| {
        f.version = Some(String::from_utf8(fixture("scenarios/stick-three/01-version/stdout")).unwrap());
    });
    let mut ui = Shots::new(script(&[&start(), &[Pick(2), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let p = ui.flat(st::NO_LAYOUT_NOTICE_TITLE, 0);
    assert!(p.contains("Restore with a stick that has a newer image: its bko-holt reads the layout from the backup you choose") && p.contains("No stick can hold it") && !p.contains("stick that holds"), "{p}");
    // An older bko-holt's rows say nothing of it: no notice (stick-three).
    let mut t = tt("stick-three", "lovelace");
    let mut ui = Shots::new(script(&[&start(), &[Pick(1), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password"]);
}

#[test]
fn disks_gives_the_advice_for_the_reason_the_stick_said() {
    use super::strings as st;
    // The stick's row says why (open question 18), so Disks' what-to-do
    // gives that reason's advice, not "if bko-holt's words say".
    let copy = |n: &str| String::from_utf8(fixture(&format!("scenarios/stick-left-out/{n}/stdout"))).unwrap();
    let notice_to_disks = script(&[&start(), &[Pick(0), P, Sec(PASSWORD.to_vec()), P, P, Pick(0), P]]);
    // Too big for any stick (row 2): the first words never offer another
    // stick (open question 18's review).
    for (row, call, advice, never, on_stick, in_backup) in [
        (1, "03-copy-stick-full", st::ADVICE_ROOM, st::ADVICE_TOO_BIG, st::NO_LAYOUT_ON_STICK_FIRST, st::NO_LAYOUT_IN_BACKUP_FIRST),
        (2, "04-copy-too-big", st::ADVICE_TOO_BIG, "stick that holds", st::NO_LAYOUT_ON_STICK_FIRST_TOO_BIG, st::NO_LAYOUT_IN_BACKUP_FIRST_TOO_BIG),
        (3, "05-copy-none", st::ADVICE_NONE, "make room", st::NO_LAYOUT_ON_STICK_FIRST, st::NO_LAYOUT_IN_BACKUP_FIRST),
    ] {
        let (stick, refusal) = (stick_three_with(&left_out_layout(row)), copy(call));
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
            f.disks = "app-lovelace".into();
            f.stick = Some(stick.clone());
            f.copy = Some((1, refusal.clone()));
        });
        let mut ui = Shots::new(script(&[&notice_to_disks, &[Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let p = ui.flat("Problem: the old disks' layout isn't here", 0);
        let flat = |x: &str| x.replace("  ", " ");
        assert!(p.contains(&flat(on_stick)) && p.contains(&flat(advice)), "{row}: {p}");
        assert!(!p.contains("If bko-holt's words say") && !p.contains(never), "{row}: {p}");
        assert!(t.app.layout.is_none() && !ran(&t).iter().any(|l| l.contains("bko-holt load")), "no plan without a layout");
        // The backup asked, and holding none of its own: its own first words.
        let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
            f.disks = "app-lovelace".into();
            f.stick = Some(stick.clone());
            f.copy = Some((1, refusal.clone()));
            f.version = Some(version_with_snapshot_layouts());
            f.snaplayout = Some(SnapAns::Says(1, NO_SYSTEM_JSON.into()));
        });
        let mut ui = Shots::new(script(&[&notice_to_disks, &[Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let p = ui.flat("Problem: the old disks' layout isn't here", 0);
        assert!(p.contains("This backup holds none of its own") && p.contains(&flat(in_backup)) && p.contains(&flat(advice)), "{row}: {p}");
        assert!(!p.contains("If bko-holt's words say") && !p.contains(never), "{row}: {p}");
    }
}

/// bko-holt refuses a NAME given again with another file (ext-audit 013):
/// a name in two key groups goes once, with the first group's file.
#[test]
fn full_load_gives_each_key_name_once() {
    let mut t = tt("stick-three", "lovelace");
    let dir = t.base.0.clone();
    let (a, b) = (dir.join("k0"), dir.join("k1"));
    t.app.layout = Some(dir.join("system.json"));
    t.app.keys = vec![
        ("cryptroot".into(), vec!["ubuntu-data-enc".into(), "cryptroot".into()], a.clone()),
        ("cryptsrv".into(), vec!["cryptsrv".into(), "ubuntu-data-enc".into()], b.clone()),
    ];
    let l = t.app.full_load(holt_args::Stage::Plan, true).unwrap();
    assert_eq!(
        l.key_files,
        vec![("ubuntu-data-enc".to_string(), a.clone()), ("cryptroot".to_string(), a), ("cryptsrv".to_string(), b)]
    );
}

// ---- Files waiting for the stick (docs/design/rescue-ram.md, L2, L4) ----

const LOG_REL: &str = "backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/restore-logs/20261123T142630Z.log.gz";
const REPORT_REL: &str = "backotter/reports/bko-report-20261123-142630.txt";

/// The copy made at boot's source.json: the stick's serial 3F2A-9C71.
const SOURCE_JSON: &str = r#"{"format": "backotter-config-copy", "schema": 1, "partuuid": "0a1b2c3d-0000-4000-8000-000000000003", "fat_serial": "3F2A-9C71", "label": "BACKOTTER", "image_id": "6f1c2c1e-5b0e-4a51-9d8e-2a3c8f4e7b10", "copied": "2026-12-07T09:00:00Z", "complete": true, "left_out": []}"#;

fn the_stick(serial: &str) -> pending::FatId {
    pending::FatId { serial: serial.into(), labels: vec!["BACKOTTER".into()] }
}

/// A Linux app run from RAM with its stick pulled: the copy made at boot
/// (serial 3F2A-9C71), a restore log and a report waiting for the stick,
/// and the partitions PARTS plugged in.
fn waiting_t(parts: Vec<(&str, pending::FatId)>) -> T {
    let t = tt("stick-three", "lovelace");
    {
        let mut s = t.seen.borrow_mut();
        s.source = Some(SOURCE_JSON.into());
        s.parts = parts.into_iter().map(|(d, id)| (PathBuf::from(d), id)).collect();
    }
    // As keep_pending makes them: folders of ours, 0700.
    for (rel, body) in [(LOG_REL, "gzip:the log"), (REPORT_REL, "the report")] {
        let p = t.base.0.join("pending").join(rel);
        fs::DirBuilder::new().recursive(true).mode(0o700).create(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
    }
    t
}

fn mounts(t: &T) -> Vec<String> {
    ran(t).into_iter().filter(|l| l.starts_with("/fake/bin/mount ") || l.starts_with("/fake/bin/umount ")).collect()
}

#[test]
fn the_stick_back_saves_the_files_waiting_for_it() {
    // The stick comes back as sdd: offered once, saved on yes, each at its
    // own path; a report of the same name already there is kept, the new
    // one beside it as -1.  The waiting copies go once it is unmounted.
    let mut t = waiting_t(vec![("/dev/sda1", pending::FatId { serial: "AAAA-BBBB".into(), labels: vec!["EFI".into()] }), ("/dev/sdd3", the_stick("3F2A-9C71"))]);
    let mnt = t.app.session.path("pending-mnt");
    fs::DirBuilder::new().recursive(true).mode(0o700).create(mnt.join("backotter/reports")).unwrap();
    fs::write(mnt.join(REPORT_REL), "an older report").unwrap();
    let mut ui = Shots::new(script(&[&start(), &[Reply::Yes, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let ask = ui.flat("The stick is back", 0);
    assert!(ask.contains("plugged in again (/dev/sdd3)") && ask.contains("2 files made while it was out"), "{ask}");
    assert!(ask.contains("Save 2 files to the stick") && ask.contains("Not now"), "{ask}");
    let stick = t.base.0.join("stick");
    assert_eq!(fs::read_to_string(stick.join(LOG_REL)).unwrap(), "gzip:the log");
    assert_eq!(fs::read_to_string(stick.join(REPORT_REL)).unwrap(), "an older report");
    assert_eq!(fs::read_to_string(stick.join("backotter/reports/bko-report-20261123-142630-1.txt")).unwrap(), "the report");
    let saved = ui.flat("Saved on the stick", 0);
    assert!(saved.contains("2 files saved on the stick") && saved.contains("-1.txt"), "{saved}");
    // Mounted read-write, the one partition, then unmounted; nothing waits.
    let m = mounts(&t);
    assert_eq!(m.len(), 2, "{m:?}");
    assert!(m[0].starts_with("/fake/bin/mount -t vfat -o rw,nosuid,nodev,noexec /dev/sdd3 "), "{m:?}");
    assert!(m[1].starts_with("/fake/bin/umount "), "{m:?}");
    assert!(pending::waiting(&t.base.0.join("pending")).is_empty());
    assert!(!t.base.0.join("pending/backotter").exists());
    // No temporary file left on the stick.
    assert!(!fs::read_dir(stick.join("backotter/reports")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with('.')));
}

#[test]
fn another_stick_is_never_written() {
    // A BACKOTTER partition with another serial: a notice, once while it is
    // in, nothing mounted, the files still waiting.
    let mut t = waiting_t(vec![("/dev/sdd3", the_stick("1111-2222"))]);
    let mut ui = Shots::new(script(&[&start(), &[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let n = ui.flat("Another stick", 0);
    assert!(n.contains("(/dev/sdd3)") && n.contains("its serial is 1111-2222, and that one's is 3F2A-9C71") && n.contains("Nothing is written to it"), "{n}");
    assert!(mounts(&t).is_empty());
    assert_eq!(pending::waiting(&t.base.0.join("pending")).len(), 2);
    // Looked for again: not told again while it stays in.
    t.app.watch.last = None;
    let mut s = Scripted::new(Vec::new());
    assert!(t.app.stick_back(&mut s).is_none());
    assert!(s.asked.is_empty());
    // Two partitions with the stick's serial: neither is written.
    let mut t = waiting_t(vec![("/dev/sdd3", the_stick("3F2A-9C71")), ("/dev/sde3", the_stick("3f2a-9c71"))]);
    t.app.step = Step::Machine;
    let mut s = Scripted::new(vec![P]);
    assert!(t.app.stick_back(&mut s).is_none());
    assert_eq!(s.asked, [("message", "Two sticks alike".to_string())]);
    assert!(mounts(&t).is_empty());
}

#[test]
fn a_mount_or_unmount_that_fails_keeps_the_files() {
    for umount in [false, true] {
        let mut t = waiting_t(vec![("/dev/sdd3", the_stick("3F2A-9C71"))]);
        if umount {
            t.seen.borrow_mut().umount_fails = true;
        } else {
            t.seen.borrow_mut().mount_fails = true;
        }
        let mut ui = Shots::new(script(&[&start(), &[Reply::Yes, P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        let text = ui.flat("Not all saved on the stick", 0);
        if umount {
            assert!(text.contains("couldn't be unmounted: umount: /x: target is busy.") && text.contains("are kept"), "{text}");
        } else {
            assert!(text.contains("couldn't be mounted: mount: /x: can't read superblock") && text.contains("Nothing was saved"), "{text}");
        }
        // Every waiting copy kept, as it was.
        let w: Vec<String> = pending::waiting(&t.base.0.join("pending")).into_iter().map(|w| w.rel).collect();
        assert_eq!(w, [LOG_REL, REPORT_REL], "umount fails: {umount}");
        assert_eq!(fs::read_to_string(t.base.0.join("pending").join(REPORT_REL)).unwrap(), "the report");
    }
}

#[test]
fn offered_once_each_time_the_stick_is_plugged_in() {
    let mut t = waiting_t(vec![("/dev/sdd3", the_stick("3F2A-9C71"))]);
    t.app.step = Step::Machine;
    // Not now: not asked again while it stays in, nor within 5 s.
    let mut s = Scripted::new(vec![Reply::No]);
    assert!(t.app.stick_back(&mut s).is_none());
    assert_eq!(s.asked, [("yes_no", "The stick is back".to_string())]);
    let mut s = Scripted::new(Vec::new());
    assert!(t.app.stick_back(&mut s).is_none(), "within 5 s: not looked for");
    t.app.watch.last = None;
    assert!(t.app.stick_back(&mut s).is_none());
    assert!(s.asked.is_empty());
    // Pulled, then plugged in again: asked again, and saved.
    t.seen.borrow_mut().parts.clear();
    t.app.watch.last = None;
    assert!(t.app.stick_back(&mut s).is_none());
    t.seen.borrow_mut().parts.push((PathBuf::from("/dev/sdf3"), the_stick("3F2A-9C71")));
    t.app.watch.last = None;
    let mut s = Scripted::new(vec![Reply::Yes, P]);
    assert!(t.app.stick_back(&mut s).is_none());
    assert_eq!(s.asked.len(), 2);
    assert!(pending::waiting(&t.base.0.join("pending")).is_empty());
    assert!(mounts(&t)[0].contains(" /dev/sdf3 "));
    // A Shell answered there is the app's to act on.
    let mut t = waiting_t(vec![("/dev/sdd3", the_stick("3F2A-9C71"))]);
    t.app.step = Step::Machine;
    let mut s = Scripted::new(vec![Reply::Shell]);
    assert_eq!(t.app.stick_back(&mut s), Some(Go::Shell));
    // A dry run, or no record of the stick: nothing asked.
    let mut t = waiting_t(vec![("/dev/sdd3", the_stick("3F2A-9C71"))]);
    t.seen.borrow_mut().source = None;
    let mut s = Scripted::new(Vec::new());
    assert!(t.app.stick_back(&mut s).is_none());
    let mut t = t_with("stick-three", "lovelace", LINUX, true, |_| {});
    t.seen.borrow_mut().parts.push((PathBuf::from("/dev/sdd3"), the_stick("3F2A-9C71")));
    t.seen.borrow_mut().source = Some(SOURCE_JSON.into());
    let p = t.base.0.join("pending").join(REPORT_REL);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, "r").unwrap();
    assert!(t.app.stick_back(&mut s).is_none());
    assert!(s.asked.is_empty());
}

#[test]
fn save_pending_without_asking() {
    // bko-rescue --save-pending, the boot test's way in.
    let mut t = waiting_t(vec![("/dev/sdd3", the_stick("3F2A-9C71"))]);
    let (lines, code) = t.app.save_now();
    assert_eq!(code, 0, "{lines:?}");
    assert_eq!(lines, [format!("saved {LOG_REL} on /dev/sdd3"), format!("saved {REPORT_REL} on /dev/sdd3")]);
    assert_eq!(t.app.save_now(), (vec![format!("nothing waits in {}", t.base.0.join("pending").display())], 0));
    // Not plugged in, another stick only: 1, nothing written.
    let mut t = waiting_t(vec![("/dev/sdd3", the_stick("1111-2222"))]);
    let (lines, code) = t.app.save_now();
    assert_eq!(code, 1);
    assert!(lines[0].contains("isn't plugged in") && lines[1].contains("/dev/sdd3, serial 1111-2222: never written"), "{lines:?}");
    assert!(mounts(&t).is_empty());
}

#[test]
fn a_name_already_waiting_is_kept() {
    // The stick gone, two reports of one name: the second waits as -1
    // beside the first (L2; keep_pending's create_new failed before).
    let mut t = waiting_t(Vec::new());
    t.app.stick = Some(stick::Stick { state: "ok".into(), why: None, dev: None, from_ram_copy: true, fat_id: None, machines: Vec::new() });
    let f = t.base.0.join("bko-report-20261123-142630.txt");
    fs::write(&f, "the second").unwrap();
    let r = t.app.save_to_stick(&f);
    let why = r.unwrap_err();
    assert!(why.contains("a copy for it waits in") && why.ends_with("bko-report-20261123-142630-1.txt"), "{why}");
    assert_eq!(fs::read_to_string(t.base.0.join("pending").join(REPORT_REL)).unwrap(), "the report");
    assert_eq!(fs::read_to_string(t.base.0.join("pending/backotter/reports/bko-report-20261123-142630-1.txt")).unwrap(), "the second");
    // ... and the stick is looked for again before the next screen.
    assert!(t.app.watch.last.is_none());
}

#[test]
fn a_stale_partition_is_never_written() {
    // L4: read at start off /dev/sdc3 (serial 3F2A-9C71).  The stick
    // pulled and another disk named sdc since, with no copy made at boot:
    // nothing is mounted, the report waits for the stick.
    let mut t = tt("stick-three", "lovelace");
    t.seen.borrow_mut().parts.push((PathBuf::from("/dev/sdc3"), the_stick("3F2A-9C71")));
    t.seen.borrow_mut().exists.push(PathBuf::from("/dev/sdc3"));
    let mut ui = Shots::new(script(&[&start(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(t.app.stick.as_ref().and_then(|s| s.fat_id.clone()), Some(the_stick("3F2A-9C71")));
    let f = t.base.0.join("bko-report-20261123-142630.txt");
    fs::write(&f, "a report").unwrap();
    for other in [Some(pending::FatId { serial: "0123-4567".into(), labels: vec!["DATA".into()] }), None] {
        t.seen.borrow_mut().parts = other.into_iter().map(|id| (PathBuf::from("/dev/sdc3"), id)).collect();
        let why = t.app.save_to_stick(&f).unwrap_err();
        assert!(why.contains("isn't plugged in"), "{why}");
        assert!(mounts(&t).is_empty());
    }
    assert!(t.base.0.join("pending").join(REPORT_REL).is_file());
    // The same partition: written, as before.
    t.seen.borrow_mut().parts = vec![(PathBuf::from("/dev/sdc3"), the_stick("3F2A-9C71"))];
    let (on, _) = t.app.save_to_stick(&f).unwrap();
    assert_eq!(on, REPORT_REL);
    assert!(mounts(&t)[0].contains(" /dev/sdc3 "));
}

#[test]
fn a_stick_swapped_before_the_save_is_never_written() {
    // Offered for /dev/sdd3, then, while the question was up, another
    // stick took that name: checked again before the mount, nothing
    // mounted, every file still waiting.
    let mut t = waiting_t(vec![("/dev/sdd3", the_stick("3F2A-9C71"))]);
    t.seen.borrow_mut().parts = vec![(PathBuf::from("/dev/sdd3"), the_stick("1111-2222"))];
    let r = t.app.save_pending("/dev/sdd3");
    assert!(r.refused.as_deref().is_some_and(|w| w.contains("isn't the stick this system was started from")), "{r:?}");
    assert!(r.saved.is_empty() && !r.all());
    assert!(mounts(&t).is_empty());
    assert_eq!(pending::waiting(&t.base.0.join("pending")).len(), 2);
    // A copy of the stick plugged in beside it: neither written.
    t.seen.borrow_mut().parts = vec![(PathBuf::from("/dev/sdd3"), the_stick("3F2A-9C71")), (PathBuf::from("/dev/sde3"), the_stick("3F2A-9C71"))];
    assert!(t.app.save_pending("/dev/sdd3").refused.is_some());
    assert!(mounts(&t).is_empty());
    // Swapped between that check and the mount: what is mounted is read
    // again, unmounted unwritten.
    t.seen.borrow_mut().parts = vec![(PathBuf::from("/dev/sdd3"), the_stick("3F2A-9C71"))];
    t.seen.borrow_mut().parts_on_mount = Some(vec![(PathBuf::from("/dev/sdd3"), the_stick("1111-2222"))]);
    let r = t.app.save_pending("/dev/sdd3");
    assert!(r.refused.is_some() && r.unmount.is_none() && r.saved.is_empty(), "{r:?}");
    let m = mounts(&t);
    assert_eq!(m.len(), 2, "{m:?}");
    assert!(m[0].starts_with("/fake/bin/mount ") && m[1].starts_with("/fake/bin/umount "), "{m:?}");
    assert!(!t.base.0.join("stick/backotter/reports").exists());
    assert_eq!(pending::waiting(&t.base.0.join("pending")).len(), 2);
    // --save-pending says so, and fails.
    t.seen.borrow_mut().parts = vec![(PathBuf::from("/dev/sdd3"), the_stick("3F2A-9C71"))];
    t.seen.borrow_mut().parts_on_mount = Some(vec![(PathBuf::from("/dev/sdd3"), the_stick("1111-2222"))]);
    let (lines, code) = t.app.save_now();
    assert_eq!(code, 1);
    assert!(lines.iter().any(|l| l.starts_with("/dev/sdd3 not written: ")), "{lines:?}");
}

#[test]
fn a_stick_read_at_start_without_a_label_is_checked_by_its_serial() {
    // L4's stale check with no label read at start: the serial alone.
    let mut t = tt("stick-three", "lovelace");
    let bare = pending::FatId { serial: "3F2A-9C71".into(), labels: Vec::new() };
    t.seen.borrow_mut().parts.push((PathBuf::from("/dev/sdc3"), bare.clone()));
    t.seen.borrow_mut().exists.push(PathBuf::from("/dev/sdc3"));
    let mut ui = Shots::new(script(&[&start(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert_eq!(t.app.stick.as_ref().and_then(|s| s.fat_id.clone()), Some(bare));
    let f = t.base.0.join("bko-report-20261123-142630.txt");
    fs::write(&f, "a report").unwrap();
    let (on, _) = t.app.save_to_stick(&f).unwrap();
    assert_eq!(on, REPORT_REL);
    t.seen.borrow_mut().parts = vec![(PathBuf::from("/dev/sdc3"), pending::FatId { serial: "0123-4567".into(), labels: Vec::new() })];
    assert!(t.app.save_to_stick(&f).unwrap_err().contains("isn't plugged in"));
}

// An earlier bko-rescue's restore, followed: tests/follow.rs.
mod follow;

// A restore's warnings, on its last screen: tests/warnings.rs.
mod warnings;

// A restore that lacks btrfs snapshots: tests/snapshots.rs.
mod snapshots;
mod stage_snapshots;

// Try again before and after Review's erase has begun: tests/start_again.rs.
mod start_again;

// Backups found on this computer's disks: tests/found.rs.
mod found;

// Haiku's RAM file system for the secrets: tests/haiku.rs.
mod haiku;

// An sftp repository: the host-key screen and the key file: tests/sftp.rs.
mod rest;
mod sftp;

// The app under --ui=pipe, against the scripted Ui: tests/pipe.rs.
mod pipe;

// The bug report's screens, files and secrets: tests/bug_report.rs.
mod bug_report;
