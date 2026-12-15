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
/// `boot.nitrux`.  The filesystems at /, /home and /var/lib have the UUIDs
/// fstab and the kernel line name; grub.cfg is there, has an entry that
/// starts NX_ROOT by its UUID, opens NX_ROOT's container by its UUID when
/// it's in one, and every kernel and initramfs its entries load is on the
/// restored /; GRUB is on the ESP.  A `search --fs-uuid` for a filesystem
/// that isn't / nor the ESP is a warning (an entry another system added).
/// The errors come last, ended by a count, so the last lines of a failure
/// (all the terminal shows of it) name what failed.
pub fn check_script(t: &str, d: &Value) -> String {
    use super::shell_quote;
    let get = |k: &str| shell_quote(d.get(k).and_then(Value::as_str).unwrap_or_default());
    format!(
        r#"set -f; t=$(readlink -f {t}) || exit 1; root={root}; luks={luks}; home={home}; varlib={varlib}; esp={esp}; errs=; nbad=0
err() {{ errs="${{errs}}Nitrux: $*
"; nbad=$((nbad + 1)); }}
warn() {{ echo "Nitrux: warning: $*" >&2; }}
uuid() {{ findmnt -n -o UUID -M "$1" 2>/dev/null || :; }}
for m in "/ $root" "/home $home" "/var/lib $varlib"; do
  p=${{m% *}}; w=${{m#* }}; [ -n "$w" ] || continue
  u=$(uuid "$t${{p%/}}"); [ -z "$u" ] || [ "$u" = "$w" ] || err "the filesystem at $p is $u, not $w, which fstab and the kernel line name"
done
cfg="$t/boot/grub/grub.cfg"; n=0; ours=0; files=
if [ -f "$cfg" ]; then
  files=$(awk '$1 ~ /^(linux|initrd)(16|efi)?$/ {{ k = ($1 ~ /^linux/) ? "linux" : "initrd"; print k, $2; if (k == "initrd") for (i = 3; i <= NF; i++) print k, $i }}' "$cfg" | sort -u)
  grep -Eq "^[[:space:]]*linux(16|efi)?[[:space:]].*[[:space:]]root=UUID=$root([[:space:]]|\$)" "$cfg" || err "grub.cfg has no entry that starts the root filesystem by its UUID ($root)"
  if [ -n "$luks" ]; then
    flat=$(printf %s "$luks" | tr -d - | tr A-F a-f)
    awk '$1 == "cryptomount" && $2 == "-u" {{ u = $3; gsub("-", "", u); print tolower(u) }}' "$cfg" | grep -qx "$flat" || err "grub.cfg opens no LUKS container by the UUID of the root's container ($luks)"
  fi
  for u in $(awk '$1 == "search" {{ f = 0; for (i = 2; i <= NF; i++) {{ if ($i == "--fs-uuid") f = 1; else if (f && $i !~ /^-/) {{ print $i; break }} }} }}' "$cfg" | sort -u); do
    [ "$u" = "$root" ] || [ "$u" = "$esp" ] || warn "grub.cfg searches for the filesystem $u, which is neither the root ($root) nor the ESP ($esp)"
  done
else err "/boot/grub/grub.cfg isn't there"; fi
while read -r k p; do
  case $p in '') continue ;; /*) ;; *) err "grub.cfg: $k $p isn't a path on /"; continue ;; esac
  [ "$k" = linux ] && n=$((n + 1))
  [ -s "$t$p" ] || err "grub.cfg: $k $p isn't on the restored /"
done <<END
$files
END
[ "$n" -gt 0 ] || err "grub.cfg starts no kernel"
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
