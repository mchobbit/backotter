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

    #[cfg(target_os = "linux")]
    fn run(script: &str) -> (bool, String, String) {
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn check_passes_and_fails() {
        let sfs = b"hsqs easy";
        let conf = b"timeout: 0\n";
        let f = |path: &str, b: &[u8]| WantFile {
            path: path.into(),
            size: b.len().to_string(),
            sha: crate::bytes::sha256_hex(b),
        };
        let sfs_rel = "easyos/sfs/easyos/devuan/excalibur/easy_7.5.3_amd64.sfs";
        let w = Want {
            wkg_at: "/mnt/nvme0n1p2".into(),
            dir: "easyos".into(),
            files: vec![
                f("easyos/vmlinuz", b"k"),
                f("easyos/initrd", b"i"),
                f(sfs_rel, sfs),
            ],
            esp: vec![f("limine.conf", conf), f("EFI/BOOT/BOOTX64.EFI", b"MZ")],
            whiteouts: "0".into(),
        };
        let t = crate::testutil::Tree::new("easyos-check");
        let p = "/mnt/nvme0n1p2";
        t.file(&format!("{p}/easyos/vmlinuz"), "k")
            .file(&format!("{p}/easyos/initrd"), "i")
            .file(&format!("{p}/{sfs_rel}"), sfs)
            .file(
                &format!("{p}/easyos/.session/session1/etc/hostname"),
                "easy\n",
            )
            .dir(&format!("{p}/easyos/.session/tempwork"))
            .file("/run/easyos/esp/limine.conf", conf)
            .file("/run/easyos/esp/EFI/BOOT/BOOTX64.EFI", "MZ");
        let root = t.root().to_string_lossy().into_owned();
        let (ok, out, err) = run(&check_script(&root, &w));
        assert!(ok && err.is_empty(), "{out}{err}");
        assert!(
            out.contains("0 whiteouts") && out.contains("the FAT has 2 files"),
            "{out}"
        );
        // Four things wrong: the sfs's bytes, tempwork not empty, no
        // initrd, limine.conf changed.
        t.file(&format!("{p}/{sfs_rel}"), b"hsqs easY")
            .file(&format!("{p}/easyos/.session/tempwork/work/x"), "")
            .file("/run/easyos/esp/limine.conf", "timeout: 5\n");
        std::fs::remove_file(t.p(&format!("{p}/easyos/initrd"))).unwrap();
        let (ok, _, err) = run(&check_script(&root, &w));
        assert!(!ok, "{err}");
        for want in [
            "the working partition: no easyos/initrd",
            "easy_7.5.3_amd64.sfs's SHA-256 is",
            ".session/tempwork/ isn't empty",
            "the FAT: limine.conf's SHA-256 is",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
        assert!(
            err.trim_end()
                .ends_with("easyos: 4 mismatches in the restored working partition and FAT"),
            "{err}"
        );
    }

    #[test]
    fn marker_names_the_initrd() {
        let v = crate::json::parse(r#"{"boot": {"easyos": {"wkg_dir": "easyos", "partitions": [{"role": "wkg", "at": "/mnt/nvme0n1p2"}]}}}"#).unwrap();
        assert_eq!(marker(&v), "mnt/nvme0n1p2/easyos/initrd");
        assert!(std::ptr::eq(marker(&v), marker(&v)));
        assert_eq!(
            crate::other::restored_marker(&v),
            "mnt/nvme0n1p2/easyos/initrd"
        );
        // A place that isn't /mnt/<name> isn't put in a path.
        let bad = crate::json::parse(r#"{"boot": {"easyos": {"wkg_dir": "easyos", "partitions": [{"role": "wkg", "at": "/etc/../x"}]}}}"#).unwrap();
        assert_eq!(wkg_at(of(&bad).unwrap()), None);
        let bad =
            crate::json::parse(r#"{"boot": {"easyos": {"wkg_dir": "../x", "partitions": []}}}"#)
                .unwrap();
        assert_eq!(wkg_dir(of(&bad).unwrap()), None);
    }

    /// The (atime, mtime) of P, in ns, and its inode.
    #[cfg(target_os = "linux")]
    fn times(p: &std::path::Path) -> (i64, i64, i64, i64, u64) {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::symlink_metadata(p).unwrap();
        (
            m.atime(),
            m.atime_nsec(),
            m.mtime(),
            m.mtime_nsec(),
            m.ino(),
        )
    }

    /// Sets P's atime and mtime to SECS.123456789 (touch -d).
    #[cfg(target_os = "linux")]
    fn set_times(p: &std::path::Path, secs: u64) {
        let o = std::process::Command::new("touch")
            .args(["-h", "-d", &format!("@{secs}.123456789")])
            .arg(p)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }

    /// Sets the directory P's mtime to SECS.123456789 and its atime to a
    /// day from now, .987654321: times a read of P never moves under
    /// relatime (the kernel moves an atime at a read only when it is no
    /// later than the mtime or the ctime, or a day old), so the tests see
    /// only what the script does to them.  `set_times`' atime, the mtime's
    /// and older than the ctime its touch leaves, moves at any `readdir`,
    /// the script's or another process's: gate:holt's RAM sampler (`du -sk`
    /// every 0.2 s over the tests' TMPDIR, holt-test.sh) moved the working
    /// directory's between the script and the check (t2h-20261214T1604-b6ac
    /// on cinqcent).  The files keep `set_times`: nothing else reads their
    /// bytes, so the script's own reads of them must be undone.
    #[cfg(target_os = "linux")]
    fn set_dir_times(p: &std::path::Path, secs: u64) {
        let day = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 86_400;
        for (which, at) in [
            ("-a", format!("@{day}.987654321")),
            ("-m", format!("@{secs}.123456789")),
        ] {
            let o = std::process::Command::new("touch")
                .args(["-h", which, "-d", &at])
                .arg(p)
                .output()
                .unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        }
        let (a, an, m, mn, _) = times(p);
        assert!(
            (a, an) > (m, mn),
            "{}: atime {a}.{an} not after mtime {m}.{mn}",
            p.display()
        );
    }

    /// A running EasyOS's snapshot: rc.sysinit's .fsckme.flg removed,
    /// xwin's .XLOADED true written false in place (the same inode and
    /// mode, its times kept), the working directory's times kept; a second
    /// run (a resume) changes and prints nothing.
    #[test]
    #[cfg(target_os = "linux")]
    fn flags_reset_as_a_clean_shutdown() {
        use std::os::unix::fs::PermissionsExt;
        let t = crate::testutil::Tree::new("easyos-flags");
        let d = t.p("/wkg/easyos");
        let (dt, xt) = (t.p("/run/dt"), t.p("/run/xt"));
        let sh = || {
            flags_script(
                &t.p("/wkg").to_string_lossy(),
                "easyos",
                "easyos/",
                &dt.to_string_lossy(),
                &xt.to_string_lossy(),
            )
        };
        t.file("/wkg/easyos/.fsckme.flg", "vda2,ext4,")
            .file("/wkg/easyos/.XLOADED", "true")
            .file("/wkg/easyos/vmlinuz", "k");
        std::fs::set_permissions(
            t.p("/wkg/easyos/.XLOADED"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let x = t.p("/wkg/easyos/.XLOADED");
        set_times(&x, 1_797_083_567);
        set_dir_times(&d, 1_797_083_529);
        let (xb, db) = (times(&x), times(&d));
        let (ok, out, err) = run(&sh());
        assert!(ok && err.is_empty(), "{err}");
        assert!(
            out.contains(
                "easyos: running flag easyos/.fsckme.flg removed, as rc.shutdown removes it"
            ),
            "{out}"
        );
        assert!(
            out.contains("easyos: running flag easyos/.XLOADED true written false"),
            "{out}"
        );
        // The times before each change, said (for a stop a reboot follows).
        for f in ["easyos", "easyos/.fsckme.flg", "easyos/.XLOADED"] {
            assert!(
                out.contains(&format!(
                    "easyos: running flags: before the reset, {}/{f} had atime ",
                    t.p("/wkg").display()
                )),
                "{f}: {out}"
            );
        }
        assert!(!t.p("/wkg/easyos/.fsckme.flg").exists());
        assert_eq!(times(&x), xb, "the same inode, its atime and mtime kept");
        assert_eq!(std::fs::read(&x).unwrap(), b"false");
        set_times(&x, 1_797_083_567);
        assert_eq!(
            std::fs::metadata(&x).unwrap().permissions().mode() & 0o7777,
            0o644
        );
        assert_eq!(times(&d), db, "the working directory's times kept");
        assert!(!dt.exists() && !xt.exists());
        assert_eq!(std::fs::read(t.p("/wkg/easyos/vmlinuz")).unwrap(), b"k");
        // Again (a resume): nothing to do, nothing said.
        let (ok, out, err) = run(&sh());
        assert!(ok && out.is_empty() && err.is_empty(), "{out}{err}");
        assert_eq!((times(&x), times(&d)), (xb, db));
    }

    /// What isn't a running flag as rc.sysinit and xwin write them is left:
    /// .fsckme.flg asking for a check (REQUEST, kept as rc.shutdown keeps
    /// it), .XLOADED false, "true\n" or a link, a .fsckme.flg that is a
    /// link; neither there: nothing said.
    #[test]
    #[cfg(target_os = "linux")]
    fn flags_left_unless_the_running_ones() {
        let t = crate::testutil::Tree::new("easyos-flags-left");
        let sh = |d: &str| {
            let d = t.p(d).to_string_lossy().into_owned();
            flags_script(
                &d,
                "",
                "",
                &t.p("/run/dt").to_string_lossy(),
                &t.p("/run/xt").to_string_lossy(),
            )
        };
        t.file("/a/.fsckme.flg", "vda2,ext4,REQUEST")
            .file("/a/.XLOADED", "false");
        let (ok, out, err) = run(&sh("/a"));
        assert!(
            ok && err.is_empty()
                && out.contains(".fsckme.flg asks for a file system check")
                && !out.contains("running flag"),
            "{out}{err}"
        );
        assert_eq!(
            std::fs::read(t.p("/a/.fsckme.flg")).unwrap(),
            b"vda2,ext4,REQUEST"
        );
        assert_eq!(std::fs::read(t.p("/a/.XLOADED")).unwrap(), b"false");
        t.file("/b/.XLOADED", "true\n").file("/b/tgt", "true");
        std::os::unix::fs::symlink(t.p("/b/tgt"), t.p("/b/.fsckme.flg")).unwrap();
        let (ok, out, err) = run(&sh("/b"));
        assert!(
            ok && out.is_empty() && err.contains(".fsckme.flg isn't a regular file: left"),
            "{out}{err}"
        );
        assert!(
            t.p("/b/.fsckme.flg").is_symlink()
                && std::fs::read(t.p("/b/.XLOADED")).unwrap() == b"true\n"
        );
        t.file("/c/tgt", "true");
        std::os::unix::fs::symlink(t.p("/c/tgt"), t.p("/c/.XLOADED")).unwrap();
        let (ok, out, err) = run(&sh("/c"));
        assert!(ok && out.is_empty() && err.is_empty(), "{out}{err}");
        assert_eq!(std::fs::read(t.p("/c/tgt")).unwrap(), b"true");
        t.dir("/e");
        let (ok, out, err) = run(&sh("/e"));
        assert!(ok && out.is_empty() && err.is_empty(), "{out}{err}");
        assert!(!t.p("/run/dt").exists() && !t.p("/run/xt").exists());
    }

    /// A stop between the steps, then the boot stage again: the times the
    /// first run saved are put back (the flag already gone; .XLOADED
    /// already false).
    #[test]
    #[cfg(target_os = "linux")]
    fn flags_resume_puts_the_times_back() {
        let t = crate::testutil::Tree::new("easyos-flags-resume");
        let d = t.p("/wkg");
        let (dt, xt) = (t.p("/run/dt"), t.p("/run/xt"));
        let sh = || {
            flags_script(
                &d.to_string_lossy(),
                "",
                "",
                &dt.to_string_lossy(),
                &xt.to_string_lossy(),
            )
        };
        t.file("/wkg/.XLOADED", "true").dir("/run");
        let x = t.p("/wkg/.XLOADED");
        set_times(&x, 1_797_083_567);
        set_dir_times(&d, 1_797_083_529);
        let (xb, db) = (times(&x), times(&d));
        // The first run stopped after .fsckme.flg's removal and after
        // .XLOADED's write, before either's times were put back.
        let o = std::process::Command::new("touch")
            .arg("-r")
            .arg(&d)
            .arg(&dt)
            .output()
            .unwrap();
        assert!(o.status.success());
        let o = std::process::Command::new("touch")
            .arg("-r")
            .arg(&x)
            .arg(&xt)
            .output()
            .unwrap();
        assert!(o.status.success());
        std::fs::write(&x, "false").unwrap();
        set_times(&d, 1_800_000_000);
        let (ok, out, err) = run(&sh());
        assert!(
            ok && err.is_empty() && out.contains("running flag .XLOADED true written false"),
            "{out}{err}"
        );
        assert_eq!((times(&x), times(&d)), (xb, db));
        assert!(!dt.exists() && !xt.exists());
    }

    /// The flags script for the working directory DIR under ROOT (both
    /// tree paths), with the test's own saves in /run.
    #[cfg(target_os = "linux")]
    fn flags_in(t: &crate::testutil::Tree, root: &str, dir: &str) -> String {
        let shown = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        flags_script(
            &t.p(root).to_string_lossy(),
            dir,
            &shown,
            &t.p("/run/dt").to_string_lossy(),
            &t.p("/run/xt").to_string_lossy(),
        )
    }

    /// A .fsckme.flg that isn't rc.sysinit's DEV,ext4, is left, and said;
    /// one asking for a check (REQUEST) is kept, the working directory's
    /// times with it.
    #[test]
    #[cfg(target_os = "linux")]
    fn flags_fsckme_only_rc_sysinits() {
        let t = crate::testutil::Tree::new("easyos-flags-fsck");
        for (i, c) in [
            "vda2,ext4,MAXIMAL",
            "v da2,ext4,",
            ",ext4,",
            "",
            "vda2,ext3,",
            "vda2,ext4,\n",
        ]
        .iter()
        .enumerate()
        {
            let w = format!("/w{i}");
            t.file(&format!("{w}/.fsckme.flg"), *c);
            let (ok, out, err) = run(&flags_in(&t, &w, ""));
            assert!(
                ok && out.is_empty()
                    && err.contains(".fsckme.flg doesn't hold rc.sysinit's DEV,ext4,: left"),
                "{c:?}: {out}{err}"
            );
            assert_eq!(
                std::fs::read(t.p(&format!("{w}/.fsckme.flg"))).unwrap(),
                c.as_bytes()
            );
        }
        t.file("/r/.fsckme.flg", "vda2,ext4,REQUEST");
        set_dir_times(&t.p("/r"), 1_797_083_529);
        let before = times(&t.p("/r"));
        let (ok, out, err) = run(&flags_in(&t, "/r", ""));
        assert!(
            ok && err.is_empty()
                && out.contains("asks for a file system check")
                && !out.contains("before the reset"),
            "{out}{err}"
        );
        assert_eq!(times(&t.p("/r")), before);
        assert!(!t.p("/run/dt").exists());
    }

    /// A stop after .XLOADED's times were saved and before its bytes were
    /// read (the save still .new), on a file that isn't true: the next run
    /// puts its own times back and leaves it.  A save left by another load
    /// (no restore or format of this one since: by hand) over a file that
    /// isn't true or false now: the file left as it is, times and all, the
    /// save dropped.
    #[test]
    #[cfg(target_os = "linux")]
    fn flags_xloaded_saves_never_write_over_other_bytes() {
        let t = crate::testutil::Tree::new("easyos-flags-new");
        let x = t.p("/a/.XLOADED");
        t.file("/a/.XLOADED", "abcd").dir("/run");
        set_times(&x, 1_797_083_567);
        let before = times(&x);
        let o = std::process::Command::new("touch")
            .arg("-r")
            .arg(&x)
            .arg(t.p("/run/xt.new"))
            .output()
            .unwrap();
        assert!(o.status.success());
        set_times(&x, 1_800_000_000); // (what the stopped run's read did, say)
        let (ok, out, err) = run(&flags_in(&t, "/a", ""));
        assert!(ok && out.is_empty() && err.is_empty(), "{out}{err}");
        let now = times(&x);
        assert_eq!(
            (now, std::fs::read(&x).unwrap()),
            (before, b"abcd".to_vec())
        );
        assert!(!t.p("/run/xt.new").exists() && !t.p("/run/xt").exists());
        // Another load's save, a file of other bytes.
        let x = t.p("/b/.XLOADED");
        t.file("/b/.XLOADED", "hello world").file("/run/xt", "");
        set_times(&t.p("/run/xt"), 1_700_000_000);
        set_times(&x, 1_797_083_567);
        let before = times(&x);
        let (ok, out, err) = run(&flags_in(&t, "/b", ""));
        assert!(
            ok && out.is_empty() && err.contains(".XLOADED doesn't hold true or false now: left"),
            "{out}{err}"
        );
        let now = times(&x);
        assert_eq!(
            (now, std::fs::read(&x).unwrap()),
            (before, b"hello world".to_vec())
        );
        assert!(!t.p("/run/xt").exists() && !t.p("/run/xt.new").exists());
        // Short other bytes (read): its own times kept too.
        let x = t.p("/c/.XLOADED");
        t.file("/c/.XLOADED", "abc").file("/run/xt", "");
        set_times(&t.p("/run/xt"), 1_700_000_000);
        set_times(&x, 1_797_083_567);
        let before = times(&x);
        let (ok, _, err) = run(&flags_in(&t, "/c", ""));
        assert!(ok && err.contains("left"), "{err}");
        let now = times(&x);
        assert_eq!((now, std::fs::read(&x).unwrap()), (before, b"abc".to_vec()));
        // A stop between the truncation and the write: written false.
        t.file("/d/.XLOADED", "").file("/run/xt", "");
        let (ok, out, err) = run(&flags_in(&t, "/d", ""));
        assert!(
            ok && err.is_empty() && out.contains(".XLOADED true written false"),
            "{out}{err}"
        );
        assert_eq!(std::fs::read(t.p("/d/.XLOADED")).unwrap(), b"false");
    }

    /// The working directory through a link on the way that leads out of
    /// the working partition, or itself a link: nothing done, said.
    #[test]
    #[cfg(target_os = "linux")]
    fn flags_never_outside_the_partition() {
        let t = crate::testutil::Tree::new("easyos-flags-out");
        t.file("/out/easyos/.fsckme.flg", "vda2,ext4,")
            .file("/out/easyos/.XLOADED", "true")
            .dir("/wkg/real");
        std::os::unix::fs::symlink(t.p("/out"), t.p("/wkg/a")).unwrap();
        let (ok, out, err) = run(&flags_in(&t, "/wkg", "a/easyos"));
        assert!(
            ok && out.is_empty()
                && err.contains("outside the working partition's")
                && err.contains("no running flag reset"),
            "{out}{err}"
        );
        assert!(t.p("/out/easyos/.fsckme.flg").exists());
        assert_eq!(std::fs::read(t.p("/out/easyos/.XLOADED")).unwrap(), b"true");
        // A relative link that stays inside: followed.
        t.file("/wkg/real/easyos/.XLOADED", "true");
        std::os::unix::fs::symlink("real", t.p("/wkg/b")).unwrap();
        let (ok, out, err) = run(&flags_in(&t, "/wkg", "b/easyos"));
        assert!(
            ok && err.is_empty()
                && out.contains("running flag b/easyos/.XLOADED true written false"),
            "{out}{err}"
        );
        // The working directory itself a link.
        std::os::unix::fs::symlink("real/easyos", t.p("/wkg/easyos")).unwrap();
        let (ok, _, err) = run(&flags_in(&t, "/wkg", "easyos"));
        assert!(
            ok && err.contains("is a link: no running flag reset"),
            "{err}"
        );
        // None there.
        let (ok, _, err) = run(&flags_in(&t, "/wkg", "none"));
        assert!(
            ok && err.contains("isn't a directory: no running flag reset"),
            "{err}"
        );
    }

    /// What it can't do fails the step (exit 1): no place for the saves, a
    /// flag it can't read (not as root).  The flag is left.
    #[test]
    #[cfg(target_os = "linux")]
    fn flags_failures_fail_the_step() {
        use std::os::unix::fs::PermissionsExt;
        let t = crate::testutil::Tree::new("easyos-flags-fail");
        t.file("/w/.fsckme.flg", "vda2,ext4,").file("/notadir", "");
        let sh = flags_script(
            &t.p("/w").to_string_lossy(),
            "",
            "",
            &t.p("/notadir/dt").to_string_lossy(),
            &t.p("/notadir/xt").to_string_lossy(),
        );
        let (ok, _, _) = run(&sh);
        assert!(!ok);
        assert!(t.p("/w/.fsckme.flg").exists());
        if crate::sys::euid() == 0 {
            return;
        }
        std::fs::set_permissions(
            t.p("/w/.fsckme.flg"),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
        let (ok, out, _) = run(&flags_in(&t, "/w", ""));
        assert!(!ok && !out.contains("removed"), "{out}");
        assert!(t.p("/w/.fsckme.flg").exists());
        std::fs::set_permissions(
            t.p("/w/.fsckme.flg"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
    }

    /// Runs SCRIPT as root of a user namespace (`unshare -r`: the test's
    /// own files are 0:0 there), None where there are no user namespaces.
    #[cfg(target_os = "linux")]
    fn run_as_ns_root(script: &str) -> Option<(bool, String, String)> {
        let ok = std::process::Command::new("unshare")
            .args(["-r", "true"])
            .output()
            .is_ok_and(|o| o.status.success());
        if !ok {
            return None;
        }
        let o = std::process::Command::new("unshare")
            .args(["-r", "sh", "-c", script])
            .output()
            .unwrap();
        Some((
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ))
    }

    /// mke2fs's lost+found (empty, root's, 0700) removed while the format
    /// stage's mark is there, the mark consumed; anything else at that
    /// name left and said: one with entries, another mode, a symlink; none
    /// there, nothing said.  Run as root of a user namespace (or as root),
    /// so the removal itself runs; skipped where neither is to be had.
    #[test]
    #[cfg(target_os = "linux")]
    fn lost_found_only_mke2fs_empty_one() {
        use std::os::unix::fs::PermissionsExt;
        let t = crate::testutil::Tree::new("easyos-lf");
        let at = |n: &str| t.p(n).to_string_lossy().into_owned();
        let mk = |n: &str, mode: u32| {
            t.dir(&format!("{n}/lost+found"));
            std::fs::set_permissions(
                t.p(&format!("{n}/lost+found")),
                std::fs::Permissions::from_mode(mode),
            )
            .unwrap();
        };
        let as_root = |script: &str| {
            if crate::sys::euid() == 0 {
                Some(run(script))
            } else {
                run_as_ns_root(script)
            }
        };
        let mark = at("/mark");
        let with_mark = |d: &str| {
            t.file("/mark", "/dev/vdb2\n");
            lost_found_cmd(&at(d), &mark)
        };
        // As mke2fs makes it: removed, the mark consumed.
        mk("/a", 0o700);
        let Some((ok, _, err)) = as_root(&with_mark("/a")) else {
            crate::skip::skip("no user namespaces here");
            return;
        };
        assert!(ok && err.is_empty(), "{err}");
        assert!(!t.p("/a/lost+found").exists() && t.p("/a").is_dir());
        assert!(!t.p("/mark").exists());
        // With an entry, or of another mode: left.
        mk("/b", 0o700);
        t.file("/b/lost+found/#12", "x");
        mk("/c", 0o755);
        for d in ["/b", "/c"] {
            let (ok, _, err) = as_root(&with_mark(d)).unwrap();
            assert!(
                ok && err.contains("isn't mke2fs's empty lost+found: left"),
                "{d}: {err}"
            );
            assert!(t.p(&format!("{d}/lost+found")).exists());
        }
        // A symlink: left, its target too.
        t.dir("/e/tgt");
        std::fs::set_permissions(t.p("/e/tgt"), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(t.p("/e/tgt"), t.p("/e/lost+found")).unwrap();
        let (_, _, err) = as_root(&with_mark("/e")).unwrap();
        assert!(
            err.contains("left") && t.p("/e/lost+found").is_symlink() && t.p("/e/tgt").exists(),
            "{err}"
        );
        // None: nothing said.
        t.dir("/f");
        let (ok, _, err) = as_root(&with_mark("/f")).unwrap();
        assert!(ok && err.is_empty(), "{err}");
        // A name with a quote in it is quoted.
        assert!(
            lost_found_cmd("/mnt/x'y", "/run/m")
                .contains(&super::super::shell_quote("/mnt/x'y/lost+found"))
        );
    }

    /// The resume sequence: format (the mark), mount (mke2fs's lost+found
    /// removed, the mark consumed), restore (the snapshot's own empty
    /// 0:0 0700 lost+found, say), a mount stage run again on a resume:
    /// the restored one stays.  And a mount stage with no format before it
    /// (a reboot, a resume) removes nothing.
    #[test]
    #[cfg(target_os = "linux")]
    fn lost_found_resume_keeps_the_restored_one() {
        use std::os::unix::fs::PermissionsExt;
        let t = crate::testutil::Tree::new("easyos-lf-resume");
        let root = t.p("/wkg").to_string_lossy().into_owned();
        let mark = t.p("/run/mark").to_string_lossy().into_owned();
        let lf = t.p("/wkg/lost+found");
        let mke2fs = || {
            t.dir("/wkg/lost+found");
            std::fs::set_permissions(&lf, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        let ns = |s: &str| {
            if crate::sys::euid() == 0 {
                Some(run(s))
            } else {
                run_as_ns_root(s)
            }
        };
        // Format: the file system and the mark.
        mke2fs();
        t.file("/run/mark", "/dev/vdb2\n");
        // Mount: removed, mark gone.
        let Some((ok, _, err)) = ns(&lost_found_cmd(&root, &mark)) else {
            crate::skip::skip("no user namespaces here");
            return;
        };
        assert!(
            ok && err.is_empty() && !lf.exists() && !t.p("/run/mark").exists(),
            "{err}"
        );
        // Restore: the snapshot's own, exactly mke2fs's shape.
        mke2fs();
        // A resume's mount stage: left.
        let (ok, _, err) = ns(&lost_found_cmd(&root, &mark)).unwrap();
        assert!(ok && err.is_empty() && lf.is_dir(), "{err}");
    }
}
