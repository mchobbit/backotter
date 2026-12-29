//! The flags that stop a step of load's boot stage on `FreeBSD` and `MidnightBSD`
//! (chflags(1)): the restore gave the restored files and folders the source's.

/// The shell function `unheld PATH COMMAND...`: runs COMMAND with those flags of PATH
/// off that stop it, for root too, and then gives PATH all its flags as they were,
/// whether COMMAND failed or not (its exit status is COMMAND's).  They are the ones in
/// `$stops`: by itself 0x60006, which stop a write to a file and a new name in a folder
/// (`SF_IMMUTABLE`, `SF_APPEND`, `UF_IMMUTABLE`, `UF_APPEND`: schg, sappnd, uchg,
/// uappnd); 0x160016 for what is to be deleted (`SF_NOUNLINK` and `UF_NOUNLINK` too:
/// sunlnk, uunlnk).  Tried on UFS and ZFS, 2026-12-29.
///
/// While COMMAND runs, `$held` is PATH's flags by name, and empty where none was
/// cleared.  It can be another `unheld`.  Where they can't be cleared, COMMAND runs all
/// the same and says what it can't do; `stuck` says when kern.securelevel is why, and
/// the way out.  Where they can't be set again, a warning has the command for it: the
/// step `warns`.
///
/// The caller sets `$t`, the target.  A warning is read once load has unmounted that, so
/// its commands are for the restored system, with a path as that system has it (`seen`),
/// in quotes for a shell where it needs them (`quoted`).
/// What a step says that fails is for this system: the target is still there then.
///
/// (`"${@}"`: `"$@"` is the script's own command to load/shtools.rs.)
///
/// It is a subshell, so the caller's variables stay, and the caller has to ignore the
/// signals that a terminal or load can send (`trap '' HUP INT QUIT TERM`), or one
/// would end the step in between.  A power cut leaves PATH without those flags.
macro_rules! unheld {
    () => {
        r#"stops=0x60006; off=noschg,nouchg,nosappnd,nouappnd,nosunlnk,nouunlnk; quoted() { p=$1; q=; case $p in *[!A-Za-z0-9/._-]*) while case $p in *\'*) ;; *) false ;; esac; do q=$q${p%%\'*}"'\\''"; p=${p#*\'}; done; p="'$q$p'" ;; esac; printf %s "$p"; }; seen() { p=${1#"$t"}; quoted "${p:-/}"; }; has() { o=$(stat -L -f %Of "$1" 2>/dev/null); [ $((0$o & $2)) != 0 ]; }; stuck() { has "$1" $stops && [ "$(sysctl -n kern.securelevel 2>/dev/null || echo 0)" -gt 0 ]; }; unheld() ( p=$1; shift; held=; has "$p" $stops || { "${@}"; exit; }; was=$o; held=$(stat -L -f %Sf "$p"); chflags $off "$p" || { held=; ! stuck "$p" || echo "No flag of $(seen "$p") can be cleared: kern.securelevel was raised above 0 in this rescue system after the restore began, and can't be lowered while it runs. Start a rescue system that doesn't raise it. If no disk, volume or dataset of this restore is unlocked by a key file, go on there with load --only open, then --only mount, restore, boot and close. If one is, a restart loses its temporary key: run the whole load again, unless you gave load that key with --key-file" >&2; "${@}"; exit; }; "${@}"; r=$?; [ ! -e "$p" ] || chflags "$was" "$p" || echo "warning: $(seen "$p") had the flags $held on the source. This step cleared them for a moment, and couldn't set them again. On the restored system, run: chflags $held $(seen "$p")" >&2; exit $r );"#
    };
}
pub(crate) use unheld;

/// A UFS whose source had no .snap, and to which newfs gave one: $1 its top folder,
/// whose times stay, by way of the file $2, and $3 the target.  Not where a link on the way
/// (that no file system of the target is mounted on) leads out of that, nor one that has
/// something in it: made on the source after the dump and before the backup.
pub(crate) const NO_SNAP: &str = concat!(
    unheld!(),
    r#" t=$(cd -P "$3" && pwd -P) || exit 1; u=$(cd -P "$1" 2>/dev/null && pwd -P) || exit 0; { [ -d "$u"/.snap ] && [ ! -L "$u"/.snap ]; } || exit 0; case $u/ in "$t"/*) ;; *) echo "warning: ${1#"$3"} leads out of the restored system while load runs (to $u): its .snap is left as it is" >&2; exit 0 ;; esac; [ -z "$(ls -A "$u"/.snap)" ] || { echo "warning: $(seen "$u"/.snap) has something in it, so it stays as the backup has it, though the source had no .snap when its layout was dumped. If you don't need it, delete it on the restored system" >&2; exit 0; }; gone() { touch -r "$1" "$2" && { stops=0x160016; unheld "$1"/.snap rmdir "$1"/.snap; } && touch -r "$2" "$1"; }; trap '' HUP INT QUIT TERM; unheld "$u" gone "$u" "$2""#
);

/// `geli::backup_script`'s part that writes: in the folder `$b`, from the directory `$d`.
///
/// `wr I NEW` writes backup I to NEW, `same OCTAL NEW` gives that an old backup's flags,
/// `del OLD` deletes a backup that has another name now, and `kept COMMAND...` keeps the times of `$b` where its flags had to go
/// for COMMAND (`unheld "$b" kept ...`): then all of it is as on the source.  `left OLD`
/// says what to do about one that is still there.
///
/// `inside FILE`: whether FILE is no link, or one that leads to something in the target
/// `$t`; `ours FILE` also that it is a file.  Nothing else is written, deleted or given
/// flags: an absolute link leads into the rescue system here.  `away` and `stay` say it.
pub(crate) const GELI_WRITE: &str = concat!(
    unheld!(),
    r#" kept() { [ -z "$held" ] || touch -r "$b" "$d"/times; "${@}"; r=$?; [ -z "$held" ] || touch -r "$d"/times "$b" || echo "warning: $(seen "$b"): its times aren't the source's" >&2; return $r; }; put() { cat "$d/$1" > "$2"; }; wr() { if [ -e "$2" ]; then unheld "$2" put "$1" "$2"; else unheld "$b" kept put "$1" "$2"; fi; }; octal() { stat -L -f %Of "$1" 2>/dev/null; }; same() { [ -z "$1" ] || [ $(((0$1 ^ 0$(octal "$2")) & ~0x800)) = 0 ] || chflags "$1" "$2" || echo "warning: $(seen "$2") couldn't be given the flags of the source's GELI metadata backup, which had another name. On the restored system, run: chflags $1 $(seen "$2")" >&2; }; rmold() { rm -f "$1" 2>"$d"/why; }; inside() { [ ! -L "$1" ] || { x=$(realpath "$1" 2>/dev/null) && case $x in "$t"/*) ;; *) false ;; esac; }; }; ours() { [ -f "$1" ] && inside "$1"; }; away() { inside "$1" || echo "warning: $(seen "$1") is a link that leads out of the restored system while load runs, or to nothing: it is left as it is. If it is a GELI metadata backup, it is an old provider's: never give it to geli restore, or the new provider would be lost. On the restored system, delete it, or write it again: geli backup PROVIDER $(seen "$1") (if ls -lo shows schg, uchg, sappnd or uappnd on the file it leads to, first run chflags 0 on that, and set the flags again afterwards)" >&2; }; stay() { echo "warning: the new GELI metadata backup of $1 couldn't be written in $(seen "$b"), as its name there is such a link. Any other backup of it there is the old provider's: never give it to geli restore" >&2; }; gone() { stops=0x160016; if [ -L "$1" ]; then rm -f "$1" 2>"$d"/why; else unheld "$1" rmold "$1"; fi; }; there() { { [ -f "$1" ] || [ -L "$1" ]; } && inside "$1"; }; del() { ! there "$1" || { unheld "$b" kept gone "$1"; ! there "$1" || left "$1" >&2; }; }; left() { e=; [ ! -f "$d"/why ] || read -r e < "$d"/why; n=$(seen "$1"); c="rm -f $n"; w=; [ -L "$1" ] || ! has "$1" 0x160016 || { c="chflags $off $n && $c"; w=1; }; ! has "$b" $stops || { c="chflags $off $(seen "$b") && $c; chflags $(stat -L -f %Sf "$b") $(seen "$b")"; w=1; }; [ -z "$w" ] || c="$c (in single-user mode, if sysctl kern.securelevel says more than 0 there)"; echo "warning: $n is the old provider's GELI metadata backup, and couldn't be deleted (${e##*: }). Never give it to geli restore: the new provider would be lost. Delete it on the restored system: $c"; };"#
);

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// A folder for a script, whose stat, chflags, touch, rm and rmdir keep to the flags
    /// that `flag` gave a path, as `FreeBSD`'s do for root.
    pub(crate) struct Rig {
        _tmp: crate::testutil::TempDir,
        pub(crate) root: PathBuf,
    }

    /// `n PATH` is the file with PATH's flags (octal), `on PATH MASK` whether it has one
    /// of MASK's, and `no PATH` what a tool then says.
    const COMMON: &str = r#"n() { echo "$FLAGS/$(echo "$1" | tr / _)"; }
of() { x=$(n "$1"); [ -f "$x" ] && sed '' "$x" || echo 0; }
on() { [ $((0$(of "$1") & $2)) != 0 ]; }
no() { echo "${0##*/}: $1: Operation not permitted" >&2; exit 1; }
"#;
    // (A write that a flag stops, the mode stops here.)
    const FAKES: [(&str, &str); 8] = [
        (
            "stat",
            r#"[ "$1 $2" = "-L -f" ] && [ -e "$4" ] || exit 1
case $3 in %Of) of "$4" ;; %Sf) s=; for x in 0x20000:schg 2:uchg 0x40000:sappnd 4:uappnd 0x100000:sunlnk 0x10:uunlnk 0x800:uarch; do ! on "$4" ${x%:*} || s=$s,${x#*:}; done; echo "${s#,}" ;; esac
"#,
        ),
        (
            "chflags",
            r#"echo "$1 $2" >>"$FLAGS.log"; f=$(n "$2")
case $1 in no*) [ "$REFUSE" != clear ] || no "$2"; o=$(printf %o $((0$(of "$2") & ~0x160016))) ;; *) [ "$REFUSE" != set ] || no "$2"; o=$1 ;; esac
echo "$o" >"$f"; if on "$2" 0x20002 || { [ -f "$2" ] && on "$2" 0x60006; }; then chmod a-w "$2"; else chmod u+w "$2"; fi
"#,
        ),
        ("touch", "for f; do :; done; ! on \"$f\" 0x60006 || no \"$f\"; exec /usr/bin/touch \"$@\"\n"),
        ("rm", "for f; do case $f in -*) ;; *) [ -L \"$f\" ] || ! on \"$f\" 0x160016 || no \"$f\"; ! on \"${f%/*}\" 0x60006 || no \"$f\" ;; esac; done; eval \"$RM\"; exec /bin/rm \"$@\"\n"),
        ("rmdir", "! on \"$1\" 0x160016 || no \"$1\"; ! on \"${1%/*}\" 0x60006 || no \"$1\"; eval \"$RM\"; exec /bin/rmdir \"$1\"\n"),
        ("cat", "eval \"$CAT\"; exec /bin/cat \"$@\"\n"),
        ("sysctl", "[ \"$*\" = \"-n kern.securelevel\" ] && echo \"${LEVEL:--1}\"\n"),
        ("geli", "echo \"$2\" >\"$3\"\n"),
    ];

    impl Rig {
        pub(crate) fn new(tag: &str) -> Self {
            let tmp = crate::testutil::TempDir::new(tag);
            let root = std::fs::canonicalize(tmp.path()).unwrap();
            for d in ["bin", "flags"] {
                std::fs::create_dir(root.join(d)).unwrap();
            }
            for (name, text) in FAKES {
                let f = root.join("bin").join(name);
                std::fs::write(&f, format!("#!/bin/sh\n{COMMON}{text}")).unwrap();
                crate::testutil::executable(f);
            }
            Self { _tmp: tmp, root }
        }

        fn at(&self, path: &Path) -> PathBuf {
            self.root.join("flags").join(path.display().to_string().replace('/', "_"))
        }

        /// The fake chflags, with OCTAL.
        pub(crate) fn flag(&self, path: &Path, octal: &str) {
            assert!(self.run("chflags \"$@\"", &[octal, &path.display().to_string()], &[]).0);
        }

        pub(crate) fn flags(&self, path: &Path) -> String {
            std::fs::read_to_string(self.at(path)).map_or_else(|_| "0".into(), |t| t.trim().into())
        }

        /// Whether SCRIPT did well with ARGS and with ENV set, and its standard error.
        pub(crate) fn run(&self, script: &str, args: &[&str], env: &[(&str, &str)]) -> (bool, String) {
            let path = std::env::var("PATH").unwrap_or_default();
            let o = Command::new("sh")
                .args(["-c", script, "sh"])
                .args(args)
                .env("PATH", format!("{}:{path}", self.root.join("bin").display()))
                .env("FLAGS", self.root.join("flags"))
                .envs(env.iter().copied())
                .output()
                .unwrap();
            (o.status.success(), String::from_utf8_lossy(&o.stderr).into_owned())
        }

        /// `run`'s calls of chflags since the last time.
        pub(crate) fn calls(&self) -> usize {
            let log = self.root.join("flags.log");
            let n = std::fs::read_to_string(&log).map_or(0, |t| t.lines().count());
            let _ = std::fs::remove_file(log);
            n
        }
    }

    pub(crate) fn mtime(p: &Path) -> std::time::SystemTime {
        std::fs::metadata(p).unwrap().modified().unwrap()
    }

    /// The flags that stop a write, each, two at once, and with one that doesn't.
    pub(crate) const STOPS: [&str; 6] = ["400000", "2", "1000000", "4", "400002", "404000"];
    /// Each signal that a terminal or load can send, to the step's shell and to the one
    /// that runs the command.
    pub(crate) const SIGNALS: &str = "for s in HUP INT QUIT TERM; do kill -$s $PPID; done";

    /// A UFS whose top folder has schg (tester U, 2026-12-29), or whose .snap has it:
    /// `rmdir` failed there, and load stopped after the erase.
    #[test]
    fn a_flag_on_the_top_folder_keeps_no_snap() {
        let r = Rig::new("no-snap-flags");
        let (top, by) = (r.root.join("t"), r.root.join("snapref"));
        let snap = top.join(".snap");
        let new = |of_top: &str, of_snap: &str| {
            let _ = r.run("rm -rf \"$1\"; chmod -R u+w \"$1\" 2>/dev/null; /bin/rm -rf \"$1\"", &[&top.display().to_string()], &[]);
            std::fs::create_dir_all(&snap).unwrap();
            let old = Command::new("touch").args(["-t", "200101010000"]).arg(&top).status().unwrap();
            assert!(old.success());
            r.flag(&snap, of_snap);
            r.flag(&top, of_top);
            r.calls();
            mtime(&top)
        };
        let go = |env: &[(&str, &str)]| r.run(NO_SNAP, &[&top.display().to_string(), &by.display().to_string(), &r.root.display().to_string()], env);
        let good = (true, String::new());
        for of_top in STOPS.iter().chain(&["0", "4000"]) {
            for of_snap in ["0", "400000", "4000000", "20"] {
                let time = new(of_top, of_snap);
                for _ in 0..2 {
                    assert_eq!(go(&[]), good, "{of_top} {of_snap}");
                    assert!(!snap.exists(), "{of_top} {of_snap}");
                    assert_eq!((r.flags(&top).as_str(), mtime(&top)), (*of_top, time), "{of_snap}");
                }
            }
        }
        // Nothing to clear: chflags isn't run.
        new("4000", "0");
        assert_eq!((go(&[]), r.calls()), (good.clone(), 0));
        // From whole restores, 2026-12-29: one with something in it stopped load after the
        // erase ("rmdir: Directory not empty").  It is the backup's, and stays as it is.
        for of_snap in ["0", "400000"] {
            let time = new("400000", "0");
            std::fs::write(snap.join("x"), "s").unwrap();
            r.flag(&snap, of_snap);
            r.calls();
            let was = mtime(&snap);
            let said = "warning: /t/.snap has something in it, so it stays as the backup has it, though the source had no .snap when its layout was dumped. If you don't need it, delete it on the restored system\n";
            assert_eq!((go(&[]), r.calls()), ((true, said.to_string()), 0));
            assert_eq!((std::fs::read_to_string(snap.join("x")).unwrap().as_str(), mtime(&snap), r.flags(&snap).as_str()), ("s", was, of_snap));
            assert_eq!((r.flags(&top).as_str(), mtime(&top)), ("400000", time));
        }
        // rmdir fails: an error, and the flags and times are back.
        let time = new("400000", "0");
        let (ok, said) = go(&[("RM", "echo 'rmdir: x: Input/output error' >&2; exit 1")]);
        assert!(!ok && !said.contains("warning"), "{said}");
        assert_eq!((r.flags(&top).as_str(), mtime(&top)), ("400000", time));
        // Ctrl-C, Ctrl-\ and load's own stop don't end it in between.
        new("400000", "0");
        assert_eq!(go(&[("RM", SIGNALS)]), good);
        assert!(!snap.exists() && r.flags(&top) == "400000");
        // The flags can't be set again: said, with what to run.
        new("404000", "0");
        let (ok, said) = go(&[("REFUSE", "set")]);
        assert!(ok && said.contains("warning: /t had the flags schg,uarch on the source."), "{said}");
        assert!(said.ends_with("On the restored system, run: chflags schg,uarch /t\n"), "{said}");
        // They can't be cleared (kern.securelevel): nobody says that they were.
        new("400000", "0");
        let (ok, said) = go(&[("REFUSE", "clear")]);
        assert!(!ok && said.contains("Operation not permitted") && !said.contains("cleared"), "{said}");
        assert!(snap.exists() && r.flags(&top) == "400000" && !said.contains("kern.securelevel"));
        let (ok, said) = go(&[("REFUSE", "clear"), ("LEVEL", "1")]);
        assert!(!ok && said.contains("No flag of /t can be cleared: kern.securelevel was raised above 0 in this rescue system after the restore began, "), "{said}");
        // A temporary key is lost then, so --only open isn't the way on for a key file.
        assert!(said.contains("If one is, a restart loses its temporary key: run the whole load again, unless you gave load that key with --key-file\n"), "{said}");
        // Review, 2026-12-29: a link on the way to it out of the target leads to the rescue
        // system's own .snap; and one that is .snap itself isn't newfs's.
        let far = r.root.join("far");
        std::fs::create_dir_all(far.join("m/.snap")).unwrap();
        let t = r.root.join("target");
        std::fs::create_dir(&t).unwrap();
        std::os::unix::fs::symlink(&far, t.join("d")).unwrap();
        let at = |top: &str| r.run(NO_SNAP, &[&format!("{}{top}", t.display()), &by.display().to_string(), &t.display().to_string()], &[]);
        let (ok, said) = at("/d/m");
        assert!(ok && far.join("m/.snap").exists() && said.starts_with("warning: /d/m leads out of the restored system while load runs (to "), "{said}");
        std::os::unix::fs::symlink(&far, t.join(".snap")).unwrap();
        assert_eq!(at(""), good);
        assert!(t.join(".snap").exists());
        // The restored system's own top folder is /, and an odd name is quoted.
        let seen = |t: &str, p: &str| {
            let s = format!("{} t=$1; echo \"$(seen \"$2\")\" >&2", unheld!());
            r.run(&s, &[t, p], &[]).1
        };
        assert_eq!((seen("/m", "/m"), seen("/m", "/m/a b"), seen("/m", "/m/v/x.eli")), ("/\n".into(), "'/a b'\n".into(), "/v/x.eli\n".into()));
        // Review, 2026-12-29: one with a ' in it too (the GPT label "it's b"), so that a shell
        // reads back what the file is called, in the command of a warning too.
        let _ = r.run("chmod -R u+w \"$1\"", &[&top.display().to_string()], &[]);
        for name in ["it's b", "'", "''a'", "$(x)`y`\\"] {
            let back = format!("eval \"set -- $(cat)\"; printf %s \"$1\"");
            let o = Command::new("sh").args(["-c", &format!("printf %s \"$1\" | {{ {back}; }}"), "sh", seen("/m", &format!("/m/{name}")).trim_end()]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&o.stdout), format!("/{name}"));
            let f = r.root.join(name);
            std::fs::write(&f, "").unwrap();
            r.flag(&f, "400000");
            let s = format!("{} t=$1; unheld \"$2\" true", unheld!());
            let (ok, said) = r.run(&s, &[r.root.to_str().unwrap(), f.to_str().unwrap()], &[("REFUSE", "set")]);
            let cmd = said.trim_end().rsplit_once("system, run: ").unwrap().1.replace(" schg ", " 400000 ").replace('/', &format!("{}/", r.root.display()));
            assert!(ok && r.flags(&f) == "0", "{said}");
            let _ = r.run(&cmd, &[], &[]);
            assert_eq!(r.flags(&f), "400000", "{cmd}");
        }
    }
}
