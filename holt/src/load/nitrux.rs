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
//! the restored /crypto_keyfile.bin its keyslots, as every Linux boot stage
//! does (`restored_key_files`, no chroot), checks that what each GRUB entry
//! needs came back (`check_script`), makes the UEFI entry
//! (\EFI\Nitrux\grubx64.efi, the source's), writes its log and ends as
//! every Linux boot stage does.

use super::commands::{Builder, Cmd, log_copy};
use crate::json::Value;
use crate::nitrux::{GRUB_EFI, OS_ID, TREE};

/// For the plan's notes: what the boot stage leaves as it is.
pub const KEPT: &str = "Nitrux: /boot (the kernel, its initramfs and grub.cfg) and GRUB on the ESP are restored verbatim; no update-initramfs, no update-grub, no grub-install, no chroot";

/// The layout's `boot.nitrux`, when the source is Nitrux: Null where the
/// dump has none, which `nitrux_problems` refuses.
pub fn of(layout: &Value) -> Option<&Value> {
    static MISSING: Value = Value::Null;
    match layout.at(&["boot", "nitrux"]) {
        Some(v) if v.as_object().is_some() => Some(v),
        _ => (layout.str_at(&["os", "id"]) == Some(OS_ID)).then_some(&MISSING),
    }
}

/// The check of a restored Nitrux at T, as a shell script; D is the dump's
/// `boot.nitrux`.
///
/// The filesystems mounted at /, /home and /var/lib have the UUIDs fstab
/// and the kernel line name and the labels NUTS and the rescue entry find
/// them by; nothing mounted at one is a failure.  grub.cfg is there, and
/// has an entry as 10_linux writes it: in the entry, `cryptomount -u` of
/// the root's container (when it's in one), then a `linux` line with
/// `root=UUID=<root>` whose last `root=` (initramfs-tools takes the last)
/// is that or `/dev/mapper/luks-<container>`, with `cryptdevice=UUID=` of
/// the container when it's the mapper.  The `cryptomount` before every
/// entry (the font's) and the Intel Xe entry, which opens nothing, don't
/// count.
///
/// The entries that start this system (a `linux` line naming the root by
/// its UUID, its label or its container's mapper name, or under a `search`
/// for the root's UUID or label) are Nitrux's own: their last `root=` is
/// one of those, and each kernel and initramfs they load is a non-empty
/// file on the restored `/` (a path under `($root)` is one on it; another
/// device's, or one with a variable in it, can't be checked: a warning).
/// Another system's entries (os-prober's, a 40_custom one) are only
/// warned of: a missing file, a `search` for another filesystem.  GRUB is
/// on the ESP.  The errors come last, ended by a count, so the last lines
/// of a failure (all the terminal shows of it) name what failed.
pub fn check_script(t: &str, d: &Value) -> String {
    use super::shell_quote;
    let get = |k: &str| shell_quote(d.get(k).and_then(Value::as_str).unwrap_or_default());
    format!(
        r#"set -f; t=$(readlink -f {t}) || exit 1; root={root}; luks={luks}; esp={esp}; label={label}; errs=; nbad=0
err() {{ errs="${{errs}}Nitrux: $*
"; nbad=$((nbad + 1)); }}
warn() {{ echo "Nitrux: warning: $*" >&2; }}
mnt() {{
  [ -n "$2" ] || return 0
  u=$(findmnt -n -o UUID -M "$t${{1%/}}" 2>/dev/null) || u=
  if [ -z "$u" ]; then err "nothing is mounted at $1 in the restored tree (it should be the filesystem $2)"; return; fi
  [ "$u" = "$2" ] || err "the filesystem at $1 is $u, not $2, which fstab and the kernel line name"
  [ -z "$3" ] || {{ l=$(findmnt -n -o LABEL -M "$t${{1%/}}" 2>/dev/null) || l=; [ "$l" = "$3" ] || err "the filesystem at $1 is labelled '$l', not '$3', which NUTS and the rescue entry find it by"; }}
}}
mnt / "$root" "$label"
mnt /home {home} {home_label}
mnt /var/lib {varlib} {varlib_label}
cfg="$t/boot/grub/grub.cfg"; n=0; main=0; out=
if [ -f "$cfg" ]; then
  out=$(awk -v root="$root" -v luks="$luks" -v label="$label" '
    function flat(u) {{ gsub("-", "", u); return tolower(u) }}
    function reset() {{ inent = 0; name = ""; crypt = 0; srch = 0 }}
    BEGIN {{ reset(); fl = flat(luks); mapper = "/dev/mapper/luks-" luks }}
    $1 == "menuentry" || $1 == "submenu" {{ reset(); inent = ($1 == "menuentry"); name = $0; if (match($0, /'"'"'[^'"'"']*'"'"'/)) name = substr($0, RSTART + 1, RLENGTH - 2); next }}
    $1 == "}}" {{ reset(); next }}
    inent && $1 == "cryptomount" {{ for (i = 2; i <= NF; i++) if ($i != "-u" && flat($i) == fl && fl != "") crypt = 1 }}
    inent && $1 == "search" {{ f = ""; for (i = 2; i <= NF; i++) {{ if ($i == "--fs-uuid" || $i == "-u") f = "u"; else if ($i == "--label" || $i == "-l") f = "l"; else if ($i !~ /^-/) {{ if ((f == "u" && $i == root) || (f == "l" && $i == label)) srch = 1; break }} }} }}
    $1 == "search" {{ f = 0; for (i = 2; i <= NF; i++) {{ if ($i == "--fs-uuid" || $i == "-u") f = 1; else if (f && $i !~ /^-/) {{ print "search", $i; break }} }} }}
    function path(p) {{ gsub(/^["'"'"']|["'"'"']$/, "", p); sub(/^\(\$root\)/, "", p); return p }}
    inent && $1 ~ /^linux(16|efi)?$/ {{
      byuuid = 0; last = ""; cd = 0; ours = srch
      for (i = 3; i <= NF; i++) {{
        if ($i ~ /^root=/) {{ last = substr($i, 6); if (last == "UUID=" root || (label != "" && last == "LABEL=" label) || (luks != "" && last == mapper)) ours = 1; if (last == "UUID=" root) byuuid = 1 }}
        if (luks != "" && index($i, "cryptdevice=UUID=" luks ":") == 1) cd = 1
      }}
      cur = ours
      if (ours && !(last == "UUID=" root || (label != "" && last == "LABEL=" label) || (luks != "" && last == mapper))) print "lastroot", (last == "" ? "(none)" : last), name
      if (byuuid && (luks == "" || (crypt && (last == "UUID=" root || (last == mapper && cd))))) print "main", name
      print "file", (ours ? "ours" : "other"), "linux", path($2)
      next
    }}
    inent && $1 ~ /^initrd(16|efi)?$/ {{ for (i = 2; i <= NF; i++) print "file", (cur ? "ours" : "other"), "initrd", path($i) }}
  ' "$cfg" | sort -u)
else err "/boot/grub/grub.cfg isn't there"; fi
while read -r w a b c; do
  case $w in
    main) main=$((main + 1)) ;;
    lastroot) err "grub.cfg: the entry '$b${{c:+ $c}}' starts this system, but its last root= (the one initramfs-tools takes) is '$a'" ;;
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
[ -s "$t/boot/efi/{GRUB_EFI}" ] || err "/boot/efi/{GRUB_EFI} (GRUB, which the UEFI entry starts) isn't on the restored ESP"
[ -z "$errs" ] || {{ printf %s "$errs" >&2; echo "Nitrux: $nbad of the things its start needs aren't in the restored tree" >&2; exit 1; }}
echo "Nitrux: $n kernels with their initramfs, grub.cfg and GRUB in place"
"#,
        t = shell_quote(t),
        root = get("root_uuid"),
        luks = get("root_luks_uuid"),
        home = get("home_uuid"),
        varlib = get("var_lib_uuid"),
        esp = get("esp_uuid"),
        label = get("root_label"),
        home_label = get("home_label"),
        varlib_label = get("var_lib_label"),
    )
}

impl Builder<'_> {
    /// What isn't restored on Nitrux (plan problems).  D is `boot.nitrux`.
    fn nitrux_problems(&mut self, d: &Value) {
        if d.as_object().is_none() {
            self.problems.push("Nitrux: the dump has nothing of its layout (boot.nitrux), so load can't restore it: dump again with this bko-holt".into());
            return;
        }
        for r in d
            .get("refusals")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            self.problems
                .push(format!("the dump refused this system: {r}"));
        }
        if !self.layout.uefi() {
            self.problems.push("Nitrux with BIOS boot isn't restored: load knows its UEFI install only (GRUB in EFI/Nitrux)".into());
        }
        if self.opts.new_uuids {
            self.problems.push("Nitrux with --new-uuids isn't restored: its grub.cfg, its initramfs and its kernel line name the filesystems and LUKS containers by UUID, and load makes none of them again".into());
        }
        // The filesystems at fstab's mount points are the ones grub.cfg and
        // the kernel line name.
        let layout = self.layout;
        for (file, key) in [("/", "root_uuid"), ("/home", "home_uuid"), ("/var/lib", "var_lib_uuid")] {
            let want = d.get(key).and_then(Value::as_str);
            let entry = layout
                .arr(&["storage", "fstab"])
                .iter()
                .find(|e| e.str_at(&["file"]) == Some(file));
            let dev = entry.and_then(|e| e.str_at(&["resolves_to"]));
            let have = dev
                .and_then(|x| layout.content(x))
                .and_then(|c| c.str_at(&["uuid"]));
            if want.is_none() || have != want {
                self.problems.push(format!(
                    "Nitrux: the dump has {} as the UUID of {file}, and fstab's {file} is {}: which filesystem it is can't be told",
                    want.unwrap_or("nothing"),
                    match (entry, dev, have) {
                        (None, ..) => "missing".to_string(),
                        (_, None, _) => "on no device of the dump".to_string(),
                        (_, Some(x), None) => format!("on {x}, which has no UUID"),
                        (_, Some(x), Some(u)) => format!("on {x} ({u})"),
                    }
                ));
            }
        }
        if d.get("grub_efi").and_then(Value::as_bool) != Some(true) {
            self.problems.push(format!("Nitrux: the dump found no GRUB at /boot/efi/{GRUB_EFI}, which Nitrux's UEFI entry starts and load doesn't install (no grub-install): dump a system whose ESP has it"));
        }
        for f in TREE {
            if !layout
                .arr(&["storage", "backup_sources"])
                .iter()
                .any(|b| b.str_at(&["path"]) == Some(f))
            {
                self.problems.push(format!("Nitrux: {f} isn't among the backup's sources, and nothing load does could make what is on it"));
            }
        }
    }

    /// The boot stage on Nitrux (docs/design/nitrux.md, "bko-holt support
    /// (N3)").
    pub(crate) fn nitrux_boot(&mut self, d: &Value) -> Vec<Cmd> {
        self.nitrux_problems(d);
        let t = self.opts.target.clone();
        let mut out = vec![Cmd::note(format!(
            "refuses to start unless {t}/etc/fstab is the restored system's (its / matches the layout's)"
        ))];
        // /crypto_keyfile.bin's keyslots (or none, with kept headers): from
        // the rescue system, on the restored file; nothing runs in the tree.
        out.extend(self.restored_key_files(&t));
        out.push(Cmd::new(&["sh", "-c", &self.atimes(&t, "if-missing")]).why("the restored atimes (the restore stage lists them), to put back after this stage's reads"));
        self.notes.push(KEPT.into());
        out.push(Cmd::note(KEPT));
        if d.get("mode").and_then(Value::as_str) == Some("overlayroot") {
            self.notes.push(crate::nitrux::ROOT_NOTE.into());
        }
        out.push(
            Cmd::new(&["sh", "-c", &check_script(&t, d)])
                .why("the kernel and initramfs of each GRUB entry are on the restored /, grub.cfg starts the root by the UUIDs the restore kept, GRUB is on the ESP")
                .warns(),
        );
        if self.layout.uefi() && !self.opts.no_nvram {
            out.extend(self.efi_entries());
        }
        out.push(
            log_copy(&t, &format!("{t}/var/log/bko-holt"))
                .why("this restore's log, on the restored system"),
        );
        out.extend(self.boot_tail(&t));
        out
    }
}
