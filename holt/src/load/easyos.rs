//! `load` for EasyOS (docs/design/easyos.md).  The partition stage makes
//! the MBR as the dump has it (types, the boot flag, starts; only the
//! working partition may change size); format keeps the ext4's UUID
//! (limine.conf's `wkg_uuid=`, by which the initrd finds it), its label and
//! features (`encrypt` among them), and the FAT's volume id and label, so
//! `--new-uuids` is refused.  The mount stage mounts the two partitions at
//! the backup's tree: the ext4 at /mnt/<its source name>, the FAT at
//! /run/easyos/esp; there is no `/` and no fstab.
//!
//! The restore leaves `.session/tempwork` empty (overlayfs's work
//! directory: `easyos_restore_globs`) and restores everything else as the
//! backup has it: the session's whiteouts (0:0 character devices) and
//! `trusted.overlay.*` xattrs, modes, owners, times and links.  easy.sfs is
//! the same file byte for byte, so an origin naming a lower inode names
//! the same one after.
//!
//! The boot stage regenerates nothing (no chroot, no fstab, no initramfs,
//! no loader install, no NVRAM entry: Limine boots by the removable path
//! UEFI takes with no entry, and by BIOS from the MBR's code), writes the
//! MBR's code and the gap's Limine stage 2 back byte for byte (`bko-holt
//! boot-areas`, as Tiny Hat's), checks the restored kernel, initrd, sfs,
//! limine.conf and BOOTX64.EFI against the dump, and keeps its log beside
//! the working directory, never in the session.  For a dump of a running
//! EasyOS it puts the working directory's two running flags back as a
//! clean shutdown leaves them (`flags_cmd`: `.fsckme.flg` removed,
//! `.XLOADED` false); an offline dump's are restored as they are.

use super::RUN_DIR;
use super::commands::{Builder, Cmd, log_copy};
use crate::easyos::{BOOTX64, ESP_AT, INITRD, LIMINE_CONF, TEMPWORK, UPPER};
use crate::json::Value;

/// Where the boot stage's log goes: the working partition's root, beside
/// the working directory (EasyOS's /mnt/<dev>/bko-holt), never in the
/// session.
pub const LOG_IN_WKG: &str = "bko-holt";

/// The layout's boot.easyos, when the source is EasyOS.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "easyos"])
        .filter(|e| e.as_object().is_some())
}

/// V's string K.
fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// The strings in the array V; anything else in it is passed over.
fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// boot.easyos's partition of ROLE (esp, wkg).
pub fn part<'a>(e: &'a Value, role: &str) -> Option<&'a Value> {
    e.get_arr("partitions")?
        .iter()
        .find(|p| p.get_str("role") == Some(role))
}

/// Where the working partition is in the tree, as the dump has it, when it
/// is one load can put in a path: /mnt/<a kernel name>.
pub fn wkg_at(e: &Value) -> Option<String> {
    let at = part(e, "wkg")?.get_str("at")?;
    let name = at.strip_prefix("/mnt/")?;
    crate::sys::safe_name(name, b"-_").then(|| at.to_string())
}

/// The working directory as the dump has it ("" or a relative path), when
/// it is one load can put in a path.
fn wkg_dir(e: &Value) -> Option<String> {
    s(e, "wkg_dir").filter(|dir| !dir.starts_with('/') && crate::puppy::safe_rel(dir))
}

/// REL in the working directory DIR, from the working partition's root.
fn in_tree(dir: &str, rel: &str) -> String {
    if dir.is_empty() {
        rel.to_string()
    } else {
        format!("{dir}/{rel}")
    }
}

/// What a restored EasyOS tree has once the restore is done: the working
/// directory's initrd (`crate::other::restored_marker`; each distinct path
/// made once and kept for the process).
pub fn marker(layout: &Value) -> &'static str {
    // autorewritten
    use std::collections::BTreeSet;
    use std::sync::Mutex;
    static MADE: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

    let e = of(layout);
    let at = e.and_then(wkg_at).unwrap_or_else(|| "/mnt".into());
    let dir = e.and_then(wkg_dir).unwrap_or_default();
    let path = format!("{}/{}", at.trim_start_matches('/'), in_tree(&dir, INITRD));

    let Ok(mut made) = MADE.lock() else {
        return "mnt";
    };
    if let Some(known) = made.get(path.as_str()) {
        return known;
    }
    let new: &'static str = Box::leak(path.into_boxed_str());
    made.insert(new);
    new
}

/// Whether the dump says the working partition's root had no lost+found
/// (an older dump doesn't say).
fn no_lost_found(e: &Value) -> bool {
    e.bool_at(&["wkg", "root_lost_found"]) == Some(false)
}

/// Whether the dump is of a running EasyOS (boot.easyos.live): its
/// snapshot then holds the running flags (`flags_cmd`).
fn live(e: &Value) -> bool {
    e.get_bool("live") == Some(true)
}

/// The mark the format stage leaves when it made the working partition's
/// ext4 (`easyos_format_mark`), in `RUN_DIR` (gone at a reboot).
pub(crate) fn lost_found_mark() -> String {
    format!("{RUN_DIR}/easyos-mkfs-lost-found")
}

/// The shell that removes the empty lost+found mke2fs made at DIR's root,
/// only while MARK is there (the format stage made the file system and no
/// mount stage since has removed it), and consumes MARK: a directory (no
/// symlink), uid and gid 0, mode 0700, no entries; any other is left, and
/// said.
pub(crate) fn lost_found_cmd(dir: &str, mark: &str) -> String {
    let d = super::shell_quote(&format!("{dir}/lost+found"));
    let m = super::shell_quote(mark);
    format!(
        "m={m}; [ -e \"$m\" ] || exit 0; d={d}; if [ -d \"$d\" ] && [ ! -L \"$d\" ] && [ \"$(stat -c %u:%g:%a \"$d\")\" = 0:0:700 ] && [ -z \"$(ls -A \"$d\")\" ]; then rmdir \"$d\"; elif [ -e \"$d\" ] || [ -L \"$d\" ]; then echo \"easyos: $d isn't mke2fs's empty lost+found: left\" >&2; fi; rm -f \"$m\""
    )
}

/// Where `flags_cmd` keeps the times it puts back, in `RUN_DIR` (gone at a
/// reboot; the format and restore stages remove them, `easyos_flags_clear`,
/// and so does another restore's boot stage, load/kept.rs): the
/// working directory's (before `.fsckme.flg` goes), `.XLOADED`'s while its
/// bytes aren't read yet (`.new`), and `.XLOADED`'s once they were `true`.
pub(crate) fn flags_refs() -> [String; 3] {
    [
        format!("{RUN_DIR}/easyos-wkgdir-times"),
        format!("{RUN_DIR}/easyos-xloaded-times"),
        format!("{RUN_DIR}/easyos-xloaded-times.new"),
    ]
}

/// The shell that puts the restored working directory DIR (relative to the
/// working partition's mount point ROOT; "" for its root; SHOWN in messages:
/// "easyos/", or "") back as a clean shutdown leaves it, for a dump of a
/// running EasyOS, whose snapshot holds its two running flags (the user's
/// decision, 2026-12-12):
/// - `.fsckme.flg` (rc.sysinit writes `DEV,ext4,` at each boot; rc.shutdown
///   removes it, unless it holds `REQUEST`, the shutdown menu's "reboot
///   with a file system check"): removed when it holds rc.sysinit's bytes,
///   so the restored first boot is no boot after an improper shutdown (the
///   initrd's init runs `e2fsck -p -f` for one, whose pass 3 makes the
///   lost+found the source's ext4 hasn't).  One holding `REQUEST` is kept,
///   as rc.shutdown keeps it; one holding anything else is left, and said.
/// - `.XLOADED` (xwin writes `true` when X starts and `false`, no newline,
///   when X exits cleanly; a start that finds `true` waits 30 seconds on
///   its "X exited uncleanly" dialog): `true` written `false` in place, as
///   xwin does (the same inode, mode, owner and xattrs).
///
/// Nothing else: a flag that isn't there, isn't a regular file, or holds
/// anything else is left.  The working directory is DIR as resolved
/// (`cd -P`), and must be under ROOT as resolved: a link on the way that
/// leads out of the working partition stops the step (said, nothing done).
/// The working directory keeps its restored atime and mtime (`touch -r`,
/// ns), and `.XLOADED` its own (their ctimes change): nothing in EasyOS
/// reads either flag's times, so the bytes are the only change.  Before
/// each change the times are said (`stat`, into load.log, for a stop that
/// a reboot of the rescue follows: `RUN_DIR` is gone then) and saved in
/// `flags_refs`; `.XLOADED`'s saved times count only once its bytes were
/// read as `true` (`.new` until then).  A boot stage run again (a resume)
/// finds the flags as they should be, and puts back the times a stop in
/// between left; it writes `false` only over `true`, `false` or nothing (a
/// stop between `>`'s truncation and the write), and leaves anything else
/// with its own times (read only when 5 bytes or fewer).  A flag it can't read
/// fails the step.  Prints what it did, each line beginning "easyos:
/// running flag" (BackShot1's bs1-restore and bs1-verify read those in the
/// restored load.log).
pub(crate) fn flags_cmd(root: &str, dir: &str, shown: &str) -> String {
    // DECISION(easyos-running-flags): EasyOS's "running" flags are cleared, so the first boot runs
    // no file system check. Alternative: restore them as they were. User, 2026-12-12.
    let [dt, xt, _] = flags_refs();
    flags_script(root, dir, shown, &dt, &xt)
}

/// `flags_cmd` with the times kept in DT and XT (and XT.new: the tests'
/// own).
fn flags_script(root: &str, dir: &str, shown: &str, dt: &str, xt: &str) -> String {
    // autoreviewed: original kept
    let q = super::shell_quote;
    format!(
        r#"p={root}; r={dir}; s={s}; dt={dt}; xt={xt}; xn=$xt.new
mkdir -p -m 700 "${{dt%/*}}" || exit 1
no() {{ echo "easyos: $*: no running flag reset" >&2; exit 0; }}
P=$(cd -P -- "$p" 2>/dev/null && pwd -P) || no "$p isn't a directory"
[ -z "$r" ] || [ ! -L "$p/$r" ] || no "the working directory $p/$r is a link"
d=$(cd -P -- "$p/$r" 2>/dev/null && pwd -P) || no "the working directory $p/$r isn't a directory"
case $d/ in "$P"/*) ;; *) no "the working directory $p/$r is $d, outside the working partition's $P (a link on the way)" ;; esac
said() {{ stat -c "easyos: running flags: before the reset, %n had atime %x, mtime %y" "$@" || exit 1; }}
n=.fsckme.flg; f=$d/$n
if [ -f "$f" ] && [ ! -L "$f" ]; then
  c=$(cat "$f" && echo .) || exit 1; c=${{c%.}}; v=${{c%,ext4,}}
  case $c in
    *REQUEST*) echo "easyos: $s$n asks for a file system check at the next boot (REQUEST, the shutdown menu's): kept, as rc.shutdown keeps it" ;;
    *)
      case $v in
        "$c" | "" | *[!A-Za-z0-9_-]*) echo "easyos: $s$n doesn't hold rc.sysinit's DEV,ext4,: left" >&2 ;;
        *) said "$d" "$f"; touch -r "$d" "$dt" && rm -f "$f" && echo "easyos: running flag $s$n removed, as rc.shutdown removes it (the restored first boot runs no e2fsck)" || exit 1 ;;
      esac ;;
  esac
elif [ -e "$f" ] || [ -L "$f" ]; then echo "easyos: $s$n isn't a regular file: left" >&2
fi
if [ -e "$dt" ]; then touch -r "$dt" "$d" && rm -f "$dt" || exit 1; fi
n=.XLOADED; x=$d/$n
reg() {{ [ -f "$x" ] && [ ! -L "$x" ]; }}
xc() {{ c=$(cat "$x" && echo .) || exit 1; c=${{c%.}}; }}
if [ -e "$xn" ]; then
  if reg; then touch -r "$xn" "$x" || exit 1; fi
  rm -f "$xn"
fi
if [ ! -e "$xt" ] && reg && [ "$(stat -c %s "$x")" = 4 ]; then
  touch -r "$x" "$xn" || exit 1
  xc
  if [ "$c" = true ]; then said "$x"; mv -f "$xn" "$xt" || exit 1
  else touch -r "$xn" "$x" && rm -f "$xn" || exit 1
  fi
fi
if [ -e "$xt" ]; then
  if reg && [ "$(stat -c %s "$x")" -le 5 ] 2>/dev/null && touch -r "$x" "$xn" && xc && {{ [ "$c" = true ] || [ "$c" = false ] || [ -z "$c" ]; }}; then
    printf %s false > "$x" && touch -r "$xt" "$x" && rm -f "$xt" "$xn" && echo "easyos: running flag $s$n true written false, as xwin writes it when X exits cleanly (no 30-second dialog at the restored first X start)" || exit 1
  else
    if [ -e "$xn" ]; then if reg; then touch -r "$xn" "$x" || exit 1; fi; rm -f "$xn"; fi
    rm -f "$xt"
    if reg; then echo "easyos: $s$n doesn't hold true or false now: left" >&2; fi
  fi
fi
"#,
        root = q(root),
        dir = q(dir),
        s = q(shown),
        dt = q(dt),
        xt = q(xt),
    )
}

/// A file the boot stage's check wants: its path in the tree, its size and
/// SHA-256 (empty: unchecked).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct WantFile {
    pub path: String,
    pub size: String,
    pub sha: String,
}

/// What the boot stage's check wants of the restored tree.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Want {
    /// The working partition's place in the tree (/mnt/<dev>).
    pub wkg_at: String,
    /// The working directory on it.
    pub dir: String,
    /// The kernel, the initrd and the sfs, paths from the partition's root.
    pub files: Vec<WantFile>,
    /// The FAT's files, paths from its root.
    pub esp: Vec<WantFile>,
    /// The session's whiteouts as the dump counted them (empty: unknown).
    pub whiteouts: String,
}

/// `check_script`'s functions: `wf` and `ef` check one file of the working
/// partition (`$p`) or the FAT (`$e`): PATH SIZE SHA, an empty one unchecked.
const CHECK_FUNCTIONS: &str = r#"file() { [ ! -L "$1" ] && [ -f "$1" ]; }
dir() { [ ! -L "$1" ] && [ -d "$1" ]; }
chk() {
  if file "$1/$2"; then
    z=$(stat -c %s "$1/$2"); [ -z "$3" ] || [ "$z" = "$3" ] || err "$4$2 is $z bytes, not the dump's $3"
    if [ -n "$5" ]; then h=$(sha256sum < "$1/$2" | cut -d' ' -f1); [ "$h" = "$5" ] || err "$4$2's SHA-256 is $h, not the dump's $5"; fi
  else
    err "$4no $2"
  fi
}
wf() { chk "$p" "$1" "$2" "the working partition: " "$3"; }
ef() { chk "$e" "$1" "$2" "the FAT: " "$3"; }"#;

/// The check of a restored tree at T, as a shell script: the working
/// partition has the kernel, the initrd and the sfs of the dump's sizes and
/// SHA-256s, the session `.session/session1/` and an empty
/// `.session/tempwork/`; the FAT has limine.conf and BOOTX64.EFI as the
/// dump read them.  Nothing is followed through a link.  The session's
/// whiteouts are counted and said (the live system wrote on after the
/// dump, so a different count is no mismatch).
pub fn check_script(t: &str, w: &Want) -> String {
    // autorewritten
    let q = super::shell_quote;
    let check = |function: &str, f: &WantFile| {
        format!("{function} {} {} {}\n", q(&f.path), q(&f.size), q(&f.sha))
    };
    let on_wkg = w.files.iter().map(|f| check("wf", f));
    let on_fat = w.esp.iter().map(|f| check("ef", f));
    let checks: String = on_wkg.chain(on_fat).collect();
    let (t, wkg_at, dir) = (q(t), q(&w.wkg_at), q(&w.dir));
    let fat_files = w.esp.len();
    let counted = if w.whiteouts.is_empty() {
        "?"
    } else {
        &w.whiteouts
    };
    format!(
        r#"t=$(readlink -f {t}) || exit 1; errs=; nbad=0
err() {{ errs="${{errs}}easyos: $*
"; nbad=$((nbad + 1)); }}
p=$t{wkg_at}; e=$t{ESP_AT}; d=$p/{dir}
{CHECK_FUNCTIONS}
{checks}dir "$d/{UPPER}" || err "the working directory has no {UPPER}/"
if dir "$d/{TEMPWORK}"; then [ -z "$(ls -A "$d/{TEMPWORK}")" ] || err "{TEMPWORK}/ isn't empty (overlayfs wants it empty at mount)"; else err "the working directory has no {TEMPWORK}/"; fi
[ -z "$errs" ] || {{ printf %s "$errs" >&2; echo "easyos: $nbad mismatches in the restored working partition and FAT" >&2; exit 1; }}
n=$(find "$d/{UPPER}" -type c -exec stat -c '%t:%T' {{}} + 2>/dev/null | grep -c '^0:0$')
echo "easyos: the working partition has the kernel, the initrd and the sfs as the dump read them, {UPPER}/ ($n whiteouts; the dump counted {counted}) and an empty {TEMPWORK}/; the FAT has {fat_files} files as the dump read them"
"#
    )
}

/// boot.easyos's check wants (`check_script`).
pub fn want(e: &Value) -> Want {
    // autorewritten
    let number = |n: Option<u64>| n.map(|n| n.to_string()).unwrap_or_default();
    // RECORD: the dump's of the file at PATH.
    let file = |path: String, record: &Value| WantFile {
        path,
        size: number(record.get_u64("size_bytes")),
        sha: s(record, "sha256").unwrap_or_default(),
    };
    let on_wkg = |k: &str| {
        let record = e.at(&["wkg", k])?;
        let path = s(record, "path").filter(|p| crate::puppy::safe_rel(p) && !p.is_empty())?;
        Some(file(path, record))
    };
    let on_fat = |(k, path): (&str, &str)| {
        let record = e.at(&["esp", k]).filter(|r| !r.is_null())?;
        Some(file(path.to_string(), record))
    };
    Want {
        wkg_at: wkg_at(e).unwrap_or_default(),
        dir: wkg_dir(e).unwrap_or_default(),
        files: ["kernel", "initrd", "sfs"]
            .into_iter()
            .filter_map(on_wkg)
            .collect(),
        esp: [("limine_conf", LIMINE_CONF), ("bootx64", BOOTX64)]
            .into_iter()
            .filter_map(on_fat)
            .collect(),
        whiteouts: number(e.u64_at(&["session", "whiteouts"])),
    }
}

/// The roles, their names in messages.
const ROLES: [(&str, &str); 2] = [("esp", "the FAT"), ("wkg", "the working partition")];

impl Builder<'_> {
    /// The two partitions at the backup's tree, which no fstab line mounts:
    /// the ext4 plainly, the FAT with the ownership and mode options the
    /// backup read it with (`easyos_esp_options`).
    pub(crate) fn easyos_mounts(&mut self, e: &Value) -> Vec<(String, Cmd)> {
        // autorewritten
        let mut mounts = Vec::new();
        for (role, what) in ROLES {
            let Some(p) = part(e, role) else {
                continue; // easyos_problems says so
            };
            let at = if role == "esp" {
                Some(ESP_AT.to_string())
            } else {
                wkg_at(e)
            };
            let fstype = p.get_str("fstype").filter(|t| !t.is_empty());
            let (Some(source), Some(fstype), Some(at)) = (p.get_str("device"), fstype, at) else {
                self.problems.push(format!(
                    "EasyOS: the dump doesn't say which device, filesystem or place {what} is"
                ));
                continue;
            };
            let Some(node) = self.names.dev(source) else {
                self.problems
                    .push(format!("EasyOS: {what} is {source}, which isn't restored"));
                continue;
            };
            let options = if fstype == "vfat" {
                self.easyos_esp_options()
            } else {
                "defaults".to_string()
            };
            let dir = format!("{}{at}", self.opts.target);
            let mount = Cmd::new(&["mount", "-t", fstype, "-o", &options, &node, &dir])
                .why(format!("EasyOS: {what}, at {at} in the backup's tree"));
            mounts.push((at, mount));
        }
        mounts
    }

    /// After the working partition's mount, before the restore: mke2fs's
    /// lost+found removed where the source's root had none (the image's
    /// ext4 hasn't one: `wkg.root_lost_found` false), so the restored root
    /// has the source's entries and link count (its mtime the restore
    /// sets after).  Only an empty directory, root's, mode 0700, as mke2fs
    /// makes it, and only once after this load's own format stage made the
    /// file system (`lost_found_mark`, which the removal consumes): a
    /// mount stage run again on a resume (the restore perhaps done) leaves
    /// whatever is there.  A dump that doesn't say (older) keeps it.  None
    /// where nothing is to be done.
    pub(crate) fn easyos_lost_found(&self, e: &Value, p: &str) -> Option<Cmd> {
        // autorewritten
        if wkg_at(e).as_deref() != Some(p) || !no_lost_found(e) {
            return None;
        }
        let root = format!("{}{p}", self.opts.target);
        Some(
            Cmd::new(&["sh", "-c", &lost_found_cmd(&root, &lost_found_mark())]).why(
                "EasyOS: the working partition's root had no lost+found (the image's ext4 has \
                 none); mke2fs's, empty, removed before the restore, once after this load's \
                 format stage made it",
            ),
        )
    }

    /// The format stage's last command, where `easyos_lost_found` has work:
    /// the mark that this stage made the working partition's ext4 (FORMAT
    /// has its mke2fs), so mke2fs's lost+found is the only one there.
    pub(crate) fn easyos_format_mark(&self, format: &[Cmd]) -> Option<Cmd> {
        // autorewritten
        let e = of(&self.layout.v).filter(|e| no_lost_found(e))?;
        let node = self.names.dev(part(e, "wkg")?.get_str("device")?)?;
        let makes_it = |c: &Cmd| {
            let program = c.argv.first().map(String::as_str);
            matches!(program, Some("mke2fs" | "mkfs.ext4")) && c.argv.contains(&node)
        };
        if !format.iter().any(makes_it) {
            return None;
        }
        let script = format!(
            "mkdir -p {RUN_DIR} && printf '%s\\n' {} > {}",
            super::shell_quote(&node),
            super::shell_quote(&lost_found_mark())
        );
        Some(Cmd::new(&["sh", "-c", &script]).why(
            "EasyOS: this stage made the working partition's ext4, so the mount stage may \
             remove mke2fs's lost+found (the source had none)",
        ))
    }

    /// The format and restore stages' command, for a dump of a running
    /// EasyOS: the times `flags_cmd` saves (`flags_refs`) removed, so none
    /// an earlier load left in this rescue boot is put on this restore's
    /// files (a restore made again is a new start for the boot stage's
    /// reset: its flags and times are the snapshot's again).
    pub(crate) fn easyos_flags_clear(&self) -> Option<Cmd> {
        of(&self.layout.v).filter(|e| live(e))?;
        let [dt, xt, xn] = flags_refs();
        Some(Cmd::new(&["rm", "-f", &dt, &xt, &xn]).why(
            "EasyOS: no times an earlier load saved for the running flags' reset (the boot \
             stage's) are left",
        ))
    }

    /// The FAT's mount options for the restore: those of ownership and mode
    /// the source mounted it with, where it was mounted (FAT keeps neither),
    /// else "defaults" (EasyOS mounts it nowhere).
    fn easyos_esp_options(&self) -> String {
        // autorewritten
        const OWNER: [&str; 5] = ["uid=", "gid=", "fmask=", "dmask=", "umask="];
        let find = |list: &str, k: &str, v: &str| {
            self.layout
                .arr(&["storage", list])
                .iter()
                .find(|x| x.get_str(k) == Some(v))
        };
        let mount = find("backup_sources", "path", ESP_AT)
            .and_then(|b| b.get_str("from"))
            .and_then(|from| find("mounts", "target", from));
        let mut kept: Vec<&str> = Vec::new();
        for list in ["options", "super_options"] {
            let options = mount.and_then(|m| m.get_str(list)).unwrap_or_default();
            for o in options.split(',') {
                if OWNER.iter().any(|k| o.starts_with(k)) && !kept.contains(&o) {
                    kept.push(o);
                }
            }
        }
        if kept.is_empty() {
            "defaults".into()
        } else {
            kept.join(",")
        }
    }

    /// The restore's globs on EasyOS: `.session/tempwork` restored empty
    /// (its own metadata kept): overlayfs's work directory, which it wants
    /// empty at mount.
    pub(crate) fn easyos_restore_globs(&self) -> Vec<String> {
        let place = of(&self.layout.v).and_then(|e| Some((wkg_at(e)?, wkg_dir(e)?)));
        place
            .map(|(at, dir)| format!("!{at}/{}/**", in_tree(&dir, TEMPWORK)))
            .into_iter()
            .collect()
    }

    /// What load doesn't restore on EasyOS (plan problems), and what the
    /// plan should say (notes).
    fn easyos_problems(&mut self, e: &Value) {
        // autorewritten
        for r in strs(e.get("refusals")) {
            self.problems
                .push(format!("the dump refused this system: {r}"));
        }
        if self.opts.new_uuids {
            self.problems.push(
                "EasyOS with --new-uuids isn't restored: Limine's limine.conf on the FAT names \
                 the working partition by its file system UUID (wkg_uuid=), by which EasyOS's \
                 initrd finds it, and the restore keeps limine.conf as it was, so a new UUID \
                 boots nothing"
                    .into(),
            );
        }
        for (role, what) in ROLES {
            match part(e, role) {
                Some(p) => self.easyos_geometry_problems(p, role, what),
                None => self
                    .problems
                    .push(format!("EasyOS: the dump has no {what}")),
            }
        }
        let wkg = part(e, "wkg");
        if let Some(p) = wkg {
            let fstype = p.get_str("fstype").unwrap_or_default();
            if fstype != "ext4" {
                self.problems.push(format!(
                    "EasyOS: the working partition is {fstype}, not ext4"
                ));
            }
        }
        if wkg_at(e).is_none() || wkg_dir(e).is_none() {
            let at = wkg.and_then(|p| p.get_str("at")).unwrap_or_default();
            let dir = e.get_str("wkg_dir").unwrap_or_default();
            self.problems.push(format!(
                "EasyOS: the dump's working partition's place {at:?} or directory {dir:?} isn't \
                 one load puts in a path"
            ));
        }
        self.easyos_area_problems(e);

        if self.opts.no_nvram || self.opts.removable {
            self.notes.push(format!(
                "EasyOS: --no-nvram and --removable change nothing: load makes no UEFI entry \
                 (the source needs none: the FAT's {BOOTX64} is the removable path UEFI boots)"
            ));
        }
        self.notes.push(
            "EasyOS: boot the restored disk with the source's disk detached: both have the same \
             file system UUIDs, and EasyOS's initrd takes the working partition by its UUID \
             (wkg_uuid=)"
                .into(),
        );
        self.notes.push(
            "EasyOS: its initrd grows the working partition to the disk's end at boot only while \
             it is still the image's size and place (inc/01resize-wkg); a restored partition of \
             another size is left as it is"
                .into(),
        );
    }

    /// The image's geometry, against the layout's: the FAT as it was, the
    /// working partition where it started (only it may change size).  P is
    /// boot.easyos's partition of ROLE, WHAT in messages.
    fn easyos_geometry_problems(&mut self, p: &Value, role: &str, what: &str) {
        // autorewritten
        let dev = p.get_str("device").unwrap_or_default();
        let device = self.layout.device(dev);
        let was = |k: &str| p.get_u64(k);
        let now = |k: &str| device.and_then(|d| d.get_u64(k));

        if let ("esp", Some(was)) = (role, was("size_bytes")) {
            let now = now("size_bytes");
            if now != Some(was) {
                let now =
                    now.map_or_else(|| "of no size the layout says".into(), |n| n.to_string());
                self.problems.push(format!(
                    "EasyOS: {what} ({dev}) would be {now} bytes instead of the image's {was}: \
                     only the working partition may change size (--fit-largest or --fit)"
                ));
            }
        }
        if let (Some(was), Some(now)) = (was("start_bytes"), now("start_bytes")) {
            if was != now {
                self.problems.push(format!(
                    "EasyOS: {what} ({dev}) would start at byte {now} instead of the image's {was}"
                ));
            }
        }
    }

    /// The boot areas' problems: what `bko-holt boot-areas` would refuse,
    /// said at plan time (Limine's stage 1 in the MBR, its stage 2 in the
    /// gap after it, up to the FAT at sector 2048).
    fn easyos_area_problems(&mut self, e: &Value) {
        // autorewritten
        let Some(areas) = e.get("boot_areas").filter(|a| !a.is_null()) else {
            // Where the dump couldn't read them, load/bootarea.rs says it.
            if e.get("boot_areas_error").is_none() {
                self.notes.push(
                    "EasyOS: the dump has neither the MBR's boot code nor Limine's stage 2 in \
                     the gap after it, so the restored disk boots by UEFI only"
                        .into(),
                );
            }
            return;
        };
        let gap = areas.get("gap").filter(|g| !g.is_null());
        if gap.is_some() {
            let disk = areas.get_str("disk").unwrap_or_default();
            let p1 = crate::tinyhat::P1_START;
            let was = areas.get_u64("first_partition_lba");
            let now = self
                .layout
                .disks
                .iter()
                .find(|d| d.name == disk)
                .and_then(|d| d.parts.iter().map(|p| p.start_lba).min());
            if was != Some(p1) || now != Some(p1) {
                let sector =
                    |lba: Option<u64>| lba.map_or_else(|| "?".to_string(), |n| n.to_string());
                self.problems.push(format!(
                    "EasyOS: the first partition of {disk} started at sector {} and would start \
                     at {}, not at {p1} as in EasyOS's image: the gap after the MBR, where \
                     Limine's stage 2 is, isn't written over a partition",
                    sector(was),
                    sector(now)
                ));
                return;
            }
        }
        let mbr = Self::easyos_area_problem(
            "the MBR's boot code",
            areas.get("mbr_code_b64"),
            areas.get("mbr_code_sha256"),
            None,
        );
        let stage2 = Self::easyos_area_problem(
            "the gap's Limine stage 2",
            areas.at(&["gap", "image_b64"]),
            areas.at(&["gap", "sha256"]),
            gap,
        );
        let found = [mbr, stage2].into_iter().flatten();
        self.problems
            .extend(found.map(|why| format!("EasyOS: {why}")));
    }

    /// Why one boot area, called WHAT, wouldn't be written: its bytes in
    /// base64, their SHA-256, and for the gap its record.  None for one the
    /// dump doesn't have.
    fn easyos_area_problem(
        what: &str,
        b64: Option<&Value>,
        sha256: Option<&Value>,
        gap: Option<&Value>,
    ) -> Option<String> {
        // autorewritten
        let Some(bytes) = crate::bytes::unbase64(b64?.as_str()?) else {
            return Some(format!("{what} in the dump isn't base64"));
        };
        if sha256.and_then(Value::as_str) != Some(crate::bytes::sha256_hex(&bytes).as_str()) {
            return Some(format!(
                "{what} in the dump isn't what its SHA-256 says: the dump was changed or cut \
                 short, and the bytes aren't written"
            ));
        }
        super::snapcore::area_fault(what, &bytes, gap)
    }

    /// The boot stage on EasyOS (docs/design/easyos.md).
    pub(crate) fn easyos_boot(&mut self, e: &Value) -> Vec<Cmd> {
        // autorewritten
        self.easyos_problems(e);
        let t = self.opts.target.clone();
        let mut out = vec![
            Cmd::note(format!(
                "refuses to start unless {t}/{} is there: the restored working directory",
                marker(&self.layout.v)
            )),
            self.atimes_cmd(&t, "if-missing"),
        ];
        let what = "EasyOS: the FAT and the working partition are restored as they were (Limine \
                    and limine.conf, the kernel, the initrd, the sfs files, releases, containers, \
                    files, the session with its overlay upper, .session/tempwork empty); no \
                    fstab, no initramfs, no loader install, no NVRAM entry, no chroot (there is \
                    no root to chroot into: / is easy.sfs under the session)";
        self.notes.push(what.into());
        out.push(Cmd::note(what));
        out.push(self.easyos_check(e));
        out.extend(self.easyos_boot_areas(e));
        // A running EasyOS's flags, as a clean shutdown leaves them: after
        // the boot areas (a failure here leaves a disk that boots), before
        // the log copy (which carries what it said).
        out.extend(self.easyos_flags(e));
        if let Some(at) = wkg_at(e) {
            let root = format!("{t}{at}");
            out.push(log_copy(&root, &format!("{root}/{LOG_IN_WKG}")).why(
                "this restore's log, on the restored working partition beside the working \
                 directory (EasyOS's /mnt/<dev>/bko-holt), outside the session",
            ));
        }
        out.extend(self.boot_tail(&t));
        out
    }

    /// The check of the restored tree (`check_script`), whose failure is
    /// said and stops nothing.
    fn easyos_check(&mut self, e: &Value) -> Cmd {
        // autorewritten
        let w = want(e);
        let unknown = |f: &WantFile| f.size.is_empty() || f.sha.is_empty();
        if w.files.len() < 3 || w.files.iter().chain(&w.esp).any(unknown) {
            self.notes.push(
                "EasyOS: the dump has no size or SHA-256 of some of the kernel, the initrd, the \
                 sfs and Limine's files, so those are checked for being there only"
                    .into(),
            );
        }
        Cmd::new(&["sh", "-c", &check_script(&self.opts.target, &w)])
            .why(
                "the restored working partition has the kernel, the initrd and the sfs the dump \
                 read (sizes and SHA-256s), the session's upper and an empty tempwork, and the \
                 FAT limine.conf and BOOTX64.EFI as they were",
            )
            .warns()
    }

    /// Limine's MBR code and the gap's stage 2 written back, byte for byte
    /// (`bko-holt boot-areas`); None where the dump has neither.
    fn easyos_boot_areas(&mut self, e: &Value) -> Option<Cmd> {
        // autorewritten
        let areas = e.get("boot_areas").filter(|a| !a.is_null())?;
        let disk = areas.get_str("disk").unwrap_or_default();
        let Some(target) = self.names.mapping.target_of(disk) else {
            self.problems.push(format!(
                "EasyOS: {disk}, the disk with EasyOS's partitions, isn't mapped to a target"
            ));
            return None;
        };
        let target = format!("/dev/{target}");
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let q = super::shell_quote;
        let script = format!(
            "{} boot-areas {} {} {}",
            q(&exe),
            q(&self.opts.layout),
            q(disk),
            q(&target)
        );
        Some(Cmd::new(&["sh", "-c", &script]).why(format!(
            "{disk} -> {target}: the MBR's boot code (its first 440 bytes: Limine's stage 1) and \
             the gap after it to the first partition (Limine's stage 2), byte for byte, each \
             checked against its SHA-256; the disk id and the table (bytes 440-511) stay the \
             partition stage's"
        )))
    }

    /// The boot stage's reset of the running flags (`flags_cmd`), for a
    /// dump of a running EasyOS; None for an offline dump, whose flags (a
    /// `.fsckme.flg` there is an unclean shutdown's, and EasyOS should check
    /// its file system) are restored as they are.
    fn easyos_flags(&mut self, e: &Value) -> Option<Cmd> {
        // autorewritten
        if !live(e) {
            return None;
        }
        let root = format!("{}{}", self.opts.target, wkg_at(e)?);
        let dir = wkg_dir(e)?;
        let shown = in_tree(&dir, "");
        let what = format!(
            "EasyOS: dumped running, so the restored working directory's running flags are reset \
             as a clean shutdown leaves them: {shown}.fsckme.flg removed (rc.sysinit's: else the \
             restored first boot is one after an improper shutdown, and e2fsck -p -f makes a \
             lost+found the source's ext4 hasn't), unless it asks for a check (REQUEST); \
             {shown}.XLOADED's true written false in place (xwin's: else the restored first X \
             start waits on its 30-second \"X exited uncleanly\" dialog); their times, the \
             working directory's and every other file kept as the backup has them"
        );
        self.notes.push(what.clone());
        Some(Cmd::new(&["sh", "-c", &flags_cmd(&root, &dir, &shown)]).why(what))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::load::{Parsed, Stage, commands, layout::Layout, parse_args, target::Mapping};

    /// A live dump, with all of it that load reads for this system (`Dump::new`
    /// adds the boot areas).  The working partition stands before the FAT,
    /// which the FAT's steps and problems still come before.
    const DUMP: &str = r#"{
      "format": "bko-holt", "schema": 1, "os": {"id": "easyos", "version_id": "7.5.3"},
      "storage": {
        "disks": [{
          "name": "vda", "size_bytes": 20971520, "logical_sector_size": 512,
          "table": {"type": "dos", "id": "0x122b88eb"},
          "partitions": [
            {"name": "vda1", "number": 1, "type": "0xef", "start_lba": 2048, "sectors": 32768,
             "start_bytes": 1048576, "size_bytes": 16777216,
             "content": {"type": "vfat", "uuid": "7F0F-41C8"}},
            {"name": "vda2", "number": 2, "type": "0x83", "start_lba": 34816, "sectors": 2048,
             "start_bytes": 17825792, "size_bytes": 1048576,
             "content": {"type": "ext4", "uuid": "0be90b8b-f199-4087-a35e-8c30e52b6bf4"}}]}],
        "mounts": [],
        "backup_sources": [
          {"path": "/mnt/vda2", "from": "/mnt/vda2"},
          {"path": "/run/easyos/esp", "mount": {"device": "/dev/vda1", "fstype": "vfat", "options": "ro"}}]},
      "boot": {"easyos": {
        "live": true, "wkg_dir": "easyos",
        "partitions": [
          {"role": "wkg", "device": "vda2", "fstype": "ext4", "at": "/mnt/vda2",
           "start_bytes": 17825792, "size_bytes": 1048576},
          {"role": "esp", "device": "vda1", "fstype": "vfat", "at": "/run/easyos/esp",
           "start_bytes": 1048576, "size_bytes": 16777216}],
        "wkg": {
          "root_lost_found": false,
          "kernel": {"path": "easyos/vmlinuz", "size_bytes": 1, "sha256": "aa"},
          "initrd": {"path": "easyos/initrd", "size_bytes": 2, "sha256": "bb"},
          "sfs": {"path": "easyos/sfs/easy.sfs", "size_bytes": 3, "sha256": "cc"}},
        "esp": {
          "limine_conf": {"size_bytes": 4, "sha256": "dd"},
          "bootx64": {"size_bytes": 5, "sha256": "ee"}},
        "session": {"whiteouts": 6}}}}"#;

    struct Dump(Value);

    impl Dump {
        fn new() -> Self {
            Self(parse(DUMP).unwrap())
                .set(
                    "boot.easyos.boot_areas",
                    r#"{"disk": "vda", "first_partition_lba": 2048, "gap": {"first_sector": 1}}"#,
                )
                .with_area("mbr_code_b64", "mbr_code_sha256", &[0x90; 440])
                .with_area("gap.image_b64", "gap.sha256", &[0x52; 3 * 512])
        }

        /// JSON at PATH ("boot.easyos.live"), whose parent is there.
        fn set(mut self, path: &str, json: &str) -> Self {
            let (parent, key) = path.rsplit_once('.').unwrap();
            let parent: Vec<&str> = parent.split('.').collect();
            let json = parse(json).unwrap();
            match self.0.at_mut(&parent).unwrap() {
                Value::Arr(a) => a[key.parse::<usize>().unwrap()] = json,
                object => object.put(key, json),
            }
            self
        }

        fn without(mut self, path: &str) -> Self {
            let (parent, key) = path.rsplit_once('.').unwrap();
            let parent: Vec<&str> = parent.split('.').collect();
            match self.0.at_mut(&parent).unwrap() {
                Value::Obj(o) => o.retain(|(k, _)| k != key),
                other => panic!("{path}: {other:?}"),
            }
            self
        }

        /// BYTES as the boot area at TEXT, with its right sum at SUM (both
        /// under `boot_areas`).
        fn with_area(self, text: &str, sum: &str, bytes: &[u8]) -> Self {
            let at = |k: &str| format!("boot.easyos.boot_areas.{k}");
            self.set(&at(text), &format!("{:?}", crate::bytes::base64(bytes)))
                .set(&at(sum), &format!("{:?}", crate::bytes::sha256_hex(bytes)))
        }

        fn easyos(&self) -> &Value {
            of(&self.0).unwrap()
        }

        /// load's plan of it onto vdb, with load's options ARGS.
        fn plan(&self, args: &[&str]) -> commands::Built {
            // autorewritten
            let args: Vec<String> = ["/run/x/l.json"]
                .iter()
                .chain(args)
                .map(ToString::to_string)
                .collect();
            let Ok(Parsed::Run(options)) = parse_args(&args) else {
                panic!("{args:?}");
            };
            let mapping = Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            };
            let layout = Layout::from_json(self.0.clone()).unwrap();
            commands::build(&layout, &options, &mapping)
        }

        #[track_caller]
        fn has_problems(&self, args: &[&str], want: &[&str]) {
            each_begins(&self.plan(args).problems, want);
        }
    }

    /// Whether GOT are as many as WANT, each beginning as WANT's.
    #[track_caller]
    fn each_begins(got: &[String], want: &[&str]) {
        let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.starts_with(w));
        assert!(same, "got {got:#?}\nwant {want:#?}");
    }

    /// The argvs of the steps of STAGE whose first word is one of PROGRAMS.
    fn steps(b: &commands::Built, stage: Stage, programs: &[&str]) -> Vec<Vec<String>> {
        b.stage(stage)
            .iter()
            .map(|c| c.argv.clone())
            .filter(|argv| argv.first().is_some_and(|p| programs.contains(&p.as_str())))
            .collect()
    }

    #[test]
    fn only_an_object_is_easyos() {
        for other in ["null", "[]", "true", r#""easyos""#] {
            let v = parse(&format!(r#"{{"boot": {{"easyos": {other}}}}}"#)).unwrap();
            assert_eq!(of(&v), None, "{other}");
        }
        assert_eq!(of(&parse("{}").unwrap()), None);
        assert!(of(&parse(r#"{"boot": {"easyos": {}}}"#).unwrap()).is_some());
    }

    /// The working partition's place and directory go into paths and globs:
    /// only names that need no quoting and stay where they are put.
    #[test]
    fn places_load_can_put_in_a_path() {
        // autorewritten
        for (at, good) in [
            ("/mnt/nvme0n1p2", true),
            ("/mnt/a-b_C", true),
            ("/mnt/", false),
            ("/mnt/a.b", false),
            ("/mnt/a/b", false),
            ("/mnt/..", false),
            ("/etc/../x", false),
            ("mnt/vda2", false),
            ("", false),
        ] {
            let d = Dump::new().set("boot.easyos.partitions.0.at", &format!("{at:?}"));
            assert_eq!(wkg_at(d.easyos()).as_deref(), good.then_some(at), "{at}");
        }
        for (dir, good) in [
            ("easyos", true),
            ("a/b.c", true),
            ("easyos/", true),
            ("", true),
            ("/easyos", false),
            ("../x", false),
            ("a/./b", false),
            ("a b", false),
            ("a*", false),
        ] {
            let d = Dump::new().set("boot.easyos.wkg_dir", &format!("{dir:?}"));
            assert_eq!(wkg_dir(d.easyos()).as_deref(), good.then_some(dir), "{dir}");
        }
        let d = Dump::new().set("boot.easyos.wkg_dir", "7");
        assert_eq!(wkg_dir(d.easyos()), None);
    }

    /// The first partition of a role is the one, even if its place is bad.
    #[test]
    fn the_first_partition_of_a_role() {
        let e = parse(r#"{"partitions": [{"at": "/mnt/a"}, {"role": "wkg", "at": "/x"}, {"role": "wkg", "at": "/mnt/b"}]}"#).unwrap();
        assert_eq!(part(&e, "wkg"), e.at(&["partitions", "1"]));
        assert_eq!(part(&e, "esp"), None);
        assert_eq!(wkg_at(&e), None);
        assert_eq!(part(&parse("{}").unwrap(), "wkg"), None);
    }

    #[test]
    fn marker_names_the_initrd() {
        // autorewritten
        let is = |d: &Dump, path: &str| {
            assert_eq!(marker(&d.0), path);
            assert_eq!(crate::other::restored_marker(&d.0), path);
            assert!(
                std::ptr::eq(marker(&d.0), marker(&d.0)),
                "{path}: made again"
            );
        };
        is(&Dump::new(), "mnt/vda2/easyos/initrd");
        is(
            &Dump::new().set("boot.easyos.wkg_dir", r#""""#),
            "mnt/vda2/initrd",
        );
        // What load can't put in a path is left out, each by itself.
        let bad_dir = Dump::new().set("boot.easyos.wkg_dir", r#""../x""#);
        is(&bad_dir, "mnt/vda2/initrd");
        let bad_at = Dump::new().set("boot.easyos.partitions.0.at", r#""/etc/../x""#);
        is(&bad_at, "mnt/easyos/initrd");
        assert_eq!(marker(&parse("{}").unwrap()), "mnt/initrd");
    }

    #[test]
    fn want_is_what_the_dump_read() {
        // autorewritten
        let file = |path: &str, size: &str, sha: &str| WantFile {
            path: path.into(),
            size: size.into(),
            sha: sha.into(),
        };
        let all = Want {
            wkg_at: "/mnt/vda2".into(),
            dir: "easyos".into(),
            files: vec![
                file("easyos/vmlinuz", "1", "aa"),
                file("easyos/initrd", "2", "bb"),
                file("easyos/sfs/easy.sfs", "3", "cc"),
            ],
            esp: vec![
                file("limine.conf", "4", "dd"),
                file("EFI/BOOT/BOOTX64.EFI", "5", "ee"),
            ],
            whiteouts: "6".into(),
        };
        assert_eq!(want(Dump::new().easyos()), all);
        assert_eq!(want(&parse("{}").unwrap()), Want::default());
        // A file with no path that is safe in the check isn't checked.
        for path in ["null", r#""""#, r#""../vmlinuz""#, r#""a b""#] {
            let d = Dump::new().set("boot.easyos.wkg.kernel.path", path);
            assert_eq!(want(d.easyos()).files, all.files[1..], "{path}");
        }
        // One the dump has no size or sum of (or none it can be) is, for
        // being there.
        let d = Dump::new()
            .set("boot.easyos.wkg.kernel", r#"{"path": "/vmlinuz"}"#)
            .set("boot.easyos.wkg.initrd", "null")
            .set("boot.easyos.wkg.sfs.size_bytes", r#""3""#)
            .set("boot.easyos.esp.limine_conf", "{}")
            .set("boot.easyos.esp.bootx64", "null")
            .set("boot.easyos.session.whiteouts", "-1");
        let w = want(d.easyos());
        assert_eq!(
            w.files,
            [
                file("/vmlinuz", "", ""),
                file("easyos/sfs/easy.sfs", "", "cc")
            ]
        );
        assert_eq!(w.esp, [file("limine.conf", "", "")]);
        assert_eq!(w.whiteouts, "");
    }

    /// `flags_cmd` keeps the times where `flags_refs` says, which the format
    /// and restore stages clear: the script makes the third name itself.
    #[test]
    fn flags_cmd_saves_in_flags_refs() {
        let [dt, xt, xn] = flags_refs();
        assert_eq!(xn, format!("{xt}.new"));
        assert_eq!(
            flags_cmd("/t/mnt/vda2", "easyos", "easyos/"),
            flags_script("/t/mnt/vda2", "easyos", "easyos/", &dt, &xt)
        );
    }

    /// The two partitions mounted at the backup's tree, the FAT at its own
    /// place there whatever the dump says of it.
    #[test]
    fn plan_mounts_both_partitions() {
        // autorewritten
        let mount = |fstype: &str, options: &str, node: &str, at: &str| -> Vec<String> {
            let dir = format!("/mnt/bko-target{at}");
            ["mount", "-t", fstype, "-o", options, node, &dir]
                .map(str::to_string)
                .to_vec()
        };
        let d = Dump::new().set("boot.easyos.partitions.1.at", r#""/else""#);
        let wkg = mount("ext4", "defaults", "/dev/vdb2", "/mnt/vda2");
        assert_eq!(
            steps(&d.plan(&[]), Stage::Mount, &["mount"]),
            [
                wkg.clone(),
                mount("vfat", "defaults", "/dev/vdb1", "/run/easyos/esp")
            ]
        );
        // The FAT read through a mount of the source's: with the owners and
        // modes that one showed, each option once, as it first came.
        let d = Dump::new()
            .set("storage.backup_sources.1", r#"{"path": "/run/easyos/esp", "from": "/media/fat"}"#)
            .set("storage.mounts", r#"[
              {"target": "/else", "options": "uid=9"},
              {"target": "/media/fat", "options": "rw,uid=0,gid=5,uid=0,fmask=0022", "super_options": "rw,gid=5,uid=7,dmask=0,umask=1,codepage=437"},
              {"target": "/media/fat", "options": "uid=8"}]"#);
        let owned = "uid=0,gid=5,fmask=0022,uid=7,dmask=0,umask=1";
        assert_eq!(
            steps(&d.plan(&[]), Stage::Mount, &["mount"]),
            [wkg, mount("vfat", owned, "/dev/vdb1", "/run/easyos/esp")]
        );
    }

    /// A partition that can't be mounted is said, once: what the dump
    /// doesn't say before what isn't restored, the FAT first.
    #[test]
    fn plan_says_what_it_cant_mount() {
        // autorewritten
        let unsaid = |what: &str| {
            format!("EasyOS: the dump doesn't say which device, filesystem or place {what} is")
        };
        let mount_problems = |d: &Dump| {
            let mut problems = d.plan(&[]).problems;
            problems.retain(|p| p.contains("doesn't say which") || p.contains("isn't restored"));
            problems
        };
        for (key, json) in [("device", "null"), ("fstype", "null"), ("fstype", r#""""#)] {
            let d = Dump::new()
                .set(&format!("boot.easyos.partitions.0.{key}"), json)
                .set(&format!("boot.easyos.partitions.1.{key}"), json);
            let both = [unsaid("the FAT"), unsaid("the working partition")];
            assert_eq!(mount_problems(&d), both, "{key} {json}");
        }
        let d = Dump::new()
            .set("boot.easyos.partitions.0.at", r#""/x""#)
            .set("boot.easyos.partitions.0.device", r#""vdz2""#)
            .set("boot.easyos.partitions.1.device", r#""vdz1""#);
        assert_eq!(
            mount_problems(&d),
            [
                "EasyOS: the FAT is vdz1, which isn't restored".to_string(),
                unsaid("the working partition")
            ]
        );
    }

    /// mke2fs's lost+found goes only where the dump says the source had
    /// none, and only after this load's own mke2fs.
    #[test]
    fn plan_removes_lost_found_after_its_own_mke2fs() {
        // autorewritten
        let scripts = |d: &Dump, stage: Stage| steps(&d.plan(&[]), stage, &["sh"]);
        let sh = |script: String| vec!["sh".to_string(), "-c".into(), script];
        let mark = lost_found_mark();
        let set_mark = format!("mkdir -p {RUN_DIR} && printf '%s\\n' /dev/vdb2 > {mark}");
        let removal = lost_found_cmd("/mnt/bko-target/mnt/vda2", &mark);
        let d = Dump::new();
        assert_eq!(scripts(&d, Stage::Format), [sh(set_mark)]);
        assert_eq!(scripts(&d, Stage::Mount), [sh(removal.clone())]);
        for kept in ["true", "null", r#""false""#] {
            let d = Dump::new().set("boot.easyos.wkg.root_lost_found", kept);
            assert!(scripts(&d, Stage::Format).is_empty(), "{kept}");
            assert!(scripts(&d, Stage::Mount).is_empty(), "{kept}");
        }
        // Another file system made there: no mark, so the removal does
        // nothing.
        let d = Dump::new().set(
            "storage.disks.0.partitions.1.content",
            r#"{"type": "vfat", "uuid": "0123-4567"}"#,
        );
        assert!(scripts(&d, Stage::Format).is_empty());
        assert_eq!(scripts(&d, Stage::Mount), [sh(removal)]);
    }

    /// For a live dump the times an earlier load saved are removed in the
    /// format stage and, with a new restore, in the restore stage.
    #[test]
    fn plan_clears_the_saved_times() {
        // autorewritten
        let clear = ["rm".to_string(), "-f".into()]
            .into_iter()
            .chain(flags_refs())
            .collect::<Vec<_>>();
        for (live, times) in [("true", 1), ("false", 0), ("null", 0), (r#""true""#, 0)] {
            let b = Dump::new()
                .set("boot.easyos.live", live)
                .plan(&["--repo", "/run/x/repo"]);
            for stage in [Stage::Format, Stage::Restore] {
                let n = steps(&b, stage, &["rm"])
                    .iter()
                    .filter(|argv| **argv == clear)
                    .count();
                assert_eq!(n, times, "{live} {stage:?}");
            }
        }
    }

    #[test]
    fn plan_restores_tempwork_empty() {
        // autorewritten
        let globs = |d: &Dump| -> Vec<String> {
            d.plan(&["--repo", "/run/x/repo"])
                .stage(Stage::Restore)
                .iter()
                .filter_map(|c| c.stdin.as_deref())
                .flat_map(str::lines)
                .filter(|l| l.contains("tempwork"))
                .map(str::to_string)
                .collect()
        };
        let set_dir = |json: &str| Dump::new().set("boot.easyos.wkg_dir", json);
        assert_eq!(
            globs(&Dump::new()),
            ["!/mnt/vda2/easyos/.session/tempwork/**"]
        );
        assert_eq!(
            globs(&set_dir(r#""""#)),
            ["!/mnt/vda2/.session/tempwork/**"]
        );
        assert!(globs(&set_dir(r#""../x""#)).is_empty());
        let no_place = Dump::new().set("boot.easyos.partitions.0.at", "null");
        assert!(globs(&no_place).is_empty());
    }

    /// Each problem of the plan, in its order.
    #[test]
    fn plan_problems() {
        // autorewritten
        Dump::new().has_problems(&[], &[]);
        Dump::new()
            .set("boot.easyos.refusals", r#"["one", 2, "three"]"#)
            .set("boot.easyos.partitions.1.size_bytes", "7")
            .set("boot.easyos.partitions.1.start_bytes", "2097152")
            .set("boot.easyos.partitions.0.size_bytes", "7") // it may change
            .set("boot.easyos.partitions.0.start_bytes", "9")
            .set("boot.easyos.partitions.0.fstype", r#""xfs""#)
            .set("boot.easyos.wkg_dir", r#""../x""#)
            .has_problems(
                &["--new-uuids"],
                &[
                    "--new-uuids isn't built yet: ", // for every system
                    "the dump refused this system: one",
                    "the dump refused this system: three",
                    "EasyOS with --new-uuids isn't restored: ",
                    "EasyOS: the FAT (vda1) would be 16777216 bytes instead of the image's 7: only the working partition may change size (--fit-largest or --fit)",
                    "EasyOS: the FAT (vda1) would start at byte 1048576 instead of the image's 2097152",
                    "EasyOS: the working partition (vda2) would start at byte 17825792 instead of the image's 9",
                    "EasyOS: the working partition is xfs, not ext4",
                    r#"EasyOS: the dump's working partition's place "/mnt/vda2" or directory "../x" isn't one load puts in a path"#,
                ],
            );
        // Numbers the dump doesn't have aren't compared.
        Dump::new()
            .without("boot.easyos.partitions.0.start_bytes")
            .without("boot.easyos.partitions.1.start_bytes")
            .without("boot.easyos.partitions.1.size_bytes")
            .has_problems(&[], &[]);
        Dump::new()
            .set("boot.easyos.partitions", "[]")
            .without("boot.easyos.wkg_dir")
            .has_problems(
                &[],
                &[
                    "EasyOS: the dump has no the FAT",
                    "EasyOS: the dump has no the working partition",
                    r#"EasyOS: the dump's working partition's place "" or directory "" isn't one load puts in a path"#,
                ],
            );
        Dump::new()
            .without("boot.easyos.partitions.0.fstype")
            .has_problems(
                &[],
                &[
                    "EasyOS: the dump doesn't say which device, filesystem or place the working partition is",
                    "EasyOS: the working partition is , not ext4",
                ],
            );
        // A device the layout hasn't: no size there, and no start to compare.
        let b = Dump::new()
            .set("boot.easyos.partitions.1.device", r#""vdz1""#)
            .plan(&[]);
        let unknown: Vec<String> = b
            .problems
            .into_iter()
            .filter(|p| p.contains("(vdz1)"))
            .collect();
        each_begins(
            &unknown,
            &[
                "EasyOS: the FAT (vdz1) would be of no size the layout says bytes instead of the image's 16777216: ",
            ],
        );
    }

    /// The boot areas `bko-holt boot-areas` wouldn't write are the plan's
    /// problems: each area's first fault, the MBR's before the gap's.
    #[test]
    fn plan_problems_of_the_boot_areas() {
        // autorewritten
        let (code, code_sum) = ("mbr_code_b64", "mbr_code_sha256");
        let (gap, gap_sum) = ("gap.image_b64", "gap.sha256");
        let code_problem = |why: &str| format!("EasyOS: the MBR's boot code in the dump {why}");
        let gap_problem = |why: &str| format!("EasyOS: the gap's Limine stage 2 in the dump {why}");
        let set =
            |d: Dump, key: &str, json: &str| d.set(&format!("boot.easyos.boot_areas.{key}"), json);
        let not_base64 = "isn't base64";
        let bad_sum = "isn't what its SHA-256 says: the dump was changed or cut short, and the bytes aren't written";

        let d = set(set(Dump::new(), code, r#""%""#), gap, r#""%""#);
        d.has_problems(&[], &[&code_problem(not_base64), &gap_problem(not_base64)]);
        let d = set(set(Dump::new(), code_sum, "null"), gap_sum, r#""00""#);
        d.has_problems(&[], &[&code_problem(bad_sum), &gap_problem(bad_sum)]);
        Dump::new()
            .with_area(code, code_sum, &[0; 441])
            .with_area(gap, gap_sum, &[0; 513])
            .has_problems(
                &[],
                &[
                    &code_problem("is over 440 bytes"),
                    &gap_problem("doesn't start at sector 1 in whole sectors"),
                ],
            );
        // The gap ends where the first partition starts, at the latest.
        Dump::new()
            .with_area(gap, gap_sum, &vec![0; 2047 * 512])
            .has_problems(&[], &[]);
        Dump::new()
            .with_area(gap, gap_sum, &vec![0; 2048 * 512])
            .has_problems(&[], &["EasyOS: the gap's Limine stage 2 (1048576 bytes from sector 1) would reach the first partition at sector 2048"]);
        // One the dump hasn't is no problem.
        let d = set(set(Dump::new(), code, "null"), "gap", "null");
        d.has_problems(&[], &[]);
    }

    /// No gap is written where the first partition isn't, or wasn't, at
    /// sector 2048: that alone is said of the boot areas.
    #[test]
    fn plan_writes_the_gap_only_before_sector_2048() {
        // autorewritten
        let moved = |was: &str, start: &str| {
            format!(
                "EasyOS: the first partition of vda started at sector {was} and would start at {start}, not at 2048 as in EasyOS's image: "
            )
        };
        let bad_code = || Dump::new().set("boot.easyos.boot_areas.mbr_code_b64", r#""%""#);
        let lba = "boot.easyos.boot_areas.first_partition_lba";
        bad_code()
            .set(lba, "63")
            .has_problems(&[], &[&moved("63", "2048")]);
        bad_code()
            .without(lba)
            .has_problems(&[], &[&moved("?", "2048")]);
        bad_code()
            .set("storage.disks.0.partitions.0.start_lba", "4096")
            .has_problems(&[], &[&moved("2048", "4096")]);
        // With no gap in the dump nothing is written there.
        bad_code()
            .set(lba, "63")
            .set("boot.easyos.boot_areas.gap", "null")
            .has_problems(
                &[],
                &["EasyOS: the MBR's boot code in the dump isn't base64"],
            );
        // A disk the layout hasn't: its first partition isn't known, and
        // nothing says which target its code is for.
        Dump::new()
            .set("boot.easyos.boot_areas.disk", r#""vdz""#)
            .has_problems(
                &[],
                &[
                    "EasyOS: the first partition of vdz started at sector 2048 and would start at ?, not at 2048",
                    "EasyOS: vdz, the disk with EasyOS's partitions, isn't mapped to a target",
                ],
            );
    }

    const NOTE_DETACH: &str = "EasyOS: boot the restored disk with the source's disk detached";
    const NOTE_GROWS: &str = "EasyOS: its initrd grows the working partition";
    const NOTE_AS_IT_WAS: &str =
        "EasyOS: the FAT and the working partition are restored as they were";
    const NOTE_UNCHECKED: &str = "EasyOS: the dump has no size or SHA-256 of some";
    const NOTE_FLAGS: &str = "EasyOS: dumped running, so the restored working directory's running flags are reset as a clean shutdown leaves them: ";

    #[test]
    fn plan_notes() {
        // autorewritten
        // EasyOS's own (load/landing.rs has one on the FAT here).
        let notes = |d: &Dump, args: &[&str]| -> Vec<String> {
            let notes = d.plan(args).notes.into_iter();
            notes.filter(|n| n.starts_with("EasyOS: ")).collect()
        };
        let has_notes = |d: &Dump, args: &[&str], want: &[&str]| each_begins(&notes(d, args), want);
        let always = [NOTE_DETACH, NOTE_GROWS, NOTE_AS_IT_WAS, NOTE_FLAGS];
        has_notes(&Dump::new(), &[], &always);
        for args in [
            &["--no-nvram"][..],
            &["--removable"],
            &["--no-nvram", "--removable"],
        ] {
            let nvram = "EasyOS: --no-nvram and --removable change nothing: load makes no UEFI entry (the source needs none: the FAT's EFI/BOOT/BOOTX64.EFI ";
            has_notes(&Dump::new(), args, &[&[nvram], &always[..]].concat());
        }
        // No boot areas: the dump had none, or says itself why.
        let none = Dump::new().set("boot.easyos.boot_areas", "null");
        let uefi_only = "EasyOS: the dump has neither the MBR's boot code nor Limine's stage 2 in the gap after it";
        has_notes(&none, &[], &[&[uefi_only], &always[..]].concat());
        let unread = none.set("boot.easyos.boot_areas_error", "null");
        has_notes(&unread, &[], &always);
        // A file of the working partition not checked, or one of either
        // without its size or its sum.  (The FAT's: only if it's there.)
        let unchecked = [
            NOTE_DETACH,
            NOTE_GROWS,
            NOTE_AS_IT_WAS,
            NOTE_UNCHECKED,
            NOTE_FLAGS,
        ];
        for path in ["wkg.sfs", "wkg.initrd.size_bytes", "esp.bootx64.sha256"] {
            let d = Dump::new().without(&format!("boot.easyos.{path}"));
            has_notes(&d, &[], &unchecked);
        }
        has_notes(
            &Dump::new().without("boot.easyos.esp.bootx64"),
            &[],
            &always,
        );
        // The flags' names as the user finds them.
        let flags_note = |dir: &str| {
            let d = Dump::new().set("boot.easyos.wkg_dir", dir);
            notes(&d, &[]).pop().unwrap()
        };
        let note = flags_note(r#""easyos""#);
        assert!(
            note.contains(": easyos/.fsckme.flg removed")
                && note.contains("; easyos/.XLOADED's true written false"),
            "{note}"
        );
        let note = flags_note(r#""""#);
        assert!(
            note.contains(": .fsckme.flg removed")
                && note.contains("; .XLOADED's true written false"),
            "{note}"
        );
    }

    /// The boot stage: the check, the boot areas, the flags (a failure there
    /// leaves a disk that boots), and the log, which has what they said.
    #[test]
    fn plan_boot_stage() {
        // autorewritten
        const WKG: &str = "/mnt/bko-target/mnt/vda2";
        let exe = std::env::current_exe().unwrap();
        let exe = exe.to_str().unwrap();
        let runs = |d: &Dump| steps(&d.plan(&[]), Stage::Boot, &["sh", exe]);
        let sh = |script: String| vec!["sh".to_string(), "-c".into(), script];
        let check = |d: &Dump| sh(check_script("/mnt/bko-target", &want(d.easyos())));
        let areas = sh(format!(
            "{} boot-areas /run/x/l.json vda /dev/vdb",
            super::super::shell_quote(exe)
        ));
        let flags = sh(flags_cmd(WKG, "easyos", "easyos/"));
        let log = [exe, "log-copy", WKG, &format!("{WKG}/{LOG_IN_WKG}")]
            .map(str::to_string)
            .to_vec();

        let d = Dump::new();
        let all = [check(&d), areas.clone(), flags.clone(), log.clone()];
        assert_eq!(runs(&d), all);
        let b = d.plan(&[]);
        let boot = b.stage(Stage::Boot);
        let whys: Vec<String> = boot.iter().filter_map(|c| c.why.clone()).collect();
        each_begins(
            &whys,
            &[
                "refuses to start unless /mnt/bko-target/mnt/vda2/easyos/initrd is there: ",
                "the key steps are done: ", // load/commands.rs's
                "the restored atimes ",
                NOTE_AS_IT_WAS,
                "the restored working partition has the kernel, ",
                "vda -> /dev/vdb: the MBR's boot code ",
                NOTE_FLAGS,
                "this restore's log, ",
                "the atimes this stage's reads changed, put back",
            ],
        );
        // What the plan's notes say, the steps do.
        for note in [NOTE_AS_IT_WAS, NOTE_FLAGS] {
            let said = b.notes.iter().find(|n| n.starts_with(note));
            assert!(said.is_some() && whys.iter().any(|w| Some(w) == said));
        }
        let warns: Vec<&Vec<String>> = boot.iter().filter(|c| c.warns).map(|c| &c.argv).collect();
        assert_eq!(warns, [&check(&d)]);

        // An offline dump's flags are restored as they are.
        let d = Dump::new().set("boot.easyos.live", "false");
        assert_eq!(runs(&d), [check(&d), areas.clone(), log.clone()]);
        assert!(!d.plan(&[]).notes.iter().any(|n| n.contains("flags")));
        let d = Dump::new().without("boot.easyos.boot_areas");
        assert_eq!(runs(&d), [check(&d), flags, log.clone()]);
        // No directory load can name: the log needs only the partition.
        let d = Dump::new().set("boot.easyos.wkg_dir", r#""../x""#);
        assert_eq!(runs(&d), [check(&d), areas.clone(), log]);
        let d = Dump::new().set("boot.easyos.partitions.0.at", r#""/x""#);
        assert_eq!(runs(&d), [check(&d), areas]);
    }

    /// The scripts, run on trees.
    #[cfg(target_os = "linux")]
    mod scripts {
        use super::super::*;
        use crate::testutil::Tree;
        use std::fs::{File, FileTimes, Permissions, read, set_permissions};
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        use std::path::Path;
        use std::process::Command;
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        struct Ran {
            ok: bool,
            out: String,
            err: String,
        }

        impl Ran {
            /// Passed, with OUT and ERR in what it printed; where one is
            /// empty, nothing printed there.
            #[track_caller]
            fn says(&self, out: &str, err: &str) {
                // autorewritten
                let has = |text: &str, want: &str| {
                    text.contains(want) && (want.is_empty() == text.is_empty())
                };
                assert!(
                    self.ok && has(&self.out, out) && has(&self.err, err),
                    "ok {}\nstdout: {}\nstderr: {}",
                    self.ok,
                    self.out,
                    self.err
                );
            }
        }

        fn output(command: &mut Command) -> Ran {
            let o = command.output().unwrap();
            Ran {
                ok: o.status.success(),
                out: String::from_utf8_lossy(&o.stdout).into_owned(),
                err: String::from_utf8_lossy(&o.stderr).into_owned(),
            }
        }

        fn run(script: &str) -> Ran {
            output(Command::new("sh").args(["-c", script]))
        }

        fn text(p: &Path) -> &str {
            p.to_str().unwrap()
        }

        fn chmod(p: &Path, mode: u32) {
            set_permissions(p, Permissions::from_mode(mode)).unwrap();
        }

        /// A tree whose path has to be quoted.
        fn tree(tag: &str) -> Tree {
            Tree::new(&format!("{tag} it's"))
        }

        /// The check passes on the tree the dump read, and names each thing
        /// that isn't as it was; a link is never what it leads to.
        #[test]
        fn check_names_each_mismatch() {
            // autorewritten
            const SFS: &str = "easyos/sfs/easyos/devuan/excalibur/easy_7.5.3_amd64.sfs";
            const P: &str = "/mnt/nvme0n1p2";
            const ESP: &str = "/run/easyos/esp";
            let sha = |bytes: &str| crate::bytes::sha256_hex(bytes.as_bytes());
            let file = |path: &str, bytes: &str| WantFile {
                path: path.into(),
                size: bytes.len().to_string(),
                sha: sha(bytes),
            };
            let mut w = Want {
                wkg_at: P.into(),
                dir: "easyos".into(),
                files: vec![
                    file("easyos/vmlinuz", "k"),
                    file("easyos/initrd", "i"),
                    file(SFS, "hsqs easy"),
                ],
                esp: vec![
                    file("limine.conf", "timeout: 0\n"),
                    file("EFI/BOOT/BOOTX64.EFI", "MZ"),
                ],
                whiteouts: "4".into(),
            };
            let t = tree("easyos-check");
            t.file(&format!("{P}/easyos/vmlinuz"), "k")
                .file(&format!("{P}/easyos/initrd"), "i")
                .file(&format!("{P}/{SFS}"), "hsqs easy")
                .file(&format!("{P}/easyos/.session/session1/etc/hostname"), "e\n")
                .dir(&format!("{P}/easyos/.session/tempwork"))
                .file(&format!("{ESP}/limine.conf"), "timeout: 0\n")
                .file(&format!("{ESP}/EFI/BOOT/BOOTX64.EFI"), "MZ");
            let check = |w: &Want| run(&check_script(text(t.root()), w));
            let fails = |w: &Want, lines: &[&str]| {
                let r = check(w);
                let n = lines.len();
                let mut err: Vec<String> = lines.iter().map(|l| format!("easyos: {l}\n")).collect();
                err.push(format!(
                    "easyos: {n} mismatches in the restored working partition and FAT\n"
                ));
                assert_eq!((r.ok, r.err), (false, err.concat()));
            };
            check(&w).says("easyos: the working partition has the kernel, the initrd and the sfs as the dump read them, .session/session1/ (0 whiteouts; the dump counted 4) and an empty .session/tempwork/; the FAT has 2 files as the dump read them\n", "");
            w.whiteouts.clear();
            check(&w).says("(0 whiteouts; the dump counted ?)", "");

            t.file(&format!("{P}/{SFS}"), "hsqs easY")
                .file(&format!("{P}/easyos/.session/tempwork/work/x"), "")
                .file(&format!("{ESP}/limine.conf"), "timeout: 55\n");
            std::fs::remove_file(t.p(&format!("{P}/easyos/initrd"))).unwrap();
            let sum = |bytes: &str, was: &str| {
                format!("'s SHA-256 is {}, not the dump's {}", sha(bytes), sha(was))
            };
            let sfs_sum = sum("hsqs easY", "hsqs easy");
            let conf_sum = sum("timeout: 55\n", "timeout: 0\n");
            fails(
                &w,
                &[
                    "the working partition: no easyos/initrd",
                    &format!("the working partition: {SFS}{sfs_sum}"),
                    "the FAT: limine.conf is 12 bytes, not the dump's 11",
                    &format!("the FAT: limine.conf{conf_sum}"),
                    ".session/tempwork/ isn't empty (overlayfs wants it empty at mount)",
                ],
            );

            // With no size or sum in the dump: only that it's there, a file
            // and no link.
            for f in w.files.iter_mut().chain(&mut w.esp) {
                f.size.clear();
                f.sha.clear();
            }
            t.symlink(&format!("{P}/easyos/initrd"), "vmlinuz")
                .dir(&format!("{P}/empty"));
            let session = t.p(&format!("{P}/easyos/.session"));
            std::fs::remove_dir_all(&session).unwrap();
            t.symlink(&format!("{P}/easyos/.session/tempwork"), "../../empty");
            fails(
                &w,
                &[
                    "the working partition: no easyos/initrd",
                    "the working directory has no .session/session1/",
                    "the working directory has no .session/tempwork/",
                ],
            );
        }

        /// P's atime and mtime (to the ns), and its inode.
        fn times(p: &Path) -> (SystemTime, SystemTime, u64) {
            let m = p.symlink_metadata().unwrap();
            (m.accessed().unwrap(), m.modified().unwrap(), m.ino())
        }

        fn touch(p: &Path, atime: SystemTime, mtime: SystemTime) {
            let times = FileTimes::new().set_accessed(atime).set_modified(mtime);
            File::open(p).unwrap().set_times(times).unwrap();
        }

        fn at(secs: u64) -> SystemTime {
            UNIX_EPOCH + Duration::new(secs, 123_456_789)
        }

        /// Sets the file P's atime and mtime to SECS.123456789: times that
        /// the script's own reads of it move, which it must undo (nothing
        /// else reads the files' bytes).
        fn set_times(p: &Path, secs: u64) {
            touch(p, at(secs), at(secs));
        }

        /// Sets the directory P's mtime to SECS.123456789 and its atime to a
        /// day from now: times a read of P never moves under relatime (the
        /// kernel moves an atime at a read only when it is no later than the
        /// mtime or the ctime, or a day old), so the tests see only what the
        /// script does to them.  `set_times`' atime, the mtime's and older
        /// than the ctime it leaves, moves at any `readdir`, the script's or
        /// another process's: gate:holt's RAM sampler (`du -sk` every 0.2 s
        /// over the tests' TMPDIR, holt-test.sh) moved the working
        /// directory's between the script and the check
        /// (t2h-20261214T1604-b6ac on cinqcent).
        fn set_dir_times(p: &Path, secs: u64) {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            touch(p, at(now.as_secs() + 86_400), at(secs));
            let (atime, mtime, _) = times(p);
            assert!(atime > mtime, "{}", p.display());
        }

        /// FROM's times saved as TO's, as the script's `touch -r` does.
        fn save(from: &Path, to: &Path) {
            let (atime, mtime, _) = times(from);
            File::create(to).unwrap();
            touch(to, atime, mtime);
        }

        /// The flags script run for the working directory DIR under ROOT (a
        /// tree path), with the test's own saves in /run.
        fn reset(t: &Tree, root: &str, dir: &str) -> Ran {
            // autorewritten
            let shown = if dir.is_empty() {
                String::new()
            } else {
                format!("{dir}/")
            };
            run(&flags_script(
                text(&t.p(root)),
                dir,
                &shown,
                text(&t.p("/run/dt")),
                text(&t.p("/run/xt")),
            ))
        }

        #[track_caller]
        fn no_saves(t: &Tree) {
            for p in ["/run/dt", "/run/xt", "/run/xt.new"] {
                assert!(!t.p(p).exists(), "{p} left");
            }
        }

        /// A running EasyOS's snapshot: rc.sysinit's .fsckme.flg removed,
        /// xwin's .XLOADED true written false in place (the same inode and
        /// mode, its times kept), the working directory's times kept; a
        /// second run (a resume) changes and prints nothing.
        #[test]
        fn flags_reset_as_a_clean_shutdown() {
            // autorewritten
            let t = tree("easyos-flags");
            t.file("/wkg/easyos/.fsckme.flg", "vda2,ext4,")
                .file("/wkg/easyos/.XLOADED", "true")
                .file("/wkg/easyos/vmlinuz", "k");
            let dir = t.p("/wkg/easyos");
            let xloaded = t.p("/wkg/easyos/.XLOADED");
            chmod(&xloaded, 0o640);
            set_times(&xloaded, 1_797_083_567);
            set_dir_times(&dir, 1_797_083_529);
            let before = (times(&xloaded), times(&dir));

            let r = reset(&t, "/wkg", "easyos");
            r.says(
                "easyos: running flag easyos/.fsckme.flg removed, as rc.shutdown removes it",
                "",
            );
            r.says(
                "easyos: running flag easyos/.XLOADED true written false",
                "",
            );
            // The times before each change, said (for a stop a reboot
            // follows).
            for f in ["easyos", "easyos/.fsckme.flg", "easyos/.XLOADED"] {
                let path = t.p("/wkg").join(f);
                let said = format!(
                    "easyos: running flags: before the reset, {} had atime ",
                    path.display()
                );
                r.says(&said, "");
            }
            assert_eq!((times(&xloaded), times(&dir)), before);
            assert!(!dir.join(".fsckme.flg").exists());
            assert_eq!(read(&xloaded).unwrap(), b"false");
            assert_eq!(xloaded.metadata().unwrap().mode() & 0o7777, 0o640);
            assert_eq!(read(dir.join("vmlinuz")).unwrap(), b"k");
            no_saves(&t);

            set_times(&xloaded, 1_797_083_567); // this test's read moved it
            reset(&t, "/wkg", "easyos").says("", "");
            assert_eq!((times(&xloaded), times(&dir)), before);
        }

        /// A .fsckme.flg that isn't rc.sysinit's `DEV,ext4,` is left, and
        /// said; one asking for a check (REQUEST) is kept, as rc.shutdown
        /// keeps it, the working directory's times with it.
        #[test]
        fn fsckme_goes_only_as_rc_sysinit_writes_it() {
            // autorewritten
            let t = tree("easyos-flags-fsck");
            for (i, bytes) in [
                "vda2,ext4,MAXIMAL",
                "v da2,ext4,",
                ",ext4,",
                "",
                "vda2,ext3,",
                "vda2",
                "vda2,ext4,\n",
            ]
            .iter()
            .enumerate()
            {
                let w = format!("/w{i}");
                t.file(&format!("{w}/.fsckme.flg"), bytes);
                reset(&t, &w, "").says(
                    "",
                    "easyos: .fsckme.flg doesn't hold rc.sysinit's DEV,ext4,: left",
                );
                let left = read(t.p(&w).join(".fsckme.flg")).unwrap();
                assert_eq!(left, bytes.as_bytes());
            }
            t.file("/r/.fsckme.flg", "vda2,ext4,REQUEST");
            let dir = t.p("/r");
            set_dir_times(&dir, 1_797_083_529);
            let before = times(&dir);
            let r = reset(&t, "/r", "");
            r.says("easyos: .fsckme.flg asks for a file system check", "");
            assert_eq!(r.out.lines().count(), 1, "{}", r.out);
            assert_eq!(read(dir.join(".fsckme.flg")).unwrap(), b"vda2,ext4,REQUEST");
            assert_eq!(times(&dir), before);
            no_saves(&t);
        }

        /// A flag that is a link or a directory, an .XLOADED that isn't
        /// `true`, or none at all: left, only a .fsckme.flg said.
        #[test]
        fn flags_left_unless_the_running_ones() {
            // autorewritten
            let t = tree("easyos-flags-left");
            let odd_fsckme = "easyos: .fsckme.flg isn't a regular file: left";
            t.file("/a/target", "vda2,ext4,");
            symlink("target", t.p("/a/.fsckme.flg")).unwrap();
            reset(&t, "/a", "").says("", odd_fsckme);
            assert!(t.p("/a/.fsckme.flg").is_symlink() && t.p("/a/target").exists());
            t.dir("/b/.fsckme.flg").dir("/b/.XLOADED");
            reset(&t, "/b", "").says("", odd_fsckme);
            assert!(t.p("/b/.fsckme.flg").is_dir());

            // (A link's size is its text's length: as long as true.)
            t.file("/c/dest", "true");
            symlink("dest", t.p("/c/.XLOADED")).unwrap();
            reset(&t, "/c", "").says("", "");
            assert_eq!(read(t.p("/c/dest")).unwrap(), b"true");
            // (tru\n is as long as true, so it's read, and its atime put
            // back.)
            for (i, bytes) in ["false", "true\n", "tru\n", "True"].iter().enumerate() {
                let w = format!("/x{i}");
                t.file(&format!("{w}/.XLOADED"), bytes);
                let xloaded = t.p(&w).join(".XLOADED");
                set_times(&xloaded, 1_797_083_567);
                let before = times(&xloaded);
                reset(&t, &w, "").says("", "");
                assert_eq!(times(&xloaded), before, "{bytes:?}");
                assert_eq!(read(&xloaded).unwrap(), bytes.as_bytes());
            }
            t.dir("/none");
            reset(&t, "/none", "").says("", "");
            no_saves(&t);
        }

        /// A stop between the steps, then the boot stage again: the times
        /// the first run saved are put back (the flag already gone;
        /// .XLOADED already false).
        #[test]
        fn flags_resume_puts_the_times_back() {
            // autorewritten
            let t = tree("easyos-flags-resume");
            t.file("/wkg/.XLOADED", "true").dir("/run");
            let (dir, xloaded) = (t.p("/wkg"), t.p("/wkg/.XLOADED"));
            set_times(&xloaded, 1_797_083_567);
            set_dir_times(&dir, 1_797_083_529);
            let before = (times(&xloaded), times(&dir));
            // The first run stopped after .fsckme.flg's removal and after
            // .XLOADED's write, before either's times were put back.
            save(&dir, &t.p("/run/dt"));
            save(&xloaded, &t.p("/run/xt"));
            std::fs::write(&xloaded, "false").unwrap();
            set_times(&dir, 1_800_000_000);
            reset(&t, "/wkg", "").says("easyos: running flag .XLOADED true written false", "");
            assert_eq!((times(&xloaded), times(&dir)), before);
            no_saves(&t);
        }

        /// .XLOADED after a stop, or with a save another load left (no
        /// restore or format of this one since: by hand): `false` is written
        /// only over `true`, `false` or nothing; other bytes are left with
        /// their own times, and the save is dropped.
        #[test]
        fn xloaded_saves_never_write_over_other_bytes() {
            // autorewritten
            let t = tree("easyos-flags-new");
            t.dir("/run");
            let (xt, xn) = (t.p("/run/xt"), t.p("/run/xt.new"));
            // Stopped after its times were saved and before its bytes were
            // read (the save still .new): its own times put back.
            t.file("/a/.XLOADED", "abcd");
            let xloaded = t.p("/a/.XLOADED");
            set_times(&xloaded, 1_797_083_567);
            let before = times(&xloaded);
            save(&xloaded, &xn);
            set_times(&xloaded, 1_800_000_000); // (what that run's read did, say)
            reset(&t, "/a", "").says("", "");
            assert_eq!(times(&xloaded), before);
            assert_eq!(read(&xloaded).unwrap(), b"abcd");
            no_saves(&t);
            // Another load's save: too long to be read, or read.
            for (w, bytes) in [("/b", "hello world"), ("/c", "abc"), ("/n", "true\n")] {
                t.file(&format!("{w}/.XLOADED"), bytes).file("/run/xt", "");
                let xloaded = t.p(w).join(".XLOADED");
                set_times(&xt, 1_700_000_000);
                set_times(&xloaded, 1_797_083_567);
                let before = times(&xloaded);
                reset(&t, w, "").says("", "easyos: .XLOADED doesn't hold true or false now: left");
                assert_eq!(times(&xloaded), before, "{bytes}");
                assert_eq!(read(&xloaded).unwrap(), bytes.as_bytes());
                no_saves(&t);
            }
            // A stop between the truncation and the write.
            t.file("/d/.XLOADED", "").file("/run/xt", "");
            reset(&t, "/d", "").says(".XLOADED true written false", "");
            assert_eq!(read(t.p("/d/.XLOADED")).unwrap(), b"false");
            // A save, and no .XLOADED any more: dropped, nothing made.
            t.dir("/e").file("/run/xt", "").file("/run/xt.new", "");
            reset(&t, "/e", "").says("", "");
            assert!(!t.p("/e/.XLOADED").exists());
            no_saves(&t);
        }

        /// The working directory through a link on the way that leads out of
        /// the working partition, or itself a link: nothing done, said.
        #[test]
        fn flags_never_outside_the_partition() {
            // autorewritten
            let t = tree("easyos-flags-out");
            t.file("/out/easyos/.fsckme.flg", "vda2,ext4,")
                .file("/out/easyos/.XLOADED", "true")
                .file("/wkg/real/easyos/.XLOADED", "true");
            symlink(t.p("/out"), t.p("/wkg/out")).unwrap();
            let r = reset(&t, "/wkg", "out/easyos");
            r.says("", "outside the working partition's");
            r.says("", ": no running flag reset\n");
            assert!(t.p("/out/easyos/.fsckme.flg").exists());
            assert_eq!(read(t.p("/out/easyos/.XLOADED")).unwrap(), b"true");
            // The working directory itself a link, even to one inside.
            symlink("real/easyos", t.p("/wkg/easyos")).unwrap();
            reset(&t, "/wkg", "easyos").says("", "is a link: no running flag reset");
            assert_eq!(read(t.p("/wkg/real/easyos/.XLOADED")).unwrap(), b"true");
            // A relative link on the way that stays inside: followed.
            symlink("real", t.p("/wkg/in")).unwrap();
            reset(&t, "/wkg", "in/easyos")
                .says("running flag in/easyos/.XLOADED true written false", "");
            // None there: the working directory, or the partition.
            let none = "isn't a directory: no running flag reset";
            reset(&t, "/wkg", "none").says("", none);
            reset(&t, "/none", "").says("", none);
        }

        /// What it can't do fails the step (exit 1): no place for the
        /// saves, a flag it can't read (not as root).  The flag is left.
        #[test]
        fn flags_failures_fail_the_step() {
            // autorewritten
            let t = tree("easyos-flags-fail");
            t.file("/w/.fsckme.flg", "vda2,ext4,").file("/notadir", "");
            let flag = t.p("/w/.fsckme.flg");
            let (dt, xt) = (t.p("/notadir/dt"), t.p("/notadir/xt"));
            let script = flags_script(text(&t.p("/w")), "", "", text(&dt), text(&xt));
            assert!(!run(&script).ok);
            assert!(flag.exists());
            // With no flag to save the times for, too.
            t.dir("/none");
            let script = flags_script(text(&t.p("/none")), "", "", text(&dt), text(&xt));
            assert!(!run(&script).ok);
            if crate::sys::euid() == 0 {
                return; // root reads it all the same
            }
            chmod(&flag, 0o000);
            let r = reset(&t, "/w", "");
            assert!(!r.ok && !r.out.contains("removed"), "{}", r.out);
            assert!(flag.exists());
            chmod(&flag, 0o644);
        }

        /// SCRIPT run as root, or as root of a user namespace (`unshare -r`:
        /// the test's own files are 0:0 there); None where there are none.
        fn run_as_root(script: &str) -> Option<Ran> {
            // autorewritten
            if crate::sys::euid() == 0 {
                return Some(run(script));
            }
            let works = Command::new("unshare").args(["-r", "true"]).output();
            if !works.is_ok_and(|o| o.status.success()) {
                crate::skip::skip("no user namespaces here");
                return None;
            }
            Some(output(
                Command::new("unshare").args(["-r", "sh", "-c", script]),
            ))
        }

        /// DIR/lost+found as mke2fs makes it.
        fn mke2fs(t: &Tree, dir: &str) {
            let lost_found = format!("{dir}/lost+found");
            t.dir(&lost_found);
            chmod(&t.p(&lost_found), 0o700);
        }

        /// mke2fs's lost+found (empty, root's, 0700) removed while the
        /// format stage's mark is there; anything else at that name left and
        /// said: one with entries, another mode or owner, a file, a symlink;
        /// none there, nothing said.  The mark is consumed by each.
        #[test]
        fn lost_found_only_mke2fs_empty_one() {
            // autorewritten
            let t = tree("easyos-lf");
            // None: skipped (`run_as_root`).
            let remove = |dir: &str| {
                t.file("/mark", "/dev/vdb2\n");
                let r = run_as_root(&lost_found_cmd(text(&t.p(dir)), text(&t.p("/mark"))))?;
                assert!(!t.p("/mark").exists(), "{dir}: the mark is left");
                Some(r)
            };
            mke2fs(&t, "/made");
            let Some(r) = remove("/made") else {
                return;
            };
            r.says("", "");
            assert!(!t.p("/made/lost+found").exists() && t.p("/made").is_dir());
            t.dir("/none");
            remove("/none").unwrap().says("", "");

            mke2fs(&t, "/entry");
            t.file("/entry/lost+found/#12", "x");
            mke2fs(&t, "/mode");
            chmod(&t.p("/mode/lost+found"), 0o755);
            t.file("/file/lost+found", "");
            mke2fs(&t, "/link/target");
            symlink("target/lost+found", t.p("/link/lost+found")).unwrap();
            let mut left = vec!["/entry", "/mode", "/file", "/link"];
            if crate::sys::euid() == 0 {
                for (dir, uid, gid) in [("/uid", 1, 0), ("/gid", 0, 1)] {
                    mke2fs(&t, dir);
                    let lost_found = t.p(dir).join("lost+found");
                    std::os::unix::fs::chown(lost_found, Some(uid), Some(gid)).unwrap();
                    left.push(dir);
                }
            }
            for dir in left {
                let r = remove(dir).unwrap();
                r.says("", "isn't mke2fs's empty lost+found: left");
                assert!(t.p(dir).join("lost+found").exists(), "{dir}");
            }
            assert!(t.p("/link/lost+found").is_symlink());
        }

        /// The resume sequence: format (the mark), mount (mke2fs's
        /// lost+found removed, the mark consumed), restore (the snapshot's
        /// own empty 0:0 0700 lost+found, say), a mount stage run again on a
        /// resume: the restored one stays.  And a mount stage with no format
        /// before it (a reboot, a resume) removes nothing.
        #[test]
        fn lost_found_resume_keeps_the_restored_one() {
            // autorewritten
            let t = tree("easyos-lf-resume");
            let mount = || run_as_root(&lost_found_cmd(text(&t.p("/wkg")), text(&t.p("/mark"))));
            mke2fs(&t, "/wkg");
            t.file("/mark", "/dev/vdb2\n");
            let Some(r) = mount() else {
                return;
            };
            r.says("", "");
            assert!(!t.p("/wkg/lost+found").exists());
            mke2fs(&t, "/wkg");
            mount().unwrap().says("", "");
            assert!(t.p("/wkg/lost+found").is_dir());
        }
    }
}
