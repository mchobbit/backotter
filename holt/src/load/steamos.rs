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
        let t = self.opts.target.clone();
        let Some(slf) = self_slot(st) else {
            self.problems.push("SteamOS: the dump doesn't say which slot it ran from (boot.steamos.self), so the tree can't be mounted".into());
            return Vec::new();
        };
        let mut out = Vec::new();
        for label in LABELS {
            let Some(at) = tree_path(label, &slf) else {
                continue;
            };
            // A missing role: steamos_problems says it.
            let Some(r) = role(st, label) else { continue };
            let (Some(dev), Some(ty)) = (s(r, "device"), s(r, "fstype").filter(|x| !x.is_empty()))
            else {
                self.problems.push(format!(
                    "SteamOS: the dump doesn't say which filesystem {label} holds"
                ));
                continue;
            };
            let Some(node) = self.names.dev(&dev) else {
                self.problems.push(format!(
                    "SteamOS: {label} is on {dev}, which isn't restored"
                ));
                continue;
            };
            let zstd = label.starts_with("rootfs-") && ty == "btrfs";
            let opts = if zstd {
                "compress-force=zstd"
            } else {
                "defaults"
            };
            let what = match at {
                "/" => "the slot the dump ran from, its rootfs",
                "/var/mnt" => "the other slot's rootfs",
                "/esp" => "the ESP (steamcl, the boot records)",
                "/home" => "home",
                p if p.starts_with("/var/mnt/") => "the other slot's",
                _ => "the slot the dump ran from",
            };
            let why = format!(
                "SteamOS: {label}, {what}{}",
                if zstd {
                    "; compress-force=zstd: Valve's image is zstd-compressed, and uncompressed its files don't fit"
                } else {
                    ""
                }
            );
            let dir = if at == "/" {
                t.clone()
            } else {
                format!("{t}{at}")
            };
            out.push((
                at.to_string(),
                Cmd::new(&["mount", "-t", &ty, "-o", opts, &node, &dir]).why(why),
            ));
        }
        out
    }

    /// What version 1 doesn't restore on `SteamOS` (plan problems), and
    /// what the plan should say (notes).
    fn steamos_problems(&mut self, st: &Value) {
        let slf = self_slot(st).unwrap_or_default();
        let missing: Vec<&str> = LABELS
            .iter()
            .copied()
            .filter(|l| role(st, l).is_none())
            .collect();
        if !missing.is_empty() {
            self.problems.push(format!("SteamOS: the source's disk has no partition named {}: version 1 restores the whole layout of two slots only (not the recovery image's single slot)", missing.join(", ")));
        }
        for l in LABELS {
            if role(st, l).is_some_and(|r| s(r, "partuuid").is_none_or(|u| u.is_empty())) {
                self.problems.push(format!(
                    "SteamOS: the dump has no PARTUUID of {l}, which the partsets name"
                ));
            }
        }
        let verity: Vec<String> = strs(st.get("other_partitions"))
            .into_iter()
            .filter(|l| l.starts_with("verity-"))
            .collect();
        let hashed: Vec<String> = SLOTS
            .iter()
            .filter(|x| slot(st, x).is_some_and(|v| yes(v, &["roothash"])))
            .map(|x| format!("efi-{x}'s SteamOS/roothash"))
            .collect();
        if !verity.is_empty() || !hashed.is_empty() {
            self.problems.push(format!("SteamOS with dm-verity ({}) isn't restored in version 1: a rootfs restored as files has another hash", [verity, hashed].concat().join(", ")));
        }
        if yes(st, &["mounts_skipped"]) || yes(st, &["pending", "rauc_active"]) {
            self.problems.push("SteamOS: an update was being written when the dump was made (rauc.service was active): the other slot was half-written and wasn't read; dump and back up again once it has finished".into());
        } else {
            let unread = unread(st);
            if !unread.is_empty() {
                self.problems.push(format!("SteamOS: the dump couldn't read {} (not run as root, or its read-only mount failed), so the plan can't tell whether the system can be restored; dump again as root", unread.join(", ")));
            }
        }
        self.steamos_layout_problems(st);
        if yes(st, &["esp", "factory_reset"]) {
            self.problems.push(format!("SteamOS: a factory reset was asked for on the source ({} in the ESP's {}): the restored system would erase itself at its first boot; boot the source, or remove the request, and back up again", strs(st.at(&["esp", "factory_reset_files"])).join(", "), crate::steamos::FACTORY_RESET));
        }
        let dirlock: Vec<String> = SLOTS
            .iter()
            .filter(|x| slot(st, x).is_some_and(|v| yes(v, &["dirlock"])))
            .map(|x| format!("var-{x}"))
            .collect();
        if !dirlock.is_empty() {
            self.problems.push(format!("SteamOS: dirlock has policies ({}): a home encrypted with fscrypt isn't restored in version 1 (a backup of files loses its encryption policy)", dirlock.join(", ")));
        }
        let fsid = |x: &str| role(st, &format!("rootfs-{x}")).and_then(|r| s(r, "uuid"));
        if let (Some(a), Some(b)) = (fsid("A"), fsid("B")) {
            if a.eq_ignore_ascii_case(&b) {
                self.problems.push(format!("SteamOS: rootfs-A and rootfs-B have one fsid ({a}): GRUB's search finds either, and no backup can tell them apart; update the source once (it writes the other slot anew), and back up again"));
            }
        }
        if !self.layout.uefi() {
            self.problems
                .push("SteamOS with BIOS boot isn't restored: it boots UEFI only".into());
        }
        let opt = [
            ("--new-uuids", self.opts.new_uuids),
            ("--fit-largest", self.opts.fit_largest.is_some()),
            ("--fit", !self.opts.fits.is_empty()),
            ("--new-machine", self.opts.new_machine),
        ];
        for (o, _) in opt.iter().filter(|(_, on)| *on) {
            self.problems.push(not_with(o));
        }
        if slot(st, &slf).is_some_and(|v| {
            yes(v, &["read", "rootfs"]) && v.get("manifest").is_none_or(Value::is_null)
        }) {
            self.problems.push(format!("SteamOS: the source has no /{MARKER}, the file the boot stage's gate and `load status` take to mean the restore is done: a layout bko-holt hasn't seen"));
        }
        let selected = st
            .at(&["esp", "selected"])
            .and_then(Value::as_str)
            .map(str::to_string);
        match selected.as_deref() {
            None if SLOTS.iter().any(|x| st.at(&["esp", "confs", x]).is_some_and(|c| !c.is_null())) => self.problems.push("SteamOS: no slot has both a boot record and a loader (a valid EFI program: EFI/steamos/grubx64.efi on its efi partition, or the record's own), so steamcl boots nothing on the source".into()),
            None if st.get("esp").is_some_and(|e| !e.is_null()) => self.problems.push("SteamOS: the dump found no boot records (SteamOS/conf/A.conf and B.conf on the ESP), which steamcl boots by".into()),
            Some(x) if x != slf => self.notes.push(format!("SteamOS: the source's boot records select slot {x}, not {slf}, the slot it was running (an update had finished and not been rebooted into, or a switch of slots was asked for): the restored system boots {x} first, as the source would have")),
            _ => {}
        }
        for x in SLOTS {
            if let Some(lack) = lacks(st, x).words() {
                let own = own_loader(st, x).is_some_and(|l| l.1);
                let boots = selected.as_deref() == Some(x);
                if boots && !own {
                    self.problems.push(format!("SteamOS: steamcl boots slot {x}, which had {lack}: the restored system would boot nothing"));
                } else if own {
                    self.notes.push(format!("SteamOS: slot {x} had {lack}: restored so; it boots by its boot record's own loader only"));
                } else {
                    self.notes.push(format!("SteamOS: slot {x} had {lack}: restored so; it boots nothing until the next update writes it"));
                }
            }
            match own_loader(st, x) {
                Some((l, true)) => self.notes.push(format!("SteamOS: WARNING: slot {x}'s boot record names its own loader ({l}), a valid EFI program on the source: steamcl starts it, not GRUB, and the boot stage checks only that it is still one")),
                Some((l, false)) => self.notes.push(format!("SteamOS: the loader slot {x}'s boot record names ({l}) wasn't a valid x86-64 EFI program on efi-{x}: steamcl passes over it, as it did on the source")),
                None => {}
            }
            // Read-only or not, as the source was (boot_tail).
            let dev = role(st, &format!("rootfs-{x}")).and_then(|r| s(r, "device"));
            let read = slot(st, x).is_some_and(|v| yes(v, &["read", "rootfs"]));
            let ro = dev
                .and_then(|d| self.btrfs_fs_on(&d))
                .and_then(|f| f.at(&["top_level", "readonly"]).and_then(Value::as_bool));
            match ro {
                Some(false) => self.notes.push(format!("SteamOS: rootfs-{x} was writable on the source (holo-readonly disable, or developer mode): restored writable, as it was")),
                None if read => self.problems.push(format!("SteamOS: the dump doesn't say whether rootfs-{x} was read-only (its btrfs tools failed): dump again")),
                _ => {}
            }
        }
        if yes(st, &["pending", "sync_trigger"]) {
            self.notes.push("SteamOS: an update waited for its reboot when the dump was made, and the shutdown would have copied the running slot's /var changes into the other slot's once more: the restored other slot has its /var as it was before that".into());
        }
        let entry = self
            .layout
            .arr(&["boot", "efi", "entries"])
            .iter()
            .filter_map(|e| s(e, "file"))
            .any(|f| f.to_ascii_lowercase().ends_with("steamcl.efi"));
        if !entry && !self.opts.no_nvram {
            self.notes.push("SteamOS: the source's firmware had no entry for steamcl.efi, so none is made: the restored disk boots by the ESP's efi/boot/bootx64.efi, as the source did".into());
        }
    }

    /// What the backup of the eight doesn't cover, or version 1 can't mount:
    /// a role's filesystem of another kind, another disk (a Steam Deck's SD
    /// card) or another partition of the system's, whose files are in no
    /// backup (dump leaves them out).
    fn steamos_layout_problems(&mut self, st: &Value) {
        for l in LABELS {
            let want = match l.split('-').next() {
                Some("esp" | "efi") => "vfat",
                Some("rootfs") => "btrfs",
                _ => "ext4",
            };
            // An empty one: steamos_mounts says it.
            if let Some(ty) = role(st, l)
                .and_then(|r| s(r, "fstype"))
                .filter(|ty| !ty.is_empty() && ty != want)
            {
                self.problems.push(format!("SteamOS: {l} holds {ty}, not {want}: version 1 restores SteamOS's own layout only"));
            }
        }
        let roles: Vec<String> = LABELS
            .iter()
            .filter_map(|l| role(st, l).and_then(|r| s(r, "device")))
            .collect();
        let mut others = Vec::new();
        // The user's partitions beside the eight: those that format makes anew,
        // and those that load makes nothing on.
        let (mut anew, mut left) = (Vec::new(), Vec::new());
        let apart = super::apart::all(self.layout);
        let mut system = Vec::new();
        for d in self.layout.disks.iter().filter(|d| d.used) {
            if !d.parts.iter().any(|p| roles.contains(&p.name)) {
                others.push((d.name.clone(), d.describe()));
                continue;
            }
            system.push(d.name.clone());
            for p in d.parts.iter().filter(|p| !roles.contains(&p.name)) {
                // The verity ones are refused above.
                let unknown = || super::apart::unknown(self.layout, &p.name);
                if let Some(ty) = s(&p.content, "type")
                    .or_else(unknown)
                    .filter(|ty| ty != "swap")
                {
                    let nothing = super::unbacked::LEFT_EMPTY.contains(&ty.as_str())
                        || apart.iter().any(|a| a.dev == p.name);
                    let to = if nothing { &mut left } else { &mut anew };
                    to.push(format!("{} ({ty})", p.name));
                }
            }
        }
        // The user's call (2026-12-03): offered, never done by itself.
        if !others.is_empty() && !system.is_empty() {
            let names: Vec<String> = others.iter().map(|(n, _)| n.clone()).collect();
            let what: Vec<&str> = others.iter().map(|(_, d)| d.as_str()).collect();
            let stuck = super::unbacked::cant_leave_out(self.layout, &names, &system);
            let tree = "the eight SteamOS partitions only";
            let text = self.images_text("SteamOS", tree, &others, stuck.as_deref());
            let text = text.unwrap_or_else(|| {
                let todo = stuck.clone().unwrap_or_else(|| format!("to leave it out (no target, nothing erased or written there), give load --leave-out-disk {}; or dump again with --only-disk {}", names.join(" --leave-out-disk "), system.join(" --only-disk ")));
                format!("SteamOS: the dump has {} too, which isn't the system's disk: its files aren't in the backup ({tree}), so a restore would erase its target and leave it empty; {todo}", what.join("; "))
            });
            // Coded as the own-tree systems' (load/unbacked.rs
            // `other_disk_problems`): bko-rescue offers to leave them out.
            // (Not where load can't.)
            let images = super::unbacked::images_on(self.layout, &names);
            let names = if stuck.is_some() { Vec::new() } else { names };
            self.coded(
                super::codes::Problem::new(super::codes::ProblemCode::DiskNotInBackup, text)
                    .with("disks", names)
                    .with("system", system.clone())
                    .with("os", "SteamOS")
                    .with("images", images),
            );
        }
        let mut note = |parts: &[String], [one, more]: [&str; 2]| {
            let (are, back) = match parts.len() {
                0 => return,
                1 => ("is", one),
                _ => ("are", more),
            };
            self.notes.push(format!("SteamOS: WARNING: {} of the system's disk {are} not in the backup, which is the eight SteamOS partitions only: {back}, and whatever the target holds there is erased", parts.join(", ")));
        };
        note(&anew, ["made anew and EMPTY on the target"; 2]);
        note(
            &left,
            [
                "load makes nothing on it, so its partition comes back EMPTY",
                "load makes nothing on them, so their partitions come back EMPTY",
            ],
        );
    }

    /// The check's expectations, from boot.steamos and the target's disks.
    fn steamos_want(&self, st: &Value) -> Want {
        let slots = |f: &dyn Fn(Lacks) -> bool| -> Vec<String> {
            SLOTS
                .iter()
                .filter(|x| f(lacks(st, x)))
                .map(ToString::to_string)
                .collect()
        };
        let mut w = Want {
            slf: self_slot(st).unwrap_or_default(),
            selected: st
                .at(&["esp", "selected"])
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            no_grub: slots(&|l| l.grub),
            bad_grub: slots(&|l| l.program),
            no_cfg: slots(&|l| l.cfg),
            loaders: SLOTS
                .iter()
                .filter(|x| own_loader(st, x).is_some_and(|l| l.1))
                .map(ToString::to_string)
                .collect(),
            ..Want::default()
        };
        let mut root_disk = None;
        for l in LABELS {
            let Some(r) = role(st, l) else { continue };
            let dev = s(r, "device").unwrap_or_default();
            let Some((disk, number)) = self.layout.disks.iter().find_map(|d| {
                d.parts
                    .iter()
                    .find(|p| p.name == dev)
                    .map(|p| (d.name.clone(), p.number))
            }) else {
                continue;
            };
            let (Some(tgt), Some(node)) =
                (self.names.mapping.target_of(&disk), self.names.dev(&dev))
            else {
                continue;
            };
            w.roles.push(RoleWant {
                label: l.to_string(),
                disk: format!("/dev/{tgt}"),
                number,
                node,
                partuuid: s(r, "partuuid").unwrap_or_default(),
                uuid: s(r, "uuid").unwrap_or_default(),
            });
            root_disk = Some(disk);
        }
        for d in self.layout.arr(&["storage", "disks"]) {
            if s(d, "name") != root_disk {
                continue;
            }
            for p in objs(d.get("partitions")) {
                if let (Some(n), Some(u)) = (s(p, "partlabel"), s(p, "uuid")) {
                    if !n.is_empty() && !LABELS.contains(&n.as_str()) {
                        w.others.push((n, u));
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
    /// with a warning (`crate::ovlorigin`).  The copied-up entries the dump
    /// paired with their own lower files (`slots[].etc_origins`, on its
    /// standard input) are rewritten the same way; the others are checked.
    /// A slot whose var had no upper when the dump was made (it never
    /// booted: `etc_origins_upper_absent`) has the step too, told so with
    /// --upper-absent: it finds nothing to do unless one is restored after
    /// all.  Without the flag a missing upper is a warning.
    fn steamos_origins(&self, st: &Value) -> Vec<Cmd> {
        let t = &self.opts.target;
        let Some(slf) = self_slot(st) else {
            return Vec::new();
        };
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let at = |p: &str| {
            if p == "/" {
                t.clone()
            } else {
                format!("{t}{p}")
            }
        };
        SLOTS
            .iter()
            .filter_map(|x| {
                let (rl, vl) = (format!("rootfs-{x}"), format!("var-{x}"));
                let r = role(st, &rl)?;
                role(st, &vl)?;
                let (root, var) = (tree_path(&rl, &slf)?, tree_path(&vl, &slf)?);
                let mut a = vec![
                    exe.clone(),
                    "ovl-origin".into(),
                    "--what".into(),
                    format!("SteamOS slot {x}'s /etc overlay"),
                ];
                if let Some(h) = slot(st, x).and_then(|v| s(v, "etc_handle")) {
                    a.extend(["--source".into(), h]);
                }
                if let Some(u) = s(r, "uuid").filter(|u| !u.is_empty()) {
                    a.extend(["--source-uuid".into(), u]);
                }
                // The entries dump paired: a JSON array on stdin (none: an
                // older dump, or nothing to pair).
                let paired = slot(st, x)
                    .and_then(|v| v.get("etc_origins"))
                    .and_then(Value::as_array)
                    .filter(|v| !v.is_empty())
                    .map(|v| Value::Arr(v.clone()).compact());
                if paired.is_some() {
                    a.extend(["--entries".into(), "-".into()]);
                }
                let absent = slot(st, x)
                    .and_then(|v| v.get("etc_origins_upper_absent"))
                    .and_then(Value::as_bool)
                    == Some(true);
                if absent {
                    a.push("--upper-absent".into());
                }
                a.push(format!("{}/{ETC_UPPER}", at(var)));
                a.push(format!("{}/etc", at(root)));
                let entries = if paired.is_some() {
                    "; the copied-up entries the dump paired with their own lower files (below) get the restored files' handles the same way"
                } else {
                    ""
                };
                let why = if absent {
                    format!("{vl} had no /etc upper when the dump was made (slot {x} never booted): nothing to do, unless one is restored after all, whose {} then is rewritten to the restored /etc's handle if it named the source's", crate::ovlorigin::XATTR)
                } else {
                    format!("{vl}'s /etc upper root: its {} names the source {rl}'s /etc by inode, which the restore made anew; 3.8's initramfs mounts the overlay with the index on, which checks it (ESTALE otherwise): rewritten to the restored /etc's handle, nothing else changed, when it named the source's /etc{entries}", crate::ovlorigin::XATTR)
                };
                Some(
                    Cmd {
                        argv: a,
                        stdin: paired.map(|p| p + "\n"),
                        why: Some(why),
                        ..Cmd::default()
                    }
                    .warns(),
                )
            })
            .collect()
    }

    /// `SteamOS` (os-release's ID) whose dump has no boot.steamos: `/` isn't
    /// on a partition named rootfs-A or rootfs-B.  The generic boot stage
    /// would write into its image, so it is refused.
    pub(crate) fn steamos_unrecognised(&mut self) {
        if self.layout.str_at(&["os", "id"]) == Some(crate::steamos::OS_ID)
            && of(&self.layout.v).is_none()
        {
            self.problems.push("SteamOS: / wasn't on a partition named rootfs-A or rootfs-B when the dump was made: version 1 restores SteamOS's own layout only".into());
        }
    }

    /// The boot stage on `SteamOS` (docs/design/steamos.md, "load").
    pub(crate) fn steamos_boot(&mut self, st: &Value) -> Vec<Cmd> {
        self.steamos_problems(st);
        let t = self.opts.target.clone();
        let mut out = vec![Cmd::note(format!(
            "refuses to start unless {t}/{MARKER} is there: the restored rootfs"
        ))];
        out.push(self.atimes_cmd(&t, "if-missing"));
        let what = "SteamOS: the ESP (steamcl, the boot records), both efi partitions (GRUB, the partsets) and both rootfs are restored as they were; no mkinitcpio, no grub-install, no update-grub, no steamcl-install, no chroot: every PARTUUID and fsid they name is kept";
        self.notes.push(what.into());
        out.push(Cmd::note(what));
        out.push(
            Cmd::new(&["sh", "-c", &check_script(&t, &self.steamos_want(st))])
                .why("the partsets match the target's GPT, each slot's GRUB leads to its own rootfs, kernel and initramfs, and the boot records select the dump's slot, in the restored tree")
                .warns(),
        );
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
    use crate::testutil::Tree;

    const FS: [&str; 2] = [
        "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf",
        "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf",
    ];

    fn pu(n: usize) -> String {
        format!("5c000000-0000-4000-8000-00000000000{n}")
    }

    /// Slot B booted and selected, A the other one.
    fn want() -> Want {
        Want {
            slf: "B".into(),
            selected: "B".into(),
            roles: LABELS
                .iter()
                .enumerate()
                .map(|(i, l)| RoleWant {
                    label: l.to_string(),
                    disk: "/dev/vdb".into(),
                    number: i as u32 + 1,
                    node: format!("/dev/vdb{}", i + 1),
                    partuuid: pu(i + 1),
                    uuid: match *l {
                        "rootfs-A" => FS[0].into(),
                        "rootfs-B" => FS[1].into(),
                        _ => String::new(),
                    },
                })
                .collect(),
            others: vec![("Basic data partition".into(), pu(9))],
            no_grub: vec![],
            bad_grub: vec![],
            no_cfg: vec![],
            loaders: vec![],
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

    fn conf(stamp: &str, other: &str, invalid: &str) -> String {
        format!(
            "boot-requested-at: {stamp}\nboot-other: {other}\nboot-other-disabled: 0\nboot-attempts: 0\nimage-invalid: {invalid}\nloader: \ntitle: X\ncomment: 20260707.10\n"
        )
    }

    /// The partsets file F of slot X (0 = A).
    fn partset(f: &str, x: usize) -> String {
        let set = |y: usize| {
            format!(
                "efi {}\nrootfs {}\nvar {}\n",
                pu(2 + y),
                pu(4 + y),
                pu(6 + y)
            )
        };
        match f {
            "all" => LABELS
                .iter()
                .enumerate()
                .map(|(i, l)| format!("{l} {}\n", pu(i + 1)))
                .collect(),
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
        let t = Tree::new("steamos-check");
        for (x, at, k) in [
            (0, "/t/var/mnt", "linux-neptune-616"),
            (1, "/t", "linux-neptune-72"),
        ] {
            t.file(
                &format!("{at}/efi/EFI/steamos/grub.cfg"),
                grub_cfg(&format!("--fs-uuid --set=root {}", FS[x]), k),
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
            .file(
                "/t/esp/SteamOS/conf/A.conf",
                conf("20261127100000", "0", "0"),
            )
            .file(
                "/t/esp/SteamOS/conf/B.conf",
                conf("20261127120000", "0", "0"),
            )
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

    fn check(t: &Tree, w: &Want) -> (bool, String, String) {
        let script = check_script(&t.p("/t").to_string_lossy(), w);
        let path = format!(
            "{}:{}",
            t.p("/bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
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

    /// The check fails on T with WHAT said and N mismatches.
    fn fails(t: &Tree, w: &Want, what: &str, n: usize) {
        let (ok, out, err) = check(t, w);
        assert!(!ok && err.contains(what), "{what}: {out}{err}");
        assert!(
            err.contains(&format!("steamos: {n} mismatches")),
            "{n}: {err}"
        );
    }

    #[test]
    fn check_passes() {
        let t = tree();
        let (ok, out, err) = check(&t, &want());
        assert!(ok && err.is_empty(), "{out}{err}");
        assert!(out.contains("steamcl boots slot B"), "{out}");
        // 3.9's search by PARTUUID, in capitals; a dev partset, a comment, a
        // line without its newline, and another partition of the disk.
        t.file(
            "/t/efi/EFI/steamos/grub.cfg",
            grub_cfg(
                &format!("--part-uuid --set=root {}", pu(5).to_uppercase()),
                "linux-neptune-72",
            ),
        )
        .file("/t/efi/SteamOS/partsets/dev", "")
        .file(
            "/t/efi/SteamOS/partsets/all",
            format!(
                "# all\n{}Basic data partition {}",
                partset("all", 1),
                pu(9).to_uppercase()
            ),
        );
        let (ok, out, err) = check(&t, &want());
        assert!(ok && err.is_empty(), "{out}{err}");
        // A the slot the dump ran from: the same tree the other way round
        // has each slot's partsets and GRUB at the wrong place.
        let mut w = want();
        w.slf = "A".into();
        assert!(!check(&t, &w).0);
    }

    #[test]
    fn check_partsets_and_gpt() {
        // A partsets PARTUUID changed.
        let t = tree();
        t.file(
            "/t/var/mnt/efi/SteamOS/partsets/self",
            partset("self", 0).replace(&pu(4), &pu(7)),
        );
        fails(
            &t,
            &want(),
            &format!(
                "efi-A: SteamOS/partsets/self says rootfs is {}, but rootfs-A is {}",
                pu(7),
                pu(4)
            ),
            1,
        );
        // self naming the other slot.
        let t = tree();
        t.file("/t/efi/SteamOS/partsets/self", partset("self", 0));
        fails(
            &t,
            &want(),
            "efi-B: SteamOS/partsets/self says rootfs is",
            3,
        );
        // A name left out, an unknown one, a file missing.
        let t = tree();
        t.file(
            "/t/efi/SteamOS/partsets/all",
            partset("all", 1).replace("home ", "games "),
        );
        std::fs::remove_file(t.p("/t/var/mnt/efi/SteamOS/partsets/shared")).unwrap();
        fails(&t, &want(), "efi-B: SteamOS/partsets/all names games (", 3);
        fails(
            &t,
            &want(),
            "efi-B: SteamOS/partsets/all doesn't name home",
            3,
        );
        fails(&t, &want(), "efi-A: SteamOS/partsets/shared isn't there", 3);
        // The target's GPT has another PARTUUID; it can't be read.
        let t = tree();
        let mut w = want();
        w.roles[7].number = 7;
        fails(
            &t,
            &w,
            &format!(
                "home (/dev/vdb, partition 7) has PARTUUID {}, not {}",
                pu(7),
                pu(8)
            ),
            1,
        );
        w.roles[7].disk = "/dev/vdc".into();
        fails(&t, &w, "has PARTUUID (unreadable), not", 1);
    }

    #[test]
    fn check_grub_and_fsids() {
        // A grub.cfg naming the other slot's fsid.
        let t = tree();
        t.file(
            "/t/efi/EFI/steamos/grub.cfg",
            grub_cfg(
                &format!("--fs-uuid --set=root {}", FS[0]),
                "linux-neptune-72",
            ),
        );
        fails(
            &t,
            &want(),
            &format!(
                "efi-B: grub.cfg searches for the filesystem {}, not rootfs-B's ({})",
                FS[0], FS[1]
            ),
            1,
        );
        // Only the menu entry's own search wrong: the last one is what boots.
        let t = tree();
        let g = grub_cfg(
            &format!("--fs-uuid --set=root {}", FS[1]),
            "linux-neptune-72",
        );
        let at = g.rfind(FS[1]).unwrap();
        t.file(
            "/t/efi/EFI/steamos/grub.cfg",
            format!("{}{}{}", &g[..at], FS[0], &g[at + 36..]),
        );
        fails(
            &t,
            &want(),
            "efi-B: grub.cfg searches for the filesystem",
            1,
        );
        // Another slot's PARTUUID; a label; no search; no linux.
        let t = tree();
        let cfg = |s: &str| grub_cfg(s, "linux-neptune-72");
        t.file(
            "/t/efi/EFI/steamos/grub.cfg",
            cfg(&format!("--part-uuid --set=root {}", pu(4))),
        );
        fails(&t, &want(), "efi-B: grub.cfg searches for the partition", 1);
        t.file(
            "/t/efi/EFI/steamos/grub.cfg",
            cfg("--label --set=root rootfs"),
        );
        fails(&t, &want(), "efi-B: grub.cfg searches by label (rootfs)", 1);
        t.file("/t/efi/EFI/steamos/grub.cfg", "set timeout=0\n");
        fails(&t, &want(), "efi-B: grub.cfg has no linux line", 2);
        // A missing kernel, a missing initramfs, no GRUB.
        let t = tree();
        std::fs::remove_file(t.p("/t/boot/vmlinuz-linux-neptune-72")).unwrap();
        fails(
            &t,
            &want(),
            "efi-B: grub.cfg's /boot/vmlinuz-linux-neptune-72 isn't on the restored rootfs-B",
            1,
        );
        std::fs::remove_file(t.p("/t/var/mnt/boot/initramfs-linux-neptune-616.img")).unwrap();
        std::fs::remove_file(t.p("/t/var/mnt/efi/EFI/steamos/grubx64.efi")).unwrap();
        fails(
            &t,
            &want(),
            "efi-A: grub.cfg's /boot/initramfs-linux-neptune-616.img isn't on the restored rootfs-A",
            3,
        );
        fails(&t, &want(), "efi-A: EFI/steamos/grubx64.efi isn't there", 3);
        // Equal fsids; a superblock that isn't the dump's.
        let t = tree();
        let mut w = want();
        w.roles[4].uuid = FS[0].into();
        fails(&t, &w, "rootfs-A and rootfs-B have one fsid", 3);
        fails(
            &t,
            &w,
            &format!("rootfs-B (/dev/vdb5) has fsid {}, not {}", FS[1], FS[0]),
            3,
        );
    }

    #[test]
    fn check_boot_records() {
        let b = "/t/esp/SteamOS/conf/B.conf";
        let a = "/t/esp/SteamOS/conf/A.conf";
        // A the newer: the dump's B isn't what boots.
        let t = tree();
        t.file(a, conf("20261128100000", "0", "0"));
        fails(
            &t,
            &want(),
            "the restored boot records select slot A, the dump's B",
            1,
        );
        // boot-other on B (sticky): A; on both: the last one walked, the
        // oldest, A.
        let t = tree();
        t.file(b, conf("20261127120000", "1", "0"));
        fails(&t, &want(), "select slot A, the dump's B", 1);
        let mut w = want();
        w.selected = "A".into();
        assert!(check(&t, &w).0);
        t.file(a, conf("20261127100000", "1", "0"));
        assert!(check(&t, &w).0, "{:?}", check(&t, &w));
        // An invalid image counts as older; a tie is B (S1's guest, fresh
        // from Valve's installer, booted B with both at 0).
        let t = tree();
        t.file(b, conf("20261127120000", "0", "1"));
        assert!(check(&t, &w).0);
        t.file(a, conf("0", "0", "0")).file(b, conf("0", "0", "0"));
        assert!(check(&t, &want()).0);
        fails(&t, &w, "select slot B, the dump's A", 1);
        for (ca, cb) in [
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
            t.file(a, &ca).file(b, &cb);
            let p = crate::steamos::parse_conf;
            w.selected = crate::steamos::selected(&[("A", p(&ca)), ("B", p(&cb))])
                .unwrap()
                .0;
            let (ok, _, err) = check(&t, &w);
            assert!(ok, "{ca}{cb}: {err}");
        }
        // A record gone, steamcl gone, a factory reset asked for.
        let t = tree();
        std::fs::remove_file(t.p(b)).unwrap();
        std::fs::remove_file(t.p("/t/esp/efi/boot/bootx64.efi")).unwrap();
        fails(
            &t,
            &want(),
            "SteamOS/conf/B.conf isn't on the restored ESP",
            2,
        );
        fails(
            &t,
            &want(),
            "efi/boot/bootx64.efi isn't on the restored ESP",
            2,
        );
        let t = tree();
        t.file("/t/esp/efi/steamos/factory-reset/home.cfg", "\n");
        fails(
            &t,
            &want(),
            "a factory reset is asked for: efi/steamos/factory-reset/home.cfg on the restored ESP",
            1,
        );
    }

    /// The system image's B, never updated: its efi has only the partsets.
    #[test]
    fn check_slot_without_grub() {
        let t = tree();
        std::fs::remove_dir_all(t.p("/t/var/mnt/efi/EFI")).unwrap();
        fails(&t, &want(), "efi-A: EFI/steamos/grub.cfg isn't there", 2);
        let mut w = want();
        w.no_grub = vec!["A".into()];
        fails(&t, &w, "efi-A: EFI/steamos/grub.cfg isn't there", 1);
        w.no_cfg = w.no_grub.clone();
        let (ok, _, err) = check(&t, &w);
        assert!(
            ok && err
                .contains("steamos: warning: slot A had no EFI/steamos/grubx64.efi on the source"),
            "{err}"
        );
        // steamcl passes over it, whatever its record says.
        t.file(
            "/t/esp/SteamOS/conf/A.conf",
            conf("20261128100000", "0", "0"),
        );
        let (ok, _, err) = check(&t, &w);
        assert!(ok, "{err}");
        w.selected = "A".into();
        fails(
            &t,
            &w,
            "slot A, which steamcl boots, has no GRUB that boots",
            2,
        );
        fails(&t, &w, "select slot B, the dump's A", 2);
        // Never updated, both at 0, B without GRUB: A (the system image).
        let t = tree();
        std::fs::remove_dir_all(t.p("/t/efi/EFI")).unwrap();
        t.file("/t/esp/SteamOS/conf/A.conf", conf("0", "0", "0"))
            .file("/t/esp/SteamOS/conf/B.conf", conf("0", "0", "0"));
        let mut w = want();
        w.no_grub = vec!["B".into()];
        w.no_cfg = vec!["B".into()];
        w.selected = "A".into();
        let (ok, _, err) = check(&t, &w);
        assert!(ok, "{err}");
        // Neither: nothing boots.
        std::fs::remove_dir_all(t.p("/t/var/mnt/efi/EFI")).unwrap();
        w.no_grub = vec!["A".into(), "B".into()];
        w.no_cfg = w.no_grub.clone();
        fails(&t, &w, "select slot (none: neither has a loader)", 2);
    }

    /// Part of a slot's GRUB missing or no program on the source: restored
    /// so, unless steamcl boots the slot by it; else a mismatch.
    #[test]
    fn check_slot_with_part_of_grub() {
        let a = "/t/var/mnt/efi/EFI/steamos/grubx64.efi";
        let says = |t: &Tree, w: &Want, what: &str| {
            let (ok, _, err) = check(t, w);
            assert!(
                ok && err.contains(&format!("warning: slot A had {what} on the source")),
                "{what}: {err}"
            );
        };
        // A short or empty grubx64.efi, its grub.cfg leading nowhere.
        for bytes in ["", "MZ short"] {
            let t = tree();
            t.file(a, bytes)
                .file("/t/var/mnt/efi/EFI/steamos/grub.cfg", "");
            let mut w = want();
            let bad = "an EFI/steamos/grubx64.efi that isn't a valid x86-64 EFI program";
            fails(
                &t,
                &w,
                "efi-A: EFI/steamos/grubx64.efi isn't a valid x86-64 EFI program",
                3,
            );
            w.bad_grub = vec!["A".into()];
            says(&t, &w, bad);
            // B's is the dump's to have been good.
            let t2 = tree();
            t2.file("/t/efi/EFI/steamos/grubx64.efi", bytes);
            fails(&t2, &w, "efi-B: EFI/steamos/grubx64.efi isn't a valid", 2);
            // Gone, not bad; and selected.
            std::fs::remove_file(t.p(a)).unwrap();
            fails(&t, &w, "efi-A: EFI/steamos/grubx64.efi isn't there", 3);
            t.file(a, bytes);
            w.selected = "A".into();
            fails(&t, &w, "slot A, which steamcl boots, has no GRUB that", 2);
            // By its own loader A boots.
            t.file("/t/var/mnt/efi/SteamOS/y.efi", efi()).file(
                "/t/esp/SteamOS/conf/A.conf",
                conf("20261128100000", "0", "0").replace("loader: ", "loader: y.efi"),
            );
            w.loaders = vec!["A".into()];
            says(&t, &w, bad);
        }
        // No grubx64.efi, a grub.cfg.
        let t = tree();
        std::fs::remove_file(t.p(a)).unwrap();
        let mut w = want();
        w.no_grub = vec!["A".into()];
        says(&t, &w, "no EFI/steamos/grubx64.efi");
        // A grubx64.efi, no grub.cfg.
        let t = tree();
        std::fs::remove_file(t.p("/t/var/mnt/efi/EFI/steamos/grub.cfg")).unwrap();
        let mut w = want();
        fails(&t, &w, "efi-A: EFI/steamos/grub.cfg isn't there", 1);
        w.no_cfg = vec!["A".into()];
        says(&t, &w, "no EFI/steamos/grub.cfg");
        // A good one now (an update since the dump) is checked as any.
        let t = tree();
        t.file("/t/var/mnt/efi/EFI/steamos/grub.cfg", "");
        w.no_grub = vec!["A".into()];
        w.bad_grub = vec!["A".into()];
        fails(&t, &w, "efi-A: grub.cfg has no linux line", 2);
    }

    /// The program test, in Rust (dump's) and in the check's shell, alike.
    #[test]
    fn efi_programs() {
        let edit = |f: &dyn Fn(&mut Vec<u8>)| {
            let mut b = efi();
            f(&mut b);
            b
        };
        for (b, ok) in [
            (efi(), true),
            (edit(&|b| b.truncate(512)), true),
            (edit(&|b| b.truncate(511)), false),
            (edit(&|b| b[0] = b'N'), false),
            (edit(&|b| b[0x81] = 0), false),
            (edit(&|b| b[0x84..0x86].copy_from_slice(&[0x4c, 1])), false),
            (edit(&|b| b[0x3d] = 2), false),
            (edit(&|b| b[0x3f] = 0xff), false),
            (
                edit(&|b| {
                    b[0x3c] = 0x7f;
                    b[0x3d] = 1;
                    b[0x17f..0x185].copy_from_slice(b"PE\0\0\x64\x86");
                }),
                true,
            ),
            (b"MZ".to_vec(), false),
            (vec![], false),
        ] {
            assert_eq!(crate::steamos::efi_program(&b), ok, "{:?}", b.get(..2));
            let t = tree();
            t.file("/t/efi/EFI/steamos/grubx64.efi", &b);
            let (pass, _, err) = check(&t, &want());
            assert_eq!(pass, ok, "{} bytes: {err}", b.len());
        }
    }

    /// A boot record's own loader: taken only when it is a program on that
    /// slot's efi partition.
    #[test]
    fn check_own_loader() {
        let conf_of =
            |l: &str| conf("20261127120000", "0", "0").replace("loader: ", &format!("loader: {l}"));
        let b = "/t/esp/SteamOS/conf/B.conf";
        // Missing, not a program, outside: said, and GRUB counts.
        for l in ["\\EFI\\x\\y.efi", "bad.efi", "../../etc/x"] {
            let t = tree();
            t.file(b, conf_of(l))
                .file("/t/efi/SteamOS/bad.efi", "MZ")
                .file("/t/etc/x", efi());
            let (ok, _, err) = check(&t, &want());
            assert!(ok && err.contains(&format!("({l}) isn't a valid")), "{err}");
            // It was one on the source.
            let mut w = want();
            w.loaders = vec!["B".into()];
            fails(
                &t,
                &w,
                &format!("efi-B: the loader its boot record names ({l})"),
                1,
            );
        }
        // Programs: absolute, relative to \SteamOS, either slash; on the
        // other slot's efi partition it is none.
        for (l, f) in [
            ("\\EFI\\x\\my ldr.efi", "EFI/x/my ldr.efi"),
            ("/EFI/x/y.efi", "EFI/x/y.efi"),
            ("sub\\y.efi", "SteamOS/sub/y.efi"),
        ] {
            assert_eq!(crate::steamos::loader_path(l).as_deref(), Some(f));
            let mut w = want();
            w.loaders = vec!["B".into()];
            let t = tree();
            t.file(b, conf_of(l)).file(&format!("/t/efi/{f}"), efi());
            let (ok, _, err) = check(&t, &w);
            assert!(ok && err.contains("steamcl starts it, not GRUB"), "{err}");
            let t = tree();
            t.file(b, conf_of(l))
                .file(&format!("/t/var/mnt/efi/{f}"), efi());
            fails(&t, &w, "efi-B: the loader its boot record names", 1);
        }
        // No GRUB in B: its own loader makes it a candidate, a bad one not.
        let t = tree();
        std::fs::remove_dir_all(t.p("/t/efi/EFI")).unwrap();
        t.file(b, conf_of("y.efi"));
        let mut w = want();
        w.no_grub = vec!["B".into()];
        w.no_cfg = vec!["B".into()];
        fails(&t, &w, "select slot A, the dump's B", 2);
        t.file("/t/efi/SteamOS/y.efi", efi());
        assert!(check(&t, &w).0, "{:?}", check(&t, &w));
    }

    /// An update's dev.conf on the ESP (S1) is no slot's: whatever it says.
    #[test]
    fn check_ignores_dev_conf() {
        let t = tree();
        for c in [
            conf("0", "0", "0").replace("title: X", "title:"),
            conf("99999999999999", "0", "0").replace("loader: ", "loader: \\nope.efi"),
            "garbage".into(),
        ] {
            t.file("/t/esp/SteamOS/conf/dev.conf", c);
            let (ok, out, err) = check(&t, &want());
            assert!(ok && err.is_empty(), "{out}{err}");
            assert!(out.contains("steamcl boots slot B"), "{out}");
        }
    }
}
