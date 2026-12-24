//! What a memory filesystem or an overlay was mounted over (a tmpfs at /opt, a
//! directory with files) comes back from where the backup has it through another
//! mount (/mnt/top/@rootfs/opt, below a btrfs's top level; `covered::mounted_over`,
//! `Builder::over`), and what it has at the place itself is left out: that may be
//! of the memory filesystem, or be the same files again.
//!
//! But no dump tells what went into the backup.  Without the other mount
//! (/mnt/top left out of it), what it has at the place is all there is, and in a
//! backup of a copy of the tree with nothing mounted on it those are the files
//! themselves.  So the restore stage asks the snapshot for each such place
//! (`ask`), by a listing of the one directory, before the restore:
//!   - it has files there: the globs for that go into the restore's glob file;
//!   - it has none: the file stays as it is without them, and a warning says so;
//!   - it can't be told: the stage fails.
//!
//! rustic-bko exits with 1 for a path that isn't there, as for any failure.  So the
//! directories above are listed as well then, from `/` on: if one doesn't have the
//! next name of the path, that isn't there; if one can't be listed, or all have
//! it, the listing failed for another reason.  restic-bko exits with 0, and lists
//! nothing.

use super::commands::Cmd;
use super::rawvol::{is_restic, snapshot_path};
use super::{RUN_DIR, shell_quote};
use std::path::Path;

/// A place where such a one was, whose files come back from FROM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Over {
    pub at: String,
    pub from: String,
    /// What to put before the restore's other globs for that.
    pub globs: Vec<String>,
}

/// The restore's glob file.
pub(crate) fn glob_file() -> String {
    format!("{RUN_DIR}/restore.globs")
}

/// All of GLOBS' lines for OVER, in its order.
pub(crate) fn globs_of(over: &[Over]) -> impl Iterator<Item = String> + '_ {
    over.iter().flat_map(|o| o.globs.iter().cloned())
}

/// The archiver's listing of a directory, up to what names that, by PREFIX, its
/// command for a restore without `restore`.
fn listing(prefix: &[String], archiver: &str, snapshot: &str) -> Vec<String> {
    let mut a = prefix.to_vec();
    if !is_restic(archiver) {
        a.push("ls".into());
        return a;
    }
    // (It has other names for these.)
    a.retain(|w| w != "--no-progress");
    for w in a.iter_mut().filter(|w| *w == "--repository") {
        *w = "--repo".into();
    }
    a.extend(["ls", "--json", snapshot].map(String::from));
    a
}

/// The script of `ask`: $1 RUN_DIR, $2 the place, $3 what goes before a path to name
/// it in the snapshot, $4 the globs, $5 the warning, $6 the error, $7 how many lines
/// a listing of nothing has; then the archiver's listing, up to the path.
const ASK: &str = r#"d=$1 from=$2 snap=$3 globs=$4 none=$5 unknown=$6 few=$7; shift 7
f=$d/restore.globs l=$d/restore.ls has=
if "$@" "$snap$from" >"$l" 2>"$l.err"; then
  if [ "$(grep -c '' "$l")" -gt "$few" ]; then has=yes; else has=no; fi
elif [ "$few" = 0 ]; then
  dir=/ rest=${from#/}
  while "$@" "$snap$dir" >"$l" 2>/dev/null; do
    name=${rest%%/*}
    grep -qxF -e "$name" "$l" || { has=no; break; }
    case $rest in */*) dir=${dir%/}/$name rest=${rest#*/} ;; *) break ;; esac
  done
fi
case $has in
yes) { printf '%s\n' '**' "$globs"; tail -n +2 "$f"; } >"$f.new" && mv "$f.new" "$f" ;;
no) printf '%s\n' "$none" >&2 ;;
*) cat "$l.err" >&2; printf '%s\n' "$unknown" >&2; exit 1 ;;
esac"#;

/// The step that asks SNAPSHOT for OVER's files, and puts its globs right after
/// the glob file's first line, `**`: so of more places the last is asked first.
pub(crate) fn ask(over: &Over, prefix: &[String], archiver: &str, snapshot: &str) -> Cmd {
    let Over { at, from, globs } = over;
    // (restic's first two lines are the snapshot and the directory itself.)
    let (snap, few) = match is_restic(archiver) {
        true => (String::new(), "2"),
        false => (snapshot_path(snapshot, ""), "0"),
    };
    let none = format!(
        "bko-holt: warning: the backup has no files at {from}, so {at} is restored as the backup has it: a memory filesystem or an overlay was mounted there when the source was dumped, so that may be what was in that, and not the files of the directory below it"
    );
    let unknown = format!(
        "bko-holt: couldn't find out whether the backup has files at {from}, which are to be restored into {at}"
    );
    let mut args = [
        RUN_DIR,
        from,
        &snap,
        &globs.join("\n"),
        &none,
        &unknown,
        few,
    ]
    .map(String::from)
    .to_vec();
    args.extend(listing(prefix, archiver, snapshot));
    Cmd::script(ASK, &args)
        .why(format!(
            "{at}: a memory filesystem or an overlay was over its files; if the backup has them at {from}, they come back from there, and what it has at {at} itself is left out"
        ))
        .archiver()
        .warns()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::load::commands::tests::fakes;

    /// The glob file with LINES once CMDS (`ask`'s) ran, by the archiver BIN has;
    /// and how the last of them ended.
    pub(crate) fn asked(
        dir: &Path,
        lines: &str,
        cmds: &[&Cmd],
        bin: &str,
    ) -> (String, std::process::Output) {
        let here = dir.display().to_string();
        let file = dir.join("restore.globs");
        std::fs::write(&file, lines).unwrap();
        let mut last = None;
        for c in cmds {
            let args = c.argv[1..].iter().map(|a| a.replace(RUN_DIR, &here));
            let path = format!("{bin}:{}", std::env::var("PATH").unwrap());
            let mut sh = std::process::Command::new("sh");
            let out = sh.args(args).env("PATH", path).output().unwrap();
            let is_done = out.status.success();
            last = Some(out);
            if !is_done {
                break;
            }
        }
        (std::fs::read_to_string(&file).unwrap(), last.unwrap())
    }

    /// A rustic-bko whose snapshot `s` has DIR's tree: its listing, and its exit
    /// for what isn't there.
    pub(crate) const RUSTIC: &str = r#"
for a; do p=$a; done
echo "$*" >>"$LOG"
case " $* " in *" -P "*" --repository "*" --no-progress ls s:"*) ;; *) echo "Usage" >&2; exit 2;; esac
d=$TREE${p#s:}
if [ -n "$BROKEN" ] && [ "${p#s:}" = "$BROKEN" ]; then printf 'Message:\nFailed to read the pack.\n' >&2; exit 1; fi
if [ -n "$DOWN" ]; then echo 'Backoff failed' >&2; exit 1; fi
[ -d "$d" ] || { printf 'Message:\nNode `x` not found in tree.\n' >&2; exit 1; }
for x in "$d"/*; do [ ! -e "$x" ] || printf '%s\n' "${x##*/}"; done
"#;

    /// restic-bko's: a line for the snapshot, and one for each that is there.
    const RESTIC: &str = r#"
for a; do p=$a; done
echo "$*" >>"$LOG"
case " $* " in *" --repository "*|*" --no-progress "*) exit 1;; *" ls --json s "*) ;; *) exit 1;; esac
[ -z "$DOWN" ] || { echo 'Fatal: no' >&2; exit 1; }
echo '{"message_type":"snapshot"}'
[ ! -e "$TREE$p" ] || find "$TREE$p" -maxdepth 1 | sed 's/.*/{"message_type":"node"}/'
"#;

    /// The snapshot has the files at the other mount, or not, or can't be asked:
    /// only the first changes the globs, and the last fails.
    #[test]
    fn the_snapshot_says_which_globs() {
        let t = crate::testutil::TempDir::new("second-view");
        let odd = r#"/mnt/t op/@a/it's "o[p]t", $x\y"#;
        for (name, body) in [("rustic-bko", RUSTIC), ("restic-bko", RESTIC)] {
            for from in ["/mnt/top/@a/opt", odd] {
                let dir = t.path().join(format!("{name}{}", from.len()));
                let (run, tree) = (dir.join("run"), dir.join("tree"));
                for d in [&run, &tree] {
                    std::fs::create_dir_all(d).unwrap();
                }
                let log = dir.join("log");
                let over = Over {
                    at: "/o p't".into(),
                    from: from.into(),
                    globs: vec!["!/o p't".into(), "!/o p't/**".into()],
                };
                let prefix = [name, "-P", "/p", "--repository", "/r e", "--no-progress"];
                let mut prefix = prefix.map(String::from).to_vec();
                if name == "restic-bko" {
                    prefix.drain(1..3);
                }
                let c = ask(&over, &prefix, name, "s");
                assert!(c.archiver && c.warns);
                let ask = |broken: &str, down: &str| {
                    let body = format!(
                        "LOG={}; TREE={}; BROKEN={}; DOWN={down}\n{body}",
                        shell_quote(&log.to_string_lossy()),
                        shell_quote(&tree.to_string_lossy()),
                        shell_quote(broken),
                    );
                    let bin = fakes(&dir, &[(name, body)]);
                    let _ = std::fs::remove_file(&log);
                    let (globs, out) = asked(&run, "**\n!/x/**\n", &[&c], &bin);
                    let calls = std::fs::read_to_string(&log).unwrap().lines().count();
                    let err = String::from_utf8(out.stderr).unwrap();
                    (globs, out.status.code(), err, calls)
                };
                let is_restic = name == "restic-bko";
                let place = tree.join(from.trim_start_matches('/'));
                let up = |n: usize| place.ancestors().nth(n).unwrap().to_path_buf();
                let same = "**\n!/x/**\n";
                // Nothing of it: not even the directories above.
                let (globs, code, err, _) = ask("", "");
                assert_eq!((&globs[..], code), (same, Some(0)), "{err}");
                let says = format!(
                    "bko-holt: warning: the backup has no files at {from}, so /o p't is restored as the backup has it: "
                );
                assert!(err.starts_with(&says), "{err}");
                // The mount's directory alone, as where a backup leaves out what
                // is in it; one of another name that has this one's in it.
                std::fs::create_dir_all(up(2)).unwrap();
                std::fs::create_dir_all(up(1).with_file_name("x@a")).unwrap();
                let (globs, code, err, _) = ask("", "");
                assert_eq!((&globs[..], code), (same, Some(0)), "{err}");
                assert!(err.starts_with(&says), "{err}");
                // The directory, without its files.
                std::fs::create_dir_all(&place).unwrap();
                let (globs, code, err, calls) = ask("", "");
                assert_eq!((&globs[..], code, calls), (same, Some(0), 1), "{err}");
                assert!(err.starts_with(&says), "{err}");
                // Its files too.
                std::fs::write(place.join("f"), "").unwrap();
                let (globs, code, err, calls) = ask("", "");
                assert_eq!((code, &err[..], calls), (Some(0), "", 1));
                assert_eq!(globs, "**\n!/o p't\n!/o p't/**\n!/x/**\n");
                // It is there, but can't be read; or nothing can.
                let faults: &[(&str, &str)] = &[(from, ""), ("", "1")];
                for (broken, down) in &faults[usize::from(is_restic)..] {
                    let (globs, code, err, _) = ask(broken, down);
                    assert_eq!((&globs[..], code), (same, Some(1)), "{err}");
                    assert!(!err.contains("warning"), "{err}");
                    let says = "couldn't find out whether the backup has files at ";
                    assert!(err.contains(says) && err.lines().count() > 1, "{err}");
                }
            }
        }
    }

    /// Of two places each is asked, and their globs stay in the plan's order.
    #[test]
    fn two_places_stay_in_order() {
        let t = crate::testutil::TempDir::new("second-views");
        let over = ["/a", "/a/b"].map(|at| Over {
            at: at.into(),
            from: format!("/top{at}"),
            globs: vec![format!("!{at}"), format!("!{at}/**")],
        });
        let prefix = ["rustic-bko".to_string()];
        let cmds = over.each_ref().map(|o| ask(o, &prefix, "rustic-bko", "s"));
        let cmds: Vec<&Cmd> = cmds.iter().rev().collect();
        let bin = fakes(t.path(), &[("rustic-bko", "echo f".into())]);
        let (globs, _) = asked(t.path(), "**\n!/x/**\n", &cmds, &bin);
        assert_eq!(globs, "**\n!/a\n!/a/**\n!/a/b\n!/a/b/**\n!/x/**\n");
    }
}
