//! `load` for `SteamOS` 3 (docs/design/steamos.md, S4).  The mount stage
//! builds the backup's tree from the dump's eight partition roles: the slot
//! the dump ran from ("self") at `/`, `/var` and `/efi`, the ESP at `/esp`,
//! home at `/home`, and the other slot as a chroot at `/var/mnt`,
//! `/var/mnt/var` and `/var/mnt/efi` (what `/mnt`, a symlink on the rootfs,
//! leads to).  Which slot is which comes from the dump, never from the boot
//! records: after an update that wasn't rebooted into, those select the
//! other one.  The boot stage regenerates nothing: every PARTUUID and fsid
//! that the partsets, the `grub.cfg`s and GRUB's embedded config name is
//! kept.  It checks that they agree in the restored tree, makes the UEFI
//! entries, writes its log where the running system's /var/log is, and ends
//! as every Linux boot stage does (each rootfs's `ro` put back last).

use super::commands::{Builder, Cmd, log_copy};
use crate::json::Value;
use crate::steamos::{ETC_UPPER, LABELS, SLOTS, tree_path};

/// What a restored `SteamOS` tree has once the restore is done: the image's
/// identity on the rootfs at `/`.
pub const MARKER: &str = crate::steamos::MANIFEST;
/// Where the boot stage's log goes: home's offload directory, which the
/// running system binds over /var/log.
pub const LOG: &str = "home/.steamos/offload/var/log/bko-holt";

/// The layout's boot.steamos, when the source is `SteamOS`.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "steamos"])
        .filter(|v| v.as_object().is_some())
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

fn objs(v: Option<&Value>) -> Vec<&Value> {
    v.and_then(Value::as_array).into_iter().flatten().collect()
}

fn strs(v: Option<&Value>) -> Vec<String> {
    let texts = objs(v).into_iter().filter_map(Value::as_str);
    texts.map(str::to_string).collect()
}

/// Whether PATH says true: false, null, missing and any other value don't.
fn yes(v: &Value, path: &[&str]) -> bool {
    v.bool_at(path) == Some(true)
}

/// Whether V has anything at PATH.  Nothing, or null: the dump looked and
/// found none, or it didn't look.
fn present(v: &Value, path: &[&str]) -> bool {
    v.at(path).is_some_and(|x| !x.is_null())
}

/// The dump's booted slot, A or B.
fn self_slot(st: &Value) -> Option<String> {
    s(st, "self").filter(|x| SLOTS.contains(&x.as_str()))
}

/// The partition role named LABEL.
fn role<'a>(st: &'a Value, label: &str) -> Option<&'a Value> {
    let mut roles = st.arr_at(&["roles"]).iter();
    roles.find(|r| r.get_str("partlabel") == Some(label))
}

/// What the dump has as K ("device", "uuid", ...) of the role LABEL.
fn role_str<'a>(st: &'a Value, label: &str, k: &str) -> Option<&'a str> {
    role(st, label)?.get_str(k)
}

/// Slot X's part of the dump.
fn slot<'a>(st: &'a Value, x: &str) -> Option<&'a Value> {
    let mut slots = st.arr_at(&["slots"]).iter();
    slots.find(|v| v.get_str("slot") == Some(x))
}

/// Whether slot X's part of the dump has `true` at PATH.
fn slot_says(st: &Value, x: &str, path: &[&str]) -> bool {
    slot(st, x).is_some_and(|v| yes(v, path))
}

/// Slot X's boot record's own loader, as the dump found it: the value, and
/// whether it was a program on that slot's efi partition (None: the record
/// names none, or the dump is from before bko-holt looked).
fn own_loader(st: &Value, x: &str) -> Option<(String, bool)> {
    let l = slot(st, x)?.get("loader")?;
    Some((s(l, "value")?, yes(l, &["efi_program"])))
}

/// What the dump found missing of slot X's GRUB on its efi partition, which
/// is restored so.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Lacks {
    /// No grubx64.efi.
    grub: bool,
    /// A grubx64.efi that steamcl passes over: not a valid program.
    program: bool,
    /// No grub.cfg.
    cfg: bool,
}

impl Lacks {
    /// The same in words, after "slot X had"; None: nothing is missing.
    fn words(self) -> Option<&'static str> {
        // autorewritten
        if self.grub && self.cfg {
            // The system image's never-updated B has only the partsets.
            Some("no GRUB on the source (never installed or updated)")
        } else if self.grub {
            Some("no EFI/steamos/grubx64.efi on the source")
        } else if self.program {
            Some(
                "an EFI/steamos/grubx64.efi on the source that isn't a valid x86-64 EFI program, so steamcl passes over it",
            )
        } else if self.cfg {
            Some("no EFI/steamos/grub.cfg on the source")
        } else {
            None
        }
    }
}

/// Slot X's `Lacks`; none when its efi partition wasn't read (a problem).
fn lacks(st: &Value, x: &str) -> Lacks {
    // autorewritten
    let Some(v) = slot(st, x).filter(|v| yes(v, &["read", "efi"])) else {
        return Lacks::default();
    };
    Lacks {
        grub: !present(v, &["grubx64_efi"]),
        // An older dump doesn't say: taken for a program.
        program: v.bool_at(&["grubx64_efi", "efi_program"]) == Some(false),
        cfg: !present(v, &["grub_cfg"]),
    }
}

/// Where the restored tree under the target directory T has the path AT.
fn on_target(t: &str, at: &str) -> String {
    if at == "/" {
        t.to_string()
    } else {
        format!("{t}{at}")
    }
}

/// Why load doesn't take FLAG, which changes a partition's name or size.
pub(crate) fn not_with(flag: &str) -> String {
    format!(
        "SteamOS with {flag} isn't restored in version 1: the partsets name every partition by its PARTUUID, and home's size is SteamOS's own to grow at its first boot"
    )
}

/// Whether E, a line of the dump's fstab, is one of the eight partitions at
/// its own place in the tree (the image's fstab has /efi, /esp and /home).
/// A line whose device the dump doesn't name counts by its place.
pub fn fstab_of_the_eight(layout: &Value, e: &Value) -> bool {
    // autorewritten
    let Some(st) = of(layout) else { return false };
    let Some(slf) = self_slot(st) else {
        return false;
    };
    let place = e.get_str("file");
    let device = e.get_str("resolves_to");
    LABELS.iter().any(|l| {
        tree_path(l, &slf) == place
            && role(st, l).is_some_and(|r| device.is_none() || r.get_str("device") == device)
    })
}

/// Whether the btrfs FS (storage.btrfs) is one of the two rootfs.
pub fn is_rootfs(layout: &Value, fs: &Value) -> bool {
    of(layout).is_some_and(|st| is_rootfs_of(st, fs))
}

/// The same, of the dump's boot.steamos.
pub fn is_rootfs_of(st: &Value, fs: &Value) -> bool {
    let devices = strs(fs.get("devices"));
    SLOTS.iter().any(|x| {
        role_str(st, &format!("rootfs-{x}"), "device")
            .is_some_and(|dev| devices.iter().any(|d| d == dev))
    })
}

/// The partitions boot.steamos ST has as not read (dump warns of them too).
pub(crate) fn unread(st: &Value) -> Vec<String> {
    // autorewritten
    let mut unread = Vec::new();
    for x in SLOTS {
        for k in ["efi", "rootfs", "var"] {
            let label = format!("{k}-{x}");
            let read = slot(st, x).is_some_and(|v| yes(v, &["read", k]));
            if !read && role(st, &label).is_some() {
                unread.push(label);
            }
        }
    }
    if !present(st, &["esp"]) && role(st, "esp").is_some() {
        unread.push("esp".into());
    }
    unread
}

/// The roles whose partition is on the disk D.
pub fn roles_on(st: &Value, d: &super::layout::Disk) -> Vec<&'static str> {
    let on_d = |dev: &str| d.parts.iter().any(|p| p.name == dev);
    let mut roles = LABELS.to_vec();
    roles.retain(|l| role_str(st, l, "device").is_some_and(on_d));
    roles
}

/// `dump`'s warnings for the report V of a `SteamOS` system: each other disk in
/// use (a Steam Deck's SD card), whose files aren't in the backup, with the
/// option that answers it; none where load leaves them all in
/// (`steamos_layout_problems`).
pub(crate) fn dump_warnings(v: &Value) -> Vec<(String, Option<&'static str>)> {
    // autorewritten
    // Before the layout, which only a SteamOS dump is to pay for.
    let Some(st) = of(v) else { return Vec::new() };
    let Ok(layout) = super::layout::Layout::from_json(v.clone()) else {
        return Vec::new();
    };
    let (mut system, mut others) = (Vec::new(), Vec::new());
    for d in layout.disks.iter().filter(|d| d.used) {
        let its_own = !roles_on(st, d).is_empty();
        let list = if its_own { &mut system } else { &mut others };
        list.push(d.name.clone());
    }
    let option = super::unbacked::cant_leave_out(&layout, &others, &system)
        .is_none()
        .then_some("--leave-out-disk");
    let only = system.join(" --only-disk ");
    let warning = |n: &String| {
        let unless = option.map_or_else(String::new, |o| {
            format!(" unless it is told to leave that disk out ({o} {n})")
        });
        let text = format!(
            "SteamOS: disk {n} isn't the system's, so its files are not in the backup, and a restore would leave it empty: load refuses this layout{unless}; a dump with --only-disk {only} doesn't list it"
        );
        (text, option)
    };
    others.iter().map(warning).collect()
}

/// One of the eight partitions, as the check wants it on the target.
#[derive(Debug, Clone, PartialEq)]
pub struct RoleWant {
    pub label: String,
    /// The target disk's node and the partition's number and node on it.
    pub disk: String,
    pub number: u32,
    pub node: String,
    pub partuuid: String,
    /// The filesystem's UUID (a rootfs's fsid).
    pub uuid: String,
}

/// What the check wants of the restored tree, from the dump.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Want {
    pub slf: String,
    /// The slot steamcl's rule selected when the dump was made.
    pub selected: String,
    pub roles: Vec<RoleWant>,
    /// The root disk's other named partitions (a partsets file may list
    /// them): name, PARTUUID.
    pub others: Vec<(String, String)>,
    /// The slots that had no grubx64.efi on the source, the ones whose
    /// grubx64.efi was no program, and the ones that had no grub.cfg.
    pub no_grub: Vec<String>,
    pub bad_grub: Vec<String>,
    pub no_cfg: Vec<String>,
    /// The slots whose boot record named a loader that was a program.
    pub loaders: Vec<String>,
}

/// The check's fixed part.  Before it, the header sets `t`, `self`, `other`
/// and `sel`, and the functions `pu LABEL` (a role's PARTUUID), `fsid SLOT`,
/// `extra "NAME PARTUUID"` (one of the disk's other partitions), `nogrub
/// SLOT`, `badgrub SLOT`, `nocfg SLOT`, `ownldr SLOT` and `devs` (a `gpt` line a role and an `rfs` line a rootfs).
const CHECK: &str = r#"errs=; nbad=0
err() { errs="${errs}steamos: $*
"; nbad=$((nbad + 1)); }
# A program steamcl starts (its valid_efi_binary): 512 bytes, MZ, a PE header
# before 0x180, x86-64.
prog() {
  [ -f "$1" ] || return 1
  dd if="$1" bs=512 count=1 2>/dev/null | od -An -v -tu1 | awk '
    { for (i = 1; i <= NF; i++) b[n++] = $i }
    END { if (n < 512 || b[0] != 77 || b[1] != 90) exit 1
      p = b[60] + 256 * b[61] + 65536 * b[62] + 16777216 * b[63]
      if (p >= 384) exit 1
      exit !(b[p] == 80 && b[p+1] == 69 && b[p+2] == 0 && b[p+3] == 0 && b[p+4] == 100 && b[p+5] == 134) }'
}
# The loader slot $1's boot record names, whose efi partition is at $2: into
# `lv` the value, `lp` the file (a relative path is from \SteamOS); fails
# unless it is a program there.
ldr() {
  lv=; lp=
  [ -f "$t/esp/SteamOS/conf/$1.conf" ] || return 1
  lv=$(awk '
    /^[ \t]*#/ { next }
    { p = match($0, /[:=]/); if (!p) next
      key = substr($0, 1, p - 1); v = substr($0, p + 1)
      gsub(/^[ \t]+|[ \t\r]+$/, "", key); gsub(/^[ \t]+|[ \t\r]+$/, "", v)
      if (key == "loader") l = v }
    END { print l }' "$t/esp/SteamOS/conf/$1.conf")
  [ -n "$lv" ] || return 1
  lp=$(printf '%s' "$lv" | tr '\\' /)
  case $lp in /*) ;; *) lp=/SteamOS/$lp ;; esac
  case $lp/ in */../*) return 1 ;; esac
  lp=$2$lp
  prog "$lp"
}
lc() { printf '%s' "$1" | tr 'A-Z' 'a-z' | tr -d ' \t\r'; }
for f in steamos/steamcl.efi boot/bootx64.efi; do
  [ -f "$t/esp/efi/$f" ] || err "efi/$f isn't on the restored ESP"
done
# The target's own GPT, and each rootfs's own superblock.
gpt() {
  u=$(sfdisk --part-uuid "$2" "$3" 2>/dev/null) || u=
  u=$(lc "$u")
  [ "$u" = "$(pu "$1")" ] || err "$1 ($2, partition $3) has PARTUUID ${u:-(unreadable)}, not $(pu "$1"), which the partsets name"
}
rfs() {
  u=$(btrfs inspect-internal dump-super "$2" 2>/dev/null | awk '$1 == "fsid" { print $2; exit }')
  u=$(lc "$u")
  [ "$u" = "$(fsid "$1")" ] || err "rootfs-$1 ($2) has fsid ${u:-(unreadable)}, not $(fsid "$1")"
}
devs
[ "$(fsid A)" != "$(fsid B)" ] || err "rootfs-A and rootfs-B have one fsid ($(fsid A)): GRUB finds either"
# Each efi partition's partsets: every line the GPT's, every name there.
psf() {
  f=$1/$3
  if [ ! -f "$f" ]; then
    [ "$3" = dev ] || err "efi-$2: SteamOS/partsets/$3 isn't there"
    return 0
  fi
  seen=:
  while read -r l || [ -n "$l" ]; do
    l=$(printf '%s' "$l" | tr -d '\r' | tr '\t' ' ')
    case $l in ''|'#'*) continue ;; esac
    u=${l##* }; n=${l% *}
    while [ "$n" != "${n% }" ]; do n=${n% }; done
    seen=$seen$n:
    lab=$n
    case $n in
      efi|rootfs|var)
        case $3 in
          self) lab=$n-$2 ;;
          other) if [ "$2" = A ]; then lab=$n-B; else lab=$n-A; fi ;;
          A|B) lab=$n-$3 ;;
        esac ;;
    esac
    w=$(pu "$lab")
    if [ -n "$w" ]; then
      [ "$(lc "$u")" = "$w" ] || err "efi-$2: SteamOS/partsets/$3 says $n is $u, but $lab is $w"
    else
      extra "$n $(lc "$u")" || err "efi-$2: SteamOS/partsets/$3 names $n ($u), not a partition of this disk"
    fi
  done <"$f"
  case $3 in
    all) need="esp efi-A efi-B rootfs-A rootfs-B var-A var-B home" ;;
    shared) need="esp home" ;;
    dev) need= ;;
    *) need="efi rootfs var" ;;
  esac
  for n in $need; do
    case $seen in *":$n:"*) ;; *) err "efi-$2: SteamOS/partsets/$3 doesn't name $n" ;; esac
  done
}
# What slot $1 lacked on the source ($2) it may lack here, unless steamcl boots
# it by that.
lacked() {
  echo "steamos: warning: slot $1 had $2 on the source: restored so, and it boots nothing by GRUB" >&2
  if [ "$1" = "$sel" ] && ! ldr "$1" "$3"; then err "slot $1, which steamcl boots, has no GRUB that boots"; fi
}
# A slot's GRUB leads to that slot's own rootfs, kernel and initramfs: the
# first linux line, the last search before it and the first initrd after it.
gr() {
  c=$3/EFI/steamos/grub.cfg
  g=$3/EFI/steamos/grubx64.efi
  [ -f "$c" ] || nocfg "$1" || err "efi-$1: EFI/steamos/grub.cfg isn't there"
  if ! prog "$g"; then
    if nogrub "$1"; then lacked "$1" "no EFI/steamos/grubx64.efi" "$3"; return 0; fi
    if [ ! -f "$g" ]; then err "efi-$1: EFI/steamos/grubx64.efi isn't there"
    elif badgrub "$1"; then lacked "$1" "an EFI/steamos/grubx64.efi that isn't a valid x86-64 EFI program" "$3"; return 0
    else err "efi-$1: EFI/steamos/grubx64.efi isn't a valid x86-64 EFI program"; fi
  fi
  if [ ! -f "$c" ]; then
    if nocfg "$1"; then lacked "$1" "no EFI/steamos/grub.cfg" "$3"; fi
    return 0
  fi
  v=$(awk '
    { i = 1; if ($1 == "steamenv_boot") i = 2 }
    $i == "search" && k == "" {
      kind = ""; val = ""
      for (j = i + 1; j <= NF; j++) {
        if ($j == "--fs-uuid" || $j == "-u") kind = "fs-uuid"
        else if ($j == "--part-uuid") kind = "part-uuid"
        else if ($j == "--label" || $j == "-l") kind = "label"
        else if ($j == "--file" || $j == "-f") kind = "file"
        if ($j !~ /^-/) val = $j
      }
      gsub(/[\042\047]/, "", val)
      if (kind != "") { sk = kind; sv = val }
    }
    $i == "linux" && k == "" { k = $(i + 1) }
    $i == "initrd" && k != "" && ini == "" { for (j = i + 1; j <= NF; j++) ini = ini " " $j }
    END { print sk; print sv; print k; print ini }' "$c")
  sk=$(printf '%s\n' "$v" | sed -n 1p); sv=$(lc "$(printf '%s\n' "$v" | sed -n 2p)")
  k=$(printf '%s\n' "$v" | sed -n 3p); i=$(printf '%s\n' "$v" | sed -n 4p)
  case $sk in
    fs-uuid) [ "$sv" = "$(fsid "$1")" ] || err "efi-$1: grub.cfg searches for the filesystem $sv, not rootfs-$1's ($(fsid "$1"))" ;;
    part-uuid) [ "$sv" = "$(pu "rootfs-$1")" ] || err "efi-$1: grub.cfg searches for the partition $sv, not rootfs-$1 ($(pu "rootfs-$1"))" ;;
    '') err "efi-$1: grub.cfg has no search before its linux line" ;;
    *) err "efi-$1: grub.cfg searches by $sk ($sv), not for rootfs-$1" ;;
  esac
  if [ -z "$k" ]; then err "efi-$1: grub.cfg has no linux line"; return 0; fi
  [ -n "$i" ] || err "efi-$1: grub.cfg has no initrd after its linux line"
  set -f
  for p in $k $i; do
    b=${p#\(*\)}
    case $b in
      /boot/*) [ -f "$2$b" ] || err "efi-$1: grub.cfg's $b isn't on the restored rootfs-$1" ;;
      *) err "efi-$1: grub.cfg's $p isn't in rootfs-$1's /boot" ;;
    esac
  done
  set +f
}
for x in A B; do
  if [ "$x" = "$self" ]; then r=$t; else r=$t/var/mnt; fi
  for pf in all self other shared A B dev; do psf "$r/efi/SteamOS/partsets" "$x" "$pf"; done
  gr "$x" "$r" "$r/efi"
  if ldr "$x" "$r/efi"; then
    echo "steamos: warning: slot $x's boot record names its own loader ($lv), a valid EFI program: steamcl starts it, not GRUB, and where it leads isn't checked" >&2
  elif ownldr "$x"; then
    err "efi-$x: the loader its boot record names (${lv:-none}) isn't a valid x86-64 EFI program, as the dump's was"
  elif [ -n "$lv" ]; then
    echo "steamos: warning: the loader slot $x's boot record names ($lv) isn't a valid x86-64 EFI program on efi-$x: steamcl passes over it" >&2
  fi
done
# The boot records, and the slot steamcl boots by its own rule: of the slots
# with a loader (a program), the newest boot-requested-at first (a tie: B), image-invalid
# ones after the rest, boot-other ones skipped (when all are, the last).
rec() {
  [ -f "$t/esp/SteamOS/conf/$1.conf" ] || return 1
  awk '
    function num(x) { return (x ~ /^[0-9]+$/ && length(x) < 19) ? x : "0" }
    /^[ \t]*#/ { next }
    { p = match($0, /[:=]/); if (!p) next
      key = substr($0, 1, p - 1); v = substr($0, p + 1)
      gsub(/^[ \t]+|[ \t\r]+$/, "", key); gsub(/^[ \t]+|[ \t\r]+$/, "", v)
      if (key == "image-invalid") inv = v
      else if (key == "boot-requested-at") at = v
      else if (key == "boot-other") oth = v }
    END { print (num(inv) + 0 != 0), num(at), (num(oth) + 0 != 0) }' "$t/esp/SteamOS/conf/$1.conf"
}
if ra=$(rec A); then a=1; else a=; ra="1 0 1"; fi
if rb=$(rec B); then b=1; else b=; rb="1 0 1"; fi
[ -n "$a" ] || err "SteamOS/conf/A.conf isn't on the restored ESP"
[ -n "$b" ] || err "SteamOS/conf/B.conf isn't on the restored ESP"
if [ -n "$a" ] && [ -n "$b" ]; then
  set -- $ra $rb
  if [ "$self" = A ]; then da=$t; db=$t/var/mnt; else da=$t/var/mnt; db=$t; fi
  la=0; if prog "$da/efi/EFI/steamos/grubx64.efi" || ldr A "$da/efi"; then la=1; fi
  lb=0; if prog "$db/efi/EFI/steamos/grubx64.efi" || ldr B "$db/efi"; then lb=1; fi
  if [ "$1" -lt "$4" ] || { [ "$1" -eq "$4" ] && [ "$2" -gt "$5" ]; }; then one=A; two=B; o1=$3; else one=B; two=A; o1=$6; fi
  now=$one
  [ "$o1" = 0 ] || now=$two
  if [ "$la" = 0 ]; then now=B; fi
  if [ "$lb" = 0 ]; then now=A; fi
  if [ "$la$lb" = 00 ]; then now="(none: neither has a loader)"; fi
  [ "$now" = "$sel" ] || err "the restored boot records select slot $now, the dump's $sel (a backup taken across an update or a switch of slots?)"
fi
for f in "$t"/esp/efi/steamos/factory-reset/*.[cC][fF][gG]; do
  [ ! -e "$f" ] || err "a factory reset is asked for: ${f#"$t/esp/"} on the restored ESP"
done
[ -z "$errs" ] || { printf %s "$errs" >&2; echo "steamos: $nbad mismatches between the GPT, the partsets, the boot records and the two slots in the restored tree" >&2; exit 1; }
echo "steamos: steamcl boots slot $sel; the partsets match the GPT, and each slot's GRUB leads to its own rootfs, kernel and initramfs"
"#;

/// The consistency check of a restored tree at T, as a shell script (spec,
/// "load", boot stage step 3).  It reads the target's GPT with sfdisk and
/// each rootfs's superblock with btrfs, which the partition and format
/// stages use anyway.  A mismatch is said and fails the stage; the errors
/// end with a count.
pub fn check_script(t: &str, w: &Want) -> String {
    // autoreviewed: original kept
    let q = super::shell_quote;
    let mut pu = String::new();
    let mut fsid = String::new();
    let mut devs = String::new();
    for r in &w.roles {
        pu += &format!(
            " {}) echo {} ;;",
            q(&r.label),
            q(&r.partuuid.to_ascii_lowercase())
        );
        devs += &format!("gpt {} {} {}\n", q(&r.label), q(&r.disk), r.number);
        if let Some(x) = r.label.strip_prefix("rootfs-") {
            fsid += &format!(" {}) echo {} ;;", q(x), q(&r.uuid.to_ascii_lowercase()));
            devs += &format!("rfs {} {}\n", q(x), q(&r.node));
        }
    }
    let mut extra = String::new();
    for (n, u) in &w.others {
        extra += &format!(
            " {}) return 0 ;;",
            q(&format!("{n} {}", u.to_ascii_lowercase()))
        );
    }
    let of = |slots: &[String]| -> String {
        slots
            .iter()
            .map(|x| format!(" {}) return 0 ;;", q(x)))
            .collect()
    };
    let (nogrub, badgrub, nocfg) = (of(&w.no_grub), of(&w.bad_grub), of(&w.no_cfg));
    let ownldr = of(&w.loaders);
    format!(
        "t=$(readlink -f {}) || exit 1; self={}; sel={}\npu() {{ case $1 in{pu} esac; }}\nfsid() {{ case $1 in{fsid} esac; }}\nextra() {{ case $1 in{extra} esac; return 1; }}\nnogrub() {{ case $1 in{nogrub} esac; return 1; }}\nbadgrub() {{ case $1 in{badgrub} esac; return 1; }}\nnocfg() {{ case $1 in{nocfg} esac; return 1; }}\nownldr() {{ case $1 in{ownldr} esac; return 1; }}\ndevs() {{\n{devs}:\n}}\n{CHECK}",
        q(t),
        q(&w.slf),
        q(&w.selected),
    )
}

impl Builder<'_> {
    /// The eight filesystems at the backup tree's paths, which no fstab
    /// line mounts; each rootfs through compress-force=zstd, as Valve's
    /// image wrote it, whatever the top level's compression property says
    /// (it is zstd on Valve's; one alone doesn't force, and uncompressed the
    /// files don't fit the 5 GiB).
    pub(crate) fn steamos_mounts(&mut self, st: &Value) -> Vec<(String, Cmd)> {
        // autorewritten
        let t = &self.opts.target;
        let Some(slf) = self_slot(st) else {
            self.problems.push("SteamOS: the dump doesn't say which slot it ran from (boot.steamos.self), so the tree can't be mounted".into());
            return Vec::new();
        };
        let mut out = Vec::new();
        for label in LABELS {
            // A missing role: steamos_problems says it.
            let (Some(at), Some(r)) = (tree_path(label, &slf), role(st, label)) else {
                continue;
            };
            let fstype = r.get_str("fstype").filter(|ty| !ty.is_empty());
            let (Some(dev), Some(ty)) = (r.get_str("device"), fstype) else {
                self.problems.push(format!(
                    "SteamOS: the dump doesn't say which filesystem {label} holds"
                ));
                continue;
            };
            let Some(node) = self.names.dev(dev) else {
                self.problems.push(format!(
                    "SteamOS: {label} is on {dev}, which isn't restored"
                ));
                continue;
            };
            let what = match at {
                "/" => "the slot the dump ran from, its rootfs",
                "/var/mnt" => "the other slot's rootfs",
                "/esp" => "the ESP (steamcl, the boot records)",
                "/home" => "home",
                p if p.starts_with("/var/mnt/") => "the other slot's",
                _ => "the slot the dump ran from",
            };
            let (opts, zstd) = if label.starts_with("rootfs-") && ty == "btrfs" {
                (
                    "compress-force=zstd",
                    "; compress-force=zstd: Valve's image is zstd-compressed, and uncompressed its files don't fit",
                )
            } else {
                ("defaults", "")
            };
            // (`/` is the target itself, with no slash after it.)
            let dir = format!("{t}{}", at.trim_end_matches('/'));
            let mount = Cmd::new(&["mount", "-t", ty, "-o", opts, &node, &dir]);
            let why = format!("SteamOS: {label}, {what}{zstd}");
            out.push((at.to_string(), mount.why(why)));
        }
        out
    }

    /// What version 1 doesn't restore on `SteamOS` (plan problems), and
    /// what the plan should say (notes).
    fn steamos_problems(&mut self, st: &Value) {
        // autorewritten
        self.steamos_role_problems(st);
        self.steamos_unread_problems(st);
        self.steamos_layout_problems(st);
        self.steamos_state_problems(st);
        self.steamos_option_problems();
        self.steamos_selected_problems(st);
        for x in SLOTS {
            self.steamos_grub_problems(st, x);
            self.steamos_read_only_problems(st, x);
        }
        if yes(st, &["pending", "sync_trigger"]) {
            self.notes.push("SteamOS: an update waited for its reboot when the dump was made, and the shutdown would have copied the running slot's /var changes into the other slot's once more: the restored other slot has its /var as it was before that".into());
        }
        let mut entries = self.layout.arr(&["boot", "efi", "entries"]).iter();
        let steamcl = entries.any(|e| {
            e.get_str("file")
                .is_some_and(|f| f.to_ascii_lowercase().ends_with("steamcl.efi"))
        });
        if !steamcl && !self.opts.no_nvram {
            self.notes.push("SteamOS: the source's firmware had no entry for steamcl.efi, so none is made: the restored disk boots by the ESP's efi/boot/bootx64.efi, as the source did".into());
        }
    }

    /// A partition or its PARTUUID missing; dm-verity.
    fn steamos_role_problems(&mut self, st: &Value) {
        // autorewritten
        let mut missing = LABELS.to_vec();
        missing.retain(|l| role(st, l).is_none());
        if !missing.is_empty() {
            self.problems.push(format!("SteamOS: the source's disk has no partition named {}: version 1 restores the whole layout of two slots only (not the recovery image's single slot)", missing.join(", ")));
        }
        for l in LABELS {
            let Some(r) = role(st, l) else { continue };
            if r.get_str("partuuid").unwrap_or_default().is_empty() {
                self.problems.push(format!(
                    "SteamOS: the dump has no PARTUUID of {l}, which the partsets name"
                ));
            }
        }
        let mut verity = strs(st.get("other_partitions"));
        verity.retain(|l| l.starts_with("verity-"));
        for x in SLOTS {
            if slot_says(st, x, &["roothash"]) {
                verity.push(format!("efi-{x}'s SteamOS/roothash"));
            }
        }
        if !verity.is_empty() {
            self.problems.push(format!("SteamOS with dm-verity ({}) isn't restored in version 1: a rootfs restored as files has another hash", verity.join(", ")));
        }
    }

    /// What the dump didn't read.  While an update ran it left the other
    /// slot out by itself, so that alone is said then.
    fn steamos_unread_problems(&mut self, st: &Value) {
        if yes(st, &["mounts_skipped"]) || yes(st, &["pending", "rauc_active"]) {
            self.problems.push("SteamOS: an update was being written when the dump was made (rauc.service was active): the other slot was half-written and wasn't read; dump and back up again once it has finished".into());
            return;
        }
        let unread = unread(st);
        if !unread.is_empty() {
            self.problems.push(format!("SteamOS: the dump couldn't read {} (not run as root, or its read-only mount failed), so the plan can't tell whether the system can be restored; dump again as root", unread.join(", ")));
        }
    }

    /// What the backup of the eight doesn't cover, or version 1 can't mount:
    /// a role's filesystem of another kind, another disk (a Steam Deck's SD
    /// card) or another partition of the system's, whose files are in no
    /// backup (dump leaves them out).
    fn steamos_layout_problems(&mut self, st: &Value) {
        // autorewritten
        for l in LABELS {
            let want = match l {
                "esp" | "efi-A" | "efi-B" => "vfat",
                "rootfs-A" | "rootfs-B" => "btrfs",
                _ => "ext4",
            };
            let fstype = role(st, l).and_then(|r| r.get_str("fstype"));
            // An empty one: steamos_mounts says it.
            if let Some(ty) = fstype.filter(|ty| !ty.is_empty() && *ty != want) {
                self.problems.push(format!("SteamOS: {l} holds {ty}, not {want}: version 1 restores SteamOS's own layout only"));
            }
        }
        let layout = self.layout;
        let (mut system, mut others) = (Vec::new(), Vec::new());
        // The user's partitions beside the eight: those that format makes anew,
        // and those that load makes nothing on.
        let (mut anew, mut left) = (Vec::new(), Vec::new());
        let apart = super::apart::all(layout);
        let eight: Vec<&str> = LABELS
            .iter()
            .filter_map(|l| role_str(st, l, "device"))
            .collect();
        for d in layout.disks.iter().filter(|d| d.used) {
            if roles_on(st, d).is_empty() {
                others.push((d.name.clone(), d.describe()));
                continue;
            }
            system.push(d.name.clone());
            for p in &d.parts {
                if eight.contains(&p.name.as_str()) {
                    continue;
                }
                // The verity ones are refused above.
                let unknown = || super::apart::unknown(layout, &p.name);
                let ty = s(&p.content, "type").or_else(unknown);
                let Some(ty) = ty.filter(|ty| ty != "swap") else {
                    continue;
                };
                let nothing = super::unbacked::LEFT_EMPTY.contains(&ty.as_str())
                    || apart.iter().any(|a| a.dev == p.name);
                let list = if nothing { &mut left } else { &mut anew };
                list.push(format!("{} ({ty})", p.name));
            }
        }
        if !others.is_empty() && !system.is_empty() {
            self.steamos_other_disks(&others, system);
        }
        let empty = "made anew and EMPTY on the target";
        for (parts, one, more) in [
            (anew, empty, empty),
            (
                left,
                "load makes nothing on it, so its partition comes back EMPTY",
                "load makes nothing on them, so their partitions come back EMPTY",
            ),
        ] {
            let (are, back) = match parts.len() {
                0 => continue,
                1 => ("is", one),
                _ => ("are", more),
            };
            self.notes.push(format!("SteamOS: WARNING: {} of the system's disk {are} not in the backup, which is the eight SteamOS partitions only: {back}, and whatever the target holds there is erased", parts.join(", ")));
        }
    }

    /// The disks OTHERS (name, description) beside the SYSTEM's.  To leave
    /// them out is the user's call (2026-12-03): offered, never done by itself.
    fn steamos_other_disks(&mut self, others: &[(String, String)], system: Vec<String>) {
        // autorewritten
        use super::codes::{Problem, ProblemCode};
        let names: Vec<String> = others.iter().map(|(name, _)| name.clone()).collect();
        let stuck = super::unbacked::cant_leave_out(self.layout, &names, &system);
        let tree = "the eight SteamOS partitions only";
        let text = self.images_text("SteamOS", tree, others, stuck.as_deref());
        let text = text.unwrap_or_else(|| {
            let what: Vec<&str> = others.iter().map(|(_, d)| d.as_str()).collect();
            let todo = stuck.clone().unwrap_or_else(|| format!("to leave it out (no target, nothing erased or written there), give load --leave-out-disk {}; or dump again with --only-disk {}", names.join(" --leave-out-disk "), system.join(" --only-disk ")));
            format!("SteamOS: the dump has {} too, which isn't the system's disk: its files aren't in the backup ({tree}), so a restore would erase its target and leave it empty; {todo}", what.join("; "))
        });
        let images = super::unbacked::images_on(self.layout, &names);
        // Coded as the own-tree systems' (load/unbacked.rs
        // `other_disk_problems`): bko-rescue offers to leave them out.
        // (Not where load can't.)
        let offered = if stuck.is_some() { Vec::new() } else { names };
        self.coded(
            Problem::new(ProblemCode::DiskNotInBackup, text)
                .with("disks", offered)
                .with("system", system)
                .with("os", "SteamOS")
                .with("images", images),
        );
    }

    /// What else of the source's own state a restore can't bring back, or
    /// shouldn't.
    fn steamos_state_problems(&mut self, st: &Value) {
        // autorewritten
        if yes(st, &["esp", "factory_reset"]) {
            let files = strs(st.at(&["esp", "factory_reset_files"])).join(", ");
            self.problems.push(format!("SteamOS: a factory reset was asked for on the source ({files} in the ESP's {}): the restored system would erase itself at its first boot; boot the source, or remove the request, and back up again", crate::steamos::FACTORY_RESET));
        }
        let locked = SLOTS.into_iter().filter(|x| slot_says(st, x, &["dirlock"]));
        let locked: Vec<String> = locked.map(|x| format!("var-{x}")).collect();
        if !locked.is_empty() {
            self.problems.push(format!("SteamOS: dirlock has policies ({}): a home encrypted with fscrypt isn't restored in version 1 (a backup of files loses its encryption policy)", locked.join(", ")));
        }
        let fsid = |label| role(st, label).and_then(|r| r.get_str("uuid"));
        if let (Some(a), Some(b)) = (fsid("rootfs-A"), fsid("rootfs-B")) {
            if a.eq_ignore_ascii_case(b) {
                self.problems.push(format!("SteamOS: rootfs-A and rootfs-B have one fsid ({a}): GRUB's search finds either, and no backup can tell them apart; update the source once (it writes the other slot anew), and back up again"));
            }
        }
        if !self.layout.uefi() {
            self.problems
                .push("SteamOS with BIOS boot isn't restored: it boots UEFI only".into());
        }
    }

    /// The options that change a partition's name or size.
    fn steamos_option_problems(&mut self) {
        // autorewritten
        for (flag, given) in [
            ("--new-uuids", self.opts.new_uuids),
            ("--fit-largest", self.opts.fit_largest.is_some()),
            ("--fit", !self.opts.fits.is_empty()),
            ("--new-machine", self.opts.new_machine),
        ] {
            if given {
                self.problems.push(not_with(flag));
            }
        }
    }

    /// The slot the source ran, and the one its boot records select.
    fn steamos_selected_problems(&mut self, st: &Value) {
        // autorewritten
        let slf = self_slot(st).unwrap_or_default();
        let manifest = slot(st, &slf).is_some_and(|v| present(v, &["manifest"]));
        if slot_says(st, &slf, &["read", "rootfs"]) && !manifest {
            self.problems.push(format!("SteamOS: the source has no /{MARKER}, the file the boot stage's gate and `load status` take to mean the restore is done: a layout bko-holt hasn't seen"));
        }
        let records = SLOTS.iter().any(|x| present(st, &["esp", "confs", x]));
        match st.str_at(&["esp", "selected"]) {
            Some(x) if x != slf => self.notes.push(format!("SteamOS: the source's boot records select slot {x}, not {slf}, the slot it was running (an update had finished and not been rebooted into, or a switch of slots was asked for): the restored system boots {x} first, as the source would have")),
            None if records => self.problems.push("SteamOS: no slot has both a boot record and a loader (a valid EFI program: EFI/steamos/grubx64.efi on its efi partition, or the record's own), so steamcl boots nothing on the source".into()),
            None if present(st, &["esp"]) => self.problems.push("SteamOS: the dump found no boot records (SteamOS/conf/A.conf and B.conf on the ESP), which steamcl boots by".into()),
            _ => {}
        }
    }

    /// What steamcl finds to start in slot X: its GRUB, or its boot record's
    /// own loader.
    fn steamos_grub_problems(&mut self, st: &Value, x: &str) {
        // autorewritten
        let own = own_loader(st, x);
        if let Some(lack) = lacks(st, x).words() {
            if matches!(own, Some((_, true))) {
                self.notes.push(format!("SteamOS: slot {x} had {lack}: restored so; it boots by its boot record's own loader only"));
            } else if st.str_at(&["esp", "selected"]) == Some(x) {
                self.problems.push(format!("SteamOS: steamcl boots slot {x}, which had {lack}: the restored system would boot nothing"));
            } else {
                self.notes.push(format!("SteamOS: slot {x} had {lack}: restored so; it boots nothing until the next update writes it"));
            }
        }
        match own {
            Some((l, true)) => self.notes.push(format!("SteamOS: WARNING: slot {x}'s boot record names its own loader ({l}), a valid EFI program on the source: steamcl starts it, not GRUB, and the boot stage checks only that it is still one")),
            Some((l, false)) => self.notes.push(format!("SteamOS: the loader slot {x}'s boot record names ({l}) wasn't a valid x86-64 EFI program on efi-{x}: steamcl passes over it, as it did on the source")),
            None => {}
        }
    }

    /// Slot X's rootfs read-only or not, as the source was (`boot_tail`).
    fn steamos_read_only_problems(&mut self, st: &Value, x: &str) {
        // autorewritten
        let fs =
            role_str(st, &format!("rootfs-{x}"), "device").and_then(|dev| self.btrfs_fs_on(dev));
        match fs.and_then(|f| f.bool_at(&["top_level", "readonly"])) {
            Some(true) => {}
            Some(false) => self.notes.push(format!("SteamOS: rootfs-{x} was writable on the source (holo-readonly disable, or developer mode): restored writable, as it was")),
            // (A rootfs that wasn't read at all is said above.)
            None => {
                if slot_says(st, x, &["read", "rootfs"]) {
                    self.problems.push(format!("SteamOS: the dump doesn't say whether rootfs-{x} was read-only (its btrfs tools failed): dump again"));
                }
            }
        }
    }

    /// `SteamOS` (os-release's ID) whose dump has no boot.steamos: `/` isn't
    /// on a partition named rootfs-A or rootfs-B.  The generic boot stage
    /// would write into its image, so it is refused.
    pub(crate) fn steamos_unrecognised(&mut self) {
        let steamos = self.layout.str_at(&["os", "id"]) == Some(crate::steamos::OS_ID);
        if steamos && of(&self.layout.v).is_none() {
            self.problems.push("SteamOS: / wasn't on a partition named rootfs-A or rootfs-B when the dump was made: version 1 restores SteamOS's own layout only".into());
        }
    }

    /// The check's expectations, from boot.steamos and the target's disks.
    fn steamos_want(&self, st: &Value) -> Want {
        // autorewritten
        let slots = |such: &dyn Fn(&str) -> bool| -> Vec<String> {
            let slots = SLOTS.into_iter().filter(|x| such(x));
            slots.map(str::to_string).collect()
        };
        let mut w = Want {
            slf: self_slot(st).unwrap_or_default(),
            selected: st
                .str_at(&["esp", "selected"])
                .unwrap_or_default()
                .to_string(),
            no_grub: slots(&|x| lacks(st, x).grub),
            bad_grub: slots(&|x| lacks(st, x).program),
            no_cfg: slots(&|x| lacks(st, x).cfg),
            loaders: slots(&|x| matches!(own_loader(st, x), Some((_, true)))),
            ..Want::default()
        };
        // The disk of the last role found: home's, as a rule.
        let mut root_disk = None;
        for label in LABELS {
            let Some(r) = role(st, label) else { continue };
            let dev = r.get_str("device").unwrap_or_default();
            let mut disks = self.layout.disks.iter();
            let found = disks.find_map(|d| Some((d, d.parts.iter().find(|p| p.name == dev)?)));
            let Some((d, p)) = found else { continue };
            let target = self.names.mapping.target_of(&d.name);
            let (Some(target), Some(node)) = (target, self.names.dev(dev)) else {
                continue;
            };
            w.roles.push(RoleWant {
                label: label.to_string(),
                disk: format!("/dev/{target}"),
                number: p.number,
                node,
                partuuid: s(r, "partuuid").unwrap_or_default(),
                uuid: s(r, "uuid").unwrap_or_default(),
            });
            root_disk = Some(d.name.as_str());
        }
        let disks = self.layout.arr(&["storage", "disks"]).iter();
        for d in disks.filter(|d| d.get_str("name") == root_disk) {
            for p in objs(d.get("partitions")) {
                if let (Some(name), Some(uuid)) = (s(p, "partlabel"), s(p, "uuid")) {
                    if !name.is_empty() && !LABELS.contains(&name.as_str()) {
                        w.others.push((name, uuid));
                    }
                }
            }
        }
        w
    }

    /// Each slot's /etc overlay (var-X's upper over rootfs-X's /etc): the
    /// upper root's `trusted.overlay.origin`, restored byte for byte, names
    /// the source's /etc by inode, which the restore made anew, and 3.8's
    /// hook mounts with the index on, which then fails ("failed to verify
    /// upper root origin").  `bko-holt ovl-origin` rewrites it to the
    /// restored /etc's handle when it named the source's (the dump's
    /// `slots[].etc_handle` and rootfs-X's UUID), and otherwise leaves it,
    /// with a warning (`crate::ovlorigin`).
    fn steamos_origins(&self, st: &Value) -> Vec<Cmd> {
        let Some(slf) = self_slot(st) else {
            return Vec::new();
        };
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let of_slot = |x| self.steamos_origin(st, &slf, x, &exe);
        SLOTS.into_iter().filter_map(of_slot).collect()
    }

    /// Slot X's, run as EXE; none without both its partitions.
    fn steamos_origin(&self, st: &Value, slf: &str, x: &str, exe: &str) -> Option<Cmd> {
        // autorewritten
        let (rootfs, var) = (format!("rootfs-{x}"), format!("var-{x}"));
        let fsid = role(st, &rootfs)?.get_str("uuid");
        role(st, &var)?;
        let in_tree = |label| Some(on_target(&self.opts.target, tree_path(label, slf)?));
        let upper = format!("{}/{ETC_UPPER}", in_tree(&var)?);
        let etc = format!("{}/etc", in_tree(&rootfs)?);
        let what = format!("SteamOS slot {x}'s /etc overlay");

        let mut argv = vec![exe, "ovl-origin", "--what", &what];
        let dumped = slot(st, x);
        if let Some(handle) = dumped.and_then(|v| v.get_str("etc_handle")) {
            argv.extend(["--source", handle]);
        }
        if let Some(fsid) = fsid.filter(|u| !u.is_empty()) {
            argv.extend(["--source-uuid", fsid]);
        }
        // The copied-up entries the dump paired with their own lower files, a
        // JSON array on its standard input, are rewritten the same way; the
        // others are checked.  (None: an older dump, or nothing to pair.)
        let paired = dumped
            .and_then(|v| v.get("etc_origins"))
            .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()));
        if paired.is_some() {
            argv.extend(["--entries", "-"]);
        }
        // A slot whose var had no upper when the dump was made (it never
        // booted) has the step too, told so: it finds nothing to do unless one
        // is restored after all.  Without the flag a missing upper is a warning.
        let absent = slot_says(st, x, &["etc_origins_upper_absent"]);
        if absent {
            argv.push("--upper-absent");
        }
        argv.extend([upper.as_str(), etc.as_str()]);

        let xattr = crate::ovlorigin::XATTR;
        let why = if absent {
            format!(
                "{var} had no /etc upper when the dump was made (slot {x} never booted): nothing to do, unless one is restored after all, whose {xattr} then is rewritten to the restored /etc's handle if it named the source's"
            )
        } else {
            let entries = if paired.is_some() {
                "; the copied-up entries the dump paired with their own lower files (below) get the restored files' handles the same way"
            } else {
                ""
            };
            format!(
                "{var}'s /etc upper root: its {xattr} names the source {rootfs}'s /etc by inode, which the restore made anew; 3.8's initramfs mounts the overlay with the index on, which checks it (ESTALE otherwise): rewritten to the restored /etc's handle, nothing else changed, when it named the source's /etc{entries}"
            )
        };
        let mut cmd = Cmd::new(&argv).why(why).warns();
        cmd.stdin = paired.map(|v| v.compact() + "\n");
        Some(cmd)
    }

    /// The boot stage on `SteamOS` (docs/design/steamos.md, "load").
    pub(crate) fn steamos_boot(&mut self, st: &Value) -> Vec<Cmd> {
        // autorewritten
        self.steamos_problems(st);
        let what = "SteamOS: the ESP (steamcl, the boot records), both efi partitions (GRUB, the partsets) and both rootfs are restored as they were; no mkinitcpio, no grub-install, no update-grub, no steamcl-install, no chroot: every PARTUUID and fsid they name is kept";
        self.notes.push(what.into());
        let t = self.opts.target.clone();
        let check = check_script(&t, &self.steamos_want(st));
        let mut out = vec![
            Cmd::note(format!(
                "refuses to start unless {t}/{MARKER} is there: the restored rootfs"
            )),
            self.atimes_cmd(&t, "if-missing"),
            Cmd::note(what),
            Cmd::new(&["sh", "-c", &check])
                .why("the partsets match the target's GPT, each slot's GRUB leads to its own rootfs, kernel and initramfs, and the boot records select the dump's slot, in the restored tree")
                .warns(),
        ];
        out.extend(self.steamos_origins(st));
        if self.layout.uefi() && !self.opts.no_nvram {
            out.extend(self.efi_entries());
        }
        out.push(log_copy(&t, &format!("{t}/{LOG}")).why("this restore's log, where the restored system's /var/log is (an offload bind from home)"));
        out.extend(self.boot_tail(&t));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Stage;
    use crate::load::commands::Built;
    use crate::testutil::Tree;

    // What boot.steamos says, and what the plan makes of it.

    /// A real dump: slot B booted and selected, everything on nvme0n1 and
    /// nothing to complain of.  EDIT changes it.
    fn dump(edit: impl FnOnce(&mut Value)) -> Value {
        let text = include_str!("../../tests/corpus/steamos3/src.json");
        let mut v = crate::json::parse(text).unwrap();
        edit(&mut v);
        v
    }

    /// Sets the value at PATH, its steps separated by slashes.
    fn set(v: &mut Value, path: &str, x: impl Into<Value>) {
        let steps: Vec<&str> = path.split('/').collect();
        let (key, parent) = steps.split_last().unwrap();
        v.at_mut(parent).unwrap().put(key, x);
    }

    /// The same within boot.steamos.
    fn steam(v: &mut Value, path: &str, x: impl Into<Value>) {
        set(v, &format!("boot/steamos/{path}"), x);
    }

    fn array<'a>(v: &'a mut Value, path: &[&str]) -> &'a mut Vec<Value> {
        v.at_mut(path).and_then(Value::as_array_mut).unwrap()
    }

    /// The plan of the dump V, its disk going to vdb.
    fn plan(v: Value, options: &[&str]) -> Built {
        // autorewritten
        use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
        let args = ["l.json"].iter().chain(options).map(ToString::to_string);
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args.collect::<Vec<_>>()) else {
            panic!("{options:?}")
        };
        let to_vdb = Mapping {
            pairs: vec![("nvme0n1".into(), "vdb".into())],
            ..Mapping::default()
        };
        commands::build(&Layout::from_json(v).unwrap(), &o, &to_vdb)
    }

    /// The `SteamOS` lines of LIST, a plan's problems or notes, are these, in
    /// this order: WANT has a part of each.
    fn said(list: &[String], want: &[&str]) {
        let own: Vec<_> = list.iter().filter(|x| x.starts_with("SteamOS")).collect();
        let alike = own.iter().zip(want).all(|(x, w)| x.contains(w));
        assert!(alike && own.len() == want.len(), "{own:#?}\n{want:#?}");
    }

    /// The boot stage's own note: every plan has it, after the problems' ones.
    const KEPT: &str = "both rootfs are restored as they were";

    #[test]
    fn reads_boot_steamos() {
        // autorewritten
        let st = crate::json::parse(
            r#"{"self": "C",
                "roles": [{"partlabel": "home", "device": "a"}, {"partlabel": "home", "device": "b"}],
                "slots": [{"slot": "A", "loader": {"value": "", "efi_program": true}},
                          {"slot": "A", "loader": null},
                          {"slot": "B", "loader": {"value": "x.efi", "efi_program": "true"}}]}"#,
        )
        .unwrap();
        assert_eq!(self_slot(&st), None);
        assert_eq!(role(&st, "home").unwrap().get_str("device"), Some("a"));
        assert_eq!(role(&st, "esp"), None);
        assert_eq!(own_loader(&st, "A"), Some((String::new(), true)));
        assert_eq!(own_loader(&st, "B"), Some(("x.efi".into(), false)));
        assert!(slot(&st, "C").is_none() && own_loader(&st, "C").is_none());
        // An object, if an empty one.
        for (text, is) in [("{}", true), ("[]", false), ("null", false)] {
            let layout = format!(r#"{{"boot": {{"steamos": {text}}}}}"#);
            assert_eq!(of(&crate::json::parse(&layout).unwrap()).is_some(), is);
        }
    }

    #[test]
    fn what_grub_lacks() {
        // autorewritten
        let slot_a = |rest: &str| {
            let st = format!(r#"{{"slots": [{{"slot": "A", {rest}}}]}}"#);
            let lack = lacks(&crate::json::parse(&st).unwrap(), "A");
            ((lack.grub, lack.program, lack.cfg), lack.words())
        };
        let nothing = ((false, false, false), None);
        // Not read, so not known.
        assert_eq!(slot_a(r#""read": {"efi": false}"#), nothing);
        assert_eq!(slot_a(r#""grub_cfg": null"#), nothing);
        for (rest, lack, words) in [
            ("", (true, false, true), "no GRUB on the source (never"),
            (
                r#", "grub_cfg": {}, "grubx64_efi": null"#,
                (true, false, false),
                "no EFI/steamos/grubx64.efi on the source",
            ),
            (
                r#", "grubx64_efi": {"efi_program": true}"#,
                (false, false, true),
                "no EFI/steamos/grub.cfg on the source",
            ),
            // The program is what is said when there's no grub.cfg either.
            (
                r#", "grubx64_efi": {"efi_program": false}"#,
                (false, true, true),
                "an EFI/steamos/grubx64.efi on the source that isn't a valid",
            ),
        ] {
            let (found, said) = slot_a(&format!(r#""read": {{"efi": true}}{rest}"#));
            assert!(
                found == lack && said.unwrap().starts_with(words),
                "{rest}: {found:?} {said:?}"
            );
        }
        // A dump that doesn't say whether it is a program.
        let rest = r#""read": {"efi": true}, "grub_cfg": {}, "grubx64_efi": {}"#;
        assert_eq!(slot_a(rest), nothing);
    }

    #[test]
    fn answers_other_modules() {
        // autorewritten
        let v = dump(|_| ());
        let line = |file: &str, device: Option<&str>| {
            let mut e = Value::Obj(vec![]);
            e.put("file", file);
            if let Some(d) = device {
                e.put("resolves_to", d);
            }
            fstab_of_the_eight(&v, &e)
        };
        assert!(line("/esp", Some("nvme0n1p1")) && line("/var/mnt", Some("nvme0n1p4")));
        assert!(line("/home", None), "by its place");
        assert!(!line("/home", Some("nvme0n1p1")) && !line("/games", None));
        let no_self = dump(|v| steam(v, "self", Value::Null));
        let home = crate::json::parse(r#"{"file": "/home"}"#).unwrap();
        assert!(!fstab_of_the_eight(&no_self, &home));

        let on = |dev: &str| {
            let fs = format!(r#"{{"devices": ["sda1", "{dev}"]}}"#);
            is_rootfs(&v, &crate::json::parse(&fs).unwrap())
        };
        assert!(on("nvme0n1p4") && on("nvme0n1p5") && !on("nvme0n1p8"));

        // Not read: said of the roles that exist, never of home.
        let st = of(&v).unwrap();
        assert!(unread(st).is_empty());
        let none = dump(|v| {
            steam(v, "slots", Value::Null);
            steam(v, "esp", Value::Null);
            array(v, &["boot", "steamos", "roles"]).remove(1);
        });
        assert_eq!(
            unread(of(&none).unwrap()),
            ["rootfs-A", "var-A", "efi-B", "rootfs-B", "var-B", "esp"]
        );

        let l = crate::load::layout::Layout::from_json(v.clone()).unwrap();
        assert_eq!(roles_on(st, &l.disks[0]), LABELS);
        assert!(dump_warnings(&v).is_empty());
    }

    /// A second disk in use, sda, with an ext4 of its own.
    fn add_disk(v: &mut Value) {
        let disks = array(v, &["storage", "disks"]);
        let mut d = disks[0].clone();
        d.put("name", "sda");
        let parts = array(&mut d, &["partitions"]);
        parts.drain(..7);
        parts[0].put("name", "sda1");
        parts[0].put("partlabel", "games");
        disks.push(d);
    }

    #[test]
    fn another_disk() {
        // autorewritten
        let v = dump(add_disk);
        let warnings = dump_warnings(&v);
        assert_eq!(warnings.len(), 1);
        let (text, option) = &warnings[0];
        assert_eq!(*option, Some("--leave-out-disk"));
        assert!(
            text.starts_with("SteamOS: disk sda isn't the system's")
                && text.contains("this layout unless it is told to leave that disk out (--leave-out-disk sda); a dump with --only-disk nvme0n1 doesn't"),
            "{text}"
        );
        let b = plan(v, &[]);
        said(
            &b.problems,
            &["give load --leave-out-disk sda; or dump again with --only-disk nvme0n1"],
        );
        let code = &b.coded_problems().0[0];
        let keys: Vec<&str> = code.fields.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["disks", "system", "os", "images"]);
        // A btrfs across both: load can't leave it out, and offers nothing.
        let tied = dump(|v| {
            add_disk(v);
            array(v, &["storage", "btrfs", "0", "devices"]).push("sda1".into());
        });
        let warnings = dump_warnings(&tied);
        assert!(
            warnings[0].1.is_none() && !warnings[0].0.contains("unless"),
            "{warnings:?}"
        );
        let b = plan(tied, &[]);
        let codes = b.coded_problems().0;
        let code = codes
            .iter()
            .find(|c| c.text.starts_with("SteamOS"))
            .unwrap();
        assert_eq!(code.field("disks"), Some(&Value::Arr(vec![])));
        assert!(
            code.text.contains("the dump has sda (")
                && !code.text.contains("give load --leave-out-disk"),
            "{}",
            code.text
        );
        // No disk with any of the eight: the dump warns, and load has other
        // problems to say.
        let lost = dump(|v| {
            for i in 0..LABELS.len() {
                steam(v, &format!("roles/{i}/device"), "sdz1");
            }
        });
        let warnings = dump_warnings(&lost);
        assert!(
            warnings.len() == 1 && warnings[0].0.starts_with("SteamOS: disk nvme0n1 isn't"),
            "{warnings:?}"
        );
        let b = plan(lost, &[]);
        assert!(
            !b.problems
                .iter()
                .any(|p| p.contains("the dump has nvme0n1"))
        );
    }

    #[test]
    fn mounts_the_eight() {
        // autorewritten
        let mounts = |b: &Built| -> Vec<Vec<String>> {
            let steps = b.stage(Stage::Mount).iter().map(|c| c.argv.clone());
            steps
                .filter(|a| a.first().is_some_and(|x| x == "mount"))
                .collect()
        };
        let b = plan(dump(|_| ()), &["--target", "/x"]);
        let zstd = "-t btrfs -o compress-force=zstd";
        let all: Vec<String> = mounts(&b).iter().map(|a| a[1..].join(" ")).collect();
        assert_eq!(all.len(), 8, "{all:?}");
        assert_eq!(all[0], format!("{zstd} /dev/vdb5 /x"));
        assert!(
            all.contains(&format!("{zstd} /dev/vdb4 /x/var/mnt")),
            "{all:?}"
        );
        assert!(
            all.contains(&"-t ext4 -o defaults /dev/vdb8 /x/home".into()),
            "{all:?}"
        );
        for why in [
            "SteamOS: esp, the ESP (steamcl, the boot records)",
            "SteamOS: efi-A, the other slot's",
            "SteamOS: efi-B, the slot the dump ran from",
        ] {
            let mut steps = b.stage(Stage::Mount).iter();
            // (On vfat, the mount's time zone is said after it.)
            let is = |c: &Cmd| {
                c.why
                    .as_ref()
                    .is_some_and(|w| w.split(';').next() == Some(why))
            };
            assert!(steps.any(is), "{why}");
        }

        let no_self = plan(dump(|v| steam(v, "self", "C")), &[]);
        said(
            &no_self.problems[..1],
            &["the dump doesn't say which slot it ran from (boot.steamos.self)"],
        );
        assert!(mounts(&no_self).is_empty());
        let b = plan(
            dump(|v| {
                steam(v, "roles/0/fstype", "");
                steam(v, "roles/5/device", Value::Null);
                steam(v, "roles/7/device", "sdz1");
            }),
            &[],
        );
        let text = |what: &str| b.problems.iter().filter(|p| p.contains(what)).count();
        assert_eq!(text("the dump doesn't say which filesystem esp holds"), 1);
        assert_eq!(text("the dump doesn't say which filesystem var-A holds"), 1);
        assert_eq!(text("home is on sdz1, which isn't restored"), 1);
        assert_eq!(mounts(&b).len(), 5);
    }

    /// Everything wrong at once: each problem said, in the order the plan
    /// has them.
    #[test]
    fn problems_in_order() {
        // autorewritten
        let b = plan(
            dump(|v| {
                set(v, "firmware/mode", "bios");
                set(v, "boot/loader/firmware", "bios");
                steam(v, "roles/1/partuuid", "");
                steam(v, "roles/2/partuuid", Value::Null);
                steam(v, "roles/7/fstype", "xfs");
                // (In capitals: the same fsid all the same.)
                steam(v, "roles/4/uuid", "BC000000-0000-4000-8000-000000000006");
                steam(v, "other_partitions", vec!["games", "verity-A"]);
                steam(v, "slots/0/roothash", true);
                steam(v, "slots/0/read/var", false);
                steam(v, "esp/factory_reset", true);
                steam(v, "esp/factory_reset_files", vec!["a.cfg", "b.cfg"]);
                steam(v, "slots/0/dirlock", true);
                steam(v, "slots/1/dirlock", true);
                steam(v, "slots/1/manifest", Value::Null);
                steam(v, "slots/1/grub_cfg", Value::Null);
                set(v, "storage/btrfs/1/top_level/readonly", Value::Null);
                array(v, &["boot", "steamos", "roles"]).remove(6);
                add_disk(v);
            }),
            &["--new-uuids", "--fit-largest", "50", "--new-machine"],
        );
        let own = b
            .problems
            .iter()
            .position(|p| p.contains("no partition named"));
        said(
            &b.problems[own.unwrap()..],
            &[
                "no partition named var-B: version 1",
                "no PARTUUID of efi-A, which the partsets name",
                "no PARTUUID of efi-B, which the partsets name",
                "dm-verity (verity-A, efi-A's SteamOS/roothash)",
                "couldn't read var-A (not run as root",
                "home holds xfs, not ext4",
                "the dump has sda (",
                "a factory reset was asked for on the source (a.cfg, b.cfg in the ESP's efi/steamos/factory-reset)",
                "dirlock has policies (var-A, var-B)",
                "have one fsid (bc000000-0000-4000-8000-000000000006)",
                "SteamOS with BIOS boot",
                "SteamOS with --new-uuids",
                "SteamOS with --fit-largest",
                "SteamOS with --new-machine",
                "the source has no /etc/steamos-atomupd/manifest.json",
                // Slot A, then B.
                "whether rootfs-A was read-only",
                "steamcl boots slot B, which had no EFI/steamos/grub.cfg",
            ],
        );
        // An update being written is why a partition wasn't read.
        for key in ["mounts_skipped", "pending/rauc_active"] {
            let v = dump(|v| {
                steam(v, "slots/0/read/var", false);
                steam(v, key, true);
            });
            said(&plan(v, &[]).problems, &["an update was being written"]);
        }
        // What wasn't read isn't said to be missing or unknown as well.
        let v = dump(|v| {
            steam(v, "esp", Value::Null);
            steam(v, "slots/1/read/rootfs", false);
            steam(v, "slots/1/manifest", Value::Null);
            set(v, "storage/btrfs/0/top_level/readonly", Value::Null);
        });
        said(
            &plan(v, &[]).problems,
            &["couldn't read rootfs-B, esp (not run"],
        );
        let v = dump(|v| set(v, "boot/steamos", Value::Null));
        said(
            &plan(v, &[]).problems,
            &["/ wasn't on a partition named rootfs-A or rootfs-B"],
        );
    }

    /// The loader VALUE of a boot record, and whether it was a program.
    fn loader(value: &str, program: bool) -> Value {
        let mut l = Value::Obj(vec![]);
        l.put("value", value);
        l.put("efi_program", program);
        l
    }

    /// What steamcl boots on the source, and each slot's own loader.
    #[test]
    fn what_steamcl_boots() {
        // autorewritten
        said(&plan(dump(|_| ()), &[]).notes, &[KEPT]);
        // The other slot, after an update; it lacks GRUB, B has a loader.
        let b = plan(
            dump(|v| {
                steam(v, "esp/selected", "A");
                steam(v, "slots/0/grubx64_efi", Value::Null);
                steam(v, "slots/0/loader", loader("bad.efi", false));
                steam(v, "slots/1/grub_cfg", Value::Null);
                steam(v, "slots/1/loader", loader("y.efi", true));
                steam(v, "pending/sync_trigger", true);
                set(v, "storage/btrfs/0/top_level/readonly", false);
                set(v, "boot/efi/entries", Value::Arr(vec![]));
            }),
            &[],
        );
        said(
            &b.problems,
            &[
                "steamcl boots slot A, which had no EFI/steamos/grubx64.efi on the source: the restored system would boot nothing",
            ],
        );
        said(
            &b.notes,
            &[
                "boot records select slot A, not B, the slot it was running",
                "names (bad.efi) wasn't a valid x86-64 EFI program on efi-A: steamcl passes over it, as it did",
                "slot B had no EFI/steamos/grub.cfg on the source: restored so; it boots by its boot record's own loader only",
                "WARNING: slot B's boot record names its own loader (y.efi), a valid EFI program on the source: steamcl starts it, not GRUB, and the boot stage checks only that",
                "rootfs-B was writable on the source",
                "an update waited for its reboot when the dump was made",
                "no entry for steamcl.efi, so none is made",
                KEPT,
            ],
        );
        // A slot that steamcl doesn't boot; no entry is to be made anyway.
        let v = dump(|v| {
            steam(v, "slots/0/grub_cfg", Value::Null);
            set(v, "boot/efi/entries", Value::Arr(vec![]));
        });
        let b = plan(v, &["--no-nvram"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        said(
            &b.notes,
            &["it boots nothing until the next update writes it", KEPT],
        );
        // An entry in another case, and by another path.
        let v = dump(|v| set(v, "boot/efi/entries/3/file", "\\X\\STEAMCL.EFI"));
        said(&plan(v, &[]).notes, &[KEPT]);
        // Nothing selected: no loader for the records, or no records.
        for (confs, what) in [
            (vec!["A"], "no slot has both a boot record and a loader"),
            (vec!["A", "B"], "the dump found no boot records"),
        ] {
            let v = dump(|v| {
                steam(v, "esp/selected", Value::Null);
                for x in confs {
                    steam(v, &format!("esp/confs/{x}"), Value::Null);
                }
            });
            said(&plan(v, &[]).problems, &[what]);
        }
    }

    /// The user's partitions beside the eight: one or more, made anew or left
    /// empty; swap holds nothing.
    #[test]
    fn partitions_beside_the_eight() {
        // autorewritten
        let notes = |types: &[&str]| {
            let v = dump(|v| {
                let parts = array(v, &["storage", "disks", "0", "partitions"]);
                for (n, ty) in (9u64..).zip(types) {
                    let mut p = parts[7].clone();
                    p.put("name", format!("nvme0n1p{n}"));
                    p.put("number", n);
                    p.put("partlabel", "games");
                    set(&mut p, "content/type", *ty);
                    parts.push(p);
                }
            });
            plan(v, &[]).notes
        };
        said(
            &notes(&["ntfs", "swap", "ext4"]),
            &[
                "WARNING: nvme0n1p11 (ext4) of the system's disk is not in the backup, which is the eight SteamOS partitions only: made anew and EMPTY",
                "WARNING: nvme0n1p9 (ntfs) of the system's disk is not in the backup, which is the eight SteamOS partitions only: load makes nothing on it, so its partition comes",
                KEPT,
            ],
        );
        said(
            &notes(&["ntfs", "exfat"]),
            &[
                "nvme0n1p9 (ntfs), nvme0n1p10 (exfat) of the system's disk are not in the backup, which is the eight SteamOS partitions only: load makes nothing on them, so their partitions come",
                KEPT,
            ],
        );
    }

    /// The boot stage's steps, and what each slot's /etc overlay step is told.
    #[test]
    fn boot_stage() {
        // autorewritten
        let v = dump(|v| {
            steam(
                v,
                "slots/1/etc_origins",
                crate::json::parse(r#"[{"path": "a b"}]"#).unwrap(),
            );
            steam(v, "slots/0/etc_origins", Value::Arr(vec![]));
            steam(v, "slots/0/etc_origins_upper_absent", true);
            steam(v, "roles/3/uuid", "");
        });
        let b = plan(v.clone(), &["--target", "/x"]);
        let boot = b.stage(Stage::Boot);
        // (The keys' wipe comes between the first two.)
        let why = |i: usize| boot[i].why.as_deref().unwrap();
        for (i, text) in [
            (
                0,
                "refuses to start unless /x/etc/steamos-atomupd/manifest.json is there",
            ),
            (
                2,
                "the restored atimes (the restore stage lists them), to put back",
            ),
            (
                3,
                "SteamOS: the ESP (steamcl, the boot records), both efi partitions",
            ),
            (4, "the partsets match the target's GPT"),
        ] {
            assert!(why(i).starts_with(text), "{i}: {}", why(i));
        }
        assert!(boot[4].warns && boot[4].argv[2].starts_with("t=$(readlink -f /x) "));
        // Slot A's step, B's, and the firmware's entries after them.
        let origins = &boot[5..7];
        assert!(origins.iter().all(|c| c.warns && c.argv[1] == "ovl-origin"));
        let entries = |b: &Built| {
            let mut steps = b.stage(Stage::Boot).iter();
            steps.position(|c| c.argv.first().is_some_and(|a| a == "efibootmgr"))
        };
        assert!(entries(&b).is_some_and(|first| first > 6));
        let args: Vec<String> = origins.iter().map(|c| c.argv[2..].join(" ")).collect();
        assert_eq!(
            args,
            [
                "--what SteamOS slot A's /etc overlay --source 77:0701000000000000050000000000000009000000 --upper-absent /x/var/mnt/var/lib/overlays/etc/upper /x/var/mnt/etc",
                "--what SteamOS slot B's /etc overlay --source 77:0501000000000000050000000000000009000000 --source-uuid bc000000-0000-4000-8000-000000000009 --entries - /x/var/lib/overlays/etc/upper /x/etc",
            ]
        );
        assert_eq!(origins[0].stdin, None);
        assert_eq!(origins[1].stdin.as_deref(), Some("[{\"path\":\"a b\"}]\n"));
        assert!(
            why(5).starts_with(
                "var-A had no /etc upper when the dump was made (slot A never booted)"
            ),
            "{}",
            why(5)
        );
        assert!(why(6).ends_with("when it named the source's /etc; the copied-up entries the dump paired with their own lower files (below) get the restored files' handles the same way"), "{}", why(6));
        // No firmware entry asked for: none made.
        assert_eq!(entries(&plan(v, &["--no-nvram"])), None);
    }

    /// The check gets each role's place on the target, that disk's other
    /// named partitions, and what the dump found of each slot's loaders.
    #[test]
    fn check_is_told_the_target() {
        // autorewritten
        let v = dump(|v| {
            let parts = array(v, &["storage", "disks", "0", "partitions"]);
            for (n, label) in [(9u64, "my games"), (10, "")] {
                let mut p = parts[7].clone();
                p.put("name", format!("nvme0n1p{n}"));
                p.put("number", n);
                p.put("partlabel", label);
                p.put("uuid", "AB");
                parts.push(p);
            }
            add_disk(v);
            steam(v, "slots/0/loader", loader("y.efi", true));
            steam(v, "slots/1/loader", loader("bad.efi", false));
            steam(v, "slots/0/grubx64_efi/efi_program", false);
            steam(v, "slots/0/grub_cfg", Value::Null);
        });
        let b = plan(v, &[]);
        let boot = b.stage(Stage::Boot).iter();
        let script = boot
            .filter_map(|c| c.argv.last())
            .find(|a| a.contains("\ndevs() {"))
            .unwrap();
        for part in [
            "; self=B; sel=B\n",
            "\nextra() { case $1 in 'my games ab') return 0 ;; esac; return 1; }\n",
            "\nnogrub() { case $1 in esac; return 1; }\n",
            "\nbadgrub() { case $1 in A) return 0 ;; esac; return 1; }\n",
            "\nnocfg() { case $1 in A) return 0 ;; esac; return 1; }\n",
            "\nownldr() { case $1 in A) return 0 ;; esac; return 1; }\n",
            "\ngpt rootfs-A /dev/vdb 4\nrfs A /dev/vdb4\ngpt rootfs-B /dev/vdb 5\nrfs B /dev/vdb5\n",
        ] {
            assert!(script.contains(part), "{part}");
        }
    }

    // The check of the restored tree, run by sh.

    const FS: [&str; 2] = [
        "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf",
        "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf",
    ];
    /// The kernel of each slot.
    const KERNEL: [&str; 2] = ["linux-neptune-616", "linux-neptune-72"];
    // Where the tree has them, slot B at its root and A under /var/mnt.
    const GRUB_A: &str = "/t/var/mnt/efi/EFI/steamos/grubx64.efi";
    const GRUB_B: &str = "/t/efi/EFI/steamos/grubx64.efi";
    const CFG_A: &str = "/t/var/mnt/efi/EFI/steamos/grub.cfg";
    const CFG_B: &str = "/t/efi/EFI/steamos/grub.cfg";
    const CONF_A: &str = "/t/esp/SteamOS/conf/A.conf";
    const CONF_B: &str = "/t/esp/SteamOS/conf/B.conf";

    /// The PARTUUID of partition N.
    fn pu(n: impl std::fmt::Display) -> String {
        format!("5c000000-0000-4000-8000-00000000000{n}")
    }

    /// Slot B booted and selected, A the other one.
    fn want() -> Want {
        // autorewritten
        let role = |(n, label): (u32, &str)| RoleWant {
            label: label.into(),
            disk: "/dev/vdb".into(),
            number: n,
            node: format!("/dev/vdb{n}"),
            partuuid: pu(n),
            uuid: match label {
                "rootfs-A" => FS[0].into(),
                "rootfs-B" => FS[1].into(),
                _ => String::new(),
            },
        };
        Want {
            slf: "B".into(),
            selected: "B".into(),
            roles: (1..).zip(LABELS).map(role).collect(),
            others: vec![("Basic data partition".into(), pu(9))],
            ..Want::default()
        }
    }

    /// The start of an x86-64 EFI program, GRUB's shape.
    fn efi() -> Vec<u8> {
        let mut b = vec![0u8; 600];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c] = 0x80;
        b[0x80..0x86].copy_from_slice(b"PE\0\0\x64\x86");
        b
    }

    /// grub.cfg as 3.8.14's update-grub writes it (its shape, cut short).
    fn grub_cfg(search: &str, k: &str) -> String {
        format!(
            "set timeout=0\nif [ x\"${{feature_menuentry_id}}\" = xy ]; then\n  menuentry_id_option=\"--id\"\nfi\nsearch --no-floppy {search}\nmenuentry 'SteamOS' --class steamos $menuentry_id_option 'x' {{\n\tinsmod btrfs\n\tsearch --no-floppy {search}\n\tsteamenv_boot\tlinux /boot/vmlinuz-{k} console=tty1 rd.luks=0 quiet splash\n\tinitrd\t/boot/amd-ucode.img /boot/initramfs-{k}.img\n}}\nsubmenu 'Advanced' {{\n\tmenuentry 'fallback' {{\n\t\tsteamenv_boot\tlinux /boot/vmlinuz-{k} console=tty1\n\t\tinitrd\t/boot/amd-ucode.img /boot/initramfs-{k}-fallback.img\n\t}}\n}}\n"
        )
    }

    /// Slot B's, which searches by SEARCH.
    fn grub_cfg_b(search: &str) -> String {
        grub_cfg(search, KERNEL[1])
    }

    /// The search for slot X's fsid (0 = A).
    fn by_fsid(x: usize) -> String {
        format!("--fs-uuid --set=root {}", FS[x])
    }

    /// A boot record: boot-requested-at, boot-other and image-invalid.
    fn conf(stamp: &str, other: &str, invalid: &str) -> String {
        format!(
            "boot-requested-at: {stamp}\nboot-other: {other}\nboot-other-disabled: 0\nboot-attempts: 0\nimage-invalid: {invalid}\nloader: \ntitle: X\ncomment: 20260707.10\n"
        )
    }

    /// The boot record CONF, naming its own loader L.
    fn with_loader(conf: &str, l: &str) -> String {
        conf.replace("loader: ", &format!("loader: {l}"))
    }

    /// The partsets file F of slot X (0 = A).
    fn partset(f: &str, x: usize) -> String {
        // autorewritten
        let set = |y: usize| {
            let (efi, rootfs, var) = (pu(2 + y), pu(4 + y), pu(6 + y));
            format!("efi {efi}\nrootfs {rootfs}\nvar {var}\n")
        };
        match f {
            "all" => (1..)
                .zip(LABELS)
                .fold(String::new(), |all, (n, l)| all + l + " " + &pu(n) + "\n"),
            "shared" => format!("esp {}\nhome {}\n", pu(1), pu(8)),
            "A" => set(0),
            "B" => set(1),
            "self" => set(x),
            _ => set(1 - x),
        }
    }

    /// A restored tree that passes, with `sfdisk` and `btrfs` in /bin that
    /// answer as the target's GPT and superblocks do.
    fn tree() -> Tree {
        tree_of(1)
    }

    /// The same, slot SLF (0 = A) the one the dump ran from.
    fn tree_of(slf: usize) -> Tree {
        // autorewritten
        let t = Tree::new("steamos-check");
        for (x, k) in KERNEL.into_iter().enumerate() {
            let at = if x == slf { "/t" } else { "/t/var/mnt" };
            t.file(
                &format!("{at}/efi/EFI/steamos/grub.cfg"),
                grub_cfg(&by_fsid(x), k),
            )
            .file(&format!("{at}/efi/EFI/steamos/grubx64.efi"), efi())
            .file(&format!("{at}/boot/vmlinuz-{k}"), "k")
            .file(&format!("{at}/boot/initramfs-{k}.img"), "i")
            .file(&format!("{at}/boot/amd-ucode.img"), "u");
            for f in ["all", "self", "other", "shared", "A", "B"] {
                t.file(&format!("{at}/efi/SteamOS/partsets/{f}"), partset(f, x));
            }
        }
        t.file("/t/esp/efi/steamos/steamcl.efi", "MZ")
            .file("/t/esp/efi/boot/bootx64.efi", "MZ")
            .dir("/t/esp/efi/steamos/factory-reset")
            .file(CONF_A, conf("20261127100000", "0", "0"))
            .file(CONF_B, conf("20261127120000", "0", "0"))
            .file(
                "/bin/sfdisk",
                "#!/bin/sh\n[ \"$1\" = --part-uuid ] && [ \"$2\" = /dev/vdb ] || exit 1\necho \"5C000000-0000-4000-8000-00000000000$3\"\n",
            )
            .file(
                "/bin/btrfs",
                format!("#!/bin/sh\ncase \"$1 $2 $3\" in\n'inspect-internal dump-super /dev/vdb4') u={} ;;\n'inspect-internal dump-super /dev/vdb5') u={} ;;\n*) exit 1 ;;\nesac\nprintf 'superblock: bytenr=65536\\ncsum_type\\t\\t0 (crc32c)\\nfsid\\t\\t\\t%s\\nmetadata_uuid\\t\\t\\t00000000-0000-0000-0000-000000000000\\n' $u\n", FS[0], FS[1]),
            );
        for f in ["/bin/sfdisk", "/bin/btrfs"] {
            crate::testutil::executable(t.p(f));
        }
        t
    }

    fn remove(t: &Tree, path: &str) {
        std::fs::remove_file(t.p(path)).unwrap();
    }

    fn remove_dir(t: &Tree, path: &str) {
        std::fs::remove_dir_all(t.p(path)).unwrap();
    }

    fn slots(which: &[&str]) -> Vec<String> {
        which.iter().map(ToString::to_string).collect()
    }

    /// Whether the check of T passes, its stdout and its stderr.
    fn check(t: &Tree, w: &Want) -> (bool, String, String) {
        // autorewritten
        let script = check_script(&t.p("/t").to_string_lossy(), w);
        let path = format!(
            "{}:{}",
            t.p("/bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let o = std::process::Command::new("sh")
            .args(["-c", &script])
            .env("PATH", path)
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (o.status.success(), text(&o.stdout), text(&o.stderr))
    }

    /// The check passes on T, W's slot the one steamcl boots; its warnings.
    fn passes(t: &Tree, w: &Want) -> String {
        let (ok, out, err) = check(t, w);
        let boots = format!("steamcl boots slot {};", w.selected);
        assert!(ok && out.contains(&boots), "{out}{err}");
        err
    }

    /// The check fails on T with all of WHAT said and N mismatches.
    fn fails(t: &Tree, w: &Want, n: usize, what: &[&str]) {
        let (ok, out, err) = check(t, w);
        for what in what {
            assert!(!ok && err.contains(what), "{what}: {out}{err}");
        }
        let count = format!("steamos: {n} mismatches");
        assert!(err.contains(&count), "{count}: {err}");
    }

    /// The header, whole: values quoted, UUIDs in lower case, the rest of
    /// the script after it whatever the values are.
    #[test]
    fn check_header() {
        // autorewritten
        let role = |label: &str, number: u32| RoleWant {
            label: label.into(),
            disk: "/dev/v b".into(),
            number,
            node: format!("/dev/vb{number}"),
            partuuid: "AB-1".into(),
            uuid: "CD-2".into(),
        };
        let w = Want {
            slf: "B".into(),
            selected: String::new(),
            roles: vec![role("rootfs-B", 5), role("home", 8)],
            others: vec![("it's".into(), "EF".into()), ("x".into(), String::new())],
            no_grub: slots(&["A"]),
            bad_grub: slots(&["B"]),
            no_cfg: slots(&["A", "B"]),
            loaders: vec![],
        };
        let header = r"t=$(readlink -f '/a b') || exit 1; self=B; sel=''
pu() { case $1 in rootfs-B) echo ab-1 ;; home) echo ab-1 ;; esac; }
fsid() { case $1 in B) echo cd-2 ;; esac; }
extra() { case $1 in 'it'\''s ef') return 0 ;; 'x ') return 0 ;; esac; return 1; }
nogrub() { case $1 in A) return 0 ;; esac; return 1; }
badgrub() { case $1 in B) return 0 ;; esac; return 1; }
nocfg() { case $1 in A) return 0 ;; B) return 0 ;; esac; return 1; }
ownldr() { case $1 in esac; return 1; }
devs() {
gpt rootfs-B '/dev/v b' 5
rfs B /dev/vb5
gpt home '/dev/v b' 8
:
}
";
        let script = check_script("/a b", &w);
        let rest = script.strip_prefix(header).expect(&script);
        assert!(rest.starts_with("errs=; nbad=0\n"));
        assert!(check_script("/t", &want()).ends_with(rest));
    }

    #[test]
    fn check_passes() {
        // autorewritten
        let t = tree();
        assert_eq!(passes(&t, &want()), "");
        // 3.9's search by PARTUUID, in capitals; a dev partset, a comment, a
        // line without its newline, and another partition of the disk.
        t.file(
            CFG_B,
            grub_cfg_b(&format!("--part-uuid --set=root {}", pu(5).to_uppercase())),
        )
        .file("/t/efi/SteamOS/partsets/dev", "")
        .file(
            "/t/efi/SteamOS/partsets/all",
            format!(
                "# all\n{}Basic data partition {}",
                partset("all", 1),
                pu(9).to_uppercase()
            ),
        )
        // The same of one of the eight, on a last line that counts; tabs and
        // Windows line ends.
        .file(
            "/t/efi/SteamOS/partsets/shared",
            format!("esp {}\r\nhome\t {}", pu(1), pu(8).to_uppercase()),
        );
        assert_eq!(passes(&t, &want()), "");
        // A the slot the dump ran from: this tree is the other way round, each
        // slot's partsets and GRUB at the wrong place.
        let mut w = want();
        w.slf = "A".into();
        assert!(!check(&t, &w).0);
        assert_eq!(passes(&tree_of(0), &w), "");
    }

    #[test]
    fn check_partsets_and_gpt() {
        // autorewritten
        // A partsets PARTUUID changed.
        let t = tree();
        t.file(
            "/t/var/mnt/efi/SteamOS/partsets/self",
            partset("self", 0).replace(&pu(4), &pu(7)),
        );
        let says = format!(
            "efi-A: SteamOS/partsets/self says rootfs is {}, but rootfs-A is {}",
            pu(7),
            pu(4)
        );
        fails(&t, &want(), 1, &[&says]);
        // self naming the other slot.
        let t = tree();
        t.file("/t/efi/SteamOS/partsets/self", partset("self", 0));
        fails(
            &t,
            &want(),
            3,
            &["efi-B: SteamOS/partsets/self says rootfs is"],
        );
        // A name left out, an unknown one, a file missing.
        let t = tree();
        t.file(
            "/t/efi/SteamOS/partsets/all",
            partset("all", 1).replace("home ", "games "),
        );
        remove(&t, "/t/var/mnt/efi/SteamOS/partsets/shared");
        fails(
            &t,
            &want(),
            3,
            &[
                "efi-B: SteamOS/partsets/all names games (",
                "efi-B: SteamOS/partsets/all doesn't name home",
                "efi-A: SteamOS/partsets/shared isn't there",
            ],
        );
        // A slot's own set naming the other's, or missing.
        let t = tree();
        t.file("/t/efi/SteamOS/partsets/A", partset("B", 1));
        remove(&t, "/t/efi/SteamOS/partsets/B");
        fails(
            &t,
            &want(),
            4,
            &[
                "efi-B: SteamOS/partsets/A says var is",
                "efi-B: SteamOS/partsets/B isn't there",
            ],
        );
        // The target's GPT has another PARTUUID; it can't be read.
        let t = tree();
        let mut w = want();
        w.roles[7].number = 7;
        let says = format!(
            "home (/dev/vdb, partition 7) has PARTUUID {}, not {}",
            pu(7),
            pu(8)
        );
        fails(&t, &w, 1, &[&says]);
        w.roles[7].disk = "/dev/vdc".into();
        fails(&t, &w, 1, &["has PARTUUID (unreadable), not"]);
    }

    #[test]
    fn check_grub_search_and_fsids() {
        // autorewritten
        // A grub.cfg naming the other slot's fsid.
        let t = tree();
        t.file(CFG_B, grub_cfg_b(&by_fsid(0)));
        let says = format!(
            "efi-B: grub.cfg searches for the filesystem {}, not rootfs-B's ({})",
            FS[0], FS[1]
        );
        fails(&t, &want(), 1, &[&says]);
        // Only the menu entry's own search wrong: the last one is what boots.
        let g = grub_cfg_b(&by_fsid(1));
        let (before, after) = g.rsplit_once(FS[1]).unwrap();
        t.file(CFG_B, format!("{before}{}{after}", FS[0]));
        fails(&t, &want(), 1, &[&says]);
        // Another slot's PARTUUID; a label; no search and no linux.
        for (cfg, n, what) in [
            (
                grub_cfg_b(&format!("--part-uuid --set=root {}", pu(4))),
                1,
                &["efi-B: grub.cfg searches for the partition"][..],
            ),
            (
                grub_cfg_b("--label --set=root rootfs"),
                1,
                &["efi-B: grub.cfg searches by label (rootfs)"],
            ),
            (
                "set timeout=0\n".into(),
                2,
                &[
                    "efi-B: grub.cfg has no search before its linux line",
                    "efi-B: grub.cfg has no linux line",
                ],
            ),
        ] {
            t.file(CFG_B, cfg);
            fails(&t, &want(), n, what);
        }
        // Equal fsids; a superblock that isn't the dump's.
        let t = tree();
        let mut w = want();
        w.roles[4].uuid = FS[0].into();
        let has = format!("rootfs-B (/dev/vdb5) has fsid {}, not {}", FS[1], FS[0]);
        fails(&t, &w, 3, &["rootfs-A and rootfs-B have one fsid", &has]);
    }

    #[test]
    fn check_grub_kernel_and_initramfs() {
        // autorewritten
        // A missing kernel, a missing initramfs, no GRUB.
        let t = tree();
        remove(&t, "/t/boot/vmlinuz-linux-neptune-72");
        let kernel =
            "efi-B: grub.cfg's /boot/vmlinuz-linux-neptune-72 isn't on the restored rootfs-B";
        fails(&t, &want(), 1, &[kernel]);
        remove(&t, "/t/var/mnt/boot/initramfs-linux-neptune-616.img");
        remove(&t, GRUB_A);
        fails(
            &t,
            &want(),
            3,
            &[
                kernel,
                "efi-A: grub.cfg's /boot/initramfs-linux-neptune-616.img isn't on the restored rootfs-A",
                "efi-A: EFI/steamos/grubx64.efi isn't there",
            ],
        );
        // GRUB's device before the path and a quoted UUID are fine, and what
        // comes after the first entry isn't looked at; a kernel outside /boot
        // and no initrd aren't.
        let t = tree();
        let cfg = |linux: &str, rest: &str| {
            let search = format!("search -u --set=root '{}'", FS[1]);
            format!("{search}\nlinux {linux} quiet\n{rest}")
        };
        let linux = "($root)/boot/vmlinuz-linux-neptune-72";
        t.file(
            CFG_B,
            cfg(
                linux,
                "initrd /boot/amd-ucode.img\nsearch --label other\nlinux /none\ninitrd /none\n",
            ),
        );
        assert_eq!(passes(&t, &want()), "");
        t.file(CFG_B, cfg("/vmlinuz", ""));
        fails(
            &t,
            &want(),
            2,
            &[
                "efi-B: grub.cfg has no initrd after its linux line",
                "efi-B: grub.cfg's /vmlinuz isn't in rootfs-B's /boot",
            ],
        );
    }

    #[test]
    fn check_boot_records() {
        // autorewritten
        let booting = |x: &str| Want {
            selected: x.into(),
            ..want()
        };
        let (to_a, to_b) = (booting("A"), booting("B"));
        let not_b = "the restored boot records select slot A, the dump's B";
        // A the newer: the dump's B isn't what boots.
        let t = tree();
        t.file(CONF_A, conf("20261128100000", "0", "0"));
        fails(&t, &to_b, 1, &[not_b]);
        // boot-other on B (sticky): A; on both: the last one walked, the
        // oldest, A.
        let t = tree();
        t.file(CONF_B, conf("20261127120000", "1", "0"));
        fails(&t, &to_b, 1, &[not_b]);
        passes(&t, &to_a);
        t.file(CONF_A, conf("20261127100000", "1", "0"));
        passes(&t, &to_a);
        // An invalid image counts as older; a tie is B (S1's guest, fresh
        // from Valve's installer, booted B with both at 0).
        let t = tree();
        t.file(CONF_B, conf("20261127120000", "0", "1"));
        passes(&t, &to_a);
        t.file(CONF_A, conf("0", "0", "0"))
            .file(CONF_B, conf("0", "0", "0"));
        passes(&t, &to_b);
        fails(&t, &to_a, 1, &["select slot B, the dump's A"]);
        // The shell's rule and Rust's (dump's) are one.
        for (a, b) in [
            (conf("5", "0", "0"), conf("7", "0", "0")),
            (conf("5", "0", "1"), conf("3", "0", "0")),
            (conf("5", "0", "1"), conf("7", "1", "1")),
            (conf("x", "0", "0"), conf("1", "0", "0")),
            (conf("9", "1", "0"), conf("1", "0", "1")),
            (conf("9", "1", "0"), conf("1", "1", "1")),
            (conf("9", "1", "1"), conf("", "1", "0")),
            (conf("7", "0", "0"), conf("7", "1", "0")),
            (conf("7", "1", "0"), conf("7", "1", "0")),
            (conf("0", "0", "1"), conf("0", "0", "1")),
            ("# c\nboot-requested-at=8\n".into(), "\n".into()),
        ] {
            t.file(CONF_A, &a).file(CONF_B, &b);
            let records = [("A", &a), ("B", &b)].map(|(x, c)| (x, crate::steamos::parse_conf(c)));
            passes(&t, &booting(&crate::steamos::selected(&records).unwrap().0));
        }
    }

    #[test]
    fn check_the_esp() {
        // autorewritten
        // A record gone, steamcl gone, a factory reset asked for.
        let t = tree();
        remove(&t, CONF_B);
        remove(&t, "/t/esp/efi/boot/bootx64.efi");
        fails(
            &t,
            &want(),
            2,
            &[
                "SteamOS/conf/B.conf isn't on the restored ESP",
                "efi/boot/bootx64.efi isn't on the restored ESP",
            ],
        );
        let t = tree();
        remove(&t, CONF_A);
        remove(&t, "/t/esp/efi/steamos/steamcl.efi");
        t.file("/t/esp/efi/steamos/factory-reset/home.cfg", "\n");
        fails(
            &t,
            &want(),
            3,
            &[
                "SteamOS/conf/A.conf isn't on the restored ESP",
                "efi/steamos/steamcl.efi isn't on the restored ESP",
                "a factory reset is asked for: efi/steamos/factory-reset/home.cfg on the restored ESP",
            ],
        );
    }

    /// The system image's B, never updated: its efi has only the partsets.
    #[test]
    fn check_slot_without_grub() {
        // autorewritten
        let t = tree();
        remove_dir(&t, "/t/var/mnt/efi/EFI");
        let no_cfg = "efi-A: EFI/steamos/grub.cfg isn't there";
        fails(&t, &want(), 2, &[no_cfg]);
        let mut w = want();
        w.no_grub = slots(&["A"]);
        fails(&t, &w, 1, &[no_cfg]);
        w.no_cfg = slots(&["A"]);
        let err = passes(&t, &w);
        let warning = "steamos: warning: slot A had no EFI/steamos/grubx64.efi on the source";
        assert!(err.contains(warning), "{err}");
        // steamcl passes over it, whatever its record says.
        t.file(CONF_A, conf("20261128100000", "0", "0"));
        passes(&t, &w);
        w.selected = "A".into();
        fails(
            &t,
            &w,
            2,
            &[
                "slot A, which steamcl boots, has no GRUB that boots",
                "select slot B, the dump's A",
            ],
        );
        // Never updated, both at 0, B without GRUB: A (the system image).
        let t = tree();
        remove_dir(&t, "/t/efi/EFI");
        t.file(CONF_A, conf("0", "0", "0"))
            .file(CONF_B, conf("0", "0", "0"));
        let mut w = Want {
            selected: "A".into(),
            no_grub: slots(&["B"]),
            no_cfg: slots(&["B"]),
            ..want()
        };
        passes(&t, &w);
        // Neither: nothing boots.
        remove_dir(&t, "/t/var/mnt/efi/EFI");
        w.no_grub = slots(&["A", "B"]);
        w.no_cfg = slots(&["A", "B"]);
        fails(&t, &w, 2, &["select slot (none: neither has a loader)"]);
    }

    /// Part of a slot's GRUB missing or no program on the source: restored
    /// so, unless steamcl boots the slot by it; else a mismatch.
    #[test]
    fn check_slot_with_part_of_grub() {
        // autorewritten
        let warns = |t: &Tree, w: &Want, what: &str| {
            let err = passes(t, w);
            let warning = format!("warning: slot A had {what} on the source");
            assert!(err.contains(&warning), "{what}: {err}");
        };
        // A short or empty grubx64.efi, its grub.cfg leading nowhere.
        for bytes in ["", "MZ short"] {
            let t = tree();
            t.file(GRUB_A, bytes).file(CFG_A, "");
            fails(
                &t,
                &want(),
                3,
                &["efi-A: EFI/steamos/grubx64.efi isn't a valid x86-64 EFI program"],
            );
            let mut w = want();
            w.bad_grub = slots(&["A"]);
            let bad = "an EFI/steamos/grubx64.efi that isn't a valid x86-64 EFI program";
            warns(&t, &w, bad);
            // B's is the dump's to have been good.
            let t2 = tree();
            t2.file(GRUB_B, bytes);
            fails(
                &t2,
                &w,
                2,
                &["efi-B: EFI/steamos/grubx64.efi isn't a valid"],
            );
            // Gone, not bad; and selected.
            remove(&t, GRUB_A);
            fails(&t, &w, 3, &["efi-A: EFI/steamos/grubx64.efi isn't there"]);
            t.file(GRUB_A, bytes);
            w.selected = "A".into();
            fails(
                &t,
                &w,
                2,
                &["slot A, which steamcl boots, has no GRUB that"],
            );
            // By its own loader A boots.
            t.file("/t/var/mnt/efi/SteamOS/y.efi", efi()).file(
                CONF_A,
                with_loader(&conf("20261128100000", "0", "0"), "y.efi"),
            );
            w.loaders = slots(&["A"]);
            warns(&t, &w, bad);
        }
        // No grubx64.efi, a grub.cfg.
        let t = tree();
        remove(&t, GRUB_A);
        let mut w = want();
        w.no_grub = slots(&["A"]);
        warns(&t, &w, "no EFI/steamos/grubx64.efi");
        // A grubx64.efi, no grub.cfg.
        let t = tree();
        remove(&t, CFG_A);
        let mut w = want();
        fails(&t, &w, 1, &["efi-A: EFI/steamos/grub.cfg isn't there"]);
        w.no_cfg = slots(&["A"]);
        warns(&t, &w, "no EFI/steamos/grub.cfg");
        // A good one now (an update since the dump) is checked as any.
        t.file(CFG_A, "");
        w.no_grub = slots(&["A"]);
        w.bad_grub = slots(&["A"]);
        fails(&t, &w, 2, &["efi-A: grub.cfg has no linux line"]);
    }

    /// The program test, in Rust (dump's) and in the check's shell, alike.
    #[test]
    fn efi_programs() {
        // autorewritten
        let edit = |f: &dyn Fn(&mut Vec<u8>)| {
            let mut b = efi();
            f(&mut b);
            b
        };
        let t = tree();
        for (what, b, ok) in [
            ("GRUB's", efi(), true),
            ("512 bytes", edit(&|b| b.truncate(512)), true),
            ("511 bytes", edit(&|b| b.truncate(511)), false),
            ("no MZ", edit(&|b| b[0] = b'N'), false),
            ("no PE", edit(&|b| b[0x81] = 0), false),
            (
                "i386",
                edit(&|b| b[0x84..0x86].copy_from_slice(&[0x4c, 1])),
                false,
            ),
            ("half of x86-64's number", edit(&|b| b[0x85] = 0), false),
            ("header at 0x280", edit(&|b| b[0x3d] = 2), false),
            ("header past 64 KiB", edit(&|b| b[0x3e] = 1), false),
            ("header past 2 GiB", edit(&|b| b[0x3f] = 0xff), false),
            (
                "header at 0x17f, the last place",
                edit(&|b| {
                    b[0x3c..0x3e].copy_from_slice(&[0x7f, 1]);
                    b[0x17f..0x185].copy_from_slice(b"PE\0\0\x64\x86");
                }),
                true,
            ),
            (
                "header at 0x180",
                edit(&|b| {
                    b[0x3c..0x3e].copy_from_slice(&[0x80, 1]);
                    b[0x180..0x186].copy_from_slice(b"PE\0\0\x64\x86");
                }),
                false,
            ),
            ("MZ alone", b"MZ".to_vec(), false),
            ("empty", vec![], false),
        ] {
            assert_eq!(crate::steamos::efi_program(&b), ok, "{what}");
            t.file(GRUB_B, &b);
            let (pass, _, err) = check(&t, &want());
            assert_eq!(pass, ok, "{what}: {err}");
        }
    }

    /// A boot record's own loader: taken only when it is a program on that
    /// slot's efi partition.
    #[test]
    fn check_own_loader() {
        // autorewritten
        let naming = |l: &str| with_loader(&conf("20261127120000", "0", "0"), l);
        let mut was_one = want();
        was_one.loaders = slots(&["B"]);
        // Missing, not a program, outside: said, and GRUB counts.
        for l in ["\\EFI\\x\\y.efi", "bad.efi", "../../etc/x"] {
            let t = tree();
            t.file(CONF_B, naming(l))
                .file("/t/efi/SteamOS/bad.efi", "MZ")
                .file("/t/etc/x", efi());
            let err = passes(&t, &want());
            assert!(err.contains(&format!("({l}) isn't a valid")), "{err}");
            // It was one on the source.
            let gone = format!("efi-B: the loader its boot record names ({l})");
            fails(&t, &was_one, 1, &[&gone]);
        }
        // Programs: absolute, relative to \SteamOS, either slash; on the
        // other slot's efi partition it is none.
        for (l, f) in [
            ("\\EFI\\x\\my ldr.efi", "EFI/x/my ldr.efi"),
            ("/EFI/x/y.efi", "EFI/x/y.efi"),
            ("sub\\y.efi", "SteamOS/sub/y.efi"),
        ] {
            assert_eq!(crate::steamos::loader_path(l).as_deref(), Some(f));
            let t = tree();
            t.file(CONF_B, naming(l))
                .file(&format!("/t/var/mnt/efi/{f}"), efi());
            fails(
                &t,
                &was_one,
                1,
                &["efi-B: the loader its boot record names"],
            );
            t.file(&format!("/t/efi/{f}"), efi());
            let err = passes(&t, &was_one);
            assert!(err.contains("steamcl starts it, not GRUB"), "{err}");
        }
        // `=` for `:`, and only the line whose whole key is "loader".
        let t = tree();
        let record = naming("y.efi").replace("loader: ", " loader = ");
        t.file(CONF_B, record + "old-loader: bad.efi\n# loader: bad.efi\n")
            .file("/t/efi/SteamOS/y.efi", efi());
        let err = passes(&t, &was_one);
        assert!(err.contains("names its own loader (y.efi)"), "{err}");
        // No GRUB in B: its own loader makes it a candidate, a bad one not.
        let t = tree();
        remove_dir(&t, "/t/efi/EFI");
        t.file(CONF_B, naming("y.efi"));
        let mut w = want();
        w.no_grub = slots(&["B"]);
        w.no_cfg = slots(&["B"]);
        fails(&t, &w, 2, &["select slot A, the dump's B"]);
        t.file("/t/efi/SteamOS/y.efi", efi());
        passes(&t, &w);
    }

    /// An update's dev.conf on the ESP (S1) is no slot's: whatever it says.
    #[test]
    fn check_ignores_dev_conf() {
        // autorewritten
        let t = tree();
        for c in [
            conf("0", "0", "0").replace("title: X", "title:"),
            with_loader(&conf("99999999999999", "0", "0"), "\\nope.efi"),
            "garbage".into(),
        ] {
            t.file("/t/esp/SteamOS/conf/dev.conf", c);
            assert_eq!(passes(&t, &want()), "");
        }
    }
}
