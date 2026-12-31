//! The flags that stop a step of load's boot stage on `FreeBSD` and `MidnightBSD`
//! (chflags(1)): the restore gave the restored files and folders the source's.

/// `seen PATH`: PATH as the restored system has it, without the target `$t`, and in quotes
/// for a shell where it needs them (`quoted`).
macro_rules! seen {
    () => {
        r#"quoted() { p=$1; q=; case $p in *[!A-Za-z0-9/._-]*) while case $p in *\'*) ;; *) false ;; esac; do q=$q${p%%\'*}"'\\''"; p=${p#*\'}; done; p="'$q$p'" ;; esac; printf %s "$p"; }; seen() { p=${1#"$t"}; quoted "${p:-/}"; };"#
    };
}
pub(crate) use seen;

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
        concat!(
            "stops=0x60006; off=noschg,nouchg,nosappnd,nouappnd,nosunlnk,nouunlnk; ",
            crate::other::flags::seen!(),
            r#" has() { o=$(stat -L -f %Of "$1" 2>/dev/null); [ $((0$o & $2)) != 0 ]; }; stuck() { has "$1" $stops && [ "$(sysctl -n kern.securelevel 2>/dev/null || echo 0)" -gt 0 ]; }; unheld() ( p=$1; shift; held=; has "$p" $stops || { "${@}"; exit; }; was=$o; held=$(stat -L -f %Sf "$p"); chflags $off "$p" || { held=; ! stuck "$p" || echo "No flag of $(seen "$p") can be cleared: kern.securelevel was raised above 0 in this rescue system after the restore began, and can't be lowered while it runs. Start a rescue system that doesn't raise it. If no disk, volume or dataset of this restore is unlocked by a key file, go on there with load --only open, then --only mount, restore, boot and close. If one is, a restart loses its temporary key: run the whole load again, unless you gave load that key with --key-file" >&2; "${@}"; exit; }; "${@}"; r=$?; [ ! -e "$p" ] || chflags "$was" "$p" || echo "warning: $(seen "$p") had the flags $held on the source. This step cleared them for a moment, and couldn't set them again. On the restored system, run: chflags $held $(seen "$p")" >&2; exit $r );"#
        )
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

/// `salt FILE`: the start of the salt of a GELI provider, or of the one that a metadata
/// backup is of; nothing if FILE is empty, damaged or not there.  geli init makes another
/// each time, and geli setkey keeps it.
macro_rules! salt {
    () => {
        r#" salt() { x=$(geli dump "$1" 2>/dev/null | grep Salt); printf %.16s "${x##* }"; };"#
    };
}
pub(crate) use salt;

/// `geli::backup_script`'s functions, for the folder `$b` and load's own `$d`, in RAM.  Its
/// doc says how they work together; `$salts` and `$news` are the new providers' salts and
/// their backups' new names.
///
/// Small ones: `is` (there is something, a link to nothing too), `octal` (a file's flags),
/// `same OCTAL FILE` (gives it those), `bare FILE` (takes off those that are in the way),
/// `rest KEY FILE` (what follows KEY and a space in the first such line; KEY is no pattern, and
/// a last line that was cut off doesn't count), `was KEY` (the flags that the note has for it;
/// it fails, and says so, where that can't be flags), `flush FILE...` (waits until they and
/// the folder are on the disk: on UFS `sync` only starts that), `wr I FILE` (writes backup
/// I there without emptying the file first, so that a cut leaves the old or the new one).
///
/// `inside FILE`: whether FILE is no link, or one that leads to something in the target
/// `$t`; `ours FILE` also that it is a file.  Nothing else is written, deleted or given
/// flags: an absolute link leads into the rescue system here.  `away` and `stay` say it.
///
/// `look I DEV SALT NEW OLD... . TGT` decides for one provider, and changes nothing;
/// `take`, `drop` and `put` do it for all.  `del FILE` deletes one, and says where its old
/// metadata still is; `left FILE` says what to do about one that couldn't be deleted.
pub(crate) const GELI_WRITE: &str = concat!(
    unheld!(),
    salt!(),
    r#" is() { [ -e "$1" ] || [ -L "$1" ]; };"#,
    r#" octal() { stat -L -f %Of "$1" 2>/dev/null; };"#,
    r#" same() { [ $(((0$1 ^ 0$(octal "$2")) & ~0x800)) = 0 ] || chflags "$1" "$2" || echo "warning: $(seen "$2") couldn't be given its flags from the source. On the restored system, run: chflags $1 $(seen "$2")" >&2; };"#,
    r#" bare() { ! has "$1" $stops || chflags $off "$1" 2>/dev/null || unheld "$1" true; };"#,
    r#" rest() { [ ! -f "$2" ] || while IFS= read -r l; do case $l in "$1 "*) printf %s "${l#"$1 "}"; break ;; esac; done < "$2"; };"#,
    r#" was() { x=$(rest "$1" "$h"); case $x in *[!0-7]*|?????????*) echo "warning: $(seen "$h") is damaged, so the flags of $(seen "$b"), or of a GELI metadata backup in it, may not be the source's" >&2; return 1 ;; esac; printf %s "$x"; };"#,
    r#" flush() { fsync "${@}" "$b" || sync; };"#,
    r#" wr() { ! is "$2" || bare "$2"; dd if="$d/$1" of="$2" conv=notrunc status=none && truncate -s "$(stat -f %z "$d/$1")" "$2" && flush "$2"; };"#,
    r#" inside() { [ ! -L "$1" ] || { x=$(realpath "$1" 2>/dev/null) && case $x in "$t"/*) ;; *) false ;; esac; }; };"#,
    r#" ours() { [ -f "$1" ] && inside "$1"; };"#,
    // Where the backup is now that LINK, an old name here, led to: /var/backups is done first,
    // and it has another name there by now.  Then the link's provider gets a file here.  Each
    // other link to nothing, or out of the target, stays.
    r#" gone() ( [ -L "$1" ] && [ ! -e "$1" ] || exit 1; n=${1##*/}; case $olds in *"/${n%.eli}/"*) ;; *) exit 1 ;; esac; q=$1; for x in 1 2 3 4 5 6 7 8; do [ -L "$q" ] || break; l=$(readlink "$q"); case $l in /*) exit 1 ;; esac; q=${q%/*}/$l; done; v=$(cd -P "$t"/var/backups 2>/dev/null && pwd -P) || exit 1; case $v/ in "$t"/*) ;; *) exit 1 ;; esac; [ "${q%/*}" -ef "$v" ] && [ ! "$v" -ef "$b" ] || exit 1; q=${q##*/}; while IFS=/ read -r x n; do [ -n "$x" ] && [ "$n.eli" = "$q" ] || continue; for f in "$v"/*.eli; do [ ! -L "$f" ] && [ -f "$f" ] && [ "$(salt "$f")" = "$x" ] || continue; printf %s "$f"; exit 0; done; done < "$d"/names; exit 1 );"#,
    r#" away() { inside "$1" || gone "$1" > /dev/null || echo "warning: $(seen "$1") is a link that leads out of the restored system while load runs, or to nothing: it is left as it is. If it is a GELI metadata backup, it is an old provider's: never give it to geli restore, or the new provider would be lost. On the restored system, delete it (if ls -ldo shows schg, uchg, sappnd or uappnd on its folder, first run chflags 0 on that, and set the flags again afterwards), or write it again: geli backup PROVIDER $(seen "$1") (if ls -lo shows schg, uchg, sappnd or uappnd on the file it leads to, first run chflags 0 on that, and set the flags again afterwards)" >&2; };"#,
    r#" stay() { echo "warning: the new GELI metadata backup of $1 couldn't be written in $(seen "$b"), as its name there is such a link. Any other backup of it there is the old provider's: never give it to geli restore" >&2; };"#,
    r#" each() { if [ "$pass" = hold ]; then hold "${@}"; else look "${@}"; fi; };"#,
    r#" fresh() { echo "warning: $(seen "$b/$1.eli") is a new file (mode 600). $2 may not be the source's" >&2; };"#,
    // `keep`: the names on the source whose file is still that provider's, though it has another
    // provider's new salt.  That came through a link (load makes none), or by a second name in
    // this folder.  But where the provider's own salt is in another file here, a run with other
    // names wrote this one.  (`to`: its link by the new name leads there, so that isn't its
    // own.)  A second name in the other folder (`twin`) tells nothing: the contents come first,
    // and the file goes to the provider that they are of.
    r#" hold() { s=$3; new=$4; shift 4; printf '%s\n' "$s $new" >> "$d"/who; for n; do [ "$n" != . ] || break; printf '%s\n' "$s/$n" >> "$d"/names; f="$b/$n.eli"; ours "$f" || continue; x=$(salt "$f"); if [ -z "$x" ]; then [ "$n" = "$new" ] || continue; else case $x/$salts in "$s"/*) continue ;; *" $x "*) ;; *) continue ;; esac; [ -L "$f" ] || { ! own && via; } || continue; fi; keep="$keep$n/"; done; };"#,
    r#" own() { for q in "$b"/*.eli "$b/.bko-$s.eli"; do [ -L "$q" ] || [ "$(salt "$q")" != "$s" ] || to "$t/var/backups" || to "$t/boot" || return 0; done; return 1; };"#,
    r#" to() { [ -L "$1/$new.eli" ] && [ "$1/$new.eli" -ef "$q" ]; };"#,
    r#" via() { for q in "$t"/var/backups/*.eli "$t"/boot/*.eli "$b"/*.eli; do [ "$q" -ef "$f" ] || continue; [ ! -L "$q" ] || return 0; m=${q##*/}; case $q/$olds in "$f"/*) ;; "$b"/*"/${m%.eli}/"*) return 0 ;; "$b"/*) ;; *) [ "${q%/*}" -ef "$b" ] || twin="$twin$n/" ;; esac; done; return 1; };"#,
    // `y` is the file that stays, `$d/mine` has those that go, and `w` is the flags.
    r#" held() { g=$n; led=; a=$(rest "$x" "$d"/who); };"#,
    r#" look() { i=$1; dev=$2; s=$3; new=$4; shift 4; y=; e=; late=; to=; c=$(was "!$s"); a=; g=; led=; w=$(was "$s") && had=$w || had=1; : > "$d"/mine; for n; do [ "$n" != . ] || { late=1; continue; };"#,
    // A link by a new name that the source can't have had isn't its backup.
    // `led`: its name that is a link to a backup which has another name by now (`gone`).
    r#" f="$b/$n.eli"; if [ -z "$late" ] && x=$(gone "$f"); then had=1; g=$n; a=; led=$x; [ "$n" = "$new" ] || printf '%s\n' "$n" >> "$d"/mine; continue; fi; ours "$f" || continue; [ -z "$late" ] || [ ! -L "$f" ] || continue; x=$(salt "$f"); u=;"#,
    // Nor is one that is another provider's still (`keep`).
    // `u`: empty, or by now another provider's; and it stays where that has this name.
    // `g`: its name that another's file has; if it has no other file, it gets a new one (`c`),
    // and `a` has the other's new name.
    // Its own, a second name of the file that stays by the new name, is left.
    r#" case $late$keep in 1*"/$n/"*) continue ;; esac; if [ "$x" != "$s" ]; then case $keep in *"/$n/"*) ;; *) case $salts in *" $x "*) u=1 ;; esac; case $n/$x in "$new"/) had=1; e=$n; continue ;; esac; [ -z "$late" ] || continue; case $u$news in 1*"/$n/"*) if [ "$n" = "$new" ] || [ ! -L "$f" ]; then z=; [ "$n" != "$new" ] || z=1; case $twin in *"/$n/"*) z=1 ;; esac; [ -n "$x$z" ] || had=1; [ -z "$z" ] || { had=1; held; }; continue; fi ;; esac ;; esac; elif [ "$n" != "$new" ] && [ ! -L "$f" ] && [ ! -L "$b/$new.eli" ] && [ "$f" -ef "$b/$new.eli" ]; then continue; fi;"#,
    // `to`: the one that the new name, a link, leads to.
    r#" had=1; [ -z "$u" ] || [ -L "$f" ] || held; if [ "$n" = "$new" ]; then y=$n; else printf '%s\n' "$n" >> "$d"/mine; [ -L "$f" ] || { [ -n "$y$u" ] || y=$n; [ ! "$f" -ef "$b/$new.eli" ] || to=$n; }; fi; done;"#,
    r#" [ ! -L "$b/$new.eli" ] || y=${to:-$y};"#,
    // From a run that was cut.
    r#" n=.bko-$s; if [ "$y" = "$new" ]; then ! is "$b/$n.eli" || echo "$n" >> "$d"/mine; elif [ "$(salt "$b/$n.eli")" = "$s" ]; then had=1; y=$n; fi;"#,
    // From a run with other names for the disks: its files go.  Where the source had a second
    // name for its backup here, only a note can say which one that run made.
    r#" l=; z=$y; [ -z "$s" ] || for f in "$b"/*.eli; do case $f in *[[:cntrl:]]*) continue ;; esac; m=${f##*/}; m=${m%.eli}; case $keep in *"/$m/"*) continue ;; esac; [ "$m" != "$new" ] && [ ! -L "$f" ] && [ "$(salt "$f")" = "$s" ] || continue; q=$f; ! to "$t/var/backups" && ! to "$t/boot" || continue; [ "$y" != "$new" ] || [ ! "$f" -ef "$b/$y.eli" ] || continue; had=1; y=${y:-$m}; o=; for q in "$b"/*.eli "$b/$n.eli"; do [ "$q" = "$f" ] || [ -L "$q" ] || [ ! "$q" -ef "$f" ] || o=1; done; if [ -z "$o" ] || grep -qxFe "-$m" "$h" 2>/dev/null; then printf '%s\n' "$m" >> "$d"/mine; else l="$l $(seen "$f")"; fi; done;"#,
    r#" [ -n "$z" ] || [ -z "$l" ] || echo "warning: the new GELI metadata backup of $dev had these names already:$l. If one of them is a name that the disk had in an earlier run of load, delete that one on the restored system" >&2;"#,
    r#" y=${y:-$e}; [ -n "$had" ] || return 0; [ -n "$y" ] || [ -z "$g" ] || c=1; [ "$y" = "$n" ] || inside "$b/$new.eli" || gone "$b/$new.eli" > /dev/null || { stay "$dev"; return 0; }; [ -n "$s" ] || geli dump "$dev" || exit 1; geli backup "$dev" "$d/$i" || exit 1;"#,
    r#" case $c$y in 1|1.bko-*) printf '%s\n' "$new/$a/$g/$led" >> "$d"/fresh; echo "!$s 1" >> "$d"/had ;; esac;"#,
    // `r`: more than a write in place.  (A link by the new name goes with the old ones.)
    r#" w=${w:-$(octal "$b/$y.eli")}; [ "$y" = "$new" ] && [ ! -s "$d"/mine ] && [ $((0$w & $stops)) = 0 ] || r=1; [ "$y" = "$new" ] || [ ! -L "$b/$new.eli" ] || printf '%s\n' "$new" >> "$d"/mine; cat "$d"/mine >> "$d"/old; printf '%s\n' "$s ${w:-0}" "-$new" >> "$d"/had; printf '%s\n' "$i/${w:-0}/$new/$y/$b/$n.eli" >> "$d"/todo; };"#,
    // Which file is new: said after each `look`, as only then it is known whether the one that
    // had the name goes to `a`, or only loses the name (`a` has another file here).
    r#" say() { while IFS=/ read -r m a o x; do w="Its mode, owner, flags and ACL"; if [ -n "$x" ]; then w="$(seen "$b/$o.eli") was a link to a backup that is $(seen "$x") now. The new file's mode, owner, flags and ACL"; elif [ -n "$a" ]; then x="its old"; [ "$o" != "$m" ] || x=this; x="The file that had $x name held another provider's new metadata"; w="$x. The new file's mode, owner, flags and ACL"; while IFS=/ read -r _ _ n y _; do [ "$n" != "$a" ] || [ ! "$b/$y.eli" -ef "$b/$o.eli" ] || w="$x, and is $(seen "$b/$a.eli") now, so the mode, owner, flags and ACL of these two"; done < "$d"/todo; fi; fresh "$m" "$w"; done < "$d"/fresh; };"#,
    // One that another provider keeps too (a second name) isn't renamed: `kept`.
    r#" kept() { while IFS=/ read -r _ _ m n _; do [ "$m" != "$n" ] || [ -L "$b/$m.eli" ] || [ ! "$b/$m.eli" -ef "$1" ] || return 0; done < "$d"/todo; return 1; };"#,
    // (`-`: its own salt, where a power cut left the old name alone, already written.)
    r#" take() { while IFS=/ read -r i w new y tmp; do [ "$y" = "$new" ] || { [ "$b/$y.eli" = "$tmp" ] || { ! is "$tmp" || { bare "$tmp"; rm -f "$tmp"; }; x=$(salt "$b/$y.eli"); [ "$tmp" != "$b/.bko-$x.eli" ] || x=-; case $keep in *"/$y/"*) [ "$b/.bko-$x.eli" -ef "$b/$y.eli" ] || x=- ;; esac; case $salts in *" $x "*) ;; *) kept "$b/$y.eli" || { bare "$b/$y.eli"; ln -P "$b/$y.eli" "$tmp" 2>/dev/null; } ;; esac; [ -z "$y" ] || is "$tmp" || { fresh "$new" "Its mode, owner, flags and ACL"; x=${tmp##*/.bko-}; echo "!${x%.eli} 1" >> "$h"; flush "$h"; }; }; wr "$i" "$tmp" || return 1; }; done < "$d"/todo; };"#,
    // Links first, or a cut would leave one that leads to nothing.
    r#" drop() { for q in -L -e; do while IFS= read -r n; do [ ! $q "$b/$n.eli" ] || del "$b/$n.eli"; done < "$d"/old; flush; done; };"#,
    r#" put() { while IFS=/ read -r i w new y tmp; do f="$b/$new.eli"; bad=; if [ "$y" = "$new" ]; then [ -e "$f" ] || { rm -f "$f"; fresh "$new" "It was a link to a backup that has another name now. Its mode, owner, flags and ACL"; }; cmp -s "$d/$i" "$f" || wr "$i" "$f" || bad=1; else ! is "$f" || del "$f"; bare "$tmp"; { ln -P "$tmp" "$f" && flush "$f" && rm -f "$tmp"; } || mv -f "$tmp" "$f" || return 1; fi; same "$w" "$f"; flush "$f"; [ -z "$bad" ] || return 1; done < "$d"/todo; };"#,
    r#" rmold() { rm -f "$1" 2>"$d"/why; };"#,
    // Its second name in the other folder, or NAME: `unheld` puts the flags of a path back that
    // is still there, and a provider's file would lose them there.
    r#" other() ( for q in "$t"/var/backups "$t"/boot; do [ "$q" -ef "$b" ] || for f in "$q"/*.eli; do [ -L "$f" ] || [ ! "$f" -ef "$1" ] || { printf %s "$f"; exit; }; done; done; printf %s "$1" );"#,
    r#" del() ( x=$(salt "$1"); o=; q=$(other "$1"); case $1/$salts in "$b"/.bko-*|"$1"/*" $x "*) ;; *) if [ -L "$1" ]; then o="was a link to $(seen "$(realpath "$1")"), and the new one is a file of its own"; elif [ "$(stat -f %l "$1")" -gt 1 ]; then o="has another name too (inode $(stat -f %i "$1"), flags $(octal "$1")), which stays"; [ "$q" != "$1" ] || o="$o without those flags"; fi ;; esac; [ -z "$o" ] || echo "warning: $(seen "$1"), an old provider's GELI metadata backup, $o. Unless load writes that file again too, never give it to geli restore: the new provider would be lost" >&2; if [ -L "$1" ]; then rmold "$1"; else unheld "$q" rmold "$1"; fi; ! is "$1" || left "$1" >&2 );"#,
    r#" left() { e=; [ ! -f "$d"/why ] || read -r e < "$d"/why; n=$(seen "$1"); x="rm -f $n"; w=; [ -L "$1" ] || ! has "$1" 0x160016 || { x="chflags $off $n && $x"; w=1; }; [ $((0$k & 0x60006)) = 0 ] || { x="chflags $off $(seen "$b") && $x; chflags $k $(seen "$b")"; w=1; }; [ -z "$w" ] || x="$x (in single-user mode, if sysctl kern.securelevel says more than 0 there)"; echo "warning: $n is the old provider's GELI metadata backup, and couldn't be deleted (${e##*: }). Never give it to geli restore: the new provider would be lost. Delete it on the restored system: $x"; };"#,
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

    /// `n PATH` is the file with PATH's flags (octal), which go with the file and not with
    /// its name (its inode, and when that was made), `on PATH MASK` whether it has one
    /// of MASK's, and `no PATH` what a tool then says.
    const COMMON: &str = r#"n() { echo "$FLAGS/$(/usr/bin/stat -L -c %i_%.9W "$1" 2>/dev/null)"; }
end() { [ -L "$1" ] || [ ! -f "$1" ] || [ "$(/usr/bin/stat -c %h "$1")" != 1 ] || /bin/rm -f "$(n "$1")"; }
of() { x=$(n "$1"); y=0; [ ! -f "$x" ] || read -r y <"$x"; echo "$y"; }
on() { [ $((0$(of "$1") & $2)) != 0 ]; }
no() { echo "${0##*/}: $1: Operation not permitted" >&2; exit 1; }
"#;
    // (A write that a flag stops, the mode stops here.)
    const FAKES: [(&str, &str); 13] = [
        (
            "stat",
            r#"case "$1 $2" in "-f %l") exec /usr/bin/stat -c %h "$3" ;; "-f %i") exec /usr/bin/stat -c %i "$3" ;; "-f %z") exec /usr/bin/stat -c %s "$3" ;; esac
[ "$1 $2" = "-L -f" ] && [ -e "$4" ] || exit 1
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
        ("rm", "for f; do case $f in -*) ;; *) [ -L \"$f\" ] || ! on \"$f\" 0x160016 || no \"$f\"; ! on \"${f%/*}\" 0x60006 || no \"$f\" ;; esac; done; eval \"$RM\"; for f; do case $f in -*) ;; *) end \"$f\" ;; esac; done; exec /bin/rm \"$@\"\n"),
        (
            "mv",
            r#"[ $# = 3 ] || exit 2; [ -L "$2" ] || ! on "$2" 0x160016 || no "$2"; ! on "${2%/*}" 0x60006 || no "$2"; ! on "${3%/*}" 0x60006 || no "$3"
[ ! -f "$3" ] || [ -L "$3" ] || { ! on "$3" 0x160016 || no "$3"; }; eval "$MV"; end "$3"; exec /bin/mv "$@"
"#,
        ),
        ("rmdir", "! on \"$1\" 0x160016 || no \"$1\"; ! on \"${1%/*}\" 0x60006 || no \"$1\"; eval \"$RM\"; exec /bin/rmdir \"$1\"\n"),
        ("cat", "eval \"$CAT\"; exec /bin/cat \"$@\"\n"),
        ("dd", "eval \"$DD\"; exec /usr/bin/dd \"$@\"\n"),
        (
            "ln",
            r#"[ $# = 3 ] && [ "$1" = -P ] || exit 2; [ -L "$2" ] || ! on "$2" 0x160016 || no "$2"; ! on "${3%/*}" 0x60006 || no "$3"
[ ! -f "$3" ] || [ -L "$3" ] || { ! on "$3" 0x160016 || no "$3"; }; eval "$MV"; exec /usr/bin/ln "$@"
"#,
        ),
        ("sysctl", "[ \"$*\" = \"-n kern.securelevel\" ] && echo \"${LEVEL:--1}\"\n"),
        // (FreeBSD's fails where there is nothing, as GNU's does with -e.)
        ("realpath", "PATH=/usr/bin:/bin exec realpath -e \"$1\"\n"),
        ("geli", GELI),
        ("fsync", "for f; do [ -e \"$f\" ] || exit 1; done\n"),
    ];

    /// geli's `dump`, of a device or of a file with a backup, which has a salt for each
    /// contents, and no more than an error for an empty file (the lines are indented so by
    /// 15.1's); and `backup`: the device's name, and `$KEY`, by which setkey changed it.
    pub(crate) const GELI: &str = r#"[ "$1" != dump ] || { l=$2; case $2 in /dev/*) ;; *) l=; [ ! -f "$2" ] || read -r l <"$2" ;; esac; case $l in "") echo "geli: Cannot read metadata from file $2." >&2; exit 1 ;; /dev/*) l=${l#/dev/}; l=${l%% *} ;; *) l=${l%% *}-${l#* } ;; esac; printf 'Metadata on %s:\n     magic: GEOM::ELI\n      Salt: %s\n' "$2" "${l}0123456789abcdef"; exit; }; echo "$2$KEY" >"$3"
"#;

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
            let o = Command::new("/usr/bin/stat").args(["-L", "-c", "%i_%.9W"]).arg(path).output().unwrap();
            self.root.join("flags").join(String::from_utf8_lossy(&o.stdout).trim())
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

    /// Whole restores, 2026-12-31: `was .SALT` found the line `!SALT 1`, as `.` was any
    /// character: /boot got the flags 1 in place of schg, and nothing said so.
    #[test]
    fn the_notes_keys_are_plain_text() {
        let r = Rig::new("geli-note");
        let h = r.root.join(".bko-had");
        let (b, h) = (r.root.display().to_string(), h.display().to_string());
        let was = |note: &str, key: &str| {
            std::fs::write(&h, note).unwrap();
            let (ok, said) = r.run(&format!("t=/none; b=$1; h=$2; {GELI_WRITE} x=$(was \"$3\"); echo \"$? $x\" >&2"), &[&b, &h, key], &[]);
            assert!(ok, "{said}");
            said
        };
        for (note, key, want) in [
            // The case itself, and the other two kinds of line.
            ("!S 1\nS 2\n-n\n.S 400000\n", ".S", "400000"),
            ("!S 1\nS 2\n-n\n.S 400000\n", "!S", "1"),
            (".S 400000\n-S 7\n!S 1\nS 2\n", "S", "2"),
            // One key is the start or the end of another; the first of two lines counts.
            ("SS 1\nS1 3\nxS 4\nS 2\nS 5\n", "S", "2"),
            // What a pattern would take for something else.
            ("ab 1\na.b 2\n", "a.b", "2"),
            ("a 1\n* 2\n", "*", "2"),
            ("a 1\n[a] 2\n", "[a]", "2"),
            ("a 1\n? 2\n", "?", "2"),
            ("a/b 2\n", "a/b", "2"),
            ("ab 1\na\\b 2\n", "a\\b", "2"),
            ("a 1\n-a b 2\n", "-a b", "2"),
            ("a 1\n", ".*", ""),
            // None, no note's line, and a line that a power cut left without its end.
            ("", "S", ""),
            ("-S\n", "-S", ""),
            ("S 2\n.S 4000", ".S", ""),
        ] {
            assert_eq!(was(note, key), format!("0 {want}\n"), "{note:?} {key}");
        }
        // What can't be flags isn't used.
        for bad in ["8", "4x0", "schg", "-1", "0x20000", "400000 1", "400000400000", "$(touch x)", " 2"] {
            let said = was(&format!(".S {bad}\n"), ".S");
            assert!(said.starts_with("warning: ") && said.contains(".bko-had is damaged, so the flags of ") && said.ends_with(" may not be the source's\n1 \n"), "{bad}: {said}");
        }
        assert_eq!(was(".S 37777777\n", ".S"), "0 37777777\n");
    }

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
