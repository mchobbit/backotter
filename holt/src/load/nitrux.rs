//! `load` for Nitrux 7 (docs/design/nitrux.md, `crate::nitrux`).  Every
//! stage before the last is the generic one: the dump's fstab is the
//! installer's (the real root's, which dump read under NX Overlayroot's
//! mount of it), so the four filesystems are made and mounted at their own
//! places, with their UUIDs and labels, and the LUKS2 containers with
//! theirs.
//!
//! The boot stage regenerates nothing and runs nothing from the restored
//! tree: no chroot, no update-initramfs, no update-grub, no grub-install.
//! The kernel, its initramfs and grub.cfg come back with `/` (which holds
//! /boot), GRUB with the ESP; they name the filesystems and containers by
//! the UUIDs the restore kept (`--new-uuids` is refused).  The stage gives
//! the restored `/crypto_keyfile.bin` its keyslots, as every Linux boot stage
//! does (`restored_key_files`, no chroot), checks that what each GRUB entry
//! needs came back (`check_script`), makes the UEFI entry
//! (\EFI\Nitrux\grubx64.efi, the source's), writes its log and ends as
//! every Linux boot stage does.

use super::commands::{Builder, Cmd, log_copy};
use crate::json::Value;
use crate::nitrux::{GRUB_EFI, OS_ID, TREE};

/// For the plan's notes: what the boot stage leaves as it is.
pub const KEPT: &str = "Nitrux: /boot (the kernel, its initramfs and grub.cfg) and GRUB on the ESP are restored verbatim; no update-initramfs, no update-grub, no grub-install, no chroot";

/// The layout's `boot.nitrux` where it's an object, whatever `os.id` says.
/// Where it's none and the source is Nitrux: Null, which `nitrux_problems`
/// refuses.
pub fn of(layout: &Value) -> Option<&Value> {
    let recorded = layout.at(&["boot", "nitrux"]);
    let is_nitrux = layout.str_at(&["os", "id"]) == Some(OS_ID);
    recorded
        .filter(|d| d.as_object().is_some())
        .or(is_nitrux.then_some(&Value::Null))
}

/// The check of a restored Nitrux at T, as a shell script; D is the dump's
/// `boot.nitrux`.  It checks three things:
///
/// - The filesystems mounted at /, /home and /var/lib are the source's
///   (`CHECK_FUNCTIONS`, `mnt`).
/// - grub.cfg is there, has an entry as `10_linux` writes it, and what its
///   entries for this system load is on the restored `/` (`ENTRIES_AWK`
///   reads them, `CHECK_ENTRIES` judges them).
/// - GRUB is on the ESP.
///
/// The errors come last, after the warnings, ended by a count, so the last
/// lines of a failure (all the terminal shows of it) name what failed.  Only
/// a T that `readlink -f` can't resolve ends the check at once, without a
/// word.
///
/// The constants are fixed text.  The dump's values go through
/// `shell_quote`; one it lacks is empty.
pub fn check_script(t: &str, d: &Value) -> String {
    // autorewritten
    use super::shell_quote;
    let value = |key| shell_quote(d.get_str(key).unwrap_or_default());
    let variables = format!(
        "set -f; t=$(readlink -f {}) || exit 1; root={}; luks={}; esp={}; label={}; errs=; nbad=0\n",
        shell_quote(t),
        value("root_uuid"),
        value("root_luks_uuid"),
        value("esp_uuid"),
        value("root_label"),
    );
    let mounts = format!(
        "mnt / \"$root\" \"$label\"\nmnt /home {} {}\nmnt /var/lib {} {}\n",
        value("home_uuid"),
        value("home_label"),
        value("var_lib_uuid"),
        value("var_lib_label"),
    );
    // Inside the script's single quotes, each of awk's own is '"'"'.
    let awk = ENTRIES_AWK.replace('\'', r#"'"'"'"#);
    let entries = format!(
        r#"cfg="$t/boot/grub/grub.cfg"; n=0; main=0; out=
if [ -f "$cfg" ]; then
  out=$(awk -v root="$root" -v luks="$luks" -v label="$label" '{awk}' "$cfg" | sort -u)
else err "/boot/grub/grub.cfg isn't there"; fi
"#
    );
    let grub = format!(
        r#"[ -s "$t/boot/efi/{GRUB_EFI}" ] || err "/boot/efi/{GRUB_EFI} (GRUB, which the UEFI entry starts) isn't on the restored ESP"
"#
    );
    [
        &variables,
        CHECK_FUNCTIONS,
        &mounts,
        &entries,
        CHECK_ENTRIES,
        &grub,
        CHECK_VERDICT,
    ]
    .concat()
}

/// `err TEXT` keeps an error for the end, `warn TEXT` says a warning at
/// once.  `mnt PLACE UUID LABEL`: the filesystem mounted at PLACE has the UUID
/// that fstab and the kernel line name, and the label that NUTS and the
/// rescue entry find it by.  Nothing mounted at PLACE is an error; an empty
/// UUID is no check at all, an empty LABEL none of the label.
const CHECK_FUNCTIONS: &str = r#"err() { errs="${errs}Nitrux: $*
"; nbad=$((nbad + 1)); }
warn() { echo "Nitrux: warning: $*" >&2; }
mnt() {
  [ -n "$2" ] || return 0
  u=$(findmnt -n -o UUID -M "$t${1%/}" 2>/dev/null) || u=
  if [ -z "$u" ]; then err "nothing is mounted at $1 in the restored tree (it should be the filesystem $2)"; return; fi
  [ "$u" = "$2" ] || err "the filesystem at $1 is $u, not $2, which fstab and the kernel line name"
  [ -z "$3" ] || { l=$(findmnt -n -o LABEL -M "$t${1%/}" 2>/dev/null) || l=; [ "$l" = "$3" ] || err "the filesystem at $1 is labelled '$l', not '$3', which NUTS and the rescue entry find it by"; }
}
"#;

/// The awk program that reads grub.cfg.  An entry is this system's own
/// (`ours`) when a `linux` line's root= names the root by its UUID, its
/// label or its container's mapper name, or when a `search` for the root's
/// UUID or label comes before that line in it.  What it prints, a line each
/// (`check_script` sorts them and keeps each once, `sort -u`):
///
/// - `main TITLE`: an entry as `10_linux` writes it.  In it,
///   `cryptomount -u` of the root's container (when the root is in one),
///   its UUID with or without its dashes (hence `flat`), then a `linux`
///   line with `root=UUID=<root>` whose last root=
///   (initramfs-tools takes the last) is that or
///   `/dev/mapper/luks-<container>`, with `cryptdevice=UUID=` of the
///   container when it's the mapper.  The `cryptomount` before every entry
///   (the font's) and the Intel Xe entry, which opens nothing, don't count.
/// - `lastroot ROOT TITLE`: one of ours whose last root= doesn't name the root.
/// - `file ours|other linux|initrd PATH`: what an entry loads, PATH without
///   its quotes and `($root)`, which is the restored `/`.
/// - `search UUID`: a `search` by UUID, in an entry or not.
const ENTRIES_AWK: &str = r#"
    function flat(u) { gsub("-", "", u); return tolower(u) }
    function reset() { inent = 0; name = ""; crypt = 0; srch = 0 }
    BEGIN { reset(); fl = flat(luks); mapper = "/dev/mapper/luks-" luks }
    $1 == "menuentry" || $1 == "submenu" { reset(); inent = ($1 == "menuentry"); name = $0; if (match($0, /'[^']*'/)) name = substr($0, RSTART + 1, RLENGTH - 2); next }
    $1 == "}" { reset(); next }
    inent && $1 == "cryptomount" { for (i = 2; i <= NF; i++) if ($i != "-u" && flat($i) == fl && fl != "") crypt = 1 }
    inent && $1 == "search" { f = ""; for (i = 2; i <= NF; i++) { if ($i == "--fs-uuid" || $i == "-u") f = "u"; else if ($i == "--label" || $i == "-l") f = "l"; else if ($i !~ /^-/) { if ((f == "u" && $i == root) || (f == "l" && $i == label)) srch = 1; break } } }
    $1 == "search" { f = 0; for (i = 2; i <= NF; i++) { if ($i == "--fs-uuid" || $i == "-u") f = 1; else if (f && $i !~ /^-/) { print "search", $i; break } } }
    function path(p) { gsub(/^["']|["']$/, "", p); sub(/^\(\$root\)/, "", p); return p }
    inent && $1 ~ /^linux(16|efi)?$/ {
      byuuid = 0; last = ""; cd = 0; ours = srch
      for (i = 3; i <= NF; i++) {
        if ($i ~ /^root=/) { last = substr($i, 6); if (last == "UUID=" root || (label != "" && last == "LABEL=" label) || (luks != "" && last == mapper)) ours = 1; if (last == "UUID=" root) byuuid = 1 }
        if (luks != "" && index($i, "cryptdevice=UUID=" luks ":") == 1) cd = 1
      }
      cur = ours
      if (ours && !(last == "UUID=" root || (label != "" && last == "LABEL=" label) || (luks != "" && last == mapper))) print "lastroot", (last == "" ? "(none)" : last), name
      if (byuuid && (luks == "" || (crypt && (last == "UUID=" root || (last == mapper && cd))))) print "main", name
      print "file", (ours ? "ours" : "other"), "linux", path($2)
      next
    }
    inent && $1 ~ /^initrd(16|efi)?$/ { for (i = 2; i <= NF; i++) print "file", (cur ? "ours" : "other"), "initrd", path($i) }
  "#;

/// What `ENTRIES_AWK` found, judged.  The entries that start this system are
/// Nitrux's own: a last root= that doesn't name the root is an error, and so is a
/// kernel or initramfs that isn't a non-empty file on the restored `/`.
/// Another system's entries (os-prober's, a `40_custom` one) are only warned
/// of: a missing file, a `search` for a filesystem that is neither the root
/// nor the ESP.  A path on another device, or with a variable in it, can't
/// be checked: a warning, whosever the entry is.  A grub.cfg with no entry
/// that starts this system, or with none as `10_linux` writes it, is an
/// error.
const CHECK_ENTRIES: &str = r#"while read -r w a b c; do
  case $w in
    main) main=$((main + 1)) ;;
    lastroot) err "grub.cfg: the entry '$b${c:+ $c}' starts this system, but its last root= (the one initramfs-tools takes) is '$a'" ;;
    search) [ "$a" = "$root" ] || [ "$a" = "$esp" ] || warn "grub.cfg searches for the filesystem $a, which is neither the root ($root) nor the ESP ($esp): another system's entry" ;;
    file)
      [ "$a" = ours ] && [ "$b" = linux ] && n=$((n + 1))
      case $c in
        '') continue ;;
        '('* | *'$'*) warn "grub.cfg: $b $c isn't a path bko-holt can check" ;;
        /*) [ -s "$t$c" ] || if [ "$a" = ours ]; then err "grub.cfg: $b $c isn't on the restored /"; else warn "grub.cfg: another system's $b $c isn't on the restored / (an entry os-prober or 40_custom added)"; fi ;;
        *) if [ "$a" = ours ]; then err "grub.cfg: $b $c isn't a path on /"; else warn "grub.cfg: another system's $b $c isn't a path bko-holt can check"; fi ;;
      esac ;;
  esac
done <<END
$out
END
[ ! -f "$cfg" ] || [ "$n" -gt 0 ] || err "grub.cfg has no entry that starts this system"
if [ -f "$cfg" ] && [ "$main" = 0 ]; then
  if [ -n "$luks" ]; then err "grub.cfg has no entry as 10_linux writes it: one that opens the root's container ($luks) with cryptomount and starts the root by its UUID ($root), with root=UUID=$root or root=/dev/mapper/luks-$luks (and cryptdevice=UUID=$luks:...) last"
  else err "grub.cfg has no entry as 10_linux writes it: one that starts the root by its UUID ($root)"; fi
fi
"#;

/// The errors and their count, or what was found in place.
const CHECK_VERDICT: &str = r#"[ -z "$errs" ] || { printf %s "$errs" >&2; echo "Nitrux: $nbad of the things its start needs aren't in the restored tree" >&2; exit 1; }
echo "Nitrux: $n kernels with their initramfs, grub.cfg and GRUB in place"
"#;

impl Builder<'_> {
    /// What isn't restored on Nitrux (plan problems).  D is `boot.nitrux`,
    /// as `of` gives it.
    fn nitrux_problems(&mut self, d: &Value) {
        // autorewritten
        if d.as_object().is_none() {
            self.problems.push("Nitrux: the dump has nothing of its layout (boot.nitrux), so load can't restore it: dump again with this bko-holt".into());
            return;
        }
        let refusals = d.arr_at(&["refusals"]).iter().filter_map(Value::as_str);
        self.problems
            .extend(refusals.map(|r| format!("the dump refused this system: {r}")));
        if !self.layout.uefi() {
            self.problems.push("Nitrux with BIOS boot isn't restored: load knows its UEFI install only (GRUB in EFI/Nitrux)".into());
        }
        if self.opts.new_uuids {
            self.problems.push("Nitrux with --new-uuids isn't restored: its grub.cfg, its initramfs and its kernel line name the filesystems and LUKS containers by UUID, and load makes none of them again".into());
        }
        for (place, key) in [
            ("/", "root_uuid"),
            ("/home", "home_uuid"),
            ("/var/lib", "var_lib_uuid"),
        ] {
            self.problems
                .extend(self.nitrux_uuid_problem(place, d.get_str(key)));
        }
        if d.get_bool("grub_efi") != Some(true) {
            self.problems.push(format!("Nitrux: the dump found no GRUB at /boot/efi/{GRUB_EFI}, which Nitrux's UEFI entry starts and load doesn't install (no grub-install): dump a system whose ESP has it"));
        }
        let sources = self.layout.arr(&["storage", "backup_sources"]);
        for place in TREE {
            if !sources.iter().any(|b| b.get_str("path") == Some(place)) {
                self.problems.push(format!("Nitrux: {place} isn't among the backup's sources, and nothing load does could make what is on it"));
            }
        }
    }

    /// The problem, unless the filesystem that fstab mounts at PLACE has the
    /// UUID WANT, `boot.nitrux`'s, which grub.cfg and the kernel line name.
    /// The first line of fstab for PLACE counts.
    fn nitrux_uuid_problem(&self, place: &str, want: Option<&str>) -> Option<String> {
        // autorewritten
        let mut fstab = self.layout.arr(&["storage", "fstab"]).iter();
        let line = fstab.find(|e| e.get_str("file") == Some(place));
        let dev = line.and_then(|e| e.get_str("resolves_to"));
        let have = dev.and_then(|dev| self.layout.content(dev)?.get_str("uuid"));
        if want.is_some() && have == want {
            return None;
        }
        let found = match (line, dev, have) {
            (None, ..) => "missing".to_string(),
            (_, None, _) => "on no device of the dump".to_string(),
            (_, Some(dev), None) => format!("on {dev}, which has no UUID"),
            (_, Some(dev), Some(uuid)) => format!("on {dev} ({uuid})"),
        };
        Some(format!(
            "Nitrux: the dump has {} as the UUID of {place}, and fstab's {place} is {found}: which filesystem it is can't be told",
            want.unwrap_or("nothing")
        ))
    }
}

impl Builder<'_> {
    /// The boot stage on Nitrux (docs/design/nitrux.md, "bko-holt support
    /// (N3)").  D is `boot.nitrux`, as `of` gives it.
    pub(crate) fn nitrux_boot(&mut self, d: &Value) -> Vec<Cmd> {
        // autorewritten
        self.nitrux_problems(d);
        let t = &self.opts.target;
        let mut out = vec![Cmd::note(format!(
            "refuses to start unless {t}/etc/fstab is the restored system's (its / matches the layout's)"
        ))];
        // /crypto_keyfile.bin's keyslots (or none, with kept headers): from
        // the rescue system, on the restored file; nothing runs in the tree.
        out.extend(self.restored_key_files(t));
        out.push(self.atimes_cmd(t, "if-missing"));
        self.notes.push(KEPT.into());
        out.push(Cmd::note(KEPT));
        if d.get_str("mode") == Some("overlayroot") {
            self.notes.push(crate::nitrux::ROOT_NOTE.into());
        }
        out.push(
            Cmd::new(&["sh", "-c", &check_script(t, d)])
                .why("the kernel and initramfs of each GRUB entry are on the restored /, grub.cfg starts the root by the UUIDs the restore kept, GRUB is on the ESP")
                .warns(),
        );
        if self.layout.uefi() && !self.opts.no_nvram {
            out.extend(self.efi_entries());
        }
        out.push(
            log_copy(t, &format!("{t}/var/log/bko-holt"))
                .why("this restore's log, on the restored system"),
        );
        out.extend(self.boot_tail(t));
        out
    }
}
