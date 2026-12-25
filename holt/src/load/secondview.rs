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
//! (`ask`), by a listing of the tree there, before the restore.  Of more mounts
//! that show it (`Over::views`) each is asked in turn, the one the dump names
//! first, until one has files:
//!   - one has: the globs for that go into the restore's glob file, and what the
//!     place itself has beyond that is said in a warning, as it isn't restored;
//!   - none has: the file stays as it is without them, and a warning says so, if
//!     the dump saw any;
//!   - it can't be told: the stage fails.
//!
//! Only that one, or else the first that is a directory, is let through: the same
//! files restored twice fail on a symlink.  Files are all but directories, and
//! something else than a directory at the place itself has none.
//!
//! rustic-bko exits with 1 for a path that isn't there, as for any failure.  So the
//! directories above are listed as well then, from `/` on: if one doesn't have the
//! next name of the path, that isn't there; if one can't be listed, or all have
//! it, the listing failed for another reason.  restic-bko exits with 0, and lists
//! nothing.  And of a file rustic-bko lists the file itself, by its name alone, as
//! it does a directory with one file of that name: only that has it below it.

use super::RUN_DIR;
use super::commands::Cmd;
use super::rawvol::{is_restic, snapshot_path};
use super::shared::glob_literal;
use crate::covered::PlaceOver;

/// A place where such a one was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Over {
    /// What the dump says of it.
    pub place: PlaceOver,
    pub at: String,
    /// Where its files come back from: the first of these where the backup has any.
    pub views: Vec<String>,
    /// What to put before the restore's other globs for that.
    pub globs: Vec<String>,
    /// What is mounted below it, which comes back from there all the same: the
    /// paths from AT on.
    pub below: Vec<String>,
}

/// The restore's glob file.
pub(crate) fn glob_file() -> String {
    format!("{RUN_DIR}/restore.globs")
}

/// All of GLOBS' lines for OVER, in its order.
pub(crate) fn globs_of(over: &[Over]) -> impl Iterator<Item = String> + '_ {
    over.iter().flat_map(|o| o.globs.iter().cloned())
}

/// The globs that let VIEW through, as `Plan::alias_mount_point_globs` has them.
fn through(view: &str) -> [String; 2] {
    let g = glob_literal(view);
    [g.clone(), format!("{g}/**")]
}

/// Those of all views of OVER but the first of each, which the plan lets through:
/// `ask` leaves those of a single one.
pub(crate) fn other_views(over: &[Over]) -> impl Iterator<Item = String> + '_ {
    let views = over.iter().flat_map(|o| o.views.iter().skip(1));
    views.flat_map(|v| through(v))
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
    a.extend(["ls", "--json", "--recursive", snapshot].map(String::from));
    a
}

/// The script of `ask`: $1 RUN_DIR, $2 the place, $3 what goes before a path to name
/// it in the snapshot, $4 the globs, $5 `Over::below` as a listing has it, $6 the
/// warning that there are no files, if any, $7 whose listing it is, $8 the type of
/// what was mounted there, $9 how many views; then each view and the globs that let
/// it through; then the archiver's listing, up to the path.
///
/// `names` has a line for each name below $1: `d` or `f` (all else), and the path
/// from there on, as the listing escapes it; or `x`, if $1 is no directory.  Its
/// last line is a dot, which a full /run cuts off with some awks unsaid.  A listing
/// goes straight into it, as one of a million files is too much for a small /run:
/// the archiver's exit status comes by descriptor 3.
///
/// What was in a tmpfs or a ramfs is lost with it at any shutdown, and the plan's
/// note says that it is left out: a warning only where the backup may be of a tree
/// without it, which has the same files at both places.
const ASK: &str = r#"d=$1 at=$2 snap=$3 globs=$4 below=$5 none=$6 how=$7 type=$8 n=$9; shift 9
f=$d/restore.globs l=$d/restore.ls found= view= kept= drop=
nl='
'
tree() {
  p=$1; shift $((1 + 2 * n))
  case $how in
  restic) "$@" "$p" ;;
  *) "$@" --recursive --long --numeric-uid-gid "$snap$p" ;;
  esac
}
dir() { p=$1; shift $((1 + 2 * n)); "$@" "$snap$p"; }
long() { p=$1; shift $((1 + 2 * n)); "$@" --long --numeric-uid-gid "$snap$p"; }
names() {
  P=$1 HOW=$how awk '
    BEGIN { p = ENVIRON["P"]; k = gsub("/", "/", p); restic = ENVIRON["HOW"] == "restic" }
    restic {
      if (!match($0, /"path":"([^"\\]|\\.)*"/)) next
      name = substr($0, RSTART + 8, RLENGTH - 9)
      for (i = 0; i < k; i++) sub("^/[^/]*", "", name)
      is_dir = index($0, "\"type\":\"dir\"")
      if (name == "") { if (!is_dir) print "x"; next }
      name = substr(name, 2)
    }
    !restic {
      if (!match($0, /"([^"\\]|\\.)*"/)) next
      name = substr($0, RSTART + 1, RLENGTH - 2)
      is_dir = /^d/
    }
    { print (is_dir ? "d" : "f") " " name }
    END { print "." }'
}
absent() {
  [ "$how" != restic ] || return 1
  a=/ r=${1#/}; shift
  while dir "$a" "$@" >"$l.dir" 2>/dev/null; do
    c=${r%%/*}
    grep -qxF -e "$c" "$l.dir" || return 0
    case $r in */*) a=${a%/}/$c r=${r#*/} ;; *) return 1 ;; esac
  done
  return 1
}
is_dir() {
  q=$1 b=${1##*/} up=${1%/*}; shift
  [ "$how" != restic ] && [ "$(head -n 3 "$l.names" | grep -c '')" = 2 ] || return 0
  c=$(dir "$q" "$@" 2>"$l.err") || return 2
  [ "$c" = "$b" ] || return 0
  long "${up:-/}" "$@" >"$l.dir" 2>"$l.err" || return 2
  c=$(NAME=$(sed -n '1s/^..//p' "$l.names") awk '
    match($0, /"([^"\\]|\\.)*"/) && substr($0, RSTART + 1, RLENGTH - 2) == ENVIRON["NAME"] { print substr($0, 1, 1); exit }' "$l.dir")
  case $c in d) return 0 ;; ?) return 1 ;; esac
  return 2
}
stop() {
  rm -f "$l.err" "$l.names" "$l.dir"
  printf '%s\n' "bko-holt: $1" >&2
  exit 1
}
unknown() {
  tail -n 20 "$l.err" >&2
  stop "couldn't find out whether the backup has files at $from, which are to be restored into $at"
}
while [ "$n" -gt 0 ]; do
  from=$1 lets=$2 n=$((n - 1)) has=other; shift 2
  if [ -z "$found" ]; then
    rc=$({ { tree "$from" "$@" 2>"$l.err"; echo $? >&3; } | names "$from" >"$l.names"; } 3>&1) && [ "$(tail -n 1 "$l.names")" = . ] ||
      stop "couldn't write the names that the backup has at $from into $d, to find out whether there are files that are to be restored into $at: is there no space left?"
    if grep -q '^x' "$l.names"; then :
    elif grep -q '^f' "$l.names"; then
      is_dir "$from" "$@"
      case $? in 0) has=yes ;; 1) ;; *) unknown ;; esac
    elif [ "$rc" = 0 ] || absent "$from" "$@"; then has=no
    else unknown; fi
  fi
  case $has in
  yes) [ -z "$kept" ] || drop=$drop$nl$kept; found=1 view=$from kept=$lets ;;
  no) if [ -z "$kept" ]; then kept=$lets; else drop=$drop$nl$lets; fi ;;
  *) drop=$drop$nl$lets ;;
  esac
done
if [ -n "$drop" ]; then
  { grep -vxF -e "${drop#"$nl"}" "$f" >"$f.new" && mv "$f.new" "$f"; } || exit 1
fi
if [ -z "$found" ]; then [ -z "$none" ] || printf '%s\n' "$none" >&2
else
  { { printf '%s\n' '**' "$globs"; tail -n +2 "$f"; } >"$f.new" && mv "$f.new" "$f"; } || exit 1
  [ "$rc" = 0 ] && said=$({ { tree "$at" "$@" 2>"$l.err"; echo $? >&3; } | names "$at" | AT=$at VIEW=$view BELOW=$below TYPE=$type awk '
      BEGIN { k = split(ENVIRON["BELOW"], below, "\n"); type = ENVIRON["TYPE"] }
      $0 == "." { ends++; next }
      { name = substr($0, 3) }
      /^x/ { name = ENVIRON["AT"]; sub(".*/", "", name) }
      !at { has[name] = /^f/; next }
      name in has { if (/^f/ && has[name]) both = 1; next }
      {
        for (i = 1; i <= k; i++) if (index(name "/", below[i] "/") == 1) next
        if (length(name) > 200) name = substr(name, 1, 200) "..."
        if (++c <= 5) few = few (c > 1 ? ", " : "") "\"" name "\""
      }
      END {
        if (ends != 2) exit 1
        if (!c || !both && (type == "tmpfs" || type == "ramfs")) exit
        view = ENVIRON["VIEW"]
        print "bko-holt: warning: not restored: " c " name" (c > 1 ? "s" : "") " that the backup has at " ENVIRON["AT"] " but not at " view ", where that directory\047s files come back from: " few (c > 5 ? " and " c - 5 " more" : "") ". As a rule " (c > 1 ? "they were" : "it was") " in the " type " mounted there. If part of " view " was left out of the backup, restore " (c > 1 ? "them" : "it") " by hand."
      }' "$l.names" at=1 -; } 3>&1) && case $said in 0*) ;; *) absent "$at" "$@" ;; esac
  if [ $? = 0 ]; then
    case $said in *"$nl"*) printf '%s\n' "${said#*"$nl"}" >&2 ;; esac
  else
    tail -n 5 "$l.err" >&2
    printf '%s\n' "bko-holt: warning: couldn't find out whether the backup has more at $at than at $view, where the files of that directory are restored from: that isn't restored" >&2
  fi
fi
rm -f "$l.err" "$l.names" "$l.dir""#;

/// The step that asks SNAPSHOT for OVER's files, and puts its globs right after
/// the glob file's first line, `**`: so of more places the last is asked first.
pub(crate) fn ask(over: &Over, prefix: &[String], archiver: &str, snapshot: &str) -> Cmd {
    let Over {
        place,
        at,
        views,
        globs,
        below,
    } = over;
    // (As each writes a name.)
    let (how, snap, below) = match is_restic(archiver) {
        true => {
            let its = |p: &String| crate::json::Value::from(p.as_str()).compact();
            ("restic", String::new(), below.iter().map(its).collect())
        }
        false => {
            let its = below.iter().map(|p| format!("{p:?}"));
            (
                "rustic",
                snapshot_path(snapshot, ""),
                its.collect::<Vec<_>>(),
            )
        }
    };
    let below: Vec<&str> = below.iter().map(|p| &p[1..p.len() - 1]).collect();
    // (Nothing is lost where there were none.)
    let none = match place.only_dirs {
        true => String::new(),
        false => format!(
            "bko-holt: warning: the backup has no files at {}, so {at} is restored as the backup has it: a memory filesystem or an overlay was mounted there when the source was dumped, so that may be what was in that, and not the files of the directory below it",
            views.join(" or ")
        ),
    };
    let mut args = [
        RUN_DIR,
        at,
        &snap,
        &globs.join("\n"),
        &below.join("\n"),
        &none,
        how,
        &place.fstype,
        &views.len().to_string(),
    ]
    .map(String::from)
    .to_vec();
    args.extend(
        views
            .iter()
            .flat_map(|v| [v.clone(), through(v).join("\n")]),
    );
    args.extend(listing(prefix, archiver, snapshot));
    let cmd = Cmd::script(ASK, &args).why(format!(
        "{at}: a memory filesystem or an overlay was over its files; if the backup has them at {}, they come back from there, and what it has at {at} itself is left out",
        views.join(", or else at ")
    ));
    Cmd {
        asks: true,
        ..cmd.archiver().warns()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::load::commands::tests::fakes;
    use crate::load::shell_quote;
    use std::path::Path;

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

    /// A rustic-bko whose snapshot `s` has TREE's: its two listings, and its exit
    /// for what isn't there.
    const RUSTIC: &str = r#"
for a; do p=$a; done
echo "$*" >>"$LOG"
case " $* " in *" -P "*" --repository "*" --no-progress ls "*"s:"*) ;; *) echo "Usage" >&2; exit 2;; esac
d=$TREE${p#s:}
if [ -n "$BROKEN" ] && [ "${p#s:}" = "$BROKEN" ]; then printf 'Message:\nFailed to read the pack.\n' >&2; exit 1; fi
if [ -n "$DOWN" ] && [ "$(grep -c '' "$LOG")" -ge "$DOWN" ]; then echo 'Backoff failed' >&2; exit 1; fi
[ -e "$d" ] || [ -L "$d" ] || { printf 'Message:\nNode `x` not found in tree.\n' >&2; exit 1; }
if [ -d "$d" ] && [ ! -L "$d" ]; then cd "$d"; else cd "${d%/*}"; only=${d##*/}; fi
case " $* " in *" --recursive --long --numeric-uid-gid "*)
  { if [ -n "$only" ]; then echo "$only"; else find . | sed '1d; s#^\./##' | LC_ALL=C sort; fi; } | while IFS= read -r x; do
    t=-rw-r--r--; to=; [ ! -d "$x" ] || t=drwxr-xr-x; [ ! -L "$x" ] || { t=lrwxrwxrwx; to='-> "to" x'; }
    printf '%s %8s %8s %9s 24 Dec 2026 22:35 "%s" %s\n' $t 0 0 1 "$(printf '%s\n' "$x" | sed 's/[\\"]/\\&/g')" "$to"
  done
  if [ -n "$CUT" ] && [ "${p#s:}" = "$CUT" ]; then echo 'Failed to read the pack.' >&2; exit 1; fi ;;
*" --long --numeric-uid-gid "*)
  ls -A | while IFS= read -r x; do
    t=-rw-r--r--; [ ! -d "$x" ] || t=drwxr-xr-x; [ ! -L "$x" ] || t=lrwxrwxrwx
    printf '%s 0 0 1 24 Dec 2026 22:35 "%s"\n' $t "$(printf '%s\n' "$x" | sed 's/[\\"]/\\&/g')"
  done ;;
*) if [ -n "$only" ]; then echo "$only"; else ls -A; fi ;;
esac
"#;

    /// restic-bko's: a line for the snapshot, and one for each that is there.
    const RESTIC: &str = r#"
for a; do p=$a; done
echo "$*" >>"$LOG"
case " $* " in *" --repository "*|*" --no-progress "*) exit 1;; *" ls --json --recursive s "*) ;; *) exit 1;; esac
[ -z "$DOWN" ] || { echo 'Fatal: no' >&2; exit 1; }
echo '{"paths":["/"],"message_type":"snapshot"}'
[ -e "$TREE$p" ] || [ -L "$TREE$p" ] || exit 0
cd "$TREE"; find ".$p" | sed 's#^\.##' | LC_ALL=C sort | while IFS= read -r x; do
  t=file; [ ! -d ".$x" ] || t=dir; [ ! -L ".$x" ] || t=symlink
  x=$(printf '%s\n' "$x" | sed 's/[\\"]/\\&/g')
  printf '{"name":"%s","type":"%s","path":"%s","uid":0,"message_type":"node"}\n' "${x##*/}" $t "$x"
done
if [ "$p" = "$CUT" ]; then exit 1; fi
"#;

    /// A backup, and the archivers that ask it.
    struct Asked {
        dir: crate::testutil::TempDir,
        name: &'static str,
        over: Over,
        /// What the archiver can't list: that place, all from that call on, or not
        /// to its end.
        broken: String,
        down: &'static str,
        cut: String,
    }

    impl Asked {
        fn new(name: &'static str, at: &str, views: &[&str]) -> Self {
            let dir = crate::testutil::TempDir::new("second-view");
            for d in ["run", "tree"] {
                std::fs::create_dir_all(dir.path().join(d)).unwrap();
            }
            let over = Over {
                place: place(at, "overlay"),
                at: at.into(),
                views: views.iter().map(ToString::to_string).collect(),
                globs: vec![format!("!{at}"), format!("!{at}/**")],
                below: vec![],
            };
            Self {
                dir,
                name,
                over,
                broken: String::new(),
                down: "",
                cut: String::new(),
            }
        }

        fn p(&self, p: &str) -> std::path::PathBuf {
            self.dir.path().join("tree").join(p.trim_start_matches('/'))
        }

        fn dir(&self, p: &str) -> &Self {
            std::fs::create_dir_all(self.p(p)).unwrap();
            self
        }

        fn file(&self, p: &str) -> &Self {
            std::fs::create_dir_all(self.p(p).parent().unwrap()).unwrap();
            std::fs::write(self.p(p), "").unwrap();
            self
        }

        fn link(&self, p: &str) -> &Self {
            std::fs::create_dir_all(self.p(p).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink("/srv/opt", self.p(p)).unwrap();
            self
        }

        fn gone(&self, p: &str) -> &Self {
            let p = self.p(p);
            let is_dir = p.symlink_metadata().is_ok_and(|m| m.is_dir());
            let _ = match is_dir {
                true => std::fs::remove_dir_all(p),
                false => std::fs::remove_file(p),
            };
            self
        }

        /// The glob file afterwards, the exit code, what was said, and how many
        /// listings it took.
        fn ask(&self) -> (String, Option<i32>, String, usize) {
            let body = [("rustic-bko", RUSTIC), ("restic-bko", RESTIC)];
            let body = body.iter().find(|(n, _)| *n == self.name).unwrap().1;
            let its = |p: &str| shell_quote(&self.dir.path().join(p).to_string_lossy());
            let body = format!(
                "LOG={}; TREE={}; BROKEN={}; DOWN={}; CUT={}; only=\n{body}",
                its("log"),
                its("tree"),
                shell_quote(&self.broken),
                self.down,
                shell_quote(&self.cut),
            );
            let bin = fakes(self.dir.path(), &[(self.name, body)]);
            let _ = std::fs::remove_file(self.dir.path().join("log"));
            let prefix = [
                self.name,
                "-P",
                "/p",
                "--repository",
                "/r e",
                "--no-progress",
            ];
            let mut prefix = prefix.map(String::from).to_vec();
            if self.name == "restic-bko" {
                prefix.drain(1..3);
            }
            let c = ask(&self.over, &prefix, self.name, "s");
            assert!(c.archiver && c.warns && c.asks);
            // As the plan has it: every view is let through.
            let lets: String = self
                .over
                .views
                .iter()
                .flat_map(|v| through(v))
                .fold(String::new(), |all, g| all + &g + "\n");
            let run = self.dir.path().join("run");
            let (globs, out) = asked(&run, &format!("**\n!/x/**\n{lets}!/y/**\n"), &[&c], &bin);
            if out.status.success() {
                let left: Vec<_> = std::fs::read_dir(&run).unwrap().collect();
                assert_eq!(left.len(), 1, "{left:?}");
            }
            let calls = std::fs::read_to_string(self.dir.path().join("log")).unwrap();
            let err = String::from_utf8(out.stderr).unwrap();
            (globs, out.status.code(), err, calls.lines().count())
        }

        /// The glob file with ONE's globs alone let through, if any; with the
        /// place's own files left out if IS_BACK.
        fn globs(&self, is_back: bool, one: Option<&str>) -> String {
            let over = self.over.globs.iter().filter(|_| is_back).cloned();
            let mut all = vec!["**".to_string()];
            all.extend(over);
            all.push("!/x/**".into());
            all.extend(one.into_iter().flat_map(through));
            all.push("!/y/**\n".into());
            all.join("\n")
        }
    }

    /// AT, where one of the type FSTYPE was mounted over files.
    pub(crate) fn place(at: &str, fstype: &str) -> PlaceOver {
        PlaceOver {
            at: at.into(),
            seen_at: String::new(),
            fstype: fstype.into(),
            only_dirs: false,
        }
    }

    const TOOLS: [&str; 2] = ["rustic-bko", "restic-bko"];

    /// The snapshot has the files at the other mount, or not, or can't be asked:
    /// only the first changes the globs, and the last fails.
    #[test]
    fn the_snapshot_says_which_globs() {
        let odd = r#"/mnt/t op/@a/it's "o{p}t", $x\y"#;
        for name in TOOLS {
            for from in ["/mnt/top/@a/opt", odd] {
                let mut a = Asked::new(name, "/o p't", &[from]);
                let up = |n: usize| {
                    Path::new(from)
                        .ancestors()
                        .nth(n)
                        .unwrap()
                        .to_str()
                        .unwrap()
                };
                let says = format!(
                    "bko-holt: warning: the backup has no files at {from}, so /o p't is restored as the backup has it: "
                );
                let is_none = |a: &Asked, calls: Option<usize>| {
                    let (globs, code, err, n) = a.ask();
                    assert_eq!(
                        (globs, code),
                        (a.globs(false, Some(from)), Some(0)),
                        "{err}"
                    );
                    assert!(err.starts_with(&says) && err.lines().count() == 1, "{err}");
                    assert!(calls.is_none_or(|c| c == n), "{n}");
                };
                // Nothing of it: not even the directories above.
                is_none(&a, None);
                // The mount's directory alone, as where a backup leaves out what
                // is in it; one of another name that has this one's in it.
                a.dir(up(2)).dir(&format!("{}/x@a", up(2)));
                is_none(&a, None);
                // The directory, without its files; and its directories.
                a.dir(from);
                is_none(&a, Some(1));
                a.dir(&format!("{from}/d/e"));
                is_none(&a, Some(1));
                // Its files too.
                a.file(&format!("{from}/d/e/f"));
                let (globs, code, err, _) = a.ask();
                assert_eq!((code, &err[..]), (Some(0), ""));
                assert_eq!(globs, a.globs(true, Some(from)));
                // It is there, but can't be read; or nothing can.
                for (broken, down) in [(from, ""), ("", "1")] {
                    if name == "restic-bko" && down.is_empty() {
                        continue;
                    }
                    (a.broken, a.down) = (broken.into(), down);
                    let (globs, code, err, _) = a.ask();
                    assert!(globs.starts_with("**\n!/x/**\n"), "{globs}");
                    assert_eq!(code, Some(1), "{err}");
                    assert!(!err.contains("warning"), "{err}");
                    let says = "couldn't find out whether the backup has files at ";
                    assert!(err.contains(says) && err.lines().count() > 1, "{err}");
                }
            }
        }
    }

    /// Something else than a directory at the place itself has no files of it, and
    /// isn't restored onto the directory there; a directory with one file of its
    /// own name has.
    #[test]
    fn only_a_directory_has_files() {
        for name in TOOLS {
            let a = Asked::new(name, "/opt", &["/top/opt"]);
            for make in [Asked::file, Asked::link] {
                make(a.gone("/top/opt"), "/top/opt");
                let (globs, code, err, _) = a.ask();
                assert_eq!((globs, code), (a.globs(false, None), Some(0)), "{err}");
                assert!(err.contains(" has no files at /top/opt, "), "{err}");
            }
            for make in [Asked::file, Asked::link] {
                make(a.gone("/top/opt"), "/top/opt/opt");
                let (globs, code, err, _) = a.ask();
                assert_eq!((globs, code), (a.globs(true, Some("/top/opt")), Some(0)));
                assert_eq!(err, "");
            }
        }
        // Which of the two it is takes more than one listing: if the second fails,
        // or the third, it can't be told.
        for is_dir in [false, true] {
            let mut a = Asked::new("rustic-bko", "/opt", &["/top/opt"]);
            a.file(if is_dir { "/top/opt/opt" } else { "/top/opt" });
            for down in ["2", "3"] {
                a.down = down;
                let (globs, code, err, _) = a.ask();
                assert_eq!((globs, code), (a.globs(false, Some("/top/opt")), Some(1)));
                let says = "Backoff failed\nbko-holt: couldn't find out whether the backup has files at /top/opt, ";
                assert!(err.starts_with(says), "{err}");
            }
        }
    }

    /// Where the dump saw no files, but directories, nothing is lost if the backup
    /// has none: no warning.
    #[test]
    fn no_warning_of_directories_alone() {
        for name in TOOLS {
            let mut a = Asked::new(name, "/opt", &["/top/opt"]);
            a.dir("/top/opt/d").file("/opt/f");
            for only_dirs in [false, true] {
                a.over.place.only_dirs = only_dirs;
                let (globs, code, err, _) = a.ask();
                assert_eq!((globs, code), (a.globs(false, Some("/top/opt")), Some(0)));
                assert_eq!(err.is_empty(), only_dirs, "{err}");
            }
        }
    }

    /// A listing isn't kept in /run; and where the names in it don't fit there, the
    /// step ends with that.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_full_run_is_said() {
        for name in TOOLS {
            let t = crate::testutil::TempDir::new("full-run");
            let over = Asked::new(name, "/opt", &["/top/opt"]).over;
            let line = r#"-rw 0 "f" {"type":"file","path":"/top/opt/f"}"#;
            let body = format!("echo '{line}'; cd '{}'; ls >seen", t.path().display());
            let bin = fakes(t.path(), &[(name, body)]);
            let c = ask(&over, &[name.to_string()], name, "s");
            let (globs, out) = asked(t.path(), "**\n", &[&c], &bin);
            assert!(
                out.status.success() && globs.contains("!/opt/**"),
                "{out:?}"
            );
            // (The archiver says what is there while it lists.)
            let there = std::fs::read_to_string(t.path().join("seen")).unwrap();
            assert!(there.lines().any(|l| l == "restore.ls.err"), "{there}");
            assert!(!there.lines().any(|l| l == "restore.ls"), "{there}");
            let kept = t.path().join("restore.ls.names");
            std::os::unix::fs::symlink("/dev/full", &kept).unwrap();
            let (globs, out) = asked(t.path(), "**\n", &[&c], &bin);
            assert_eq!(
                (&globs[..], out.status.code()),
                ("**\n", Some(1)),
                "{out:?}"
            );
            let err = String::from_utf8(out.stderr).unwrap();
            let says = "bko-holt: couldn't write the names that the backup has at /top/opt into ";
            let last = err.lines().last().unwrap();
            assert!(last.starts_with(says) && last.ends_with(": is there no space left?"));
            assert!(!kept.is_symlink());
        }
    }

    /// Of more places the first that has files is let through, never two; else the
    /// first that is a directory, with a warning that names them all.
    #[test]
    fn the_first_view_with_files_is_let_through() {
        let views = ["/x/opt", "/y/opt", "/z/opt"];
        for name in TOOLS {
            for n in 0..64 {
                let a = Asked::new(name, "/opt", &views);
                let kinds = [n % 4, n / 4 % 4, n / 16];
                for (v, kind) in views.iter().zip(kinds) {
                    match kind {
                        0 => &a,
                        1 => a.dir(&format!("{v}/d")),
                        2 => a.link(v),
                        _ => a.link(&format!("{v}/l")),
                    };
                }
                let of = |is: &dyn Fn(usize) -> bool| {
                    kinds.iter().position(|k| is(*k)).map(|i| views[i])
                };
                let has = of(&|k| k == 3);
                let (globs, code, err, _) = a.ask();
                let one = has.or(of(&|k| k != 2));
                assert_eq!(
                    (globs, code),
                    (a.globs(has.is_some(), one), Some(0)),
                    "{kinds:?}"
                );
                let none = " has no files at /x/opt or /y/opt or /z/opt, so ";
                assert_eq!(err.contains(none), has.is_none(), "{kinds:?} {err}");
                assert_eq!(err.is_empty(), has.is_some(), "{kinds:?} {err}");
            }
        }
    }

    /// What the backup has at the place itself, and not where its files come back
    /// from, is said: how many names, and the first few; not what is mounted below.
    #[test]
    fn what_only_the_place_itself_has_is_said() {
        for name in TOOLS {
            let mut a = Asked::new(name, "/opt", &["/top/opt"]);
            a.over.below = vec![r#"da"ta"#.into()];
            a.file("/top/opt/app/bin").file("/opt/app/bin");
            a.dir("/top/opt/empty").file(r#"/opt/da"ta/its"#);
            let globs = a.globs(true, Some("/top/opt"));
            assert_eq!(a.ask().2, "");
            a.file(r#"/opt/da"ta2"#);
            let (now, code, err, _) = a.ask();
            assert_eq!((&now, code), (&globs, Some(0)));
            let says = r#"bko-holt: warning: not restored: 1 name that the backup has at /opt but not at /top/opt, where that directory's files come back from: "da\"ta2". As a rule it was in the overlay mounted there. If part of /top/opt was left out of the backup, restore it by hand."#;
            assert_eq!(err, format!("{says}\n"));
            let long = "n".repeat(250);
            for i in 0..40 {
                a.file(&format!("/opt/cache/{i:02}{long}"));
            }
            let (now, code, err, _) = a.ask();
            assert_eq!((&now, code), (&globs, Some(0)));
            assert!(err.contains(" not restored: 42 names that "), "{err}");
            let says = r#" come back from: "cache", "cache/00nnn"#;
            let then = r#"nnn..." and 37 more. As a rule they were in "#;
            assert!(err.contains(says) && err.contains(then), "{err}");
            assert!(err.lines().count() == 1 && err.len() < 1600, "{err}");
            // Neither's listing may fail; what there is of the first still counts.
            for cut in ["/opt", "/top/opt"] {
                a.cut = cut.into();
                let (now, code, err, _) = a.ask();
                assert_eq!((&now, code), (&globs, Some(0)), "{err}");
                let says = "bko-holt: warning: couldn't find out whether the backup has more at /opt than at /top/opt, ";
                assert!(err.contains(says) && !err.contains("42"), "{err}");
            }
            // It may not be in the backup at all.
            a.cut = String::new();
            a.gone("/opt");
            assert_eq!((a.ask().0, a.ask().2), (globs, String::new()));
        }
    }

    /// What was in a tmpfs or a ramfs alone is not said; but where the backup has a
    /// file at both places, it may be of a tree without that.
    #[test]
    fn what_was_in_memory_alone_is_not_said() {
        for name in TOOLS {
            for (fstype, is_memory) in [("tmpfs", true), ("ramfs", true), ("overlay", false)] {
                let mut a = Asked::new(name, "/opt", &["/top/opt"]);
                a.over.place = place("/opt", fstype);
                a.file("/top/opt/f").dir("/top/opt/d").link("/top/opt/x");
                a.file("/opt/new").dir("/opt/d").dir("/opt/x");
                let (globs, code, err, _) = a.ask();
                assert_eq!((globs, code), (a.globs(true, Some("/top/opt")), Some(0)));
                assert_eq!(err.is_empty(), is_memory, "{fstype}: {err}");
                a.file("/opt/f");
                let says = format!(
                    r#": "new". As a rule it was in the {fstype} mounted there. If part of /top/opt "#
                );
                assert!(a.ask().2.contains(&says));
            }
        }
    }

    /// Of two places each is asked, and their globs stay in the plan's order.
    #[test]
    fn two_places_stay_in_order() {
        let t = crate::testutil::TempDir::new("second-views");
        let over = ["/a", "/a/b"].map(|at| Over {
            place: place(at, "tmpfs"),
            at: at.into(),
            views: vec![format!("/top{at}")],
            globs: vec![format!("!{at}"), format!("!{at}/**")],
            below: vec![],
        });
        let prefix = ["rustic-bko".to_string()];
        let cmds = over.each_ref().map(|o| ask(o, &prefix, "rustic-bko", "s"));
        let cmds: Vec<&Cmd> = cmds.iter().rev().collect();
        let bin = fakes(t.path(), &[("rustic-bko", r#"echo '-rw 0 0 "f"'"#.into())]);
        let (globs, _) = asked(t.path(), "**\n!/x/**\n", &cmds, &bin);
        assert_eq!(globs, "**\n!/a\n!/a/**\n!/a/b\n!/a/b/**\n!/x/**\n");
    }
}
