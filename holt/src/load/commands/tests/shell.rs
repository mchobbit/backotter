//! The plans' scripts really run, with fake programs in place of the ones
//! that would change this machine.

use std::fs::{File, FileTimes};
use std::path::Path;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

/// Fake programs for the boot stage's scripts run by sh: a directory of
/// sh scripts under DIR, for PATH.  A child process writes them, so that no
/// fd of this one has one open for writing when another test's thread forks
/// (its exec would fail with ETXTBSY).
pub(crate) fn fakes(dir: &Path, fakes: &[(&str, String)]) -> String {
    // autorewritten
    static N: AtomicUsize = AtomicUsize::new(0);
    let bin = dir.join(format!("bin{}", N.fetch_add(1, Ordering::SeqCst)));
    let texts = bin.join(".texts");
    std::fs::create_dir_all(&texts).unwrap();
    for (name, body) in fakes {
        std::fs::write(texts.join(name), format!("#!/bin/sh\n{body}\n")).unwrap();
    }
    if !fakes.is_empty() {
        let copy = "cp \"$1\"/.texts/* \"$1\" && chmod 755 \"$1\"/*";
        let mut sh = Command::new("/bin/sh");
        let done = sh.args(["-c", copy, "sh"]).arg(&bin).status();
        assert!(done.unwrap().success());
    }
    bin.display().to_string()
}

/// SCRIPT run by sh with BIN first on PATH (or PATH alone, when
/// given), $R for the chroot's / and TMPDIR for mktemp.
pub(crate) fn run_script(
    script: &str,
    bin: &str,
    root: &Path,
    tmp: &Path,
    path: Option<&str>,
) -> Output {
    run_script_in(&["/bin/sh"], script, bin, root, tmp, path)
}

/// `run_script` by the shell SH (its program and arguments before -c).
pub(super) fn run_script_in(
    sh: &[&str],
    script: &str,
    bin: &str,
    root: &Path,
    tmp: &Path,
    path: Option<&str>,
) -> Output {
    // autorewritten
    std::fs::create_dir_all(tmp).unwrap();
    let path = path.map_or_else(|| format!("{bin}:/usr/bin:/bin"), str::to_string);
    Command::new(sh[0])
        .args(&sh[1..])
        .args(["-c", script])
        .env("R", root)
        .env("TMPDIR", tmp)
        .env("PATH", path)
        .output()
        .unwrap()
}

/// The shells a script is tried in where the shell matters (traps): /bin/sh
/// (dash on Debian), and bash and busybox sh where they are installed.
pub(super) fn shells() -> Vec<Vec<&'static str>> {
    let is_here = |sh: &Vec<&str>| {
        let mut shell = Command::new(sh[0]);
        let run = shell.args(&sh[1..]).args(["-c", "true"]).output();
        run.is_ok_and(|o| o.status.success())
    };
    let others = [vec!["bash"], vec!["busybox", "sh"]];
    let others = others.into_iter().filter(is_here);
    std::iter::once(vec!["/bin/sh"]).chain(others).collect()
}

/// The signals that end a load, and the status of a shell that exits on each:
/// but for those that this process ignores (HUP under nohup, INT in a
/// background job), which its shells ignore too and can't trap.
pub(super) fn signals() -> Vec<(&'static str, i32)> {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let ignored = status.lines().find_map(|l| l.strip_prefix("SigIgn:"));
    let ignored = ignored.map_or(0, |mask| u64::from_str_radix(mask.trim(), 16).unwrap());
    [("TERM", 15), ("HUP", 1), ("INT", 2)]
        .into_iter()
        .filter(|(_, n)| ignored & (1 << (n - 1)) == 0)
        .map(|(name, n)| (name, 128 + n))
        .collect()
}

/// Whether bash is here; said to be missing when it isn't.
pub(super) fn has_bash() -> bool {
    let runs = Command::new("bash").args(["-c", "true"]).output().is_ok();
    if !runs {
        eprintln!("skipped: no bash");
    }
    runs
}

pub(super) fn out_of(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

pub(super) fn err_of(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// Sets the times of P, a file or directory, to fixed old ones (as a
/// restored tree's are the source's), and returns its mtime.
pub(super) fn age(p: &Path) -> SystemTime {
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_934_245);
    let times = FileTimes::new().set_accessed(old).set_modified(old);
    File::open(p).unwrap().set_times(times).unwrap();
    mtime(p)
}

pub(super) fn mtime(p: &Path) -> SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

/// STEPS run by bash in order, up to step I killed before its Nth command
/// (STOP; None: all of them), those in a `$(...)` counted with the others,
/// with `cp`, `rm`, `cat` and `sed` half done on the way: a file made empty
/// first, a directory filled or emptied entry by entry, half of the output
/// written.  Whether it was killed.
pub(super) fn run_steps(steps: &[String], bin: &str, stop: Option<(usize, usize)>) -> bool {
    // autorewritten
    let count = format!("{bin}/.count");
    let _ = std::fs::remove_file(&count);
    let mut script = r#"set -T
half() { printf %s "${1:0:${#1}/2}"; printf %s "${1:${#1}/2}"; }
cat() { local o; o=$(command cat "$@" && echo .) || return; half "${o%.}"; }
sed() { local o; o=$(command sed "$@" && echo .) || return; half "${o%.}"; }
cp() { local r=; [ "$1" != -a ] || { r=-a; shift; }; if [ -d "$1" ]; then mkdir -p "$2"; for i in "$1"/*; do [ ! -e "$i" ] || command cp $r "$i" "$2"; done; touch -r "$1" "$2"; else : > "$2"; command cp $r "$1" "$2"; fi; }
rm() { shift; for i; do if [ -d "$i" ]; then for j in "$i"/*; do command rm -rf "$j"; done; fi; command rm -rf "$i"; done; }
"#
    .to_string();
    for (i, step) in steps.iter().enumerate() {
        let trap = match stop {
            Some((at, _)) if i > at => break,
            Some((at, n)) if i == at => {
                format!(
                    "step=$BASHPID; trap 'echo >> {count}; mapfile -t n < {count}; [ ${{#n[@]}} -le {n} ] || kill -9 $step $BASHPID' DEBUG\n"
                )
            }
            _ => String::new(),
        };
        script += &format!("(\n{trap}{step}\n) || exit\n");
    }
    let o = Command::new("bash")
        .args(["-c", &script])
        .env("PATH", format!("{bin}:/usr/bin:/bin"))
        .output()
        .unwrap();
    let killed = o.status.code() == Some(128 + 9);
    assert!(killed || o.status.success(), "{script}: {o:?}");
    killed
}

/// STEPS, stopped at every point there is, each time from the tree that
/// FRESH makes (in the last step also from what a stop before it left), and
/// run again from the first: what STATE says at the end is what it says
/// after a run without a stop, and nothing is left in RUN.  Run once more,
/// after they ended, they change nothing.
pub(super) fn stopped_anywhere_and_run_again(
    name: &str,
    steps: &[String],
    bin: &str,
    run: &Path,
    fresh: &dyn Fn(),
    state: &dyn Fn() -> String,
) {
    // autorewritten
    let anew = || {
        let _ = std::fs::remove_dir_all(run);
        std::fs::create_dir_all(run).unwrap();
        fresh();
    };
    let whole = || {
        assert!(!run_steps(steps, bin, None));
        state()
    };
    anew();
    let right = whole();
    assert_eq!(whole(), right, "{name}: run again after its end");
    let last = steps.len() - 1;
    for again in [false, true] {
        for i in if again { last } else { 0 }..=last {
            for n in 0.. {
                anew();
                if again {
                    assert!(run_steps(steps, bin, Some((last, 0))));
                }
                if !run_steps(steps, bin, Some((i, n))) {
                    assert!(n > 0, "{name}: {}", steps[i]);
                    break;
                }
                assert_eq!(
                    whole(),
                    right,
                    "{name}: step {i} stopped after {n} commands ({again})"
                );
            }
        }
    }
    assert_eq!(std::fs::read_dir(run).unwrap().count(), 0, "{name}: left");
}
