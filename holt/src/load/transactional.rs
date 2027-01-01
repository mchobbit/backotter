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
/// boots, is one of `$old` and isn't there or is empty: it is made after boot.
/// `uuids FILE`: those of its `search --fs-uuid`, `root=UUID=` and
/// `rd.luks.uuid=`.  `chk_uuids FILE`: each of them is one of `$kept`.
const CHECK_FNS: &str = r#"lacks() {
  issub "$top/$1" && [ -n "$(ls -A "$top/$1")" ] && return 1
  case $old in *" $1 "*) echo "transactional: $2 boots $1, a snapshot that isn't there yet: that entry starts once it is made" ;; *) return 1 ;; esac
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
/// (`Builder::old_slots`) that isn't there, or is empty, is only said.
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
/// mounted file system's root's at TARGET, else the directory's above it, as
/// a new directory gets (/boot/efi: a vfat has no labels, and the old slots
/// are made only after boot).  Nothing when the slot's root itself has none
/// (no `SELinux`).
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
    if src is None and get(os.path.dirname(d)) is not None:
        src = os.path.dirname(d)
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

    /// The snapshots of the btrfs UUID that are made only after boot: a boot entry for
    /// one that isn't there starts nothing, and that is all.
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
            // As text: where dump read no number, `old` is the file's own text.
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
        Some(Cmd::new(&argv).why("the SELinux label of each mount point in the booted slot, which the backup's / hides under its mounts and load made bare: another slot's, else the mounted file system's root's, else that of the directory above"))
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
    use crate::json::{Obj, parse};
    use crate::load::commands::{Built, assert_atimes_by_bash, build};
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args, shell_word};
    use crate::testutil::{Tree, executable};
    use crate::transactional::HC_STATE;

    /// The microos guest's dump (bko-holt dump of the fresh guest under
    /// `vm-run --snapshot` on chopin, 2026-11-14, redacted): slots 1 and 2,
    /// 2 booted and the default, each with its /etc nested in it, GRUB with
    /// grub2-snapper-plugin's menu, health-checker's state naming 2.
    fn microos() -> Value {
        j(include_str!("../../tests/fixtures/microos-fresh.json"))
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
    fn aeon() -> Value {
        j(include_str!("../../tests/fixtures/aeon-synthetic.json"))
    }

    /// The btrfs of both, and Aeon's LUKS container.
    const UUID: &str = "bc000000-0000-4000-8000-000000000005";
    const LUKS: &str = "bc000000-0000-4000-8000-000000000004";

    const S1: &str = "@/.snapshots/1/snapshot";
    const S2: &str = "@/.snapshots/2/snapshot";
    const S3: &str = "@/.snapshots/3/snapshot";

    const REPO: [&str; 2] = ["--repo", "/srv/repo"];
    const KEY: [&str; 4] = ["--repo", "/srv/repo", "--key-file", "aeon_root=/run/pw"];

    /// Where the boot stage mounts the btrfs's top level.
    fn top() -> String {
        format!("{RUN_DIR}/btrfs/{UUID}")
    }

    fn j(text: &str) -> Value {
        parse(text).unwrap()
    }

    fn plan(v: &Value, args: &[&str]) -> Built {
        // autorewritten
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(args)
            .map(ToString::to_string)
            .collect();
        let Parsed::Run(options) = parse_args(&args).unwrap() else {
            unreachable!()
        };
        let mapping = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        build(&Layout::from_json(v.clone()).unwrap(), &options, &mapping)
    }

    fn stage(b: &Built, stage: Stage) -> String {
        b.stage(stage).iter().map(Cmd::shell).collect()
    }

    fn boot(b: &Built) -> String {
        stage(b, Stage::Boot)
    }

    /// The restore stage, and the snapshots stage.
    fn restores(b: &Built) -> String {
        stage(b, Stage::Restore) + &stage(b, Stage::Snapshots)
    }

    /// PATH, as "boot.esps.0", set to X, or added.
    fn set(v: &mut Value, path: &str, x: impl Into<Value>) {
        let mut parent: Vec<&str> = path.split('.').collect();
        let key = parent.pop().unwrap();
        match v.at_mut(&parent).unwrap() {
            Value::Arr(a) => a[key.parse::<usize>().unwrap()] = x.into(),
            object => object.put(key, x),
        }
    }

    /// The list at PATH, to change.
    fn list<'a>(v: &'a mut Value, path: &str) -> &'a mut Vec<Value> {
        let path: Vec<&str> = path.split('.').collect();
        v.at_mut(&path).and_then(Value::as_array_mut).unwrap()
    }

    /// The btrfs's subvolume PATH.
    fn subvolume<'a>(v: &'a mut Value, path: &str) -> &'a mut Value {
        list(v, "storage.btrfs.0.subvolumes")
            .iter_mut()
            .find(|s| s.get_str("path").unwrap().trim_start_matches("<FS_TREE>/") == path)
            .unwrap()
    }

    #[track_caller]
    fn holds(text: &str, part: &str) {
        assert!(text.contains(part), "no {part}\nin {text}");
    }

    #[track_caller]
    fn lacks(text: &str, part: &str) {
        assert!(!text.contains(part), "{part}\nin {text}");
    }

    /// One of LINES, a plan's notes or problems, has PART in it.
    #[track_caller]
    fn said(lines: &[String], part: &str) {
        assert!(
            lines.iter().any(|l| l.contains(part)),
            "no {part}\nin {lines:#?}"
        );
    }

    #[track_caller]
    fn unsaid(lines: &[String], part: &str) {
        assert!(
            !lines.iter().any(|l| l.contains(part)),
            "{part}\nin {lines:#?}"
        );
    }

    /// TEXT has each of PARTS, their first places in this order.
    #[track_caller]
    fn in_order(text: &str, parts: &[&str]) {
        let mut last = 0;
        for part in parts {
            let at = text.find(part);
            let at = at.unwrap_or_else(|| panic!("no {part}\nin {text}"));
            assert!(at >= last, "{part}\nis too early in {text}");
            last = at;
        }
    }

    /// The problems that this file makes are these, by how they begin.
    #[track_caller]
    fn problems_are(b: &Built, want: &[&str]) {
        let ours = |p: &&String| p.starts_with("transactional-update") || p.starts_with("health-");
        let got: Vec<&String> = b.problems.iter().filter(ours).collect();
        let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.starts_with(w));
        assert!(same, "want {want:#?}\ngot {got:#?}");
    }

    #[track_caller]
    fn no_problems(b: &Built) {
        assert!(b.problems.is_empty(), "{:#?}", b.problems);
    }

    /// Nothing that BT runs, notes aside, is one of these: they regenerate or
    /// relabel what a snapshot holds.
    #[track_caller]
    fn regenerates_nothing(bt: &str) {
        // autorewritten
        let run: Vec<&str> = bt.lines().filter(|l| !l.starts_with('#')).collect();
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
            lacks(&run.join("\n"), no);
        }
    }

    #[test]
    fn only_an_object_is_a_transactional_system() {
        // autorewritten
        for (x, slot) in [
            ("null", None),
            ("[]", None),
            (r#""x""#, None),
            ("{}", None),
            (r#"{"booted": {"path": "//"}}"#, None),
            (r#"{"booted": {"path": "/@/a/"}}"#, Some("@/a")),
        ] {
            let v = j(&format!(r#"{{"boot": {{"transactional": {x}}}}}"#));
            assert_eq!(of(&v).is_some(), x.starts_with('{'), "{x}");
            assert_eq!(booted_root(&v).as_deref(), slot, "{x}");
        }
        assert!(of(&j("{}")).is_none());
    }

    /// What systemd-boot starts: the entry that the firmware's variable names,
    /// whatever its boot counter, or loader.conf, or else the first in its order.
    #[test]
    fn the_slot_that_systemd_boot_starts() {
        // autorewritten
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
                r#"{"file": "a-0.conf", "options": "quiet"}"#.to_string(),
            ];
            j(&format!(
                r#"{{"boot": {{"efi": {{"loader_interface": {{"loader_entry_default": {efi}}}}}, "systemd_boot": {{"loader_conf": {{"default": {conf}}}, "entries": [{}]}}}}}}"#,
                entries.join(", ")
            ))
        };
        let slot = |path: &str| BTreeSet::from([path.to_string()]);
        let (one, two) = (r#""a-1.conf""#, r#""a-2.conf""#);
        assert_eq!(started_slots(&v(two, one)), slot(S2));
        assert_eq!(started_slots(&v(r#""a-2+1-2.conf""#, one)), slot(S2));
        assert_eq!(started_slots(&v("null", one)), slot(S1));
        let entries = v("null", "null");
        let first = bls_sorted(entries.arr_at(&["boot", "systemd_boot", "entries"]))[0];
        assert_eq!(first.get_str("version"), Some("3"));
        assert_eq!(started_slots(&entries), slot(S3));
        // A variable that names no entry: loader.conf isn't asked.
        assert_eq!(started_slots(&v(r#""gone.conf""#, one)), slot(S3));
        assert_eq!(started_slots(&v("null", r#""a-*""#)), slot(S3));
        // An entry that names no slot.
        assert_eq!(started_slots(&v(r#""a-0.conf""#, one)), BTreeSet::new());
    }

    #[test]
    fn the_slots_that_a_transactional_system_starts() {
        // autorewritten
        let mut v = j(
            r#"{"boot": {"transactional": {"booted": {"path": "/a/"}, "default": {"path": "b"}, "health_check_state": {"last_working_snapshot": "/c"}}, "systemd_boot": {"entries": [{"options": "rootflags=subvol=/d"}]}}}"#,
        );
        let slots = |v: &Value| started_slots(v).into_iter().collect::<Vec<_>>().join(" ");
        assert_eq!(slots(&v), "a b c d");
        set(&mut v, "boot.transactional.booted.path", "/");
        set(&mut v, "boot.transactional.default", Value::Null);
        set(
            &mut v,
            "boot.systemd_boot.entries.0.options",
            "rootflags=subvol=/",
        );
        assert_eq!(slots(&v), "c");
        assert_eq!(slots(&j("{}")), "");
    }

    #[test]
    fn microos_plan() {
        // autorewritten
        let v = microos();
        assert!(of(&v).is_some());
        assert_eq!(booted_root(&v).as_deref(), Some(S2));
        let b = plan(&v, &REPO);
        no_problems(&b);
        let n = &b.notes;
        said(
            n,
            "transactional-update: nothing is regenerated in a snapshot",
        );
        said(
            n,
            "health-checker: /var/lib/misc/health-check.state's LAST_WORKING_BTRFS_ID=269 names @/.snapshots/2/snapshot (LAST_WORKING_SNAPSHOT); that subvolume is ID 269 here too",
        );
        said(
            n,
            "what the boot stage writes into the restored root: /var/lib/misc/health-check.state (its ID, if it changed) and /var/log/bko-holt",
        );
        unsaid(n, "an update was pending");

        // / is the booted slot, named; fstab's ro=vfs left out.
        let m = stage(&b, Stage::Mount);
        holds(
            &m,
            "mount -t btrfs -o subvol=@/.snapshots/2/snapshot /dev/vdb3 /mnt/bko-target\n",
        );
        lacks(&m, "ro=vfs");
        lacks(&m, " /mnt/bko-target/etc\n");
        let mut auto = v.clone();
        set(&mut auto, "storage.fstab.0.type", "auto");
        let by_auto = stage(&plan(&auto, &REPO), Stage::Mount);
        assert_eq!(by_auto.replace("-t auto", "-t btrfs"), m);

        // Boot: nothing regenerated, nothing chrooted, nothing relabelled
        // but the log.
        let bt = boot(&b);
        regenerates_nothing(&bt);
        assert_atimes_by_bash(&bt);
        let t = top();
        holds(&bt, &format!("kept='\\'' bc00-0001 {UUID} '\\''"));
        // Slot 1 is the only one that is made after this stage.
        holds(&bt, &format!("old='\\'' {S1} '\\''"));
        // The image boots by BIOS too: its own boot.img and core.img,
        // restored in the writable @/boot/grub2/i386-pc, written to the MBR
        // and BIOS boot partition by its own grub2-bios-setup (run by its
        // own loader, no chroot) or else the rescue's, after the checks.
        let bios = "d=/mnt/bko-target/boot/grub2/i386-pc; t=/mnt/bko-target; [ -f \"$d/boot.img\" ] && [ -f \"$d/core.img\" ]";
        // (First the list of the snapshots to come.)
        in_order(
            bt.split_once(&format!("umount {t}\n")).unwrap().1,
            &[
                "atimes.before",
                &format!("mkdir -p {t}\n"),
                &format!("mount -t btrfs -o subvolid=5,noatime /dev/vdb3 {t}\n"),
                "/.snapshots/*/grub-snapshot.cfg",
                "f=/mnt/bko-target/var/lib/misc/health-check.state",
                &format!(
                    "{t}/{S2} /mnt/bko-target /.snapshots /boot/efi /boot/grub2/i386-pc /boot/grub2/x86_64-efi /boot/writable /home /opt /root /srv /usr/local /var\n"
                ),
                &format!("umount {t}\n"),
                bios,
                " log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n",
                "security.selinux /mnt/bko-target/var/log /mnt/bko-target/var/log/bko-holt /mnt/bko-target\n",
                "atimes-back",
                &format!("btrfs property set -ts {t}/{S2} ro true\n"),
            ],
        );
        let (_, setup) = bt.split_once(bios).unwrap();
        holds(
            setup,
            "\"$t/usr/sbin/grub2-bios-setup\" --directory=\"$d\" /dev/vdb\n",
        );
        holds(setup, "grub-bios-setup --directory=\"$d\" /dev/vdb\nelse");
        assert_eq!(bt.matches("t=/mnt/bko-target; [ -f").count(), 1, "{bt}");
        // Its only NVRAM entry has no file (the firmware's own for the
        // disk): the restored disk boots EFI/BOOT's shim, as the source.
        lacks(&bt, "efibootmgr");
        // Slot 1, shared, is made read-only in the snapshots stage; 2 last.
        lacks(&bt, "@/.snapshots/1/snapshot ro true");
        // The check's warnings show, and the rescue may lack its own GRUB.
        let step = |part: &str| {
            let has = |c: &&Cmd| c.argv.iter().any(|a| a.contains(part));
            b.stage(Stage::Boot).iter().find(has).unwrap()
        };
        assert!(step("grub-snapshot.list").warns);
        assert_eq!(step("core.img").may_lack, ["grub-bios-setup"]);

        // A disk without GRUB's core in its BIOS boot partition: none, a note.
        let mut no_core = v.clone();
        set(
            &mut no_core,
            "storage.disks.0.boot_code",
            j(r#"{"kind": "none"}"#),
        );
        let b = plan(&no_core, &REPO);
        lacks(&boot(&b), "grub-bios-setup");
        said(
            &b.notes,
            "vda has a BIOS boot partition, but the dump records no GRUB core in it",
        );
        // No health-check.state: no rewrite, a note.
        let mut no_state = v.clone();
        set(
            &mut no_state,
            "boot.transactional.health_check_state",
            Value::Null,
        );
        let b = plan(&no_state, &REPO);
        lacks(&boot(&b), "health-check.state");
        said(
            &b.notes,
            "health-checker: the source has no /var/lib/misc/health-check.state",
        );
        said(
            &b.notes,
            "into the restored root: /var/log/bko-holt (this restore's log), both",
        );
    }

    /// Where a mount point's label comes from: another slot, the mounted file system, or,
    /// where neither has one (a vfat, with the old slots not made yet), the directory above.
    #[test]
    fn a_mount_points_label() {
        let t = crate::testutil::TempDir::new("mp-label");
        let at = |p: &str| t.path().join(p).to_str().unwrap().to_string();
        let (slot, other, tree) = (at("@/.snapshots/3/snapshot"), at("@/.snapshots/2/snapshot"), at("t"));
        for d in [&slot, &other, &tree] {
            for m in ["/boot/efi", "/var"] {
                std::fs::create_dir_all(format!("{d}{m}")).unwrap();
            }
        }
        // (Labels of its own: only root may set one.)
        let labels = r#"import os, sys
L = dict(a.split("=") for a in sys.argv.pop(1).split(","))
def one(p, *_, **__):
    if p not in L: raise OSError(95, "no")
    return L[p].encode()
def put(p, k, v, **_): print("SET", p, v.decode())
os.getxattr, os.setxattr = one, put
"#;
        let said = |labels_of: &[String]| {
            let script = format!("{labels}{MP_LABEL_PY}");
            let args = ["-c", &script, &labels_of.join(","), &slot, &tree, "/boot/efi", "/var"];
            let o = std::process::Command::new("python3").args(args).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            let out = String::from_utf8(o.stdout).unwrap();
            let set = out.lines().filter_map(|l| l.strip_prefix("SET "));
            set.map(|l| l.replace(&slot, "")).collect::<Vec<_>>()
        };
        let mut all = vec![
            format!("{slot}=root_t"),
            format!("{slot}/boot=boot_t"),
            format!("{tree}/var=var_t"),
        ];
        assert_eq!(said(&all), ["/boot/efi boot_t", "/var var_t"]);
        all.push(format!("{other}/boot/efi=efi_t"));
        assert_eq!(said(&all), ["/boot/efi efi_t", "/var var_t"]);
        assert!(said(&all[1..]).is_empty());
    }

    /// The label step's mount points: fstab's, but for swap, `none`, a bind
    /// mount and / itself, each once.  Without one, or without a booted slot,
    /// there is no such step.
    #[test]
    fn mount_points_to_label() {
        // autorewritten
        let mut v = microos();
        let step = |v: &Value| {
            let b = plan(v, &REPO);
            let mut its = b
                .stage(Stage::Boot)
                .iter()
                .filter(|c| c.argv.iter().any(|a| a == MP_LABEL_PY));
            its.next().map(|c| c.argv[3..].join(" "))
        };
        let line = |file: &str, kind: &str, options: &str| {
            let line = Obj::new()
                .set("spec", "UUID=x")
                .set("file", file)
                .set("options", options);
            line.set("type", kind).build()
        };
        let root = list(&mut v, "storage.fstab").remove(0);
        let no_type = Obj::new()
            .set("spec", "x")
            .set("file", "/no-type")
            .set("options", "nofail");
        let odd = vec![
            root.clone(),
            line("/z", "tmpfs", "nofail,x-bind"),
            line("/a", "tmpfs", "rbind,nofail"),
            line("/z", "tmpfs", "nofail"),
            line("/bound", "tmpfs", "nofail,bind"),
            line("/swap", "swap", "defaults"),
            line("/nothing", "none", "nofail"),
            line("none", "tmpfs", "nofail"),
            no_type.build(),
        ];
        set(&mut v, "storage.fstab", odd);
        assert_eq!(
            step(&v),
            Some(format!("{}/{S2} /mnt/bko-target /a /z", top()))
        );
        let mut unbooted = v.clone();
        set(&mut unbooted, "boot.transactional.booted", Value::Null);
        assert_eq!(step(&unbooted), None);
        set(&mut v, "storage.fstab", vec![root]);
        assert_eq!(step(&v), None);
    }

    /// boot.transactional's filesystem is one word under `RUN_DIR/btrfs`:
    /// a `..` in a layout's UUID can't mount the top level outside it
    /// (ext-audit 002).
    #[test]
    fn microos_btrfs_top_stays_under_run_dir() {
        let raw = include_str!("../../tests/fixtures/microos-fresh.json");
        assert!(raw.contains(UUID));
        let bt = boot(&plan(&j(&raw.replace(UUID, "../../../etc")), &REPO));
        let safe = format!("{RUN_DIR}/btrfs/.._.._.._etc");
        holds(&bt, &format!("mkdir -p {safe}\n"));
        holds(&bt, &format!(" {safe}\n"));
        lacks(&bt, "/btrfs/../");
    }

    /// The boot check gets the layout's UUIDs as one quoted word, whatever is
    /// in them: here a LUKS container's that was closed when the dump was
    /// made, which load doesn't make and so doesn't refuse.
    #[test]
    fn microos_kept_uuids_are_one_quoted_word() {
        // autorewritten
        let kept = |uuid: Option<&str>| {
            let mut v = microos();
            if let Some(u) = uuid {
                let luks = Obj::new().set("type", "crypto_LUKS").set("usage", "crypto");
                let luks = luks.set("uuid", u).set("version", "2").build();
                set(&mut v, "storage.disks.0.partitions.0.content", luks);
            }
            let b = plan(&v, &REPO);
            no_problems(&b);
            let mut scripts = b.stage(Stage::Boot).iter().filter_map(|c| c.argv.get(2));
            let (_, rest) = scripts.find_map(|s| s.split_once("; kept=")).unwrap();
            shell_word(rest).0.strip_suffix(';').unwrap().to_string()
        };
        assert_eq!(kept(None), format!(" bc00-0001 {UUID} "));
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
        // autorewritten
        let mut v = microos();
        let p = stage(&plan(&v, &REPO), Stage::Partition);
        in_order(
            &p,
            &[
                "sfdisk --wipe always",
                "\\330\\234\\053\\222'\\'' | dd of=/dev/vdb bs=1 seek=440 count=4 conv=notrunc status=none",
            ],
        );
        holds(
            &p,
            "# the protective MBR's disk signature, 922b9cd8, as the source's",
        );
        let its_uuid = "storage.disks.0.partition_table.protective_mbr.entries.0.uuid";
        set(&mut v, its_uuid, "00000000-01");
        lacks(&stage(&plan(&v, &REPO), Stage::Partition), "seek=440");
    }

    /// Slot 1 and its /etc are made after the main restore: 1 a snapshot
    /// of the live root, its /etc (an empty directory there) replaced by a
    /// snapshot of the live /etc, then both filled by one exact restore,
    /// and read-only set last.  Format makes 2, then 2's /etc in it.
    #[test]
    fn microos_nested_etc_order() {
        // autorewritten
        let b = plan(&microos(), &REPO);
        let t = top();
        let f = stage(&b, Stage::Format);
        for no in [S1, "rmdir", "ro true"] {
            lacks(&f, no);
        }
        in_order(
            &f,
            &[
                &format!("btrfs subvolume create {t}/{S2}\n"),
                &format!("btrfs subvolume create {t}/{S2}/etc\n"),
            ],
        );
        for end in [
            "@/.snapshots/2/snapshot/etc was a snapshot of @/.snapshots/1/snapshot/etc, which is made after the restore; it's made as a plain subvolume",
            "@/.snapshots/1/snapshot/etc: ID 268 on the source, 274 here (a subvolume made after it on the source is made first here)",
        ] {
            assert!(
                b.notes.iter().any(|n| n.ends_with(end)),
                "{end}: {:#?}",
                b.notes
            );
        }
        let r = restores(&b);
        holds(
            &r,
            "!/.snapshots/2/snapshot/**\n!/.snapshots/1/snapshot/**\n",
        );
        // Both under the temporary name, then exact, then in their place; then
        // read-only.
        let slot = format!("# {S1}: a snapshot of {S2} (ID 273; 258 on the source)");
        let child = format!(
            "# {S1}/etc: nested in it before the restore (a snapshot of {S2}/etc, ID 274; 268 on the source)"
        );
        let exact = format!("# {S1}: made exact from the backup's /.snapshots/1/snapshot, cloning");
        in_order(
            &r,
            &[
                &format!("--glob-file {RUN_DIR}/restore.globs latest /mnt/bko-target\n"),
                &slot,
                &child,
                &exact,
                &format!(" btrfs-snapshot place {t} {S1} 258 --late\n"),
                &format!("btrfs property set -ts {t}/{S1} ro true\n"),
            ],
        );
        let after = |part: &str| r.split_once(part).unwrap().1;
        holds(
            after(&slot),
            &format!(" 258 --late --new-id 273 --base {S2}\n"),
        );
        holds(
            after(&child),
            &format!(" 258 etc --late --new-id 274 --base {S2}/etc\n"),
        );
        holds(
            after(&exact),
            &format!(" --from latest:/.snapshots/1/snapshot --clone-at / --clone-from {S2} "),
        );
        // /etc stays writable: no ro for either /etc.
        lacks(&r, "/etc ro true");
        lacks(&boot(&b), "/etc ro true");
    }

    /// --btrfs-snapshots copy: format makes every slot, 2 as a snapshot of
    /// 1; the empty directory that snapshot has where 1's /etc is goes
    /// before 2's /etc (a snapshot of 1's) is made there.
    #[test]
    fn microos_copy_rmdirs_the_empty_etc() {
        // autorewritten
        let b = plan(
            &microos(),
            &["--repo", "/srv/repo", "--btrfs-snapshots", "copy"],
        );
        let t = top();
        let f = stage(&b, Stage::Format);
        in_order(
            &f,
            &[
                &format!("btrfs subvolume create {t}/{S1}\n"),
                &format!("btrfs subvolume create {t}/{S1}/etc\n"),
                &format!("btrfs subvolume snapshot {t}/{S1} {t}/{S2}\n"),
                &format!("rmdir {t}/{S2}/etc\n"),
                &format!("btrfs subvolume snapshot {t}/{S1}/etc {t}/{S2}/etc\n"),
            ],
        );
        assert_eq!(f.matches("rmdir").count(), 1, "{f}");
        holds(
            &f,
            "# @/.snapshots/2/snapshot, a snapshot of @/.snapshots/1/snapshot, has an empty directory where @/.snapshots/1/snapshot/etc is nested: @/.snapshots/2/snapshot/etc is made in its place\n",
        );
        // Read-only on both slots, last, in boot.
        in_order(&boot(&b), &["atimes-back", &format!("{t}/{S1} ro true")]);
    }

    /// The slot N, a snapshot of SOURCE, and its nested /etc, as `btrfs
    /// subvolume list` has them: the IDs ID and ID + 1.
    fn add_slot(v: &mut Value, n: u64, id: u64, source: &str) {
        // autorewritten
        for (id, parent, nested, uuid, readonly) in
            [(id, 257, "", "f", true), (id + 1, id, "/etc", "e", false)]
        {
            let source = subvolume(v, &format!("{source}{nested}"))
                .get("uuid")
                .cloned();
            let its = Obj::new()
                .set("id", id)
                .set("gen", id + 30)
                .set("parent", parent)
                .set("top_level", parent)
                .set("parent_uuid", source)
                .set(
                    "uuid",
                    format!("bc000000-0000-4000-8000-0000000000{uuid}{n}"),
                )
                .set(
                    "path",
                    format!("<FS_TREE>/@/.snapshots/{n}/snapshot{nested}"),
                )
                .set("readonly", readonly)
                .set("properties", Obj::new().set("ro", readonly.to_string()));
            list(v, "storage.btrfs.0.subvolumes").push(its.build());
        }
    }

    /// The slot N, whose ID is ID, made the default.
    fn set_default(v: &mut Value, n: u64, id: u64) {
        let its = Obj::new()
            .set("path", format!("@/.snapshots/{n}/snapshot"))
            .set("id", id);
        let subvolume = its.clone().set("gen", 302u64).set("top_level", 257u64);
        set(v, "storage.btrfs.0.default_subvolume", subvolume);
        set(v, "boot.transactional.default", its.set("snapshot", n));
    }

    /// A pending update: slot 3 the default, 2 booted.  / is still 2 (what
    /// the backup's / holds); 3 is made after the restore, from 2, before the
    /// old 1, as it starts next, and made the default then; the plan says
    /// the restored machine boots 3.
    #[test]
    fn microos_pending_update() {
        // autorewritten
        let mut v = microos();
        add_slot(&mut v, 3, 273, S2);
        set_default(&mut v, 3, 273);
        set(&mut v, "boot.transactional.pending_update", true);
        let b = plan(&v, &REPO);
        no_problems(&b);
        said(
            &b.notes,
            "transactional-update: an update was pending on the source: its default is snapshot 3 (@/.snapshots/3/snapshot), not the booted 2 (@/.snapshots/2/snapshot); the backup's / is @/.snapshots/2/snapshot, and the restored machine boots @/.snapshots/3/snapshot",
        );
        holds(
            &stage(&b, Stage::Mount),
            "mount -t btrfs -o subvol=@/.snapshots/2/snapshot /dev/vdb3 /mnt/bko-target\n",
        );
        let f = stage(&b, Stage::Format);
        lacks(&f, "set-default");
        lacks(&f, S3);
        let t = top();
        let r = restores(&b);
        holds(
            &r,
            "!/.snapshots/2/snapshot/**\n!/.snapshots/3/snapshot/**\n!/.snapshots/1/snapshot/**\n",
        );
        in_order(
            &r,
            &[
                &format!("# {S3}: a snapshot of {S2} (ID 273, as on the source)"),
                &format!("btrfs property set -ts {t}/{S3} ro true\n"),
                &format!("btrfs subvolume set-default {t}/{S3}\n"),
                &format!("# {S1}: a snapshot of {S2} (ID 27"),
            ],
        );
        // The boot stage may miss 1, not 3, which starts next.
        holds(&boot(&b), &format!("old='\\'' {S1} '\\''"));
        // A number that the dump lacks.
        set(&mut v, "boot.transactional.default.snapshot", Value::Null);
        said(
            &plan(&v, &REPO).notes,
            "its default is snapshot ? (@/.snapshots/3/snapshot), not the booted 2 ",
        );
    }

    /// The dump couldn't read the booted slot's read-only flag nor the
    /// default subvolume: the slot is read-only, as every one is, and the
    /// default, in boot.transactional too; the stages are the same, and the
    /// notes say what was taken.
    #[test]
    fn microos_unread_slot_and_default() {
        // autorewritten
        let read = microos();
        let mut v = read.clone();
        set(&mut v, "storage.btrfs.0.default_subvolume", Value::Null);
        set(&mut v, "boot.transactional.default", Value::Null);
        subvolume(&mut v, S2).put("readonly", Value::Null);
        let l = Layout::from_json(v.clone()).unwrap();
        assert_eq!(
            l.str_at(&["boot", "transactional", "default", "path"]),
            Some(S2)
        );
        let (a, b) = (plan(&read, &REPO), plan(&v, &REPO));
        no_problems(&b);
        for st in [
            Stage::Format,
            Stage::Mount,
            Stage::Restore,
            Stage::Boot,
            Stage::Close,
        ] {
            assert_eq!(stage(&b, st), stage(&a, st), "{st:?}");
        }
        for n in [
            "whether @/.snapshots/2/snapshot was read-only: restored read-only",
            "its default subvolume: taken is @/.snapshots/2/snapshot",
        ] {
            said(&b.notes, n);
            unsaid(&a.notes, n);
        }
    }

    /// `LAST_WORKING_SNAPSHOT` names a slot that gets a new ID (1, shared):
    /// the note gives both IDs; one that isn't in the layout is a problem, and
    /// so is a file without it.
    #[test]
    fn health_check_ids() {
        // autorewritten
        let with = |state: &str| {
            let mut v = microos();
            set(&mut v, "boot.transactional.health_check_state", j(state));
            plan(&v, &REPO)
        };
        let b = with(
            r#"{"last_working_btrfs_id": 258, "last_working_btrfs_id_raw": "258", "last_working_snapshot": "@/.snapshots/1/snapshot"}"#,
        );
        said(
            &b.notes,
            "health-checker: /var/lib/misc/health-check.state's LAST_WORKING_BTRFS_ID=258 names @/.snapshots/1/snapshot (LAST_WORKING_SNAPSHOT), which is ID 273 here, as planned: the boot stage rewrites the ID from the path, read back with btrfs subvolume show (258 -> 273)",
        );
        let b = with(
            r#"{"last_working_btrfs_id": 258, "last_working_btrfs_id_raw": "258", "last_working_snapshot": "@/.snapshots/9/snapshot"}"#,
        );
        problems_are(
            &b,
            &[
                "health-checker: /var/lib/misc/health-check.state's LAST_WORKING_SNAPSHOT=@/.snapshots/9/snapshot isn't a subvolume in the layout: its LAST_WORKING_BTRFS_ID=258 can't",
            ],
        );
        // The ID as the file has it, when that is no number: compared as text.
        let b = with(
            r#"{"last_working_btrfs_id": null, "last_working_btrfs_id_raw": "269 ", "last_working_snapshot": "/@/.snapshots/2/snapshot"}"#,
        );
        said(
            &b.notes,
            "LAST_WORKING_BTRFS_ID=269  names /@/.snapshots/2/snapshot (LAST_WORKING_SNAPSHOT), which is ID 269 here",
        );
        let b = with("{}");
        problems_are(
            &b,
            &[
                "health-checker: /var/lib/misc/health-check.state has no LAST_WORKING_SNAPSHOT to rewrite its LAST_WORKING_BTRFS_ID=none from",
            ],
        );
        holds(
            &boot(&b),
            "f=/mnt/bko-target/var/lib/misc/health-check.state",
        );
    }

    #[test]
    fn problems() {
        // autorewritten
        let with = |path: &str, x: Value| {
            let mut v = microos();
            set(&mut v, path, x);
            plan(&v, &REPO)
        };
        let etc = |x: Value| with("boot.transactional.etc", x);
        problems_are(
            &etc("overlay".into()),
            &["transactional-update: /etc is an overlay"],
        );
        problems_are(
            &etc("odd".into()),
            &[
                "transactional-update: the booted slot has no /etc subvolume nested in it (/etc: odd), ",
            ],
        );
        problems_are(
            &etc(Value::Null),
            &[
                "transactional-update: the booted slot has no /etc subvolume nested in it (/etc: unknown), ",
            ],
        );
        let b = plan(&microos(), &["--repo", "/srv/repo", "--reformat", "/=xfs"]);
        problems_are(
            &b,
            &["transactional-update: --reformat would rewrite /etc/fstab"],
        );
        // grub.cfg searching for a filesystem the layout doesn't have; the
        // case of one that it has doesn't matter.
        let mut searched = vec!["11111111-2222-3333-4444-55555555555A".to_string()];
        searched.push(UUID.to_uppercase());
        let b = with("boot.grub.grub_cfg.search_uuids", searched.into());
        problems_are(
            &b,
            &[
                "transactional-update: grub.cfg searches for the filesystem 11111111-2222-3333-4444-55555555555A, ",
            ],
        );
        // The loader mode: GRUB's checks for want of a known one.
        let mode = |x: Value| with("boot.transactional.loader_mode", x);
        for (b, name) in [(mode(Value::Null), ""), (mode("lilo".into()), "lilo")] {
            problems_are(
                &b,
                &[&format!(
                    "transactional-update: loader mode {name:?}, not grub or bls"
                )],
            );
            holds(&boot(&b), "# the ESP's stub, the booted slot's grub.cfg");
        }
        let mut v = microos();
        set(&mut v, "boot.transactional.loader_mode", Value::Null);
        set(&mut v, "boot.transactional.health_check_state", Value::Null);
        unsaid(&plan(&v, &REPO).notes, "health-checker");
    }

    /// A filesystem that isn't the layout's: all that the boot stage would
    /// check is on it, so it ends there.  The layout's own UUID in capitals is
    /// that problem too, but the boot stage finds the filesystem.
    #[test]
    fn an_unknown_root_filesystem() {
        // autorewritten
        let with = |uuid: &str| {
            let mut v = microos();
            set(&mut v, "boot.transactional.filesystem", uuid);
            set(&mut v, "boot.transactional.health_check_state", Value::Null);
            plan(&v, &REPO)
        };
        let b = with("0-0");
        problems_are(
            &b,
            &["transactional-update: the root filesystem 0-0 isn't one of the layout's btrfs"],
        );
        said(&b.problems, "btrfs 0-0: no target device in this layout");
        let bt = boot(&b);
        in_order(
            &bt,
            &["atimes.before", "# transactional-update: no initramfs"],
        );
        // (After the list of the snapshots to come.)
        let (_, bt) = bt.split_once(&format!("umount {}\n", top())).unwrap();
        lacks(bt, &format!("{RUN_DIR}/btrfs/"));
        for no in ["umount ", " log-copy ", "atimes-back"] {
            lacks(bt, no);
        }
        let upper = UUID.to_uppercase();
        let b = with(&upper);
        problems_are(&b, &["transactional-update: the root filesystem BC000000-"]);
        let bt = boot(&b);
        holds(
            &bt,
            &format!("mount -t btrfs -o subvolid=5,noatime /dev/vdb3 {RUN_DIR}/btrfs/{upper}\n"),
        );
        holds(&bt, &format!("old='\\'' {S1} '\\''"));
    }

    /// Without boot.transactional (Tumbleweed's and Leap's writable root),
    /// the same disk takes the old arms: Fedora's /boot/grub2 GRUB (dracut
    /// and grub2-mkconfig in the chroot, a relabel), or systemd-boot through
    /// shim; and / is fstab's, the default subvolume.
    #[test]
    fn tumbleweed_and_leap_keep_their_arms() {
        // autorewritten
        let mut v = microos();
        set(&mut v, "boot.transactional", Value::Null);
        set(&mut v, "storage.fstab.0.options", "defaults");
        set(&mut v, "boot.loader.name", "grub");
        let b = plan(&v, &REPO);
        let bt = boot(&b);
        for want in [
            "dracut --force",
            "grub2-mkconfig -o /boot/grub2/grub.cfg",
            "setfiles",
            "mount --rbind",
        ] {
            holds(&bt, want);
        }
        lacks(&bt, "grub-snapshot.cfg");
        lacks(&bt, "health-check.state");
        said(&b.notes, "UEFI GRUB 2 through shim");
        holds(
            &stage(&b, Stage::Mount),
            "mount -t btrfs -o defaults /dev/vdb3 /mnt/bko-target\n",
        );
        // Tumbleweed's systemd-boot through shim (sdbootutil).
        set(&mut v, "boot.loader.name", "systemd-boot");
        let b = plan(&v, &REPO);
        said(&b.notes, "systemd-boot through shim");
        holds(&boot(&b), "dracut --force");
    }

    /// Whether SCRIPT succeeds, and what it prints on stdout and stderr.
    fn sh(script: &str, path: &str) -> (bool, String, String) {
        let mut sh = std::process::Command::new("sh");
        let o = sh.arg("-c").arg(script).env("PATH", path).output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    /// A tree with the restored system at /t, its btrfs's top level at /top,
    /// `RUN_DIR` at /run, and a fake `btrfs subvolume show`: a directory with a
    /// .subvol file holding its ID is a subvolume.
    struct Restored {
        tree: Tree,
        t: String,
        top: String,
        path: String,
    }

    impl Restored {
        fn new(tag: &str) -> Self {
            // autorewritten
            let tree = Tree::new(tag);
            tree.dir("/t").dir("/top").dir("/run").file("/fakebin/btrfs", "#!/bin/sh\n[ \"$1 $2\" = \"subvolume show\" ] && [ -f \"$3/.subvol\" ] || { echo \"ERROR: Not a Btrfs subvolume: $3\" >&2; exit 1; }\nprintf '@\\n\\tName: \\t\\t\\tx\\n\\tSubvolume ID: \\t\\t%s\\n' \"$(cat \"$3/.subvol\")\"\n");
            executable(tree.p("/fakebin/btrfs"));
            let at = |dir: &str| tree.p(dir).display().to_string();
            let path = std::env::var("PATH").unwrap_or_default();
            let path = format!("{}:{path}", at("/fakebin"));
            Self {
                t: at("/t"),
                top: at("/top"),
                path,
                tree,
            }
        }

        fn run(&self, script: &str) -> (bool, String, String) {
            let run = format!("{}/", self.tree.p("/run").display());
            sh(&script.replace(&format!("{RUN_DIR}/"), &run), &self.path)
        }

        fn check(&self, mode: &str, kept: &[&str], old: &[&str]) -> (bool, String, String) {
            let (kept, old) = (words(kept), words(old));
            self.run(&check_script(&self.t, &self.top, mode, &kept, &old))
        }

        fn bls_slots(&self, default: &str, booted: &str, old: &[&str]) -> (bool, String, String) {
            self.run(&bls_slots_script(
                &self.t,
                &self.top,
                default,
                booted,
                &words(old),
            ))
        }

        fn remove(&self, path: &str) {
            std::fs::remove_file(self.tree.p(path)).unwrap();
        }
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    const RU: &str = "a534a4d5-21d8-64fa-7aa4-eb6434980056";

    /// A restored tree as the guest's: the ESP's stub, slot 2's grub.cfg,
    /// both slots' grub-snapshot.cfg (grub2-snapper-plugin's) and grub.cfg.
    fn grub_tree() -> Restored {
        // autorewritten
        let r = Restored::new("tu-check");
        let cfg = format!(
            "set btrfs_relative_path=\"y\"\nmenuentry 'openSUSE MicroOS' {{\n\tinsmod btrfs\n\tsearch --no-floppy --fs-uuid --set=root {RU}\n\tlinux\t/boot/vmlinuz-7.3.3-1-default root=UUID={RU}  ${{extra_cmdline}} quiet\n\tinitrd\t/boot/initrd-7.3.3-1-default\n}}\n"
        );
        let t = &r.tree;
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
        r
    }

    #[test]
    fn grub_check_runs() {
        // autorewritten
        let r = grub_tree();
        // (A UUID with a quote in it is a word of the list like any other.)
        let kept = ["BC00-0001", "o'dd", &RU.to_uppercase()];
        let (ok, out, err) = r.check("grub", &kept, &[]);
        assert!(ok && err.is_empty(), "{out}{err}");
        holds(
            &out,
            "transactional: grub: 2 snapshot entries lead to restored kernels and subvolumes",
        );
        // Another UUID (once per file).
        let (ok, _, err) = r.check("grub", &["bc00-0001"], &[]);
        assert!(!ok, "{err}");
        assert_eq!(
            err.matches("boot/grub2/grub.cfg names the filesystem")
                .count(),
            3,
            "{err}"
        );
        holds(
            &err,
            &format!(
                "boot/efi/EFI/BOOT/grub.cfg names the filesystem {RU}, which load doesn't make"
            ),
        );
        // `search -u` is --fs-uuid, and a UUID's case doesn't matter.
        r.tree
            .file("/t/boot/efi/EFI/BOOT/grub.cfg", "search -u BC00-0002\n");
        let (ok, _, err) = r.check("grub", &kept, &[]);
        assert!(!ok, "{err}");
        holds(&err, "names the filesystem BC00-0002,");
        assert!(r.check("grub", &["bc00-0002", RU], &[]).0);
        r.remove("/t/boot/efi/EFI/BOOT/grub.cfg");
        // A slot's grub.cfg gone, a slot not a subvolume, no grub.cfg at all.
        r.remove("/t/.snapshots/1/snapshot/boot/grub2/grub.cfg");
        r.remove("/top/@/.snapshots/2/snapshot/.subvol");
        r.remove("/t/boot/grub2/grub.cfg");
        let (ok, _, err) = r.check("grub", &kept, &[]);
        assert!(!ok, "{err}");
        in_order(
            &err,
            &[
                "transactional: boot/grub2/grub.cfg isn't in the restored root",
                "transactional: .snapshots/1/grub-snapshot.cfg: /.snapshots/1/snapshot/boot/grub2/grub.cfg isn't in the restored tree",
                "transactional: .snapshots/2/grub-snapshot.cfg: /@/.snapshots/2/snapshot isn't a subvolume of the restored filesystem",
                "transactional: 3 mismatches in the restored boot configuration",
            ],
        );
    }

    /// The BLS check on a restored tree as Aeon's: sdbootutil's entries
    /// (slot 1 blessed, slot 2 still counting: `+3`), the kernels on the ESP
    /// in /DIR/KVER/, each slot with its modules.
    #[test]
    fn bls_check_runs() {
        // autorewritten
        let r = Restored::new("tu-bls");
        let t = &r.tree;
        let lu = "c0000000-1111-2222-3333-444444444444";
        let entry = |n: u32| {
            format!(
                "title Aeon 20261111\nversion {n}_7.3.3-1-default\nsort-key aeon\noptions root=/dev/mapper/aeon_root root=UUID={RU} rd.luks.uuid=luks-{lu} rootflags=subvol=@/.snapshots/{n}/snapshot quiet\nlinux /aeon/7.3.3-1-default/linux-abc\ninitrd /aeon/7.3.3-1-default/initrd-{n}\n"
            )
        };
        let entry_2 = "/t/boot/efi/loader/entries/aeon-7.3.3-1-default-2+3.conf";
        t.file(
            "/t/boot/efi/loader/entries/aeon-7.3.3-1-default-1.conf",
            entry(1),
        )
        .file(entry_2, entry(2))
        .file("/t/boot/efi/aeon/7.3.3-1-default/linux-abc", "k")
        .file("/t/boot/efi/aeon/7.3.3-1-default/initrd-1", "i")
        .file("/t/boot/efi/aeon/7.3.3-1-default/initrd-2", "i")
        .file("/top/@/.snapshots/1/snapshot/.subvol", "258")
        .file("/top/@/.snapshots/2/snapshot/.subvol", "269");
        let modules =
            |n: u32| format!("/top/@/.snapshots/{n}/snapshot/usr/lib/modules/7.3.3-1-default");
        t.dir(&modules(1)).dir(&modules(2));
        let (ok, out, err) = r.check("bls", &[RU, lu], &[]);
        assert!(ok && err.is_empty(), "{out}{err}");
        holds(&out, "transactional: bls: 2 snapshot entries");
        let (ok, out, err) = r.bls_slots(S1, S1, &[]);
        assert!(ok && err.is_empty(), "{out}{err}");
        holds(
            &out,
            "the default slot @/.snapshots/1/snapshot is booted by aeon-7.3.3-1-default-1\n",
        );
        holds(&out, "each entry's kernel has its modules");
        // The default (and booted) slot's entry still counting: matched with
        // its counter stripped.
        let (ok, out, err) = r.bls_slots(&format!("/{S2}"), &format!("{S2}/"), &[]);
        assert!(ok && err.is_empty(), "{out}{err}");
        holds(
            &out,
            "the default slot @/.snapshots/2/snapshot is booted by aeon-7.3.3-1-default-2\n",
        );
        // Slot 2 booted, by an entry with a slash at each end of its path.
        t.file(
            entry_2,
            entry(2).replace(&format!("={S2}"), &format!("=/{S2}/")),
        );
        let (ok, out, err) = r.bls_slots(S1, S2, &[]);
        assert!(ok && err.is_empty(), "{out}{err}");
        t.file(entry_2, entry(2));
        // No entry boots the default slot: a mismatch; none for the booted
        // one only said.
        let gone = "transactional: bls: no BLS entry on the restored ESP boots @/.snapshots/4/snapshot, the slot the source had booted";
        let (ok, _, err) = r.bls_slots(S3, "@/.snapshots/4/snapshot", &[]);
        assert!(!ok, "{err}");
        in_order(
            &err,
            &[
                gone,
                "transactional: no BLS entry on the restored ESP boots the default slot @/.snapshots/3/snapshot",
                "transactional: 1 mismatches between the restored BLS entries and slots",
            ],
        );
        let (ok, _, err) = r.bls_slots(S1, "@/.snapshots/4/snapshot", &[]);
        assert!(ok, "{err}");
        holds(&err, gone);
        // Slot 2 without its kernel's modules (the ESP's kernel isn't its).
        std::fs::remove_dir(t.p(&modules(2))).unwrap();
        let (ok, _, err) = r.bls_slots(S1, S1, &[]);
        assert!(!ok, "{err}");
        holds(
            &err,
            "aeon-7.3.3-1-default-2+3.conf: its kernel is 7.3.3-1-default (linux /.../7.3.3-1-default/linux-*), and @/.snapshots/2/snapshot has no usr/lib/modules/7.3.3-1-default",
        );
        holds(&err, "transactional: 1 mismatches");
        // A kernel outside sdbootutil's /DIR/KVER/ (no KVER to tell): not checked.
        let linux = "linux /aeon/7.3.3-1-default/linux-abc";
        for other in ["/vmlinuz-7.3.3-1-default", "/aeon/7.3.3/linux-x/image"] {
            t.file(entry_2, entry(2).replace(linux, &format!("linux {other}")));
            assert!(r.bls_slots(S1, S1, &[]).0, "{other}");
        }
        // An initrd gone, a slot gone, the LUKS UUID not kept, no linux line.
        t.file(entry_2, entry(2).replace(linux, ""))
            .dir(&modules(2));
        r.remove("/t/boot/efi/aeon/7.3.3-1-default/initrd-2");
        r.remove("/top/@/.snapshots/1/snapshot/.subvol");
        let (ok, _, err) = r.check("bls", &[RU], &[]);
        assert!(!ok, "{err}");
        in_order(
            &err,
            &[
                "aeon-7.3.3-1-default-1.conf: rootflags=subvol=@/.snapshots/1/snapshot isn't a subvolume of the restored filesystem",
                &format!(
                    "boot/efi/loader/entries/aeon-7.3.3-1-default-1.conf names the filesystem {lu}, which load doesn't make"
                ),
                "aeon-7.3.3-1-default-2+3.conf: no linux line",
                "aeon-7.3.3-1-default-2+3.conf: /aeon/7.3.3-1-default/initrd-2 isn't on the restored ESP",
                "transactional: 5 mismatches",
            ],
        );
        // No entries at all.
        let empty = Restored::new("tu-bls-none");
        let (ok, _, err) = empty.check("bls", &[], &[]);
        assert!(!ok, "{err}");
        holds(&err, "boot/efi/loader/entries isn't on the restored ESP");
        holds(&err, "no BLS entry");
        let (ok, _, err) = empty.bls_slots(S1, S1, &[]);
        assert!(!ok, "{err}");
        holds(&err, "boots the default slot @/.snapshots/1/snapshot");
        lacks(&err, "the slot the source had booted");
    }

    /// A slot that the restore went on without: its boot entry is a warning, also
    /// where a mount left an empty subvolume in its place.  A live one's still
    /// fails, and so does an old one's that is there without its files.
    #[test]
    fn an_old_slot_that_isnt_there_is_said() {
        // autorewritten
        let r = grub_tree();
        let t = &r.tree;
        let check = |mode: &str, old: &[&str]| match mode {
            "slots" => r.bls_slots(S2, S2, old),
            _ => r.check(mode, &[RU], old),
        };
        for n in [1, 2] {
            t.file(&format!("/t/boot/efi/loader/entries/a-{n}.conf"), format!(
                "options root=UUID={RU} rootflags=subvol=@/.snapshots/{n}/snapshot\nlinux /aeon/7.3.3-1-default/linux-abc\ninitrd /aeon/7.3.3-1-default/initrd\n"
            ));
        }
        t.file("/t/boot/efi/aeon/7.3.3-1-default/linux-abc", "k")
            .file("/t/boot/efi/aeon/7.3.3-1-default/initrd", "i")
            .dir(&format!("/top/{S2}/usr/lib/modules/7.3.3-1-default"));
        // Slot 1 is there, but not all of it: a mismatch, old or not.
        r.remove("/t/.snapshots/1/snapshot/boot/grub2/grub.cfg");
        for (mode, want) in [
            (
                "grub",
                "/.snapshots/1/snapshot/boot/grub2/grub.cfg isn't in",
            ),
            ("slots", "@/.snapshots/1/snapshot has no usr/lib/modules/"),
        ] {
            let (ok, _, err) = check(mode, &[S1]);
            assert!(!ok, "{mode}: {err}");
            holds(&err, want);
        }
        std::fs::remove_dir_all(t.p(&format!("/top/{S1}"))).unwrap();
        for empty in [false, true] {
            if empty {
                // A subvolume by its name: no `.subvol` in it.
                t.dir(&format!("/top/{S1}"));
                let fake = std::fs::read_to_string(t.p("/fakebin/btrfs")).unwrap();
                let named =
                    "#!/bin/sh\ncase $3 in */1/snapshot) echo 'Subvolume ID: 9'; exit ;; esac\n";
                t.file("/fakebin/btrfs", fake.replacen("#!/bin/sh\n", named, 1));
                executable(t.p("/fakebin/btrfs"));
            }
            let said = |by: &str| {
                format!(
                    "transactional: {by} boots {S1}, a snapshot that isn't there yet: that entry starts once it is made\n"
                )
            };
            for (mode, want) in [
                ("grub", said(".snapshots/1/grub-snapshot.cfg")),
                ("bls", said("a-1.conf")),
                ("slots", String::new()),
            ] {
                let (ok, out, err) = check(mode, &[S1]);
                assert!(
                    ok && err.is_empty() && out.contains(&want),
                    "{mode} {empty}: {out}{err}"
                );
                // It is live, or it is another that is old.  (bls only asks for a
                // subvolume, slots for what is in it.)
                for old in [&[][..], &[S2]] {
                    let (ok, _, err) = check(mode, old);
                    assert_eq!(ok, empty && mode == "bls", "{mode} {old:?}: {err}");
                    lacks(&err, "isn't there yet");
                }
            }
        }
    }

    /// The ID rewritten from the path, the rest of the file byte for byte
    /// (no final newline added), its times kept; kept when it's the same;
    /// a path that isn't a subvolume fails, and so does a file without one.
    #[test]
    fn health_check_rewrite_runs() {
        // autorewritten
        let r = Restored::new("tu-hc");
        let at = format!("/t{HC_STATE}");
        let file = r.tree.p(&at);
        let state = |id: u32| {
            format!(
                "LAST_WORKING_BTRFS_ID={id}\nLAST_WORKING_SNAPSHOT=@/.snapshots/2/snapshot\nX=y"
            )
        };
        r.tree
            .file(&at, state(269))
            .file("/top/@/.snapshots/2/snapshot/.subvol", "281");
        let run = || r.run(&hc_script(&r.t, &r.top));
        let mtime = || std::fs::metadata(&file).unwrap().modified().unwrap();
        let before = mtime();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let (ok, out, err) = run();
        assert!(ok, "{out}{err}");
        holds(
            &out,
            "LAST_WORKING_BTRFS_ID 269 -> 281 (@/.snapshots/2/snapshot's ID here)",
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), state(281));
        assert_eq!(mtime(), before);
        let (ok, out, _) = run();
        assert!(ok, "{out}");
        holds(
            &out,
            "LAST_WORKING_BTRFS_ID=281 is @/.snapshots/2/snapshot's ID here too; kept",
        );
        // The path from the top level in quotes and the last line of it alone,
        // as a shell reads the file.
        let quoted = state(269).replace(S2, &format!("\"/{S2}\""));
        r.tree
            .file(&at, format!("LAST_WORKING_SNAPSHOT={S1}\n{quoted}"));
        assert!(run().0);
        holds(
            &std::fs::read_to_string(&file).unwrap(),
            "LAST_WORKING_BTRFS_ID=281\n",
        );

        r.remove("/top/@/.snapshots/2/snapshot/.subvol");
        let fails = |with: &str| {
            let (ok, _, err) = run();
            assert!(!ok, "{err}");
            holds(&err, with);
        };
        fails(
            "LAST_WORKING_SNAPSHOT=/@/.snapshots/2/snapshot isn't a subvolume of the restored filesystem",
        );
        r.tree.file(&at, "LAST_WORKING_BTRFS_ID=269\n");
        fails("health-check.state has no LAST_WORKING_SNAPSHOT");
        r.remove(&at);
        fails("health-check.state isn't in the restored /var");
    }

    /// Whatever is in a value, it is one word of the script.
    #[test]
    fn the_scripts_quote_their_values() {
        // autorewritten
        let odd = words(&["o'dd $x"]);
        let check = check_script("/a b", "/c d", "e f", &words(&["X Y"]), &odd);
        assert!(
            check.starts_with(
                "t=$(readlink -f '/a b') || exit 1; top='/c d'; kept=' x y '; old=' o'\\''dd $x '; "
            ),
            "{check}"
        );
        holds(&check, "\nif [ 'e f' = bls ]; then\n");
        let slots = bls_slots_script("/a b", "/c d", "/e f/", "/g h/", &odd);
        assert!(slots.starts_with("t=$(readlink -f '/a b') || exit 1; top='/c d'; def='e f'; boot='g h'; old=' o'\\''dd $x '; "), "{slots}");
        let state = hc_script("/a b", "/c d");
        assert!(
            state.starts_with(&format!("f='/a b{HC_STATE}'; top='/c d'\n")),
            "{state}"
        );
        // The target and grub's directory, in the step for a BIOS disk.
        let target = [&REPO[..], &["--target", "/mnt/a b"]].concat();
        holds(
            &boot(&plan(&microos(), &target)),
            "d='\\''/mnt/a b/boot/grub2/i386-pc'\\''; t='\\''/mnt/a b'\\''; ",
        );
    }

    /// Aeon (the synthetic layout): the transactional arm, not the via-shim
    /// systemd-boot one; nothing regenerated; the BLS checks; the BLS
    /// health-checker note; LUKS2 made anew (dump's default: the header not
    /// kept), its PBKDF not the token slots' minimal one, and the note that
    /// TPM2 and the recovery key don't come back.
    #[test]
    fn aeon_plan() {
        // autorewritten
        let v = aeon();
        assert_eq!(booted_root(&v).as_deref(), Some(S1));
        let b = plan(&v, &KEY);
        no_problems(&b);
        let n = &b.notes;
        for want in [
            "transactional-update: nothing is regenerated in a snapshot",
            "health-checker: on the BLS path (systemd-boot with sdbootutil) the source has no /var/lib/misc/health-check.state and keeps no subvolume IDs",
            "what the boot stage writes into the restored root: /var/log/bko-holt (this restore's log), both in @/var",
            "systemd-boot (sdbootutil): its default entry is the EFI variable LoaderEntryDefault (the source had none set), which `sdbootutil set-default-snapshot` sets and load doesn't restore; the same machine's firmware keeps it, but on a new machine (or any whose NVRAM lacks it; --no-nvram writes none either) it boots the entry it sorts first, aeon-7.3.3-1-default-1.conf, which boots the default slot (snapshot 1), as on the source",
            "LUKS2 on vda2 (luks-root-x86-64) has a systemd-tpm2 token and a systemd-recovery one, and the dump didn't keep its header (dump's default): load makes a new one (the same UUID, label and cipher), so TPM2 unlocking and the recovery key are not restored, and the passphrase load gives it (--key-file aeon_root=FILE, or typed) is its only key until `sdbootutil enroll --method=tpm2` (and `--method=recovery-key`) is run on the restored system; to keep them, dump with --keep-luks-header vda2",
            "fde-tools and sdbootutil: /etc/sysconfig/fde-tools and /etc/kernel/cmdline, entry-token and tries come back as they were",
            "LUKS2 on /dev/vdb2: every keyslot of the source is a token's",
        ] {
            said(n, want);
        }
        for no in [
            "systemd-boot through shim",
            "an update was pending",
            "boot counting",
            "the slot the source had booted",
        ] {
            unsaid(n, no);
        }

        // LUKS2 anew: the source's UUID, label and cipher; the passphrase's
        // keyslot not with the token slots' PBKDF2 at 1000 iterations.
        let asm = stage(&b, Stage::Assemble);
        let format = asm.lines().find(|l| l.starts_with("cryptsetup luksFormat"));
        let format = format.unwrap_or_else(|| panic!("{asm}"));
        for want in [
            "--type=luks2",
            "--cipher=aes-xts-plain64",
            "--key-size=512",
            "--offset=32768",
            "--label=luks-root-x86-64",
            &format!("--uuid={LUKS}"),
            "--key-file=/run/pw",
            "/dev/vdb2",
        ] {
            holds(format, want);
        }
        for no in ["--pbkdf", "1000", "sha512"] {
            lacks(format, no);
        }
        holds(
            &asm,
            "cryptsetup open --key-file=/run/pw /dev/vdb2 aeon_root\n",
        );
        lacks(&asm, "luksHeaderRestore");
        // / is slot 1, named, on the opened container; ro=vfs left out.
        let m = stage(&b, Stage::Mount);
        holds(
            &m,
            "mount -t btrfs -o compress=zstd:1,subvol=@/.snapshots/1/snapshot /dev/mapper/aeon_root /mnt/bko-target\n",
        );
        lacks(&m, "ro=vfs");

        // Boot: nothing regenerated or chrooted; the BLS check with the
        // default and booted slot; the NVRAM entry for shim; no BIOS GRUB,
        // no health-check.state.
        let bt = boot(&b);
        regenerates_nothing(&bt);
        let run: Vec<&str> = bt.lines().filter(|l| !l.starts_with('#')).collect();
        for no in [
            "grub-bios-setup",
            "health-check.state",
            "luksAddKey",
            "cryptenroll",
        ] {
            lacks(&run.join("\n"), no);
        }
        let t = top();
        in_order(
            &bt,
            &[
                &format!("mount -t btrfs -o subvolid=5,noatime /dev/mapper/aeon_root {t}\n"),
                "# each BLS entry's kernel, initrd and rootflags=subvol= are in the restored tree",
                "if [ bls = bls ]; then",
                "def=@/.snapshots/1/snapshot; boot=@/.snapshots/1/snapshot;",
                "usr/lib/modules/$kv",
                "--label 'Aeon Boot Manager' --loader '\\EFI\\systemd\\shim.efi'",
                &format!("btrfs property set -ts {t}/{S1} ro true\n"),
            ],
        );
        holds(&bt, &format!("kept='\\'' bc00-0001 {LUKS} {UUID} '\\''"));
        // Both checks' warnings show.
        let shown: Vec<bool> = b
            .stage(Stage::Boot)
            .iter()
            .filter(|c| c.argv.iter().any(|a| a.contains("; errs=;")))
            .map(|c| c.warns)
            .collect();
        assert_eq!(shown, [true, true]);

        // --no-nvram: no entry made, the same note.
        let b = plan(&v, &[&KEY[..], &["--no-nvram"]].concat());
        lacks(&boot(&b), "efibootmgr");
        said(&b.notes, "--no-nvram writes none either");
        // A health-check.state on the BLS path after all: rewritten as on GRUB.
        let mut with_state = v.clone();
        set(
            &mut with_state,
            "boot.transactional.health_check_state",
            j(
                r#"{"last_working_btrfs_id": 258, "last_working_btrfs_id_raw": "258", "last_working_snapshot": "@/.snapshots/1/snapshot"}"#,
            ),
        );
        let b = plan(&with_state, &KEY);
        unsaid(&b.notes, "health-checker: on the BLS path");
        said(
            &b.notes,
            "LAST_WORKING_BTRFS_ID=258 names @/.snapshots/1/snapshot",
        );
        holds(
            &boot(&b),
            "f=/mnt/bko-target/var/lib/misc/health-check.state",
        );
    }

    /// The same layout, not transactional (boot.transactional gone, / in
    /// fstab writable: a Tumbleweed with sdbootutil's systemd-boot): the
    /// via-shim systemd-boot arm, which the transactional one goes before.
    #[test]
    fn aeon_before_the_via_shim_arm() {
        let mut v = aeon();
        set(&mut v, "boot.transactional", Value::Null);
        set(&mut v, "storage.fstab.0.options", "compress=zstd:1");
        let b = plan(&v, &KEY);
        said(&b.notes, "systemd-boot through shim");
        unsaid(&b.notes, "transactional-update");
        unsaid(&b.notes, "LoaderEntryDefault");
        lacks(&boot(&b), "if [ bls = bls ]");
    }

    /// dump --keep-luks-header vda2: the header written back and opened with
    /// the recovery key's file, no luksFormat; the note says what the TPM2
    /// token needs on a new machine.  Without --key-file: a problem.
    #[test]
    fn aeon_kept_header() {
        // autorewritten
        let t = Tree::new("tu-aeon-hdr");
        let header = b"LUKS\xba\xbe\x00\x02 the header, not a real one";
        let file = format!("luks2-header-{LUKS}.img");
        t.file(&format!("/hdr/{file}"), header);
        let dir = t.p("/hdr").display().to_string();
        let kept = Obj::new()
            .set("device", "vda2")
            .set("luks_uuid", LUKS)
            .set("label", "luks-root-x86-64")
            .set("file", &file)
            .set("written_to", format!("/run/bko-holt/luks-headers/{file}"))
            .set("bytes", header.len())
            .set("sha256", crate::bytes::sha256_hex(header));
        let mut v = aeon();
        set(&mut v, "storage.luks_headers", vec![kept]);
        let from = [&REPO[..], &["--luks-header-dir", &dir]].concat();
        let with_key = |v: &Value, key: &str| plan(v, &[&from[..], &["--key-file", key]].concat());

        let b = with_key(&v, "aeon_root=/run/recovery-key");
        no_problems(&b);
        said(
            &b.notes,
            "LUKS2 on vda2 (luks-root-x86-64) has a systemd-tpm2 token and a systemd-recovery one, and the dump kept its header: the restored disk has the source's LUKS2 header, its volume key, recovery keyslot and tokens. The TPM2 token is sealed to the source machine's TPM (systemd-pcrlock; PCRs 4,5,7,9, FDE_SEAL_PCR_LIST in /etc/sysconfig/fde-tools): on a new machine, or after a change in the measured boot chain (PCR 5 measures the partition table), it doesn't unseal",
        );
        said(
            &b.notes,
            "`sdbootutil unenroll --method=tpm2`, then `sdbootutil enroll --method=tpm2`. load's --key-file aeon_root=FILE opens it with a key it already has: the recovery key as typed (its dashes too), without a newline",
        );
        unsaid(&b.notes, "didn't keep its header");
        unsaid(&b.notes, "every keyslot of the source is a token's");
        let asm = stage(&b, Stage::Assemble);
        holds(
            &asm,
            &format!(
                "cryptsetup luksHeaderRestore --batch-mode /dev/vdb2 --header-backup-file {dir}/{file}\n"
            ),
        );
        holds(
            &asm,
            "cryptsetup open --key-file=/run/recovery-key /dev/vdb2 aeon_root\n",
        );
        let run: Vec<&str> = asm.lines().filter(|l| !l.starts_with('#')).collect();
        for no in ["luksFormat", "luksAddKey"] {
            lacks(&run.join("\n"), no);
        }
        // Its label names it too.
        no_problems(&with_key(&v, "luks-root-x86-64=/run/rk"));
        said(
            &plan(&v, &from).problems,
            "vda2: its LUKS2 header is kept, so it opens only with a key it already has: give --key-file luks-root-x86-64=FILE",
        );

        // PCRs that the dump doesn't have; a container without a TPM2 token.
        set(&mut v, "boot.transactional.fde_seal_pcr_list", Value::Null);
        let b = with_key(&v, "aeon_root=/run/rk");
        said(
            &b.notes,
            "(systemd-pcrlock; the PCRs /etc/sysconfig/fde-tools names): ",
        );
        set_tokens(&mut v, &["systemd-recovery"]);
        let b = with_key(&v, "aeon_root=/run/rk");
        said(
            &b.notes,
            "has a systemd-recovery token, and the dump kept its header: the restored disk has the source's LUKS2 header, its volume key, recovery keyslot and tokens. load's --key-file aeon_root=FILE opens it",
        );
    }

    /// The tokens of Aeon's LUKS container.
    fn set_tokens(v: &mut Value, types: &[&str]) {
        let device = list(v, "storage.disks.0.partitions").iter_mut();
        let mut luks = device.filter_map(|p| p.get_mut("content"));
        let luks = luks
            .find(|c| c.get_str("type") == Some("crypto_LUKS"))
            .unwrap();
        let tokens = types.iter().map(|t| Obj::new().set("type", *t));
        luks.put("tokens", tokens.collect::<Vec<_>>());
    }

    /// One token of the two, or none that systemd-cryptenroll makes.
    #[test]
    fn a_container_with_one_kind_of_token() {
        // autorewritten
        let mut v = aeon();
        let mut with = |types: &[&str]| {
            set_tokens(&mut v, types);
            plan(&v, &KEY).notes
        };
        said(
            &with(&["x", "systemd-tpm2"]),
            "has a systemd-tpm2 token, and the dump didn't keep its header (dump's default): load makes a new one (the same UUID, label and cipher), so TPM2 unlocking is not restored, and the passphrase load gives it (--key-file aeon_root=FILE, or typed) is its only key until `sdbootutil enroll --method=tpm2` is run on",
        );
        said(
            &with(&["systemd-recovery"]),
            "has a systemd-recovery token, and the dump didn't keep its header (dump's default): load makes a new one (the same UUID, label and cipher), so the recovery key is not restored, and the passphrase load gives it (--key-file aeon_root=FILE, or typed) is its only key until `sdbootutil enroll --method=recovery-key` is run on",
        );
        let notes = with(&["x"]);
        unsaid(&notes, "LUKS2 on vda2 (");
        unsaid(&notes, "fde-tools and sdbootutil");
    }

    /// More slots, as transactional-update and sdbootutil leave them: 2 (a
    /// kernel update whose boots failed: `+0-3`) and 3 (pending: `+3`), 1
    /// booted, DEFAULT the default.
    fn aeon_slots(default: u64) -> Value {
        // autorewritten
        let mut v = aeon();
        add_slot(&mut v, 2, 270, S1);
        add_slot(&mut v, 3, 272, S1);
        set_default(
            &mut v,
            default,
            [258, 270, 272][usize::try_from(default).unwrap() - 1],
        );
        set(&mut v, "boot.transactional.pending_update", default != 1);
        for (n, kernel, tries) in [(2, "7.4.0-1-default", "+0-3"), (3, "7.4.1-1-default", "+3")] {
            list(&mut v, ENTRIES).push(j(&format!(r#"{{"file": "aeon-{kernel}-{n}{tries}.conf", "title": "Aeon 20261120 (Snapshot Update of #{})", "version": "{n}_{kernel}", "sort-key": "aeon", "options": "console=tty0 root=/dev/mapper/aeon_root root=UUID={UUID} rootflags=subvol=@/.snapshots/{n}/snapshot", "linux": "/aeon/{kernel}/linux-{n}", "initrd": "/aeon/{kernel}/initrd-{n}"}}"#, n - 1)));
            for file in ["linux", "initrd"] {
                let path = format!("aeon/{kernel}/{file}-{n}");
                let file = Obj::new().set("path", path).set("size", 1);
                list(&mut v, "boot.esps.0.contents.files").push(file.build());
            }
        }
        v
    }

    const ENTRIES: &str = "boot.systemd_boot.entries";
    const ENTRY_DEFAULT: &str = "boot.efi.loader_interface.loader_entry_default";

    #[test]
    fn aeon_counted_entries() {
        // autorewritten
        // Pending update: 3 the default, its entry sorted first.
        let b = plan(&aeon_slots(3), &KEY);
        no_problems(&b);
        let n = &b.notes;
        said(
            n,
            "transactional-update: an update was pending on the source: its default is snapshot 3 (@/.snapshots/3/snapshot), not the booted 1",
        );
        said(
            n,
            "systemd-boot's boot counting: aeon-7.4.0-1-default-2+0-3.conf (0 tries left, 3 done), aeon-7.4.1-1-default-3+3.conf (3 tries left, 0 done) come back as restored",
        );
        said(
            n,
            "it boots the entry it sorts first, aeon-7.4.1-1-default-3+3.conf, which boots the default slot (snapshot 3), as on the source",
        );
        unsaid(n, "has no tries left");
        unsaid(n, "the slot the source had booted");
        holds(
            &boot(&b),
            "def=@/.snapshots/3/snapshot; boot=@/.snapshots/1/snapshot;",
        );
        // 2 the default, its entry out of tries: sorted last, so a new
        // machine boots 3's; the note says how to put it right.
        let b = plan(&aeon_slots(2), &KEY);
        no_problems(&b);
        said(
            &b.notes,
            "systemd-boot: the default slot's entry aeon-7.4.0-1-default-2+0-3.conf has no tries left",
        );
        said(
            &b.notes,
            "it boots the entry it sorts first, aeon-7.4.1-1-default-3+3.conf, which boots snapshot 3 (@/.snapshots/3/snapshot), not the default slot: `sdbootutil set-default-snapshot 2` on the restored machine puts it right",
        );
        // 1 the default (a rollback: sdbootutil set LoaderEntryDefault),
        // 3's entry sorted first.
        let mut v = aeon_slots(1);
        set(&mut v, ENTRY_DEFAULT, "aeon-7.3.3-1-default-1.conf");
        let n = plan(&v, &KEY).notes;
        said(
            &n,
            "LoaderEntryDefault (the source's is aeon-7.3.3-1-default-1.conf)",
        );
        said(
            &n,
            "which boots snapshot 3 (@/.snapshots/3/snapshot), not the default slot: `sdbootutil set-default-snapshot 1`",
        );
        // loader.conf's default instead of the order.
        set(
            &mut v,
            "boot.systemd_boot.loader_conf",
            j(r#"{"default": "aeon-*"}"#),
        );
        said(
            &plan(&v, &KEY).notes,
            "loader.conf's `default aeon-*` (restored) picks the entry",
        );
        // Firmware without EFI variables has no default entry.
        set(&mut v, "boot.loader.firmware", "bios");
        if v.at(&["firmware", "mode"]).is_some() {
            set(&mut v, "firmware.mode", "bios");
        }
        unsaid(&plan(&v, &KEY).notes, "LoaderEntryDefault");
    }

    /// What load can't restore without regenerating: the default slot with
    /// no entry, an entry whose kernel isn't on the ESP or whose slot isn't
    /// in the layout; the booted slot without one is a note.
    #[test]
    fn aeon_problems() {
        // autorewritten
        let mut v = aeon_slots(3);
        list(&mut v, ENTRIES).retain(|e| !e.get_str("file").unwrap().contains("-3+3"));
        let no_default = "transactional-update (BLS): no loader entry boots the default slot, snapshot 3 (@/.snapshots/3/snapshot; no rootflags=subvol= names it): nothing is regenerated (no sdbootutil), so the restored machine couldn't boot it";
        assert_eq!(plan(&v, &KEY).problems, [no_default]);
        // Booted 1 without its entry: a note (the restored machine boots
        // the default), not a problem.
        let mut v = aeon_slots(3);
        list(&mut v, ENTRIES).remove(0);
        let b = plan(&v, &KEY);
        no_problems(&b);
        said(
            &b.notes,
            "transactional-update (BLS): no loader entry boots snapshot 1 (@/.snapshots/1/snapshot), the slot the source had booted",
        );

        let with = |path: &str, x: Value| {
            let mut v = aeon();
            set(&mut v, &format!("{ENTRIES}.0.{path}"), x);
            plan(&v, &KEY).problems
        };
        let entry = "transactional-update (BLS): aeon-7.3.3-1-default-1.conf";
        let not_on_esp = |file: &str| {
            format!(
                "{entry}'s {file} isn't on the source's ESP (boot.esps' files): nothing is regenerated, so the restored entry would boot nothing"
            )
        };
        assert_eq!(
            with("linux", "/aeon/7.3.3-1-default/linux-gone".into()),
            [not_on_esp("linux /aeon/7.3.3-1-default/linux-gone")]
        );
        assert_eq!(
            with("linux", Value::Null),
            [format!(
                "{entry} has no linux line, which the boot stage's check refuses"
            )]
        );
        // RustAudit1 H4-03: every initrd line (initrds) is checked, not
        // only the last (initrd); without initrds, initrd alone.
        let v = aeon();
        let its = |key: &str| {
            v.str_at(&["boot", "systemd_boot", "entries", "0", key])
                .unwrap()
        };
        assert_eq!(
            with(
                "initrds",
                vec!["/aeon/ucode-gone.img", its("initrd")].into()
            ),
            [not_on_esp("initrd /aeon/ucode-gone.img")]
        );
        assert_eq!(
            with("initrd", "/aeon/initrd-gone".into()),
            [not_on_esp("initrd /aeon/initrd-gone")]
        );
        // The ESP is FAT: names in another case are the same.
        assert!(with("linux", its("linux").to_uppercase().into()).is_empty());

        // A default with slashes around it is the same slot.
        let mut v = aeon();
        set(&mut v, "boot.transactional.default.path", format!("/{S1}/"));
        no_problems(&plan(&v, &KEY));

        // An entry for a slot that isn't in the layout, or for none.
        let options = its("options");
        let slot = "rootflags=subvol=@/.snapshots/1/snapshot";
        let mut v = aeon();
        for (its, problem) in [
            (
                "rootflags=subvol=@/.snapshots/9/snapshot",
                " boots rootflags=subvol=@/.snapshots/9/snapshot, which isn't a subvolume in the layout",
            ),
            ("quiet", " has no rootflags=subvol= to tell its slot by"),
        ] {
            set(
                &mut v,
                &format!("{ENTRIES}.0.options"),
                options.replace(slot, its),
            );
            let b = plan(&v, &KEY);
            problems_are(
                &b,
                &[
                    &format!("{entry}{problem}"),
                    "transactional-update (BLS): no loader entry boots the default slot, snapshot 1",
                ],
            );
            // The default is the booted slot: said once, as the problem.
            unsaid(&b.notes, "the slot the source had booted");
            let number = if its == "quiet" {
                "? ()"
            } else {
                "9 (@/.snapshots/9/snapshot)"
            };
            said(
                &b.notes,
                &format!(
                    "aeon-7.3.3-1-default-1.conf, which boots snapshot {number}, not the default slot: `sdbootutil set-default-snapshot 1`"
                ),
            );
        }
        set(&mut v, ENTRIES, j("[]"));
        let b = plan(&v, &KEY);
        problems_are(
            &b,
            &["transactional-update (BLS): the dump has no loader entry"],
        );
        unsaid(&b.notes, "LoaderEntryDefault");
    }

    #[test]
    fn bls_counters() {
        // autorewritten
        for (file, id, tries) in [
            (
                "aeon-7.3.3-1-default-1.conf",
                "aeon-7.3.3-1-default-1",
                None,
            ),
            (
                "aeon-7.3.3-1-default-1+3.conf",
                "aeon-7.3.3-1-default-1",
                Some((3, 0)),
            ),
            (
                "aeon-7.3.3-1-default-1+0-3.conf",
                "aeon-7.3.3-1-default-1",
                Some((0, 3)),
            ),
            // UKIs (Type #2 entries) count in their names too (docs/design/kde-linux.md).
            (
                "kde-linux_202611240254+3.efi",
                "kde-linux_202611240254",
                Some((3, 0)),
            ),
            (
                "kde-linux_202611270255+2-0.efi",
                "kde-linux_202611270255",
                Some((2, 0)),
            ),
            (
                "kde-linux_202611270255+0-3.efi",
                "kde-linux_202611270255",
                Some((0, 3)),
            ),
            ("kde-linux_202611270255.efi", "kde-linux_202611270255", None),
            // One suffix goes, the last `+` counts.
            ("x+3", "x", Some((3, 0))),
            ("x.efi.conf", "x.efi", None),
            ("x+1+2-3.conf", "x+1", Some((2, 3))),
            ("x++3.conf", "x+", Some((3, 0))),
            ("x+18446744073709551615", "x", Some((u64::MAX, 0))),
            // No counter: no number, more than one can hold, or no ID.
            ("x+y.conf", "x+y", None),
            ("x+.conf", "x+", None),
            ("x+3-.conf", "x+3-", None),
            ("x+-3.conf", "x+-3", None),
            ("x+3-1-2.conf", "x+3-1-2", None),
            ("x+ 3.conf", "x+ 3", None),
            ("x+18446744073709551616", "x+18446744073709551616", None),
            ("+3.conf", "+3", None),
            ("", "", None),
        ] {
            assert_eq!(bls_counter(file), (id.to_string(), tries), "{file}");
        }
    }

    #[test]
    fn entry_slots() {
        // autorewritten
        for (options, slot) in [
            (
                "root=UUID=x rootflags=subvol=/@/.snapshots/2/snapshot/ quiet",
                Some(S2),
            ),
            (
                "rootflags=compress=zstd,subvol=@/a rootflags=subvol=@/b",
                Some("@/b"),
            ),
            (
                "rootflags=subvol=@/a,subvol=@/b,ro rootflags=ro",
                Some("@/b"),
            ),
            ("rootflags=subvol=/", Some("")),
            ("rootflags=compress=zstd root=UUID=x", None),
            ("rootflags=subvolid=5 subvol=@/a", None),
        ] {
            assert_eq!(entry_slot(options).as_deref(), slot, "{options}");
        }
    }

    #[test]
    fn versions_in_order() {
        // autorewritten
        use std::cmp::Ordering::{self, Equal, Greater, Less};
        let long = "1".repeat(40);
        let cases: [(&str, &str, Ordering); 16] = [
            ("10_7.3.3-1-default", "9_7.3.3-1-default", Greater),
            ("1_7.3.3", "1_7.3.10", Less),
            ("1_7.3.3", "1_7.3.3", Equal),
            ("1.0~rc1", "1.0", Less),
            ("1.0~rc1", "1.0~rc2", Less),
            ("~", "", Less),
            ("~", "a", Less),
            ("007", "7", Equal),
            ("007a", "7b", Less),
            ("0", "00", Equal),
            ("19", "21", Less),
            ("1a", "1", Greater),
            ("a", "1", Less),
            ("a", "b", Less),
            ("a-", "a.", Less),
            (&long, "99999999999999999999", Greater),
        ];
        for (a, b, order) in cases {
            assert_eq!(vercmp(a, b), order, "{a} {b}");
            assert_eq!(vercmp(b, a), order.reverse(), "{b} {a}");
        }
    }

    fn files(sorted: &[&Value]) -> Vec<String> {
        sorted
            .iter()
            .filter_map(|e| e.get_str("file"))
            .map(str::to_string)
            .collect()
    }

    /// systemd-boot's menu, each entry before the next by one thing alone.
    #[test]
    fn boot_entries_in_menu_order() {
        // autorewritten
        let entry = |file: &str, sort_key: Option<&str>, machine: Option<&str>, version: &str| {
            let its = Obj::new().set("file", file).set("version", version);
            its.set_some("sort-key", sort_key)
                .set_some("machine-id", machine)
                .build()
        };
        let menu = [
            // The version, by its numbers, whatever the ID.
            entry("a-2+3.conf", Some("aeon"), None, "10_7"),
            entry("a-10.conf", Some("aeon"), None, "2_7"),
            entry("a-1.conf", Some("aeon"), None, "1_7"),
            // The machine-id, before the version.
            entry("a-4.conf", Some("aeon"), Some("m"), "4_7"),
            entry("a-5.conf", Some("aeon"), Some("n"), "5_7"),
            // The sort-key; then the ID, the tries left, the tries done.
            entry("b-9.conf", Some("b"), None, "9"),
            entry("b-8+3.conf", Some("b"), None, "9"),
            entry("b-8+2-1.conf", Some("b"), None, "9"),
            entry("b-8+2-2.conf", Some("b"), None, "9"),
            entry("b-8.conf", Some("b"), None, "9"),
            // No sort-key: by ID, not by machine-id or version.
            entry("old-2.conf", None, Some("z"), "1"),
            entry("old-1.conf", None, Some("a"), "9"),
            // No tries left.
            entry("a-3+0-3.conf", Some("aeon"), None, "3_7"),
            entry("old-3+0.conf", None, None, "3"),
        ];
        let want = files(&menu.iter().collect::<Vec<_>>());
        for step in [1, 3, 5, 9, 11, 13] {
            let list: Vec<Value> = (0..menu.len())
                .map(|i| menu[i * step % menu.len()].clone())
                .collect();
            assert_eq!(files(&bls_sorted(&list)), want, "step {step}");
        }
        assert!(bls_sorted(&[]).is_empty());
    }

    /// Entries of one ID, some without a tries counter, in any order a
    /// layout lists them: always one order (sort_by may panic on one that
    /// contradicts itself), the one a dump's own list, by name, gives.
    #[test]
    fn boot_entries_of_one_id_have_one_order() {
        // autorewritten
        let mut names: Vec<String> = (1..=30).rev().map(|n| format!("aeon+{n}.conf")).collect();
        names.push("aeon.conf".into());
        for step in 1..names.len() {
            // 31 is a prime: each step gives another order.
            let list: Vec<Value> = (0..names.len())
                .map(|i| {
                    Obj::new()
                        .set("file", &names[i * step % names.len()])
                        .build()
                })
                .collect();
            assert_eq!(files(&bls_sorted(&list)), names, "step {step}");
        }
    }

    /// A read-only subvolume nested in a shared snapshot is read-only again,
    /// whether or not its slot is; and in a writable slot the atimes list
    /// leaves it out.
    #[test]
    fn mutation_a_read_only_child_is_read_only_again() {
        // autorewritten
        let child = format!("{S1}/etc");
        for slot_is_ro in [true, false] {
            let mut v = microos();
            subvolume(&mut v, S1).put("readonly", slot_is_ro);
            subvolume(&mut v, &child).put("readonly", true);
            let r = restores(&plan(&v, &REPO));
            holds(
                &r,
                &format!("btrfs property set -ts {}/{child} ro true\n", top()),
            );
            if !slot_is_ro {
                holds(&r, "-o -path /mnt/bko-target/.snapshots/1/snapshot/etc ");
            }
        }
    }
}
