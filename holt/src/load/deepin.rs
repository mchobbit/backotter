//! `load` for deepin 25's immutable system (docs/design/deepin.md,
//! `crate::deepin`).  Every stage before the last is the generic one: the
//! four filesystems are in Roota's own `/etc/fstab`, which is the live
//! system's, and the mount stage mounts them there.
//!
//! The boot stage regenerates nothing.  The kernels, the initramfs of each
//! deployment, grub.cfg with its rollback entries, shim and GRUB come back
//! with `/boot` and the ESP, and the layers with `/` and `/persistent`.
//! Nothing could be run in the restored tree either: its `/usr` is empty
//! until deepin's initramfs mounts the overlay there.  The stage checks
//! that what each GRUB entry needs came back (`check_script`), makes the
//! UEFI entry, writes its log to `/persistent/var/log/bko-holt`, and ends as
//! every Linux boot stage does.
//!
//! What can be told from the layout is told before anything is erased
//! (`deepin_problems`), a deepin dumped without its deployments included:
//! Roota's raw `/etc/fstab` would otherwise let the generic boot stage
//! start, in a chroot with no `/usr`.

use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, Cmd, log_copy, restorable_key_file};
use crate::deepin::{BASES, OS_ID, safe_id};
use crate::json::Value;

/// What a restored deepin has once the restore is done: its deployments'
/// list, on the second filesystem, so `/` alone isn't taken for it.
pub const MARKER: &str = "persistent/ostree/data/status.list";
/// Where the boot stage's log goes: the running system's
/// `/var/log/bko-holt`, as `/var` is `/persistent/var` bound there.
pub const LOG: &str = "persistent/var/log/bko-holt";
/// For `luks_keep_header`'s message: what opens deepin's container.
pub const KEY_HOW: &str = "deepin: the disk passphrase it asks for at its start, in FILE with no newline at its end, as bash's `read -rs P; printf %s \"$P\" > FILE` writes it";

/// The layout's `boot.deepin`, when the source is deepin: Null where the
/// dump has none, which `deepin_problems` refuses.
pub fn of(layout: &Value) -> Option<&Value> {
    static MISSING: Value = Value::Null;
    match layout.at(&["boot", "deepin"]) {
        Some(v) if v.as_object().is_some() => Some(v),
        _ => (layout.str_at(&["os", "id"]) == Some(OS_ID)).then_some(&MISSING),
    }
}

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The check of a restored deepin at T, as a shell script; D is the dump's
/// `boot.deepin`.  The filesystems are the ones deepin looks for
/// (`CHECK_FILESYSTEMS`), and what each GRUB entry (`CHECK_GRUB`) and each
/// deployment (`check_deployments`, `CHECK_LAYERS`) needs is there.
///
/// The backup may have been taken after a deploy the dump didn't see: a
/// status.list other than the dump's is a warning, and its layers aren't
/// the dump's then.  The errors come last, ended by a count, so the last
/// lines of a failure (all the terminal shows of it) name what failed.
///
/// The dump's values are only in the variables set at the script's start
/// (its first line, or several: the layers have a line each), each through
/// `shell_quote`; the parts after them are the same for every dump.
pub fn check_script(t: &str, d: &Value) -> String {
    // autorewritten
    let q = super::shell_quote;
    let text = |key| q(d.get_str(key).unwrap_or_default());
    // Each deployment's layers, "ID PATH" a line, from the tree's root.
    let mut layers = Vec::new();
    for deployment in d.arr_at(&["deployments"]) {
        let id = deployment.get_str("id").unwrap_or_default();
        let paths = strs(deployment.get("layers"));
        layers.extend(paths.iter().map(|path| format!("{id} {path}")));
    }
    let vars = format!(
        "set -f; t=$(readlink -f {}) || exit 1; root={}; data={}; want={}; layers={}; errs=; nbad=0\n",
        q(t),
        text("root_uuid"),
        text("data_uuid"),
        q(&strs(d.get("status_list")).join(" ")),
        q(&layers.join("\n")),
    );
    [
        &vars,
        CHECK_SAYS,
        CHECK_FILESYSTEMS,
        CHECK_GRUB,
        &check_deployments(),
        CHECK_LAYERS,
        CHECK_VERDICT,
    ]
    .concat()
}

/// `err` keeps an error for the end, `warn` says a warning at once.
const CHECK_SAYS: &str = r#"err() { errs="${errs}deepin: $*
"; nbad=$((nbad + 1)); }
warn() { echo "deepin: warning: $*" >&2; }
"#;

/// The two filesystems have the UUIDs GRUB and the initramfs look for
/// (where findmnt tells none, nothing is said), and `/boot/boot` is the link
/// that grub.cfg's paths go by.
const CHECK_FILESYSTEMS: &str = r#"uuid() { findmnt -n -o UUID -M "$1" 2>/dev/null || :; }
u=$(uuid "$t"); [ -z "$u" ] || [ "$u" = "$root" ] || err "the filesystem at / is $u, not Roota's $root"
u=$(uuid "$t/persistent"); [ -z "$u" ] || [ "$u" = "$data" ] || err "the filesystem at /persistent is $u, not $data, which the initramfs looks for"
l=$(readlink "$t/boot/boot") || l=
[ "$l" = . ] || err "/boot/boot isn't the link to . that grub.cfg's /boot/... paths go by"
"#;

/// For every entry of grub.cfg that boots Roota with deepin's `ostree=`: its
/// kernel and initrds, which `$files` lists, are on the restored `/boot`.
/// Another system's entry (os-prober's) isn't checked: its files are its own.
/// One of the entries starts the default deployment, whose kernel, unlike a
/// rollback's, isn't under `/boot/immutable`.  `$n` counts the kernels,
/// `$plain` those that aren't under it.
const CHECK_GRUB: &str = r#"cfg="$t/boot/grub/grub.cfg"; n=0; plain=0; files=
if [ -f "$cfg" ]; then files=$(awk -v root="root=UUID=$root" '
  $1 == "menuentry" || $1 == "submenu" { ours = 0 }
  $1 ~ /^linux(16|efi)?$/ { o = 0; r = 0; ours = 0
    for (i = 3; i <= NF; i++) { if ($i ~ /^ostree=/) o = 1; if ($i == root) r = 1 }
    if (o && r) { ours = 1; print "linux " $2 } }
  $1 ~ /^initrd(16|efi)?$/ && ours { for (i = 2; i <= NF; i++) print "initrd " $i }' "$cfg" | sort -u)
else err "/boot/grub/grub.cfg isn't there"; fi
while read -r k p; do
  case $p in '') continue ;; /*) ;; *) err "grub.cfg: $k $p isn't a path on /boot"; continue ;; esac
  if [ "$k" = linux ]; then n=$((n + 1)); case $p in /boot/immutable/*) ;; *) plain=$((plain + 1)) ;; esac; fi
  [ -s "$t/boot$p" ] || err "grub.cfg: $k $p isn't on the restored /boot"
done <<END
$files
END
[ "$plain" -gt 0 ] || err "grub.cfg has no entry that starts the default deployment from Roota ($root)"
"#;

/// For every deployment in status.list: its config, its checkout and its
/// base deployment on Roota.  Two things are only warnings: a deployment
/// after the first that no entry boots, which only can't be rolled back to,
/// and a pending merge or cleanup, which deepin's next start does.  `$now`
/// has the ids found, as `$want` has the dump's, and `$nd` their number.
fn check_deployments() -> String {
    // autorewritten
    format!(
        r#"now=; nd=0
for i in $(sed '/:/d' "$t/{MARKER}"); do
  case $i in */* | .. | .) err "status.list names $i, no deployment's id"; continue ;; esac
  c="$t/persistent/ostree/data/$i"; nd=$((nd + 1))
  [ -f "$c/config" ] || err "deployment $i: its config isn't there"
  [ -d "$c/checkout/usr" ] || err "deployment $i: its checkout isn't there"
  b=$(cat "$c/checkout/usr/share/deepin-immutable-ctl/state/ostree-parent" 2>/dev/null) || b=
  case $b in '' | */* | .. | .) err "deployment $i: its checkout names no base deployment" ;;
    *) [ -d "$t{BASES}/$b/usr" ] || err "deployment $i: its base deployment $b isn't on the restored /" ;;
  esac
  [ -z "$now" ] || case $files in *"linux /boot/immutable/$i/"*) ;; *) warn "grub.cfg has no entry for the rollback deployment $i" ;; esac
  now="$now${{now:+ }}$i"
  for f in "$c/merge_modification_flag" "$c/pending_clean_flag" "$t/persistent/overlay/data/$i/var_upper_confirm_rollback_flag"; do
    [ ! -e "$f" ] || warn "${{f#"$t"}} is there: the backup was taken before deepin finished a change, which its next start goes on with"
  done
done
[ "$nd" -gt 0 ] || err "status.list names no deployment"
"#
    )
}

/// Each deployment's layers are there, where status.list is the dump's.
const CHECK_LAYERS: &str = r#"if [ "$now" = "$want" ]; then
  while read -r i p; do
    [ -z "$p" ] || [ -d "$t$p" ] || err "deployment $i: its layer $p isn't there"
  done <<END
$layers
END
else warn "status.list names $now, the dump $want: the backup was taken after a deploy the dump didn't see"; fi
"#;

/// The errors and their count, or what was found.
const CHECK_VERDICT: &str = r#"[ -z "$errs" ] || { printf %s "$errs" >&2; echo "deepin: $nbad of the things its start needs aren't in the restored tree" >&2; exit 1; }
echo "deepin: $n kernels with their initramfs, $nd deployments with their bases"
"#;

/// A LUKS volume that load makes anew and that the restored crypttab opens,
/// by the name `open_as`, with a key file of the restored system.
struct KeyFileVolume<'a> {
    open_as: &'a str,
    key_file: &'a str,
    /// The source device it is on.
    under: String,
}

impl<'a> KeyFileVolume<'a> {
    /// DM, one of the layout's `dm_devices`, when it is such a volume.
    fn of(layout: &'a super::layout::Layout, dm: &'a Value) -> Option<Self> {
        // autorewritten
        let name = dm.get_str("name").unwrap_or_default();
        if dm.str_at(&["dm", "target"]) != Some("crypt") || layout.random_key_crypt(name).is_some()
        {
            return None;
        }
        let under = layout.slaves(name).into_iter().next().unwrap_or_default();
        // A kept header has the key file's keyslot in it.
        if crate::luksheader::kept(&layout.v, &under).is_some() {
            return None;
        }
        let dm_name = dm.str_at(&["dm", "dm_name"]).unwrap_or(name);
        let entry = layout.crypttab_entry(dm_name, dm.str_at(&["dm", "luks_uuid"]))?;
        Some(Self {
            open_as: entry.get_str("name").unwrap_or(dm_name),
            key_file: entry
                .get_str("key_file")
                .filter(|k| restorable_key_file(k))?,
            under,
        })
    }
}

impl Builder<'_> {
    /// The LUKS volumes that crypttab opens with a key file of the restored
    /// system, where load makes the container anew.  The generic boot stage
    /// gives the restored file a keyslot (`restored_key_files`) and takes the
    /// temporary key away.  Here the file is in a layer of `/etc`, not at its
    /// path in the target, and no keyslot of it is made: without --key-file
    /// the temporary key would be the only one, and it goes with the rescue
    /// system, so that's a problem; with it, a note.
    fn deepin_key_files(&mut self) {
        // autorewritten
        let layout = self.layout;
        for dm in layout.arr(&["storage", "dm_devices"]) {
            let Some(KeyFileVolume {
                open_as,
                key_file,
                under,
            }) = KeyFileVolume::of(layout, dm)
            else {
                continue;
            };
            // As the plan's keys have it: one that has to be given.
            for ask in self.key_asks.iter_mut().filter(|ask| ask.kind == "luks") {
                if ask.names.iter().any(|name| name == open_as) {
                    ask.unlock = "key_file_elsewhere";
                }
            }
            let no_keyslot = format!(
                "deepin: {open_as}: crypttab opens it with the key file {key_file}, \
                 which load makes no keyslot for (the file is in one of /etc's layers)"
            );
            if self.opts.key_file(open_as).is_some() {
                self.notes.push(format!(
                    "{no_keyslot}: unless --key-file's FILE has that key, \
                     the restored system can't open {open_as} by itself \
                     until you add it there: cryptsetup luksAddKey DEVICE {key_file}"
                ));
                continue;
            }
            // Dump can keep a LUKS2 header only.
            let luks2 = layout.content(&under).and_then(|c| c.get_str("version")) == Some("2");
            let or_keep = if luks2 {
                format!(
                    ", or dump again with --keep-luks-header {under}, \
                     which keeps the keyslots it has"
                )
            } else {
                String::new()
            };
            let text = format!(
                "{no_keyslot}, so the new container would have no key that lasts: \
                 give --key-file {open_as}=FILE, FILE a copy of {key_file} \
                 (the backup has it, under /persistent){or_keep}"
            );
            self.problem_once_coded(
                Problem::new(ProblemCode::KeyFileUnrestorable, text)
                    .with("name", open_as)
                    .with("key_file", key_file),
            );
        }
    }
}

impl Builder<'_> {
    /// What isn't restored on deepin (plan problems).  D is `boot.deepin`.
    fn deepin_problems(&mut self, d: &Value) {
        // autorewritten
        if d.as_object().is_none() {
            self.problems.push(
                "deepin: the dump has nothing of its deployments (boot.deepin), \
                 so load can't restore it: dump again with this bko-holt"
                    .into(),
            );
            return;
        }
        for refusal in strs(d.get("refusals")) {
            self.problems
                .push(format!("the dump refused this system: {refusal}"));
        }
        if !self.layout.uefi() {
            self.problems.push(
                "deepin with BIOS boot isn't restored yet: \
                 load knows its UEFI install only (shim and GRUB in EFI/deepin)"
                    .into(),
            );
        }
        if self.opts.new_uuids {
            self.problems.push(
                "deepin with --new-uuids isn't restored: \
                 its initramfs images, its layers and grub.cfg name the filesystems by UUID, \
                 and load makes none of them again"
                    .into(),
            );
        }
        self.deepin_filesystem_problems(d);
        self.deepin_deployment_problems(d);
    }

    /// The boot looks for its two filesystems by UUID.  Load makes those at
    /// fstab's mount points, with the UUIDs they had, so they have to be the
    /// ones it looks for.  And the four a deepin has are in the backup.
    fn deepin_filesystem_problems(&mut self, d: &Value) {
        // autorewritten
        let layout = self.layout;
        for (file, key) in [("/", "root_uuid"), ("/persistent", "data_uuid")] {
            let want = d.get_str(key);
            let mut fstab = layout.arr(&["storage", "fstab"]).iter();
            let entry = fstab.find(|e| e.get_str("file") == Some(file));
            let device = entry.and_then(|e| e.get_str("resolves_to"));
            let content = device.and_then(|name| layout.content(name));
            let have = content.and_then(|c| c.get_str("uuid"));
            if want.is_some() && have == want {
                continue;
            }
            let found = match (entry, device, have) {
                (None, ..) => "missing".to_string(),
                (_, None, _) => "on no device of the dump".to_string(),
                (_, Some(name), None) => format!("on {name}, which has no UUID"),
                (_, Some(name), Some(uuid)) => format!("on {name} ({uuid})"),
            };
            self.problems.push(format!(
                "deepin: the dump has {} as the UUID of {file}, and fstab's {file} is {found}: \
                 which filesystem it starts from can't be told",
                want.unwrap_or("nothing")
            ));
        }
        let (persistent, data) = (d.get_str("persistent_uuid"), d.get_str("data_uuid"));
        if persistent != data {
            self.problems.push(format!(
                "deepin: its initramfs looks for /persistent by the UUID {}, not {}",
                persistent.unwrap_or("(none)"),
                data.unwrap_or("(none)")
            ));
        }
        let sources = layout.arr(&["storage", "backup_sources"]);
        for path in ["/", "/persistent", "/boot", "/boot/efi"] {
            if !sources.iter().any(|s| s.get_str("path") == Some(path)) {
                self.problems.push(format!(
                    "deepin: {path} isn't among the backup's sources, \
                     and nothing load does could make what is on it"
                ));
            }
        }
    }

    /// Each deployment status.list names was read whole: the dump has its base.
    fn deepin_deployment_problems(&mut self, d: &Value) {
        // autorewritten
        let ids = strs(d.get("status_list"));
        if ids.is_empty() {
            self.problems
                .push("deepin: the dump names no deployment".into());
        }
        for id in &ids {
            let mut deployments = d.arr_at(&["deployments"]).iter();
            let deployment = deployments.find(|x| x.get_str("id") == Some(id));
            let base = deployment.and_then(|x| x.get_str("base"));
            if !safe_id(id) || !base.is_some_and(safe_id) {
                self.problems.push(format!(
                    "deepin: the dump has no base deployment for {}",
                    id.escape_default()
                ));
            }
        }
    }

    /// The boot stage on deepin (docs/design/deepin.md, "The plan: full
    /// support", 4).
    pub(crate) fn deepin_boot(&mut self, d: &Value) -> Vec<Cmd> {
        // autorewritten
        self.deepin_problems(d);
        self.deepin_key_files();
        let what = "deepin: /boot (every GRUB entry, with its kernel and initramfs), the ESP, \
                    the deployments and their layers are restored verbatim; \
                    no update-initramfs, no update-grub, no grub-install, no chroot";
        self.notes.push(what.into());
        let t = &self.opts.target;
        let mut out = vec![
            Cmd::note(format!(
                "refuses to start unless {t}/{MARKER} is there: \
                 the restored /persistent, with deepin's deployments"
            )),
            self.atimes_cmd(t, "if-missing"),
            Cmd::note(what),
            Cmd::new(&["sh", "-c", &check_script(t, d)])
                .why(
                    "the kernel and initramfs of each GRUB entry, \
                     and each deployment's checkout, base and layers, are in the restored tree; \
                     the filesystems have the UUIDs they're looked for by",
                )
                .warns()
                .may_lack(&["findmnt"]),
        ];
        if self.layout.uefi() && !self.opts.no_nvram {
            out.extend(self.efi_entries());
        }
        out.push(
            log_copy(&format!("{t}/persistent"), &format!("{t}/{LOG}"))
                .why("this restore's log, on the restored system (its /var/log/bko-holt)"),
        );
        out.extend(self.boot_tail(t));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Stage;
    use crate::load::commands::Built;
    use crate::testutil::Tree;

    /// JSON written with ' for ".
    fn json(text: &str) -> Value {
        crate::json::parse(&text.replace('\'', "\"")).unwrap()
    }

    /// A real dump, its LUKS2 header kept; ID0 is its first deployment.  EDITS
    /// ("PATH JSON; PATH JSON") change it: a path is from boot.deepin, or with a
    /// slash first from the top; one without JSON goes, one past a list is new.
    fn dump(edits: &str) -> Value {
        // autorewritten
        let id0 = "ac13540ac842dbfea4cb2e79f732fabadb230ef792a3ecfd78e2ac55d71a1696.0";
        let real = include_str!("../../tests/corpus/deepin25/src.json").replace(id0, "ID0");
        let mut v = crate::json::parse(&real).unwrap();
        for edit in edits.split("; ").filter(|e| !e.is_empty()) {
            let (path, new) = edit.split_once(' ').unwrap_or((edit, ""));
            let deepin = format!("/boot/deepin/{path}");
            let path = if path.starts_with('/') { path } else { &deepin };
            let steps: Vec<&str> = path[1..].split('/').collect();
            let (key, parent) = steps.split_last().unwrap();
            match v.at_mut(parent).unwrap() {
                Value::Arr(list) => {
                    let at = key.parse().unwrap();
                    list.splice(at..list.len().min(at + 1), [json(new)]);
                }
                Value::Obj(keys) if new.is_empty() => keys.retain(|(k, _)| k != key),
                object => object.put(key, json(new)),
            }
        }
        v
    }

    /// The plan of the edited dump onto /x, its disk going to vdb.
    fn plan(edits: &str, options: &str) -> Built {
        // autorewritten
        use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
        let args = format!("l.json --target /x {options}");
        let args: Vec<String> = args.split_whitespace().map(str::to_string).collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
            panic!("{options}")
        };
        let mut to_vdb = Mapping::default();
        to_vdb.pairs.push(("nvme0n1".into(), "vdb".into()));
        commands::build(&Layout::from_json(dump(edits)).unwrap(), &o, &to_vdb)
    }

    /// The cases in TEXT: what comes after "= " on a line, and as the lines
    /// after that, all that is to be said ("//": a comment).
    fn cases(text: &str) -> impl Iterator<Item = (&str, Vec<&str>)> {
        text.split("\n= ").skip(1).map(|case| {
            let lines = case.lines().map(str::trim);
            let lines = lines.filter(|l| !l.is_empty() && !l.starts_with("//"));
            let mut lines: Vec<&str> = lines.collect();
            (lines.remove(0), lines)
        })
    }

    const RESTORED: &str = "deepin: /boot (every GRUB entry, with its kernel and initramfs), the ESP, the deployments and their layers are restored verbatim; no update-initramfs, no update-grub, no grub-install, no chroot";

    /// For each case, "EDITS | OPTIONS" of a plan, deepin's own problems, then
    /// its notes.  The dump's UUIDs are #09 (/) and #0b (/persistent) here.
    fn plans_say(text: &str) {
        // autorewritten
        for (case, want) in cases(text) {
            let (edits, options) = case.split_once('|').unwrap_or((case, ""));
            let b = plan(edits.trim(), options);
            let own = |list: &[String]| -> Vec<String> {
                let is_own = |x: &&String| x.starts_with("deepin") || x.starts_with("the dump ");
                let short = |x: &String| x.replace("bc000000-0000-4000-8000-0000000000", "#");
                list.iter().filter(is_own).map(short).collect()
            };
            let mut said = own(&b.problems);
            said.extend(own(&b.notes).iter().map(|n| format!("note: {n}")));
            assert_eq!(said.pop().unwrap(), format!("note: {RESTORED}"), "{case}");
            assert_eq!(said, want, "{case}");
        }
    }

    #[test]
    fn told_by_its_deployments_or_its_id() {
        // autorewritten
        for (layout, want) in [
            ("{'boot':{'deepin':{'a':1}}}", Some("{'a':1}")),
            ("{'boot':{'deepin':[1]},'os':{'id':'deepin'}}", Some("null")),
            ("{'os':{'id':'deepin'}}", Some("null")),
            ("{'boot':{'deepin':null},'os':{'id':'debian'}}", None),
            ("null", None),
        ] {
            assert_eq!(of(&json(layout)).cloned(), want.map(json), "{layout}");
        }
    }

    #[test]
    fn problems_in_order() {
        // autorewritten
        let text = r"
  // Nothing: the boot loader says UEFI still, and the first line of just that
  // mount point and the first deployment of just that id count.
= /firmware/mode 'bios'; /storage/fstab/7 {'file':'/persistent','resolves_to':'dm-2'}; deployments/2 {'id':'ID0'}
= /firmware/mode 'bios'; /boot/loader/firmware 'bios'; /boot/deepin null | --new-uuids
  deepin: the dump has nothing of its deployments (boot.deepin), so load can't restore it: dump again with this bko-holt
  // All at once.
= /firmware/mode 'bios'; /boot/loader/firmware 'bios'; /storage/backup_sources; refusals ['b',7,'a']; root_uuid 'x'; data_uuid 'y'; status_list [] | --new-uuids
  the dump refused this system: b
  the dump refused this system: a
  deepin with BIOS boot isn't restored yet: load knows its UEFI install only (shim and GRUB in EFI/deepin)
  deepin with --new-uuids isn't restored: its initramfs images, its layers and grub.cfg name the filesystems by UUID, and load makes none of them again
  deepin: the dump has x as the UUID of /, and fstab's / is on dm-2 (#09): which filesystem it starts from can't be told
  deepin: the dump has y as the UUID of /persistent, and fstab's /persistent is on dm-3 (#0b): which filesystem it starts from can't be told
  deepin: its initramfs looks for /persistent by the UUID #0b, not y
  deepin: / isn't among the backup's sources, and nothing load does could make what is on it
  deepin: /persistent isn't among the backup's sources, and nothing load does could make what is on it
  deepin: /boot isn't among the backup's sources, and nothing load does could make what is on it
  deepin: /boot/efi isn't among the backup's sources, and nothing load does could make what is on it
  deepin: the dump names no deployment
= /storage/fstab/0/file '/x'; /storage/fstab/1/resolves_to null; persistent_uuid
  deepin: the dump has #09 as the UUID of /, and fstab's / is missing: which filesystem it starts from can't be told
  deepin: the dump has #0b as the UUID of /persistent, and fstab's /persistent is on no device of the dump: which filesystem it starts from can't be told
  deepin: its initramfs looks for /persistent by the UUID (none), not #0b
= persistent_uuid 'bc000000-0000-4000-8000-000000000009'
  deepin: its initramfs looks for /persistent by the UUID #09, not #0b
  // No UUID on either side is no match.
= /storage/fstab/0/resolves_to 'dm-9'; root_uuid; data_uuid 5; /storage/backup_sources/1/path '/boot/'; status_list [7]
  deepin: the dump has nothing as the UUID of /, and fstab's / is on dm-9, which has no UUID: which filesystem it starts from can't be told
  deepin: the dump has nothing as the UUID of /persistent, and fstab's /persistent is on dm-3 (#0b): which filesystem it starts from can't be told
  deepin: its initramfs looks for /persistent by the UUID #0b, not (none)
  deepin: /boot isn't among the backup's sources, and nothing load does could make what is on it
  deepin: the dump names no deployment
= status_list ['ID0','gone','a/b','ü','d']; deployments [{'id':'gone1','base':'c'},{'id':'gon','base':'c'},{'id':'ID0','base':7},{'id':'ID0','base':'c'},{'id':'a/b','base':'c'},{'id':'ü','base':'c'},{'id':'d','base':'..'}]
  deepin: the dump has no base deployment for ID0
  deepin: the dump has no base deployment for gone
  deepin: the dump has no base deployment for a/b
  deepin: the dump has no base deployment for \u{fc}
  deepin: the dump has no base deployment for d";
        plans_say(text);
        // A kept header's own message says what opens it.
        let key = "give --key-file System=FILE (deepin: the disk passphrase it asks for at its start, in FILE with no newline at its end, as bash's `read -rs P; printf %s \"$P\" > FILE` writes it)";
        assert!(plan("", "").problems.iter().any(|p| p.ends_with(key)));
    }

    /// A new container's key file: a problem without --key-file, a note with it.
    #[test]
    fn key_files() {
        // autorewritten
        let anew = "/storage/luks_headers; /storage/crypttab/0/key_file '/k'";
        // One more, found by its name; one by its UUID; and both again.
        let b = " /storage/crypttab/1 {'name':'b','key_file':'/b'}; /storage/dm_devices/4 {'name':'dm-4','slaves':['sdb1'],'dm':{'target':'crypt','dm_name':'b'}};";
        let c = " /storage/crypttab/2 {'device':'uuid=U-C','key_file':'/c'}; /storage/dm_devices/5 {'name':'dm-5','slaves':['sdc1','sdb1'],'dm':{'target':'crypt','dm_name':'c','luks_uuid':'u-c'}};";
        let again = " /storage/dm_devices/6 {'name':'b','dm':{'target':'crypt'}}; /storage/dm_devices/7 {'name':'c','dm':{'target':'crypt','luks_uuid':'u-c'}}";
        let mut text = r"
  // A --key-file by another name of it isn't enough.
= ANEW | --key-file nvme0n1p3=/f
  PROBLEM luks_crypt0, or dump again with --keep-luks-header nvme0n1p3, which keeps the keyslots it has
  // The name is crypttab's, not the mapping's.
= ANEW; /storage/crypttab/0/name 'kk' | --key-file kk=/f
  NOTE kk
  // It comes after the dump's own problems, and after a volume without one.
= /storage/luks_headers; B; /boot/deepin null
  deepin: the dump has nothing of its deployments (boot.deepin), so load can't restore it: dump again with this bko-holt
  PROBLEM b
  // Only a LUKS2 header can be kept.
= ANEW; /storage/disks/0/partitions/2/content/version '1'
  PROBLEM luks_crypt0
  // A volume that is there twice is one problem, but two notes.
= ANEW; B; C; AGAIN | --key-file luks_crypt0=/f --key-file b=/f
  PROBLEM c
  NOTE luks_crypt0
  NOTE b
  NOTE b
  // Those whose header is kept, by the first device under them.
= /storage/crypttab/0/key_file '/k'
= ANEW; B; C; /storage/luks_headers [{'device':'sdb1'},{'device':'nvme0n1p3'}]
  PROBLEM c
  // No key file, or none of the restored system's; no such line; not LUKS.
= /storage/luks_headers
= /storage/luks_headers; /storage/crypttab/0/key_file '/dev/sdz'; B; /storage/crypttab/1/name 'x'
= /storage/luks_headers; B; /storage/dm_devices/4/dm/target 'linear'
"
        .replace("ANEW", anew)
        .replace(" B;", b)
        .replace(" C;", c)
        .replace(" AGAIN", again);
        for (name, key) in [
            ("luks_crypt0", "/k"),
            ("kk", "/k"),
            ("b", "/b"),
            ("c", "/c"),
        ] {
            let start = format!(
                "deepin: {name}: crypttab opens it with the key file {key}, which load makes no keyslot for (the file is in one of /etc's layers)"
            );
            text = text
                .replace(&format!("PROBLEM {name}"), &format!("{start}, so the new container would have no key that lasts: give --key-file {name}=FILE, FILE a copy of {key} (the backup has it, under /persistent)"))
                .replace(&format!("NOTE {name}"), &format!("note: {start}: unless --key-file's FILE has that key, the restored system can't open {name} by itself until you add it there: cryptsetup luksAddKey DEVICE {key}"));
        }
        plans_say(&text);

        let b = plan(&format!("{anew}; /storage/crypttab/0/name 'kk'"), "");
        let coded = |p: &&Problem| p.text.starts_with("deepin: kk");
        let coded = b.codes.iter().find(coded).unwrap();
        let bare = Problem::new(ProblemCode::KeyFileUnrestorable, coded.text.as_str());
        let with_pairs = bare.with("name", "kk").with("key_file", "/k");
        assert_eq!(*coded, with_pairs);
        for options in ["", "--key-file luks_crypt0=/f"] {
            assert_eq!(plan(anew, options).keys[0].unlock, "key_file_elsewhere");
        }
    }

    #[test]
    fn boot_stage() {
        // autorewritten
        let b = plan("", "");
        let boot = b.stage(Stage::Boot);
        let is = |c: &Cmd, why: &str| c.why.as_deref().is_some_and(|w| w.starts_with(why));
        let check = "the kernel and initramfs of each GRUB entry, and each deployment's checkout, base and layers, are in the restored tree; the filesystems have the UUIDs they're looked for by";
        let nvram = "NVRAM's entries for this partition and loader";
        let log = "this restore's log, on the restored system (its /var/log/bko-holt)";
        let mut steps = boot.iter();
        for why in [
            "refuses to start unless /x/persistent/ostree/data/status.list is there: the restored /persistent, with deepin's deployments",
            "the restored atimes (the restore stage lists them), to put back",
            RESTORED,
            check,
            nvram,
            log,
            "the atimes this stage's reads changed, put back",
        ] {
            assert!(steps.any(|c| is(c, why)), "{why}");
        }
        let step = |why| boot.iter().find(|c| is(c, why)).unwrap();
        let script = check_script("/x", of(&dump("")).unwrap());
        assert_eq!(step(check).argv, ["sh", "-c", &script]);
        assert!(step(check).warns && step(check).may_lack == ["findmnt"]);
        let log_copy = "log-copy /x/persistent /x/persistent/var/log/bko-holt";
        assert_eq!(step(log).argv[1..].join(" "), log_copy);
        let bios = "/firmware/mode null; /boot/loader/firmware null";
        for b in [plan("", "--no-nvram"), plan(bios, "")] {
            assert!(!b.stage(Stage::Boot).iter().any(|c| is(c, nvram)));
        }
    }

    // The check, run by sh on a made-up restored tree.

    /// The deployments A and B, made and changed in the target's directory.
    const TREE: &str = r#"set -e
D=persistent/ostree/data P=checkout/usr/share/deepin-immutable-ctl/state/ostree-parent G=boot/grub/grub.cfg R='root=UUID=r ostree=auto'
mkdir -p boot/grub boot/immutable/B ostree/deploy/deepin/deploy/base.1/usr ostree/deploy/deepin/deploy/base.2/usr
mkdir -p $D/A/${P%/*} $D/B/${P%/*} persistent/overlay/data/layer-1/usr persistent/overlay/data/B; ln -s . boot/boot
for f in boot/k boot/i boot/ucode boot/immutable/B/k boot/immutable/B/i $D/A/config $D/B/config; do echo x > $f; done
echo base.1 > $D/A/$P; echo base.2 > $D/B/$P; printf 'A\nexpired:C\nnote:D\nB\n' > $D/status.list
printf "menuentry 'deepin' {\n linux /boot/k $R quiet\n initrd /boot/i\n}\nsubmenu 'more' {\nmenuentry 'B' {\n" > $G
printf ' linux /boot/immutable/B/k ro ostree=auto root=UUID=r\n initrd /boot/ucode /boot/immutable/B/i\n}\n' >> $G
findmnt() { echo unknown >&2; return 127; }"#;

    /// What the check of AT in `TREE`, with CHANGES to it, says, its errors
    /// first.  The target is one that the script must quote.
    fn check(at: &str, changes: &str) -> Vec<String> {
        // autorewritten
        let t = Tree::new("deepin-check");
        t.dir("/it's");
        let d = "{'root_uuid':'r','data_uuid':'p','status_list':['A','B'],'deployments':[{'id':'A','layers':['/persistent/overlay/data/layer-1/usr']}]}";
        let script = check_script(t.p(at).to_str().unwrap(), &json(d));
        let script = format!("{TREE}\n{changes}\nset +e\n{script}");
        let mut sh = std::process::Command::new("sh");
        let sh = sh.args(["-c", &script]).env("LC_ALL", "C");
        let o = sh.current_dir(t.p("/it's")).output().unwrap();
        // It fails exactly when it doesn't say what it found.
        assert_eq!(o.status.success(), !o.stdout.is_empty(), "{changes}");
        let text = |bytes| String::from_utf8(bytes).unwrap();
        let said = text(o.stderr) + &text(o.stdout).replace("deepin: ", "deepin: found: ");
        let lines = said.lines().map(|l| l.strip_prefix("deepin: ").unwrap());
        lines.map(str::to_string).collect()
    }

    #[test]
    fn check_of_a_tree() {
        // autorewritten
        let text = r#"
= ln -sfn ../boot boot/boot; findmnt() { echo x; }
  the filesystem at / is x, not Roota's r
  the filesystem at /persistent is x, not p, which the initramfs looks for
  /boot/boot isn't the link to . that grub.cfg's /boot/... paths go by
  3 of the things its start needs aren't in the restored tree
  // The right UUIDs; the commands' other names, and a kernel twice, which is
  // one, or by its own path on /boot; lines that don't boot this Roota with
  // ostree=, and initrds of theirs.
= findmnt() { case $* in '-n -o UUID -M '*/persistent) echo p ;; '-n -o UUID -M '*) echo r ;; *) echo x ;; esac; }; printf "linux16 /boot/ucode ostree= root=UUID=r\ninitrd16 /boot/i\nlinux /boot/k $R\nlinux /ucode $R\nlinux /boot/x root=UUID=r noostree=auto\ninitrd /boot/x\nlinux /boot/x root=UUID=r2 ostree=auto\nlinux ostree=auto root=UUID=r\ninitrd /boot/x\n# linux /boot/x $R\nlinuxes /boot/x $R\nlinux /boot/k $R\nmenuentry x {\ninitrd /boot/x\nlinux /boot/k $R\nsubmenu x {\ninitrd /boot/x\n" >> $G
  found: 4 kernels with their initramfs, 2 deployments with their bases
  // Files that aren't there, or have nothing in them, and what is no path.
= : > boot/none; printf "linuxefi /boot/x $R\n}\ninitrdefi /boot/i /boot/y\nlinux k $R\ninitrd (hd0)/i\nlinux /boot/none $R\n" >> $G
  grub.cfg: initrd (hd0)/i isn't a path on /boot
  grub.cfg: initrd /boot/y isn't on the restored /boot
  grub.cfg: linux /boot/none isn't on the restored /boot
  grub.cfg: linux /boot/x isn't on the restored /boot
  grub.cfg: linux k isn't a path on /boot
  5 of the things its start needs aren't in the restored tree
  // The default's entry alone, the rollback's alone, and no grub.cfg.
= cp -r boot/immutable/B boot/immutable/B2; printf "linux /boot/k $R\nlinux /boot/immutable/B2/k $R\n" > $G
  warning: grub.cfg has no entry for the rollback deployment B
  found: 2 kernels with their initramfs, 2 deployments with their bases
= cp -r boot/immutable/B boot/immutable/B2; printf "linux /boot/immutable/B/k $R\nlinux /boot/immutable/B2/k $R\nlinux k $R\n" > $G
  grub.cfg: linux k isn't a path on /boot
  grub.cfg has no entry that starts the default deployment from Roota (r)
  2 of the things its start needs aren't in the restored tree
= rm $G
  warning: grub.cfg has no entry for the rollback deployment B
  /boot/grub/grub.cfg isn't there
  grub.cfg has no entry that starts the default deployment from Roota (r)
  2 of the things its start needs aren't in the restored tree
= rm -r $D/A/config $D/B/checkout/usr; echo ../x > $D/A/$P
  deployment A: its config isn't there
  deployment A: its checkout names no base deployment
  deployment B: its checkout isn't there
  deployment B: its checkout names no base deployment
  4 of the things its start needs aren't in the restored tree
= echo .. > $D/A/$P; rmdir ostree/deploy/deepin/deploy/base.2/usr persistent/overlay/data/layer-1/usr
  deployment A: its checkout names no base deployment
  deployment B: its base deployment base.2 isn't on the restored /
  deployment A: its layer /persistent/overlay/data/layer-1/usr isn't there
  3 of the things its start needs aren't in the restored tree
  // Another list than the dump's, whose layers don't count then, and changes
  // under way are no errors.
= printf 'B\nA\n' > $D/status.list; rmdir persistent/overlay/data/layer-1/usr; touch $D/A/merge_modification_flag $D/B/pending_clean_flag persistent/overlay/data/B/var_upper_confirm_rollback_flag
  warning: /persistent/ostree/data/B/pending_clean_flag is there: the backup was taken before deepin finished a change, which its next start goes on with
  warning: /persistent/overlay/data/B/var_upper_confirm_rollback_flag is there: the backup was taken before deepin finished a change, which its next start goes on with
  warning: grub.cfg has no entry for the rollback deployment A
  warning: /persistent/ostree/data/A/merge_modification_flag is there: the backup was taken before deepin finished a change, which its next start goes on with
  warning: status.list names B A, the dump A B: the backup was taken after a deploy the dump didn't see
  found: 2 kernels with their initramfs, 2 deployments with their bases
= echo expired:A > $D/status.list
  warning: status.list names , the dump A B: the backup was taken after a deploy the dump didn't see
  status.list names no deployment
  1 of the things its start needs aren't in the restored tree
  // No ids; and no file's name takes the place of a pattern.
= printf 'A\nx/y\n..\nB\n.\n*\n' > $D/status.list
  warning: grub.cfg has no entry for the rollback deployment *
  warning: status.list names A B *, the dump A B: the backup was taken after a deploy the dump didn't see
  status.list names x/y, no deployment's id
  status.list names .., no deployment's id
  status.list names ., no deployment's id
  deployment *: its config isn't there
  deployment *: its checkout isn't there
  deployment *: its checkout names no base deployment
  6 of the things its start needs aren't in the restored tree"#;
        for (case, want) in cases(text) {
            assert_eq!(check("/it's", case), want, "{case}");
        }
        // No target ends the check: it would else read the rescue system's files.
        assert_eq!(check("/none/such", ""), [""; 0]);
        // The dump's values, the target's too, are words for the shell.
        let d = "{'root_uuid':'r','data_uuid':'$(p)','status_list':['a',7,'b\\u0027'],'deployments':[{'id':'a','layers':['/1','','/2 3',null]},{'layers':['/4']},{'id':'c','layers':'/5'},8]}";
        let told = "'/it'\\''s') || exit 1; root=r; data='$(p)'; want='a b'\\'''; layers='a /1\na \na /2 3\n /4'";
        let nothing = "/x) || exit 1; root=''; data=''; want=''; layers=''";
        for (t, d, want) in [("/it's", d, told), ("/x", "null", nothing)] {
            let start = format!("set -f; t=$(readlink -f {want}; errs=; nbad=0\n");
            assert!(check_script(t, &json(d)).starts_with(&start), "{d}");
        }
    }
}
