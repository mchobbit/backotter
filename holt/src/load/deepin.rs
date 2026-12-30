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
