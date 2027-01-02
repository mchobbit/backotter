//! The whole run with a made-up PC, person, stick and rustic-bko.  Each test
//! is named after its promise in docs/design/stick-promises.md (W3, N9).

use super::*;
use crate::testutil::Tree;
use std::collections::VecDeque;

const GIB: u64 = 1 << 30;
const PW: &str = "correct horse";
/// What the opener says of a pool without one of its disks: its own test
/// (`a_degraded_pool_is_opened_with_a_warning`) keeps it.
const DEGRADED: &str = include_str!("../../../tests/fixtures/source-freebsd/degraded.json");
const LAYOUT: &str = include_str!("../../../tests/corpus/freebsd15/src.json");

/// rustic-bko 0.12's own words.
const WRONG: &str = "[INFO] using no config file
error: `rustic_core` experienced an error related to `credentials handling`.

Message:
The password that has been entered, seems to be incorrect. No suitable key found for the given password. Please check your password and try again.

For more information, see: https://rustic.cli.rs/docs/errors/C002


Some additional details ...

Backtrace:
disabled backtrace (set 'RUST_BACKTRACE=\"1\"' environment variable to enable)
";

#[derive(Clone)]
struct Snap {
    id: String,
    first: String,
    tags: Vec<String>,
    size: u64,
}

struct Lab {
    tree: Tree,
    top: Tree,
    /// All that happened: `say ...`, `ask ...`, and each call.
    did: Vec<String>,
    answers: VecDeque<Option<String>>,
    secrets: VecDeque<Option<String>>,
    terminal: bool,
    /// The terminal's height, if it says it, and its width.
    rows: Option<usize>,
    cols: usize,
    whole: Vec<String>,
    /// Typed before it was asked for.
    ahead: VecDeque<String>,
    /// The same, typed while this is done.
    typed_in: Vec<(&'static str, &'static str)>,
    /// What is typed doesn't show.
    quiet: bool,
    stop_by: &'static str,
    /// The stick is unmounted.
    off: bool,
    /// What the stick lost of what was written last, by the file's name.
    loses: Option<&'static str>,
    /// The stick is pulled out once this is done.
    pulled_after: Option<&'static str>,
    /// What may be refused or fail, by the call's name.
    fails: Vec<(&'static str, String)>,
    /// The stop signal comes in this call.
    stop_in: Option<&'static str>,
    /// It comes when the call's work is done.
    late: bool,
    /// The packs a backup writes: name, content, and the length it is given
    /// first.
    packs: Vec<(String, Vec<u8>, u64)>,
    console: bool,
    /// What fills the stick: nothing can be written while it is there.
    fills: Option<PathBuf>,
    stopped: bool,
    source: Value,
    layout: Value,
    stick: Stick,
    free: Free,
    used: u64,
    speed: u64,
    password: Option<String>,
    /// What `--password-file` names.
    file_password: String,
    snaps: Vec<Snap>,
    made: u64,
    /// How a rustic-bko command ends, by its verb.
    ends: Vec<(&'static str, Ran)>,
    json: String,
    log: String,
    open: bool,
    mounted: bool,
    /// The stick was pulled out.
    gone: bool,
}

fn source() -> Value {
    crate::json::parse(
        r#"{"disks": [{"name": "ada0", "dev": "/dev/ada0", "model": "ST500", "serial": "S1", "size_bytes": 500000000000}],
        "left_out": [{"name": "da1", "dev": "/dev/da1", "model": "Backup Plus", "why": "a USB disk"}],
        "dump_exclude": ["da0", "da1"],
        "root": {"kind": "zfs", "dataset": "zroot/ROOT/default", "fstype": "zfs",
                 "os": {"id": "freebsd", "version_id": "15.1", "pretty_name": "FreeBSD 15.1-RELEASE"}},
        "mounts": [{"target": "/", "source": "zroot/ROOT/default"}, {"target": "/home", "source": "zroot/home"}],
        "degraded": [], "unmounted": [], "notes": []}"#,
    )
    .unwrap()
}

/// SOURCE with one more in its list K.
fn with(mut v: Value, k: &str, item: &str) -> Value {
    let l = v.get_mut(k).and_then(Value::as_array_mut).unwrap();
    l.push(crate::json::parse(item).unwrap());
    v
}

impl Lab {
    /// A PC with 10 GiB of files, a new 64 GB stick, and a person who types
    /// the password twice and then YES.
    fn new(tag: &str) -> Self {
        let tree = Tree::new(&format!("{tag}-pc"));
        tree.file("/etc/rc.conf", "hostname=pc\n")
            .file("/usr/home/ann/notes", vec![1u8; 300_000])
            .file("/var/db/pkg/local.sqlite", "x")
            .file("/data/film", vec![1u8; 2_000_000])
            .file("/opt/x", vec![1u8; 90_000])
            .symlink("/home", "/usr/home");
        let new = Free {
            bytes: 55 * GIB,
            inodes: 100_000,
        };
        let s = |t: &str| Some(t.to_string());
        Self {
            tree,
            top: Tree::new(&format!("{tag}-stick")),
            did: Vec::new(),
            answers: [s("YES")].into(),
            secrets: [s(PW), s(PW)].into(),
            terminal: true,
            rows: None,
            cols: 80,
            whole: Vec::new(),
            ahead: VecDeque::new(),
            typed_in: Vec::new(),
            quiet: false,
            stop_by: "SIGINT",
            off: true,
            loses: None,
            pulled_after: None,
            fails: Vec::new(),
            stop_in: None,
            late: false,
            packs: Vec::new(),
            console: false,
            fills: None,
            stopped: false,
            source: source(),
            layout: crate::json::parse(LAYOUT).unwrap(),
            stick: Stick {
                says: vec!["Partition 4 will be added".into()],
                backups: false,
                new_free: Some(new),
                image: "bcb1496d".into(),
            },
            free: new,
            used: 10 * GIB,
            speed: 40_000_000,
            password: None,
            file_password: PW.into(),
            snaps: Vec::new(),
            made: 0,
            ends: Vec::new(),
            json: String::new(),
            log: String::new(),
            open: false,
            mounted: false,
            gone: false,
        }
    }

    /// The same stick and PC after a first good backup.
    fn second(tag: &str) -> Self {
        let mut l = Self::new(tag);
        assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
        l.did.clear();
        l.stick.backups = true;
        l.stick.new_free = None;
        l.password = None;
        l.answers = [Some("YES".into())].into();
        l.secrets = [Some(PW.into())].into();
        l
    }

    fn go(&mut self, args: &[&str]) -> End {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let o = parse(&args).unwrap();
        let end = run(self, &o);
        assert!(!self.quiet, "what is typed still doesn't show: {end:?}");
        end
    }

    fn call(&mut self, what: &'static str) -> R<()> {
        self.did.push(what.into());
        let now = self.typed_in.iter().filter(|(w, _)| *w == what);
        self.ahead.extend(now.map(|(_, t)| t.to_string()));
        if self.stop_in == Some(what) {
            self.stopped = true;
        }
        match self.fails.iter().find(|(w, _)| *w == what) {
            Some((_, e)) => Err(e.clone()),
            None => Ok(()),
        }
    }

    /// ("flush": each one.  "flush0": after the YES; 1: before the read-back;
    /// 2: at the end.)
    fn flushed(&mut self, which: &'static str) -> Said {
        let r = self.call("flush");
        let r = r.and(self.call(which));
        self.gone |= [Some("flush"), Some(which)].contains(&self.pulled_after)
            || r.as_ref().is_err_and(|e| e.contains("not configured"));
        match r {
            Ok(()) => Said::Done,
            Err(e) if e == "can't" => Said::NoCommand,
            Err(e) if e.starts_with("done after ") => Said::DoneAfter(e),
            Err(e) if ["it was reset", "odd"].iter().any(|w| e.starts_with(w)) => Said::Passing(e),
            Err(e) => Said::Error(e),
        }
    }

    fn at(&self, what: &str) -> Option<usize> {
        self.did.iter().position(|d| d.starts_with(what))
    }

    fn said(&self, what: &str) -> bool {
        self.did
            .iter()
            .any(|d| d.starts_with("say ") && d.contains(what))
    }

    /// The first call that writes to the stick.
    fn first_write(&self) -> Option<usize> {
        [
            "carry_out",
            "speed",
            "rustic init",
            "rustic backup",
            "rustic tag",
        ]
        .iter()
        .filter_map(|w| self.at(w))
        .min()
    }

    fn nothing_written(&self) {
        assert_eq!(self.first_write(), None, "{:#?}", self.did);
        assert!(!self.open && !self.mounted, "{:#?}", self.did);
    }

    fn refused(&mut self, args: &[&str], why: &str) {
        match self.go(args) {
            End::Refused(w) => assert!(w.contains(why), "{w}"),
            e => panic!("{e:?}: {:#?}", self.did),
        }
        self.nothing_written();
        assert!(self.said("Nothing was written: the stick and this PC's disks are as they were"));
    }

    fn failed(&mut self, why: &str) {
        match self.go(&[]) {
            End::Fail(w) => assert!(w.contains(why), "{w}"),
            e => panic!("{e:?}: {:#?}", self.did),
        }
        assert!(!self.open && !self.mounted, "{:#?}", self.did);
        assert!(self.said("The older backups on the stick were not changed"));
    }

    fn tags(&self) -> &[String] {
        &self.snaps.last().unwrap().tags
    }

    fn machine(&self, file: &str) -> Option<String> {
        let d = std::fs::read_dir(self.top.p("/backotter/machines")).ok()?;
        let m = d.flatten().next()?.path();
        std::fs::read_to_string(m.join(file)).ok()
    }

    fn restorable(&self) -> Option<Value> {
        let t = std::fs::read_to_string(self.top.p("/restorable.json")).ok()?;
        Some(crate::json::parse(&t).unwrap())
    }

    /// The arguments of the backup.
    fn args(&self) -> &str {
        &self.did[self.at("rustic backup").unwrap()]
    }

    fn new_id(&mut self) -> String {
        self.made += 1;
        format!("{:08x}{:056x}", self.made, 0)
    }
}

/// The snapshot ID's file in REPO.
fn mark(repo: &Path, id: &str) {
    std::fs::create_dir_all(repo.join("snapshots")).unwrap();
    std::fs::write(repo.join("snapshots").join(id), "").unwrap();
}

/// A pack of N bytes, by its right name.
fn pack(n: usize, seed: u8) -> (String, Vec<u8>, u64) {
    let b: Vec<u8> = (0..n)
        .map(|i| (i.wrapping_mul(31) as u8).wrapping_add(seed) | 1)
        .collect();
    (crate::bytes::sha256_hex(&b), b, n as u64)
}

fn ran(code: i32, out: &str, err: &str) -> Ran {
    Ran {
        code: Some(code),
        out: out.into(),
        err: err.into(),
        cut: false,
    }
}

impl Pc for Lab {
    fn say(&mut self, l: &str) {
        self.did.push(format!("say {l}"));
        self.log(l);
    }
    fn show(&mut self, l: &str) {
        let one = |l: &str| l.trim().split(' ').count() == 1;
        assert!(l.chars().count() <= self.cols || one(l), "{l}");
        self.did.push(format!("show {l}"));
    }
    fn folded(&self, l: &str) -> Vec<String> {
        screen::fold(l, self.cols, &self.whole)
    }
    fn whole(&mut self, names: Vec<String>) {
        self.whole.extend(names);
    }
    fn height(&self, l: &str) -> usize {
        screen::height(l, self.cols)
    }
    fn quiet(&mut self, on: bool) {
        if self.terminal && self.quiet != on {
            self.did
                .push(format!("echo {}", if on { "off" } else { "on" }));
            self.quiet = on;
        }
    }
    fn rows(&self) -> Option<usize> {
        self.rows.filter(|_| self.terminal)
    }
    fn drop_typed(&mut self) {
        if self.terminal {
            self.ahead.clear();
        }
    }
    fn progress(&mut self, far: archive::Far) {
        self.did.push(format!("progress {}", far.says()));
    }
    fn progress_ends(&mut self, far: Option<archive::Far>) {
        let l = far.map_or("nothing".into(), |f| f.says());
        self.did.push(format!("progress ends: {l}"));
    }
    fn log(&mut self, l: &str) {
        self.log.push_str(l);
        self.log.push('\n');
    }
    fn log_text(&self) -> String {
        self.log.clone()
    }
    fn terminal(&self) -> bool {
        self.terminal
    }
    fn ask(&mut self, prompt: &str) -> Option<String> {
        self.did.push(format!("ask {prompt}"));
        let _ = self.call("answering");
        if self.stopped {
            return None;
        }
        if let Some(a) = self.ahead.pop_front() {
            return Some(a);
        }
        self.answers.pop_front().flatten()
    }
    fn ask_secret(&mut self, prompt: &str) -> R<Option<String>> {
        self.did.push(format!("secret {prompt}"));
        assert!(self.quiet || !self.terminal, "a password in clear");
        self.call("typing")?;
        if self.stopped {
            return Ok(None);
        }
        if let Some(a) = self.ahead.pop_front() {
            return Ok(Some(a));
        }
        Ok(self.secrets.pop_front().flatten())
    }
    fn on_console(&self) -> bool {
        self.console
    }
    fn stopped(&self) -> Option<&'static str> {
        self.stopped.then_some(self.stop_by)
    }
    fn wait(&mut self, secs: u64) {
        self.did.push(format!("wait {secs}"));
        self.gone |= self.pulled_after == Some("wait2") && !self.mounted;
    }
    fn now(&self) -> u64 {
        1_798_000_000 + self.made
    }
    fn tidy(&mut self) -> R<()> {
        self.call("tidy")
    }
    fn open_source(&mut self, uncovered: bool) -> R<Value> {
        self.open = true;
        self.call("open_source")?;
        if uncovered {
            self.did.push("uncovered".into());
        }
        Ok(self.source.clone())
    }
    fn close_source(&mut self) -> R<()> {
        self.open = false;
        self.call("close_source")
    }
    fn tree(&self) -> Sys {
        Sys::sysroot("/", false).with_tree(&self.tree_at())
    }
    fn tree_at(&self) -> String {
        self.tree.root().to_string_lossy().into_owned()
    }
    fn used(&mut self, _: &[String]) -> Option<u64> {
        Some(self.used)
    }
    fn root_meta(&mut self) -> R<Value> {
        self.call("root_meta")?;
        crate::json::parse(r#"{"schema": 1, "mode": 493}"#).map_err(|e| e.to_string())
    }
    fn dump(&mut self, exclude: &[String]) -> R<Value> {
        self.call("dump")?;
        assert_eq!(exclude, ["da0", "da1"]);
        Ok(self.layout.clone())
    }
    fn look(&mut self, wipe: bool, flags: &str) -> R<Stick> {
        self.did.push(format!("flags {flags}"));
        self.call("look")?;
        if wipe {
            self.did.push("wipe".into());
        }
        Ok(self.stick.clone())
    }
    fn look_at_backups(&mut self) -> R<Free> {
        self.call("look_at_backups")?;
        self.mounted = true;
        Ok(self.free)
    }
    fn look_ends(&mut self) -> R<()> {
        self.mounted = false;
        self.call("look_ends")
    }
    fn carry_out(&mut self) -> R<()> {
        self.call("carry_out")?;
        self.mounted = true;
        Ok(())
    }
    fn take_off(&mut self) -> R<()> {
        self.off = true;
        self.call("take_off")
    }
    fn put_on(&mut self) -> R<()> {
        self.off = false;
        self.call("put_on")
    }
    fn free(&mut self) -> Option<Free> {
        Some(self.free)
    }
    fn close_stick(&mut self) -> R<()> {
        (self.mounted, self.off) = (false, true);
        self.gone |= self.pulled_after == Some("close_stick");
        self.call("close_stick")
    }
    fn first_flush(&mut self) -> Said {
        match self.flushed("flush0") {
            Said::Passing(e) if e.starts_with("odd") => Said::Odd(e),
            s => s,
        }
    }
    fn flush(&mut self, odd: Option<&str>) -> Said {
        assert!(self.off);
        match self.flushed(if self.mounted { "flush1" } else { "flush2" }) {
            Said::Passing(e) if odd == Some(&e) => Said::Odd(e),
            s => s,
        }
    }
    fn read_again(&mut self) -> R<()> {
        assert!(self.off && !self.mounted);
        self.gone |= self.pulled_after == Some("read_again");
        self.call("read_again")?;
        self.off = false;
        if self.loses == Some("a folder") {
            let d = newest(self.top.root(), "config").with_file_name("snapshots");
            std::fs::remove_dir_all(d).unwrap();
        } else if let Some(n) = self.loses {
            let p = newest(self.top.root(), n);
            std::fs::write(p, "\0").unwrap();
        }
        Ok(())
    }
    fn read_ends(&mut self) -> R<()> {
        self.off = true;
        self.call("read_ends")
    }
    fn stick_gone(&self) -> bool {
        self.gone
    }
    fn top(&self) -> PathBuf {
        self.top.root().to_path_buf()
    }
    fn speed(&mut self) -> R<u64> {
        self.call("speed")?;
        if self.fills.as_ref().is_some_and(|p| p.exists()) {
            return Err("No space left on device".into());
        }
        Ok(self.speed)
    }
    fn keep_password(&mut self, p: &str) -> R<()> {
        self.password = Some(p.into());
        Ok(())
    }
    fn password_of(&mut self, _: &str) -> R<String> {
        self.call("password_of")?;
        Ok(self.file_password.clone())
    }
    fn private(&mut self, name: &str, text: &str) -> R<String> {
        assert_eq!(name, "system.json");
        self.json = text.into();
        Ok("/ram/system.json".into())
    }
    fn read_back(&mut self, _: &Path, _: &str, _: &str) -> R<()> {
        self.call("read_back")
    }

    fn rustic(&mut self, repo: &Path, args: &[String], show: Show<'_>) -> Ran {
        const VERBS: [&str; 9] = [
            "repair",
            "init",
            "backup",
            "check",
            "snapshots",
            "cat",
            "dump",
            "tag",
            "ls",
        ];
        let verb = VERBS.into_iter().find(|v| args.iter().any(|a| a == v));
        let verb = verb.unwrap();
        self.did.push(format!("rustic {verb} {}", args.join(" ")));
        let now = self.typed_in.iter().filter(|(w, _)| *w == verb);
        self.ahead.extend(now.map(|(_, t)| t.to_string()));
        // As the real one, which writes them as it goes on.
        if verb == "backup" {
            for (name, content, len) in &self.packs {
                let d = repo.join("data").join(&name[..2]);
                std::fs::create_dir_all(&d).unwrap();
                let mut f = std::fs::File::create(d.join(name)).unwrap();
                f.set_len(*len).unwrap();
                std::io::Write::write_all(&mut f, content).unwrap();
                f.sync_all().unwrap();
            }
        }
        if self.stop_in == Some(verb) {
            self.stopped = true;
            if !self.late {
                return ran(130, "", "");
            }
        }
        if self.stopped && !self.late && show != Show::Last {
            return ran(130, "", "");
        }
        if self.password.as_deref() != Some(PW) {
            return ran(1, "", WRONG);
        }
        let end = self.ends.iter().find(|(v, _)| *v == verb);
        let end = end.map(|(_, r)| r.clone());
        if let Some(r) = end.as_ref().filter(|r| !matches!(r.code, Some(0 | 3))) {
            return r.clone();
        }
        let list = |l: &[Snap]| {
            let one = |(i, s): (usize, &Snap)| {
                let tags: Vec<String> = s.tags.iter().map(|t| format!("{t:?}")).collect();
                format!(
                    r#"{{"id": "{}", "original": "{}", "tree": "t", "time": "2026-12-27T10:00:{i:02}Z", "hostname": "pc", "tags": [{}], "summary": {{"total_bytes_processed": {}, "items_incomplete": {}}}}}"#,
                    s.id,
                    s.first,
                    tags.join(","),
                    s.size,
                    if s.tags.iter().any(|t| t == "test-lacks") {
                        30
                    } else {
                        0
                    }
                )
            };
            let l: Vec<String> = l.iter().enumerate().map(one).collect();
            format!(r#"[{{"group_key": {{}}, "snapshots": [{}]}}]"#, l.join(","))
        };
        match verb {
            "init" => {
                std::fs::create_dir_all(repo.join("snapshots")).unwrap();
                std::fs::write(repo.join("config"), "{}").unwrap();
                ran(0, "", "")
            }
            "cat" => ran(0, r#"{"id": "0123456789abcdef"}"#, ""),
            "snapshots" => ran(0, &list(&self.snaps), ""),
            "repair" => ran(0, "", ""),
            "backup" => {
                let id = self.new_id();
                let tags = args.windows(2).filter(|w| w[0] == "--tag");
                let tags = tags.map(|w| w[1].clone()).collect();
                self.snaps.push(Snap {
                    id: id.clone(),
                    first: id.clone(),
                    tags,
                    // (More than they take on the disk: compressed there.)
                    size: self.used * 2,
                });
                mark(repo, &id);
                let mut r = end.unwrap_or_else(|| ran(0, "", ""));
                r.out = format!(r#"{{"message_type":"summary","snapshot_id":"{id}"}}"#);
                r
            }
            "tag" => {
                let id = self.new_id();
                let of = args.last().unwrap();
                let s = self.snaps.iter_mut().find(|s| s.id == *of).unwrap();
                s.id.clone_from(&id);
                mark(repo, &id);
                match args[1].as_str() {
                    "--add" => s.tags.push(args[2].clone()),
                    _ => s.tags.retain(|t| *t != args[2]),
                }
                ran(0, "", "")
            }
            "dump" => end.unwrap_or_else(|| ran(0, &self.json, "")),
            _ => end.unwrap_or_else(|| ran(0, "", "")),
        }
    }
}

// ---- a good backup ---------------------------------------------------------------

#[test]
fn w3_a_whole_backup_is_a_pass() {
    let mut l = Lab::new("w3pass");
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
    assert_eq!(End::Pass.code(), 0);
    assert!(l.tags().is_empty());
    assert!(l.said("RESULT: PASS"));
    assert!(!l.open && !l.mounted);
    let r = l.restorable().unwrap();
    assert_eq!(r.get_str("snapshot"), Some(l.snaps[0].id.as_str()));
    assert!(r.get("partial").is_none());
    // The backup is of the whole tree, as / of the PC, unchecked at first.
    let a = l.args();
    for w in [
        "--as-path /",
        "--set-atime yes",
        "--tag bko-unchecked",
        "--group-by host,label",
        "--add-file /.bko-holt/system.json=/ram/system.json",
        "--host host1",
    ] {
        assert!(a.contains(w), "{w}: {a}");
    }
    assert!(!a.contains("--glob"), "{a}");
    // `/`'s own metadata is in the layout (W8).
    let j = crate::json::parse(&l.json).unwrap();
    assert_eq!(j.u64_at(&["layout", "snapshot_root", "mode"]), Some(493));
    assert_eq!(j.get_u64("sequence"), Some(1));
}

/// The stick is unmounted and mounted again between the backup and the check,
/// all data is read, and the tag goes only after everything has read back.
#[test]
fn w3_the_check_reads_the_stick_not_memory() {
    let mut l = Lab::new("w3reopen");
    assert_eq!(l.go(&[]), End::Pass);
    let order = [
        "rustic backup",
        "take_off",
        "flush1",
        "put_on",
        "rustic check",
        "rustic dump",
        "read_back",
        "rustic tag",
    ];
    let at: Vec<usize> = order.iter().map(|w| l.at(w).unwrap()).collect();
    assert!(at.is_sorted(), "{at:?}");
    assert!(l.did[at[4]].contains("check --read-data"));
    assert!(l.did[at[7]].contains("tag --remove bko-unchecked"));
}

#[test]
fn w3_a_failed_read_back_is_a_fail_and_stays_unchecked() {
    for (verb, end) in [
        ("check", ran(1, "", "[ERROR] pack abc: hash mismatch")),
        ("dump", ran(0, "{}", "")),
        ("dump", ran(1, "", "gone")),
    ] {
        let mut l = Lab::new("w3bad");
        l.ends.push((verb, end));
        l.failed("read back");
        assert!(l.tags().contains(&"bko-unchecked".to_string()));
        assert!(l.machine("backups.txt").unwrap().contains("unchecked"));
        assert!(l.restorable().is_none());
    }
    for call in [
        "take_off",
        "put_on",
        "read_back",
        "carry_out",
        "speed",
        "root_meta",
    ] {
        let mut l = Lab::new("w3bad2");
        l.fails.push((call, format!("{call} broke")));
        l.failed(&format!("{call} broke"));
        assert!(l.restorable().is_none());
    }
    assert_eq!(End::Fail(String::new()).code(), 1);
}

#[test]
fn w3_a_stick_that_stays_mounted_is_a_fail() {
    let mut l = Lab::new("w3mounted");
    l.fails
        .push(("close_stick", "/mnt/bko-stick is still mounted".into()));
    assert!(matches!(l.go(&[]), End::Fail(w) if w.contains("still mounted")));
}

// ---- before the YES ----------------------------------------------------------------

#[test]
fn w7_yes_is_typed_before_the_first_write() {
    let mut l = Lab::new("w7yes");
    l.go(&[]);
    assert!(l.at("ask Type YES").unwrap() < l.first_write().unwrap());
    for a in [Some("yes"), Some(""), Some("y"), Some("YES "), None] {
        let mut l = Lab::new("w7no");
        l.answers = [a.map(str::to_string)].into();
        l.refused(&[], "YES wasn't typed");
    }
}

/// Also after a menu, on both of its ways on.
#[test]
fn w7_a_menu_is_no_yes() {
    for pick in ["1", "3"] {
        let mut l = Lab::new("w7menu");
        l.used = 50 * GIB;
        l.free.bytes = 55 * GIB;
        l.stick.new_free = Some(Free {
            bytes: 59 * GIB - 100_000,
            inodes: 99_999,
        });
        l.answers = [Some(pick.to_string()), Some("no".into())].into();
        l.refused(&[], "YES wasn't typed");
        assert!(l.at("ask Type a number").unwrap() < l.at("ask Type YES").unwrap());
    }
}

#[test]
fn w10_every_refusal_comes_before_the_first_write() {
    for call in ["tidy", "look", "open_source", "dump"] {
        let mut l = Lab::new("w10");
        l.fails
            .push((call, format!("{call} says no.  Nothing was written.")));
        l.refused(&[], &format!("{call} says no"));
        assert!(l.said(&format!("STOPPED: {call} says no.")));
        assert!(!l.said("no.  Nothing was written"));
        assert_eq!(l.at("ask"), None);
        assert_eq!(l.at("secret"), None);
    }
    let mut l = Lab::second("w10second");
    l.fails.push(("look_at_backups", "damaged".into()));
    l.refused(&[], "damaged");
    assert_eq!(End::Refused(String::new()).code(), 1);
}

#[test]
fn w11_a_dry_run_makes_every_check_and_writes_nothing() {
    let mut l = Lab::new("w11");
    assert_eq!(l.go(&["--dry-run"]), End::Dry);
    l.nothing_written();
    assert_eq!((l.at("ask"), l.at("secret")), (None, None));
    assert!(l.said("Partition 4 will be added") && l.said("DRY RUN"));
    assert!(l.at("dump").is_some() && l.at("look").is_some());
    let mut l = Lab::second("w11b");
    assert_eq!(l.go(&["--dry-run"]), End::Dry);
    l.nothing_written();
    let mut l = Lab::new("w11c");
    l.terminal = false;
    l.used = 90 * GIB;
    assert_eq!(l.go(&["--dry-run"]), End::Dry);
    assert!(l.said("It may not fit") && l.said("A real run asks you"));
    l.nothing_written();
}

#[test]
fn w18_a_wrong_password_stops_before_any_write() {
    let s = |t: &str| Some(t.to_string());
    let asked = |l: &Lab| l.did.iter().filter(|d| d.starts_with("secret ")).count();
    let mut l = Lab::second("w18");
    l.secrets = [s("wrong"), s("Wrong"), s("wrong"), s(PW)].into();
    l.refused(&[], "the password doesn't open");
    assert_eq!(asked(&l), 3);
    // The second or the third try opens them.
    for wrong in 1..3 {
        let mut l = Lab::second("w18again");
        l.secrets = std::iter::repeat_n(s("wrong"), wrong)
            .chain([s(PW)])
            .collect();
        assert_eq!(l.go(&[]), End::Pass);
        assert_eq!(asked(&l), wrong + 1);
        assert!(l.said("That password doesn't open this PC's backups on the stick.  Try again."));
    }
    // One from a file is tried once.
    let mut l = Lab::second("w18file");
    l.file_password = "wrong".into();
    l.refused(
        &["--password-file", "/tmp/pw"],
        "doesn't open this PC's backups on the stick.  A lost",
    );
    assert!(
        ran(1, "", WRONG)
            .why()
            .starts_with("exit 1: The password that has")
    );
    let mut l = Lab::second("w18bad");
    l.ends
        .push(("snapshots", ran(1, "", "error: index is broken")));
    l.refused(
        &[],
        "can't be opened: rustic-bko: exit 1: error: index is broken",
    );
    let mut l = Lab::second("w18none");
    l.secrets = [None].into();
    l.refused(&[], "no password was typed");
    // Ctrl-C at the question is a stop, and is said to be.
    for mut l in [Lab::second("w18stop"), Lab::new("w18stop1")] {
        l.stop_in = Some("typing");
        l.refused(&[], "stopped by you (Ctrl-C)");
        assert_eq!(asked(&l), 1);
    }
}

#[test]
fn w18_a_new_password_is_typed_twice_and_a_lost_one_is_lost() {
    let s = |t: &str| Some(t.to_string());
    let mut l = Lab::new("w18new");
    l.secrets = [s("a"), s("b"), s(PW), s(PW)].into();
    assert_eq!(l.go(&[]), End::Pass);
    assert!(l.said("nobody can recover it"));
    let mut l = Lab::new("w18never");
    l.secrets = [s("a"), s("b"), s("a"), s("b"), s("a"), s("b")].into();
    l.refused(&[], "weren't the same");
    let mut l = Lab::new("w18keys");
    l.console = true;
    assert_eq!(l.go(&[]), End::Pass);
    let keys = l.at("say The keyboard is the US layout").unwrap();
    assert!(keys < l.at("secret").unwrap());
    let mut l = Lab::second("w18keys2");
    l.console = true;
    assert_eq!(l.go(&[]), End::Pass);
    assert!(l.said("The keyboard is the US layout"));
    let mut l = Lab::new("w18utf");
    l.fails
        .push(("typing", "the password typed isn't UTF-8".into()));
    l.refused(&[], "isn't UTF-8");
    let mut l = Lab::new("w18empty");
    l.secrets = [s(""), s("")].into();
    l.refused(&[], "no password was typed");
}

#[test]
fn n6_the_password_is_in_no_text() {
    let mut l = Lab::new("n6");
    l.go(&[]);
    assert!(!l.did.iter().any(|d| d.contains(PW)));
    assert!(!l.log.contains(PW) && !l.json.contains(PW));
    let mut left = vec![l.top.root().to_path_buf()];
    while let Some(d) = left.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() {
                left.push(e.path());
            } else {
                let b = std::fs::read(e.path()).unwrap();
                assert!(!String::from_utf8_lossy(&b).contains(PW), "{:?}", e.path());
            }
        }
    }
}

// ---- what isn't saved ----------------------------------------------------------------

#[test]
fn w2_w4_w17_what_is_not_saved_is_named_first_and_makes_it_partial() {
    for (item, says, tag) in [
        (
            r#"{"kind": "volume", "name": "zroot/vm", "size_bytes": 1073741824, "why": "a ZFS volume", "partial": true}"#,
            "the content of the ZFS volume zroot/vm (1 GiB)",
            "excluded:zroot/vm",
        ),
        (
            r#"{"kind": "boot_environment", "name": "zroot/ROOT/old", "why": "another", "partial": true}"#,
            "the boot environment zroot/ROOT/old",
            "excluded:zroot/ROOT/old",
        ),
        (
            r#"{"kind": "dataset", "name": "zroot/a b", "why": "canmount=noauto", "partial": true, "holds_files": true}"#,
            "the ZFS dataset zroot/a b",
            "excluded:zroot/a\\040b",
        ),
        (
            r#"{"kind": "pool", "name": "tank", "why": "not here", "partial": true}"#,
            "the ZFS pool tank",
            "excluded:tank",
        ),
    ] {
        let mut l = Lab::new("w2");
        l.source = with(source(), "unmounted", item);
        assert_eq!(l.go(&[]), End::Partial, "{:#?}", l.did);
        let named = l.did.iter().position(|d| d.contains(says)).unwrap();
        assert!(named < l.at("ask Type YES").unwrap(), "{says}");
        assert_eq!(l.tags(), [tag, "partial:1"]);
        // In the result, on the stick, and for the restore's list.
        let end = l.did.iter().rposition(|d| d.contains(says)).unwrap();
        assert!(end > l.at("say RESULT: PARTIAL").unwrap());
        assert!(l.machine("README.txt").unwrap().contains(says));
        assert!(l.machine("backups.txt").unwrap().contains(tag));
        assert_eq!(l.restorable().unwrap().get_u64("partial"), Some(1));
    }
    assert_eq!(End::Partial.code(), 3);
}

#[test]
fn w5_what_is_never_saved_is_said_before_the_yes_and_stays_a_pass() {
    let mut l = Lab::new("w5");
    let mut s = source();
    for (kind, why) in [
        ("snapshots", "3 snapshots"),
        ("holds", "1 snapshots with a hold"),
        ("bookmarks", "2 bookmarks"),
        ("clones", "1 clones"),
        ("swap", "swap: nothing"),
    ] {
        let item =
            format!(r#"{{"kind": "{kind}", "name": "zroot", "why": "{why}", "partial": false}}"#);
        s = with(s, "unmounted", &item);
    }
    // One that every PC has, and that holds nothing, is no news.
    let empty = r#"{"kind": "dataset", "name": "zroot/usr", "why": "canmount=off: it holds no files", "partial": false}"#;
    l.source = with(s, "unmounted", empty);
    assert_eq!(l.go(&[]), End::Pass);
    assert!(!l.said("zroot/usr") && l.log.contains("not mounted: zroot/usr"));
    assert!(l.said("1 ZFS dataset that isn't mounted and holds no files"));
    let yes = l.at("ask Type YES").unwrap();
    for w in [
        "3 snapshots",
        "with a hold",
        "2 bookmarks",
        "1 clones",
        "sockets, and what is in swap",
    ] {
        assert!(l.did[..yes].iter().any(|d| d.contains(w)), "{w}");
    }
    assert!(l.tags().is_empty());
}

#[test]
fn w15_a_partition_it_can_not_save_stops_it_until_you_name_it() {
    let item = r#"{"kind": "partition", "name": "/dev/ada0p5", "why": "it holds data of a kind bko-holt doesn't know", "partial": true}"#;
    let mut l = Lab::new("w15");
    l.source = with(source(), "unmounted", item);
    l.refused(&[], "--leave-empty /dev/ada0p5");
    // Where to type it, and the whole command as a line of its own, with what was asked for already.
    l.did.clear();
    l.refused(
        &["--exclude", "/my data", "--dry-run"],
        "type this in the stick's Shell (menu item 1):\n",
    );
    let i = l
        .did
        .iter()
        .position(|d| d.ends_with("(menu item 1):"))
        .unwrap();
    assert_eq!(
        l.did[i + 1],
        "say   bko-stick-backup --dry-run --exclude '/my data' --leave-empty /dev/ada0p5"
    );
    // Also one that the opener thinks nobody misses.
    let spare = item.replace("true", "false");
    let mut l = Lab::new("w15spare");
    l.source = with(source(), "unmounted", &spare);
    assert_eq!(l.go(&["--leave-empty", "ada0p5"]), End::Partial);
    assert_eq!(l.tags(), ["left-empty:ada0p5", "partial:1"]);
    assert!(l.said("NOT saved, so this backup will be PARTIAL"));
    for a in ["/dev/ada0p5", "ada0p5"] {
        let mut l = Lab::new("w15named");
        l.source = with(source(), "unmounted", item);
        assert_eq!(l.go(&["--leave-empty", a]), End::Partial);
        assert!(l.at("uncovered").is_some());
        assert_eq!(l.tags(), ["left-empty:ada0p5", "partial:1"]);
    }
}

#[test]
fn n4_w12_a_name_that_fits_nothing_is_refused() {
    let mut l = Lab::new("n4");
    l.refused(
        &["--leave-empty", "/dev/ada0p9"],
        "no partition of that name",
    );
    let mut l = Lab::new("n4b");
    l.refused(&["--leave-out", "zroot/vm"], "no ZFS volume of that name");
    let mut l = Lab::new("n4c");
    l.refused(
        &["--exclude", "/nowhere"],
        "not one of the folders that can be left out (the big ones are /data)",
    );
}

#[test]
fn w12_a_folder_is_left_out_by_name_and_named_everywhere() {
    let mut l = Lab::new("w12");
    assert_eq!(l.go(&["--exclude", "/data"]), End::Partial);
    let yes = l.at("ask Type YES").unwrap();
    assert!(
        l.did[..yes]
            .iter()
            .any(|d| d.contains("what is in /data ("))
    );
    assert_eq!(l.tags(), ["excluded:/data", "chosen:/data"]);
    let glob = format!("--glob !{}/data/*", l.tree_at());
    assert!(l.args().contains(&glob), "{}", l.args());
    assert!(l.machine("README.txt").unwrap().contains("  /data ("));
    // (The second tag is for bko-rescue only.)
    let txt = l.machine("backups.txt").unwrap();
    assert!(txt.contains("excluded:/data") && !txt.contains("chosen:"));
    assert!(l.machine("excluded.txt").unwrap().contains("\t/data"));
    let end = l.at("say RESULT: PARTIAL").unwrap();
    assert!(l.did[end..].iter().any(|d| d.contains("/data")));
}

/// /home is a link here: its real path counts, and each user's folder stays.
/// The first run filled the stick with the folder that is left out now: with
/// no backup in the store, it is made anew.  Never when there is one.
#[test]
fn w13_n10_a_first_run_that_filled_the_stick_makes_room_for_the_next() {
    let next = |l: &mut Lab, free: u64| {
        l.did.clear();
        l.ends.clear();
        l.stick.backups = true;
        l.free.bytes = free;
        l.answers = [Some("YES".into())].into();
        l.secrets = [Some(PW.into())].into();
    };
    let p = pack(300_000, 1);
    let at = format!(
        "/backotter/machines/root-1000000000000000001/repo/data/{}/{}",
        &p.0[..2],
        p.0
    );
    let full = ran(1, "", "error: No space left on device");
    let args = ["--try-anyway", "--exclude", "/data"];
    for (free, stays) in [(1000, false), (55 * GIB, true)] {
        let mut l = Lab::new("w13anew");
        l.packs = vec![p.clone()];
        l.ends.push(("backup", full.clone()));
        l.failed("the stick is full");
        l.packs.clear();
        next(&mut l, free);
        l.fills = (!stays).then(|| l.top.p(&at));
        assert_eq!(l.go(&args), End::Partial, "{:#?}", l.did);
        assert_eq!(l.said("is removed, to make room"), !stays);
        assert_eq!(l.top.p(&at).exists(), stays);
        assert_eq!(l.at("rustic init").is_some(), !stays);
    }
    let mut l = Lab::second("w13keep");
    l.packs = vec![p];
    l.ends.push(("backup", full));
    l.failed("the stick is full");
    l.packs.clear();
    next(&mut l, 1000);
    assert_eq!(l.go(&args), End::Partial, "{:#?}", l.did);
    assert!(l.top.p(&at).exists() && l.at("rustic init").is_none());
    assert_eq!(l.snaps.len(), 2);
}

const ID: &str = "root-1000000000000000001";

/// The commands that keep what is there and start anew are said, a line each.
fn aside(l: &Lab) {
    let top = l.top.root().display().to_string();
    let to = format!("{top}/backotter/{ID}.set-aside");
    let cmds = [
        format!("  mount /dev/ufs/BKOBACKUP {top}"),
        format!("  mv {top}/backotter/machines/{ID} {to}"),
        format!("  mv {top}/restorable.json {to}/"),
        format!("  umount {top}"),
    ];
    let i = l.at(&format!("say {}", cmds[0])).expect("no commands");
    assert!(l.did[i - 1].ends_with("and then run this again:"));
    let said: Vec<&str> = l.did[i..i + 4].iter().map(|d| &d[4..]).collect();
    assert_eq!(said, cmds);
}

/// The same stick and PC, for one more run, with FREE bytes on it.
fn once_more(l: &mut Lab, free: u64) {
    (l.stop_in, l.stopped) = (None, false);
    l.did.clear();
    l.log.clear();
    l.ends.clear();
    l.packs.clear();
    l.stick.backups = true;
    l.stick.new_free = None;
    l.free.bytes = free;
    l.password = None;
    l.answers = [Some("YES".into())].into();
    l.secrets = [Some(PW.into())].into();
}

const ANEW: [&str; 3] = ["--try-anyway", "--exclude", "/data"];

/// A checked backup whose snapshot file is lost: whatever still names it is
/// enough to leave all of it alone.
#[test]
fn n10_n13_a_store_that_lost_its_snapshots_is_never_touched() {
    let m = format!("/backotter/machines/{ID}");
    let traces = [
        "README.txt",
        "backups.txt",
        "last-run.json",
        "logs",
        "../../../restorable.json",
    ];
    for keep in [None].into_iter().chain(traces.map(Some)) {
        let mut l = Lab::second("n13lost");
        let dir = l.top.p(&m);
        let snaps = dir.join("repo/snapshots");
        std::fs::remove_dir_all(&snaps).unwrap();
        std::fs::create_dir(&snaps).unwrap();
        l.snaps.clear();
        let data = dir.join("repo/data/ab/pack");
        l.top.file(&format!("{m}/repo/data/ab/pack"), "x");
        for t in traces.iter().filter(|t| keep.is_some_and(|k| k != **t)) {
            let p = dir.join(t);
            match p.is_dir() {
                true => std::fs::remove_dir_all(&p).unwrap(),
                false => std::fs::remove_file(&p).unwrap(),
            }
        }
        // (Only what a run that was cut off says too.)
        if keep.is_some_and(|k| k != "last-run.json") {
            let r = LastRun {
                full: true,
                ..Default::default()
            };
            l.top.file(&format!("{m}/last-run.json"), noted(&r));
        }
        once_more(&mut l, 1000);
        l.refused(&ANEW, "holds no backup any more, but there was one");
        assert!(l.said("are damaged.  Damaged backups can't be repaired for now, and nothing of them is touched"));
        assert!(
            data.exists() && dir.join("repo/config").exists(),
            "{keep:?}"
        );
        if keep.is_none() {
            aside(&l);
        }
    }
    // One of two: the same.
    let mut l = Lab::second("n13one");
    assert_eq!(l.go(&[]), End::Pass);
    let first = l.snaps.remove(0);
    once_more(&mut l, 55 * GIB);
    l.refused(&[], &format!("({})", &first.id[..8]));
    // Its tags changed by hand, by a program that doesn't note the old ID.
    let mut l = Lab::second("n13tags");
    l.snaps[0].id = "f".repeat(64);
    l.snaps[0].first = "f".repeat(64);
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
    // The whole repository.
    let mut l = Lab::second("n13all");
    std::fs::remove_dir_all(l.top.p(&format!("{m}/repo"))).unwrap();
    l.refused(&[], "holds no backup any more");
}

fn noted(r: &LastRun) -> String {
    let t = crate::testutil::Tree::new("noted");
    let st = store::Store::open(t.root(), 0).unwrap();
    let m = st.machine("x").unwrap();
    m.note_run(r).unwrap();
    assert_eq!(m.last_run().as_ref(), Some(r));
    std::fs::read_to_string(m.path().join("last-run.json")).unwrap()
}

/// What a first run stored goes only when the folders left out differ from
/// that run's, or it filled the stick; and only when that is noted.
#[test]
fn n10_d22_good_work_is_never_thrown_away() {
    let m = format!("/backotter/machines/{ID}");
    let p = pack(300_000, 1);
    let at = format!("{m}/repo/data/{}/{}", &p.0[..2], p.0);
    let cut = |tag: &str, args: &[&str]| {
        let mut l = Lab::new(tag);
        l.packs = vec![p.clone()];
        l.stop_in = Some("backup");
        assert!(matches!(l.go(args), End::Fail(_)));
        once_more(&mut l, 1000);
        l
    };
    // The same choice, killed and run again: kept, and used.
    let mut l = cut("d22same", &ANEW);
    assert_eq!(l.go(&ANEW), End::Partial, "{:#?}", l.did);
    assert!(!l.said("is removed") && l.said("is used again"));
    assert!(l.top.p(&at).exists() && l.at("rustic init").is_none());
    // Less left out than then: all of it is still wanted.
    let mut l = cut("d22less", &ANEW);
    assert_eq!(l.go(&["--try-anyway"]), End::Pass);
    assert!(l.top.p(&at).exists() && l.at("rustic init").is_none());
    // More left out: it may be just that.
    let mut l = cut("d22more", &["--try-anyway"]);
    assert_eq!(l.go(&ANEW), End::Partial);
    assert!(!l.top.p(&at).exists() && l.at("rustic init").is_some());
    // The same, and nothing noted, or nothing that makes sense.
    for bad in [
        None,
        Some("{"),
        Some("{\"format\": \"backotter-last-run\"}"),
    ] {
        let mut l = cut("d22none", &["--try-anyway"]);
        std::fs::remove_file(l.top.p(&format!("{m}/last-run.json"))).unwrap();
        if let Some(b) = bad {
            l.top.file(&format!("{m}/last-run.json"), b);
        }
        assert_eq!(l.go(&ANEW), End::Partial);
        assert!(l.top.p(&at).exists() && l.at("rustic init").is_none());
    }
    // Nor when it would fit then.
    let mut l = cut("d22none2", &["--try-anyway"]);
    l.free.bytes = 15 * GIB - 100_000;
    std::fs::remove_file(l.top.p(&format!("{m}/last-run.json"))).unwrap();
    assert_eq!(l.go(&["--try-anyway"]), End::Pass);
    assert!(l.top.p(&at).exists() && l.at("rustic init").is_none());
    // The same choice filled the stick: only when it then fits.
    let need = 4 * GIB + 11 * GIB - 300_000;
    for (free, goes) in [(need, true), (need - 1, false)] {
        let mut l = Lab::new("d22full");
        l.packs = vec![p.clone()];
        l.ends
            .push(("backup", ran(1, "", "error: No space left on device")));
        l.failed("the stick is full");
        once_more(&mut l, free);
        // (What it stored was another choice's.)
        let r = LastRun {
            other: 300_000,
            full: true,
            ..Default::default()
        };
        l.top.file(&format!("{m}/last-run.json"), noted(&r));
        assert_eq!(l.go(&["--try-anyway"]), End::Pass);
        assert_eq!(l.at("rustic init").is_some(), goes, "{:#?}", l.did);
    }
}

/// What a cut-off run stored is taken off only while it is what this one
/// saves too.
#[test]
fn w13_another_choice_of_folders_asks_for_the_room_again() {
    let p = pack(300_000, 1);
    let mut l = Lab::second("w13other");
    l.packs = vec![p];
    l.stop_in = Some("backup");
    l.failed("stopped by you (Ctrl-C)");
    let need = 4 * GIB + 10 * GIB / 20;
    let stored = 300_000;
    for (args, asks) in [
        (&[][..], need - stored),
        // (/data was saved then: a little less now, and none of it new.)
        (&["--exclude", "/data"][..], need - stored),
    ] {
        once_more(&mut l, asks - 200_000);
        l.answers = [None].into();
        l.refused(args, "no number");
    }
    once_more(&mut l, need - stored);
    l.answers = [None].into();
    l.refused(&[], "YES wasn't typed");
    // That run with /data left out, cut off too: what is stored counts for
    // neither, but what it stored itself.
    once_more(&mut l, 55 * GIB);
    l.packs = vec![pack(200_000, 3)];
    l.stop_in = Some("backup");
    assert!(matches!(l.go(&["--exclude", "/data"]), End::Fail(_)));
    let r: String = l.machine("last-run.json").unwrap();
    let r = crate::json::parse(&r).unwrap();
    assert_eq!(r.get_u64("other_bytes"), Some(300_000));
    assert_eq!(r.get_bool("backup"), Some(true));
    let mut f = Found {
        used: 10 * GIB,
        last: Some(10 * GIB),
        stored: Free {
            bytes: 10 * GIB,
            inodes: 9,
        },
        noted: Some(LastRun::default()),
        ..Default::default()
    };
    let data = [Excluded::new("/data", 0).unwrap()];
    assert_eq!(f.adds_without(&[]).need(), 64 << 20);
    assert_eq!(f.adds_without(&data).need(), need);
    f.noted.as_mut().unwrap().other = 4 * GIB;
    assert_eq!(f.adds_without(&[]).stored, 6 * GIB);
    f.newest = Some("later".into());
    assert_eq!(f.adds_without(&[]).stored, 0);
}

/// The last backup left /data out, and this one doesn't: all of it is new,
/// though the PC's files take no more than before.
#[test]
fn w13_a_folder_that_was_left_out_and_is_saved_now_is_new() {
    let e = |p: &str, n: u64| Excluded::new(p, n * GIB).unwrap();
    let f = Found {
        used: 10 * GIB,
        last: Some(10 * GIB),
        last_out: vec![e("/data", 6)],
        ..Default::default()
    };
    let twentieth = |n: u64| n * GIB / 20;
    let grows = |out: &[Excluded]| f.adds_without(out).bytes();
    assert_eq!(grows(&[]), 6 * GIB + twentieth(10));
    assert_eq!(grows(&[e("/data", 6)]), twentieth(4));
    // A part of it still left out.
    assert_eq!(grows(&[e("/data/a", 2)]), 4 * GIB + twentieth(8));
    // What is left out now for the first time hides no growth.
    let f = Found {
        last_out: Vec::new(),
        last: Some(8 * GIB),
        ..f
    };
    let out = [e("/data", 6)];
    assert_eq!(f.adds_without(&out).bytes(), 2 * GIB + twentieth(4));
    // The run itself: system.json says what was left out.
    let mut l = Lab::new("w13fresh");
    let args = ["--exclude", "/data"];
    assert_eq!(l.go(&args), End::Partial);
    let j = crate::json::parse(&l.json).unwrap();
    assert_eq!(system::left_out(&j), ["/data"]);
    once_more(&mut l, 0);
    l.terminal = false;
    l.refused(&["--password-file", "/x"], "it may not fit");
    let asked = l.did.iter().find(|d| d.contains("It may not fit")).unwrap();
    // (4 GiB and a twentieth of 10 are 4.50; /data has 2 MB.)
    assert!(asked.contains("4.5"), "{asked}");
    assert!(l.said("Measuring the folders that the last backup left out"));
}

/// One inside another is left out with it: named and counted once.
#[test]
fn w12_a_folder_inside_another_counts_once() {
    for args in [
        ["/usr/home", "/usr/home/ann"],
        ["/usr/home/ann", "/usr/home"],
    ] {
        let mut l = Lab::new("w12nest");
        let args = ["--exclude", args[0], "--exclude", args[1]];
        assert_eq!(l.go(&args), End::Partial);
        assert_eq!(l.tags(), ["excluded:/usr/home", "chosen:/usr/home"]);
        let j = crate::json::parse(&l.json).unwrap();
        let left = 10 * GIB - j.u64_at(&["backup", "used_bytes"]).unwrap();
        assert!((300_000..500_000).contains(&left), "{left}");
    }
}

#[test]
fn w12_home_is_left_out_by_its_real_path() {
    let mut l = Lab::new("w12home");
    assert_eq!(l.go(&["--exclude", "/home/"]), End::Partial);
    let glob = format!("--glob !{}/usr/home/*/*", l.tree_at());
    assert!(l.args().contains(&glob), "{}", l.args());
}

#[test]
fn w12_the_systems_own_folders_are_never_left_out() {
    for p in [
        "/",
        "/bin",
        "/boot",
        "/etc",
        "/etc/ssh",
        "/lib",
        "/libexec",
        "/rescue",
        "/sbin",
        "/usr",
        "/usr/local",
        "/usr/local/etc",
        "/usr/lib/x",
        "/var",
        "/var/db",
        "/var/db/pkg",
        "/var/db/freebsd-update",
        "/var/cron",
        "/a,b",
        "/dev",
        "/usr/bin",
    ] {
        assert!(!room::may_leave(p, false), "{p}");
    }
    for p in [
        "/home",
        "/home/ann",
        "/usr/home",
        "/usr/home/ann",
        "/usr/src",
        "/usr/ports",
        "/data",
        "/var/log",
        "/var/mail",
        "/root",
        "/etcetera",
    ] {
        assert!(room::may_leave(p, false), "{p}");
    }
    assert!(!room::may_leave("/.snap", false) && !room::may_leave("/data/.snap", false));
    assert!(room::may_leave("/var/db/mysql", true));
    assert!(!room::may_leave("/var/db/mysql", false));
    assert!(!room::may_leave("/var/db/pkg", true));
    let mut l = Lab::new("w12sys");
    l.refused(&["--exclude", "/etc"], "not one of the folders");
}

#[test]
fn w12_the_last_choice_is_offered_again() {
    for (pick, end) in [("1", End::Partial), ("2", End::Pass)] {
        let mut l = Lab::new("w12again");
        assert_eq!(l.go(&["--exclude", "/data"]), End::Partial);
        l.did.clear();
        l.stick.backups = true;
        l.answers = [Some(pick.into()), Some("YES".into())].into();
        l.secrets = [Some(PW.into())].into();
        assert_eq!(l.go(&[]), end);
        assert!(l.said("The last backup left out /data"));
        assert_eq!(l.machine("excluded.txt").is_some(), end == End::Partial);
    }
}

#[test]
fn w12_a_pattern_means_only_itself() {
    assert_eq!(
        room::pattern("/mnt/bko-src", "/a[b]*{c}!", "/home"),
        "!/mnt/bko-src/a\\[b\\]\\*\\{c\\}\\!/*"
    );
}

// ---- the room --------------------------------------------------------------------------

#[test]
fn w13_the_estimate_is_linuxs() {
    let need = |used, last, stored| {
        Adds {
            used,
            last,
            stored,
            fresh: 0,
        }
        .need()
    };
    assert_eq!(need(10 * GIB, None, 0), 15 * GIB);
    assert_eq!(need(20 * GIB, Some(15 * GIB), 0), 10 * GIB);
    assert_eq!(need(20 * GIB, Some(25 * GIB), 0), 5 * GIB);
    assert_eq!(need(u64::MAX, None, 0), u64::MAX);
    // What is there already isn't asked for again.
    assert_eq!(need(10 * GIB, None, 6 * GIB), 9 * GIB);
    assert_eq!(need(10 * GIB, None, 90 * GIB), 64 << 20);
}

/// What a snapshot holds is counted uncompressed, here twice what the files
/// take: 10 GiB more are 10 GiB more all the same.
#[test]
fn w13_growth_is_measured_like_with_like() {
    let grown = |tag: &str, free: u64| {
        let mut l = Lab::second(tag);
        l.used = 20 * GIB;
        l.free.bytes = free;
        l
    };
    // 10, a twentieth of 20, and 4.
    let mut l = grown("w13grow", 15 * GIB - 1);
    l.answers = [None].into();
    l.refused(&[], "no number");
    assert!(l.said("the backup may need 15 GiB"));
    let mut l = grown("w13grow2", 15 * GIB);
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
    let j = crate::json::parse(&l.json).unwrap();
    assert_eq!(j.u64_at(&["backup", "used_bytes"]), Some(20 * GIB));
    // An older one that doesn't say it: the room for all of it.
    let mut l = grown("w13grow3", 25 * GIB);
    l.json = l.json.replace("used_bytes", "x");
    l.answers = [None].into();
    l.refused(&[], "no number");
    assert!(l.said("the backup may need 26 GiB"));
}

/// A run that had the room and was cut off has it the next time too, and what
/// it stored is used again: but for what isn't whole.
#[test]
fn w13_w6_a_run_that_was_cut_off_goes_on_where_it_was() {
    let mut l = Lab::new("w13cut");
    let (good, mut bad) = (pack(300_000, 1), pack(200_000, 2));
    bad.1[100_000] ^= 1;
    l.packs = vec![good.clone(), bad.clone()];
    l.stop_in = Some("backup");
    l.failed("stopped by you (Ctrl-C)");
    assert!(l.said("What it stored so far stays on the stick"));
    let need = Adds {
        used: l.used,
        ..Default::default()
    }
    .need();
    let again = |l: &mut Lab, free: u64| {
        (l.stop_in, l.stopped) = (None, false);
        l.packs.clear();
        l.did.clear();
        l.stick.backups = true;
        l.free.bytes = free;
        l.secrets = [Some(PW.into())].into();
    };
    again(&mut l, need - 500_001);
    l.answers = [None].into();
    l.refused(&[], "no number");
    again(&mut l, need - 500_000);
    l.answers = [Some("YES".into())].into();
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
    assert!(
        l.said("An earlier backup was cut off.  The 488 KiB"),
        "{:#?}",
        l.did
    );
    let (fix, save) = (l.at("rustic repair repair index"), l.at("rustic backup"));
    assert!(fix.is_some() && fix < save && l.at("ask Type YES") < fix);
    let m = l.top.p("/backotter/machines/root-1000000000000000001");
    let at = |p: &str| m.join(p).exists();
    assert!(at(&format!("repo/data/{}/{}", &good.0[..2], good.0)));
    assert!(!at(&format!("repo/data/{}/{}", &bad.0[..2], bad.0)));
    // Moved away, and gone once a backup is read back whole.
    assert!(l.log.contains(&format!("{} isn't whole: moved to", bad.0)));
    assert!(
        l.log
            .contains("cut-off: 1 packs that weren't whole, removed")
    );
    assert!(!at("cut-off"));
    // Looking through them takes time: it is counted, and shows.
    assert!(l.said("looking through the 488 KiB that an earlier run stored, and saving up to"));
    let i = l.at("progress   0% (0 B of 488 KiB)").unwrap();
    assert!(l.did[i + 1].contains("0% ("));
    assert_eq!(l.did[i + 2], "progress ends:   100% (488 KiB of 488 KiB)");
    // PARTIAL was read back just the same.
    let (name, _, _) = pack(1000, 9);
    let left = format!("/backotter/machines/{ID}/cut-off/{name}");
    l.top.file(&left, "a part of it");
    again(&mut l, 55 * GIB);
    l.answers = [Some("YES".into())].into();
    assert_eq!(l.go(&["--exclude", "/data"]), End::Partial);
    assert!(!at("cut-off"));
    // A FAIL wasn't.
    l.top.file(&left, "a part of it");
    again(&mut l, 55 * GIB);
    l.answers = [Some("2".into()), Some("YES".into())].into();
    l.ends.push(("check", ran(1, "", "a pack is damaged")));
    l.failed("doesn't read back");
    assert!(at("cut-off"));
    l.ends.clear();
    // Nothing was cut off since: nothing to look for.
    again(&mut l, 55 * GIB);
    l.answers = [Some("2".into()), Some("YES".into())].into();
    assert_eq!(l.go(&[]), End::Pass);
    assert_eq!(l.at("rustic repair"), None);
    assert!(!l.said("was cut off"));
}

/// The folder is chosen in the menu; then it fits, and is left out.
#[test]
fn w13_when_it_may_not_fit_you_choose() {
    let tight = |tag: &str| {
        let mut l = Lab::new(tag);
        // 50 GiB and a tenth, and 4: over by less than /data has.
        l.used = 50 * GIB;
        l.stick.new_free = Some(Free {
            bytes: 59 * GIB - 1_000_000,
            inodes: 99_999,
        });
        l
    };
    let mut l = tight("w13a");
    l.answers = [Some("1".into()), Some("YES".into())].into();
    assert_eq!(l.go(&[]), End::Partial, "{:#?}", l.did);
    assert!(l.said("It may not fit") && l.said("1. Leave out what is in /data ("));
    assert_eq!(l.tags(), ["excluded:/data", "chosen:/data"]);
    let mut l = tight("w13b");
    l.answers = [Some("2".into()), Some("YES".into())].into();
    assert_eq!(l.go(&[]), End::Pass);
    for a in [Some("3"), Some("9"), Some("0"), Some("x"), None] {
        let mut l = tight("w13c");
        l.answers = [a.map(str::to_string)].into();
        l.refused(
            &[],
            if a == Some("3") {
                "you chose to stop"
            } else {
                "no number"
            },
        );
        // Before a new password is asked for.
        assert_eq!(l.at("secret"), None);
    }
    let mut l = tight("w13d");
    l.terminal = false;
    l.refused(&["--password-file", "/tmp/pw"], "to go ahead all the same:");
    for more in ["--exclude FOLDER", "--try-anyway"] {
        let say = format!("say   bko-stick-backup --password-file /tmp/pw {more}");
        assert!(l.did.contains(&say), "{:#?}", l.did);
    }
    let mut l = tight("w13e");
    assert_eq!(l.go(&["--try-anyway"]), End::Pass);
}

#[test]
fn w13_too_few_free_inodes_count_as_too_little_room() {
    let mut l = Lab::new("w13inodes");
    l.stick.new_free = Some(Free {
        bytes: 55 * GIB,
        inodes: 900,
    });
    l.answers = [None].into();
    l.refused(&[], "no number");
    assert!(l.said("files on the stick"));
}

#[test]
fn w13_w6_a_full_stick_fails_and_the_older_backups_stay() {
    let mut l = Lab::second("w13full");
    l.ends
        .push(("backup", ran(1, "", "error: No space left on device")));
    // The one it was at has its length, and nothing in most of it.
    let (whole, mut cut) = (pack(300_000, 1), pack(100_000, 2));
    cut.2 = 40_000_000;
    l.packs = vec![whole.clone(), cut.clone()];
    l.failed("the stick is full");
    assert!(
        l.did
            .contains(&"say   bko-stick-backup --exclude FOLDER".into()),
        "{:#?}",
        l.did
    );
    assert!(l.said("What it stored so far stays on the stick"));
    assert!(l.said("may need less room"));
    let d = l
        .top
        .p("/backotter/machines/root-1000000000000000001/repo/data");
    let at = |p: &(String, Vec<u8>, u64)| d.join(&p.0[..2]).join(&p.0).exists();
    assert!(at(&whole) && !at(&cut));
    assert_eq!(l.snaps.len(), 1);
    assert!(l.tags().is_empty());
    assert_eq!(
        l.restorable().unwrap().get_str("snapshot"),
        Some(l.snaps[0].id.as_str())
    );
}

#[test]
fn w3_a_pulled_stick_is_named() {
    let mut l = Lab::second("w3gone");
    l.ends.push(("backup", ran(1, "", "Device not configured")));
    l.gone = true;
    l.failed("the stick isn't there any more");
    assert!(l.said("Device not configured"));
    assert_eq!(l.at("flush2"), None);
}

// ---- the restore, and a pool with a missing disk ------------------------------------

#[test]
fn w14_a_restore_that_will_refuse_or_ask_is_said_before_the_yes() {
    for (accept, says, tag) in [
        (
            "null",
            "a restore will REFUSE this backup",
            "restore-refused",
        ),
        (
            "\"--accept-x\"",
            "A restore will need a decision",
            "restore-asks",
        ),
    ] {
        let mut l = Lab::new("w14");
        let v = format!(r#"[{{"text": "the odd thing", "accept": {accept}}}]"#);
        l.layout
            .put("restore_refused", crate::json::parse(&v).unwrap());
        assert_eq!(l.go(&[]), End::Partial);
        let yes = l.at("ask Type YES").unwrap();
        assert!(
            l.did[..yes].iter().any(|d| d.contains(says)),
            "{:#?}",
            l.did
        );
        assert!(l.did[..yes].iter().any(|d| d.contains("the odd thing")));
        assert_eq!(l.tags(), [tag]);
        assert_eq!(
            l.restorable().unwrap().get_str("restore"),
            tag.strip_prefix("restore-")
        );
    }
}

/// load's own plan is asked, not only the dump's list; and it takes every
/// FreeBSD system of the corpus.
#[test]
fn w14_loads_own_plan_is_asked() {
    let mut v = crate::json::parse(LAYOUT).unwrap();
    assert_eq!(crate::load::trial::whole(&v), Vec::<String>::new());
    for g in [
        "freebsd14",
        "freebsd15-mirror",
        "ghostbsd26",
        "ghostbsd26-zfs",
        "hardenedbsd15",
        "hardenedbsd15-zfs",
    ] {
        let p = format!("{}/tests/corpus/{g}/src.json", env!("CARGO_MANIFEST_DIR"));
        let v = crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
        assert_eq!(crate::load::trial::whole(&v), Vec::<String>::new(), "{g}");
    }
    let disk = &mut v
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()[0];
    let part = &mut disk
        .get_mut("partitions")
        .and_then(Value::as_array_mut)
        .unwrap()[1];
    part.put(
        "content",
        crate::json::parse(r#"{"type": "no such type"}"#).unwrap(),
    );
    assert!(!crate::load::trial::whole(&v).is_empty());
}

#[test]
fn w16_a_pool_without_one_of_its_disks_is_saved_with_a_warning() {
    let mut l = Lab::new("w16");
    l.source = with(source(), "degraded", DEGRADED);
    assert_eq!(l.go(&[]), End::Pass);
    // The opener's own words for the disk that isn't there.
    assert!(l.said("(mirror-0 DEGRADED, 13835058055282163712 UNAVAIL)"));
    let w = "the ZFS pool zroot is DEGRADED";
    let first = l.did.iter().position(|d| d.contains(w)).unwrap();
    let last = l.did.iter().rposition(|d| d.contains(w)).unwrap();
    assert!(first < l.at("ask Type YES").unwrap());
    assert!(last > l.at("say RESULT").unwrap());
    assert_eq!(l.tags(), ["degraded:zroot"]);
    assert!(l.restorable().unwrap().get("degraded").is_some());
}

#[test]
fn n3_external_disks_are_listed() {
    let mut l = Lab::new("n3");
    l.go(&[]);
    assert!(l.said("Left alone") && l.said("/dev/da1 (Backup Plus): a USB disk"));
}

// ---- files that can't be read ------------------------------------------------------------

#[test]
fn w3_a_file_that_can_not_be_read_is_named_and_makes_it_partial() {
    let mut l = Lab::new("w3unread");
    let at = l.tree_at();
    let err = format!(
        r#"{{"message_type":"error","error":{{"message":"Error: x caused by: {at}/etc/bad: IO error for operation on {at}/etc/bad: Input/output error (os error 5)"}},"during":"archival","item":"{at}/etc/bad"}}
[WARN] ignoring file flags of {at}/etc/odd: Operation not supported (os error 45)
"#
    );
    l.ends.push(("backup", ran(3, "", &err)));
    assert_eq!(l.go(&[]), End::Partial);
    assert!(l.said("/etc/bad isn't in the backup: Input/output error"));
    assert!(l.said("/etc/odd: saved without its file flags"));
    assert_eq!(l.tags(), ["partial:2"]);
    // A name without its file: rustic-bko says so, and ends with 0.
    let gone = |p: &str| {
        format!(
            "[WARN] ignoring error: Error: Failed to map directory entry `{at}{p}` to a backup source entry. (kind: related to input/output operations): caused by: Failed to get metadata for entry: `IO error for operation on {at}{p}: No such file or directory (os error 2)` : (source: IO error)\n"
        )
    };
    let mut l = Lab::new("w3gone0");
    let at2 = l.tree_at();
    let err = (gone("/etc/a") + &gone("/etc/b c")).replace(&at, &at2);
    l.ends.push(("backup", ran(0, "", &err)));
    assert_eq!(l.go(&[]), End::Partial, "{:#?}", l.did);
    assert!(
        l.said("/etc/a isn't in the backup: its folder has the name, and there is no such file")
    );
    assert!(l.said("/etc/b c isn't in the backup"));
    assert_eq!(l.tags(), ["partial:2"]);
    // A warning that nobody knows is no PASS either; one that is known to
    // mean nothing is.
    for (w, end) in [
        (
            "/x: av_quarantined: contents not backed up (5 bytes)",
            End::Partial,
        ),
        ("ignoring generic attribute x: y", End::Partial),
        ("error getting user from uid 1007: none", End::Pass),
        ("TZ=\"x\" not understood, times are in UTC: y", End::Pass),
        ("ignoring error when loading parent tree 12: y", End::Pass),
    ] {
        let mut l = Lab::new("w3warn");
        let err = format!("[WARN] {w}\n");
        l.ends.push(("backup", ran(0, "", &err)));
        assert_eq!(l.go(&[]), end, "{w}");
        assert_eq!(
            l.said(&format!("rustic-bko warns: {w}")),
            end == End::Partial
        );
    }
    // Exit 3 with nothing named is PARTIAL too.
    let mut l = Lab::new("w3unnamed");
    l.ends.push(("backup", ran(3, "", "")));
    assert_eq!(l.go(&[]), End::Partial);
    assert_eq!(l.tags(), ["partial:1"]);
}

/// A file that is missing may be named in what wasn't kept.
#[test]
fn w3_a_log_that_was_cut_short_is_partial() {
    let mut l = Lab::new("w3cut");
    let r = Ran {
        cut: true,
        ..ran(0, "", "[INFO] all well\n")
    };
    l.ends.push(("backup", r));
    assert_eq!(l.go(&[]), End::Partial);
    assert!(l.said("more files may be missing than are named here"));
    assert!(l.tags().contains(&"partial:1".to_string()));
}

#[test]
fn the_archivers_words() {
    let at = "/mnt/bko-src";
    let u = archive::unread(
        "[WARN] /mnt/bko-src/a: Permission denied, saved without its metadata
[WARN] ignoring extended attribute user.x of /mnt/bko-src/b c: Input/output error
[WARN] ignoring error obtaining xargs: Error getting xattrs for `\"/mnt/bko-src/d\"`: `Os { code: 5, kind: Uncategorized, message: \"Input/output error\" }`
[WARN] ignoring attributes of /mnt/bko-src: no
[WARN] ignoring attributes of /mnt: above the tree
[WARN] using no cache
{\"message_type\":\"error\",\"error\":{\"message\":\"x: gone\"},\"during\":\"scan\",\"item\":\"/mnt/bko-src/a\"}",
        at,
    );
    let of: Vec<(&str, &str, bool)> = u
        .iter()
        .map(|u| (u.path.as_str(), u.why.as_str(), u.lost))
        .collect();
    assert_eq!(
        of,
        [
            ("/a", "gone", true),
            (
                "/b c",
                "saved without its extended attribute user.x: Input/output error",
                false
            ),
            (
                "/d",
                "saved without its extended attributes: Input/output error",
                false
            ),
            ("/", "saved without its attributes: no", false),
        ]
    );
    let f = archive::far(r#"{"message_type":"status","seconds_elapsed":9,"seconds_remaining":600,"percent_done":0.5,"total_bytes":2147483648,"bytes_done":1073741824,"error_count":0}"#, None).unwrap();
    assert_eq!(f.says(), "  50% (1 GiB of 2 GiB), about 10 minutes left");
    // A backup on FreeBSD doesn't say how much there is.
    let l =
        r#"{"message_type":"status","seconds_elapsed":60,"bytes_done":1073741824,"error_count":0}"#;
    let f = archive::far(l, Some(4 * GIB)).unwrap();
    assert_eq!(f.says(), "  25% (1 GiB of 4 GiB), about 3 minutes left");
    // Not counted yet, or more than was counted.
    for all in [None, Some(GIB / 2)] {
        let f = archive::far(l, all).unwrap();
        assert_eq!(f.says(), "  1 GiB read so far");
    }
    assert_eq!(archive::time(3), "1 minute");
    assert_eq!(archive::time(3 * 3600), "3 hours");
}

// ---- several backups ------------------------------------------------------------------------

#[test]
fn w6_w19_n10_a_second_backup_is_added_and_the_first_stays() {
    let mut l = Lab::second("w19");
    let first = l.snaps[0].id.clone();
    assert_eq!(l.go(&[]), End::Pass);
    assert_eq!(l.snaps.len(), 2);
    assert_eq!(l.snaps[0].id, first);
    assert_eq!(l.at("rustic init"), None);
    assert!(
        !l.did
            .iter()
            .any(|d| d.contains("forget") || d.contains("prune"))
    );
    assert_eq!(
        l.machine("backups.txt")
            .unwrap()
            .matches(" checked")
            .count(),
        2
    );
    let j = crate::json::parse(&l.json).unwrap();
    assert_eq!(j.get_u64("sequence"), Some(2));
    assert!(j.get_str("layouts_since").is_some());
}

/// Two PCs on one stick: two folders, each with its own password.
#[test]
fn w19_another_pc_gets_its_own_folder() {
    let mut l = Lab::second("w19two");
    l.tree.file("/var/lib/backotter/install-id", "other-pc\n");
    l.secrets = [Some(PW.into()), Some(PW.into())].into();
    l.snaps.clear();
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
    let mut names: Vec<String> = std::fs::read_dir(l.top.p("/backotter/machines"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["other-pc", "root-1000000000000000001"]);
}

#[test]
fn w19_a_bad_install_id_is_refused() {
    let mut l = Lab::new("w19bad");
    l.tree.file("/var/lib/backotter/install-id", "../x");
    l.refused(&[], "isn't an ID");
}

#[test]
fn w21_the_stick_has_a_list_and_the_way_to_restore() {
    let mut l = Lab::new("w21");
    assert_eq!(l.go(&[]), End::Pass);
    let t = l.machine("README.txt").unwrap();
    let id = l.snaps[0].id.clone();
    for w in [
        "bko-holt snapshot-layout",
        "--map ada0=/dev/ada0 --erase /dev/ada0 --only-disk ada0",
        &id,
        "ST500",
    ] {
        assert!(t.contains(w), "{w}: {t}");
    }
    assert!(l.machine("backups.txt").unwrap().contains(" checked"));
    let logs = l.top.p("/backotter/machines/root-1000000000000000001/logs");
    let run = std::fs::read_dir(logs)
        .unwrap()
        .flatten()
        .next()
        .unwrap()
        .path();
    for f in [
        "backup.log",
        "layout.json",
        "source.json",
        "rustic-backup.log",
        "rustic-check.log",
    ] {
        assert!(run.join(f).is_file(), "{f}");
    }
    assert!(
        std::fs::read_to_string(run.join("backup.log"))
            .unwrap()
            .contains("RESULT: PASS")
    );
}

#[test]
fn w22_the_time_and_a_slow_stick_are_said() {
    let mut l = Lab::new("w22");
    l.speed = 4_400_000;
    assert_eq!(l.go(&[]), End::Pass);
    assert!(l.said("takes about 45 minutes"), "{:#?}", l.did);
    assert!(!l.said("at most"));
    assert!(l.said("This stick is slow"));
    let mut l = Lab::new("w22fast");
    assert_eq!(l.go(&[]), End::Pass);
    assert!(l.said("The stick writes") && !l.said("This stick is slow"));
}

// ---- stops ------------------------------------------------------------------------------------

/// A stop at any point closes everything; before the YES nothing is written,
/// after it the backup is a FAIL and the older ones are as they were.
#[test]
fn w6_n1_a_stop_at_any_point_closes_everything() {
    for at in ["look", "open_source", "dump", "look_ends", "answering"] {
        let mut l = Lab::second("stop1");
        l.stop_in = Some(at);
        l.refused(&[], "stopped by you (Ctrl-C)");
    }
    for at in [
        "carry_out",
        "speed",
        "cat",
        "backup",
        "take_off",
        "flush1",
        "put_on",
        "check",
        "dump",
        "read_back",
        "tag",
    ] {
        // ("dump" is the layout's too: only the read-back's counts here.)
        let mut l = Lab::second("stop2");
        let old = l.snaps[0].clone();
        l.stop_in = Some(at);
        match l.go(&[]) {
            End::Fail(w) if at != "dump" => {
                assert!(w.contains("stopped by you (Ctrl-C)"), "{at}: {w}")
            }
            End::Refused(_) if at == "dump" => {}
            e => panic!("{at}: {e:?}"),
        }
        assert!(!l.open && !l.mounted, "{at}");
        assert_eq!((&l.snaps[0].id, &l.snaps[0].tags), (&old.id, &old.tags));
        if let Some(s) = l.snaps.get(1) {
            assert!(
                s.tags.contains(&"bko-unchecked".into()) || at == "tag",
                "{at}"
            );
        }
        assert_eq!(
            l.restorable().unwrap().get_str("snapshot"),
            Some(old.id.as_str())
        );
    }
}

/// A stop, or a failure, at the last tag change: what the list says after it
/// counts, not how the command ended.
#[test]
fn w3_a_backup_that_is_marked_counts() {
    let mut l = Lab::second("w3late");
    (l.stop_in, l.late) = (Some("tag"), true);
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
    assert!(l.said("Ctrl-C came when the backup was already checked and marked"));
    assert!(!l.said("Don't rely"));
    let r = l.restorable().unwrap();
    assert_eq!(r.get_str("snapshot"), Some(l.snaps[1].id.as_str()));
    // The mark is there, and the texts can't be written.
    let mut l = Lab::second("w3texts");
    let p = l.top.p("/restorable.json");
    std::fs::remove_file(&p).unwrap();
    std::fs::create_dir(&p).unwrap();
    assert!(matches!(l.go(&[]), End::Fail(_)));
    assert!(l.said("the backup itself is good") && !l.said("Don't rely"));
    // But not where the stick hasn't confirmed the mark: an error, or it is
    // pulled out, or it can't say.
    let out = "And then the stick was taken out before it said that it has all that was written to it.  Put it back in, start the PC from it, and back up again.";
    let error = "And then the stick didn't say that it has all that was written to it (medium error).  Try again, and use another stick if it happens again.";
    for (pulled, fails, why) in [
        (None, Some("medium error"), error),
        (Some("flush2"), None, out),
        (Some("close_stick"), None, out),
    ] {
        let mut l = Lab::second("w3texts2");
        let p = l.top.p("/restorable.json");
        std::fs::remove_file(&p).unwrap();
        std::fs::create_dir(&p).unwrap();
        l.pulled_after = pulled;
        l.fails.extend(fails.map(|e| ("flush2", e.to_string())));
        assert!(matches!(l.go(&[]), End::Fail(_)));
        assert!(
            !l.said("is good") && !l.said("marked as checked"),
            "{:#?}",
            l.did
        );
        assert!(l.said("RESULT: FAIL.  Don't rely on this backup: "));
        assert!(l.said(why) && l.log.contains(why), "{:#?}", l.did);
        assert!(l.at("wait").is_none());
    }
    // One that can't say gets its time, and no word that the backup is good.
    let mut l = Lab::second("w3texts3");
    let p = l.top.p("/restorable.json");
    std::fs::remove_file(&p).unwrap();
    std::fs::create_dir(&p).unwrap();
    l.fails.push(("flush", "can't".into()));
    assert!(matches!(l.go(&[]), End::Fail(_)));
    assert!(l.said(
        "RESULT: FAIL, after the backup was read back and marked as checked.  What failed: "
    ));
    assert!(
        !l.said("is good") && !l.log.contains("is good") && l.said("This run waited 10 seconds")
    );
    // Nor while the stick can't be let go.
    l.fails.push(("close_stick", "busy".into()));
    (l.answers, l.secrets) = ([Some("YES".into())].into(), [Some(PW.into())].into());
    l.did.clear();
    assert!(matches!(l.go(&[]), End::Fail(_)));
    assert!(l.said("Don't rely"));
}

/// A run that wrote says where its log is; one that didn't has none to name.
#[test]
fn a_run_that_wrote_says_where_its_log_is() {
    let logs = |l: &Lab| -> Vec<String> {
        let said = l.did.iter().filter(|d| d.starts_with("say Logs: "));
        said.map(|d| d["say Logs: ".len()..].to_string()).collect()
    };
    let on_stick = |l: &Lab, end: &End| {
        let said = logs(l);
        let [t] = &said[..] else {
            panic!("{end:?}: {said:?}")
        };
        let at = t.strip_suffix(" on the stick's BKOBACKUP partition.");
        let at = at.unwrap_or_else(|| panic!("{end:?}: {t}"));
        assert!(at.starts_with(&format!("backotter/machines/{ID}/logs/")));
        let log = std::fs::read_to_string(l.top.p(&format!("/{at}/backup.log"))).unwrap();
        assert!(log.contains(&format!("Logs: {at}")) && log.contains("RESULT: "));
    };
    let mut l = Lab::new("logs-pass");
    assert_eq!(l.go(&[]), End::Pass);
    on_stick(&l, &End::Pass);
    let last = l.did.iter().rposition(|d| d.starts_with("say ")).unwrap();
    assert!(l.did[last].contains("You can turn this PC off now"));
    let mut l = Lab::second("logs-fail");
    l.ends.push(("backup", ran(1, "", "error: no")));
    let end = l.go(&[]);
    assert!(matches!(end, End::Fail(_)));
    on_stick(&l, &end);
    // The stick is gone, or failed before it had a folder for the log.
    let memory = ["/var/run/bko-holt/stick-backup.log (in memory: gone at shutdown)."];
    let mut l = Lab::second("logs-gone");
    l.ends.push(("backup", ran(1, "", "Device not configured")));
    l.gone = true;
    assert!(matches!(l.go(&[]), End::Fail(_)));
    assert_eq!(logs(&l), memory);
    let mut l = Lab::new("logs-early");
    l.fails.push(("carry_out", "no".into()));
    assert!(matches!(l.go(&[]), End::Fail(_)));
    assert_eq!(logs(&l), memory);
    // Nothing was written.
    let mut l = Lab::new("logs-dry");
    assert_eq!(l.go(&["--dry-run"]), End::Dry);
    assert_eq!(logs(&l), [""; 0]);
    let mut l = Lab::new("logs-no");
    l.answers = [Some("no".into())].into();
    assert!(matches!(l.go(&[]), End::Refused(_)));
    assert_eq!(logs(&l), [""; 0]);
}

/// The confirm screen's parts are apart, and each begins with its headline.
#[test]
fn the_confirm_screen_has_a_blank_line_between_its_parts() {
    let mut l = Lab::new("blank");
    l.source = with(
        source(),
        "unmounted",
        r#"{"kind": "swap", "name": "ada0p2", "why": "swap: nothing to back up", "partial": false}"#,
    );
    assert_eq!(l.go(&["--exclude", "/data"]), End::Partial);
    let from = l.at("say ==================== Back up").unwrap();
    let to = from
        + l.did[from..]
            .iter()
            .position(|d| d.starts_with("ask Type YES"))
            .unwrap();
    assert_eq!(l.did[from - 1], "say ");
    let screen: Vec<&str> = l.did[from..to].iter().map(|d| &d[4..]).collect();
    // (A part is a headline and what is in from the edge, or only the latter.)
    for (i, t) in screen.iter().enumerate() {
        assert!(!(t.is_empty() && screen[i - 1].is_empty()), "{screen:#?}");
        let head = !t.is_empty() && !t.starts_with([' ', '=']) && !t.starts_with("This PC: ");
        assert!(!head || screen[i - 1].is_empty(), "{t}: {screen:#?}");
    }
    let blank = screen.iter().filter(|t| t.is_empty()).count();
    assert!(blank >= 5, "{screen:#?}");
    for t in [
        "  Partition 4 will be added",
        "  This is this PC's first backup on this stick.",
    ] {
        let i = screen.iter().position(|s| *s == t).unwrap();
        assert_eq!(screen[i - 1], "");
    }
}

/// What the drive has in its own memory is written before the person is told
/// to take it out.
#[test]
fn w3_the_stick_writes_out_its_own_memory() {
    let mut l = Lab::new("w3flush");
    assert_eq!(l.go(&[]), End::Pass);
    let (off, flush) = (l.at("close_stick").unwrap(), l.at("flush2").unwrap());
    assert!(off < flush && flush < l.at("say You can turn this PC off now").unwrap());
    let mut l = Lab::new("w3flush2");
    // A stick that can't: no warning, and one plain line.
    l.fails.push(("flush", "can't".into()));
    assert_eq!(l.go(&[]), End::Pass);
    assert!(!l.said("WARNING") && !l.said("os error"));
    let n = l
        .did
        .iter()
        .filter(|d| d.contains("This stick can't confirm that it has everything"))
        .count();
    assert_eq!(n, 2, "{:#?}", l.did);
    // The program waits, before the result; then it says only what is true.
    let at = |w: &str| l.at(w).unwrap();
    // (Before the read-back too.)
    let waits: Vec<usize> = (0..l.did.len())
        .filter(|i| l.did[*i] == "wait 10")
        .collect();
    assert!(
        matches!(waits[..], [a, _] if at("flush1") < a && a < at("put_on")),
        "{waits:?}"
    );
    assert!(
        at("say This stick can't confirm that it has everything: waiting 10 seconds for it.")
            < waits[1]
    );
    assert!(waits[1] < at("say RESULT: PASS"));
    assert!(
        at("say RESULT: PASS")
            < at(
                "say This stick can't confirm that it has everything.  This run waited 10 seconds for it at the end."
            )
    );
    assert!(l.said("You can turn this PC off now") && !l.said("Leave it in"));
    // Pulled out while it waits.
    let mut l = Lab::new("w3flush5");
    l.fails.push(("flush", "can't".into()));
    l.pulled_after = Some("wait2");
    assert!(matches!(l.go(&[]), End::Fail(_)));
    assert!(l.said("the stick was taken out before") && !l.said("turn this PC off"));
    // One that can tells at once.
    assert_eq!(Lab::new("w3flush6").go(&[]), End::Pass);
    // A stick that couldn't be unmounted is still a FAIL.
    let mut l = Lab::new("w3flush3");
    l.fails.push(("close_stick", "Device busy".into()));
    assert!(matches!(l.go(&[]), End::Fail(_)));
    assert_eq!(l.at("flush2"), None);
}

/// Before the read-back: nothing is read back, marked or named as restorable
/// that the stick hasn't confirmed; a good answer at the end changes nothing.
#[test]
fn w3_only_what_the_stick_confirmed_is_checked_and_marked() {
    let why = "the stick didn't say that it has all that was written to it (medium error)";
    let reset = "the stick didn't say that it has all that was written to it (it was reset)";
    for (verb, said, why) in [
        ("flush1", "medium error", why),
        ("flush1", "it was reset", reset),
    ] {
        let mut l = Lab::new("w3early");
        l.fails.push((verb, said.into()));
        assert_eq!(l.go(&[]).code(), 1);
        let want = format!(
            "say RESULT: FAIL.  Don't rely on this backup: {why}.  Try again, and use another stick if it happens again."
        );
        assert!(l.did.contains(&want), "{:#?}", l.did);
        assert!(l.at("rustic check").is_none() && l.at("put_on").is_some());
        assert!(l.tags().contains(&"bko-unchecked".to_string()));
        assert!(l.restorable().is_none() && !l.said("Put it back in"));
    }
    // An error of its own after the YES: nothing is written.
    let mut l = Lab::new("w3early0");
    l.fails.push(("flush0", "medium error".into()));
    l.refused(&[], "the stick reports an error of its own: medium error.  Try again, and use another stick if it happens again");
    assert!(l.at("carry_out").is_none());
    let mut l = Lab::new("w3early2");
    l.pulled_after = Some("flush1");
    l.fails.push(("flush1", "no answer".into()));
    assert_eq!(l.go(&[]).code(), 1);
    assert!(l.said("the stick isn't there any more") && !l.said("another stick"));
    assert!(l.at("rustic check").is_none());
}

/// Keys or data without a config: backups may be in it.
#[test]
fn n10_a_repository_without_its_config_is_never_written_over() {
    for left in ["keys/ab", "data/ab/cd", "snapshots/x"] {
        let mut l = Lab::second("n10conf");
        let repo = l.top.p("/backotter/machines/root-1000000000000000001/repo");
        std::fs::remove_dir_all(&repo).unwrap();
        l.top.file(
            &format!("/backotter/machines/root-1000000000000000001/repo/{left}"),
            "x",
        );
        l.refused(&[], "its file config is missing");
        aside(&l);
        assert_eq!(l.at("rustic init"), None);
        assert!(repo.join(left).exists());
    }
    // An `init` that was cut off: beside it, and it goes.
    let mut l = Lab::new("n10init");
    l.top.file(
        "/backotter/machines/root-1000000000000000001/repo.new/keys/ab",
        "x",
    );
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
    let m = l.top.p("/backotter/machines/root-1000000000000000001");
    assert!(m.join("repo/config").exists() && !m.join("repo.new").exists());
}

/// The PC's disks are closed also when the stick failed, and what stays open
/// is said.
#[test]
fn n1_the_source_is_closed_whatever_happened() {
    let mut l = Lab::new("n1");
    l.fails.push(("close_source", "zpool export: busy".into()));
    assert_eq!(l.go(&[]), End::Pass);
    assert!(l.said("still open, for reading only: zpool export: busy"));
    assert!(l.at("close_source").unwrap() < l.at("close_stick").unwrap());
}

/// An installed system's own /.bko-holt is left out, as a restore leaves it
/// out; so are a dataset's visible snapshots.
#[test]
fn w5_snapshots_that_show_as_folders_are_not_saved() {
    let mut l = Lab::new("w5zfs");
    l.tree.dir("/.zfs/snapshot").dir("/.bko-holt");
    assert_eq!(l.go(&[]), End::Pass);
    let at = l.tree_at();
    for g in ["/.zfs", "/.bko-holt"] {
        assert!(
            l.args().contains(&format!("--glob !{at}{g}")),
            "{}",
            l.args()
        );
    }
}

#[test]
fn the_command_line() {
    let p = |a: &[&str]| parse(&a.iter().map(ToString::to_string).collect::<Vec<_>>());
    let o = p(&[
        "--dry-run",
        "--exclude",
        "/a",
        "--leave-empty",
        "/dev/ada0p5",
        "--leave-out",
        "t/v",
        "--try-anyway",
        "--accept-unconfirmed",
        "--wipe-old-backups",
        "--password-file",
        "/tmp/p",
        "--poweroff",
    ])
    .unwrap();
    assert!(o.dry && o.anyway && o.accept && o.wipe && o.poweroff);
    assert_eq!(
        (o.exclude, o.leave_empty, o.leave_out),
        (vec!["/a".into()], vec!["ada0p5".into()], vec!["t/v".into()])
    );
    assert!(p(&["--exclude", "a"]).is_err() && p(&["--exclude"]).is_err() && p(&["x"]).is_err());
    let mut l = Lab::new("wipe");
    l.go(&["--wipe-old-backups"]);
    assert!(l.at("wipe").is_some());
    // It doesn't say that the older backups are there still.
    let mut l = Lab::new("wipe2");
    l.fails.push(("speed", "gone".into()));
    assert!(matches!(l.go(&["--wipe-old-backups"]), End::Fail(_)));
    assert!(l.said("Nothing was written to this PC's disks") && !l.said("older backups"));
}

/// Every name of a file counts, and nothing in a folder that is left out.
#[test]
fn w22_how_much_there_is_to_read() {
    let t = Tree::new("w22reads");
    t.file("/a", "123")
        .file("/usr/home/ann/x", "12345")
        .file("/usr/home/b", "7")
        .file("/data/y", "1");
    std::fs::hard_link(t.p("/a"), t.p("/a2")).unwrap();
    let at = t.root().to_string_lossy().into_owned();
    let go = std::sync::atomic::AtomicBool::new(false);
    assert_eq!(room::reads(t.root(), &[], &go), Some(13));
    let skip = room::skipped(&at, "/data", "/usr/home");
    assert_eq!(room::reads(t.root(), &skip, &go), Some(12));
    // Of /home, each user's folder is saved, empty; so is a file beside them.
    let skip = room::skipped(&at, "/usr/home", "/usr/home");
    assert_eq!(room::reads(t.root(), &skip, &go), Some(8));
    let stop = std::sync::atomic::AtomicBool::new(true);
    assert_eq!(room::reads(t.root(), &[], &stop), None);
}

#[test]
fn w3_a_step_that_ended_well_says_all_of_it() {
    use archive::Far;
    let f = Far {
        done: 990,
        of: Some(1000),
        left: Some(50),
    };
    let says = |f: Far, code, show| f.ended(code, show).map(|f| f.says());
    let all = |s: &str| Some(s.to_string());
    // What the backup reads is our own count of the tree.
    for code in [0, 3] {
        assert_eq!(
            says(f, Some(code), Show::Tree(&[])),
            all("  100% (990 B of 990 B)")
        );
    }
    // The check's is rustic-bko's: one that read less never says 100%.
    let whole = Far { done: 1000, ..f };
    assert_eq!(
        says(whole, Some(0), Show::Yes),
        all("  100% (1000 B of 1000 B)")
    );
    assert_eq!(says(f, Some(0), Show::Yes), all("  99% (990 B of 1000 B)"));
    for (code, show) in [
        (Some(1), Show::Yes),
        (Some(3), Show::Yes),
        (Some(1), Show::Tree(&[])),
        (None, Show::Tree(&[])),
    ] {
        assert_eq!(says(whole, code, show), None);
    }
    // It read more than we had counted.
    let f = Far { of: None, ..f };
    assert_eq!(
        says(f, Some(0), Show::Tree(&[])),
        all("  100% (990 B of 990 B)")
    );
}

/// On a terminal of 20 rows.
#[test]
fn w1_a_long_confirm_screen_has_what_matters_above_the_question() {
    let low = |tag: &str| {
        let mut l = Lab::new(tag);
        l.rows = Some(20);
        l.stick.says = vec![
            "The stick: /dev/da0 (SanDisk Ultra, 57.3 GiB, serial 4C53).".into(),
            "Partition 4 will be added to the stick for the backups (55.3 GiB).  Partitions 1 to 3 stay as they are.".into(),
        ];
        l
    };
    let mut l = low("w1-pages");
    // (Enter at each of its two pages.)
    let enter = || Some(String::new());
    l.answers = [enter(), enter(), Some("YES".into())].into();
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
    let yes = l.at("ask Type YES").unwrap();
    let is_enter = |d: &String| d == "ask -- Enter: go on --";
    let enter = l.did.iter().rposition(is_enter).unwrap();
    let last = &l.did[enter + 1..yes];
    assert!(last.len() < 20 && last[1..].iter().all(|d| d.starts_with("show ")));
    for w in [
        "Once more, before you type YES",
        "/dev/ada0 (ST500, ",
        "serial S1)",
        "The stick: /dev/da0 (SanDisk Ultra, 57.3 GiB, serial 4C53)",
        "Partition 4 will be added",
        "Backup Plus",
    ] {
        assert!(last.iter().any(|d| d.contains(w)), "{w}: {last:#?}");
    }
    // The log has each line once, and whole.
    assert_eq!(
        l.log.matches("Partitions 1 to 3 stay as they are.").count(),
        1
    );
    assert!(l.log.contains("(55.3 GiB).  Partitions 1 to 3 stay"));
    // No page is higher than the screen.
    let shown = |d: &[String]| d.iter().filter(|d| d.starts_with("show ")).count();
    let pages: Vec<usize> = l.did.split(is_enter).map(shown).collect();
    assert_eq!(pages.len(), 3);
    assert!(pages.iter().all(|n| *n < 20), "{pages:?}");

    // With more disks than it has room for, those are named alone.
    let mut l = low("w1-disks");
    for i in 1..9 {
        l.source = with(
            l.source,
            "disks",
            &format!(
                r#"{{"name": "ada{i}", "dev": "/dev/ada{i}", "model": "ST500", "serial": "S{i}", "size_bytes": 500000000000}}"#
            ),
        );
    }
    l.answers = (0..9).map(|_| Some(String::new())).collect();
    l.go(&[]);
    let yes = l.at("ask Type YES").unwrap();
    let from = l.at("show ============ Once more").unwrap();
    assert!(yes - from < 20);
    assert!(
        l.did[from..yes]
            .iter()
            .any(|d| d.contains("/dev/ada0, /dev/ada1, "))
    );

    // A dry run asks for no YES, so nothing comes twice.
    let mut l = low("w1-dry");
    l.answers = [Some(String::new())].into();
    assert_eq!(l.go(&["--dry-run"]), End::Dry);
    assert_eq!(l.answers.len(), 0);
    assert!(l.at("show ============ Once more").is_none());
    // Nor does a terminal that is high enough, or says nothing, stop.
    for rows in [None, Some(0), Some(60)] {
        let mut l = low("w1-high");
        l.rows = rows;
        assert_eq!(l.go(&[]), End::Pass);
        assert!(l.at("ask -- Enter").is_none() && l.at("show").is_none());
    }
    // What lacks is said again, and Ctrl-C at a page stops the run.
    let mut l = low("w1-partial");
    l.answers = (0..3).map(|_| Some(String::new())).collect();
    l.go(&["--exclude", "/data"]);
    let from = l.at("show ============ Once more").unwrap();
    assert!(
        l.did[from..]
            .iter()
            .any(|d| d.contains("This backup will be PARTIAL."))
    );
    let mut l = low("w1-stop");
    l.stop_in = Some("answering");
    l.refused(&[], "stopped by you (Ctrl-C)");
    assert!(l.at("ask Type YES").is_none());
}

#[test]
fn w1_what_was_typed_ahead_answers_no_question() {
    let mut l = Lab::new("w1-ahead");
    l.ahead = ["YES".to_string()].into();
    l.answers = [Some("no".into())].into();
    l.refused(&[], "YES wasn't typed");
    // Nor a numbered one.
    let mut l = Lab::new("w1-ahead-n");
    l.ahead = ["1".to_string()].into();
    l.free.bytes = 10 * GIB;
    l.stick.new_free = Some(Free {
        bytes: 8 * GIB,
        inodes: 100_000,
    });
    l.answers = [Some("99".into())].into();
    l.refused(&[], "no number of the list was typed");
    // A pipe isn't a terminal: its answers are all there from the start.
    let mut l = Lab::new("w1-pipe");
    l.terminal = false;
    l.ahead = [PW, PW, "YES"].map(String::from).into();
    l.answers.clear();
    l.secrets.clear();
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
}

#[test]
fn w18_what_was_typed_ahead_is_no_password() {
    // While the disks are opened: Enter, and "u" twice.
    for early in [vec![""], vec!["u", "u"]] {
        let mut l = Lab::new("w18-ahead");
        l.typed_in = early.iter().map(|t| ("open_source", *t)).collect();
        assert_eq!(l.go(&[]), End::Pass, "{early:?}: {:#?}", l.did);
        assert_eq!(l.password.as_deref(), Some(PW), "{early:?}");
        // Nor does it show, from the start to the last password.
        let at = |w: &str| l.at(w).unwrap();
        assert!(at("echo off") < at("open_source"));
        assert!(at("secret The same") < at("echo on") && at("echo on") < at("ask Type YES"));
    }
    // While a wrong one is tried.
    let mut l = Lab::second("w18-ahead-again");
    l.secrets = ["wrong", PW].map(|t| Some(t.into())).into();
    l.typed_in = vec![("snapshots", "")];
    assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
    let did = |w: &str| l.did.iter().filter(|d| d.starts_with(w)).count();
    assert_eq!((did("secret"), did("echo off"), did("echo on")), (2, 1, 1));
    // With the password in a file there is nothing to hide.
    let mut l = Lab::new("w18-file");
    assert_eq!(l.go(&["--password-file", "/x"]), End::Pass);
    assert!(l.at("echo").is_none());
}

/// A pipe's next line isn't another try, but the answer to the next question.
#[test]
fn w18_a_pipe_has_one_try() {
    let mut l = Lab::second("w18-pipe");
    l.terminal = false;
    l.secrets.clear();
    l.ahead = ["wrong", PW, "YES"].map(String::from).into();
    l.refused(&[], "the password doesn't open");
    assert_eq!(l.did.iter().filter(|d| d.starts_with("secret")).count(), 1);
    assert!(!l.said("third try") && !l.said("Try again"));
    assert_eq!(l.ahead.len(), 2);
}

#[test]
fn n11_the_hint_to_wipe_has_the_options_given() {
    for (given, want) in [
        (vec![], "flags --wipe-old-backups"),
        (
            vec!["--try-anyway", "--exclude", "/data"],
            "flags --try-anyway --exclude /data --wipe-old-backups",
        ),
        (vec!["--wipe-old-backups"], "flags --wipe-old-backups"),
    ] {
        let mut l = Lab::new("n11-hint");
        l.go(&given);
        assert_eq!(l.did[l.at("flags").unwrap()], want);
    }
}

/// The rows that LINES take, with the question's.
fn rows(l: &Lab, lines: &[String]) -> usize {
    let shown = lines.iter().filter_map(|d| d.strip_prefix("show "));
    1 + shown.map(|d| screen::height(d, l.cols)).sum::<usize>()
}

#[test]
fn w1_once_more_fits_with_many_disks_and_long_names() {
    let once = |l: &mut Lab| -> Vec<String> {
        l.answers = (0..40).map(|_| Some(String::new())).collect();
        l.go(&[]);
        let yes = l.at("ask Type YES").unwrap();
        let from = l.at("show ============ Once more").unwrap();
        l.did[from - 1..yes].to_vec()
    };
    let more = |l: &mut Lab, list: &str, n: usize| {
        for i in 2..n {
            let d = format!(
                r#"{{"name": "da{i}", "dev": "/dev/da{i}", "model": "Backup Plus", "serial": "S{i}", "size_bytes": 500000000000, "why": "a USB disk"}}"#
            );
            l.source = with(l.source.clone(), list, &d);
        }
    };
    // Disks left alone: by name.
    let mut l = Lab::new("w1-left");
    l.rows = Some(20);
    more(&mut l, "left_out", 12);
    let t = once(&mut l);
    assert!(rows(&l, &t) <= 20, "{t:#?}");
    assert!(
        t.iter().any(|d| d.contains("/dev/da1, /dev/da2, ")),
        "{t:#?}"
    );
    // So many that their names fill the screen: counted.
    let mut l = Lab::new("w1-counted");
    l.rows = Some(20);
    more(&mut l, "left_out", 120);
    let t = once(&mut l);
    assert!(rows(&l, &t) <= 20, "{t:#?}");
    assert!(
        t.contains(&"show   119 disks, named above".into()),
        "{t:#?}"
    );
    assert!(t.contains(&"show   /dev/ada0".into()), "{t:#?}");

    // A name without a blank that is longer than the terminal: its rows count,
    // also where the lines alone would fit.
    let long = format!("The stick: {}.", "x".repeat(900));
    let mut l = Lab::new("w1-long");
    l.stick.says = vec![long];
    let lines = {
        l.rows = None;
        l.answers = [None].into();
        l.go(&[]);
        l.did.iter().filter(|d| d.starts_with("say")).count()
    };
    l = Lab::new("w1-long2");
    l.stick.says = vec![format!("The stick: {}.", "x".repeat(900))];
    l.rows = Some(lines + 2);
    l.answers = (0..9).map(|_| Some(String::new())).collect();
    l.go(&[]);
    assert!(l.at("ask -- Enter: go on --").is_some(), "{:#?}", l.did);
}

/// The result is known, and the stick is pulled out, or gives an error when it
/// is told to write out its own memory: words, exit status and log agree.
#[test]
fn w3_no_pass_for_a_stick_that_isnt_there_at_the_end() {
    let out = "the stick was taken out before it said that it has all that was written to it";
    let out = &format!("{out}.  Put it back in, start the PC from it, and back up again.");
    let error = "the stick didn't say that it has all that was written to it (medium error).  Try again, and use another stick if it happens again.";
    for (pulled, fails, why) in [
        (Some("close_stick"), None, out.as_str()),
        (Some("flush2"), None, out),
        (None, Some("Device not configured (os error 6)"), out),
        (None, Some("medium error"), error),
    ] {
        for args in [&[][..], &["--exclude", "/data"]] {
            let mut l = Lab::new("w3end");
            l.pulled_after = pulled;
            l.fails.extend(fails.map(|e| ("flush2", e.to_string())));
            let end = l.go(args);
            assert_eq!(end.code(), 1, "{end:?}");
            let want = format!("say RESULT: FAIL.  Don't rely on this backup: {why}");
            assert!(l.did.contains(&want), "{:#?}", l.did);
            for no in [
                "RESULT: PASS",
                "RESULT: PARTIAL",
                "turn this PC off",
                "is good",
                "WARNING",
            ] {
                assert!(!l.said(no), "{no}: {:#?}", l.did);
            }
            assert!(l.log.contains("RESULT: FAIL.") && l.said("(in memory: gone at shutdown)"));
            assert!(fails.is_none_or(|e| l.log.contains(e)));
        }
    }
}

#[test]
fn w9_ctrl_backslash_is_a_stop_as_ctrl_c_is() {
    for (by, words) in [
        ("SIGQUIT", "stopped by you (Ctrl-\\)"),
        ("SIGINT", "stopped by you (Ctrl-C)"),
        ("SIGTERM", "stopped by SIGTERM"),
    ] {
        let mut l = Lab::new("w9-key");
        (l.stop_by, l.stop_in) = (by, Some("speed"));
        assert!(matches!(l.go(&[]), End::Fail(_)));
        assert!(l.said(words), "{:#?}", l.did);
    }
}

/// A stick that gives the same error each time it is asked: the person is told
/// before the writing, and decides.
#[test]
fn w3_a_stick_that_can_not_confirm_is_asked_about_before_the_writing() {
    let cant = "say This stick can't confirm that it has saved everything: odd (x).  The backup will still be read back and checked.";
    let lab = |name: &str, answer: Option<&str>| {
        let mut l = Lab::new(name);
        l.fails.push(("flush", "odd (x)".into()));
        l.answers = [Some("YES".into()), answer.map(Into::into)].into();
        l
    };
    for a in ["y", "Y"] {
        let mut l = lab("w3odd", Some(a));
        assert_eq!(l.go(&[]), End::Pass, "{:#?}", l.did);
        let at = [
            "ask Type YES",
            cant,
            "ask Go on?  y: go on   Enter: stop: ",
            "carry_out",
        ];
        assert!(at.map(|w| l.at(w).unwrap()).is_sorted(), "{:#?}", l.did);
        assert_eq!(l.did.iter().filter(|d| *d == "wait 10").count(), 2);
        assert!(l.said("This run waited 10 seconds for it at the end.") && !l.said("WARNING"));
    }
    let chose = "you chose to stop, as this stick can't confirm that it has saved everything";
    for a in [None, Some(""), Some("n"), Some("x")] {
        let mut l = lab("w3odd2", a);
        l.refused(&[], chose);
        assert!(l.at("carry_out").is_none());
    }
    // No terminal: it stops, unless the option says so.
    let mut l = lab("w3odd3", None);
    (l.terminal, l.answers) = (false, [Some("YES".into())].into());
    l.refused(
        &["--password-file", "/tmp/pw"],
        "or add --accept-unconfirmed: the backup is then still read back and checked",
    );
    let mut l = lab("w3odd4", None);
    assert_eq!(l.go(&["--accept-unconfirmed"]), End::Pass);
    assert!(l.did.contains(&cant.to_string()) && !l.said("Go on?"));
    // Not the same one each time.
    let mut l = Lab::new("w3odd6");
    l.fails.push(("flush0", "it was reset".into()));
    l.refused(
        &[],
        "the stick doesn't answer as it should: it was reset.  Try again",
    );
    // Another error later is a FAIL all the same.
    for at in ["flush1", "flush2"] {
        let mut l = Lab::new("w3odd5");
        l.fails
            .extend([("flush0", "odd (x)".into()), (at, "medium error".into())]);
        l.answers = [Some("YES".into()), Some("y".into())].into();
        assert_eq!(l.go(&[]).code(), 1);
        assert!(
            l.said("Don't rely on this backup: the stick didn't say") && l.said("(medium error)")
        );
    }
    // It had the command, and then it hasn't: no stick that can't say.
    for at in ["flush1", "flush2"] {
        let mut l = Lab::new("w3odd7");
        l.fails.push((at, "can't".into()));
        assert_eq!(l.go(&[]).code(), 1);
        assert!(l.said("(it says that it has no such command, and it did it before)"));
        assert!(l.at("wait").is_none() && !l.said("can't confirm"));
    }
    // It did it only before the read-back, and that counts too; but the answer
    // that the person agreed to is no contradiction.
    for (first, done, last, code) in [
        ("can't", "", "can't", 1),
        ("odd (x)", "", "can't", 1),
        ("odd (x)", "done after a reset", "can't", 1),
        ("odd (x)", "", "odd (x)", 0),
    ] {
        let mut l = Lab::new("w3odd8");
        l.fails
            .extend([("flush0", first.into()), ("flush2", last.into())]);
        if !done.is_empty() {
            l.fails.push(("flush1", done.into()));
        }
        l.answers = [Some("YES".into()), Some("y".into())].into();
        assert_eq!(l.go(&[]).code(), code, "{first} {last}: {:#?}", l.did);
        let no = "(it says that it has no such command, and it did it before)";
        assert_eq!(l.said(no), code == 1);
    }
}

/// The file NAME, or the last one in the folder NAME, under TOP.
fn newest(top: &Path, name: &str) -> PathBuf {
    let mut found = Vec::new();
    let mut dirs = vec![top.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for f in std::fs::read_dir(d).unwrap() {
            let p = f.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.ends_with(name) || p.parent().unwrap().ends_with(name) {
                found.push(p);
            }
        }
    }
    found.sort();
    found.pop().unwrap_or_else(|| panic!("no {name}"))
}

#[test]
fn w3_what_was_written_last_is_read_back_where_the_stick_didnt_confirm_it_at_once() {
    let lab = |answer: &str| {
        let mut l = Lab::new("w3late");
        l.fails.push(("flush2", answer.into()));
        l
    };
    let yes = || [Some("YES".into()), Some("y".into())].into();
    // At the first try: nothing to read.
    let mut l = Lab::new("w3late0");
    assert_eq!(l.go(&[]), End::Pass);
    assert!(l.at("read_again").is_none());
    let differs = "what was written last doesn't read back from the stick as it was";
    for answer in ["done after a reset", "can't", "odd (x)"] {
        let lab = || {
            let mut l = lab(answer);
            if answer != "done after a reset" {
                l.fails.push(("flush0", answer.into()));
                l.fails.push(("flush1", answer.into()));
            }
            l.answers = yes();
            l
        };
        let mut l = lab();
        assert_eq!(l.go(&[]), End::Pass, "{answer}: {:#?}", l.did);
        let at = ["flush2", "read_again", "read_ends", "say RESULT: PASS"];
        assert!(at.map(|w| l.at(w).unwrap()).is_sorted(), "{:#?}", l.did);
        assert!(l.log.contains("what was written last reads back"));
        // Any of it lost.
        for lost in [
            "repo/snapshots",
            store::RESTORABLE,
            store::README,
            store::BACKUPS_TXT,
            "backup.log",
        ] {
            let mut l = lab();
            l.loses = Some(lost);
            l.failed(differs);
            assert!(l.at("read_ends").is_some(), "{lost}");
        }
        // Or it can't be read.
        let mut l = lab();
        l.loses = Some("a folder");
        l.failed("what was written last can't be read back from the stick: ");
        assert!(l.at("read_ends").is_some());
        let mut l = lab();
        l.fails.push(("read_again", "it can't be mounted".into()));
        l.failed("what was written last can't be read back from the stick: it can't be mounted");
        let mut l = lab();
        l.fails.push(("read_ends", "busy".into()));
        l.failed("the stick can't be let go: busy");
    }
    // Pulled out meanwhile: that is the reason.
    let mut l = lab("done after a reset");
    l.fails.push(("read_again", "not there".into()));
    l.pulled_after = Some("read_again");
    l.failed("the stick was taken out before it said that it has all that was written to it");
}
