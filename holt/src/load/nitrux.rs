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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::commands::Built;
    use crate::load::shell_quote;
    use crate::load::{Parsed, Stage, commands, layout::Layout, parse_args, target::Mapping};
    use crate::testutil::Tree;

    /// JSON written with ' for ".
    fn json(text: &str) -> Value {
        crate::json::parse(&text.replace('\'', "\"")).unwrap()
    }

    /// V changed by EDITS ("PATH JSON; PATH JSON"), a path's steps with
    /// slashes between; one without JSON is taken away.
    fn edited(mut v: Value, edits: &str) -> Value {
        // autorewritten
        for edit in edits.split("; ").filter(|e| !e.is_empty()) {
            let (path, new) = edit.split_once(' ').unwrap_or((edit, ""));
            let steps: Vec<&str> = path.split('/').collect();
            let (key, parent) = steps.split_last().unwrap();
            match v.at_mut(parent) {
                Some(Value::Obj(keys)) if new.is_empty() => keys.retain(|(k, _)| k != key),
                Some(object @ Value::Obj(_)) => object.put(key, json(new)),
                _ => panic!("{edit}: nothing to put it in"),
            }
        }
        v
    }

    /// The dump of a small Nitrux on vda, with nothing to complain of: the
    /// ESP, `/` in a LUKS container that `/crypto_keyfile.bin` opens, /home
    /// and /var/lib.  fstab has a second line for `/`, with another
    /// filesystem, as only the first counts.  The container's UUID is
    /// mixed-case, with two dashes: `cryptomount` may write it in either case
    /// and without them, the mapper's name and cryptdevice= only as it is.
    const DUMP: &str = r"{
        'format': 'bko-holt', 'schema': 1, 'os': {'id': 'nitrux', 'version_id': '7.0.0'},
        'firmware': {'mode': 'uefi'},
        'storage': {
            'disks': [{'name': 'vda', 'size_bytes': 104857600, 'logical_sector_size': 512,
                'table': {'type': 'gpt', 'id': '2a2a0000-0000-4000-8000-00000000d15c'},
                'partitions': [
                    {'name': 'vda1', 'number': 1, 'type': 'c12a7328-f81f-11d2-ba4b-00a0c93ec93b',
                     'uuid': '2a2a0000-0000-4000-8000-000000000001',
                     'start_lba': 2048, 'sectors': 32768,
                     'content': {'type': 'vfat', 'uuid': 'E5-9'}},
                    {'name': 'vda2', 'number': 2, 'type': '0fc63daf-8483-4772-8e79-3d69d8477de4',
                     'start_lba': 34816, 'sectors': 65536,
                     'content': {'type': 'crypto_LUKS', 'version': '2', 'uuid': 'Bb-2-2'}},
                    {'name': 'vda3', 'number': 3, 'type': '0fc63daf-8483-4772-8e79-3d69d8477de4',
                     'start_lba': 100352, 'sectors': 32768,
                     'content': {'type': 'f2fs', 'uuid': 'cc-33'}},
                    {'name': 'vda4', 'number': 4, 'type': '0fc63daf-8483-4772-8e79-3d69d8477de4',
                     'start_lba': 133120, 'sectors': 32768,
                     'content': {'type': 'f2fs', 'uuid': 'dd-44'}}]}],
            'dm_devices': [{'name': 'dm-0', 'slaves': ['vda2'],
                'content': {'type': 'xfs', 'uuid': 'aa-11'},
                'dm': {'dm_name': 'luks-Bb-2-2', 'target': 'crypt', 'luks_uuid': 'Bb-2-2'}}],
            'crypttab': [{'name': 'luks-Bb-2-2', 'device': 'UUID=Bb-2-2',
                'key_file': '/crypto_keyfile.bin', 'options': ['luks'], 'resolves_to': 'vda2'}],
            'fstab': [
                {'file': '/', 'type': 'xfs', 'resolves_to': 'dm-0'},
                {'file': '/home', 'type': 'f2fs', 'resolves_to': 'vda3'},
                {'file': '/var/lib', 'type': 'f2fs', 'resolves_to': 'vda4'},
                {'file': '/', 'type': 'xfs', 'resolves_to': 'vda4'}],
            'backup_sources': [
                {'path': '/'}, {'path': '/boot/efi'}, {'path': '/home'}, {'path': '/var/lib'}]},
        'boot': {
            'efi': {'boot_order': ['0002'], 'entries': [{'number': '0002',
                'description': 'Nitrux', 'active': true, 'file': '\\EFI\\Nitrux\\grubx64.efi',
                'partition': {'device': 'vda1', 'number': 1,
                    'uuid': '2a2a0000-0000-4000-8000-000000000001'}}]},
            'nitrux': {'mode': 'overlayroot', 'grub_efi': true, 'refusals': [],
                'root_uuid': 'aa-11', 'root_label': 'NX_ROOT', 'root_luks_uuid': 'Bb-2-2',
                'home_uuid': 'cc-33', 'home_label': 'NX_HOME',
                'var_lib_uuid': 'dd-44', 'var_lib_label': 'NX_VAR_LIB', 'esp_uuid': 'E5-9'}}}";

    fn dump(edits: &str) -> Value {
        edited(json(DUMP), edits)
    }

    /// The plan of the edited dump onto /x, its disk going to vdb.
    fn plan(edits: &str, options: &[&str]) -> Built {
        // autorewritten
        let args = ["l.json", "--target", "/x"].iter().chain(options);
        let args: Vec<String> = args.map(ToString::to_string).collect();
        let Ok(Parsed::Run(options)) = parse_args(&args) else {
            panic!("{args:?}")
        };
        let mapping = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        let layout = Layout::from_json(dump(edits)).unwrap();
        commands::build(&layout, &options, &mapping)
    }

    #[test]
    fn whose_layout_is_nitrux() {
        // autorewritten
        let null = &Value::Null;
        for (layout, want) in [
            ("{}", None),
            ("{'os': {'id': 'debian'}}", None),
            ("{'os': {'id': 'nitrux2'}}", None),
            ("{'os': {'id': ['nitrux']}}", None),
            ("{'boot': {'nitrux': null}}", None),
            ("{'boot': {'nitrux': [1]}}", None),
            ("{'boot': {'nitrux': 'x'}, 'os': {'id': 'debian'}}", None),
            ("{'os': {'id': 'nitrux'}}", Some(null)),
            ("{'boot': {}, 'os': {'id': 'nitrux'}}", Some(null)),
            (
                "{'boot': {'nitrux': null}, 'os': {'id': 'nitrux'}}",
                Some(null),
            ),
            (
                "{'boot': {'nitrux': [1]}, 'os': {'id': 'nitrux'}}",
                Some(null),
            ),
            ("{'boot': {'nitrux': {}}}", Some(&json("{}"))),
            (
                "{'boot': {'nitrux': {'a': 1}}, 'os': {'id': 'nitrux'}}",
                Some(&json("{'a': 1}")),
            ),
        ] {
            assert_eq!(of(&json(layout)), want, "{layout}");
        }
    }

    /// Nitrux's own problems of the edited dump's plan are WANT.
    #[track_caller]
    fn has_problems(edits: &str, options: &[&str], want: &[&str]) {
        let all = plan(edits, options).problems;
        let is_own = |p: &&String| p.starts_with("Nitrux") || p.starts_with("the dump refused");
        let own: Vec<&String> = all.iter().filter(is_own).collect();
        assert_eq!(own, want, "{edits}");
    }

    const NO_LAYOUT: &str = "Nitrux: the dump has nothing of its layout (boot.nitrux), so load can't restore it: dump again with this bko-holt";
    const BIOS: &str = "Nitrux with BIOS boot isn't restored: load knows its UEFI install only (GRUB in EFI/Nitrux)";
    const NEW_UUIDS: &str = "Nitrux with --new-uuids isn't restored: its grub.cfg, its initramfs and its kernel line name the filesystems and LUKS containers by UUID, and load makes none of them again";
    const NO_GRUB: &str = "Nitrux: the dump found no GRUB at /boot/efi/EFI/Nitrux/grubx64.efi, which Nitrux's UEFI entry starts and load doesn't install (no grub-install): dump a system whose ESP has it";

    /// The problem where `boot.nitrux` HAS one UUID for FILE and fstab's line
    /// for FILE leads elsewhere: what that IS, in the problem's words.
    fn other_uuid(file: &str, has: &str, is: &str) -> String {
        format!(
            "Nitrux: the dump has {has} as the UUID of {file}, and fstab's {file} is {is}: which filesystem it is can't be told"
        )
    }

    fn no_source(file: &str) -> String {
        format!(
            "Nitrux: {file} isn't among the backup's sources, and nothing load does could make what is on it"
        )
    }

    #[test]
    fn dumps_that_are_not_restored() {
        // autorewritten
        has_problems("", &[], &[]);
        // Without boot.nitrux nothing else is said.
        for none in ["boot/nitrux", "boot/nitrux null", "boot/nitrux []"] {
            let edits = format!("{none}; firmware/mode 'bios'; storage/fstab []");
            has_problems(&edits, &["--new-uuids"], &[NO_LAYOUT]);
        }
        has_problems("firmware/mode 'bios'", &[], &[BIOS]);
        has_problems("", &["--new-uuids"], &[NEW_UUIDS]);
        for grub in ["false", "null", "'true'", "1", ""] {
            let edits = format!("boot/nitrux/grub_efi {grub}");
            has_problems(edits.trim_end(), &[], &[NO_GRUB]);
        }
        has_problems("boot/nitrux/refusals 'x'", &[], &[]);
        // All of them, in their order.
        has_problems(
            "boot/nitrux/refusals ['Nitrux: b', 7, 'a']; firmware/mode 'bios'; boot/nitrux/grub_efi false; storage/fstab null; storage/backup_sources null",
            &["--new-uuids"],
            &[
                "the dump refused this system: Nitrux: b",
                "the dump refused this system: a",
                BIOS,
                NEW_UUIDS,
                &other_uuid("/", "aa-11", "missing"),
                &other_uuid("/home", "cc-33", "missing"),
                &other_uuid("/var/lib", "dd-44", "missing"),
                NO_GRUB,
                &no_source("/"),
                &no_source("/boot/efi"),
                &no_source("/home"),
                &no_source("/var/lib"),
            ],
        );
    }

    /// What `boot.nitrux` and fstab say of /home, and what is wrong with it.
    #[test]
    fn fstab_must_mount_the_filesystems_grub_names() {
        // autorewritten
        let home = |has: &str, is: &str| other_uuid("/home", has, is);
        let missing = home("cc-33", "missing");
        let nowhere = home("cc-33", "on no device of the dump");
        let no_uuid = home("cc-33", "on vda3, which has no UUID");
        for (edits, want) in [
            ("storage/fstab/1/file '/home/'", &missing),
            ("storage/fstab/1/file 7", &missing),
            ("storage/fstab/1/resolves_to", &nowhere),
            ("storage/fstab/1/resolves_to null", &nowhere),
            (
                "storage/fstab/1/resolves_to 'sdz1'",
                &home("cc-33", "on sdz1, which has no UUID"),
            ),
            ("storage/disks/0/partitions/2/content/uuid null", &no_uuid),
            ("storage/disks/0/partitions/2/content null", &no_uuid),
            (
                "storage/fstab/1/resolves_to 'vda4'",
                &home("cc-33", "on vda4 (dd-44)"),
            ),
            ("boot/nitrux/home_uuid", &home("nothing", "on vda3 (cc-33)")),
            (
                "boot/nitrux/home_uuid 7",
                &home("nothing", "on vda3 (cc-33)"),
            ),
            (
                "boot/nitrux/home_uuid 'CC-33'",
                &home("CC-33", "on vda3 (cc-33)"),
            ),
            // Nothing on either side is no match.
            (
                "boot/nitrux/home_uuid; storage/disks/0/partitions/2/content/uuid",
                &home("nothing", "on vda3, which has no UUID"),
            ),
            (
                "boot/nitrux/root_uuid 'zz'",
                &other_uuid("/", "zz", "on dm-0 (aa-11)"),
            ),
            (
                "boot/nitrux/var_lib_uuid 'zz'",
                &other_uuid("/var/lib", "zz", "on vda4 (dd-44)"),
            ),
        ] {
            has_problems(edits, &[], &[want]);
        }
    }

    #[test]
    fn each_filesystem_must_be_in_the_backup() {
        for (n, file) in ["/", "/boot/efi", "/home", "/var/lib"].iter().enumerate() {
            for other in ["7", "'/other'", "null", &format!("'{file}/'")] {
                let edits = format!("storage/backup_sources/{n}/path {other}");
                has_problems(&edits, &[], &[&no_source(file)]);
            }
        }
    }

    /// The text of `KEPT`, as the plan has it.
    const KEPT_TEXT: &str = "Nitrux: /boot (the kernel, its initramfs and grub.cfg) and GRUB on the ESP are restored verbatim; no update-initramfs, no update-grub, no grub-install, no chroot";

    /// The boot stage's steps, in a word or two each.
    fn steps(b: &Built) -> Vec<String> {
        // autorewritten
        let short = |c: &Cmd| {
            let last = c.argv.last().map_or("", String::as_str);
            let why = c.why.as_deref().unwrap_or_default();
            match c.argv.first().map(|p| p.rsplit('/').next().unwrap()) {
                None => format!("# {why}"),
                Some("sh") if last.contains("luksAddKey") => "key file".into(),
                Some("sh") if last.contains("luksRemoveKey") => "temporary key".into(),
                Some("sh") if last.contains("Nitrux: ") => "check".into(),
                Some("bash") => format!("bash: {why}"),
                Some("efibootmgr") => "efibootmgr".into(),
                Some(_) if c.argv.iter().any(|a| a == "log-copy") => c.argv[1..].join(" "),
                Some(_) if c.argv.iter().any(|a| a == "efi-dedupe") => "efi-dedupe".into(),
                Some(_) => c.argv.join(" "),
            }
        };
        b.stage(Stage::Boot).iter().map(short).collect()
    }

    #[test]
    fn the_boot_stage() {
        // autorewritten
        let refuses = "# refuses to start unless /x/etc/fstab is the restored system's (its / matches the layout's)";
        let kept = &*format!("# {KEPT_TEXT}");
        let list = "bash: the restored atimes (the restore stage lists them), to put back after this stage's reads";
        let back = "bash: the atimes this stage's reads changed, put back";
        let all = [
            refuses,
            "key file",
            "temporary key",
            "rm -rf /run/bko-holt/keys",
            list,
            kept,
            "check",
            "efi-dedupe",
            "efibootmgr",
            "log-copy /x /x/var/log/bko-holt",
            back,
        ];
        assert_eq!(steps(&plan("", &[])), all);
        let no_entry = [&all[..7], &all[9..]].concat();
        assert_eq!(steps(&plan("", &["--no-nvram"])), no_entry);
        assert_eq!(steps(&plan("firmware/mode 'bios'", &[])), no_entry);
        // A refused dump's plan is whole all the same.
        assert_eq!(steps(&plan("boot/nitrux", &[])), all);
    }

    #[test]
    fn the_check_and_the_log_in_the_boot_stage() {
        // autorewritten
        for (edits, d) in [("", of(&dump("")).unwrap()), ("boot/nitrux", &Value::Null)] {
            let b = plan(edits, &[]);
            let boot = b.stage(Stage::Boot).iter();
            let with = |word: &str| {
                let mut found = boot
                    .clone()
                    .filter(|c| c.argv.iter().any(|a| a.contains(word)));
                (found.next().unwrap(), found.count())
            };
            let (check, more) = with("grub.cfg has no entry");
            assert_eq!(more, 0);
            assert_eq!(check.argv, ["sh", "-c", &check_script("/x", d)], "{edits}");
            assert_eq!(
                check.why.as_deref(),
                Some(
                    "the kernel and initramfs of each GRUB entry are on the restored /, grub.cfg starts the root by the UUIDs the restore kept, GRUB is on the ESP"
                )
            );
            // Its warnings are for the terminal.
            assert!(check.warns);
            let (log, _) = with("log-copy");
            let why = Some("this restore's log, on the restored system");
            assert_eq!(log.why.as_deref(), why);
        }
    }

    #[test]
    fn the_notes() {
        // autorewritten
        assert_eq!(KEPT, KEPT_TEXT);
        let (kept, root) = (KEPT_TEXT, crate::nitrux::ROOT_NOTE);
        for (edits, want) in [
            ("", &[kept, root][..]),
            ("boot/nitrux/mode 'plain'", &[kept]),
            ("boot/nitrux/mode ['overlayroot']", &[kept]),
            ("boot/nitrux/mode", &[kept]),
            ("boot/nitrux", &[kept]),
        ] {
            let mut notes = plan(edits, &[]).notes;
            notes.retain(|n| n.starts_with("Nitrux"));
            assert_eq!(notes, want, "{edits}");
        }
    }

    // --- the check, run by sh -------------------------------------------------

    /// An entry as `10_linux` writes it, with what Nitrux's kernel line adds.
    const MAIN: &str = "menuentry 'Nitrux GNU/Linux' --class nitrux {
\tcryptomount -u Bb-2-2
\tsearch --no-floppy --fs-uuid --set=root --hint='cryptouuid/bb22'  aa-11
\techo\t'Loading Linux ...'
\tlinux\t/boot/vmlinuz root=UUID=aa-11   quiet cryptdevice=UUID=Bb-2-2:luks-Bb-2-2 root=/dev/mapper/luks-Bb-2-2 splash
\tinitrd\t/boot/initrd.img
}
";

    /// A restored tree, what is mounted in it, and what the dump says of it.
    struct Restored {
        tree: Tree,
        /// (the place under the tree, UUID, label)
        mounted: Vec<(&'static str, &'static str, &'static str)>,
        d: Value,
    }

    /// The check's exit status, standard output and standard error.
    type Said = (Option<i32>, String, String);

    impl Restored {
        /// A whole one, whose grub.cfg is CFG.
        fn new(cfg: &str) -> Self {
            // autorewritten
            let tree = Tree::new("nitrux-check");
            tree.file("/boot/vmlinuz", "k")
                .file("/boot/initrd.img", "i")
                .file("/boot/grub/grub.cfg", cfg)
                .file("/boot/efi/EFI/Nitrux/grubx64.efi", "g");
            let mounted = vec![
                ("", "aa-11", "NX_ROOT"),
                ("/home", "cc-33", "NX_HOME"),
                ("/var/lib", "dd-44", "NX_VAR_LIB"),
            ];
            let d = of(&dump("")).unwrap().clone();
            Self { tree, mounted, d }
        }

        /// The same, of a dump whose `boot.nitrux` has these EDITS.
        fn dumped(mut self, edits: &str) -> Self {
            self.d = edited(self.d, edits);
            self
        }

        fn check(&self) -> Said {
            let root = std::fs::canonicalize(self.tree.root()).unwrap();
            self.check_at(root.to_str().unwrap())
        }

        /// Runs the check of T, with a shell function in findmnt's place that
        /// knows what is mounted, takes no other options than
        /// `-n -o UUID|LABEL -M PLACE`, and has a word on stderr each time,
        /// which isn't for the user.
        fn check_at(&self, t: &str) -> Said {
            // autorewritten
            let root = std::fs::canonicalize(self.tree.root()).unwrap();
            let mut script =
                vec!["findmnt() {\necho 'findmnt: noise' >&2\ncase \"$*\" in\n".to_string()];
            for (at, uuid, label) in &self.mounted {
                for (field, value) in [("UUID", uuid), ("LABEL", label)] {
                    let asked = format!("-n -o {field} -M {}{at}", root.display());
                    script.push(format!(
                        "{}) printf '%s\\n' {} ;;\n",
                        shell_quote(&asked),
                        shell_quote(value)
                    ));
                }
            }
            script.push("*) return 1 ;;\nesac\n}\n".into());
            script.push(check_script(t, &self.d));
            let out = std::process::Command::new("sh")
                .args(["-c", &script.concat()])
                .output()
                .unwrap();
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            (out.status.code(), text(&out.stdout), text(&out.stderr))
        }

        /// The check ends so; else its grub.cfg is shown.
        #[track_caller]
        fn ends(&self, status: i32, stdout: &str, stderr: &str) {
            let cfg = std::fs::read(self.tree.p("/boot/grub/grub.cfg")).unwrap_or_default();
            let want = (Some(status), stdout.to_string(), stderr.to_string());
            let cfg = String::from_utf8_lossy(&cfg);
            assert_eq!(self.check(), want, "with the grub.cfg\n{cfg}");
        }

        /// The check passes, with KERNELS counted and these WARNINGS.
        #[track_caller]
        fn passes(&self, kernels: u32, warnings: &[&str]) {
            let said = warnings.iter();
            let said: Vec<String> = said.map(|w| format!("Nitrux: warning: {w}\n")).collect();
            let done = format!(
                "Nitrux: {kernels} kernels with their initramfs, grub.cfg and GRUB in place\n"
            );
            self.ends(0, &done, &said.concat());
        }

        /// The check fails: these WARNINGS, then these ERRORS and their count.
        #[track_caller]
        fn fails(&self, warnings: &[&str], errors: &[&str]) {
            // autorewritten
            let warnings = warnings.iter().map(|w| format!("Nitrux: warning: {w}\n"));
            let count = format!(
                "{} of the things its start needs aren't in the restored tree",
                errors.len()
            );
            let errors = [errors, &[count.as_str()]].concat();
            let errors = errors.iter().map(|e| format!("Nitrux: {e}\n"));
            let said: Vec<String> = warnings.chain(errors).collect();
            self.ends(1, "", &said.concat());
        }
    }

    const NO_MAIN: &str = "grub.cfg has no entry as 10_linux writes it: one that opens the root's container (Bb-2-2) with cryptomount and starts the root by its UUID (aa-11), with root=UUID=aa-11 or root=/dev/mapper/luks-Bb-2-2 (and cryptdevice=UUID=Bb-2-2:...) last";
    const NO_PLAIN_MAIN: &str =
        "grub.cfg has no entry as 10_linux writes it: one that starts the root by its UUID (aa-11)";
    const NO_OWN: &str = "grub.cfg has no entry that starts this system";
    /// The warning of another system's entry with the kernel /none.
    const OTHERS_NONE: &str = "grub.cfg: another system's linux /none isn't on the restored / (an entry os-prober or 40_custom added)";

    /// The error of this system's entry TITLE, whose last root= is ROOT.
    fn last_root(title: &str, root: &str) -> String {
        format!(
            "grub.cfg: the entry '{title}' starts this system, but its last root= (the one initramfs-tools takes) is '{root}'"
        )
    }

    /// The warning of a `search` for the filesystem FS.
    fn searches(fs: &str) -> String {
        format!(
            "grub.cfg searches for the filesystem {fs}, which is neither the root (aa-11) nor the ESP (E5-9): another system's entry"
        )
    }

    /// An entry of these LINES.
    fn menuentry(lines: &str) -> String {
        format!("menuentry 'More' --class os {{\n{lines}\n}}\n")
    }

    /// MAIN with OLD, which it has, replaced by NEW.
    #[track_caller]
    fn main_with(old: &str, new: &str) -> String {
        assert!(MAIN.contains(old), "{old}");
        MAIN.replace(old, new)
    }

    #[test]
    fn a_whole_tree_passes() {
        // autorewritten
        Restored::new(MAIN).passes(1, &[]);
        // Each kernel counts once, whichever entries load it; another
        // system's doesn't.
        let second = menuentry("linux /boot/vmlinuz-2 root=UUID=aa-11\ninitrd /boot/initrd.img");
        let other = menuentry("linux /boot/vmlinuz-3 root=UUID=zz");
        let r = Restored::new(&format!("{MAIN}{second}{MAIN}{second}{other}"));
        r.tree
            .file("/boot/vmlinuz-2", "k")
            .file("/boot/vmlinuz-3", "k");
        r.passes(2, &[]);
    }

    #[test]
    fn a_target_behind_a_link() {
        // autorewritten
        let r = Restored::new(MAIN);
        let links = Tree::new("nitrux-links");
        let root = std::fs::canonicalize(r.tree.root()).unwrap();
        links.symlink("/it's $a link", root.to_str().unwrap());
        let link = links.p("/it's $a link");
        assert_eq!(r.check_at(link.to_str().unwrap()), r.check());
        assert_eq!(r.check().0, Some(0));
        // One that isn't there: no word, but no pass.
        let gone = links.p("/none/none");
        let nothing = (Some(1), String::new(), String::new());
        assert_eq!(r.check_at(gone.to_str().unwrap()), nothing);
    }

    #[test]
    fn what_is_mounted_is_the_sources() {
        // autorewritten
        let none = |at: &str, uuid: &str| {
            format!(
                "nothing is mounted at {at} in the restored tree (it should be the filesystem {uuid})"
            )
        };
        let mut r = Restored::new(MAIN);
        r.mounted.clear();
        let (root, home, var) = (
            none("/", "aa-11"),
            none("/home", "cc-33"),
            none("/var/lib", "dd-44"),
        );
        r.fails(&[], &[&root, &home, &var]);
        // Nothing to compare with: no check of it.
        let mut r = r.dumped("home_uuid; var_lib_uuid null");
        r.fails(&[], &[&root]);
        r.mounted.push(("", "aa-11", "NX_ROOT"));
        r.passes(1, &[]);

        let mut r = Restored::new(MAIN);
        r.mounted = vec![
            ("", "aa-1", "ROOT"),
            ("/home", "dd-44", "NX_VAR_LIB"),
            ("/var/lib", "dd-44", ""),
        ];
        let id = |at: &str, is: &str, not: &str| {
            format!(
                "the filesystem at {at} is {is}, not {not}, which fstab and the kernel line name"
            )
        };
        let label = |at: &str, is: &str, not: &str| {
            format!(
                "the filesystem at {at} is labelled '{is}', not '{not}', which NUTS and the rescue entry find it by"
            )
        };
        let ids = [id("/", "aa-1", "aa-11"), id("/home", "dd-44", "cc-33")];
        let labels = [
            label("/", "ROOT", "NX_ROOT"),
            label("/home", "NX_VAR_LIB", "NX_HOME"),
            label("/var/lib", "", "NX_VAR_LIB"),
        ];
        r.fails(&[], &[&ids[0], &labels[0], &ids[1], &labels[1], &labels[2]]);
        // Labels the source hadn't aren't asked for.
        let r = r.dumped("root_label ''; home_label null; var_lib_label");
        r.fails(&[], &[&ids[0], &ids[1]]);
        // A label without a UUID is no filesystem.
        let mut r = Restored::new(MAIN);
        r.mounted[1].1 = "";
        r.fails(&[], &[&home]);
    }

    /// A dump with nothing in `boot.nitrux`, which `nitrux_problems` refuses:
    /// the check still ends in words, and no empty name fits anything.
    #[test]
    fn an_empty_dump() {
        let mut r = Restored::new(MAIN);
        r.d = json("{}");
        let search = searches("aa-11")
            .replace("(aa-11)", "()")
            .replace("(E5-9)", "()");
        let no_main = NO_PLAIN_MAIN.replace("(aa-11)", "()");
        r.fails(&[&search], &[NO_OWN, &no_main]);
    }

    /// The dump's text is text to the shell, whatever is in it.
    #[test]
    fn values_are_quoted() {
        // autorewritten
        let mut r = Restored::new(MAIN);
        r.mounted[1].2 = "$HOME * ;";
        r.mounted[2].1 = "$(exit 1)";
        let mut r = r.dumped("home_label '$HOME * ;'; var_lib_uuid '$(exit 1)'");
        r.passes(1, &[]);
        let odd = "it's $(x) `y` *";
        r.d.put("home_label", odd);
        let error = format!(
            "the filesystem at /home is labelled '$HOME * ;', not '{odd}', which NUTS and the rescue entry find it by"
        );
        r.fails(&[], &[&error]);
    }

    #[test]
    fn grub_and_its_configuration_are_there() {
        // autorewritten
        let no_grub = "/boot/efi/EFI/Nitrux/grubx64.efi (GRUB, which the UEFI entry starts) isn't on the restored ESP";
        let r = Restored::new(MAIN);
        r.tree.file("/boot/efi/EFI/Nitrux/grubx64.efi", "");
        r.fails(&[], &[no_grub]);
        std::fs::remove_file(r.tree.p("/boot/efi/EFI/Nitrux/grubx64.efi")).unwrap();
        r.fails(&[], &[no_grub]);
        // No word of entries where there is no file of them.
        std::fs::remove_file(r.tree.p("/boot/grub/grub.cfg")).unwrap();
        r.fails(&[], &["/boot/grub/grub.cfg isn't there", no_grub]);
        r.tree.dir("/boot/grub/grub.cfg");
        r.fails(&[], &["/boot/grub/grub.cfg isn't there", no_grub]);
        Restored::new("").fails(&[], &[NO_OWN, NO_MAIN]);
        let plain = Restored::new("").dumped("root_luks_uuid");
        plain.fails(&[], &[NO_OWN, NO_PLAIN_MAIN]);
    }

    /// The entry `10_linux` writes, in every form that is one.
    #[test]
    fn a_main_entry_starts_the_root() {
        // autorewritten
        let crypt = "cryptomount -u Bb-2-2";
        let mapper = "root=/dev/mapper/luks-Bb-2-2 ";
        for cfg in [
            main_with(crypt, "cryptomount -u bB22"),
            main_with(crypt, "cryptomount Bb-2-2"),
            main_with(crypt, "cryptomount -u 0000\ncryptomount -u Bb-2-2"),
            // The UUID last: cryptdevice= isn't asked for.
            main_with(mapper, ""),
            main_with("splash", "nfsroot=/x"),
            main_with(mapper, "root=/dev/mapper/luks-Bb-2-2 root=UUID=aa-11 ")
                .replace("cryptdevice=UUID=Bb-2-2", "cryptdevice=UUID=0"),
            MAIN.replace("linux\t", "linux16\t")
                .replace("initrd\t", "initrd16\t"),
            MAIN.replace("linux\t", "linuxefi\t")
                .replace("initrd\t", "initrdefi\t"),
            format!("submenu 'More' {{\n{MAIN}}}\n"),
        ] {
            Restored::new(&cfg).passes(1, &[]);
        }
        // A root in no container needs no cryptomount, and its last root=
        // is no mapper's.
        let plain = main_with(crypt, "").replace(mapper, "");
        Restored::new(&plain)
            .dumped("root_luks_uuid")
            .passes(1, &[]);
    }

    #[test]
    fn other_entries_are_no_main_one() {
        // autorewritten
        let crypt = "\tcryptomount -u Bb-2-2\n";
        let no_crypt = main_with(crypt, "");
        for cfg in [
            no_crypt.clone(),
            main_with(crypt, "cryptomount -u 0000\n"),
            main_with(crypt, "echo Bb-2-2\n"),
            // The cryptomount is outside the entry, in another one, or after
            // the linux line.
            format!("{crypt}{no_crypt}"),
            format!("menuentry 'A' {{\n{crypt}}}\n{no_crypt}"),
            format!("menuentry 'A' {{\n{crypt}{no_crypt}"),
            format!("submenu 'A' {{\n{crypt}{no_crypt}}}\n"),
            no_crypt.replace("\tinitrd\t", &format!("{crypt}\tinitrd\t")),
            // The kernel line hasn't the root's UUID, or the mapper is last
            // without cryptdevice= of its container.
            main_with("root=UUID=aa-11 ", ""),
            main_with("root=UUID=aa-11 ", "root=LABEL=NX_ROOT "),
            main_with("cryptdevice=UUID=Bb-2-2:", "cryptdevice=UUID=Bb-2:"),
            main_with("cryptdevice=UUID=Bb-2-2:", "xcryptdevice=UUID=Bb-2-2:"),
            main_with(
                "cryptdevice=UUID=Bb-2-2:luks-Bb-2-2",
                "cryptdevice=UUID=Bb-2-2",
            ),
            main_with("splash", "root=LABEL=NX_ROOT"),
            // What an entry lacks isn't taken from the one before it.
            menuentry("linux /boot/vmlinuz root=UUID=aa-11") + &main_with("root=UUID=aa-11 ", ""),
            menuentry("linux /boot/vmlinuz root=UUID=aa-11 cryptdevice=UUID=Bb-2-2:x")
                + &main_with("cryptdevice=UUID=Bb-2-2:luks-Bb-2-2 ", ""),
        ] {
            Restored::new(&cfg).fails(&[], &[NO_MAIN]);
        }
        // A linux line outside every entry is none.
        let bare = "cryptomount -u Bb-2-2\nlinux /boot/vmlinuz root=UUID=aa-11\ninitrd /none\n";
        for cfg in [
            bare.to_string(),
            format!("submenu 'A' {{\n{bare}}}\n"),
            format!("menuentry 'A' {{\n}}\n{bare}"),
            format!("menuentry 'A' {{\nsubmenu 'B' {{\n{bare}"),
            menuentry(
                "linuxes /boot/vmlinuz root=UUID=aa-11\nxlinux /boot/vmlinuz root=UUID=aa-11",
            ),
        ] {
            Restored::new(&cfg).fails(&[], &[NO_OWN, NO_MAIN]);
        }
        let plain = main_with("root=UUID=aa-11 ", "").replace("root=/dev/mapper/luks-Bb-2-2 ", "");
        let r = Restored::new(&plain).dumped("root_luks_uuid null");
        let no_root = last_root("Nitrux GNU/Linux", "(none)");
        r.fails(&[], &[&no_root, NO_PLAIN_MAIN]);
    }

    /// A file that isn't there is an error in an entry of this system's, and
    /// a warning in another's: LINES, then whether the entry is this one's.
    #[test]
    fn whose_an_entry_is() {
        // autorewritten
        for (lines, is_own) in [
            ("linux /none root=UUID=aa-11", true),
            ("linux /none root=LABEL=NX_ROOT", true),
            ("linux /none root=/dev/mapper/luks-Bb-2-2", true),
            (
                "search --fs-uuid --set=root aa-11\nlinux /none root=UUID=aa-11",
                true,
            ),
            ("linux /none root=UUID=zz", false),
            ("linux /none root=UUID=aa-111", false),
            ("linux /none root=UUID=bb-2-2", false),
            ("linux /none root=LABEL=NX_HOME", false),
            ("linux /none root=/dev/mapper/luks-bb-2-2", false),
            ("linux /none xroot=UUID=aa-11", false),
            ("linux /none quiet", false),
            ("linux /none", false),
            ("search --label --set=root NX_HOME\nlinux /none", false),
            ("search --label --set=root aa-11\nlinux /none", false),
            ("search --set=root NX_ROOT\nlinux /none", false),
            ("search --label zz NX_ROOT\nlinux /none", false),
            ("echo --label NX_ROOT\nlinux /none", false),
            // A search after the line is too late.
            ("linux /none\nsearch --label NX_ROOT", false),
        ] {
            let r = Restored::new(&format!("{MAIN}{}", menuentry(lines)));
            if is_own {
                r.fails(&[], &["grub.cfg: linux /none isn't on the restored /"]);
            } else {
                r.passes(1, &[OTHERS_NONE]);
            }
        }
        // Without a label or a container, an empty name is nobody's, nor the
        // root's.
        let plain = MAIN.replace("root=/dev/mapper/luks-Bb-2-2 ", "");
        let empty = menuentry("linux /none root=LABEL= root=/dev/mapper/luks-");
        let r = Restored::new(&format!("{plain}{empty}"));
        let r = r.dumped("root_label; root_luks_uuid");
        for last in ["LABEL=", "/dev/mapper/luks-"] {
            let lines = format!("linux /boot/vmlinuz root=UUID=aa-11 root={last}");
            r.tree.file(
                "/boot/grub/grub.cfg",
                format!("{plain}{}", menuentry(&lines)),
            );
            r.fails(&[], &[&last_root("More", last)]);
        }
        r.tree
            .file("/boot/grub/grub.cfg", format!("{plain}{empty}"));
        r.passes(1, &[OTHERS_NONE]);
    }

    /// An entry whose `search` finds the root starts this system, so it
    /// needs a root= of it.
    #[test]
    fn an_entry_under_a_search_for_the_root() {
        // autorewritten
        let none = last_root("More", "(none)");
        for search in [
            "search --no-floppy --fs-uuid --set=root aa-11",
            "search -u aa-11",
            "search --label --set=root NX_ROOT",
            "search -l NX_ROOT",
        ] {
            let lines = format!("{search}\nlinux /boot/vmlinuz quiet");
            let r = Restored::new(&format!("{MAIN}{}", menuentry(&lines)));
            r.fails(&[], &[&none]);
            // It is over with its entry.
            let cfg = format!(
                "{MAIN}{}{}",
                menuentry(search),
                menuentry("linux /boot/vmlinuz quiet")
            );
            Restored::new(&cfg).passes(1, &[]);
            Restored::new(&format!("{search}\n{cfg}")).passes(1, &[]);
        }
        // The last root= counts, and the title is said as it is written.
        for (title, want) in [
            ("menuentry 'A' {", "A"),
            ("menuentry 'A  b\\c  d' 'x' {", "A b\\c  d"),
            ("menuentry \"A b\" {", "menuentry \"A b\" {"),
        ] {
            let entry = "linux /boot/vmlinuz root=UUID=aa-11 root=/dev/sda2 quiet";
            let r = Restored::new(&format!("{MAIN}{title}\n{entry}\n}}\n"));
            r.fails(&[], &[&last_root(want, "/dev/sda2")]);
        }
        // A `linux` line without a kernel: no word on a file.
        let bare = menuentry("search -u aa-11\nlinux");
        Restored::new(&format!("{MAIN}{bare}")).fails(&[], &[&none]);
        let lines = "linux /boot/vmlinuz root=/dev/sda2 root=LABEL=NX_ROOT";
        Restored::new(&format!("{MAIN}{}", menuentry(lines))).passes(1, &[]);
    }

    #[test]
    fn searches_for_other_filesystems() {
        // autorewritten
        for (line, fs) in [
            (
                "search --no-floppy --fs-uuid --set=root --hint='x' zz-9 yy",
                Some("zz-9"),
            ),
            ("search -u zz-9", Some("zz-9")),
            ("search --fs-uuid e5-9", Some("e5-9")),
            ("search --fs-uuid E5-9", None),
            ("search --fs-uuid aa-11", None),
            ("search --label --set=root zz-9", None),
            ("search zz-9", None),
            ("research --fs-uuid zz-9", None),
        ] {
            let said = fs.map(searches);
            let said: Vec<&str> = said.iter().map(String::as_str).collect();
            // In an entry or not, and once.
            for cfg in [
                format!("{line}\n{MAIN}{line}\n"),
                format!("{MAIN}{}", menuentry(line)),
            ] {
                Restored::new(&cfg).passes(1, &said);
            }
        }
    }

    #[test]
    fn files_the_entries_load() {
        // autorewritten
        let own = |lines: &str| {
            let lines = format!("linux /boot/vmlinuz root=UUID=aa-11\n{lines}");
            Restored::new(&format!("{MAIN}{}", menuentry(&lines)))
        };
        let other = |lines: &str| {
            let lines = format!("linux /boot/vmlinuz root=UUID=zz\n{lines}");
            Restored::new(&format!("{MAIN}{}", menuentry(&lines)))
        };
        // Quotes and ($root) are GRUB's.
        for path in [
            "/boot/initrd.img",
            "'/boot/initrd.img'",
            "\"/boot/initrd.img\"",
            "($root)/boot/initrd.img",
            "\"($root)/boot/initrd.img\"",
            "/boot/initrd.img /boot/vmlinuz",
            "",
            "''",
        ] {
            own(&format!("initrd {path}")).passes(1, &[]);
        }
        // Every file of a line, and an empty one is none.
        let r = own("initrd /boot/initrd.img /boot/b /boot/a");
        r.tree.file("/boot/b", "");
        r.fails(
            &[],
            &[
                "grub.cfg: initrd /boot/a isn't on the restored /",
                "grub.cfg: initrd /boot/b isn't on the restored /",
            ],
        );
        // A quote inside is the name's.
        let r = own("initrd /boot/a'b\"c");
        r.fails(
            &[],
            &["grub.cfg: initrd /boot/a'b\"c isn't on the restored /"],
        );
        r.tree.file("/boot/a'b\"c", "i");
        r.passes(1, &[]);
        own("initrd boot/a").fails(&[], &["grub.cfg: initrd boot/a isn't a path on /"]);
        for initrd in ["initrd", "initrd16", "initrdefi"] {
            let r = other(&format!("{initrd} /boot/a boot/a"));
            r.passes(
                1,
                &[
                    "grub.cfg: another system's initrd /boot/a isn't on the restored / (an entry os-prober or 40_custom added)",
                    "grub.cfg: another system's initrd boot/a isn't a path bko-holt can check",
                ],
            );
        }
        // An initramfs is the entry's whose linux line came before it, however
        // that names the root.
        let lines = "linux /boot/vmlinuz root=LABEL=NX_ROOT\ninitrd /none";
        let r = Restored::new(&format!("{MAIN}{}", menuentry(lines)));
        r.fails(&[], &["grub.cfg: initrd /none isn't on the restored /"]);
        // The word after `linux` is the kernel, whatever it is.
        let r = Restored::new(&format!("{MAIN}{}", menuentry("linux root=UUID=aa-11")));
        r.passes(
            1,
            &["grub.cfg: another system's linux root=UUID=aa-11 isn't a path bko-holt can check"],
        );
        // What can't be looked at, whosever the entry is.
        for path in [
            "(hd0,gpt2)/boot/a",
            "/boot/$a",
            "$a",
            "($root2)/boot/a",
            "/x($root)/a",
        ] {
            let warning = format!("grub.cfg: initrd {path} isn't a path bko-holt can check");
            own(&format!("initrd {path}")).passes(1, &[&warning]);
            other(&format!("initrd {path}")).passes(1, &[&warning]);
        }
        own("xinitrd /boot/a\ninitrds /boot/a").passes(1, &[]);
    }

    /// The warnings come at once, the errors at the end, with their count.
    #[test]
    fn errors_come_last() {
        // autorewritten
        let cfg = format!(
            "{}{}",
            menuentry("search --fs-uuid zz-9\nlinux /none root=UUID=zz-9"),
            menuentry("linux /none root=UUID=aa-11")
        );
        let mut r = Restored::new(&cfg);
        r.mounted.remove(1);
        std::fs::remove_file(r.tree.p("/boot/efi/EFI/Nitrux/grubx64.efi")).unwrap();
        r.fails(
            &[
                OTHERS_NONE,
                &searches("zz-9"),
            ],
            &[
                "nothing is mounted at /home in the restored tree (it should be the filesystem cc-33)",
                "grub.cfg: linux /none isn't on the restored /",
                NO_MAIN,
                "/boot/efi/EFI/Nitrux/grubx64.efi (GRUB, which the UEFI entry starts) isn't on the restored ESP",
            ],
        );
    }
}
