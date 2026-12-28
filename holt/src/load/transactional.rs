//! `load` for a transactional-update system (openSUSE `MicroOS` and Aeon:
//! docs/design/aeon.md, "The transactional arm").  The tree is fstab's, as
//! on any btrfs system: the booted slot at `/` (named explicitly, since
//! fstab's `/` names no subvolume and a pending update's default isn't the
//! slot the backup's `/` holds), `@/.snapshots`, `@/var` and the rest; each
//! slot's `/etc` is a subvolume nested in it, made after its slot (shared.rs's
//! children, or format's).  Its boot stage regenerates nothing in a
//! snapshot: no grub2-mkconfig, grub2-install, shim-install, dracut,
//! sdbootutil or relabel of the root, and no chroot; the snapshots stay what
//! transactional-update made, and their `SELinux` labels whole.  It checks
//! that the restored GRUB configs (or BLS entries) lead to kernels and
//! subvolumes that exist and name only filesystems load made with their
//! UUIDs (on BLS, Aeon's: an entry boots the default slot, each kernel on
//! the ESP has its modules in its slot; the plan says what systemd-boot's
//! boot counting, `LoaderEntryDefault` and a LUKS2 TPM2 token come back as);
//! rewrites health-checker's `LAST_WORKING_BTRFS_ID` from
//! `LAST_WORKING_SNAPSHOT`'s path, since a restore can give that subvolume
//! another ID; makes the UEFI entries; writes its log with /var/log's
//! `SELinux` label; and ends as every Linux boot stage does, the read-only
//! flags last.

use super::commands::{Builder, Cmd, btrfs_top, log_copy};
use super::layout::all_devices;
use super::{RUN_DIR, shell_quote};
use crate::json::Value;
use std::collections::BTreeSet;

/// The layout's boot.transactional, when the source is a transactional-update
/// system (`crate::transactional`).
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "transactional"])
        .filter(|v| v.as_object().is_some())
}

/// The slot the source had booted at `/`: what the backup's `/` holds.
pub fn booted_root(layout: &Value) -> Option<String> {
    let path = of(layout)?.str_at(&["booted", "path"])?.trim_matches('/');
    (!path.is_empty()).then(|| path.to_string())
}

/// The subvolumes, from the top level, that the layout V's system may start next
/// or go back to: a transactional system's booted slot, its default and the last
/// one that health-checker found working, and what systemd-boot's default entry
/// starts.
pub fn started_slots(v: &Value) -> BTreeSet<String> {
    // autorewritten
    // The default entry is named without regard to boot counters; a name
    // that is no entry's (loader.conf takes a glob) leaves the first in
    // systemd-boot's order.
    let entries = v.arr_at(&["boot", "systemd_boot", "entries"]);
    let id = |file: &str| bls_counter(file).0;
    let default = v
        .str_at(&["boot", "efi", "loader_interface", "loader_entry_default"])
        .or_else(|| v.str_at(&["boot", "systemd_boot", "loader_conf", "default"]))
        .map(id);
    let entry = entries
        .iter()
        .find(|e| Some(id(e.get_str("file").unwrap_or_default())) == default)
        .or_else(|| bls_sorted(entries).first().copied());
    let entrys_slot = entry.and_then(|e| entry_slot(e.get_str("options")?));

    let recorded = |key, field| v.str_at(&["boot", "transactional", key, field]);
    [
        recorded("booted", "path"),
        recorded("default", "path"),
        recorded("health_check_state", "last_working_snapshot"),
        entrys_slot.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(|path| path.trim_matches('/').to_string())
    .filter(|path| !path.is_empty())
    .collect()
}

/// A BLS entry file's name split as systemd-boot's boot counting has it:
/// `ID+LEFT-DONE.conf` (or `ID+LEFT.conf`) is the entry `ID` with LEFT
/// tries left and DONE done; `ID.conf` has no counter.  A Type #2 entry,
/// a UKI, counts the same way in its name: `ID+LEFT-DONE.efi`
/// (sysupdate's `kde-linux_V+2-0.efi`, the installer's `kde-linux_V+3.efi`).
pub fn bls_counter(file: &str) -> (String, Option<(u64, u64)>) {
    let stem = file
        .strip_suffix(".conf")
        .or_else(|| file.strip_suffix(".efi"))
        .unwrap_or(file);
    match split_counter(stem) {
        Some((id, tries)) => (id.to_string(), Some(tries)),
        None => (stem.to_string(), None),
    }
}

/// `ID+LEFT-DONE` or `ID+LEFT` as the ID and (LEFT, DONE).  None when any part
/// isn't there or isn't a number: then the `+` is a part of the ID.
fn split_counter(stem: &str) -> Option<(&str, (u64, u64))> {
    let (id, tries) = stem.rsplit_once('+').filter(|(id, _)| !id.is_empty())?;
    let (left, done) = tries.split_once('-').unwrap_or((tries, "0"));
    // Digits only: no `+`, the sign that parse takes, is left in them.
    Some((id, (left.parse().ok()?, done.parse().ok()?)))
}

/// The slot a BLS entry's options boot: the last `rootflags=`'s `subvol=`,
/// as a path from the top level.
pub fn entry_slot(options: &str) -> Option<String> {
    options
        .split_whitespace()
        .filter_map(|word| word.strip_prefix("rootflags="))
        .flat_map(|flags| flags.split(','))
        .rev()
        .find_map(|flag| flag.strip_prefix("subvol="))
        .map(|path| path.trim_matches('/').to_string())
}

/// Version strings compared as systemd-boot does, nearly
/// (`strverscmp_improved`): runs of digits as numbers, everything else byte
/// by byte, `~` before anything.
pub fn vercmp(a: &str, b: &str) -> std::cmp::Ordering {
    // autorewritten
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        let ((part_a, after_a), (part_b, after_b)) = (first_part(a), first_part(b));
        let order = part_a.cmp(&part_b);
        if order.is_ne() || part_a == VersionPart::End {
            return order;
        }
        (a, b) = (after_a, after_b);
    }
}

/// What `vercmp` compares at a time.  The variants stand in the order they
/// sort in: `~` even before the end, so `1.0~rc1` is older than `1.0`.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum VersionPart<'a> {
    Tilde,
    End,
    Byte(u8),
    /// A run of digits without its leading zeros, and before it how many they
    /// are: so numbers of any length compare by value.
    Number(usize, &'a [u8]),
}

/// The part that TEXT starts with, and the rest.
fn first_part(text: &[u8]) -> (VersionPart<'_>, &[u8]) {
    // autorewritten
    match text {
        [] => (VersionPart::End, text),
        [b'~', rest @ ..] => (VersionPart::Tilde, rest),
        [b'0'..=b'9', ..] => {
            let digits = text.iter().take_while(|b| b.is_ascii_digit()).count();
            let zeros = text.iter().take_while(|b| **b == b'0').count();
            let number = VersionPart::Number(digits - zeros, &text[zeros..digits]);
            (number, &text[digits..])
        }
        [byte, rest @ ..] => (VersionPart::Byte(*byte), rest),
    }
}

/// BLS entries (`boot.systemd_boot.entries`) in systemd-boot's menu order
/// (`boot_entry_compare`): no tries left last; those with a sort-key before
/// those without, by sort-key, machine-id and version, newest first; then
/// by ID, highest first; then by tries left and done.  Without
/// `LoaderEntryDefault` or loader.conf's `default`, it boots the first.
pub fn bls_sorted(entries: &[Value]) -> Vec<&Value> {
    let mut menu: Vec<(MenuKey<'_>, &Value)> =
        entries.iter().map(|e| (MenuKey::of(e), e)).collect();
    menu.sort_by(|(a, _), (b, _)| a.menu_order(b));
    menu.into_iter().map(|(_, entry)| entry).collect()
}

/// What systemd-boot sorts a BLS entry by.
struct MenuKey<'a> {
    id: String,
    /// Left and done.
    tries: Option<(u64, u64)>,
    sort_key: Option<&'a str>,
    machine_id: &'a str,
    version: &'a str,
}

impl<'a> MenuKey<'a> {
    fn of(entry: &'a Value) -> Self {
        let (id, tries) = bls_counter(entry.get_str("file").unwrap_or_default());
        Self {
            id,
            tries,
            sort_key: entry.get_str("sort-key"),
            machine_id: entry.get_str("machine-id").unwrap_or_default(),
            version: entry.get_str("version").unwrap_or_default(),
        }
    }

    fn menu_order(&self, other: &Self) -> std::cmp::Ordering {
        // autorewritten
        let out_of_tries = |key: &Self| key.tries.is_some_and(|(left, _)| left == 0);
        let by_sort_key = || match (self.sort_key, other.sort_key) {
            (Some(a), Some(b)) => a
                .cmp(b)
                .then_with(|| self.machine_id.cmp(other.machine_id))
                .then_with(|| vercmp(other.version, self.version)),
            (a, b) => a.is_none().cmp(&b.is_none()),
        };
        let by_tries = || match (self.tries, other.tries) {
            (Some((left_a, done_a)), Some((left_b, done_b))) => {
                left_b.cmp(&left_a).then(done_a.cmp(&done_b))
            }
            // systemd-boot calls these equal, which orders nothing between two
            // others that differ (sort_by may panic): one with a counter
            // first, as a dump lists them.
            (a, b) => b.is_some().cmp(&a.is_some()),
        };
        out_of_tries(self)
            .cmp(&out_of_tries(other))
            .then_with(by_sort_key)
            .then_with(|| vercmp(&other.id, &self.id))
            .then_with(by_tries)
    }
}

/// For a script that says every mismatch before it fails: `err` keeps one in
/// `$errs` and counts it in `$nbad`.
const ERR_FN: &str = r#"err() { errs="${errs}transactional: $*
"; nbad=$((nbad + 1)); }"#;

/// The ID of the btrfs subvolume whose root a path is (`btrfs subvolume show`
/// refuses anything else), and whether it is one.
const SUBVOL_FNS: &str = r#"subid() { btrfs subvolume show "$1" 2>/dev/null | awk '$1 == "Subvolume" && $2 == "ID:" { print $3; exit }'; }
issub() { [ -n "$(subid "$1")" ]; }"#;

/// `check_script`'s own.  `lacks SUBVOLUME FILE`: whether SUBVOLUME, which FILE
/// boots, is one of `$old` and isn't there or is empty, which it warns of.
/// `uuids FILE`: those of its `search --fs-uuid`, `root=UUID=` and
/// `rd.luks.uuid=`.  `chk_uuids FILE`: each of them is one of `$kept`.
const CHECK_FNS: &str = r#"lacks() {
  issub "$top/$1" && [ -n "$(ls -A "$top/$1")" ] && return 1
  case $old in *" $1 "*) echo "warning: transactional: $2 boots $1, a snapshot that isn't restored" >&2 ;; *) return 1 ;; esac
}
uuids() { awk '
  $1 == "search" { for (i = 2; i < NF; i++) if ($i == "--fs-uuid" || $i == "-u") { print $NF; break } }
  { for (i = 1; i <= NF; i++) { w = $i; if (w ~ /^root=UUID=/) { sub(/^root=UUID=/, "", w); print w } else if (w ~ /^rd\.luks\.uuid=/) { sub(/^rd\.luks\.uuid=/, "", w); sub(/^luks-/, "", w); print w } } }' "$1" | sort -u; }
chk_uuids() {
  for u in $(uuids "$1"); do
    l=$(printf %s "$u" | tr A-Z a-z)
    case $kept in *" $l "*) ;; *) err "${1#$t/} names the filesystem $u, which load doesn't make" ;; esac
  done
}"#;

/// Every `rootflags=subvol=` of the BLS entry `$f`, as it is written there.
const ENTRY_SUBVOLS: &str = r#"$(awk '$1 == "options" { for (i = 2; i <= NF; i++) if ($i ~ /^rootflags=/) { r = $i; sub(/^rootflags=/, "", r); m = split(r, o, ","); for (j = 1; j <= m; j++) if (o[j] ~ /^subvol=/) { v = o[j]; sub(/^subvol=/, "", v); print v } } }' "$f")"#;

/// WORDS as one word of the shell with a space at each end, so that a `case`
/// finds one of them as `*" $x "*`.  Quoted whole: they are the dump's, and a
/// LUKS header's UUID is any text.
fn word_list(words: &[String]) -> String {
    shell_quote(&format!(" {} ", words.join(" ")))
}

/// The consistency check of a restored tree at T, its btrfs's top level
/// mounted at TOP, as a shell script.  MODE is the dump's `loader_mode`.
/// KEPT are the UUIDs load makes its filesystems and LUKS containers with:
/// every `search --fs-uuid`, `root=UUID=` and `rd.luks.uuid=` in what is
/// checked must be one of them.
///
/// GRUB: each ESP's stub grub.cfg (EFI/*/grub.cfg), the booted slot's
/// /boot/grub2/grub.cfg (which must be there), and each
/// /.snapshots/N/grub-snapshot.cfg's entries: the slot directory it names
/// has boot/grub2/grub.cfg (checked the same way) and its subvolume path
/// (`/@/.snapshots/N/snapshot`) is a subvolume.  BLS: each
/// loader/entries/*.conf on the ESP has a linux line, its linux and initrd
/// files are on the ESP, and its rootflags=subvol= is a subvolume.  One of OLD
/// (`Builder::old_slots`) that isn't there, or is empty, is only a warning.
/// Every other mismatch is said and fails the stage (the errors last, with a
/// count, so the last lines of a failure name what failed): nothing is
/// regenerated to cover it.
pub fn check_script(t: &str, top: &str, mode: &str, kept: &[String], old: &[String]) -> String {
    // autorewritten
    let kept: Vec<String> = kept.iter().map(|u| u.to_ascii_lowercase()).collect();
    format!(
        r#"t=$(readlink -f {t}) || exit 1; top={top}; kept={kept}; old={old}; errs=; nbad=0; n=0
{ERR_FN}
{SUBVOL_FNS}
{CHECK_FNS}
if [ {mode} = bls ]; then
  e=$t/boot/efi/loader/entries
  [ -d "$e" ] || err "boot/efi/loader/entries isn't on the restored ESP"
  for f in "$e"/*.conf; do
    [ -f "$f" ] || continue
    n=$((n + 1)); b=${{f##*/}}
    awk '$1 == "linux" {{ k = 1 }} END {{ exit !k }}' "$f" || err "$b: no linux line"
    for p in $(awk '$1 == "linux" || $1 == "initrd" {{ print $2 }}' "$f"); do
      [ -f "$t/boot/efi$p" ] || err "$b: $p isn't on the restored ESP"
    done
    for s in {ENTRY_SUBVOLS}; do
      lacks "${{s#/}}" "$b" || issub "$top/${{s#/}}" || err "$b: rootflags=subvol=$s isn't a subvolume of the restored filesystem"
    done
    chk_uuids "$f"
  done
  [ "$n" -gt 0 ] || err "no BLS entry in boot/efi/loader/entries"
else
  for s in "$t"/boot/efi/EFI/*/grub.cfg; do [ -f "$s" ] && chk_uuids "$s"; done
  g=$t/boot/grub2/grub.cfg
  if [ -f "$g" ]; then chk_uuids "$g"; else err "boot/grub2/grub.cfg isn't in the restored root"; fi
  for c in "$t"/.snapshots/*/grub-snapshot.cfg; do
    [ -f "$c" ] || continue
    awk -F'"' '$1 ~ /^[[:space:]]*menuentry[[:space:]]/ && NF >= 7 {{ print $4; print $6 }}' "$c" > {RUN_DIR}/grub-snapshot.list || exit 1
    while read -r dir && read -r sub; do
      n=$((n + 1))
      ! lacks "${{sub#/}}" "${{c#$t/}}" || continue
      if [ -f "$t$dir/boot/grub2/grub.cfg" ]; then chk_uuids "$t$dir/boot/grub2/grub.cfg"; else err "${{c#$t/}}: $dir/boot/grub2/grub.cfg isn't in the restored tree"; fi
      issub "$top$sub" || err "${{c#$t/}}: $sub isn't a subvolume of the restored filesystem"
    done < {RUN_DIR}/grub-snapshot.list
  done
fi
[ -z "$errs" ] || {{ printf %s "$errs" >&2; echo "transactional: $nbad mismatches in the restored boot configuration: nothing is regenerated in a snapshot, so the backup's own files must lead to the restored kernels and subvolumes" >&2; exit 1; }}
echo "transactional: {mode}: $n snapshot entries lead to restored kernels and subvolumes; every filesystem UUID named is one load made"
"#,
        t = shell_quote(t),
        top = shell_quote(top),
        kept = word_list(&kept),
        old = word_list(old),
        mode = shell_quote(mode),
    )
}

/// BLS, after `check_script`: in the restored tree at T (its btrfs's top
/// level at TOP), some loader entry boots DEFAULT (the source's default
/// slot, a path from the top level), told by its rootflags=subvol= so
/// whatever boot counter systemd-boot left in its name (`ID+LEFT-DONE.conf`
/// is the entry `ID`); and an entry whose linux is sdbootutil's
/// `/DIR/KVER/linux-HASH` has KVER's modules in the slot it boots
/// (usr/lib/modules/KVER), so the ESP's kernel is that slot's.  No entry
/// for BOOTED (when it isn't DEFAULT) is said, not a mismatch: the restored
/// machine boots DEFAULT.  `root=/dev/mapper/NAME` beside `root=UUID=` (as
/// sdbootutil writes on Aeon) is fine.  An entry for one of OLD that isn't
/// there is `check_script`'s warning, no more.  Mismatches fail the stage, the
/// errors last with a count, as `check_script`'s.
pub fn bls_slots_script(t: &str, top: &str, default: &str, booted: &str, old: &[String]) -> String {
    // autorewritten
    format!(
        r#"t=$(readlink -f {t}) || exit 1; top={top}; def={default}; boot={booted}; old={old}; errs=; nbad=0; has_def=; has_boot=
{ERR_FN}
for f in "$t"/boot/efi/loader/entries/*.conf; do
  [ -f "$f" ] || continue
  b=${{f##*/}}
  id=$(printf %s "$b" | sed -e 's/[.]conf$//' -e 's/+[0-9][0-9]*\(-[0-9][0-9]*\)\{{0,1\}}$//')
  kvs=$(awk '$1 == "linux" {{ m = split($2, c, "/"); if (m == 4 && c[1] == "" && c[4] ~ /^linux-/) print c[3] }}' "$f")
  for s in {ENTRY_SUBVOLS}; do
    s=${{s#/}}; s=${{s%/}}
    [ "$s" != "$def" ] || has_def="$has_def $id"
    [ "$s" != "$boot" ] || has_boot="$has_boot $id"
    case $old in *" $s "*) [ -n "$(ls -A "$top/$s" 2>/dev/null)" ] || continue ;; esac
    for kv in $kvs; do
      [ -d "$top/$s/usr/lib/modules/$kv" ] || err "$b: its kernel is $kv (linux /.../$kv/linux-*), and $s has no usr/lib/modules/$kv: the ESP's kernel isn't that slot's"
    done
  done
done
if [ -n "$def" ]; then
  if [ -n "$has_def" ]; then echo "transactional: bls: the default slot $def is booted by$has_def"; else err "no BLS entry on the restored ESP boots the default slot $def (no rootflags=subvol= names it): nothing is regenerated, so the restored machine couldn't boot it"; fi
fi
if [ -n "$boot" ] && [ "$boot" != "$def" ] && [ -z "$has_boot" ]; then echo "transactional: bls: no BLS entry on the restored ESP boots $boot, the slot the source had booted; the restored machine boots the default, $def" >&2; fi
[ -z "$errs" ] || {{ printf %s "$errs" >&2; echo "transactional: $nbad mismatches between the restored BLS entries and slots: nothing is regenerated, so the entries must boot the default slot, each with its own kernel's modules" >&2; exit 1; }}
echo "transactional: bls: each entry's kernel has its modules in the slot it boots"
"#,
        t = shell_quote(t),
        top = shell_quote(top),
        default = shell_quote(default.trim_matches('/')),
        booted = shell_quote(booted.trim_matches('/')),
        old = word_list(old),
    )
}

/// health-checker's state in the restored tree at T (its btrfs's top level
/// at TOP), as a shell script: `LAST_WORKING_BTRFS_ID` set to the ID that
/// `LAST_WORKING_SNAPSHOT`'s path has here, read back with `btrfs subvolume
/// show`; every other byte of the file kept, and its inode, label and
/// times.  A path that isn't a subvolume here fails the stage: `rollback()`
/// would set a wrong default.
///
/// It is written in place, so a stop can leave it cut short or with a new
/// time.  A copy of it as restored is kept until it is whole (load/kept.rs),
/// and a run after a stop makes it from that.  But only where the file is
/// what a stop can have left: the copy or its beginning, whatever the ID.
/// Any other is another /var's, or was changed since: the step fails and
/// names the copy, which may be the only good one, and leaves both.  Nor
/// does it go on with a copy that isn't whole.
pub fn hc_script(t: &str, top: &str) -> String {
    // autorewritten
    use crate::transactional::HC_STATE;
    let copy = super::kept::health_check();
    format!(
        r#"f={f}; top={top}
{SUBVOL_FNS}
[ -f "$f" ] || {{ echo "transactional: {HC_STATE} isn't in the restored /var" >&2; exit 1; }}
o=$f; noid() {{ sed 's/^LAST_WORKING_BTRFS_ID=.*/LAST_WORKING_BTRFS_ID=/' "$1"; }}
if [ -e {copy} ] || [ -L {copy} ]; then
  [ -f {copy} ] && [ ! -L {copy} ] && grep -q '^LAST_WORKING_SNAPSHOT=.' {copy} || {{ echo "transactional: {copy}, where an earlier run kept a copy of {HC_STATE}, isn't whole or isn't a file: nothing is changed. Restore again (--only restore, then --only boot), or, if {HC_STATE} in the restored system is right, run rm -rf {copy}, then this again" >&2; exit 1; }}
  a=$(noid {copy}) && b=$(noid "$f") || exit 1
  case $a in
  "$b"*) o={copy}; echo "transactional: {HC_STATE}: an earlier run stopped while it changed it: made again from the copy kept then" ;;
  *) echo "transactional: {HC_STATE} isn't the file that an earlier run was changing when it stopped: another /var is mounted, or the file was changed since. Nothing is changed. Mount the right /var, or, if this file is right, remove {copy}, the copy of the other as restored; then run this again. Or restore again (--only restore, then --only boot)" >&2; exit 1 ;;
  esac
fi
p=$(sed -n 's/^LAST_WORKING_SNAPSHOT=//p' "$o" | tail -n 1); p=${{p#\"}}; p=${{p%\"}}; p=${{p#\'}}; p=${{p%\'}}
[ -n "$p" ] || {{ echo "transactional: {HC_STATE} has no LAST_WORKING_SNAPSHOT" >&2; exit 1; }}
old=$(sed -n 's/^LAST_WORKING_BTRFS_ID=//p' "$o" | tail -n 1)
new=$(subid "$top/${{p#/}}")
[ -n "$new" ] || {{ echo "transactional: {HC_STATE}'s LAST_WORKING_SNAPSHOT=$p isn't a subvolume of the restored filesystem: health-checker's rollback would set a default that isn't there" >&2; exit 1; }}
if [ "$o" = "$f" ]; then
  if [ "$old" = "$new" ]; then rm -f {copy}.new; echo "transactional: {HC_STATE}: LAST_WORKING_BTRFS_ID=$new is $p's ID here too; kept"; exit 0; fi
  cat "$f" > {copy}.new && touch -r "$f" {copy}.new && mv {copy}.new {copy} || exit 1
fi
sed "s/^LAST_WORKING_BTRFS_ID=.*/LAST_WORKING_BTRFS_ID=$new/" {copy} > "$f" && touch -m -r {copy} "$f" && rm -f {copy} || exit 1
echo "transactional: {HC_STATE}: LAST_WORKING_BTRFS_ID $old -> $new ($p's ID here)"
"#,
        f = shell_quote(&format!("{t}{HC_STATE}")),
        top = shell_quote(top),
    )
}

/// `python3 -c MP_LABEL_PY SLOT TARGET MOUNT_POINT...`: the `SELinux` label
/// of each fstab mount point in the booted slot SLOT (its directory under
/// the btrfs top level, where nothing is mounted on it), when it has none.
/// The backup holds that slot through `/`, where the mounts hide those
/// directories: load made them, unlabelled, and a boot of the slot from
/// GRUB's snapshot menu then hit AVC denials on them (systemd-sysctl's
/// getattr of /var, run aeon1c).  The label is the same directory's in
/// another slot (restored through /.snapshots, with its own), else the
/// mounted file system's root's at TARGET.  Nothing when the slot's root
/// itself has none (no `SELinux`).
pub const MP_LABEL_PY: &str = r#"import glob, os, re, sys
slot, t, mps = sys.argv[1], sys.argv[2], sys.argv[3:]
K = "security.selinux"
def get(p):
    try:
        return os.getxattr(p, K, follow_symlinks=False)
    except OSError:
        return None
if get(slot) is None:
    print("transactional: the booted slot's root has no SELinux label: its mount points are left as they are")
    sys.exit(0)
others = re.sub(r"/[0-9]+/snapshot$", "/*/snapshot", slot)
n = 0
for m in mps:
    d = slot + m
    if not os.path.isdir(d) or os.path.islink(d) or get(d) is not None:
        continue
    src = next((o for o in sorted(glob.glob(others + m)) if o != d and os.path.isdir(o) and get(o) is not None), None)
    if src is None and get(t + m) is not None:
        src = t + m
    if src is None:
        print(f"transactional: {m} in the booted slot has no label, and no other slot or mount has one for it")
        continue
    os.setxattr(d, K, get(src), follow_symlinks=False)
    n += 1
    print(f"transactional: {m} in the booted slot (a mount point load made) labelled {get(src).decode(errors='replace').rstrip(chr(0))}, as {src}")
print(f"transactional: {n} of the booted slot's mount points labelled")
"#;

impl Builder<'_> {
    /// The UUIDs load makes filesystems and LUKS containers with: every
    /// content's, and each btrfs's.
    fn kept_uuids(&self) -> Vec<String> {
        let contents = all_devices(&self.layout.v).filter_map(|d| d.str_at(&["content", "uuid"]));
        let btrfs = self.layout.arr(&["storage", "btrfs"]).iter();
        let uuids: BTreeSet<String> = contents
            .chain(btrfs.filter_map(|fs| fs.get_str("uuid")))
            .map(str::to_ascii_lowercase)
            .collect();
        uuids.into_iter().collect()
    }

    /// The ID the subvolume PATH (from the top level) of the btrfs UUID
    /// gets here: a shared snapshot's (or its child's) planned one, else
    /// the source's, which format keeps.  None when it isn't in the layout.
    fn planned_id(&self, uuid: &str, path: &str) -> Option<u64> {
        // autorewritten
        let path = path.trim_matches('/');
        let is_it = |subvolume: &&Value| {
            subvolume
                .get_str("path")
                .is_some_and(|p| p.trim_start_matches("<FS_TREE>/").trim_matches('/') == path)
        };
        let planned = self.btrfs.get(uuid).and_then(|p| p.new_id_of_path(path));
        planned.or_else(|| {
            let mut all = self.layout.arr(&["storage", "btrfs"]).iter();
            let fs = all.find(|fs| fs.get_str("uuid") == Some(uuid))?;
            let subvolume = fs.arr_at(&["subvolumes"]).iter().find(is_it)?;
            subvolume.get_u64("id")
        })
    }

    /// The snapshots of the btrfs UUID that the restore stage may go on without:
    /// a boot entry for one that isn't there starts nothing, and that is all.
    fn old_slots(&self, uuid: &str) -> Vec<String> {
        // autorewritten
        let is_it = |u: &str| u.eq_ignore_ascii_case(uuid);
        let mut all = self.layout.arr(&["storage", "btrfs"]).iter();
        let fs = all.find(|fs| fs.get_str("uuid").is_some_and(is_it));
        let plan = self.btrfs.iter().find(|(u, _)| is_it(u));
        let (Some(fs), Some((_, plan))) = (fs, plan) else {
            return Vec::new();
        };
        let live = self.live_shared(fs, plan);
        let shared = plan.shared.iter().map(|snapshot| &snapshot.path);
        shared.filter(|p| !live.contains(*p)).cloned().collect()
    }

    /// What load doesn't restore on a transactional system (problems), and
    /// what the plan should say (notes).
    fn transactional_problems(&mut self, x: &Value) {
        // autorewritten
        let uuid = x.get_str("filesystem").unwrap_or_default();
        let mode = x.get_str("loader_mode").unwrap_or_default();
        self.unsupported(x, uuid, mode);
        self.notes.push("transactional-update: nothing is regenerated in a snapshot (no grub2-mkconfig, grub2-install, shim-install, dracut, sdbootutil, relabel of the root, or chroot): the ESP, every slot's /boot and GRUB's or the BLS entries' files are the restored ones, checked instead".into());
        self.pending_update_note(x);
        let health = x.get("health_check_state").filter(|v| !v.is_null());
        self.health_check_notes(health, uuid, mode);
        if mode == "bls" {
            self.bls_problems(x, uuid);
        }
        self.fde_notes(x);

        let its_state = match health {
            Some(_) => format!(
                "{} (its ID, if it changed) and ",
                crate::transactional::HC_STATE
            ),
            None => String::new(),
        };
        self.notes.push(format!("transactional-update: what the boot stage writes into the restored root: {its_state}/var/log/bko-holt (this restore's log), both in @/var; nothing in a snapshot or its /etc, whose fstab is the restored one (the target's layout is the source's)"));
    }

    /// The problems with the system as a whole, whatever its slots hold: its
    /// /etc, a --reformat, its filesystem UUID, its loader MODE and the
    /// filesystems that grub.cfg looks for.
    fn unsupported(&mut self, x: &Value, uuid: &str, mode: &str) {
        // autorewritten
        match x.get_str("etc").unwrap_or("unknown") {
            "subvolume" => {}
            "overlay" => self.problems.push("transactional-update: /etc is an overlay (a system from before transactional-update 5.0, with /var/lib/overlay): bko-holt load restores only systems whose /etc is a subvolume in each snapshot (docs/design/aeon.md, decision 6)".into()),
            other => self.problems.push(format!("transactional-update: the booted slot has no /etc subvolume nested in it (/etc: {other}), which bko-holt load doesn't know how to restore")),
        }
        if !self.opts.reformats.is_empty() {
            self.problems.push("transactional-update: --reformat would rewrite /etc/fstab and the kernel command lines inside read-only snapshots, and drop the snapshots that are the system; not supported".into());
        }
        let layout = self.layout;
        let mut btrfs = layout.arr(&["storage", "btrfs"]).iter();
        if !btrfs.any(|fs| fs.get_str("uuid") == Some(uuid)) {
            self.problems.push(format!(
                "transactional-update: the root filesystem {uuid} isn't one of the layout's btrfs"
            ));
        }
        if !matches!(mode, "grub" | "bls") {
            self.problems.push(format!(
                "transactional-update: loader mode {mode:?}, not grub or bls"
            ));
        }
        if mode == "grub" {
            // The dump's own GRUB config: its searches name filesystems load
            // keeps (the boot stage checks the restored files again).
            let kept = self.kept_uuids();
            let searched = layout.arr(&["boot", "grub", "grub_cfg", "search_uuids"]);
            for u in searched.iter().filter_map(Value::as_str) {
                if !kept.contains(&u.to_ascii_lowercase()) {
                    self.problems.push(format!("transactional-update: grub.cfg searches for the filesystem {u}, which no filesystem in the layout has; nothing is regenerated, so the restored GRUB couldn't find it"));
                }
            }
        }
    }

    /// A pending update: the default isn't the booted slot.
    fn pending_update_note(&mut self, x: &Value) {
        // autorewritten
        let path = |slot: &str| x.str_at(&[slot, "path"]);
        let number = |slot: &str| {
            x.u64_at(&[slot, "snapshot"])
                .map_or_else(|| "?".to_string(), |n| n.to_string())
        };
        let (Some(booted), Some(default)) = (path("booted"), path("default")) else {
            return;
        };
        if booted != default {
            self.notes.push(format!(
                "transactional-update: an update was pending on the source: its default is snapshot {} ({default}), not the booted {} ({booted}); the backup's / is {booted}, and the restored machine boots {default}, as the source's next boot would have, and health-checker judges it",
                number("default"),
                number("booted")
            ));
        }
    }

    /// The subvolume ID in health-checker's STATE, which the boot stage sets
    /// from the path beside it (`hc_script`); without one, why there is nothing
    /// to set.
    fn health_check_notes(&mut self, state: Option<&Value>, uuid: &str, mode: &str) {
        // autorewritten
        use crate::transactional::HC_STATE;
        let Some(state) = state else {
            match mode {
                "grub" => self.notes.push(format!("health-checker: the source has no {HC_STATE}, so there is no subvolume ID to rewrite")),
                "bls" => self.notes.push(format!("health-checker: on the BLS path (systemd-boot with sdbootutil) the source has no {HC_STATE} and keeps no subvolume IDs: its verdicts are systemd-bless-boot's boot counters in the entries' names and sdbootutil's default entry, which come back as they were; nothing to rewrite")),
                _ => {}
            }
            return;
        };
        let old = match state.get_u64("last_working_btrfs_id") {
            Some(id) => id.to_string(),
            None => state
                .get_str("last_working_btrfs_id_raw")
                .unwrap_or("none")
                .to_string(),
        };
        let Some(path) = state.get_str("last_working_snapshot") else {
            self.problems.push(format!("health-checker: {HC_STATE} has no LAST_WORKING_SNAPSHOT to rewrite its LAST_WORKING_BTRFS_ID={old} from"));
            return;
        };
        match self.planned_id(uuid, path) {
            // As text: the file's own "0269" isn't what the boot stage writes.
            Some(new) if new.to_string() == old => self.notes.push(format!("health-checker: {HC_STATE}'s LAST_WORKING_BTRFS_ID={old} names {path} (LAST_WORKING_SNAPSHOT); that subvolume is ID {new} here too, as planned: the boot stage reads it back with btrfs subvolume show and keeps the file as it is unless the ID differs")),
            Some(new) => self.notes.push(format!("health-checker: {HC_STATE}'s LAST_WORKING_BTRFS_ID={old} names {path} (LAST_WORKING_SNAPSHOT), which is ID {new} here, as planned: the boot stage rewrites the ID from the path, read back with btrfs subvolume show ({old} -> {new}), and keeps the rest of the file byte for byte")),
            None => self.problems.push(format!("health-checker: {HC_STATE}'s LAST_WORKING_SNAPSHOT={path} isn't a subvolume in the layout: its LAST_WORKING_BTRFS_ID={old} can't be made to name it, and its rollback would set a wrong default")),
        }
    }

    /// Aeon's LUKS2 (docs/design/aeon.md, Decision 4): a container with
    /// systemd-cryptenroll's TPM2 or recovery-key token.  What comes back
    /// depends on whether the dump kept its header (`crate::luksheader`,
    /// `dump --keep-luks-header DEV`): notes only, nothing written.
    fn fde_notes(&mut self, x: &Value) {
        // autorewritten
        use crate::transactional::FDE_TOOLS;
        let layout = self.layout;
        let mut any = false;
        for device in all_devices(&layout.v) {
            if device.str_at(&["content", "type"]) != Some("crypto_LUKS") {
                continue;
            }
            let has_token = |kind: &str| {
                let mut tokens = device.arr_at(&["content", "tokens"]).iter();
                tokens.any(|token| token.get_str("type") == Some(kind))
            };
            let tpm2 = has_token("systemd-tpm2");
            let (has, lost, enroll) = match (tpm2, has_token("systemd-recovery")) {
                (true, true) => (
                    "a systemd-tpm2 token and a systemd-recovery one",
                    "TPM2 unlocking and the recovery key are",
                    "`sdbootutil enroll --method=tpm2` (and `--method=recovery-key`) is",
                ),
                (true, false) => (
                    "a systemd-tpm2 token",
                    "TPM2 unlocking is",
                    "`sdbootutil enroll --method=tpm2` is",
                ),
                (false, true) => (
                    "a systemd-recovery token",
                    "the recovery key is",
                    "`sdbootutil enroll --method=recovery-key` is",
                ),
                (false, false) => continue,
            };
            any = true;

            let dev = device.get_str("name").unwrap_or_default();
            let label = match device.str_at(&["content", "label"]) {
                Some(label) => format!(" ({label})"),
                None => String::new(),
            };
            // What --key-file calls it: the name it was opened as.
            let open_as = layout
                .arr(&["storage", "dm_devices"])
                .iter()
                .find(|dm| {
                    let mut slaves = dm.arr_at(&["slaves"]).iter();
                    slaves.any(|slave| slave.as_str() == Some(dev))
                })
                .and_then(|dm| dm.str_at(&["dm", "dm_name"]))
                .unwrap_or(dev);
            let note = if crate::luksheader::kept(&layout.v, dev).is_none() {
                format!(
                    "LUKS2 on {dev}{label} has {has}, and the dump didn't keep its header (dump's default): load makes a new one (the same UUID, label and cipher), so {lost} not restored, and the passphrase load gives it (--key-file {open_as}=FILE, or typed) is its only key until {enroll} run on the restored system; to keep them, dump with --keep-luks-header {dev}"
                )
            } else {
                let sealed = if tpm2 {
                    let pcrs = match x.get_str("fde_seal_pcr_list") {
                        Some(list) => format!("PCRs {list}, FDE_SEAL_PCR_LIST in {FDE_TOOLS}"),
                        None => format!("the PCRs {FDE_TOOLS} names"),
                    };
                    format!(
                        " The TPM2 token is sealed to the source machine's TPM (systemd-pcrlock; {pcrs}): on a new machine, or after a change in the measured boot chain (PCR 5 measures the partition table), it doesn't unseal, and the restored system asks for the recovery key (or a passphrase slot's) until it is enrolled again: `sdbootutil unenroll --method=tpm2`, then `sdbootutil enroll --method=tpm2`."
                    )
                } else {
                    String::new()
                };
                format!(
                    "LUKS2 on {dev}{label} has {has}, and the dump kept its header: the restored disk has the source's LUKS2 header, its volume key, recovery keyslot and tokens.{sealed} load's --key-file {open_as}=FILE opens it with a key it already has: the recovery key as typed (its dashes too), without a newline"
                )
            };
            self.notes.push(note);
        }
        if any {
            self.notes.push(format!("fde-tools and sdbootutil: {FDE_TOOLS} and /etc/kernel/cmdline, entry-token and tries come back as they were, in the slots' /etc, and nothing rewrites them: a re-enrolment takes the source's choices"));
        }
    }

    /// BLS (systemd-boot with sdbootutil's per-snapshot entries, Aeon's),
    /// from the dump's entries and ESP files: nothing is regenerated, so the
    /// default slot must have an entry, and every entry's kernel and initrd
    /// must be on the ESP and its slot in the layout (problems); the booted
    /// slot without one, boot counters and the default systemd-boot picks on
    /// a new machine (notes).
    fn bls_problems(&mut self, x: &Value, uuid: &str) {
        // autorewritten
        let layout = self.layout;
        let entries = layout.arr(&["boot", "systemd_boot", "entries"]);
        if entries.is_empty() {
            self.problems.push("transactional-update (BLS): the dump has no loader entry (boot.systemd_boot.entries): nothing is regenerated (no sdbootutil), so the restored machine would have nothing to boot".into());
            return;
        }

        // In lower case: FAT finds a file by its name in any.
        let esps = layout.arr(&["boot", "esps"]).iter();
        let on_esp: BTreeSet<String> = esps
            .flat_map(|esp| esp.arr_at(&["contents", "files"]))
            .filter_map(|file| file.get_str("path"))
            .map(str::to_ascii_lowercase)
            .collect();
        for entry in entries {
            self.bls_entry_problems(entry, &on_esp, uuid);
        }

        let slot = |k| x.str_at(&[k, "path"]).map(|p| p.trim_matches('/'));
        let (default, booted) = (slot("default"), slot("booted"));
        let entries_of = |slot: Option<&str>| -> Vec<&str> {
            let boots_it = |e: &&Value| Self::slot_of(e).as_deref() == slot;
            let its = entries.iter().filter(boots_it);
            its.filter_map(|e| e.get_str("file")).collect()
        };
        let default_entries = entries_of(default);
        if let Some(d) = default {
            if default_entries.is_empty() {
                self.problems.push(format!("transactional-update (BLS): no loader entry boots the default slot, snapshot {} ({d}; no rootflags=subvol= names it): nothing is regenerated (no sdbootutil), so the restored machine couldn't boot it", Self::snapshot_number(d)));
            }
        }
        if let Some(b) = booted {
            if booted != default && entries_of(booted).is_empty() {
                self.notes.push(format!("transactional-update (BLS): no loader entry boots snapshot {} ({b}), the slot the source had booted, so it isn't in the restored machine's boot menu either; the restored machine boots the default", Self::snapshot_number(b)));
            }
        }

        let counted: Vec<String> = entries
            .iter()
            .filter_map(|e| {
                let file = e.get_str("file")?;
                let (left, done) = bls_counter(file).1?;
                Some(format!("{file} ({left} tries left, {done} done)"))
            })
            .collect();
        if !counted.is_empty() {
            self.notes.push(format!(
                "systemd-boot's boot counting: {} come back as restored, the counters in their names: systemd-boot counts a try down at each boot of one on the restored machine, and systemd-bless-boot renames it without the counter once a boot of it is good (an entry with +0 tries left is tried last, as bad)",
                counted.join(", ")
            ));
        }
        let out_of_tries = |file: &&&str| matches!(bls_counter(file).1, Some((0, _)));
        if let Some(bad) = default_entries.iter().find(out_of_tries) {
            self.notes.push(format!("systemd-boot: the default slot's entry {bad} has no tries left (systemd-boot found its boots bad on the source): it sorts it last and boots another first, as the source would have"));
        }
        if layout.uefi() {
            self.loader_entry_default_note(bls_sorted(entries)[0], default);
        }
    }

    /// The slot that ENTRY boots.
    fn slot_of(entry: &Value) -> Option<String> {
        entry_slot(entry.get_str("options")?)
    }

    /// The number of snapper's snapshot at PATH, for the plan's text.
    fn snapshot_number(path: &str) -> String {
        crate::load::shared::snapper_slot(path).map_or_else(|| "?".into(), |(_, n)| n.to_string())
    }

    /// What ENTRY needs to boot and the restore won't have: its kernel and
    /// initrds among `ON_ESP`, the ESP's files, and its slot in the layout.
    fn bls_entry_problems(&mut self, entry: &Value, on_esp: &BTreeSet<String>, uuid: &str) {
        // autorewritten
        let file = entry.get_str("file").unwrap_or_default();
        let linux = entry.get_str("linux");
        if linux.is_none() {
            self.problems.push(format!("transactional-update (BLS): {file} has no linux line, which the boot stage's check refuses"));
        }
        // Every initrd line (initrds, when the entry has several; an
        // older dump has only the last one's, initrd).
        let initrds: Vec<&str> = match entry.get_arr("initrds") {
            Some(all) => all.iter().filter_map(Value::as_str).collect(),
            None => entry.get_str("initrd").into_iter().collect(),
        };
        let linux = linux.into_iter().map(|p| ("linux", p));
        for (line, p) in linux.chain(initrds.into_iter().map(|p| ("initrd", p))) {
            if !on_esp.contains(&p.trim_start_matches('/').to_ascii_lowercase()) {
                self.problems.push(format!("transactional-update (BLS): {file}'s {line} {p} isn't on the source's ESP (boot.esps' files): nothing is regenerated, so the restored entry would boot nothing"));
            }
        }
        match Self::slot_of(entry) {
            None => self.problems.push(format!("transactional-update (BLS): {file} has no rootflags=subvol= to tell its slot by")),
            Some(p) if self.planned_id(uuid, &p).is_none() => self.problems.push(format!("transactional-update (BLS): {file} boots rootflags=subvol={p}, which isn't a subvolume in the layout")),
            Some(_) => {}
        }
    }

    /// The default systemd-boot boots: `LoaderEntryDefault` (an EFI
    /// variable, which sdbootutil set-default-snapshot sets), else
    /// loader.conf's default, else FIRST, the first entry in its order.
    /// DEFAULT is the default slot, which that one may not boot.
    fn loader_entry_default_note(&mut self, first: &Value, default: Option<&str>) {
        // autorewritten
        let layout = self.layout;
        let set = layout.str_at(&["boot", "efi", "loader_interface", "loader_entry_default"]);
        let source = match set {
            Some(id) => format!("the source's is {id}"),
            None => "the source had none set".into(),
        };
        let conf = layout.str_at(&["boot", "systemd_boot", "loader_conf", "default"]);
        let file = first.get_str("file").unwrap_or_default();
        let without_it = match (conf, Self::slot_of(first).as_deref()) {
            (Some(name), _) => format!("loader.conf's `default {name}` (restored) picks the entry"),
            (None, Some(p)) if default == Some(p) => format!(
                "it boots the entry it sorts first, {file}, which boots the default slot (snapshot {}), as on the source",
                Self::snapshot_number(p)
            ),
            (None, p) => {
                let p = p.unwrap_or_default();
                let fix = default.map(|d| format!(": `sdbootutil set-default-snapshot {}` on the restored machine puts it right", Self::snapshot_number(d)));
                format!(
                    "it boots the entry it sorts first, {file}, which boots snapshot {} ({p}), not the default slot{}",
                    Self::snapshot_number(p),
                    fix.unwrap_or_default()
                )
            }
        };
        self.notes.push(format!("systemd-boot (sdbootutil): its default entry is the EFI variable LoaderEntryDefault ({source}), which `sdbootutil set-default-snapshot` sets and load doesn't restore; the same machine's firmware keeps it, but on a new machine (or any whose NVRAM lacks it; --no-nvram writes none either) {without_it}"));
    }

    /// The boot stage on a transactional-update system (docs/design/aeon.md,
    /// "The transactional arm").
    pub(crate) fn transactional_boot(&mut self, x: &Value) -> Vec<Cmd> {
        // autorewritten
        self.transactional_problems(x);
        let t = &self.opts.target;
        let uuid = x.get_str("filesystem").unwrap_or_default();
        // (One that the dump lacks is a problem already; GRUB's check will do.)
        let mode = x.get_str("loader_mode").unwrap_or("grub");
        let mut out = vec![Cmd::note(format!(
            "refuses to start unless {t}/etc/fstab is the restored system's (its / matches the layout's)"
        ))];
        out.extend(self.restored_key_files(t));
        out.push(self.atimes_cmd(t, "if-missing"));
        out.push(Cmd::note("transactional-update: no initramfs, grub2-mkconfig, grub2-install, shim-install, sdbootutil or relabel of the root, and no chroot"));

        let is_it = |u: &str| u.eq_ignore_ascii_case(uuid);
        let mut btrfs = self.layout.arr(&["storage", "btrfs"]).iter();
        let fs = btrfs.find(|fs| fs.get_str("uuid").is_some_and(is_it));
        let Some(dev) = self.btrfs_dev(uuid, fs) else {
            // (It has said why: a problem.)
            return out;
        };
        let top = btrfs_top(uuid);
        out.push(Cmd::new(&["mkdir", "-p", &top]));
        let mount = [
            "mount",
            "-t",
            "btrfs",
            "-o",
            "subvolid=5,noatime",
            &dev,
            &top,
        ];
        out.push(Cmd::new(&mount).why(format!(
            "btrfs {uuid}: its subvolumes, by path, for the checks and health-checker's ID"
        )));
        out.extend(self.slot_checks(x, uuid, mode, &top));
        if x.get("health_check_state").is_some_and(|v| !v.is_null()) {
            out.push(Cmd::new(&["sh", "-c", &hc_script(t, &top)]).why("health-checker's LAST_WORKING_BTRFS_ID, from LAST_WORKING_SNAPSHOT's path: the ID its rollback sets as the default"));
        }
        out.extend(self.slot_label_cmd(&top));
        out.push(Cmd::new(&["umount", &top]));

        out.extend(self.source_bios_grub());
        if self.layout.uefi() && !self.opts.no_nvram {
            out.extend(self.efi_entries());
        }
        let logs = format!("{t}/var/log");
        let log = format!("{logs}/bko-holt");
        out.push(log_copy(t, &log).why("this restore's log, on the restored system (in @/var)"));
        let label = [
            "python3",
            "-c",
            super::ostree::LABEL_PY,
            "security.selinux",
            &logs,
            &log,
            t,
        ];
        out.push(Cmd::new(&label).why("the log's SELinux label: /var/log's (every other file kept its own from the backup; nothing in a snapshot is relabelled)"));
        out.extend(self.boot_tail(t));
        out
    }

    /// The restored files checked against the btrfs UUID, its top level at TOP:
    /// they lead to kernels and slots that are there.
    fn slot_checks(&self, x: &Value, uuid: &str, mode: &str, top: &str) -> Vec<Cmd> {
        // autorewritten
        let t = &self.opts.target;
        let (kept, old) = (self.kept_uuids(), self.old_slots(uuid));
        let check = Cmd::new(&["sh", "-c", &check_script(t, top, mode, &kept, &old)]).warns();
        if mode != "bls" {
            return vec![check.why("the ESP's stub, the booted slot's grub.cfg and each grub-snapshot.cfg lead to restored kernels and subvolumes, and every filesystem UUID they name is one load made")];
        }
        let slot = |which: &str| x.str_at(&[which, "path"]).unwrap_or_default();
        let slots = bls_slots_script(t, top, slot("default"), slot("booted"), &old);
        vec![
            check.why("each BLS entry's kernel, initrd and rootflags=subvol= are in the restored tree, and every filesystem UUID it names is one load made"),
            Cmd::new(&["sh", "-c", &slots]).warns().why("an entry boots the default slot (whatever its boot counter), and each entry's kernel has its modules in the slot it boots"),
        ]
    }

    /// The booted slot's fstab mount points, under its mounts, labelled
    /// (`MP_LABEL_PY`), if it has any.
    fn slot_label_cmd(&self, top: &str) -> Option<Cmd> {
        // autorewritten
        let slot = format!("{top}/{}", booted_root(&self.layout.v)?);
        let mount_points: BTreeSet<&str> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|line| {
                let options = line.get_str("options").unwrap_or_default();
                let kind = line.get_str("type");
                kind.is_some_and(|k| k != "swap" && k != "none")
                    && options.split(',').all(|o| o != "bind")
            })
            .filter_map(|line| line.get_str("file"))
            .filter(|file| file.starts_with('/') && *file != "/")
            .collect();
        if mount_points.is_empty() {
            return None;
        }
        let mut argv = vec!["python3", "-c", MP_LABEL_PY, &slot, &self.opts.target];
        argv.extend(mount_points);
        Some(Cmd::new(&argv).why("the SELinux label of each mount point in the booted slot, which the backup's / hides under its mounts and load made bare: another slot's, else the mounted file system's root's"))
    }

    /// A disk that boots by BIOS too (`MicroOS`'s kvm-and-xen image: GRUB's
    /// core in the BIOS boot partition, boot.img in the MBR), which the
    /// archive doesn't hold.  The source's own images are in the restored
    /// /boot/grub2/i386-pc (the writable @/boot/grub2/i386-pc, not a
    /// snapshot), as grub2-install left them, and grub2-bios-setup writes
    /// them to the new disk, patching their sector addresses, as for Guix
    /// System: the source's own grub2-bios-setup (its GRUB's version) run
    /// from the restored tree by its own dynamic loader and libraries,
    /// without a chroot, else the rescue system's.  It reads the images
    /// and writes the disk's boot areas only; nothing in the target.
    fn source_bios_grub(&mut self) -> Vec<Cmd> {
        // autorewritten
        let images = format!("{}/i386-pc", self.grub_dir());
        let t = shell_quote(&self.opts.target);
        let dir = shell_quote(&format!("{}{images}", self.opts.target));
        let setup_on = |disk: String| {
            let script = format!(
                r#"d={dir}; t={t}; [ -f "$d/boot.img" ] && [ -f "$d/core.img" ] || {{ echo "transactional: $d has no boot.img or core.img (the source's, restored with @/boot/grub2/i386-pc) to write to {disk}" >&2; exit 1; }}
l=; for x in "$t/usr/lib64/ld-linux-x86-64.so.2" "$t/lib64/ld-linux-x86-64.so.2"; do [ -x "$x" ] && l=$x && break; done
if [ -n "$l" ] && [ -x "$t/usr/sbin/grub2-bios-setup" ]; then echo "the source's grub2-bios-setup ($($l --library-path "$t/usr/lib64:$t/lib64" "$t/usr/sbin/grub2-bios-setup" --version 2>&1))"; "$l" --library-path "$t/usr/lib64:$t/lib64" "$t/usr/sbin/grub2-bios-setup" --directory="$d" {disk}
elif command -v grub-bios-setup >/dev/null; then echo "the rescue system's grub-bios-setup"; grub-bios-setup --directory="$d" {disk}
else echo "transactional: neither the source nor the rescue system has a grub-bios-setup, to write the source's BIOS GRUB to {disk}" >&2; exit 1; fi"#
            );
            Cmd::new(&["sh", "-c", &script])
                .why(format!("the source's own BIOS GRUB (boot.img and core.img in {images}) to the MBR and BIOS boot partition of {disk}, by grub2-bios-setup"))
                .may_lack(&["grub-bios-setup"])
        };
        let disks = self.grub_core_partition_devices();
        disks.into_iter().map(setup_on).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Stage;
    use crate::load::commands::build;
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;

    /// The microos guest's dump (bko-holt dump of the fresh guest under
    /// `vm-run --snapshot` on chopin, 2026-11-14, redacted): slots 1 and 2,
    /// 2 booted and the default, each with its /etc nested in it, GRUB with
    /// grub2-snapper-plugin's menu, health-checker's state naming 2.
    pub(crate) fn microos() -> Value {
        crate::json::parse(include_str!("../../tests/fixtures/microos-fresh.json")).unwrap()
    }

    /// What systemd-boot starts: the entry that the firmware's variable names,
    /// whatever its boot counter, or loader.conf, or else the first in its order.
    #[test]
    fn the_slot_that_systemd_boot_starts() {
        // autoreviewed: original kept
        let v = |efi: &str, conf: &str| {
            let entry = |n: u32, file: &str| {
                format!(
                    r#"{{"file": "{file}", "version": "{n}", "options": "root=UUID=x rootflags=subvol=@/.snapshots/{n}/snapshot"}}"#
                )
            };
            let entries = [
                entry(1, "a-1.conf"),
                entry(2, "a-2+3.conf"),
                entry(3, "a-3.conf"),
            ];
            crate::json::parse(&format!(
                r#"{{"boot": {{"efi": {{"loader_interface": {{"loader_entry_default": {efi}}}}}, "systemd_boot": {{"loader_conf": {{"default": {conf}}}, "entries": [{}]}}}}}}"#,
                entries.join(", ")
            ))
            .unwrap()
        };
        let slot = |n: u32| BTreeSet::from([format!("@/.snapshots/{n}/snapshot")]);
        let (one, two) = (r#""a-1.conf""#, r#""a-2.conf""#);
        assert_eq!(started_slots(&v(two, one)), slot(2));
        assert_eq!(started_slots(&v("null", one)), slot(1));
        let entries = v("null", "null");
        let first = bls_sorted(entries.arr_at(&["boot", "systemd_boot", "entries"]))[0];
        assert_eq!(first.get_str("version"), Some("3"));
        assert_eq!(started_slots(&entries), slot(3));
    }

    const UUID: &str = "bc000000-0000-4000-8000-000000000005";

    fn top() -> String {
        format!("{RUN_DIR}/btrfs/{UUID}")
    }

    fn plan(v: &Value, extra: &[&str]) -> crate::load::commands::Built {
        // autoreviewed: original kept
        let l = Layout::from_json(v.clone()).unwrap();
        let mut a = vec!["l.json".to_string()];
        a.extend(extra.iter().map(ToString::to_string));
        let o = match crate::load::parse_args(&a).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let m = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        build(&l, &o, &m)
    }

    fn text(cmds: &[Cmd]) -> String {
        cmds.iter().map(Cmd::shell).collect()
    }

    fn set_at(v: &mut Value, path: &[&str], x: Value) {
        // autoreviewed: original kept
        let (k, rest) = path.split_first().unwrap();
        let child = match v {
            Value::Obj(kv) => match kv.iter().position(|(key, _)| key == k) {
                Some(i) => &mut kv[i].1,
                None => {
                    kv.push((k.to_string(), Value::Null));
                    &mut kv.last_mut().unwrap().1
                }
            },
            Value::Arr(a) => &mut a[k.parse::<usize>().unwrap()],
            _ => panic!("{k}: not an object or array"),
        };
        if rest.is_empty() {
            *child = x;
        } else {
            set_at(child, rest, x);
        }
    }

    fn j(s: &str) -> Value {
        crate::json::parse(s).unwrap()
    }

    fn pos(hay: &str, s: &str) -> usize {
        hay.find(s).unwrap_or_else(|| panic!("{s}: {hay}"))
    }

    /// The source's subvolume list, its default and boot.transactional's
    /// slots, with SUBS added (a pending update's slot 3).
    fn with_subvolumes(v: &mut Value, subs: &[&str]) {
        // autoreviewed: original kept
        let mut list = v
            .at(&["storage", "btrfs", "0", "subvolumes"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap();
        list.extend(subs.iter().map(|s| j(s)));
        set_at(
            v,
            &["storage", "btrfs", "0", "subvolumes"],
            Value::Arr(list),
        );
    }

    fn uuid_of(v: &Value, path: &str) -> String {
        // autoreviewed: original kept
        v.at(&["storage", "btrfs", "0", "subvolumes"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .find(|s| {
                s.get("path")
                    .and_then(Value::as_str)
                    .map(|p| p.trim_start_matches("<FS_TREE>/"))
                    == Some(path)
            })
            .and_then(|s| s.get("uuid"))
            .and_then(Value::as_str)
            .unwrap()
            .to_string()
    }

    #[test]
    fn microos_plan() {
        // autoreviewed: original kept
        let v = microos();
        assert!(of(&v).is_some());
        assert_eq!(booted_root(&v).as_deref(), Some("@/.snapshots/2/snapshot"));
        let b = plan(&v, &["--repo", "/srv/repo"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let has = |n: &str| b.notes.iter().any(|x| x.contains(n));
        assert!(
            has("transactional-update: nothing is regenerated in a snapshot"),
            "{:?}",
            b.notes
        );
        assert!(
            has(
                "health-checker: /var/lib/misc/health-check.state's LAST_WORKING_BTRFS_ID=269 names @/.snapshots/2/snapshot (LAST_WORKING_SNAPSHOT); that subvolume is ID 269 here too"
            ),
            "{:?}",
            b.notes
        );
        assert!(
            has(
                "what the boot stage writes into the restored root: /var/lib/misc/health-check.state (its ID, if it changed) and /var/log/bko-holt"
            ),
            "{:?}",
            b.notes
        );
        assert!(!has("an update was pending"), "{:?}", b.notes);
        // / is the booted slot, named; fstab's ro=vfs left out.
        let m = text(b.stage(Stage::Mount));
        assert!(
            m.contains(
                "mount -t btrfs -o subvol=@/.snapshots/2/snapshot /dev/vdb3 /mnt/bko-target\n"
            ),
            "{m}"
        );
        assert!(
            !m.contains("ro=vfs") && !m.contains(" /mnt/bko-target/etc\n"),
            "{m}"
        );
        let mut auto = v.clone();
        let line = auto.at_mut(&["storage", "fstab", "0"]).unwrap();
        line.put("type", "auto");
        let by_auto = plan(&auto, &["--repo", "/srv/repo"]);
        assert_eq!(
            text(by_auto.stage(Stage::Mount)).replace("-t auto", "-t btrfs"),
            m
        );
        // Boot: nothing regenerated, nothing chrooted, nothing relabelled
        // but the log.
        let bt = text(b.stage(Stage::Boot));
        let run: String = bt
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        for no in [
            "chroot",
            "dracut",
            "mkinitrd",
            "grub2-mkconfig",
            "grub2-install",
            "grub-install",
            "shim-install",
            "sdbootutil",
            "bootctl",
            "setfiles",
            "restorecon",
            "--rbind",
            "os-prober",
            "update-grub",
        ] {
            assert!(!run.contains(no), "{no}: {bt}");
        }
        crate::load::commands::assert_atimes_by_bash(&bt);
        let t = top();
        let listed = pos(&bt, "atimes.before");
        let mount = pos(
            &bt,
            &format!("mount -t btrfs -o subvolid=5,noatime /dev/vdb3 {t}\n"),
        );
        let check = pos(&bt, "/.snapshots/*/grub-snapshot.cfg");
        assert!(
            bt.contains(&format!("kept='\\'' bc00-0001 {UUID} '\\''")),
            "{bt}"
        );
        let hc = pos(&bt, "f=/mnt/bko-target/var/lib/misc/health-check.state");
        let label_mps = pos(
            &bt,
            &format!(
                "{t}/@/.snapshots/2/snapshot /mnt/bko-target /.snapshots /boot/efi /boot/grub2/i386-pc /boot/grub2/x86_64-efi /boot/writable /home /opt /root /srv /usr/local /var\n"
            ),
        );
        let umount = pos(&bt, &format!("umount {t}\n"));
        assert!(hc < label_mps && label_mps < umount, "{bt}");
        let log = pos(
            &bt,
            " log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n",
        );
        let label = pos(
            &bt,
            "security.selinux /mnt/bko-target/var/log /mnt/bko-target/var/log/bko-holt /mnt/bko-target\n",
        );
        let back = pos(&bt, "atimes-back");
        let ro = pos(
            &bt,
            &format!("btrfs property set -ts {t}/@/.snapshots/2/snapshot ro true\n"),
        );
        assert!(
            listed < mount
                && mount < check
                && check < hc
                && hc < umount
                && umount < log
                && log < label
                && label < back
                && back < ro,
            "{bt}"
        );
        // The image boots by BIOS too: its own boot.img and core.img,
        // restored in the writable @/boot/grub2/i386-pc, written to the MBR
        // and BIOS boot partition by its own grub2-bios-setup (run by its
        // own loader, no chroot) or else the rescue's, after the checks.
        let bios = pos(
            &bt,
            "d=/mnt/bko-target/boot/grub2/i386-pc; t=/mnt/bko-target; [ -f \"$d/boot.img\" ] && [ -f \"$d/core.img\" ]",
        );
        assert!(
            bt[bios..].contains("\"$t/usr/sbin/grub2-bios-setup\" --directory=\"$d\" /dev/vdb\n"),
            "{bt}"
        );
        assert!(
            bt[bios..].contains("grub-bios-setup --directory=\"$d\" /dev/vdb\nelse"),
            "{bt}"
        );
        assert!(umount < bios && bios < log, "{bt}");
        assert_eq!(bt.matches("t=/mnt/bko-target; [ -f").count(), 1, "{bt}");
        // A disk without GRUB's core in its BIOS boot partition: none, a note.
        let mut v3 = v.clone();
        set_at(
            &mut v3,
            &["storage", "disks", "0", "boot_code"],
            j(r#"{"kind": "none"}"#),
        );
        let b3 = plan(&v3, &["--repo", "/srv/repo"]);
        assert!(!text(b3.stage(Stage::Boot)).contains("grub-bios-setup"));
        assert!(
            b3.notes.iter().any(|n| n.starts_with(
                "vda has a BIOS boot partition, but the dump records no GRUB core in it"
            )),
            "{:?}",
            b3.notes
        );
        // Its only NVRAM entry has no file (the firmware's own for the
        // disk): the restored disk boots EFI/BOOT's shim, as the source.
        assert!(!bt.contains("efibootmgr"), "{bt}");
        // Slot 1, shared, is made read-only in the restore stage; 2 last.
        assert!(!bt.contains("@/.snapshots/1/snapshot ro true"), "{bt}");
        // No health-check.state: no rewrite, a note.
        let mut v2 = v.clone();
        set_at(
            &mut v2,
            &["boot", "transactional", "health_check_state"],
            Value::Null,
        );
        let b2 = plan(&v2, &["--repo", "/srv/repo"]);
        assert!(!text(b2.stage(Stage::Boot)).contains("health-check.state"));
        assert!(
            b2.notes.iter().any(|n| n
                .starts_with("health-checker: the source has no /var/lib/misc/health-check.state")),
            "{:?}",
            b2.notes
        );
    }

    /// boot.transactional's filesystem is one word under `RUN_DIR/btrfs`:
    /// a `..` in a layout's UUID can't mount the top level outside it
    /// (ext-audit 002).
    #[test]
    fn microos_btrfs_top_stays_under_run_dir() {
        let raw = include_str!("../../tests/fixtures/microos-fresh.json");
        assert!(raw.contains(UUID));
        let v = crate::json::parse(&raw.replace(UUID, "../../../etc")).unwrap();
        let bt = text(plan(&v, &["--repo", "/srv/repo"]).stage(Stage::Boot));
        let safe = format!("{RUN_DIR}/btrfs/.._.._.._etc");
        assert!(bt.contains(&format!("mkdir -p {safe}\n")), "{bt}");
        assert!(bt.contains(&format!(" {safe}\n")), "{bt}");
        assert!(!bt.contains("/btrfs/../"), "{bt}");
    }

    /// The boot check gets the layout's UUIDs as one quoted word, whatever is
    /// in them: here a LUKS container's that was closed when the dump was
    /// made, which load doesn't make and so doesn't refuse.
    #[test]
    fn microos_kept_uuids_are_one_quoted_word() {
        // autoreviewed: original kept
        let kept = |uuid: Option<&str>| {
            let mut v = microos();
            if let Some(u) = uuid {
                let c =
                    j(r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "", "version": "2"}"#);
                set_at(
                    &mut v,
                    &["storage", "disks", "0", "partitions", "0", "content"],
                    c,
                );
                let at = [
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "uuid",
                ];
                set_at(&mut v, &at, Value::Str(u.into()));
            }
            let b = plan(&v, &["--repo", "/srv/repo"]);
            assert!(b.problems.is_empty(), "{uuid:?}: {:?}", b.problems);
            let script = b
                .stage(Stage::Boot)
                .iter()
                .find_map(|c| c.argv.get(2).filter(|a| a.contains("; kept=")).cloned())
                .unwrap();
            let (_, rest) = script.split_once("; kept=").unwrap();
            let (word, _) = crate::load::shell_word(rest);
            word.strip_suffix(';').unwrap().to_string()
        };
        let real = format!(" bc00-0001 {UUID} ");
        assert_eq!(kept(None), real);
        for odd in ["o'dd", "o\"dd", "!#", "o dd", "\u{e9}"] {
            let mut want = ["bc00-0001", UUID, odd];
            want.sort_unstable();
            assert_eq!(kept(Some(odd)), format!(" {} ", want.join(" ")));
        }
    }

    /// The image's protective MBR has a disk signature (KIWI's), which
    /// sfdisk leaves zero: written after it, as the source's.  A zero one
    /// (sfdisk's, parted's) writes nothing.
    #[test]
    fn microos_pmbr_signature() {
        // autoreviewed: original kept
        let p = text(plan(&microos(), &["--repo", "/srv/repo"]).stage(Stage::Partition));
        let sfdisk = pos(&p, "sfdisk --wipe always");
        let sig = pos(&p, "\\330\\234\\053\\222");
        assert!(p[sig..].starts_with("\\330\\234\\053\\222'\\'' | dd of=/dev/vdb bs=1 seek=440 count=4 conv=notrunc status=none"), "{p}");
        assert!(sfdisk < sig, "{p}");
        assert!(
            p.contains("# the protective MBR's disk signature, 922b9cd8, as the source's"),
            "{p}"
        );
        let mut v = microos();
        set_at(
            &mut v,
            &[
                "storage",
                "disks",
                "0",
                "partition_table",
                "protective_mbr",
                "entries",
                "0",
                "uuid",
            ],
            Value::from("00000000-01"),
        );
        assert!(
            !text(plan(&v, &["--repo", "/srv/repo"]).stage(Stage::Partition)).contains("seek=440")
        );
    }

    /// Slot 1 and its /etc are made after the main restore: 1 a snapshot
    /// of the live root, its /etc (an empty directory there) replaced by a
    /// snapshot of the live /etc, then both filled by one exact restore,
    /// and read-only set last.  Format makes 2, then 2's /etc in it.
    #[test]
    fn microos_nested_etc_order() {
        // autoreviewed: original kept
        let b = plan(&microos(), &["--repo", "/srv/repo"]);
        let t = top();
        let f = text(b.stage(Stage::Format));
        assert!(!f.contains("@/.snapshots/1/snapshot"), "{f}");
        let two = pos(
            &f,
            &format!("btrfs subvolume create {t}/@/.snapshots/2/snapshot\n"),
        );
        let etc = pos(
            &f,
            &format!("btrfs subvolume create {t}/@/.snapshots/2/snapshot/etc\n"),
        );
        assert!(
            two < etc && !f.contains("rmdir") && !f.contains("ro true"),
            "{f}"
        );
        assert!(b.notes.iter().any(|n| n.ends_with("@/.snapshots/2/snapshot/etc was a snapshot of @/.snapshots/1/snapshot/etc, which is made after the restore; it's made as a plain subvolume")), "{:?}", b.notes);
        assert!(b.notes.iter().any(|n| n.ends_with("@/.snapshots/1/snapshot/etc: ID 268 on the source, 274 here (a subvolume made after it on the source is made first here)")), "{:?}", b.notes);
        let r = text(b.stage(Stage::Restore));
        assert!(
            r.contains("!/.snapshots/2/snapshot/**\n!/.snapshots/1/snapshot/**\n"),
            "{r}"
        );
        let main = pos(
            &r,
            &format!("--glob-file {RUN_DIR}/restore.globs latest /mnt/bko-target\n"),
        );
        // Both under the temporary name, then exact, then in their place; then
        // read-only.
        let made = "# @/.snapshots/1/snapshot";
        let slot = pos(
            &r,
            &format!("{made}: a snapshot of @/.snapshots/2/snapshot (ID 273; 258 on the source)"),
        );
        let child = pos(
            &r,
            &format!(
                "{made}/etc: nested in it before the restore (a snapshot of @/.snapshots/2/snapshot/etc, ID 274; 268 on the source)"
            ),
        );
        let exact = pos(
            &r,
            &format!("{made}: made exact from the backup's /.snapshots/1/snapshot, cloning"),
        );
        let its = |from: usize, end: &str| r[from..].lines().any(|l| l.ends_with(end));
        let of = "@/.snapshots/2/snapshot";
        assert!(its(slot, &format!(" 258 --new-id 273 --base {of}")), "{r}");
        assert!(
            its(child, &format!(" 258 etc --new-id 274 --base {of}/etc")),
            "{r}"
        );
        assert!(
            r[exact..].contains(&format!(
                " --from latest:/.snapshots/1/snapshot --clone-at / --clone-from {of} "
            )),
            "{r}"
        );
        let place = pos(
            &r,
            &format!(" btrfs-snapshot place {t} @/.snapshots/1/snapshot 258\n"),
        );
        let ro = pos(
            &r,
            &format!("btrfs property set -ts {t}/@/.snapshots/1/snapshot ro true\n"),
        );
        assert!(
            main < slot && slot < child && child < exact && exact < place && place < ro,
            "{r}"
        );
        // /etc stays writable: no ro for either /etc.
        assert!(
            !r.contains("/etc ro true") && !text(b.stage(Stage::Boot)).contains("/etc ro true")
        );
    }

    /// --btrfs-snapshots copy: format makes every slot, 2 as a snapshot of
    /// 1; the empty directory that snapshot has where 1's /etc is goes
    /// before 2's /etc (a snapshot of 1's) is made there.
    #[test]
    fn microos_copy_rmdirs_the_empty_etc() {
        // autoreviewed: original kept
        let b = plan(
            &microos(),
            &["--repo", "/srv/repo", "--btrfs-snapshots", "copy"],
        );
        let t = top();
        let f = text(b.stage(Stage::Format));
        let one = pos(
            &f,
            &format!("btrfs subvolume create {t}/@/.snapshots/1/snapshot\n"),
        );
        let one_etc = pos(
            &f,
            &format!("btrfs subvolume create {t}/@/.snapshots/1/snapshot/etc\n"),
        );
        let two = pos(
            &f,
            &format!(
                "btrfs subvolume snapshot {t}/@/.snapshots/1/snapshot {t}/@/.snapshots/2/snapshot\n"
            ),
        );
        let rm = pos(&f, &format!("rmdir {t}/@/.snapshots/2/snapshot/etc\n"));
        let two_etc = pos(
            &f,
            &format!(
                "btrfs subvolume snapshot {t}/@/.snapshots/1/snapshot/etc {t}/@/.snapshots/2/snapshot/etc\n"
            ),
        );
        assert!(
            one < one_etc && one_etc < two && two < rm && rm < two_etc,
            "{f}"
        );
        assert_eq!(f.matches("rmdir").count(), 1, "{f}");
        assert!(f.contains("# @/.snapshots/2/snapshot, a snapshot of @/.snapshots/1/snapshot, has an empty directory where @/.snapshots/1/snapshot/etc is nested: @/.snapshots/2/snapshot/etc is made in its place\n"), "{f}");
        // Read-only on both slots, last, in boot.
        let bt = text(b.stage(Stage::Boot));
        let r1 = pos(&bt, &format!("{t}/@/.snapshots/1/snapshot ro true"));
        assert!(pos(&bt, "atimes-back") < r1, "{bt}");
    }

    /// A pending update: slot 3 the default, 2 booted.  / is still 2 (what
    /// the backup's / holds); 3 is made after the restore, from 2, before the
    /// old 1, and made the default then; the plan says
    /// the restored machine boots 3.
    #[test]
    fn microos_pending_update() {
        // autoreviewed: original kept
        let mut v = microos();
        let (u2, u2e) = (
            uuid_of(&v, "@/.snapshots/2/snapshot"),
            uuid_of(&v, "@/.snapshots/2/snapshot/etc"),
        );
        with_subvolumes(
            &mut v,
            &[
                &format!(
                    r#"{{"id": 273, "gen": 95, "parent": 257, "top_level": 257, "parent_uuid": "{u2}", "uuid": "bc000000-0000-4000-8000-0000000000f3", "path": "<FS_TREE>/@/.snapshots/3/snapshot", "readonly": true, "properties": {{"ro": "true"}}}}"#
                ),
                &format!(
                    r#"{{"id": 274, "gen": 96, "parent": 273, "top_level": 273, "parent_uuid": "{u2e}", "uuid": "bc000000-0000-4000-8000-0000000000f4", "path": "<FS_TREE>/@/.snapshots/3/snapshot/etc", "readonly": false, "properties": {{"ro": "false"}}}}"#
                ),
            ],
        );
        set_at(
            &mut v,
            &["storage", "btrfs", "0", "default_subvolume"],
            j(r#"{"id": 273, "gen": 95, "top_level": 257, "path": "@/.snapshots/3/snapshot"}"#),
        );
        set_at(
            &mut v,
            &["boot", "transactional", "default"],
            j(r#"{"path": "@/.snapshots/3/snapshot", "id": 273, "snapshot": 3}"#),
        );
        set_at(
            &mut v,
            &["boot", "transactional", "pending_update"],
            Value::Bool(true),
        );
        let b = plan(&v, &["--repo", "/srv/repo"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(b.notes.iter().any(|n| n.starts_with("transactional-update: an update was pending on the source: its default is snapshot 3 (@/.snapshots/3/snapshot), not the booted 2 (@/.snapshots/2/snapshot); the backup's / is @/.snapshots/2/snapshot, and the restored machine boots @/.snapshots/3/snapshot")), "{:?}", b.notes);
        let t = top();
        let m = text(b.stage(Stage::Mount));
        assert!(
            m.contains(
                "mount -t btrfs -o subvol=@/.snapshots/2/snapshot /dev/vdb3 /mnt/bko-target\n"
            ),
            "{m}"
        );
        let f = text(b.stage(Stage::Format));
        assert!(
            !f.contains("set-default") && !f.contains("@/.snapshots/3/snapshot"),
            "{f}"
        );
        let r = text(b.stage(Stage::Restore));
        assert!(r.contains("!/.snapshots/2/snapshot/**\n!/.snapshots/1/snapshot/**\n!/.snapshots/3/snapshot/**\n"), "{r}");
        // (What starts next too is made in the source's order.)
        let three = pos(
            &r,
            "# @/.snapshots/3/snapshot: a snapshot of @/.snapshots/1/snapshot (ID ",
        );
        let one = pos(&r, "# @/.snapshots/1/snapshot: a snapshot of ");
        assert!(one < three, "{r}");
        let ro3 = pos(
            &r,
            &format!("btrfs property set -ts {t}/@/.snapshots/3/snapshot ro true\n"),
        );
        let default = pos(
            &r,
            &format!("btrfs subvolume set-default {t}/@/.snapshots/3/snapshot\n"),
        );
        assert!(three < ro3 && ro3 < default, "{r}");
    }

    /// The dump couldn't read the booted slot's read-only flag nor the
    /// default subvolume: the slot is read-only, as every one is, and the
    /// default, in boot.transactional too; the stages are the same, and the
    /// notes say what was taken.
    #[test]
    fn microos_unread_slot_and_default() {
        // autoreviewed: original kept
        let read = microos();
        let mut v = read.clone();
        set_at(
            &mut v,
            &["storage", "btrfs", "0", "default_subvolume"],
            Value::Null,
        );
        set_at(&mut v, &["boot", "transactional", "default"], Value::Null);
        let subs = v
            .at_mut(&["storage", "btrfs", "0", "subvolumes"])
            .and_then(Value::as_array_mut)
            .unwrap();
        let slot = subs
            .iter_mut()
            .find(|x| {
                x.get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|p| p.ends_with("@/.snapshots/2/snapshot"))
            })
            .unwrap();
        slot.put("readonly", Value::Null);
        let l = Layout::from_json(v.clone()).unwrap();
        assert_eq!(
            l.str_at(&["boot", "transactional", "default", "path"]),
            Some("@/.snapshots/2/snapshot")
        );
        let (a, b) = (
            plan(&read, &["--repo", "/srv/repo"]),
            plan(&v, &["--repo", "/srv/repo"]),
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        for st in [
            Stage::Format,
            Stage::Mount,
            Stage::Restore,
            Stage::Boot,
            Stage::Close,
        ] {
            assert_eq!(text(b.stage(st)), text(a.stage(st)), "{st:?}");
        }
        for n in [
            "whether @/.snapshots/2/snapshot was read-only: restored read-only",
            "its default subvolume: taken is @/.snapshots/2/snapshot",
        ] {
            assert!(b.notes.iter().any(|x| x.contains(n)), "{n}: {:?}", b.notes);
            assert!(!a.notes.iter().any(|x| x.contains(n)), "{n}");
        }
    }

    /// `LAST_WORKING_SNAPSHOT` names a slot that gets a new ID (1, shared):
    /// the note gives both IDs; one that isn't in the layout is a problem.
    #[test]
    fn health_check_ids() {
        // autoreviewed: original kept
        let mut v = microos();
        set_at(
            &mut v,
            &["boot", "transactional", "health_check_state"],
            j(
                r#"{"last_working_btrfs_id": 258, "last_working_btrfs_id_raw": "258", "last_working_snapshot": "@/.snapshots/1/snapshot"}"#,
            ),
        );
        let b = plan(&v, &["--repo", "/srv/repo"]);
        assert!(b.notes.iter().any(|n| n.starts_with("health-checker: /var/lib/misc/health-check.state's LAST_WORKING_BTRFS_ID=258 names @/.snapshots/1/snapshot (LAST_WORKING_SNAPSHOT), which is ID 273 here, as planned: the boot stage rewrites the ID from the path, read back with btrfs subvolume show (258 -> 273)")), "{:?}", b.notes);
        set_at(
            &mut v,
            &[
                "boot",
                "transactional",
                "health_check_state",
                "last_working_snapshot",
            ],
            Value::from("@/.snapshots/9/snapshot"),
        );
        let b = plan(&v, &["--repo", "/srv/repo"]);
        assert!(b.problems.iter().any(|p| p.starts_with("health-checker: /var/lib/misc/health-check.state's LAST_WORKING_SNAPSHOT=@/.snapshots/9/snapshot isn't a subvolume in the layout")), "{:?}", b.problems);
    }

    #[test]
    fn problems() {
        // autoreviewed: original kept
        let mut v = microos();
        set_at(
            &mut v,
            &["boot", "transactional", "etc"],
            Value::from("overlay"),
        );
        let b = plan(&v, &["--repo", "/srv/repo"]);
        assert!(
            b.problems
                .iter()
                .any(|p| p.starts_with("transactional-update: /etc is an overlay")),
            "{:?}",
            b.problems
        );
        let b = plan(&microos(), &["--repo", "/srv/repo", "--reformat", "/=xfs"]);
        assert!(b.problems.iter().any(|p| p.starts_with("transactional-update: --reformat would rewrite /etc/fstab")), "{:?}", b.problems);
        // grub.cfg searching for a filesystem the layout doesn't have.
        let mut v = microos();
        set_at(
            &mut v,
            &["boot", "grub", "grub_cfg", "search_uuids"],
            j(r#"["11111111-2222-3333-4444-555555555555"]"#),
        );
        let b = plan(&v, &["--repo", "/srv/repo"]);
        assert!(
            b.problems.iter().any(|p| p.contains(
                "grub.cfg searches for the filesystem 11111111-2222-3333-4444-555555555555"
            )),
            "{:?}",
            b.problems
        );
    }

    /// Without boot.transactional (Tumbleweed's and Leap's writable root),
    /// the same disk takes the old arms: Fedora's /boot/grub2 GRUB (dracut
    /// and grub2-mkconfig in the chroot, a relabel), or systemd-boot through
    /// shim; and / is fstab's, the default subvolume.
    #[test]
    fn tumbleweed_and_leap_keep_their_arms() {
        // autoreviewed: original kept
        let mut v = microos();
        set_at(&mut v, &["boot", "transactional"], Value::Null);
        set_at(
            &mut v,
            &["storage", "fstab", "0", "options"],
            Value::from("defaults"),
        );
        set_at(&mut v, &["boot", "loader", "name"], Value::from("grub"));
        let b = plan(&v, &["--repo", "/srv/repo"]);
        let bt = text(b.stage(Stage::Boot));
        for want in [
            "dracut --force",
            "grub2-mkconfig -o /boot/grub2/grub.cfg",
            "setfiles",
            "mount --rbind",
        ] {
            assert!(bt.contains(want), "{want}: {bt}");
        }
        assert!(
            !bt.contains("grub-snapshot.cfg") && !bt.contains("health-check.state"),
            "{bt}"
        );
        assert!(
            b.notes
                .iter()
                .any(|n| n.starts_with("UEFI GRUB 2 through shim")),
            "{:?}",
            b.notes
        );
        assert!(
            text(b.stage(Stage::Mount))
                .contains("mount -t btrfs -o defaults /dev/vdb3 /mnt/bko-target\n")
        );
        // Tumbleweed's systemd-boot through shim (sdbootutil).
        set_at(
            &mut v,
            &["boot", "loader", "name"],
            Value::from("systemd-boot"),
        );
        let b = plan(&v, &["--repo", "/srv/repo"]);
        assert!(
            b.notes
                .iter()
                .any(|n| n.starts_with("systemd-boot through shim")),
            "{:?}",
            b.notes
        );
        assert!(text(b.stage(Stage::Boot)).contains("dracut --force"));
    }

    fn sh(script: &str, path: &str) -> (bool, String, String) {
        // autoreviewed: original kept
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .env("PATH", path)
            .output()
            .unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    /// A fake `btrfs subvolume show`: a directory with a .subvol file
    /// holding its ID is a subvolume.
    fn fake_btrfs(t: &crate::testutil::Tree) -> String {
        // autoreviewed: original kept
        let bin = t.p("/fakebin");
        std::fs::create_dir_all(&bin).unwrap();
        let f = bin.join("btrfs");
        std::fs::write(&f, "#!/bin/sh\n[ \"$1 $2\" = \"subvolume show\" ] && [ -f \"$3/.subvol\" ] || { echo \"ERROR: Not a Btrfs subvolume: $3\" >&2; exit 1; }\nprintf '@\\n\\tName: \\t\\t\\tx\\n\\tSubvolume ID: \\t\\t%s\\n' \"$(cat \"$3/.subvol\")\"\n").unwrap();
        crate::testutil::executable(&f);
        format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        )
    }

    const RU: &str = "a534a4d5-21d8-64fa-7aa4-eb6434980056";

    /// A restored tree as the guest's: the ESP's stub, slot 2's grub.cfg,
    /// both slots' grub-snapshot.cfg (grub2-snapper-plugin's) and grub.cfg.
    fn grub_tree() -> (crate::testutil::Tree, String, String) {
        // autoreviewed: original kept
        let t = crate::testutil::Tree::new("tu-check");
        let cfg = format!(
            "set btrfs_relative_path=\"y\"\nmenuentry 'openSUSE MicroOS' {{\n\tinsmod btrfs\n\tsearch --no-floppy --fs-uuid --set=root {RU}\n\tlinux\t/boot/vmlinuz-7.3.3-1-default root=UUID={RU}  ${{extra_cmdline}} quiet\n\tinitrd\t/boot/initrd-7.3.3-1-default\n}}\n"
        );
        t.file("/t/boot/efi/EFI/BOOT/grub.cfg", format!("set btrfs_relative_path=\"yes\"\nsearch --no-floppy --fs-uuid --set=root {RU}\nset prefix=(${{root}})/boot/grub2\nsource \"${{prefix}}/grub.cfg\"\n"));
        t.file("/t/boot/grub2/grub.cfg", &cfg);
        for n in [1, 2] {
            t.file(
                &format!("/t/.snapshots/{n}/snapshot/boot/grub2/grub.cfg"),
                &cfg,
            );
            t.file(&format!("/t/.snapshots/{n}/grub-snapshot.cfg"), format!("\n  if [ -f \"/.snapshots/{n}/snapshot/boot/grub2/grub.cfg\" ]; then\n    snapshot_found=true\n    menuentry  \" openSUSE MicroOS  (7.3.3-1,2026-11-14T11:34,Snapshot Update of #1)\" \"/.snapshots/{n}/snapshot\" \"/@/.snapshots/{n}/snapshot\" {{\n        btrfs_subvol=\"$3\"\n        configfile \"$2/boot/grub2/grub.cfg\"\n      }}\n  fi\n"));
            t.file(
                &format!("/top/@/.snapshots/{n}/snapshot/.subvol"),
                (267 + n).to_string(),
            );
        }
        t.file("/t/.snapshots/grub-snapshot.cfg", "if [ -z \"$extra_cmdline\" ]; then\n  submenu  \"Start bootloader from a read-only snapshot\" {\n    source \"/.snapshots/2/grub-snapshot.cfg\"\n  }\nfi\n");
        let (tt, top) = (
            t.p("/t").display().to_string(),
            t.p("/top").display().to_string(),
        );
        (t, tt, top)
    }

    #[test]
    fn grub_check_runs() {
        // autoreviewed: original kept
        let (t, tt, top) = grub_tree();
        let path = fake_btrfs(&t);
        // (A UUID with a quote in it is a word of the list like any other.)
        let kept = ["BC00-0001", "o'dd", &RU.to_uppercase()].map(str::to_string);
        let script = check_script(&tt, &top, "grub", &kept, &[])
            .replace(&format!("{RUN_DIR}/"), &format!("{}/", t.p("/").display()));
        let (ok, out, err) = sh(&script, &path);
        assert!(ok, "{out}{err}");
        assert!(
            out.contains(
                "transactional: grub: 2 snapshot entries lead to restored kernels and subvolumes"
            ) && err.is_empty(),
            "{out}{err}"
        );
        // Another UUID (once per file), a slot's grub.cfg gone, a slot not
        // a subvolume, no grub.cfg at all.
        let (ok, _, err) = sh(
            &check_script(&tt, &top, "grub", &["bc00-0001".to_string()], &[])
                .replace(&format!("{RUN_DIR}/"), &format!("{}/", t.p("/").display())),
            &path,
        );
        assert!(
            !ok && err
                .matches("boot/grub2/grub.cfg names the filesystem")
                .count()
                == 3
                && err.contains(&format!(
                    "boot/efi/EFI/BOOT/grub.cfg names the filesystem {RU}, which load doesn't make"
                )),
            "{err}"
        );
        std::fs::remove_file(t.p("/t/.snapshots/1/snapshot/boot/grub2/grub.cfg")).unwrap();
        std::fs::remove_file(t.p("/top/@/.snapshots/2/snapshot/.subvol")).unwrap();
        std::fs::remove_file(t.p("/t/boot/grub2/grub.cfg")).unwrap();
        let (ok, _, err) = sh(&script, &path);
        assert!(!ok, "{err}");
        for want in [
            "transactional: boot/grub2/grub.cfg isn't in the restored root",
            "transactional: .snapshots/1/grub-snapshot.cfg: /.snapshots/1/snapshot/boot/grub2/grub.cfg isn't in the restored tree",
            "transactional: .snapshots/2/grub-snapshot.cfg: /@/.snapshots/2/snapshot isn't a subvolume of the restored filesystem",
            "transactional: 3 mismatches in the restored boot configuration",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
    }

    /// The BLS check on a restored tree as Aeon's: sdbootutil's entries
    /// (slot 1 blessed, slot 2 still counting: `+3`), the kernels on the ESP
    /// in /DIR/KVER/, each slot with its modules.
    #[test]
    fn bls_check_runs() {
        // autoreviewed: original kept
        let t = crate::testutil::Tree::new("tu-bls");
        let lu = "c0000000-1111-2222-3333-444444444444";
        let e = |n: u32| {
            format!(
                "title Aeon 20261111\nversion {n}_7.3.3-1-default\nsort-key aeon\noptions root=/dev/mapper/aeon_root root=UUID={RU} rd.luks.uuid=luks-{lu} rootflags=subvol=@/.snapshots/{n}/snapshot quiet\nlinux /aeon/7.3.3-1-default/linux-abc\ninitrd /aeon/7.3.3-1-default/initrd-{n}\n"
            )
        };
        t.file(
            "/t/boot/efi/loader/entries/aeon-7.3.3-1-default-1.conf",
            e(1),
        )
        .file(
            "/t/boot/efi/loader/entries/aeon-7.3.3-1-default-2+3.conf",
            e(2),
        );
        t.file("/t/boot/efi/aeon/7.3.3-1-default/linux-abc", "k")
            .file("/t/boot/efi/aeon/7.3.3-1-default/initrd-1", "i")
            .file("/t/boot/efi/aeon/7.3.3-1-default/initrd-2", "i");
        t.file("/top/@/.snapshots/1/snapshot/.subvol", "258")
            .file("/top/@/.snapshots/2/snapshot/.subvol", "269");
        for n in [1, 2] {
            std::fs::create_dir_all(t.p(&format!(
                "/top/@/.snapshots/{n}/snapshot/usr/lib/modules/7.3.3-1-default"
            )))
            .unwrap();
        }
        let path = fake_btrfs(&t);
        let (tt, top) = (
            t.p("/t").display().to_string(),
            t.p("/top").display().to_string(),
        );
        let (s1, s2) = ("@/.snapshots/1/snapshot", "@/.snapshots/2/snapshot");
        let (ok, out, err) = sh(
            &check_script(&tt, &top, "bls", &[RU.into(), lu.into()], &[]),
            &path,
        );
        assert!(
            ok && out.contains("transactional: bls: 2 snapshot entries") && err.is_empty(),
            "{out}{err}"
        );
        let slots = |d: &str, b: &str| sh(&bls_slots_script(&tt, &top, d, b, &[]), &path);
        let (ok, out, err) = slots(s1, s1);
        assert!(
            ok && out.contains(
                "the default slot @/.snapshots/1/snapshot is booted by aeon-7.3.3-1-default-1\n"
            ) && out.contains("each entry's kernel has its modules")
                && err.is_empty(),
            "{out}{err}"
        );
        // The default (and booted) slot's entry still counting: matched with
        // its counter stripped.
        let (ok, out, err) = slots(&format!("/{s2}"), s2);
        assert!(
            ok && out.contains(
                "the default slot @/.snapshots/2/snapshot is booted by aeon-7.3.3-1-default-2\n"
            ) && err.is_empty(),
            "{out}{err}"
        );
        // No entry boots the default slot: a mismatch; none for the booted
        // one only said.
        let (ok, _, err) = slots("@/.snapshots/3/snapshot", "@/.snapshots/4/snapshot");
        assert!(!ok && err.contains("transactional: no BLS entry on the restored ESP boots the default slot @/.snapshots/3/snapshot") && err.contains("transactional: 1 mismatches between the restored BLS entries and slots"), "{err}");
        assert!(err.contains("transactional: bls: no BLS entry on the restored ESP boots @/.snapshots/4/snapshot, the slot the source had booted"), "{err}");
        let (ok, _, err) = slots(s1, "@/.snapshots/4/snapshot");
        assert!(
            ok && err.contains("no BLS entry on the restored ESP boots @/.snapshots/4/snapshot"),
            "{err}"
        );
        // Slot 2 without its kernel's modules (the ESP's kernel isn't its).
        std::fs::remove_dir(t.p("/top/@/.snapshots/2/snapshot/usr/lib/modules/7.3.3-1-default"))
            .unwrap();
        let (ok, _, err) = slots(s1, s1);
        assert!(!ok && err.contains("aeon-7.3.3-1-default-2+3.conf: its kernel is 7.3.3-1-default (linux /.../7.3.3-1-default/linux-*), and @/.snapshots/2/snapshot has no usr/lib/modules/7.3.3-1-default") && err.contains("transactional: 1 mismatches"), "{err}");
        // A kernel outside sdbootutil's /DIR/KVER/ (no KVER to tell): not checked.
        t.file(
            "/t/boot/efi/loader/entries/aeon-7.3.3-1-default-2+3.conf",
            e(2).replace(
                "linux /aeon/7.3.3-1-default/linux-abc",
                "linux /vmlinuz-7.3.3-1-default",
            ),
        );
        assert!(slots(s1, s1).0);
        t.file(
            "/t/boot/efi/loader/entries/aeon-7.3.3-1-default-2+3.conf",
            e(2),
        );
        std::fs::create_dir_all(
            t.p("/top/@/.snapshots/2/snapshot/usr/lib/modules/7.3.3-1-default"),
        )
        .unwrap();
        // An initrd gone, a slot gone, the LUKS UUID not kept.
        std::fs::remove_file(t.p("/t/boot/efi/aeon/7.3.3-1-default/initrd-2")).unwrap();
        std::fs::remove_file(t.p("/top/@/.snapshots/1/snapshot/.subvol")).unwrap();
        let (ok, _, err) = sh(&check_script(&tt, &top, "bls", &[RU.into()], &[]), &path);
        assert!(!ok, "{err}");
        for want in [
            "aeon-7.3.3-1-default-2+3.conf: /aeon/7.3.3-1-default/initrd-2 isn't on the restored ESP",
            "aeon-7.3.3-1-default-1.conf: rootflags=subvol=@/.snapshots/1/snapshot isn't a subvolume of the restored filesystem",
            &format!(
                "boot/efi/loader/entries/aeon-7.3.3-1-default-1.conf names the filesystem {lu}, which load doesn't make"
            ),
            "transactional: 4 mismatches",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
        // No entries at all.
        let empty = crate::testutil::Tree::new("tu-bls-none");
        let (ok, _, err) = sh(
            &check_script(&empty.p("/").display().to_string(), &top, "bls", &[], &[]),
            &path,
        );
        assert!(
            !ok && err.contains("boot/efi/loader/entries isn't on the restored ESP")
                && err.contains("no BLS entry"),
            "{err}"
        );
        let (ok, _, err) = sh(
            &bls_slots_script(&empty.p("/").display().to_string(), &top, s1, s1, &[]),
            &path,
        );
        assert!(
            !ok && err.contains("boots the default slot @/.snapshots/1/snapshot"),
            "{err}"
        );
    }

    /// A slot that the restore went on without: its boot entry is a warning, also
    /// where a mount left an empty subvolume in its place.  A live one's still
    /// fails, and so does an old one's that is there without its files.
    #[test]
    fn an_old_slot_that_isnt_there_is_a_warning() {
        // autoreviewed: original kept
        let (t, tt, top) = grub_tree();
        let path = fake_btrfs(&t);
        let (s1, s2) = ("@/.snapshots/1/snapshot", "@/.snapshots/2/snapshot");
        let run = format!("{}/", t.p("/").display());
        let check = |mode: &str, old: &[&str]| {
            let old: Vec<String> = old.iter().map(ToString::to_string).collect();
            let c = check_script(&tt, &top, mode, &[RU.into()], &old);
            let slots = bls_slots_script(&tt, &top, s2, s2, &old);
            let c = if mode == "slots" { slots } else { c };
            sh(&c.replace(&format!("{RUN_DIR}/"), &run), &path)
        };
        for n in [1, 2] {
            let e = format!(
                "options root=UUID={RU} rootflags=subvol=@/.snapshots/{n}/snapshot\nlinux /aeon/7.3.3-1-default/linux-abc\ninitrd /aeon/7.3.3-1-default/initrd\n"
            );
            t.file(&format!("/t/boot/efi/loader/entries/a-{n}.conf"), e);
        }
        t.file("/t/boot/efi/aeon/7.3.3-1-default/linux-abc", "k")
            .file("/t/boot/efi/aeon/7.3.3-1-default/initrd", "i");
        let kv = "usr/lib/modules/7.3.3-1-default";
        std::fs::create_dir_all(t.p(&format!("/top/{s2}/{kv}"))).unwrap();
        // Slot 1 is there, but not all of it: a mismatch, old or not.
        let cfg = t.p("/t/.snapshots/1/snapshot/boot/grub2/grub.cfg");
        std::fs::remove_file(&cfg).unwrap();
        for (mode, want) in [
            (
                "grub",
                "/.snapshots/1/snapshot/boot/grub2/grub.cfg isn't in",
            ),
            ("slots", "@/.snapshots/1/snapshot has no usr/lib/modules/"),
        ] {
            let (ok, _, err) = check(mode, &[s1]);
            assert!(!ok && err.contains(want), "{mode}: {err}");
        }
        std::fs::remove_dir_all(t.p(&format!("/top/{s1}"))).unwrap();
        for empty in [false, true] {
            if empty {
                // A subvolume by its name: no `.subvol` in it.
                std::fs::create_dir_all(t.p(&format!("/top/{s1}"))).unwrap();
                let fake = std::fs::read_to_string(t.p("/fakebin/btrfs")).unwrap();
                let named =
                    "#!/bin/sh\ncase $3 in */1/snapshot) echo 'Subvolume ID: 9'; exit ;; esac\n";
                t.file("/fakebin/btrfs", fake.replacen("#!/bin/sh\n", named, 1));
                crate::testutil::executable(t.p("/fakebin/btrfs"));
            }
            for (mode, by) in [
                ("grub", ".snapshots/1/grub-snapshot.cfg"),
                ("bls", "a-1.conf"),
                ("slots", ""),
            ] {
                let (ok, out, err) = check(mode, &[s1]);
                let warned = format!(
                    "warning: transactional: {by} boots {s1}, a snapshot that isn't restored\n"
                );
                let want = if by.is_empty() { "" } else { &warned };
                assert_eq!((ok, err.as_str()), (true, want), "{mode} {empty}: {out}");
                // It is live, or it is another that is old.  (bls only asks for a
                // subvolume, slots for what is in it.)
                for old in [&[][..], &[s2]] {
                    let (ok, _, err) = check(mode, old);
                    assert_eq!(ok, empty && mode == "bls", "{mode} {old:?}: {err}");
                    assert!(!err.contains("warning"), "{mode} {old:?}: {err}");
                }
            }
        }
    }

    /// The ID rewritten from the path, the rest of the file byte for byte
    /// (no final newline added), its times kept; kept when it's the same;
    /// a path that isn't a subvolume fails.
    #[test]
    fn health_check_rewrite_runs() {
        // autoreviewed: original kept
        let t = crate::testutil::Tree::new("tu-hc");
        let f = crate::transactional::HC_STATE;
        t.file(
            &format!("/t{f}"),
            "LAST_WORKING_BTRFS_ID=269\nLAST_WORKING_SNAPSHOT=@/.snapshots/2/snapshot\nX=y",
        );
        t.file("/top/@/.snapshots/2/snapshot/.subvol", "281");
        std::fs::create_dir_all(t.p("/run")).unwrap();
        let path = fake_btrfs(&t);
        let (tt, top) = (
            t.p("/t").display().to_string(),
            t.p("/top").display().to_string(),
        );
        let script = hc_script(&tt, &top).replace(
            &format!("{RUN_DIR}/"),
            &format!("{}/", t.p("/run").display()),
        );
        let file = t.p(&format!("/t{f}"));
        let mtime = |p: &std::path::Path| std::fs::metadata(p).unwrap().modified().unwrap();
        let before = mtime(&file);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let (ok, out, err) = sh(&script, &path);
        assert!(ok, "{out}{err}");
        assert!(
            out.contains("LAST_WORKING_BTRFS_ID 269 -> 281 (@/.snapshots/2/snapshot's ID here)"),
            "{out}"
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "LAST_WORKING_BTRFS_ID=281\nLAST_WORKING_SNAPSHOT=@/.snapshots/2/snapshot\nX=y"
        );
        assert_eq!(mtime(&file), before);
        let (ok, out, _) = sh(&script, &path);
        assert!(
            ok && out.contains(
                "LAST_WORKING_BTRFS_ID=281 is @/.snapshots/2/snapshot's ID here too; kept"
            ),
            "{out}"
        );
        std::fs::remove_file(t.p("/top/@/.snapshots/2/snapshot/.subvol")).unwrap();
        let (ok, _, err) = sh(&script, &path);
        assert!(!ok && err.contains("LAST_WORKING_SNAPSHOT=@/.snapshots/2/snapshot isn't a subvolume of the restored filesystem"), "{err}");
        std::fs::remove_file(&file).unwrap();
        let (ok, _, err) = sh(&script, &path);
        assert!(
            !ok && err.contains("health-check.state isn't in the restored /var"),
            "{err}"
        );
    }

    /// The aeon guest's layout, SYNTHETIC: tests/fixtures/aeon-synthetic.json
    /// was written by hand (from microos-fresh.json's schema) after the facts
    /// read off the guest's disk by `vm-mount --ro` on chopin, 2026-11-15,
    /// and its build logs (docs/design/aeon.md, "Guests / aeon"); no bko-holt
    /// dump of it exists yet.  Replace it with a real dump of the guest (and
    /// the corpus's golden plan) after its `HoltTest1` PASS.  It models: GPT,
    /// ESP vda1 (sdbootutil's systemd-boot behind shim, the kernel and initrd
    /// in /aeon/KVER/), vda2 LUKS2 (systemd-recovery and systemd-tpm2 tokens
    /// on keyslots 1 and 2, no passphrase slot), opened as `aeon_root`, its
    /// btrfs with `MicroOS`'s subvolumes, slot 1 booted and the default; one
    /// blessed entry; no health-check.state; fde-tools' PCRs 4,5,7,9.  Its
    /// UUIDs are pseudonyms; it has no key, salt or digest.
    pub(crate) fn aeon() -> Value {
        crate::json::parse(include_str!("../../tests/fixtures/aeon-synthetic.json")).unwrap()
    }

    const AEON_FS: &str = "bc000000-0000-4000-8000-000000000005";

    fn has(notes: &[String], n: &str) -> bool {
        notes.iter().any(|x| x.contains(n))
    }

    /// Aeon (the synthetic layout): the transactional arm, not the via-shim
    /// systemd-boot one; nothing regenerated; the BLS checks; the BLS
    /// health-checker note; LUKS2 made anew (dump's default: the header not
    /// kept), its PBKDF not the token slots' minimal one, and the note that
    /// TPM2 and the recovery key don't come back.
    #[test]
    fn aeon_plan() {
        // autoreviewed: original kept
        let v = aeon();
        assert_eq!(booted_root(&v).as_deref(), Some("@/.snapshots/1/snapshot"));
        let b = plan(
            &v,
            &["--repo", "/srv/repo", "--key-file", "aeon_root=/run/pw"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let n = &b.notes;
        assert!(
            has(
                n,
                "transactional-update: nothing is regenerated in a snapshot"
            ),
            "{n:?}"
        );
        assert!(
            !has(n, "systemd-boot through shim") && !has(n, "an update was pending"),
            "{n:?}"
        );
        assert!(
            has(
                n,
                "health-checker: on the BLS path (systemd-boot with sdbootutil) the source has no /var/lib/misc/health-check.state and keeps no subvolume IDs"
            ),
            "{n:?}"
        );
        assert!(
            has(
                n,
                "what the boot stage writes into the restored root: /var/log/bko-holt (this restore's log), both in @/var"
            ),
            "{n:?}"
        );
        assert!(!has(n, "boot counting"), "{n:?}");
        assert!(
            has(
                n,
                "systemd-boot (sdbootutil): its default entry is the EFI variable LoaderEntryDefault (the source had none set), which `sdbootutil set-default-snapshot` sets and load doesn't restore; the same machine's firmware keeps it, but on a new machine (or any whose NVRAM lacks it; --no-nvram writes none either) it boots the entry it sorts first, aeon-7.3.3-1-default-1.conf, which boots the default slot (snapshot 1), as on the source"
            ),
            "{n:?}"
        );
        assert!(
            has(
                n,
                "LUKS2 on vda2 (luks-root-x86-64) has a systemd-tpm2 token and a systemd-recovery one, and the dump didn't keep its header (dump's default): load makes a new one (the same UUID, label and cipher), so TPM2 unlocking and the recovery key are not restored, and the passphrase load gives it (--key-file aeon_root=FILE, or typed) is its only key until `sdbootutil enroll --method=tpm2` (and `--method=recovery-key`) is run on the restored system; to keep them, dump with --keep-luks-header vda2"
            ),
            "{n:?}"
        );
        assert!(
            has(
                n,
                "fde-tools and sdbootutil: /etc/sysconfig/fde-tools and /etc/kernel/cmdline, entry-token and tries come back as they were"
            ),
            "{n:?}"
        );
        assert!(
            has(
                n,
                "LUKS2 on /dev/vdb2: every keyslot of the source is a token's"
            ),
            "{n:?}"
        );
        // LUKS2 anew: the source's UUID, label and cipher; the passphrase's
        // keyslot not with the token slots' PBKDF2 at 1000 iterations.
        let asm = text(b.stage(Stage::Assemble));
        let fmt = asm
            .lines()
            .find(|l| l.starts_with("cryptsetup luksFormat"))
            .unwrap_or_else(|| panic!("{asm}"));
        for want in [
            "--type=luks2",
            "--cipher=aes-xts-plain64",
            "--key-size=512",
            "--offset=32768",
            "--label=luks-root-x86-64",
            "--uuid=bc000000-0000-4000-8000-000000000004",
            "--key-file=/run/pw",
            "/dev/vdb2",
        ] {
            assert!(fmt.contains(want), "{want}: {fmt}");
        }
        for no in ["--pbkdf", "1000", "sha512"] {
            assert!(!fmt.contains(no), "{no}: {fmt}");
        }
        assert!(
            asm.contains("cryptsetup open --key-file=/run/pw /dev/vdb2 aeon_root\n"),
            "{asm}"
        );
        assert!(!asm.contains("luksHeaderRestore"), "{asm}");
        // / is slot 1, named, on the opened container; ro=vfs left out.
        let m = text(b.stage(Stage::Mount));
        assert!(m.contains("mount -t btrfs -o compress=zstd:1,subvol=@/.snapshots/1/snapshot /dev/mapper/aeon_root /mnt/bko-target\n"), "{m}");
        assert!(!m.contains("ro=vfs"), "{m}");
        // Boot: nothing regenerated or chrooted; the BLS check with the
        // default and booted slot; the NVRAM entry for shim; no BIOS GRUB,
        // no health-check.state.
        let bt = text(b.stage(Stage::Boot));
        let run: String = bt
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        for no in [
            "chroot",
            "dracut",
            "mkinitrd",
            "grub2-mkconfig",
            "grub2-install",
            "grub-install",
            "shim-install",
            "sdbootutil",
            "bootctl",
            "setfiles",
            "restorecon",
            "--rbind",
            "grub-bios-setup",
            "health-check.state",
            "luksAddKey",
            "cryptenroll",
        ] {
            assert!(!run.contains(no), "{no}: {bt}");
        }
        let t = format!("{RUN_DIR}/btrfs/{AEON_FS}");
        let mount = pos(
            &bt,
            &format!("mount -t btrfs -o subvolid=5,noatime /dev/mapper/aeon_root {t}\n"),
        );
        let check = pos(&bt, "if [ bls = bls ]; then");
        let slots = pos(
            &bt,
            "def=@/.snapshots/1/snapshot; boot=@/.snapshots/1/snapshot;",
        );
        assert!(
            check < slots && bt[slots..].contains("usr/lib/modules/$kv"),
            "{bt}"
        );
        assert!(
            bt.contains(&format!(
                "kept='\\'' bc00-0001 bc000000-0000-4000-8000-000000000004 {AEON_FS} '\\''"
            )),
            "{bt}"
        );
        let efi = pos(
            &bt,
            "--label 'Aeon Boot Manager' --loader '\\EFI\\systemd\\shim.efi'",
        );
        let ro = pos(
            &bt,
            &format!("btrfs property set -ts {t}/@/.snapshots/1/snapshot ro true\n"),
        );
        assert!(mount < check && slots < efi && efi < ro, "{bt}");
        // --no-nvram: no entry made, the same note.
        let b = plan(
            &v,
            &[
                "--repo",
                "/srv/repo",
                "--key-file",
                "aeon_root=/run/pw",
                "--no-nvram",
            ],
        );
        assert!(
            !text(b.stage(Stage::Boot)).contains("efibootmgr")
                && has(&b.notes, "--no-nvram writes none either"),
            "{:?}",
            b.notes
        );
        // A health-check.state on the BLS path after all: rewritten as on GRUB.
        let mut v2 = v.clone();
        set_at(
            &mut v2,
            &["boot", "transactional", "health_check_state"],
            j(
                r#"{"last_working_btrfs_id": 258, "last_working_btrfs_id_raw": "258", "last_working_snapshot": "@/.snapshots/1/snapshot"}"#,
            ),
        );
        let b2 = plan(
            &v2,
            &["--repo", "/srv/repo", "--key-file", "aeon_root=/run/pw"],
        );
        assert!(
            !has(&b2.notes, "health-checker: on the BLS path")
                && has(
                    &b2.notes,
                    "LAST_WORKING_BTRFS_ID=258 names @/.snapshots/1/snapshot"
                ),
            "{:?}",
            b2.notes
        );
        assert!(
            text(b2.stage(Stage::Boot))
                .contains("f=/mnt/bko-target/var/lib/misc/health-check.state")
        );
    }

    /// The same layout, not transactional (boot.transactional gone, / in
    /// fstab writable: a Tumbleweed with sdbootutil's systemd-boot): the
    /// via-shim systemd-boot arm, which the transactional one goes before.
    #[test]
    fn aeon_before_the_via_shim_arm() {
        // autoreviewed: original kept
        let mut v = aeon();
        set_at(&mut v, &["boot", "transactional"], Value::Null);
        set_at(
            &mut v,
            &["storage", "fstab", "0", "options"],
            Value::from("compress=zstd:1"),
        );
        let b = plan(
            &v,
            &["--repo", "/srv/repo", "--key-file", "aeon_root=/run/pw"],
        );
        assert!(has(&b.notes, "systemd-boot through shim"), "{:?}", b.notes);
        assert!(
            !has(&b.notes, "transactional-update") && !has(&b.notes, "LoaderEntryDefault"),
            "{:?}",
            b.notes
        );
        assert!(!text(b.stage(Stage::Boot)).contains("if [ bls = bls ]"));
    }

    /// dump --keep-luks-header vda2: the header written back and opened with
    /// the recovery key's file, no luksFormat; the note says what the TPM2
    /// token needs on a new machine.  Without --key-file: a problem.
    #[test]
    fn aeon_kept_header() {
        // autoreviewed: original kept
        let t = crate::testutil::Tree::new("tu-aeon-hdr");
        let hdr = b"LUKS\xba\xbe\x00\x02 the header, not a real one".to_vec();
        let file = "luks2-header-bc000000-0000-4000-8000-000000000004.img";
        t.file(&format!("/hdr/{file}"), &hdr);
        let hdir = t.p("/hdr").display().to_string();
        let mut v = aeon();
        set_at(
            &mut v,
            &["storage", "luks_headers"],
            j(&format!(
                r#"[{{"device": "vda2", "luks_uuid": "bc000000-0000-4000-8000-000000000004", "label": "luks-root-x86-64", "file": "{file}", "written_to": "/run/bko-holt/luks-headers/{file}", "bytes": {}, "sha256": "{}"}}]"#,
                hdr.len(),
                crate::bytes::sha256_hex(&hdr)
            )),
        );
        let b = plan(
            &v,
            &[
                "--repo",
                "/srv/repo",
                "--luks-header-dir",
                &hdir,
                "--key-file",
                "aeon_root=/run/recovery-key",
            ],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            has(
                &b.notes,
                "LUKS2 on vda2 (luks-root-x86-64) has a systemd-tpm2 token and a systemd-recovery one, and the dump kept its header: the restored disk has the source's LUKS2 header, its volume key, recovery keyslot and tokens. The TPM2 token is sealed to the source machine's TPM (systemd-pcrlock; PCRs 4,5,7,9, FDE_SEAL_PCR_LIST in /etc/sysconfig/fde-tools): on a new machine, or after a change in the measured boot chain (PCR 5 measures the partition table), it doesn't unseal"
            ),
            "{:?}",
            b.notes
        );
        assert!(
            has(
                &b.notes,
                "`sdbootutil unenroll --method=tpm2`, then `sdbootutil enroll --method=tpm2`. load's --key-file aeon_root=FILE opens it with a key it already has: the recovery key as typed (its dashes too), without a newline"
            ),
            "{:?}",
            b.notes
        );
        assert!(
            !has(&b.notes, "didn't keep its header")
                && !has(&b.notes, "every keyslot of the source is a token's"),
            "{:?}",
            b.notes
        );
        let asm = text(b.stage(Stage::Assemble));
        assert!(asm.contains(&format!("cryptsetup luksHeaderRestore --batch-mode /dev/vdb2 --header-backup-file {hdir}/{file}\n")), "{asm}");
        assert!(
            asm.contains("cryptsetup open --key-file=/run/recovery-key /dev/vdb2 aeon_root\n"),
            "{asm}"
        );
        let cmds: String = asm
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !cmds.contains("luksFormat") && !cmds.contains("luksAddKey"),
            "{asm}"
        );
        // Its label names it too.
        assert!(
            plan(
                &v,
                &[
                    "--repo",
                    "/srv/repo",
                    "--luks-header-dir",
                    &hdir,
                    "--key-file",
                    "luks-root-x86-64=/run/rk"
                ]
            )
            .problems
            .is_empty()
        );
        let p = plan(&v, &["--repo", "/srv/repo", "--luks-header-dir", &hdir]).problems;
        assert!(p.iter().any(|x| x.contains("vda2: its LUKS2 header is kept, so it opens only with a key it already has: give --key-file luks-root-x86-64=FILE")), "{p:?}");
    }

    /// More slots, as transactional-update and sdbootutil leave them: 2 (a
    /// kernel update whose boots failed: `+0-3`) and 3 (pending: `+3`, made
    /// the default), 1 booted.
    fn aeon_slots(default: u64) -> Value {
        // autoreviewed: original kept
        let mut v = aeon();
        let (u1, u1e) = (
            uuid_of(&v, "@/.snapshots/1/snapshot"),
            uuid_of(&v, "@/.snapshots/1/snapshot/etc"),
        );
        let mut subs = Vec::new();
        for (n, id) in [(2u64, 270u64), (3, 272)] {
            subs.push(format!(r#"{{"id": {id}, "gen": 300, "parent": 257, "top_level": 257, "parent_uuid": "{u1}", "uuid": "bc000000-0000-4000-8000-0000000000f{n}", "path": "<FS_TREE>/@/.snapshots/{n}/snapshot", "readonly": true, "properties": {{"ro": "true"}}}}"#));
            subs.push(format!(r#"{{"id": {}, "gen": 301, "parent": {id}, "top_level": {id}, "parent_uuid": "{u1e}", "uuid": "bc000000-0000-4000-8000-0000000000e{n}", "path": "<FS_TREE>/@/.snapshots/{n}/snapshot/etc", "readonly": false, "properties": {{"ro": "false"}}}}"#, id + 1));
        }
        with_subvolumes(&mut v, &subs.iter().map(String::as_str).collect::<Vec<_>>());
        let did = if default == 3 {
            272
        } else if default == 2 {
            270
        } else {
            258
        };
        set_at(
            &mut v,
            &["storage", "btrfs", "0", "default_subvolume"],
            j(&format!(
                r#"{{"id": {did}, "gen": 302, "top_level": 257, "path": "@/.snapshots/{default}/snapshot"}}"#
            )),
        );
        set_at(
            &mut v,
            &["boot", "transactional", "default"],
            j(&format!(
                r#"{{"path": "@/.snapshots/{default}/snapshot", "id": {did}, "snapshot": {default}}}"#
            )),
        );
        set_at(
            &mut v,
            &["boot", "transactional", "pending_update"],
            Value::Bool(default != 1),
        );
        let mut entries = v
            .at(&["boot", "systemd_boot", "entries"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap();
        let mut files = v
            .at(&["boot", "esps", "0", "contents", "files"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap();
        for (n, k, ctr) in [(2, "7.4.0-1-default", "+0-3"), (3, "7.4.1-1-default", "+3")] {
            entries.push(j(&format!(r#"{{"file": "aeon-{k}-{n}{ctr}.conf", "title": "Aeon 20261120 (Snapshot Update of #{})", "version": "{n}_{k}", "sort-key": "aeon", "options": "console=tty0 root=/dev/mapper/aeon_root root=UUID={AEON_FS} rootflags=subvol=@/.snapshots/{n}/snapshot", "linux": "/aeon/{k}/linux-{n}", "initrd": "/aeon/{k}/initrd-{n}"}}"#, n - 1)));
            files.push(j(&format!(
                r#"{{"path": "aeon/{k}/linux-{n}", "size": 1}}"#
            )));
            files.push(j(&format!(
                r#"{{"path": "aeon/{k}/initrd-{n}", "size": 1}}"#
            )));
        }
        set_at(
            &mut v,
            &["boot", "systemd_boot", "entries"],
            Value::Arr(entries),
        );
        set_at(
            &mut v,
            &["boot", "esps", "0", "contents", "files"],
            Value::Arr(files),
        );
        v
    }

    #[test]
    fn aeon_counted_entries() {
        // autoreviewed: original kept
        let key = ["--repo", "/srv/repo", "--key-file", "aeon_root=/run/pw"];
        // Pending update: 3 the default, its entry sorted first.
        let b = plan(&aeon_slots(3), &key);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let n = &b.notes;
        assert!(
            has(
                n,
                "transactional-update: an update was pending on the source: its default is snapshot 3 (@/.snapshots/3/snapshot), not the booted 1"
            ),
            "{n:?}"
        );
        assert!(
            has(
                n,
                "systemd-boot's boot counting: aeon-7.4.0-1-default-2+0-3.conf (0 tries left, 3 done), aeon-7.4.1-1-default-3+3.conf (3 tries left, 0 done) come back as restored"
            ),
            "{n:?}"
        );
        assert!(
            has(
                n,
                "it boots the entry it sorts first, aeon-7.4.1-1-default-3+3.conf, which boots the default slot (snapshot 3), as on the source"
            ),
            "{n:?}"
        );
        assert!(
            !has(n, "has no tries left") && !has(n, "the slot the source had booted"),
            "{n:?}"
        );
        let bt = text(b.stage(Stage::Boot));
        assert!(
            bt.contains("def=@/.snapshots/3/snapshot; boot=@/.snapshots/1/snapshot;"),
            "{bt}"
        );
        // 2 the default, its entry out of tries: sorted last, so a new
        // machine boots 3's; the note says how to put it right.
        let b = plan(&aeon_slots(2), &key);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let n = &b.notes;
        assert!(
            has(
                n,
                "systemd-boot: the default slot's entry aeon-7.4.0-1-default-2+0-3.conf has no tries left"
            ),
            "{n:?}"
        );
        assert!(
            has(
                n,
                "it boots the entry it sorts first, aeon-7.4.1-1-default-3+3.conf, which boots snapshot 3 (@/.snapshots/3/snapshot), not the default slot: `sdbootutil set-default-snapshot 2` on the restored machine puts it right"
            ),
            "{n:?}"
        );
        // 1 the default (a rollback: sdbootutil set LoaderEntryDefault),
        // 3's entry sorted first.
        let mut v = aeon_slots(1);
        set_at(
            &mut v,
            &["boot", "efi", "loader_interface", "loader_entry_default"],
            Value::from("aeon-7.3.3-1-default-1.conf"),
        );
        let b = plan(&v, &key);
        assert!(
            has(
                &b.notes,
                "LoaderEntryDefault (the source's is aeon-7.3.3-1-default-1.conf)"
            ) && has(
                &b.notes,
                "which boots snapshot 3 (@/.snapshots/3/snapshot), not the default slot: `sdbootutil set-default-snapshot 1`"
            ),
            "{:?}",
            b.notes
        );
        // loader.conf's default instead of the order.
        set_at(
            &mut v,
            &["boot", "systemd_boot", "loader_conf"],
            j(r#"{"default": "aeon-*"}"#),
        );
        assert!(has(
            &plan(&v, &key).notes,
            "loader.conf's `default aeon-*` (restored) picks the entry"
        ));
    }

    /// What load can't restore without regenerating: the default slot with
    /// no entry, an entry whose kernel isn't on the ESP or whose slot isn't
    /// in the layout; the booted slot without one is a note.
    #[test]
    fn aeon_problems() {
        // autoreviewed: original kept
        let key = ["--repo", "/srv/repo", "--key-file", "aeon_root=/run/pw"];
        let mut v = aeon_slots(3);
        let mut entries = v
            .at(&["boot", "systemd_boot", "entries"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap();
        entries.retain(|e| {
            !e.get("file")
                .and_then(Value::as_str)
                .unwrap()
                .contains("-3+3")
        });
        set_at(
            &mut v,
            &["boot", "systemd_boot", "entries"],
            Value::Arr(entries.clone()),
        );
        let p = plan(&v, &key).problems;
        assert!(p.iter().any(|x| x == "transactional-update (BLS): no loader entry boots the default slot, snapshot 3 (@/.snapshots/3/snapshot; no rootflags=subvol= names it): nothing is regenerated (no sdbootutil), so the restored machine couldn't boot it"), "{p:?}");
        // Booted 1 without its entry: a note (the restored machine boots
        // the default), not a problem.
        let mut w = aeon_slots(3);
        let mut e2 = w
            .at(&["boot", "systemd_boot", "entries"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap();
        e2.remove(0);
        set_at(&mut w, &["boot", "systemd_boot", "entries"], Value::Arr(e2));
        let b = plan(&w, &key);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            has(
                &b.notes,
                "transactional-update (BLS): no loader entry boots snapshot 1 (@/.snapshots/1/snapshot), the slot the source had booted"
            ),
            "{:?}",
            b.notes
        );
        // A kernel not on the ESP, a slot not in the layout.
        let mut v = aeon();
        set_at(
            &mut v,
            &["boot", "systemd_boot", "entries", "0", "linux"],
            Value::from("/aeon/7.3.3-1-default/linux-gone"),
        );
        let p = plan(&v, &key).problems;
        assert!(p.iter().any(|x| x == "transactional-update (BLS): aeon-7.3.3-1-default-1.conf's linux /aeon/7.3.3-1-default/linux-gone isn't on the source's ESP (boot.esps' files): nothing is regenerated, so the restored entry would boot nothing"), "{p:?}");
        // RustAudit1 H4-03: every initrd line (initrds) is checked, not
        // only the last (initrd); without initrds, initrd alone.
        let mut v = aeon();
        let last = v
            .at(&["boot", "systemd_boot", "entries", "0", "initrd"])
            .and_then(Value::as_str)
            .unwrap()
            .to_string();
        set_at(
            &mut v,
            &["boot", "systemd_boot", "entries", "0", "initrds"],
            Value::from(vec!["/aeon/ucode-gone.img", last.as_str()]),
        );
        let p: Vec<String> = plan(&v, &key)
            .problems
            .into_iter()
            .filter(|x| x.contains("'s initrd "))
            .collect();
        assert_eq!(p, vec!["transactional-update (BLS): aeon-7.3.3-1-default-1.conf's initrd /aeon/ucode-gone.img isn't on the source's ESP (boot.esps' files): nothing is regenerated, so the restored entry would boot nothing".to_string()]);
        let mut v = aeon();
        set_at(
            &mut v,
            &["boot", "systemd_boot", "entries", "0", "initrd"],
            Value::from("/aeon/initrd-gone"),
        );
        let p = plan(&v, &key).problems;
        assert!(p.iter().any(|x| x.starts_with("transactional-update (BLS): aeon-7.3.3-1-default-1.conf's initrd /aeon/initrd-gone isn't on")), "{p:?}");
        let mut v = aeon();
        let o = v
            .at(&["boot", "systemd_boot", "entries", "0", "options"])
            .and_then(Value::as_str)
            .unwrap()
            .replace(
                "rootflags=subvol=@/.snapshots/1/snapshot",
                "rootflags=subvol=@/.snapshots/9/snapshot",
            );
        set_at(
            &mut v,
            &["boot", "systemd_boot", "entries", "0", "options"],
            Value::from(o),
        );
        let p = plan(&v, &key).problems;
        assert!(p.iter().any(|x| x == "transactional-update (BLS): aeon-7.3.3-1-default-1.conf boots rootflags=subvol=@/.snapshots/9/snapshot, which isn't a subvolume in the layout"), "{p:?}");
        assert!(
            p.iter().any(|x| x.starts_with(
                "transactional-update (BLS): no loader entry boots the default slot, snapshot 1"
            )),
            "{p:?}"
        );
        set_at(&mut v, &["boot", "systemd_boot", "entries"], j("[]"));
        assert!(
            plan(&v, &key)
                .problems
                .iter()
                .any(|x| x.starts_with("transactional-update (BLS): the dump has no loader entry"))
        );
    }

    #[test]
    fn bls_helpers() {
        // autoreviewed: original kept
        assert_eq!(
            bls_counter("aeon-7.3.3-1-default-1.conf"),
            ("aeon-7.3.3-1-default-1".into(), None)
        );
        assert_eq!(
            bls_counter("aeon-7.3.3-1-default-1+3.conf"),
            ("aeon-7.3.3-1-default-1".into(), Some((3, 0)))
        );
        assert_eq!(
            bls_counter("aeon-7.3.3-1-default-1+0-3.conf"),
            ("aeon-7.3.3-1-default-1".into(), Some((0, 3)))
        );
        assert_eq!(bls_counter("x+y.conf"), ("x+y".into(), None));
        // UKIs (Type #2 entries) count in their names too (docs/design/kde-linux.md).
        assert_eq!(
            bls_counter("kde-linux_202611240254+3.efi"),
            ("kde-linux_202611240254".into(), Some((3, 0)))
        );
        assert_eq!(
            bls_counter("kde-linux_202611270255+2-0.efi"),
            ("kde-linux_202611270255".into(), Some((2, 0)))
        );
        assert_eq!(
            bls_counter("kde-linux_202611270255+0-3.efi"),
            ("kde-linux_202611270255".into(), Some((0, 3)))
        );
        assert_eq!(
            bls_counter("kde-linux_202611270255.efi"),
            ("kde-linux_202611270255".into(), None)
        );
        assert_eq!(bls_counter("+3.conf"), ("+3".into(), None));
        assert_eq!(
            entry_slot("root=UUID=x rootflags=subvol=/@/.snapshots/2/snapshot/ quiet").as_deref(),
            Some("@/.snapshots/2/snapshot")
        );
        assert_eq!(
            entry_slot("rootflags=compress=zstd,subvol=@/a rootflags=subvol=@/b").as_deref(),
            Some("@/b")
        );
        assert_eq!(entry_slot("rootflags=compress=zstd root=UUID=x"), None);
        use std::cmp::Ordering::*;
        for (a, b, o) in [
            ("10_7.3.3-1-default", "9_7.3.3-1-default", Greater),
            ("1_7.3.3", "1_7.3.10", Less),
            ("1_7.3.3", "1_7.3.3", Equal),
            ("1.0~rc1", "1.0", Less),
            ("007", "7", Equal),
            ("1a", "1", Greater),
        ] {
            assert_eq!(vercmp(a, b), o, "{a} {b}");
        }
        let e = |f: &str, v: &str, k: Option<&str>| {
            let mut o = crate::json::Obj::new().set("file", f).set("version", v);
            if let Some(k) = k {
                o.put("sort-key", k);
            }
            o.build()
        };
        let list = vec![
            e("a-1.conf", "1_7", Some("aeon")),
            e("a-3+0-3.conf", "3_7", Some("aeon")),
            e("a-2+3.conf", "2_7", Some("aeon")),
            e("old.conf", "9", None),
            e("a-10.conf", "10_7", Some("aeon")),
        ];
        let order: Vec<&str> = bls_sorted(&list)
            .iter()
            .filter_map(|x| x.get("file").and_then(Value::as_str))
            .collect();
        assert_eq!(
            order,
            vec![
                "a-10.conf",
                "a-2+3.conf",
                "a-1.conf",
                "old.conf",
                "a-3+0-3.conf"
            ]
        );
    }

    /// Entries of one ID, some without a tries counter, in any order a
    /// layout lists them: always one order (sort_by may panic on one that
    /// contradicts itself), the one a dump's own list, by name, gives.
    #[test]
    fn boot_entries_of_one_id_have_one_order() {
        // autoreviewed: original kept
        let e = |f: &str| crate::json::Obj::new().set("file", f).build();
        let mut names: Vec<String> = (1..=30).rev().map(|n| format!("aeon+{n}.conf")).collect();
        names.push("aeon.conf".into());
        for step in 1..names.len() {
            // 31 is a prime: each step gives another order.
            let list: Vec<Value> = (0..names.len())
                .map(|i| e(&names[i * step % names.len()]))
                .collect();
            let got: Vec<&str> = bls_sorted(&list)
                .iter()
                .filter_map(|x| x.get_str("file"))
                .collect();
            assert_eq!(got, names, "step {step}");
        }
    }

    /// MicroOS with slot 1 and its nested /etc as the source had them
    /// read-only or not.
    fn microos_ro(slot: bool, etc: bool) -> Value {
        // autoreviewed: original kept
        let mut v = microos();
        for (path, ro) in [
            ("@/.snapshots/1/snapshot", slot),
            ("@/.snapshots/1/snapshot/etc", etc),
        ] {
            let i = v
                .at(&["storage", "btrfs", "0", "subvolumes"])
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .position(|s| {
                    s.get("path").and_then(Value::as_str) == Some(&format!("<FS_TREE>/{path}"))
                })
                .unwrap()
                .to_string();
            set_at(
                &mut v,
                &["storage", "btrfs", "0", "subvolumes", &i, "readonly"],
                Value::Bool(ro),
            );
        }
        v
    }

    /// A read-only subvolume nested in a shared snapshot is read-only again,
    /// whether or not its slot is; and in a writable slot the atimes list
    /// leaves it out.
    #[test]
    fn mutation_a_read_only_child_is_read_only_again() {
        // autoreviewed: original kept
        let t = top();
        let set = format!("btrfs property set -ts {t}/@/.snapshots/1/snapshot/etc ro true\n");
        for slot in [true, false] {
            let b = plan(&microos_ro(slot, true), &["--repo", "/srv/repo"]);
            let r = text(b.stage(Stage::Restore));
            assert!(r.contains(&set), "slot read-only {slot}: {r}");
            if !slot {
                assert!(
                    r.contains("-o -path /mnt/bko-target/.snapshots/1/snapshot/etc "),
                    "{r}"
                );
            }
        }
    }
}
