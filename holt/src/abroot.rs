//! `ABRoot` (Vanilla OS 2 and 3): how to tell a system runs it, and what the
//! dump records of its two roots and their boot setup (boot.abroot).
//! docs/design/vanillaos.md has the layout: two btrfs roots on LVM thin
//! LVs (labels `vos-a` and `vos-b`, partLabelA and partLabelB in
//! abroot.json), a linear `init` LV (label thinInitVolume, `vos-init`)
//! with both roots' kernels, initramfs and GRUB configs, an ext4 /boot with
//! a static master grub.cfg whose literal `set default=0|1` picks the
//! root, and /var on its own VG.  The running `/` is the present root,
//! read-only, with an overlay on /etc; the other root ("future", `ABRoot`'s
//! word) and `init` aren't mounted at all.  dump mounts each of those two
//! read-only in its run directory to read it, and unmounts it at once (as
//! `ABRoot` itself mounts them only while it works), and lists both in
//! `storage.backup_sources` at `ABRoot`'s own mount points (`/part-future`,
//! `/boot/init`) with the read-only mount a backup must make there.
//!
//! `ABRoot` finds every filesystem by its label (first match in lsblk), so
//! the dump does too.

use crate::json::{Obj, Value};
use crate::report::{BackupSource, MountHint};
use crate::sys::{RUN_DIR, RoMountWords, Sys, safe_name};

/// abroot.json: the image's, then /etc's, merged (viper's `MergeInConfig`:
/// a key in the later file wins).
pub(crate) const CONFIGS: [&str; 2] = ["/usr/share/abroot/abroot.json", "/etc/abroot/abroot.json"];
/// The master GRUB config on `vos-boot`, installed once and swapped with
/// grub.cfg.future by each upgrade.
pub(crate) const GRUB_CFG: &str = "/boot/grub/grub.cfg";
pub(crate) const KARGS: &str = "/etc/abroot/kargs";
/// There while `abroot upgrade` (or `abroot pkg`) runs.
pub(crate) const LOCK: &str = "/run/abroot/operation.lock";
/// Where `ABRoot` mounts `init` and the future root itself, and where the
/// backup tree has them.
pub(crate) const INIT_AT: &str = "/boot/init";
pub(crate) const FUTURE_AT: &str = "/part-future";

/// The merged abroot.json, keys as written, the later file's last.
pub(crate) struct Config {
    keys: Vec<(String, Value)>,
    pub files: Vec<&'static str>,
}

impl Config {
    /// A key's value: viper matches keys whatever their case, and the last
    /// one read wins (the installer's /etc copy repeats the image's keys,
    /// `thinProvisioning: false` first and `true` after).
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.keys
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    /// A string key, None when missing or empty.
    pub(crate) fn str(&self, key: &str) -> Option<String> {
        let s = self.get(key)?.as_str()?;
        (!s.is_empty()).then(|| s.to_string())
    }

    /// thinProvisioning, as viper's `GetBool` reads it.
    pub(crate) fn thin(&self) -> bool {
        match self.get("thinProvisioning") {
            Some(Value::Bool(b)) => *b,
            Some(Value::Str(s)) => matches!(s.to_ascii_lowercase().as_str(), "true" | "1" | "t"),
            _ => false,
        }
    }
}

/// abroot.json on the running root, when there is one: the marker of an
/// `ABRoot` system (os-release says `vanilla`, but `ABRoot` is what matters).
pub(crate) fn config(sys: &Sys) -> Option<Config> {
    // autorewritten
    let mut keys = Vec::new();
    let mut files = Vec::new();
    for f in CONFIGS {
        let Some(text) = sys.read(f) else { continue };
        files.push(f);
        match crate::json::parse(&text) {
            Ok(Value::Obj(kv)) => keys.extend(kv),
            _ => sys.warn(format!(
                "ABRoot: {f} isn't a JSON object; its keys are left out of boot.abroot.config"
            )),
        }
    }
    (!files.is_empty()).then_some(Config { keys, files })
}

/// The options of a read-only mount of a filesystem of type TY that
/// replays no log (`crate::rolog::clean_options`): ext3/ext4 `noload`,
/// btrfs `rescue=nologreplay`, XFS `norecovery,nouuid`; other types plain
/// ro.  They never write the source disk (`ro` alone replays a dirty log
/// into it), but on a filesystem that wasn't cleanly unmounted they read
/// stale state, leaving out what is only in the log: so they are right for
/// a clean log only.  dump's own mounts ask the log first and replay a
/// dirty one into a throwaway snapshot (`crate::rolog::with_ro_mount`);
/// `backup_sources` gives these options with `bko-holt ro-mount`, which
/// does the same when the backup mounts (`crate::rolog::hint_command`).
pub(crate) fn ro_options(ty: &str) -> String {
    crate::rolog::clean_options(ty).to_string()
}

/// Warnings of a section (boot.abroot, boot.steamos) with their codes
/// (`warnings` and `warning_codes`, in the same order), as boot.tinyhat
/// has: today only `crate::rolog::FS_LOG`.
#[derive(Default)]
pub(crate) struct Coded(std::cell::RefCell<Vec<(&'static str, String)>>);

impl Coded {
    /// MSG, coded CODE: in the dump's warnings and the section's.
    pub(crate) fn warn(&self, sys: &Sys, code: &'static str, msg: String) {
        sys.warn(msg.clone());
        let mut said = self.0.borrow_mut();
        if !said.iter().any(|(_, m)| *m == msg) {
            said.push((code, msg));
        }
    }

    /// The section's `warnings`.
    pub(crate) fn warnings(&self) -> Vec<String> {
        self.0.borrow().iter().map(|(_, m)| m.clone()).collect()
    }

    /// The section's `warning_codes`, in the same order.
    pub(crate) fn codes(&self) -> Vec<&'static str> {
        self.0.borrow().iter().map(|(c, _)| *c).collect()
    }
}

/// A filesystem the dump found, with its label: `ABRoot`'s way of finding
/// its roots, `init` and /var.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fs {
    /// The kernel name (dm-4).
    pub dev: String,
    pub label: String,
    pub uuid: Option<String>,
    pub fstype: Option<String>,
    pub dm_name: Option<String>,
    /// Where the running system mounts it, `/` first.
    pub mounted_at: Option<String>,
}

impl Fs {
    /// The node to mount it by.
    pub(crate) fn node(&self) -> String {
        match &self.dm_name {
            Some(n) => format!("/dev/mapper/{n}"),
            None => format!("/dev/{}", self.dev),
        }
    }

    fn json(&self) -> Obj {
        Obj::new()
            .set("label", self.label.as_str())
            .set("device", self.dev.as_str())
            .set("uuid", self.uuid.clone())
            .set("fstype", self.fstype.clone())
            .set("dm_name", self.dm_name.clone())
            .set("mounted_at", self.mounted_at.clone())
    }
}

/// F(BASE) with FS readable at BASE: where the running system mounts it,
/// else a read-only mount of dump's own (unless `MAY_MOUNT` is false: an
/// upgrade is running), removed after, which reads its current state and
/// writes nothing (`crate::rolog`).  None when it can't be read (not root,
/// or the mount failed: said; its log needs a replay and no snapshot can
/// take it: said in SAID, coded `fs_log`).
fn with_mounted<R>(
    sys: &Sys,
    fs: &Fs,
    may_mount: bool,
    said: &Coded,
    f: impl FnOnce(&str) -> R,
) -> Option<R> {
    // autorewritten
    if let Some(at) = &fs.mounted_at {
        return Some(f(at));
    }
    let ty = fs.fstype.as_deref()?;
    let (label, dev, node) = (&fs.label, &fs.dev, fs.node());
    // The label goes into a path of dump's run directory ('+' isn't safe there).
    if !may_mount || !sys.privileged || !safe_name(label, b"-_.") {
        return None;
    }
    // dump's own read-only mount: `/run/bko-holt/abroot-LABEL`.
    let at = format!("{RUN_DIR}/abroot-{label}");
    let words = RoMountWords {
        cant_make: format!("ABRoot: can't make {at} to read {label} ({dev})"),
        mount_failed: format!(
            "ABRoot: a read-only mount of {label} ({node}) at {at} failed, so boot.abroot doesn't say what it holds"
        ),
        still_mounted: format!(
            "ABRoot: {label} is still mounted read-only at {at}; `umount {at}` when this dump is done"
        ),
    };
    match crate::rolog::with_ro_mount(sys, ty, &node, dev, &at, &words, f) {
        Ok(read) => read,
        Err(why) => {
            let msg = format!("ABRoot: {label} ({dev}): {why}");
            said.warn(sys, crate::rolog::FS_LOG, msg);
            None
        }
    }
}

/// One menuentry of the master grub.cfg.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Entry {
    pub title: String,
    pub class: Option<String>,
    /// Its `set root=` (`(lvm/vos--root-init)`).
    pub root: Option<String>,
    /// Its `configfile` path (`/vos-a/abroot.cfg`).
    pub configfile: Option<String>,
}

impl Entry {
    /// The entry that a `menuentry REST` line begins.  Its title: what the
    /// double quotes hold, else the first word.
    fn begun(rest: &str) -> Self {
        // autorewritten
        let quoted = rest
            .trim_start()
            .strip_prefix('"')
            .and_then(|r| r.split_once('"'));
        let mut words = rest.split_whitespace();
        Self {
            title: match quoted {
                Some((title, _)) => title.to_string(),
                None => words.clone().next().map(unquote).unwrap_or_default(),
            },
            class: words
                .find(|w| *w == "--class")
                .and_then(|_| words.next())
                .map(unquote),
            ..Self::default()
        }
    }

    /// The root label the entry leads to: the first directory of its
    /// configfile, in `init`.
    pub(crate) fn label(&self) -> Option<String> {
        let path = strip_device(self.configfile.as_deref()?);
        let (dir, rest) = path.trim_start_matches('/').split_once('/')?;
        (!dir.is_empty() && !rest.is_empty()).then(|| dir.to_string())
    }
}

/// A GRUB path without its `(device)` prefix.
pub(crate) fn strip_device(p: &str) -> &str {
    match p.strip_prefix('(').and_then(|r| r.split_once(')')) {
        Some((_, rest)) => rest,
        None => p,
    }
}

/// S without the spaces around it, then without the quotes around that.
fn unquote(s: &str) -> String {
    s.trim().trim_matches('"').trim_matches('\'').to_string()
}

/// The master grub.cfg: its `set default=` (the first) and its menuentries.
pub(crate) fn parse_master(text: &str) -> (Option<String>, Vec<Entry>) {
    // autorewritten
    let mut default = None;
    let mut entries: Vec<Entry> = Vec::new();
    // Whether the line is in the last entry's block.
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("menuentry ") {
            entries.push(Entry::begun(rest));
            inside = true;
        } else if line.starts_with('}') {
            inside = false;
        } else if let Some(entry) = entries.last_mut().filter(|_| inside) {
            if let Some(v) = line.strip_prefix("set root=") {
                entry.root = Some(unquote(v));
            } else if let Some(v) = line.strip_prefix("configfile ") {
                entry.configfile = Some(unquote(v));
            }
        } else if default.is_none() {
            default = line.strip_prefix("set default=").map(unquote);
        }
    }
    (default, entries)
}

/// What a root's `init/LABEL/abroot.cfg` says about LABEL's boot: the
/// first `linux` line whose kernel is in /LABEL/ (`/vos-b/vmlinuz-K`, or
/// `(lvm/vos--root-init)/vos-a/vmlinuz-K`), its `root=`, the first `initrd`
/// line after it, and the UUID of the last `search --fs-uuid` before it in
/// the same block (an upgrade's abroot.cfg is grub-mkconfig's whole output,
/// whose `00_header` can `search --fs-uuid` for its font first; the
/// installer's names `(lvm/vos--root-init)` and has no search).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RootCfg {
    pub linux: Option<String>,
    pub kernel: Option<String>,
    pub initrd: Option<String>,
    pub root: Option<String>,
    pub search_uuid: Option<String>,
}

pub(crate) fn parse_abroot_cfg(text: &str, label: &str) -> RootCfg {
    // autorewritten
    let mut c = RootCfg::default();
    let in_label = format!("/{label}/");
    // The UUID of the block's last `search`, if that was by UUID.
    let mut search = None;
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            ["menuentry" | "submenu" | "}", ..] => search = None,
            ["search", ref args @ ..] => {
                let by_uuid = args.contains(&"--fs-uuid") || args.contains(&"-u");
                search = args
                    .last()
                    .filter(|last| by_uuid && !last.starts_with('-'))
                    .copied();
            }
            ["linux", kernel, ref options @ ..]
                if c.linux.is_none() && strip_device(kernel).starts_with(&in_label) =>
            {
                c.linux = Some(line.trim().to_string());
                c.kernel = Some(kernel.to_string());
                c.root = options
                    .iter()
                    .find_map(|o| o.strip_prefix("root="))
                    .map(str::to_string);
                c.search_uuid = search.map(str::to_string);
            }
            ["initrd", initrd, ..] if c.linux.is_some() && c.initrd.is_none() => {
                c.initrd = Some(initrd.to_string());
            }
            _ => {}
        }
    }
    c
}

/// boot.abroot and what goes with it in the rest of the dump.
pub(crate) struct Dump {
    pub json: Value,
    /// The entries `storage.backup_sources` gets: `/boot/init` and
    /// `/part-future`, unless something already mounts them there.
    pub sources: Vec<BackupSource>,
    /// The note the `/` entry gets.
    pub root_note: String,
    /// boot.kernels.installed's entries for the kernels in `init`.
    pub kernels: Vec<Value>,
    /// The allocation profiles of each btrfs root dump mounted
    /// itself (the future root): sysfs has them only while it is mounted,
    /// so storage.btrfs takes them from here (`crate::report::btrfs_json`),
    /// and load's mkfs.btrfs gets -d/-m as for any btrfs.
    pub btrfs_profiles: Vec<crate::report::Record>,
}

/// The note for the `/` entry of `backup_sources`.
const ROOT_NOTE: &str = "ABRoot's present root: its /etc is an overlay (upper /var/lib/abroot/etc/LABEL), so read / through a non-recursive bind mount (mount --bind / DIR) to back up the raw lower /etc, the tree load restores";
/// The note for the entries of `init` and the future root.
const HINT_NOTE: &str = "not mounted on the running system: a backup mounts it read-only here as `mount` says (its `command`, `bko-holt ro-mount`, for an XFS, ext3, ext4 or btrfs: the options alone read stale files if it wasn't cleanly unmounted), reads it, and unmounts it";

/// One root's directory in `init`.
struct InitDir {
    label: String,
    kernels: Vec<Kernel>,
    json: Value,
}

/// A `vmlinuz-VERSION` in a root's directory in `init`.
struct Kernel {
    version: String,
    vmlinuz_bytes: Option<u64>,
    initrd_bytes: Option<u64>,
    /// Whether its `config-VERSION` is there.
    config: bool,
}

/// What `init/LABEL/` holds, read at BASE (init's mount): its files, the
/// kernels, abroot.cfg.
fn init_dir(sys: &Sys, base: &str, label: &str) -> InitDir {
    // autorewritten
    let dir = format!("{base}/{label}");
    let files = sys.list(&dir);
    let kernels: Vec<Kernel> = files
        .iter()
        .filter_map(|file| file.strip_prefix("vmlinuz-"))
        .map(|version| Kernel {
            version: version.to_string(),
            vmlinuz_bytes: sys.file_size(&format!("{dir}/vmlinuz-{version}")),
            initrd_bytes: sys.file_size(&format!("{dir}/initrd.img-{version}")),
            config: sys.is_file(&format!("{dir}/config-{version}")),
        })
        .collect();
    let versions: Vec<&str> = kernels.iter().map(|k| k.version.as_str()).collect();
    let abroot_cfg = sys.read(&format!("{dir}/abroot.cfg")).map(|text| {
        let cfg = parse_abroot_cfg(&text, label);
        Obj::new()
            .set("linux", cfg.linux)
            .set("kernel", cfg.kernel)
            .set("initrd", cfg.initrd)
            .set("root", cfg.root)
            .set("search_uuid", cfg.search_uuid)
    });
    let json = Obj::new()
        .set("exists", sys.is_dir(&dir))
        .set("files", files)
        .set("kernels", versions)
        .set("abroot_cfg", abroot_cfg)
        .build();
    InitDir {
        label: label.to_string(),
        kernels,
        json,
    }
}

/// What a root's own filesystem says of it.
struct RootState {
    /// /abimage.abr, `ABRoot`'s record of the image extracted into it.
    abimage: Value,
    /// No usr/: a fresh install's other root.
    empty: bool,
}

/// The state of the root mounted at BASE.
fn root_state(sys: &Sys, base: &str) -> RootState {
    // autorewritten
    let base = base.trim_end_matches('/');
    let abimage = sys.read(&format!("{base}/abimage.abr")).map(|text| {
        let Ok(image) = crate::json::parse(&text) else {
            return Obj::new().set("unparsed", true);
        };
        Obj::new()
            .set("digest", image.get_str("digest"))
            .set("timestamp", image.get_str("timestamp"))
            .set("image", image.get_str("image"))
    });
    RootState {
        abimage: abimage.into(),
        empty: !sys.exists(&format!("{base}/usr")),
    }
}

/// The allocation profiles of FS, a btrfs root mounted by dump itself, from
/// sysfs: to be read while the mount is there.
fn profiles_of_own_mount(sys: &Sys, fs: &Fs) -> Option<crate::report::Record> {
    // autorewritten
    if fs.mounted_at.is_some() || fs.fstype.as_deref() != Some("btrfs") {
        return None;
    }
    let uuid = fs.uuid.as_deref()?;
    Some(crate::report::Record {
        uuid: uuid.to_string(),
        dev: fs.dev.clone(),
        value: crate::report::btrfs_allocation(sys, uuid)?,
    })
}

/// boot.kernels.installed's entry for KERNEL of the root LABEL.  RUNNING is
/// the running kernel's version.
fn kernel_json(
    sys: &Sys,
    kernel: &Kernel,
    label: &str,
    is_present: bool,
    running: Option<&str>,
) -> Value {
    // autorewritten
    let version = kernel.version.as_str();
    // A kernel's modules are in its own root: `/` for the present one, the
    // read-only mount (gone by now) for the other, where this is null.
    let modules_installed = is_present.then(|| {
        sys.is_dir(&format!("/usr/lib/modules/{version}"))
            || sys.is_dir(&format!("/lib/modules/{version}"))
    });
    Obj::new()
        .set("version", version)
        .set("dir", format!("{INIT_AT}/{label}"))
        .set("root_label", label)
        .set("vmlinuz_bytes", kernel.vmlinuz_bytes)
        .set("initrd_bytes", kernel.initrd_bytes)
        .set("config", kernel.config)
        .set("running", is_present && running == Some(version))
        .set("modules_installed", modules_installed)
        .build()
}

/// boot.abroot.config: abroot.json's keys that matter to a restore.
fn config_json(cfg: &Config) -> Obj {
    // autorewritten
    let mut json = Obj::new();
    for key in [
        "partLabelA",
        "partLabelB",
        "partLabelVar",
        "partLabelBoot",
        "partLabelEfi",
        "PartCryptVar",
        "thinInitVolume",
    ] {
        json.put(key, cfg.str(key));
    }
    json.set("thinProvisioning", cfg.thin())
        .set("files", cfg.files.clone())
}

/// boot.abroot.grub: the master grub.cfg, whose text is TEXT.
fn grub_json(sys: &Sys, text: &str) -> Obj {
    // autorewritten
    let (default, entries) = parse_master(text);
    let default_label = default
        .as_deref()
        .and_then(|number| entries.get(number.parse::<usize>().ok()?))
        .and_then(Entry::label);
    let entries: Vec<Obj> = entries
        .into_iter()
        .map(|entry| {
            let label = entry.label();
            Obj::new()
                .set("title", entry.title)
                .set("class", entry.class)
                .set("root", entry.root)
                .set("configfile", entry.configfile)
                .set("label", label)
        })
        .collect();
    Obj::new()
        .set("file", GRUB_CFG)
        .set("default", default)
        .set("default_label", default_label)
        .set("entries", entries)
        .set("future_cfg", sys.is_file(&format!("{GRUB_CFG}.future")))
}

/// The `backup_sources` entry of FS at PATH, where `ABRoot` mounts it, with
/// the read-only mount a backup makes there.  None when the running system
/// mounts FS already.
fn unmounted_source(path: &str, fs: &Fs) -> Option<BackupSource> {
    // autorewritten
    if fs.mounted_at.is_some() {
        return None;
    }
    let fstype = fs.fstype.clone().unwrap_or_default();
    let node = fs.node();
    Some(BackupSource {
        path: path.to_string(),
        from: None,
        device: Some(fs.dev.clone()),
        fstype: fstype.clone(),
        source: node.clone(),
        subvol: None,
        mount: Some(MountHint {
            options: ro_options(&fstype),
            command: crate::rolog::hint_command(&fstype, &node, path),
            device: node,
            fstype,
        }),
        note: Some(HINT_NOTE.to_string()),
    })
}

/// boot.abroot for a running `ABRoot` system.  FSS are the filesystems the
/// dump found, with their labels and mounts.
pub(crate) fn read(sys: &Sys, cfg: &Config, fss: &[Fs]) -> Dump {
    // autorewritten
    let labelled = |label: &str| fss.iter().find(|fs| fs.label == label);
    let init = cfg.str("thinInitVolume").and_then(|l| labelled(&l));
    let var = cfg.str("partLabelVar").and_then(|l| labelled(&l));
    let labels: Vec<String> = ["partLabelA", "partLabelB"]
        .iter()
        .filter_map(|key| cfg.str(key))
        .collect();
    let present = labels
        .iter()
        .find(|l| labelled(l).is_some_and(|fs| fs.mounted_at.as_deref() == Some("/")));
    let future = present.and_then(|present| labels.iter().find(|l| *l != present));

    let osrelease = sys.read_trim("/proc/sys/kernel/osrelease");
    let running = osrelease.as_deref();
    // An upgrade running (its lock, looked at before any mount): dump makes
    // no mounts of its own, so that `abroot upgrade` doesn't find the init
    // LV or the other root busy; the plan refuses such a dump anyway.
    let locked = sys.exists(LOCK);
    if locked {
        sys.warn_refused(format!("ABRoot: {LOCK} is there (an abroot upgrade or pkg is running): the init LV and the other root weren't mounted to read them, and load refuses this dump; dump again once it has finished"), None);
    }
    let grub = sys.read(GRUB_CFG).map(|text| grub_json(sys, &text));

    // Both roots' directories in init, from one mount.
    let said = Coded::default();
    let init_dirs: Option<Vec<InitDir>> = init.and_then(|fs| {
        with_mounted(sys, fs, !locked, &said, |base| {
            labels.iter().map(|l| init_dir(sys, base, l)).collect()
        })
    });

    // Each root's own state, read where it's mounted (`/`) or by dump.
    let mut roots = Vec::new();
    let mut kernels = Vec::new();
    let mut btrfs_profiles = Vec::new();
    for label in &labels {
        let fs = labelled(label);
        let is_present = present == Some(label);
        let state = fs.and_then(|fs| {
            with_mounted(sys, fs, !locked, &said, |base| {
                btrfs_profiles.extend(profiles_of_own_mount(sys, fs));
                root_state(sys, base)
            })
        });
        let dir = init_dirs.iter().flatten().find(|dir| dir.label == *label);
        for kernel in dir.iter().flat_map(|dir| &dir.kernels) {
            kernels.push(kernel_json(sys, kernel, label, is_present, running));
        }
        let not_found = || Obj::new().set("label", label).set("device", Value::Null);
        roots.push(
            fs.map_or_else(not_found, Fs::json)
                .set("present", is_present)
                .set("read", state.is_some())
                .set("abimage", state.as_ref().map(|s| s.abimage.clone()))
                .set("empty", state.as_ref().map(|s| s.empty))
                .set("init", dir.map(|dir| dir.json.clone())),
        );
    }

    let two_roots = matches!(&labels[..], [a, b]
        if a != b && labelled(a).is_some() && labelled(b).is_some());
    let thin_two_roots = cfg.thin() && init.is_some() && two_roots;
    let v1_system = sys.is_dir("/.system");
    if !thin_two_roots || v1_system {
        sys.warn_refused("ABRoot: this isn't the layout bko-holt load restores (ABRoot v2 with thinProvisioning, its init volume, and two roots by the labels in abroot.json): load refuses this dump", None);
    }
    let json = Obj::new()
        .set("config", config_json(cfg))
        .set("thin_two_roots", thin_two_roots)
        .set("v1_system", v1_system)
        .set("present", present)
        .set("future", future)
        .set("grub", grub)
        .set(
            "init",
            init.map(|fs| fs.json().set("read", init_dirs.is_some())),
        )
        .set("var", var.map(Fs::json))
        .set("roots", roots)
        .set("kargs", sys.read_trim(KARGS))
        .set("operation_lock", locked)
        // Whether dump left its own read-only mounts out (the lock).
        .set("mounts_skipped", locked)
        .set("warnings", said.warnings())
        .set("warning_codes", said.codes())
        .build();

    let future = future.and_then(|l| labelled(l));
    let sources = [(INIT_AT, init), (FUTURE_AT, future)]
        .into_iter()
        .filter_map(|(path, fs)| unmounted_source(path, fs?))
        .collect();
    Dump {
        json,
        sources,
        root_note: ROOT_NOTE.to_string(),
        kernels,
        btrfs_profiles,
    }
}

/// BOOT (the dump's boot section) with boot.abroot in it and the init
/// LV's kernels in boot.kernels.installed.
pub(crate) fn add_to_boot(mut boot: Value, d: Option<&Dump>) -> Value {
    // autorewritten
    let Some(dump) = d else { return boot };
    let installed = boot.at_mut(&["kernels", "installed"]);
    if let Some(installed) = installed.and_then(Value::as_array_mut) {
        installed.extend_from_slice(&dump.kernels);
    }
    // boot has no abroot of its own (dump adds it here, once), so it goes
    // at the end.
    boot.put("abroot", dump.json.clone());
    boot
}

/// The installer's master grub.cfg, for other modules' tests.
#[cfg(test)]
pub(crate) fn tests_master() -> &'static str {
    tests::MASTER
}

/// The `00_header` an upgrade's abroot.cfg begins with, for other modules' tests.
#[cfg(test)]
pub(crate) fn tests_upgrade_header() -> &'static str {
    tests::UPGRADE_HEADER
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// Vanilla's installer's master grub.cfg (vanilla-installer's
    /// processor.py, _`BOOT_GRUB_CFG`), its header cut short.
    pub(crate) const MASTER: &str = r#"set default=0
set timeout=5

### BEGIN /etc/grub.d/00_header ###
if [ -s $prefix/grubenv ]; then
  set have_grubenv=true
  load_env
fi
function savedefault {
  if [ -z "${boot_once}" ]; then
    saved_entry="${chosen}"
    save_env saved_entry
  fi
}
if [ "${recordfail}" = 1 ] ; then
  set timeout=30
else
  set timeout=5
fi
### END /etc/grub.d/00_header ###

# AUTO GENERATED BY ABROOT
menuentry "Current State (A)" --class abroot-a {
    set root=(lvm/vos--root-init)
    configfile "/vos-a/abroot.cfg"
}

menuentry "Previous State (B)" --class abroot-b {
    set root=(lvm/vos--root-init)
    configfile "/vos-b/abroot.cfg"
}
# END - AUTO GENERATED BY ABROOT
"#;

    /// grub-mkconfig's `00_header` as an upgrade's abroot.cfg begins: a
    /// font search of / by UUID, which isn't the init LV.
    pub(crate) const UPGRADE_HEADER: &str = r#"### BEGIN /etc/grub.d/00_header ###
if [ -s $prefix/grubenv ]; then
  load_env
fi
function load_video {
  insmod all_video
}
if [ x$feature_default_font_path = xy ] ; then
   font=unicode
else
insmod part_gpt
insmod btrfs
search --no-floppy --fs-uuid --set=root c0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf
    font="/usr/share/grub/unicode.pf2"
fi
### END /etc/grub.d/00_header ###
"#;

    /// The abroot.json of an installed system.
    const THIN: &str = r#"{"partLabelA": "vos-a", "partLabelB": "vos-b", "partLabelVar": "vos-var", "thinProvisioning": true, "thinInitVolume": "vos-init"}"#;

    fn sys(t: &Tree, privileged: bool, runner: FakeRunner) -> Sys {
        Sys::new(t.root(), Box::new(runner), privileged)
    }

    /// The config of a system whose only abroot.json is JSON.
    fn config_of(json: &str) -> Config {
        let t = Tree::new("abroot-json");
        t.file(CONFIGS[0], json);
        config(&sys(&t, false, FakeRunner::default())).unwrap()
    }

    /// An LV with a filesystem.
    fn lv(dev: &str, label: &str, ty: &str, dm: &str, at: Option<&str>) -> Fs {
        Fs {
            dev: dev.into(),
            label: label.into(),
            uuid: Some(format!("{label}-uuid")),
            fstype: Some(ty.into()),
            dm_name: Some(dm.into()),
            mounted_at: at.map(str::to_string),
        }
    }

    /// Vanilla's filesystems by label, running from vos-a.
    fn lvs() -> [Fs; 4] {
        [
            lv("dm-0", "vos-init", "ext4", "vos--root-init", None),
            lv("dm-4", "vos-a", "btrfs", "vos--root-root--a", Some("/")),
            lv("dm-5", "vos-b", "btrfs", "vos--root-root--b", None),
            lv("dm-7", "vos-var", "btrfs", "vos--var-var", Some("/var")),
        ]
    }

    /// The running root, vos-a, that goes with `lvs`.
    fn present_root(tag: &str) -> Tree {
        let t = Tree::new(tag);
        t.file(CONFIGS[0], THIN)
            .file("/abimage.abr", r#"{"digest":"sha256:aa","timestamp":"2026-11-10T00:00:00Z","image":"ghcr.io/vanilla-os/gnome:main"}"#)
            .file("/usr/lib/modules/6.17.8-amd64/modules.dep", "")
            .file(GRUB_CFG, MASTER);
        t
    }

    /// `read` with the tree's own abroot.json.
    fn dump(s: &Sys, fss: &[Fs]) -> Dump {
        read(s, &config(s).unwrap(), fss)
    }

    /// What the log checks of init and vos-b say.
    fn logs(init: &str, b: &str) -> FakeRunner {
        FakeRunner::default()
            .with("dumpe2fs -h /dev/mapper/vos--root-init", init)
            .with(
                "btrfs inspect-internal dump-super /dev/mapper/vos--root-root--b",
                b,
            )
    }

    /// Both cleanly unmounted.
    fn clean_logs() -> FakeRunner {
        logs(
            crate::rolog::samples::EXT_CLEAN,
            &crate::rolog::samples::btrfs("vos-b-uuid", 0, 1),
        )
    }

    /// V's compact JSON at each path (`roots/0/empty`).
    #[track_caller]
    fn assert_json(v: &Value, expected: &[(&str, &str)]) {
        for (path, json) in expected {
            let steps: Vec<&str> = path.split('/').collect();
            let found = v.at(&steps).map(Value::compact);
            assert_eq!(found.as_deref(), Some(*json), "{path}");
        }
    }

    fn keys(v: Option<&Value>) -> String {
        let pairs = v.and_then(Value::as_object).unwrap();
        let keys: Vec<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
        keys.join(" ")
    }

    fn source_paths(d: &Dump) -> Vec<&str> {
        d.sources.iter().map(|s| s.path.as_str()).collect()
    }

    /// The installer's /etc/abroot/abroot.json is the image's with its last
    /// line cut and keys appended: thinProvisioning twice, the later wins,
    /// as in viper.  Keys match whatever their case.
    #[test]
    fn config_merges_last_wins() {
        // autorewritten
        let t = Tree::new("abroot-config");
        let s = sys(&t, false, FakeRunner::default());
        let keys = r#"{
  "partLabelVar": "vos-var",
  "partLabelA": "vos-a",
  "partLabelB": "vos-b",
  "PartCryptVar": "/dev/mapper/vos--var-var",
  "thinProvisioning": false,
  "thinInitVolume": """#;
        t.file(CONFIGS[0], format!("{keys}\n}}\n"));
        let c = config(&s).unwrap();
        assert!(!c.thin());
        assert_eq!(c.str("thinInitVolume"), None);
        assert_eq!(c.files, [CONFIGS[0]]);
        let appended = r#"
  "PartCryptVar": "/dev/mapper/vos--var-var",
  "thinProvisioning": true,
    "thinInitVolume": "vos-init"
}
"#;
        t.file(CONFIGS[1], format!("{keys},{appended}"));
        let c = config(&s).unwrap();
        assert!(c.thin());
        assert_eq!(c.str("thininitvolume").as_deref(), Some("vos-init"));
        assert_eq!(c.str("partLabelA").as_deref(), Some("vos-a"));
        assert_eq!(c.files, CONFIGS);
        assert!(s.warnings().is_empty());
        // Not a JSON object: said, and the other file's keys still count.
        for not_object in ["not json", "[]"] {
            let s = sys(&t, false, FakeRunner::default());
            t.file(CONFIGS[1], not_object);
            let c = config(&s).unwrap();
            assert!(!c.thin());
            assert_eq!(c.str("partLabelB").as_deref(), Some("vos-b"));
            assert_eq!(c.files, CONFIGS);
            assert_eq!(
                s.warnings(),
                [
                    "ABRoot: /etc/abroot/abroot.json isn't a JSON object; its keys are left out of boot.abroot.config"
                ]
            );
        }
        let none = Tree::new("abroot-none");
        assert!(config(&sys(&none, false, FakeRunner::default())).is_none());
    }

    /// A later value wins whatever it is: an empty one takes the key away.
    #[test]
    fn config_later_nothing_wins() {
        for later in ["null", "\"\"", "7"] {
            let c = config_of(&format!(
                r#"{{"partLabelA": "vos-a", "PARTLABELA": {later}}}"#
            ));
            assert_eq!(c.get("partLabelA").unwrap().compact(), later);
            assert_eq!(c.str("partLabelA"), None);
        }
    }

    #[test]
    fn thin_as_viper_reads_it() {
        let thin = |v: &str| config_of(&format!(r#"{{"thinProvisioning": {v}}}"#)).thin();
        for yes in ["true", r#""true""#, r#""TRUE""#, r#""1""#, r#""t""#] {
            assert!(thin(yes), "{yes}");
        }
        for no in ["false", r#""false""#, r#"" true""#, r#""yes""#, "1", "null"] {
            assert!(!thin(no), "{no}");
        }
        assert!(!config_of("{}").thin());
    }

    #[test]
    fn ro_options_by_type() {
        for (ty, options) in [
            ("ext4", "ro,noload,nodev,nosuid,noexec"),
            ("btrfs", "ro,rescue=nologreplay,nodev,nosuid,noexec"),
            ("xfs", "ro,norecovery,nouuid,nodev,nosuid,noexec"),
            ("vfat", "ro,nodev,nosuid,noexec"),
        ] {
            assert_eq!(ro_options(ty), options, "{ty}");
        }
    }

    /// A message said twice is in the section once, with its first code.
    #[test]
    fn coded_warnings_once() {
        // autorewritten
        let t = Tree::new("abroot-coded");
        let s = sys(&t, false, FakeRunner::default());
        let said = Coded::default();
        said.warn(&s, "one", "first".into());
        said.warn(&s, "two", "second".into());
        said.warn(&s, "three", "first".into());
        assert_eq!(said.warnings(), ["first", "second"]);
        assert_eq!(said.codes(), ["one", "two"]);
        assert_eq!(s.warnings(), ["first", "second"]);
    }

    #[test]
    fn nodes() {
        let mut fs = lv("dm-0", "vos-init", "ext4", "vos--root-init", None);
        assert_eq!(fs.node(), "/dev/mapper/vos--root-init");
        fs.dm_name = None;
        assert_eq!(fs.node(), "/dev/dm-0");
    }

    /// A filesystem mounted already is read there, whoever asks; one that
    /// dump can't or mustn't mount is left alone, and nothing is said.
    #[test]
    fn mounts_only_what_it_may() {
        // autorewritten
        let t = Tree::new("abroot-may");
        let run = |fs: &Fs, may_mount: bool, privileged: bool| {
            let runner = clean_logs();
            let calls = runner.calls.clone();
            let s = sys(&t, privileged, runner);
            let base = with_mounted(&s, fs, may_mount, &Coded::default(), str::to_string);
            assert!(calls.borrow().is_empty() && s.warnings().is_empty());
            base
        };
        let [init, ..] = lvs();
        let mounted = Fs {
            mounted_at: Some("/boot/init".into()),
            fstype: None,
            label: "a b".into(),
            ..init.clone()
        };
        assert_eq!(run(&mounted, false, false).as_deref(), Some("/boot/init"));
        assert_eq!(run(&init, false, true), None);
        assert_eq!(run(&init, true, false), None);
        let no_type = Fs {
            fstype: None,
            ..init.clone()
        };
        assert_eq!(run(&no_type, true, true), None);
        for label in ["vos+init", "../init", "vos init", ""] {
            let unsafe_label = Fs {
                label: label.into(),
                ..init.clone()
            };
            assert_eq!(run(&unsafe_label, true, true), None, "{label}");
        }
    }

    /// What dump says when its own mount goes wrong.
    #[test]
    fn mount_failures_are_said() {
        // autorewritten
        const AT: &str = "/run/bko-holt/abroot-vos-init";
        let t = Tree::new("abroot-words");
        let [init, ..] = lvs();
        let run = |runner: FakeRunner| {
            let s = sys(&t, true, runner);
            let base = with_mounted(&s, &init, true, &Coded::default(), str::to_string);
            (base, s.warnings().join("\n"))
        };
        assert_eq!(
            run(clean_logs()),
            (
                None,
                format!(
                    "ABRoot: a read-only mount of vos-init (/dev/mapper/vos--root-init) at {AT} failed, so boot.abroot doesn't say what it holds"
                )
            )
        );
        let mount = format!(
            "mount -t ext4 -o {} /dev/mapper/vos--root-init {AT}",
            ro_options("ext4")
        );
        assert_eq!(
            run(clean_logs().with(&mount, "")),
            (
                Some(AT.into()),
                format!(
                    "ABRoot: vos-init is still mounted read-only at {AT}; `umount {AT}` when this dump is done"
                )
            )
        );
        std::fs::remove_dir(t.p(AT)).unwrap();
        t.file(AT, "in the way");
        let (base, warning) = run(clean_logs());
        assert_eq!(base, None);
        let cant_make = format!("ABRoot: can't make {AT} to read vos-init (dm-0): ");
        assert!(warning.starts_with(&cant_make), "{warning}");
    }

    #[test]
    fn master_grub_cfg() {
        // autorewritten
        let entry = |title: &str, class: &str, configfile: &str| Entry {
            title: title.into(),
            class: Some(class.into()),
            root: Some("(lvm/vos--root-init)".into()),
            configfile: Some(configfile.into()),
        };
        let (default, entries) = parse_master(MASTER);
        assert_eq!(default.as_deref(), Some("0"));
        assert_eq!(
            entries,
            [
                entry("Current State (A)", "abroot-a", "/vos-a/abroot.cfg"),
                entry("Previous State (B)", "abroot-b", "/vos-b/abroot.cfg"),
            ]
        );
        // An upgrade's swap: default=1, the titles traded.
        let (default, entries) = parse_master(
            &MASTER
                .replace("default=0", "default=1")
                .replace("Current State (A)", "Previous State (A)")
                .replace("Previous State (B)", "Current State (B)"),
        );
        assert_eq!(default.as_deref(), Some("1"));
        assert_eq!(entries[1].title, "Current State (B)");
    }

    #[test]
    fn master_first_default_last_settings() {
        // autorewritten
        let (default, entries) = parse_master(
            r#"
# set default=5
menuentry "a" {
    set default=6
    set root=(hd0)
    set root='(hd1)'
    configfile /old/abroot.cfg
    # configfile /comment/abroot.cfg
    configfile /a/abroot.cfg
}
set root=(hd2)
configfile /outside/abroot.cfg
set default="1"
set default=2
"#,
        );
        assert_eq!(default.as_deref(), Some("1"));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].root.as_deref(), Some("(hd1)"));
        assert_eq!(entries[0].configfile.as_deref(), Some("/a/abroot.cfg"));
        // The first counts even when empty.
        let (default, _) = parse_master("set default=\nset default=1\n");
        assert_eq!(default.as_deref(), Some(""));
    }

    #[test]
    fn menuentry_titles_and_classes() {
        // autorewritten
        for (line, title, class) in [
            (r#"menuentry "A b" --class "x" {"#, "A b", Some("x")),
            // Only a title in double quotes can have spaces.
            ("menuentry 'B b' {", "B", None),
            ("menuentry C --class x --class y {", "C", Some("x")),
            (r#"menuentry "open {"#, "open", None),
            ("  menuentry   D   --class", "D", None),
        ] {
            let (_, entries) = parse_master(line);
            assert_eq!(entries.len(), 1, "{line}");
            assert_eq!(entries[0].title, title, "{line}");
            assert_eq!(entries[0].class.as_deref(), class, "{line}");
        }
        assert_eq!(
            parse_master("menuentry\nmenuentry\t\"a\" {\n"),
            (None, vec![])
        );
    }

    #[test]
    fn labels_of_entries() {
        // autorewritten
        for (configfile, label) in [
            ("/vos-a/abroot.cfg", Some("vos-a")),
            ("(lvm/vos--root-init)/vos-b/abroot.cfg", Some("vos-b")),
            ("//vos-a/sub/abroot.cfg", Some("vos-a")),
            ("vos-a/abroot.cfg", Some("vos-a")),
            ("/abroot.cfg", None),
            ("/vos-a/", None),
            ("", None),
        ] {
            let entry = Entry {
                configfile: Some(configfile.into()),
                ..Entry::default()
            };
            assert_eq!(entry.label().as_deref(), label, "{configfile}");
        }
        assert_eq!(Entry::default().label(), None);
    }

    #[test]
    fn devices_stripped() {
        for (path, stripped) in [
            ("(lvm/x)/vos-a/vmlinuz-6", "/vos-a/vmlinuz-6"),
            ("/vos-a/vmlinuz-6", "/vos-a/vmlinuz-6"),
            ("(a)(b)/c", "(b)/c"),
            ("(lvm/x/vos-a", "(lvm/x/vos-a"),
        ] {
            assert_eq!(strip_device(path), stripped);
        }
    }

    #[test]
    fn root_cfgs() {
        // autorewritten
        // The installer's (processor.py's _ROOT_GRUB_CFG).
        let linux = "linux   (lvm/vos--root-init)/vos-a/vmlinuz-6.17.8-amd64 root=UUID=b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf quiet splash bgrt_disable $vt_handoff lsm=integrity";
        let installers = format!(
            "insmod gzio\ninsmod part_gpt\ninsmod ext2\n{linux}\ninitrd  (lvm/vos--root-init)/vos-a/initrd.img-6.17.8-amd64\n"
        );
        assert_eq!(
            parse_abroot_cfg(&installers, "vos-a"),
            RootCfg {
                linux: Some(linux.into()),
                kernel: Some("(lvm/vos--root-init)/vos-a/vmlinuz-6.17.8-amd64".into()),
                initrd: Some("(lvm/vos--root-init)/vos-a/initrd.img-6.17.8-amd64".into()),
                root: Some("UUID=b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf".into()),
                search_uuid: None,
            }
        );
        // An upgrade's (core/grub.go's template inside grub-mkconfig's output).
        // Its 00_header searches for the font's filesystem first, and a
        // stray linux line of another label (memtest, a leftover) comes
        // before: neither counts.
        let upgrades = format!(
            "{UPGRADE_HEADER}  linux   /vos-a/vmlinuz-old root=UUID=x\n### BEGIN /etc/grub.d/10_linux ###\n  search --no-floppy --fs-uuid --set=root 20111213-1415-1617-1819-1a1b1c1d1e1f\n  linux   /vos-b/vmlinuz-6.18.1-amd64 root=/dev/mapper/vos--root-root--b quiet splash\n  initrd  /vos-b/initrd.img-6.18.1-amd64\n"
        );
        assert_eq!(
            parse_abroot_cfg(&upgrades, "vos-b"),
            RootCfg {
                linux: Some("linux   /vos-b/vmlinuz-6.18.1-amd64 root=/dev/mapper/vos--root-root--b quiet splash".into()),
                kernel: Some("/vos-b/vmlinuz-6.18.1-amd64".into()),
                initrd: Some("/vos-b/initrd.img-6.18.1-amd64".into()),
                root: Some("/dev/mapper/vos--root-root--b".into()),
                search_uuid: Some("20111213-1415-1617-1819-1a1b1c1d1e1f".into()),
            }
        );
        // No linux line of the label's own.
        for text in [
            "",
            "linux /vos-b/vmlinuz-6 root=x\ninitrd /vos-a/i\n",
            "linux16 /vos-a/memtest\nlinux\n",
            "linux /vos-ab/vmlinuz-6\n",
        ] {
            assert_eq!(
                parse_abroot_cfg(text, "vos-a"),
                RootCfg::default(),
                "{text}"
            );
        }
    }

    /// The first linux line of the label, and the first initrd after it.
    #[test]
    fn root_cfg_first_wins() {
        // autorewritten
        let c = parse_abroot_cfg(
            "initrd /a/early\nlinux /a/k1 ro root=x root=y\ninitrd\ninitrd /a/i1 /a/ucode\nsearch --fs-uuid 1111\nlinux /a/k2 root=z\ninitrd /a/i2\n",
            "a",
        );
        assert_eq!(
            c,
            RootCfg {
                linux: Some("linux /a/k1 ro root=x root=y".into()),
                kernel: Some("/a/k1".into()),
                initrd: Some("/a/i1".into()),
                root: Some("x".into()),
                search_uuid: None,
            }
        );
    }

    /// Which `search` a linux line goes by: the last before it in its block.
    #[test]
    fn root_cfg_searches() {
        // autorewritten
        for (before, uuid) in [
            ("search --fs-uuid --set=root 1111", Some("1111")),
            ("search -u 1111", Some("1111")),
            ("search -u 1111\nsearch --fs-uuid 2222", Some("2222")),
            // A search that names no UUID last, or none at all.
            ("search -u 1111\nsearch --fs-uuid 2222 --set=root", None),
            ("search -u 1111\nsearch --label vos-init", None),
            ("search -u 1111\nsearch", None),
            // One doesn't reach past its block.
            ("menuentry m {\n search --fs-uuid --set=root 1111\n}", None),
            ("search -u 1111\nmenuentry m {", None),
            ("search -u 1111\nsubmenu m {", None),
            ("search -u 1111\nif x\nfi", Some("1111")),
        ] {
            let text = format!("{before}\nlinux /vos-a/vmlinuz-6 root=UUID=x\n");
            let c = parse_abroot_cfg(&text, "vos-a");
            assert_eq!(c.kernel.as_deref(), Some("/vos-a/vmlinuz-6"));
            assert_eq!(c.search_uuid.as_deref(), uuid, "{before}");
        }
    }

    /// An upgrade is running: no mount of dump's own is tried, though it's
    /// root (the runner answers none: a try would warn that it failed).
    /// init and the other root are unread, both still in `backup_sources`
    /// with their mounts.
    #[test]
    fn locked_mounts_nothing() {
        // autorewritten
        let t = present_root("abroot-locked");
        t.file(LOCK, "");
        let s = sys(&t, true, FakeRunner::default());
        let d = dump(&s, &lvs());
        assert_json(
            &d.json,
            &[
                ("present", r#""vos-a""#),
                ("future", r#""vos-b""#),
                ("thin_two_roots", "true"),
                ("operation_lock", "true"),
                ("mounts_skipped", "true"),
                ("grub/default_label", r#""vos-a""#),
                ("init/read", "false"),
                ("roots/0/read", "true"),
                ("roots/0/abimage/digest", r#""sha256:aa""#),
                ("roots/0/empty", "false"),
                ("roots/1/read", "false"),
                ("roots/1/abimage", "null"),
                ("roots/1/empty", "null"),
                ("roots/1/init", "null"),
            ],
        );
        assert!(d.kernels.is_empty() && d.btrfs_profiles.is_empty());
        assert_eq!(d.root_note, ROOT_NOTE);
        let w = s.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].starts_with("ABRoot: /run/abroot/operation.lock is there"),
            "{w:?}"
        );

        let source = |path: &str, dev: &str, node: &str, ty: &str, options: &str| BackupSource {
            path: path.into(),
            from: None,
            device: Some(dev.into()),
            fstype: ty.into(),
            source: node.into(),
            subvol: None,
            mount: Some(MountHint {
                device: node.into(),
                fstype: ty.into(),
                options: options.into(),
                // Asks the log when the backup mounts.
                command: Some(["bko-holt", "ro-mount", node, path].map(Into::into).into()),
            }),
            note: Some(HINT_NOTE.into()),
        };
        assert_eq!(
            d.sources,
            [
                source(
                    "/boot/init",
                    "dm-0",
                    "/dev/mapper/vos--root-init",
                    "ext4",
                    "ro,noload,nodev,nosuid,noexec",
                ),
                source(
                    "/part-future",
                    "dm-5",
                    "/dev/mapper/vos--root-root--b",
                    "btrfs",
                    "ro,rescue=nologreplay,nodev,nosuid,noexec",
                ),
            ]
        );
    }

    /// Without the lock, dump does mount them, both cleanly unmounted (here
    /// the mounts fail): init first.
    #[test]
    fn unlocked_tries_to_mount() {
        // autorewritten
        let t = present_root("abroot-unlocked");
        let s = sys(&t, true, clean_logs());
        let d = dump(&s, &lvs());
        assert_json(
            &d.json,
            &[
                ("operation_lock", "false"),
                ("mounts_skipped", "false"),
                ("init/read", "false"),
                ("warnings", "[]"),
                ("warning_codes", "[]"),
            ],
        );
        let w = s.warnings();
        assert!(
            w.len() == 2
                && w[0].contains("a read-only mount of vos-init")
                && w[1].contains("a read-only mount of vos-b"),
            "{w:?}"
        );
    }

    /// Neither cleanly unmounted, and no snapshot to replay them into (no
    /// dmsetup): neither mounted nor read, each said with its code; still in
    /// `backup_sources`, whose command asks again at the backup.
    #[test]
    fn dirty_logs_stay_unread() {
        // autorewritten
        let t = present_root("abroot-dirty");
        let runner = logs(
            crate::rolog::samples::EXT_DIRTY,
            &crate::rolog::samples::btrfs("vos-b-uuid", 30_490_624, 1),
        )
        .with("blockdev --getsz /dev/mapper/vos--root-init", "16384\n")
        .with("blockdev --getsz /dev/mapper/vos--root-root--b", "16384\n")
        .without("dmsetup");
        let s = sys(&t, true, runner);
        let d = dump(&s, &lvs());
        assert_json(
            &d.json,
            &[
                ("init/read", "false"),
                ("roots/1/read", "false"),
                ("warning_codes", r#"["fs_log","fs_log"]"#),
            ],
        );
        let w = s.warnings();
        assert_eq!(d.json.get("warnings"), Some(&Value::from(w.clone())));
        assert!(
            w.len() == 2
                && w[0].starts_with("ABRoot: vos-init (dm-0): /dev/mapper/vos--root-init: its journal (or orphan list) needs recovery")
                && w[1].starts_with("ABRoot: vos-b (dm-5): /dev/mapper/vos--root-root--b: its log tree needs replaying")
                && w.iter().all(|w| w.contains("no dmsetup")),
            "{w:?}"
        );
        assert_eq!(source_paths(&d), [INIT_AT, FUTURE_AT]);
    }

    /// The mounts work: the kernels of both roots' directories in init, and
    /// the other root's state and btrfs profiles.
    #[test]
    fn reads_through_its_own_mounts() {
        // autorewritten
        const INIT: &str = "/run/bko-holt/abroot-vos-init";
        const B: &str = "/run/bko-holt/abroot-vos-b";
        let t = present_root("abroot-mounts");
        t.file("/proc/sys/kernel/osrelease", "6.17\n")
            .file(KARGS, " quiet splash\n")
            .file(&format!("{GRUB_CFG}.future"), "")
            .dir("/usr/lib/modules/6.17")
            .dir("/lib/modules/6.16")
            .file(&format!("{INIT}/vos-a/vmlinuz-6.15"), "1")
            .file(&format!("{INIT}/vos-a/vmlinuz-6.16"), "22")
            .file(&format!("{INIT}/vos-a/vmlinuz-6.17"), "333")
            .file(&format!("{INIT}/vos-a/initrd.img-6.17"), "55555")
            .file(&format!("{INIT}/vos-a/config-6.17"), "")
            .file(
                &format!("{INIT}/vos-a/abroot.cfg"),
                "search -u 1111\nlinux /vos-a/vmlinuz-6.17 root=x\ninitrd /vos-a/i\n",
            )
            .file(&format!("{INIT}/vos-b/vmlinuz-6.17"), "333")
            .file(&format!("{B}/abimage.abr"), r#"{"digest":"sha256:bb"}"#)
            .dir("/sys/fs/btrfs/vos-a-uuid/allocation/data/single")
            .dir("/sys/fs/btrfs/vos-b-uuid/allocation/data/dup");
        let mut runner = clean_logs();
        for (ty, node, at) in [
            ("ext4", "vos--root-init", INIT),
            ("btrfs", "vos--root-root--b", B),
        ] {
            let options = ro_options(ty);
            runner = runner
                .with(
                    &format!("mount -t {ty} -o {options} /dev/mapper/{node} {at}"),
                    "",
                )
                .with(&format!("umount {at}"), "");
        }
        let calls = runner.calls.clone();
        let s = sys(&t, true, runner);
        let d = dump(&s, &lvs());
        assert_eq!(s.warnings(), Vec::<String>::new());
        // init is mounted once for both roots.
        let mounts = calls
            .borrow()
            .iter()
            .filter(|c| c.starts_with("mount "))
            .count();
        assert_eq!(mounts, 2);
        assert_json(
            &d.json,
            &[
                ("init/read", "true"),
                ("grub/future_cfg", "true"),
                ("kargs", r#""quiet splash""#),
                (
                    "var",
                    r#"{"label":"vos-var","device":"dm-7","uuid":"vos-var-uuid","fstype":"btrfs","dm_name":"vos--var-var","mounted_at":"/var"}"#,
                ),
                (
                    "roots/0/init",
                    r#"{"exists":true,"files":["abroot.cfg","config-6.17","initrd.img-6.17","vmlinuz-6.15","vmlinuz-6.16","vmlinuz-6.17"],"kernels":["6.15","6.16","6.17"],"abroot_cfg":{"linux":"linux /vos-a/vmlinuz-6.17 root=x","kernel":"/vos-a/vmlinuz-6.17","initrd":"/vos-a/i","root":"x","search_uuid":"1111"}}"#,
                ),
                (
                    "roots/1/init",
                    r#"{"exists":true,"files":["vmlinuz-6.17"],"kernels":["6.17"],"abroot_cfg":null}"#,
                ),
                ("roots/1/read", "true"),
                (
                    "roots/1/abimage",
                    r#"{"digest":"sha256:bb","timestamp":null,"image":null}"#,
                ),
                ("roots/1/empty", "true"),
            ],
        );
        // Only the present root's kernels run, and have modules to look for.
        let kernels: Vec<String> = d.kernels.iter().map(Value::compact).collect();
        assert_eq!(
            kernels,
            [
                r#"{"version":"6.15","dir":"/boot/init/vos-a","root_label":"vos-a","vmlinuz_bytes":1,"initrd_bytes":null,"config":false,"running":false,"modules_installed":false}"#,
                r#"{"version":"6.16","dir":"/boot/init/vos-a","root_label":"vos-a","vmlinuz_bytes":2,"initrd_bytes":null,"config":false,"running":false,"modules_installed":true}"#,
                r#"{"version":"6.17","dir":"/boot/init/vos-a","root_label":"vos-a","vmlinuz_bytes":3,"initrd_bytes":5,"config":true,"running":true,"modules_installed":true}"#,
                r#"{"version":"6.17","dir":"/boot/init/vos-b","root_label":"vos-b","vmlinuz_bytes":3,"initrd_bytes":null,"config":false,"running":false,"modules_installed":null}"#,
            ]
        );
        // Not vos-a's profiles: it's mounted, so sysfs has them anyway.
        assert_eq!(d.btrfs_profiles.len(), 1);
        let p = &d.btrfs_profiles[0];
        assert_eq!((p.uuid.as_str(), p.dev.as_str()), ("vos-b-uuid", "dm-5"));
        assert_json(&p.value, &[("data", r#"["dup"]"#)]);
        assert_eq!(source_paths(&d), [INIT_AT, FUTURE_AT]);
    }

    /// The JSON's keys, in their order.
    #[test]
    fn json_keys() {
        // autorewritten
        let t = present_root("abroot-keys");
        let d = dump(&sys(&t, false, FakeRunner::default()), &lvs());
        for (path, expected) in [
            (
                &[][..],
                "config thin_two_roots v1_system present future grub init var roots kargs operation_lock mounts_skipped warnings warning_codes",
            ),
            (
                &["config"],
                "partLabelA partLabelB partLabelVar partLabelBoot partLabelEfi PartCryptVar thinInitVolume thinProvisioning files",
            ),
            (&["grub"], "file default default_label entries future_cfg"),
            (
                &["grub", "entries", "0"],
                "title class root configfile label",
            ),
            (
                &["init"],
                "label device uuid fstype dm_name mounted_at read",
            ),
            (
                &["roots", "0"],
                "label device uuid fstype dm_name mounted_at present read abimage empty init",
            ),
        ] {
            assert_eq!(keys(d.json.at(path)), expected);
        }
    }

    /// What `ABRoot` mounts itself (during an upgrade) is read there, by any
    /// user, and isn't in `backup_sources`.
    #[test]
    fn already_mounted_is_read_there() {
        // autorewritten
        let t = present_root("abroot-mounted");
        t.file("/part-future/abimage.abr", r#"{"digest":"sha256:bb"}"#)
            .file("/part-future/usr/x", "")
            .file("/boot/init/vos-b/vmlinuz-6.18", "")
            .file(LOCK, "");
        let s = sys(&t, false, FakeRunner::default());
        let mut fss = lvs();
        fss[2].mounted_at = Some(FUTURE_AT.into());
        let d = dump(&s, &fss);
        assert_json(
            &d.json,
            &[
                ("roots/1/abimage/digest", r#""sha256:bb""#),
                ("roots/1/empty", "false"),
                ("init/read", "false"),
            ],
        );
        assert_eq!(source_paths(&d), [INIT_AT]);
        fss[0].mounted_at = Some(INIT_AT.into());
        let d = dump(&s, &fss);
        assert_json(
            &d.json,
            &[
                ("init/read", "true"),
                ("roots/0/init/exists", "false"),
                ("roots/1/init/kernels", r#"["6.18"]"#),
            ],
        );
        assert_eq!(d.kernels.len(), 1);
        assert!(d.sources.is_empty());
    }

    /// An abimage.abr that isn't JSON, or not the strings it should have.
    #[test]
    fn odd_abimages() {
        // autorewritten
        let t = present_root("abroot-abimage");
        for (text, json) in [
            (r#"{"digest":"#, r#"{"unparsed":true}"#),
            (
                r#"{"digest":5}"#,
                r#"{"digest":null,"timestamp":null,"image":null}"#,
            ),
        ] {
            t.file("/abimage.abr", text);
            let d = dump(&sys(&t, false, FakeRunner::default()), &lvs());
            assert_json(&d.json, &[("roots/0/abimage", json)]);
        }
    }

    /// The label the master grub.cfg boots by default: only a plain number
    /// of an entry it has gives one.
    #[test]
    fn default_labels() {
        // autorewritten
        let t = present_root("abroot-default");
        for (default, label) in [
            ("1", r#""vos-b""#),
            ("2", "null"),
            ("saved", "null"),
            ("0>1", "null"),
        ] {
            let master = MASTER.replace("default=0", &format!("default={default}"));
            t.file(GRUB_CFG, master);
            let d = dump(&sys(&t, false, FakeRunner::default()), &lvs());
            assert_json(&d.json, &[("grub/default_label", label)]);
        }
    }

    /// Both labels the same: one root twice, and no other.
    #[test]
    fn same_label_twice() {
        // autorewritten
        let t = present_root("abroot-same");
        t.file(CONFIGS[1], r#"{"partLabelB": "vos-a"}"#);
        let d = dump(&sys(&t, false, FakeRunner::default()), &lvs());
        assert_json(
            &d.json,
            &[
                ("present", r#""vos-a""#),
                ("future", "null"),
                ("thin_two_roots", "false"),
                ("roots/0/present", "true"),
                ("roots/1/present", "true"),
            ],
        );
        assert_eq!(source_paths(&d), [INIT_AT]);
    }

    #[test]
    fn root_without_a_filesystem() {
        // autorewritten
        let t = present_root("abroot-gone");
        t.file(CONFIGS[1], r#"{"partLabelB": "vos-x"}"#);
        let d = dump(&sys(&t, false, FakeRunner::default()), &lvs());
        assert_json(
            &d.json,
            &[
                ("future", r#""vos-x""#),
                ("thin_two_roots", "false"),
                (
                    "roots/1",
                    r#"{"label":"vos-x","device":null,"present":false,"read":false,"abimage":null,"empty":null,"init":null}"#,
                ),
            ],
        );
        assert_eq!(source_paths(&d), [INIT_AT]);
    }

    /// No init LV, and vos-a is mounted, but not as the running root.
    #[test]
    fn neither_init_nor_present_root() {
        // autorewritten
        let t = present_root("abroot-elsewhere");
        let [_, mut a, b, _] = lvs();
        a.mounted_at = Some("/mnt".into());
        let d = dump(&sys(&t, false, FakeRunner::default()), &[a, b]);
        assert_json(
            &d.json,
            &[
                ("present", "null"),
                ("future", "null"),
                ("init", "null"),
                ("var", "null"),
                ("thin_two_roots", "false"),
                ("roots/0/present", "false"),
                ("roots/0/read", "true"),
            ],
        );
        assert!(d.sources.is_empty());
    }

    /// Another layout (a manual one): still boot.abroot, but not the scheme.
    /// load refuses it (`abroot_problems`), and the dump says so, after the
    /// lock's refusal.
    #[test]
    fn other_layouts_refused() {
        // autorewritten
        const LAYOUT: &str = "ABRoot: this isn't the layout bko-holt load restores";
        let refusals = |t: &Tree, thin_two_roots: &str| -> Vec<String> {
            let s = sys(t, false, FakeRunner::default());
            let d = dump(&s, &lvs());
            assert_json(&d.json, &[("thin_two_roots", thin_two_roots)]);
            let refused = s.restore_refused().unwrap_or_default();
            assert!(
                refused
                    .iter()
                    .all(|r| r.get("accept") == Some(&Value::Null))
            );
            refused
                .iter()
                .map(|r| r.get("text").and_then(Value::as_str).unwrap().to_string())
                .collect()
        };
        let t = present_root("abroot-layout");
        assert!(refusals(&t, "true").is_empty());
        // ABRoot v1's root has /.system.
        t.dir("/.system");
        let r = refusals(&t, "true");
        assert!(r.len() == 1 && r[0].starts_with(LAYOUT), "{r:?}");
        t.file(CONFIGS[1], r#"{"thinProvisioning": false}"#)
            .file(LOCK, "");
        let r = refusals(&t, "false");
        assert!(
            r.len() == 2
                && r[0].starts_with("ABRoot: /run/abroot/operation.lock is there")
                && r[1].starts_with(LAYOUT),
            "{r:?}"
        );
    }

    /// `add_to_boot` puts boot.abroot last and the init kernels after /boot's.
    #[test]
    fn adds_to_boot() {
        // autorewritten
        let d = Dump {
            json: Obj::new().set("present", "vos-a").build(),
            sources: vec![],
            root_note: String::new(),
            kernels: vec![Obj::new().set("version", "6").build()],
            btrfs_profiles: vec![],
        };
        for (boot, with_abroot) in [
            (
                r#"{"loader":{},"kernels":{"installed":[{"version":"x"}],"symlinks":{}}}"#,
                r#"{"loader":{},"kernels":{"installed":[{"version":"x"},{"version":"6"}],"symlinks":{}},"abroot":{"present":"vos-a"}}"#,
            ),
            // No list to add the kernels to; an earlier abroot is replaced.
            (
                r#"{"abroot":1,"kernels":{"installed":null}}"#,
                r#"{"abroot":{"present":"vos-a"},"kernels":{"installed":null}}"#,
            ),
            ("null", "null"),
        ] {
            let parsed = crate::json::parse(boot).unwrap();
            assert_eq!(add_to_boot(parsed.clone(), None), parsed);
            assert_eq!(add_to_boot(parsed, Some(&d)).compact(), with_abroot);
        }
    }
}
