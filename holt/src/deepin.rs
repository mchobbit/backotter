//! deepin 25's immutable system (docs/design/deepin.md): ostree checkouts
//! on the root (`Roota`), the system's own layers and the machine's data on
//! a second filesystem (`_dde_data`, at `/persistent`), and overlays of the
//! two at `/usr`, `/etc` and `/opt`, which deepin's initramfs mounts.  It
//! isn't Fedora's ostree: nothing boots by a `boot/loader` entry, and the
//! ostree rules of bko-holt (`crate::ostree`) don't hold, so dump never takes
//! it for that (`is_deepin`, before `ostree::detect`, which
//! `/run/ostree-booted` and deepin's `ostree=auto` would both trigger).
//! The backup's tree is then the four filesystems as they are on disk: `/`
//! (Roota, its own all but empty `/usr`, `/etc` and `/var` included),
//! `/persistent`, `/boot` and the ESP at `/boot/efi`.  The overlays are
//! never in it, nor are `/var`, `/home`, `/root` and `/usr/local`, which
//! are `/persistent`'s directories bound elsewhere.
//!
//! What deepin keeps, from its own programs (deepin-immutable-ctl 1.0.46,
//! `deepin-immutable-mount-root` and the initramfs's `scripts/ostree`):
//!
//! - `/persistent/ostree/data/status.list`: a deployment id a line, the
//!   first the one GRUB's default entry boots; `key:value` lines among them
//!   (`expired:<id>`) name no deployment;
//! - `/persistent/ostree/data/<id>/config`: `upper=` and `lower=` (and
//!   `opt_upper=`, `opt_lower=` for `/opt`), each `default`,
//!   `default:<id>`, `none` or a layer's hash;
//! - `/persistent/ostree/data/<id>/checkout`, the deployment's own files,
//!   with the base deployment's id in `OSTREE_PARENT`;
//! - `/ostree/deploy/deepin/deploy/<base>`, that base, on Roota;
//! - `/persistent/overlay/data/<id>/{usr,etc,opt}-upper` and
//!   `/persistent/overlay/data/layer-<hash>/{usr,etc,opt}`;
//! - `merge_modification_flag` and `pending_clean_flag` beside `config`,
//!   and `var_upper_confirm_rollback_flag` beside the uppers: work the next
//!   boot does.
//!
//! Dump records this as `boot.deepin` and refuses a system in the middle of
//! a change, where the layers on disk aren't yet (or no longer) what any
//! boot mounts.  A deepin that is switched off is read the same way, by a
//! dump chrooted into what `source open` mounted, with the overlays made for
//! that dump alone (`crate::source::view`).

use crate::json::{Obj, Value};
use crate::osrel::OsRelease;
use crate::report::BackupSource;
use crate::sys::Sys;

/// os-release's ID.
pub const OS_ID: &str = "deepin";
/// The deployments, the default first.
pub const STATUS_LIST: &str = "/persistent/ostree/data/status.list";
/// Where each deployment's own directory is.
const DATA: &str = "/persistent/ostree/data";
/// Where the layers are.
const OVERLAY: &str = "/persistent/overlay/data";
/// The base deployments, on Roota.
pub const BASES: &str = "/ostree/deploy/deepin/deploy";
/// In a checkout: the base deployment it was made from.
const OSTREE_PARENT: &str = "usr/share/deepin-immutable-ctl/state/ostree-parent";
/// What the initramfs finds `/persistent` by (`PERSISTENT=UUID=...`).
pub const PERSISTENT_CONF: &str = "/usr/share/initramfs-tools/conf.d/persistent_uuid.conf";
/// deepin-immutable-writable's state, its switches (`SWITCHES`) under `conf`
/// (`{"version": 5, "conf": {"enable": false, "booted": false, ...}}`, QEMU
/// run 7).
const WRITABLE: &str = "/etc/deepin-immutable-ctl/writable.json";
/// `WRITABLE`'s switches: writable from the next boot on, and in this one.
const SWITCHES: [&str; 2] = ["enable", "booted"];
/// status.list as it was when the running system started, which deepin's
/// initramfs copies there at each start.
const BOOTED_LIST: &str = "/run/deepin-immutable-booted-status.list";
/// There while the system runs writable.
const WRITABLE_RUNNING: &str = "/run/deepin-immutable-writable/booted";
/// The program every deploy, merge, clean and undeploy runs in.
const CTL: &str = "deepin-immutable-ctl";
/// The directories deepin mounts an overlay at.
pub const OVERLAID: [&str; 3] = ["usr", "etc", "opt"];
/// `/`'s note in `storage.backup_sources`.
const ROOT_NOTE: &str = "deepin: / is the filesystem Roota as it is on disk (a non-recursive bind): its own /etc, /usr, /opt and /var, all but empty, never the overlays mounted there, whose layers are in /ostree and /persistent (docs/design/deepin.md)";

/// Whether os-release names deepin.  Any deepin: one without the immutable
/// system's files is refused (`read`), never taken for another kind.
pub fn is_deepin(os: Option<&OsRelease>) -> bool {
    os.and_then(|o| o.get("ID")) == Some(OS_ID)
}

/// Whether ID is one name under a directory: what deepin takes as a
/// deployment's id or a layer's hash, and no path.
pub fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.contains(|c: char| c != '.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// status.list's deployment ids, in its order: the plain lines (a
/// `key:value` line names none).
pub fn status_ids(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains(':'))
        .map(str::to_string)
        .collect()
}

/// KEY's value in a deployment's `config` (`key=value` lines, `#` comments),
/// the last one given.
fn setting(config: &str, key: &str) -> Option<String> {
    config
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().to_string())
        .rfind(|v| !v.is_empty())
}

/// A root's files, by their absolute paths in it: the running system's
/// (`Sys`), or an installed root mounted elsewhere (source open).
pub struct Tree<'a> {
    pub read: &'a dyn Fn(&str) -> Option<String>,
    pub is_dir: &'a dyn Fn(&str) -> bool,
}

/// One deployment as status.list names it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Deployment {
    pub id: String,
    /// The base deployment's id.
    pub base: String,
    /// `config`'s four settings, deepin's defaults filled in.
    pub upper: String,
    pub lower: String,
    pub opt_upper: String,
    pub opt_lower: String,
}

/// Whether a setting's VALUE is `default` or `default:<id>`, a deployment's
/// own directory.  A layer's name that starts so counts too, but deepin's
/// are hashes in hex.
fn is_default(value: &str) -> bool {
    value.starts_with("default")
}

impl Deployment {
    /// The deployment ID in TREE; Err says what isn't as deepin leaves it.
    pub fn read(tree: &Tree<'_>, id: &str) -> Result<Self, String> {
        // autorewritten
        if !safe_id(id) {
            return Err(format!(
                "{STATUS_LIST} names a deployment \"{}\", which is no deployment's id",
                id.escape_default()
            ));
        }
        let config_file = format!("{DATA}/{id}/config");
        let parent_file = format!("{DATA}/{id}/checkout/{OSTREE_PARENT}");
        let read = |file: &str| (tree.read)(file).ok_or_else(|| format!("{file} can't be read"));
        let config = read(&config_file)?;
        let parent = read(&parent_file)?;
        let base = parent.trim();
        if !safe_id(base) {
            return Err(format!(
                "{parent_file} holds \"{}\", which is no deployment's id",
                base.escape_default()
            ));
        }
        if !(tree.is_dir)(&format!("{BASES}/{base}/usr")) {
            return Err(format!(
                "its base deployment {BASES}/{base} isn't there, or has no usr"
            ));
        }

        let get =
            |key: &str, default: &str| setting(&config, key).unwrap_or_else(|| default.to_string());
        let upper = get("upper", "default");
        let lower = get("lower", "none");
        let d = Self {
            id: id.to_string(),
            base: base.to_string(),
            opt_upper: get("opt_upper", &upper),
            opt_lower: get("opt_lower", &lower),
            upper,
            lower,
        };
        for (key, value) in d.settings() {
            d.layer_dir(value)
                .map_err(|e| format!("{config_file}: {key}={value}: {e}"))?;
        }
        Ok(d)
    }

    /// `config`'s settings, each with its key.
    fn settings(&self) -> [(&'static str, &str); 4] {
        [
            ("upper", &self.upper),
            ("lower", &self.lower),
            ("opt_upper", &self.opt_upper),
            ("opt_lower", &self.opt_lower),
        ]
    }

    /// The directory a setting's VALUE names (`none`: none).
    fn layer_dir(&self, value: &str) -> Result<Option<String>, &'static str> {
        // autorewritten
        let deployment = match value {
            "none" => return Ok(None),
            "default" => Some(self.id.as_str()),
            _ => value.strip_prefix("default:"),
        };
        match deployment {
            Some(id) if safe_id(id) => Ok(Some(format!("{OVERLAY}/{id}"))),
            Some(_) => Err("not a deployment's id"),
            None if safe_id(value) => Ok(Some(format!("{OVERLAY}/layer-{value}"))),
            None => Err("not a layer's name"),
        }
    }

    /// The layers `config` names by their hash that aren't in TREE.  That's
    /// no damage by itself: a deploy only writes the hash, and the first
    /// boot of the deployment makes the directory, empty
    /// (deepin-immutable-mount-root's `mkdir -p`, for an upper and a lower
    /// one alike).  So every deepin's rollback deployment, which its first
    /// boot makes, lacks its upper until it is booted.  The running
    /// deployment has all of its.
    pub fn absent_layers(&self, tree: &Tree<'_>) -> Vec<String> {
        // autorewritten
        let mut absent = Vec::new();
        for (_, value) in self.settings() {
            if is_default(value) {
                continue;
            }
            if let Ok(Some(layer)) = self.layer_dir(value) {
                // Twice where /opt has no settings of its own.
                if !(tree.is_dir)(&layer) && !absent.contains(&layer) {
                    absent.push(layer);
                }
            }
        }
        absent
    }

    /// The directories of the overlay at DIR (`usr`, `etc` or `opt`) when
    /// this deployment runs, the upper first, those that are in TREE.
    pub fn stack(&self, tree: &Tree<'_>, dir: &str) -> Vec<String> {
        // autorewritten
        let settings = if dir == "opt" {
            [&self.opt_upper, &self.opt_lower]
        } else {
            [&self.upper, &self.lower]
        };
        let mut stack = Vec::new();
        for value in settings {
            if let Ok(Some(layer)) = self.layer_dir(value) {
                let suffix = if is_default(value) { "-upper" } else { "" };
                stack.push(format!("{layer}/{dir}{suffix}"));
            }
        }
        // An upper and a lower that are the same are one layer.
        stack.dedup();
        stack.push(format!("{DATA}/{}/checkout/{dir}", self.id));
        stack.push(format!("{BASES}/{}/{dir}", self.base));
        stack.retain(|path| (tree.is_dir)(path));
        stack
    }

    /// The work deepin's next boot or cleanup still has to do on it, in
    /// words, by the flag files EXISTS finds.
    fn pending(&self, exists: &dyn Fn(&str) -> bool) -> Vec<String> {
        // autorewritten
        [
            (
                DATA,
                "merge_modification_flag",
                "a merge of its modifications is pending",
            ),
            (DATA, "pending_clean_flag", "its cleanup is pending"),
            (
                OVERLAY,
                "var_upper_confirm_rollback_flag",
                "a confirmed rollback's /var is still to be merged",
            ),
        ]
        .into_iter()
        .map(|(under, flag, work)| (format!("{under}/{}/{flag}", self.id), work))
        .filter(|(file, _)| exists(file))
        .map(|(file, work)| format!("{work} ({file})"))
        .collect()
    }
}

/// The process ids whose program is deepin-immutable-ctl: a deploy, an
/// undeploy, a merge or the cleanup timer's run (it has no idle service).
fn ctl_jobs(sys: &Sys) -> Vec<String> {
    // autorewritten
    let runs_ctl = |pid: &str| {
        sys.read(&format!("/proc/{pid}/cmdline"))
            .is_some_and(|cmdline| {
                let argv0 = cmdline.split('\0').next().unwrap_or_default();
                argv0.rsplit('/').next() == Some(CTL)
            })
    };
    sys.list("/proc")
        .into_iter()
        .filter(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()))
        .filter(|name| runs_ctl(name))
        .collect()
}

/// The deployment the running system booted: GRUB's `BOOT_IMAGE` under
/// `/boot/immutable/<id>/` (true: by its own entry, a rollback), else
/// status.list's first, as deepin's `try_get_ostree` has it.  `AT_START` is
/// that list's ids when the system started (`BOOTED_LIST`): a deploy since
/// then has put its own first in the list of now (IDS), which only does
/// where the start's isn't there.
fn booted(cmdline: &str, at_start: &[String], ids: &[String]) -> Option<(String, bool)> {
    // autorewritten
    let by_entry = cmdline.split_whitespace().find_map(|word| {
        let image = word.strip_prefix("BOOT_IMAGE=/boot/immutable/")?;
        let (id, file) = image.split_once('/')?;
        file.starts_with("vmlinuz-").then_some(id)
    });
    match by_entry {
        Some(id) => Some((id.to_string(), true)),
        None => Some((at_start.first().or(ids.first())?.clone(), false)),
    }
}

/// Why writable mode is on, when it is.
fn writable(sys: &Sys) -> Option<String> {
    // autorewritten
    if sys.exists(WRITABLE_RUNNING) {
        return Some(format!("{WRITABLE_RUNNING} is there"));
    }
    if !sys.exists(WRITABLE) {
        return None;
    }
    match sys.read(WRITABLE) {
        Some(text) => writable_json(&text),
        None => Some(format!("{WRITABLE} can't be read, so it can't be told")),
    }
}

/// What `WRITABLE`'s text T has on, or why that can't be told: each switch is
/// looked for under `conf`, and beside it too, and one that is in neither
/// place as a true or false is never taken for off.
fn writable_json(t: &str) -> Option<String> {
    // autorewritten
    let Ok(v) = crate::json::parse(t) else {
        return Some(format!("{WRITABLE} isn't JSON, so it can't be told"));
    };
    let is = |switch: &str, on: bool| {
        [v.at(&["conf", switch]), v.get(switch)].contains(&Some(&Value::Bool(on)))
    };
    if let Some(k) = SWITCHES.iter().find(|k| is(k, true)) {
        return Some(format!("{WRITABLE} has \"{k}\": true"));
    }
    let untold = SWITCHES.iter().find(|k| !is(k, false))?;
    Some(format!(
        "{WRITABLE} has no \"{untold}\" that is true or false, so it can't be told"
    ))
}

/// What dump found (`boot.deepin`).
#[derive(Debug)]
pub struct Dump {
    pub json: Value,
}

/// deepin's part of the dump, when this is deepin.  SOURCES are the generic
/// backup sources (`/`, `/persistent`, `/boot` and the ESP), `UUID_OF` a
/// device's filesystem UUID.
pub fn read(
    sys: &Sys,
    os: Option<&OsRelease>,
    sources: &mut [BackupSource],
    uuid_of: &dyn Fn(&str) -> Option<String>,
) -> Option<Dump> {
    // autorewritten
    if !is_deepin(os) {
        return None;
    }
    let status = sys.read(STATUS_LIST);
    let persistent = sys.read(PERSISTENT_CONF);
    let (Some(status), Some(persistent)) = (&status, &persistent) else {
        let mut missing = Vec::new();
        if status.is_none() {
            missing.push(STATUS_LIST);
        }
        if persistent.is_none() {
            missing.push(PERSISTENT_CONF);
        }
        return Some(not_immutable(&missing));
    };

    for s in sources.iter_mut().filter(|s| s.path == "/") {
        s.note = Some(ROOT_NOTE.to_string());
    }
    let uuid_at = |path: &str| {
        let source = sources.iter().find(|s| s.path == path)?;
        uuid_of(source.device.as_deref()?)
    };
    let root_uuid = uuid_at("/");
    let data_uuid = uuid_at("/persistent");
    let persistent_uuid = uuid_named(persistent);
    let ids = status_ids(status);

    let mut refusals = Vec::new();
    refusals.extend(uuids_missing(root_uuid.as_deref(), data_uuid.as_deref()));
    refusals.extend(boot_unmounted(sources));
    refusals.extend(persistent_not_found(
        persistent_uuid.as_deref(),
        data_uuid.as_deref(),
    ));
    refusals.extend(being_changed(sys));
    if ids.is_empty() {
        refusals.push(format!("deepin: {STATUS_LIST} names no deployment"));
    }

    let running = running_deployment(sys, &ids);
    let tree = Tree {
        read: &|p| sys.read(p),
        is_dir: &|p| sys.is_dir(p),
    };
    let mut deployments = Vec::new();
    for id in &ids {
        match Deployment::read(&tree, id) {
            Err(e) => refusals.push(format!("deepin: deployment {id}: {e}")),
            Ok(d) => {
                let runs = running.as_ref().map(|(r, _)| r == id);
                refusals.extend(unfinished(sys, &tree, &d, runs == Some(true)));
                deployments.push(deployment_json(&tree, &d, runs));
            }
        }
    }
    if let (Some((running, by_entry)), Some(default)) = (&running, ids.first()) {
        if running != default {
            sys.warn(not_the_default(running, *by_entry, default));
        }
    }

    Some(Dump {
        json: Obj::new()
            .set("immutable", true)
            .set("root_uuid", root_uuid)
            .set("data_uuid", data_uuid)
            .set("persistent_uuid", persistent_uuid)
            .set("status_list", ids)
            .set("deployments", deployments)
            .set("refusals", refusals)
            .build(),
    })
}

/// The dump of a deepin without the immutable system's files MISSING: the
/// refusal alone.
fn not_immutable(missing: &[&str]) -> Dump {
    // autorewritten
    let refusal = format!(
        "this deepin isn't the immutable one ({} can't be read): bko-holt supports deepin 25 as its installer makes it, with /persistent and deepin-immutable-ctl's deployments (docs/design/deepin.md)",
        missing.join(" and ")
    );
    Dump {
        json: Obj::new()
            .set("immutable", false)
            .set("refusals", vec![refusal])
            .build(),
    }
}

/// The UUID that `PERSISTENT_CONF`'s text CONF finds `/persistent` by.
fn uuid_named(conf: &str) -> Option<String> {
    setting(conf, "PERSISTENT")?
        .trim_matches(['"', '\''])
        .strip_prefix("UUID=")
        .map(str::to_string)
}

/// The refusal where `/` (ROOT) or `/persistent` (DATA) has no UUID.
fn uuids_missing(root: Option<&str>, data: Option<&str>) -> Option<String> {
    // autorewritten
    let missing = match (root, data) {
        (Some(_), Some(_)) => return None,
        (None, None) => "filesystems at / and /persistent are",
        (None, Some(_)) => "filesystem at / is",
        (Some(_), None) => "filesystem at /persistent is",
    };
    Some(format!(
        "deepin: the {missing} not among the backup's sources with a UUID: /, /persistent and the /boot filesystem are what its boot needs (docs/design/deepin.md)"
    ))
}

/// A refusal for each of `/boot` and the ESP that isn't in SOURCES.
fn boot_unmounted(sources: &[BackupSource]) -> Vec<String> {
    // autorewritten
    ["/boot", "/boot/efi"]
        .into_iter()
        .filter(|p| !sources.iter().any(|s| s.path == *p))
        .map(|p| {
            format!(
                "deepin: nothing is mounted at {p}, where its UEFI install has a filesystem of its own: a backup would have none of its files; mount {p} and dump again (a BIOS install, with no /boot/efi, isn't supported yet)"
            )
        })
        .collect()
}

/// The refusal where `PERSISTENT_CONF` names another UUID (NAMED) than
/// `/persistent`'s (DATA; without one `uuids_missing` has refused already).
fn persistent_not_found(named: Option<&str>, data: Option<&str>) -> Option<String> {
    let data = data?;
    (named != Some(data)).then(|| {
        format!(
            "deepin: {PERSISTENT_CONF} names {}, not /persistent's UUID {data}: the next initramfs made wouldn't find it",
            named.unwrap_or("no UUID")
        )
    })
}

/// The refusals of a system that can change under the backup: writable, or
/// with deepin's own program at work.
fn being_changed(sys: &Sys) -> Vec<String> {
    // autorewritten
    let mut refusals = Vec::new();
    if let Some(why) = writable(sys) {
        refusals.push(format!(
            "deepin: the system is writable, or will be at the next boot ({why}), and bko-holt backs up the immutable system only: turn it off with `deepin-immutable-writable disable`, restart, and dump again"
        ));
    }
    let jobs = ctl_jobs(sys);
    if !jobs.is_empty() {
        refusals.push(format!(
            "deepin: {CTL} is running (pid {}): a deploy, an update or its cleanup is changing the layers; dump again when it's done",
            jobs.join(", ")
        ));
    }
    refusals
}

/// `booted` for the system the dump runs on; None in an opened source, where
/// no deployment runs.
fn running_deployment(sys: &Sys, ids: &[String]) -> Option<(String, bool)> {
    if sys.offline_source() {
        return None;
    }
    let cmdline = sys.read("/proc/cmdline").unwrap_or_default();
    let at_start = status_ids(&sys.read(BOOTED_LIST).unwrap_or_default());
    booted(&cmdline, &at_start, ids)
}

/// The refusals for the deployment D: the work still to be done on it and,
/// when it RUNS, its layers that aren't there (`absent_layers` says why
/// another deployment may lack them).
fn unfinished(sys: &Sys, tree: &Tree<'_>, d: &Deployment, runs: bool) -> Vec<String> {
    // autorewritten
    let id = &d.id;
    let mut refusals = Vec::new();
    for work in d.pending(&|f| sys.exists(f)) {
        refusals.push(format!(
            "deepin: deployment {id}: {work}: restart, let the system settle (deepin-immutable-cleanup.timer runs a few minutes after the start), and dump again"
        ));
    }
    if runs {
        for layer in d.absent_layers(tree) {
            refusals.push(format!(
                "deepin: deployment {id}, which is running: its layer {layer} isn't there, so what it holds wouldn't be in the backup"
            ));
        }
    }
    refusals
}

/// The deployment D in `boot.deepin`; RUNS is None where that can't be said.
fn deployment_json(tree: &Tree<'_>, d: &Deployment, runs: Option<bool>) -> Value {
    // autorewritten
    let layers: Vec<String> = OVERLAID
        .iter()
        .flat_map(|dir| d.stack(tree, dir))
        .filter(|p| p.starts_with(OVERLAY))
        .collect();
    Obj::new()
        .set("id", d.id.as_str())
        .set("base", d.base.as_str())
        .set("booted", runs)
        .set("upper", d.upper.as_str())
        .set("lower", d.lower.as_str())
        .set("opt_upper", d.opt_upper.as_str())
        .set("opt_lower", d.opt_lower.as_str())
        .set("layers", layers)
        .build()
}

/// The warning that the system runs RUNNING (`BY_ENTRY`: by its own GRUB
/// entry, `booted`), where a restored one would start DEFAULT.
fn not_the_default(running: &str, by_entry: bool, default: &str) -> String {
    // autorewritten
    if by_entry {
        format!(
            "deepin: this system runs the rollback deployment {running}, not GRUB's default ({default}): its /var shows changes the next ordinary start doesn't have; restart into the default entry before a backup you mean to keep"
        )
    } else {
        format!(
            "deepin: a deploy or an update since the last start made another deployment GRUB's default ({default}), and this system still runs {running}: a restored system would start the new one, which hasn't been tried, and the dump's versions and packages are the running one's; restart before a backup you mean to keep"
        )
    }
}

/// The type of the LUKS2 token deepin's installer imports for the keyslot of
/// the passphrase typed into it.  Unlike systemd-cryptenroll's or clevis's
/// it marks no machine-made key: deepin's askpass asks without it, and the
/// typed passphrase opens the slot with or without it (docs/design/deepin.md).
pub const TOKEN: &str = "usec-full-crypt";

/// What dump says of the LUKS2 container deepin's installer makes
/// (`LUKS`, its devices; KEPT, those whose header this dump kept): its
/// passphrase, volume key and token can come back only with the header (the
/// key derivation's kind and cost do without it, load's
/// `luks_passphrase_keyslot`).
pub fn header_note(sys: &Sys, luks: &[String], kept: &[String]) {
    let without: Vec<&str> = luks
        .iter()
        .filter(|d| !kept.contains(d))
        .map(String::as_str)
        .collect();
    if !without.is_empty() {
        sys.warn(format!(
            "deepin: the LUKS2 header of {} isn't kept: load would make a new container, with a new volume key, a passphrase given then and no token (its installer's {TOKEN} token would be gone). `bko-holt dump{}` keeps it, so the restored disk opens with the same passphrase in the same way",
            without.join(", "),
            without
                .iter()
                .map(|d| format!(" --keep-luks-header {d}"))
                .collect::<String>()
        ));
    }
    let with: Vec<String> = luks
        .iter()
        .filter(|d| kept.contains(d))
        .map(|d| format!("--key-file {d}=FILE"))
        .collect();
    if !with.is_empty() {
        sys.warn(format!(
            "deepin: a kept LUKS2 header is a file of its own: keep it with this dump (load looks beside the layout, or in its --luks-header-dir). load doesn't ask for the passphrase that opens it, the one deepin asks for at its start: it needs {}, FILE holding the passphrase with no newline at its end",
            with.join(" and ")
        ));
    }
}

/// BOOT (the dump's boot section) with `boot.deepin` in it.
pub fn add_to_boot(mut boot: Value, d: Option<&Dump>) -> Value {
    if let Some(d) = d {
        boot.put("deepin", d.json.clone());
    }
    boot
}

/// Why a dump can't be used, when it's deepin's and refused.
pub fn refusal(v: &Value) -> Option<String> {
    let r: Vec<&str> = v
        .at(&["boot", "deepin", "refusals"])
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (!r.is_empty()).then(|| r.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID0: &str = "09d731ac2630ab9a03bc35dc245413e639c5b4db38e75457255ed8e732e5f53d.0";
    const ID1: &str = "9f257cf21f77f976d69c8cc45ff9a292868410c8ee2556e16f0806ec682551f0.0";

    #[test]
    fn ids() {
        for ok in [ID0, "a769c2cac15c142a", "a_b-c.1"] {
            assert!(safe_id(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a/b", "a b", "a:b", "a\\b", "$(x)", "a\n"] {
            assert!(!safe_id(bad), "{bad:?}");
        }
        assert_eq!(
            status_ids(&format!("{ID0}\n\nexpired:{ID1}\n {ID1} \n")),
            [ID0, ID1]
        );
    }

    #[test]
    fn settings() {
        let c = "# upper=x\nupper = a769c2cac15c142a \nlower=default\nopt_upper=\n";
        assert_eq!(setting(c, "upper").as_deref(), Some("a769c2cac15c142a"));
        assert_eq!(setting(c, "lower").as_deref(), Some("default"));
        assert_eq!(setting(c, "opt_upper"), None);
        assert_eq!(setting(c, "opt_lower"), None);
    }

    /// `writable.json`: run 7's shape, the same switches at the top level,
    /// and what tells nothing, which is never "off".
    #[test]
    fn writable_switches() {
        let json = |enable: &str, booted: &str| {
            format!(
                "{{\n    \"version\": 5,\n    \"conf\": {{\n        \"enable\": {enable},\n        \"booted\": {booted},\n        \"whitelist\": []\n    }}\n}}"
            )
        };
        assert_eq!(writable_json(&json("false", "false")), None);
        assert_eq!(writable_json("{\"enable\":false,\"booted\":false}"), None);
        for (t, want) in [
            (json("true", "false"), "has \"enable\": true"),
            (json("false", "true"), "has \"booted\": true"),
            (
                "{\"enable\":true,\"booted\":false}".into(),
                "has \"enable\": true",
            ),
            (
                "{\"enable\":true,\"conf\":{\"enable\":false,\"booted\":false}}".into(),
                "has \"enable\": true",
            ),
            (json("\"true\"", "false"), "has no \"enable\""),
            (json("false", "null"), "has no \"booted\""),
            ("{\"version\":5,\"conf\":null}".into(), "has no \"enable\""),
            ("[]".into(), "has no \"enable\""),
            (String::new(), "isn't JSON"),
            (json("false", "false")[..60].into(), "isn't JSON"),
        ] {
            let e = writable_json(&t).unwrap_or_else(|| panic!("{t}: not told"));
            assert!(e.contains(want), "{t}: {e}");
        }
    }

    #[test]
    fn which_deployment_runs() {
        let ids = [ID0.to_string(), ID1.to_string()];
        assert_eq!(
            booted(
                "BOOT_IMAGE=/boot/vmlinuz-6.18.56 root=UUID=x ostree=auto",
                &[],
                &ids
            ),
            Some((ID0.to_string(), false))
        );
        // A deploy since the start: the list of then, not of now.
        assert_eq!(
            booted("BOOT_IMAGE=/boot/vmlinuz-6.18.56", &ids[1..], &ids),
            Some((ID1.to_string(), false))
        );
        assert_eq!(
            booted(
                &format!("BOOT_IMAGE=/boot/immutable/{ID1}/vmlinuz-6.18.56 ostree=auto"),
                &ids,
                &ids
            ),
            Some((ID1.to_string(), true))
        );
        assert_eq!(booted("", &[], &[]), None);
    }

    /// A tree of the files FILES and the directories DIRS.
    fn with_tree<R>(
        files: &[(String, String)],
        dirs: &[String],
        f: impl FnOnce(&Tree<'_>) -> R,
    ) -> R {
        f(&Tree {
            read: &|p| files.iter().find(|(n, _)| n == p).map(|(_, t)| t.clone()),
            is_dir: &|p| dirs.iter().any(|d| d == p),
        })
    }

    /// Run 6's two deployments (docs/design/deepin.md): the default on the
    /// layer its first boot's merge made, over its own uppers; the rollback
    /// one on that layer alone.
    #[test]
    fn stacks() {
        let base = "8ce136004ec55186c3da1bf2122cbdc81e97b91a28f663656604a59565338bcb.1";
        let layer = "/persistent/overlay/data/layer-a769c2cac15c142a";
        let files = [
            (
                format!("{DATA}/{ID0}/config"),
                "upper=a769c2cac15c142a\nlower=default\n".to_string(),
            ),
            (
                format!("{DATA}/{ID0}/checkout/{OSTREE_PARENT}"),
                format!("{base}\n"),
            ),
        ];
        let mut dirs = vec![layer.to_string()];
        for d in OVERLAID {
            dirs.push(format!("{layer}/{d}"));
            dirs.push(format!("{OVERLAY}/{ID0}/{d}-upper"));
            dirs.push(format!("{DATA}/{ID0}/checkout/{d}"));
            dirs.push(format!("{BASES}/{base}/{d}"));
        }
        with_tree(&files, &dirs, |t| {
            let d = Deployment::read(t, ID0).unwrap();
            assert_eq!(d.base, base);
            assert_eq!(
                (d.opt_upper.as_str(), d.opt_lower.as_str()),
                ("a769c2cac15c142a", "default")
            );
            assert_eq!(
                d.stack(t, "usr"),
                [
                    format!("{layer}/usr"),
                    format!("{OVERLAY}/{ID0}/usr-upper"),
                    format!("{DATA}/{ID0}/checkout/usr"),
                    format!("{BASES}/{base}/usr"),
                ]
            );
            assert_eq!(d.stack(t, "opt").len(), 4);
            // Flags.
            assert!(d.pending(&|_| false).is_empty());
            assert_eq!(d.pending(&|_| true).len(), 3);
            // The other deployment has no config here.
            assert!(
                Deployment::read(t, ID1)
                    .unwrap_err()
                    .contains("config can't be read")
            );
            assert!(Deployment::read(t, "../x").is_err());
        });
        // Its layer not made yet (it has never been booted): read, the
        // layer told once and in no stack.
        with_tree(&files, &dirs, |t| {
            assert!(
                Deployment::read(t, ID0)
                    .unwrap()
                    .absent_layers(t)
                    .is_empty()
            );
        });
        let unbooted: Vec<String> = dirs
            .iter()
            .filter(|d| !d.starts_with(layer))
            .cloned()
            .collect();
        with_tree(&files, &unbooted, |t| {
            let d = Deployment::read(t, ID0).unwrap();
            assert_eq!(d.absent_layers(t), [layer]);
            assert_eq!(
                d.stack(t, "usr").first(),
                Some(&format!("{OVERLAY}/{ID0}/usr-upper"))
            );
        });
        // Its base gone: not as deepin leaves it.
        let no_base: Vec<String> = dirs
            .iter()
            .filter(|d| !d.starts_with(BASES))
            .cloned()
            .collect();
        with_tree(&files, &no_base, |t| {
            let e = Deployment::read(t, ID0).unwrap_err();
            assert!(e.contains("base deployment"), "{e}");
        });
        // A setting that leads out of the layers.
        let mut bad = files.clone();
        bad[0].1 = "upper=../../etc\n".into();
        with_tree(&bad, &dirs, |t| {
            assert!(Deployment::read(t, ID0).is_err());
        });
    }
}
