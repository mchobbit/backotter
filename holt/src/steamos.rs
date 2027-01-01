//! `SteamOS` 3 (docs/design/steamos.md): how to tell a system runs it, and
//! what the dump records of its two slots and their boot setup
//! (boot.steamos).
//!
//! Every install has eight GPT partitions found by partlabel: the shared
//! `esp` (the chainloader steamcl and each slot's boot record, `SteamOS/conf/
//! A.conf` and `B.conf`), `efi-A`/`efi-B` (vfat, each slot's GRUB and the
//! partsets that map partition names to PARTUUIDs), `rootfs-A`/`rootfs-B`
//! (btrfs, read-only by the `ro` property on the top level), `var-A`/`var-B`
//! (ext4, each slot's /var with the /etc overlay's upper) and `home`.  The
//! running system mounts the booted ("self") slot's three at `/`, `/var` and
//! `/efi` (an automount), the ESP at `/esp` (an automount) and home at
//! `/home`; the other slot's three are in no mount and no fstab line.
//!
//! The backup tree is post-install's shape: the booted slot at `/`, `/var`
//! and `/efi`, the ESP at `/esp`, home at `/home`, and the other slot as a
//! chroot at `/var/mnt`, `/var/mnt/var` and `/var/mnt/efi`: where
//! post-install's `/mnt` really is, a symlink to `var/mnt` on every rootfs
//! (a mount point itself it can't be in the restored tree; tmpfiles makes
//! `/var/mnt` on the booted slot's var).  dump lists all eight in
//! `storage.backup_sources` (replacing the mounts' list), the other slot's
//! three with the read-only mount a backup makes for them.  dump reads them
//! through read-only mounts of its own at `/run/bko-holt/steamos-PARTLABEL`
//! (by partlabel: an installer install's filesystem labels repeat), removed
//! at once, as `crate::abroot` does.

use std::time::Duration;

use crate::abroot::Coded;
use crate::json::{Obj, Value};
use crate::ovlorigin::{self, Paired, Unpaired, UpperWalk};
use crate::report::{BackupSource, MountHint, Record, btrfs_allocation, top_level_json};
use crate::sys::{RUN_DIR, RoMountWords, Sys, safe_name};

/// os-release's ID.
pub(crate) const OS_ID: &str = "steamos";

/// The two slots.
pub(crate) const SLOTS: [&str; 2] = ["A", "B"];

/// The eight partlabels of an install, in the disk's order.
pub(crate) const LABELS: [&str; 8] = [
    "esp", "efi-A", "efi-B", "rootfs-A", "rootfs-B", "var-A", "var-B", "home",
];

/// The automounts the running system has (`/efi` is in the generic list,
/// `crate::sysupdate::AUTOMOUNT_POINTS`): dump lists them before it reads
/// the mounts, which mounts them.
pub(crate) const AUTOMOUNTS: [&str; 1] = ["/esp"];

/// On the ESP: steamcl, its fallback copy, its version, its flag files, the
/// boot records, the factory-reset requests.
pub(crate) const STEAMCL: &str = "efi/steamos/steamcl.efi";
pub(crate) const BOOTX64: &str = "efi/boot/bootx64.efi";
pub(crate) const STEAMCL_VERSION: &str = "efi/steamos/steamcl-version";
pub(crate) const FLAGS: [&str; 4] = [
    "steamcl-restricted",
    "steamcl-verbose",
    "steamcl-menu",
    "steamcl-nvram-debug",
];
pub(crate) const CONF_DIR: &str = "SteamOS/conf";
pub(crate) const FACTORY_RESET: &str = "efi/steamos/factory-reset";
/// On each efi partition: GRUB, its config, the partsets, dm-verity's hash.
pub(crate) const GRUBX64: &str = "EFI/steamos/grubx64.efi";
pub(crate) const GRUB_CFG: &str = "EFI/steamos/grub.cfg";
pub(crate) const PARTSETS: &str = "SteamOS/partsets";
pub(crate) const PARTSET_FILES: [&str; 7] = ["all", "self", "other", "shared", "A", "B", "dev"];
pub(crate) const ROOTHASH: &str = "SteamOS/roothash";
/// On each rootfs: the image's identity, and `holo-readonly disable`'s mark.
pub(crate) const MANIFEST: &str = "etc/steamos-atomupd/manifest.json";
pub(crate) const RW_MARKER: &str = ".ROOTFS_RW";
/// On each var: the slot's kernel modules, dirlock's (fscrypt) policies.
pub(crate) const MODULES: &str = "lib/modules";
pub(crate) const DIRLOCK: &str = "lib/dirlock/policies";
/// On each var (the slot's /var): the /etc overlay's upper directory, the
/// initramfs hook's /var/lib/overlays/etc/upper, over the rootfs's /etc.
pub(crate) const ETC_UPPER: &str = "lib/overlays/etc/upper";
/// An update's marks: written, waiting for its reboot; and the booted slot's
/// letter, which makes the shutdown change the new slot's var once more.
pub(crate) const REBOOT_FOR_UPDATE: &str = "/run/steamos-atomupd/reboot_for_update";
pub(crate) const SYNC_TRIGGER: &str = "/run/steamos-atomupd/holo-booted-slot-sync-trigger";

/// The other letter.
pub(crate) fn other_slot(s: &str) -> &'static str {
    if s == "A" { "B" } else { "A" }
}

/// Where the backup tree has the filesystem of partlabel LABEL, SELF the
/// booted slot (None: a label that isn't one of the eight).
pub(crate) fn tree_path(label: &str, slf: &str) -> Option<&'static str> {
    // autoreviewed: original kept
    let o = other_slot(slf);
    let (role, slot) = match label.split_once('-') {
        Some((r, s)) if s == "A" || s == "B" => (r, Some(s)),
        _ => (label, None),
    };
    Some(match (role, slot) {
        ("esp", None) => "/esp",
        ("home", None) => "/home",
        ("rootfs", Some(s)) if s == slf => "/",
        ("var", Some(s)) if s == slf => "/var",
        ("efi", Some(s)) if s == slf => "/efi",
        ("rootfs", Some(s)) if s == o => "/var/mnt",
        ("var", Some(s)) if s == o => "/var/mnt/var",
        ("efi", Some(s)) if s == o => "/var/mnt/efi",
        _ => return None,
    })
}

/// One of the eight partitions, as the dump's disks list it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Role {
    pub partlabel: String,
    /// The kernel name (vda4).
    pub dev: String,
    pub path: String,
    pub partuuid: Option<String>,
    pub type_guid: Option<String>,
    pub fstype: Option<String>,
    pub uuid: Option<String>,
    pub label: Option<String>,
    /// Where the running system mounts it (the tree's path first).
    pub mounted_at: Option<String>,
}

impl Role {
    fn from_part(p: &Value, tree_at: Option<&str>) -> Self {
        // autoreviewed: original kept
        let s = |path: &[&str]| p.at(path).and_then(Value::as_str).map(str::to_string);
        let at: Vec<String> = p
            .get("mounted_at")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let mounted_at = at
            .iter()
            .find(|m| Some(m.as_str()) == tree_at)
            .or(at.first())
            .cloned();
        Self {
            partlabel: s(&["partlabel"]).unwrap_or_default(),
            dev: s(&["name"]).unwrap_or_default(),
            path: s(&["path"]).unwrap_or_default(),
            partuuid: s(&["uuid"]),
            type_guid: s(&["type"]),
            fstype: s(&["content", "type"]),
            uuid: s(&["content", "uuid"]),
            label: s(&["content", "label"]),
            mounted_at,
        }
    }

    fn json(&self) -> Value {
        // autoreviewed: original kept
        Obj::new()
            .set("partlabel", self.partlabel.as_str())
            .set("device", self.dev.as_str())
            .set("partuuid", self.partuuid.clone())
            .set("type", self.type_guid.clone())
            .set("fstype", self.fstype.clone())
            .set("uuid", self.uuid.clone())
            .set("label", self.label.clone())
            .set("mounted_at", self.mounted_at.clone())
            .build()
    }

    /// The node dump mounts it by.
    fn node(&self) -> String {
        if self.path.is_empty() {
            format!("/dev/{}", self.dev)
        } else {
            self.path.clone()
        }
    }
}

/// A boot record (`SteamOS/conf/X.conf`): `key: value` lines as
/// holo-bootconf writes them (`key=value` read too), in order.
pub(crate) fn parse_conf(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once([':', '=']))
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect()
}

/// A conf's value of KEY: the last, if it is there twice.
fn conf_get<'a>(conf: &'a [(String, String)], key: &str) -> Option<&'a str> {
    let (_, value) = conf.iter().rfind(|(k, _)| k == key)?;
    Some(value)
}

/// A conf's number: 0 when it isn't there, or isn't one.
fn conf_number(conf: &[(String, String)], key: &str) -> u64 {
    conf_get(conf, key)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

/// A conf's flag: set when it is a number other than 0.
fn conf_flag(conf: &[(String, String)], key: &str) -> bool {
    conf_number(conf, key) != 0
}

/// Whether B begins a program steamcl starts (`bootload.c`
/// `valid_efi_binary`): 512 bytes or more, MZ, a PE header before 0x180, for
/// x86-64.
pub(crate) fn efi_program(b: &[u8]) -> bool {
    let Some(head) = b.first_chunk::<512>() else {
        return false;
    };
    let pe = u32::from_le_bytes([head[0x3c], head[0x3d], head[0x3e], head[0x3f]]) as usize;
    head.starts_with(b"MZ") && pe < 0x180 && head[pe..].starts_with(b"PE\0\0\x64\x86")
}

/// The path, on the slot's own efi partition, of the loader a boot record
/// names (steamcl's `resolve_path`: `/` and `\` alike, a relative one from
/// `\SteamOS`, where its old records' path is).  None for one with `..`,
/// which is taken for no program.
pub(crate) fn loader_path(v: &str) -> Option<String> {
    let v = v.replace('\\', "/");
    let path = if v.starts_with('/') {
        v.trim_start_matches('/').to_string()
    } else {
        format!("SteamOS/{v}")
    };
    let usable = !path.is_empty() && path.split('/').all(|name| name != "..");
    usable.then_some(path)
}

/// The loader of its own a boot record names (`loader`), which steamcl takes
/// before the slot's GRUB when it is a program (`efi_program`), else passes
/// over.
fn conf_loader(conf: &[(String, String)]) -> Option<&str> {
    conf_get(conf, "loader").filter(|v| !v.is_empty())
}

/// The slot steamcl boots, by its rule (steamos-efi `bootload.c`,
/// `find_loaders` and `choose_steamos_loader`; the same in 20251023.1, which
/// 3.8.14 has, and in 20261013.1): its stable sort puts the confs from the
/// oldest `boot-requested-at` to the newest, those with `image-invalid`
/// before all the rest, and it walks them from the last, skipping any with
/// `boot-other` set.  So a tie (both 0 on a fresh install) boots B: the
/// firmware lists efi-A's partition first.  When every conf is skipped, the
/// last one walked (the oldest), and true.  None when there is no conf.  A
/// slot with no loader is no candidate: the caller leaves it out.
pub(crate) fn selected(confs: &[(&str, Vec<(String, String)>)]) -> Option<(String, bool)> {
    // autorewritten
    let mut order: Vec<_> = confs.iter().collect();
    order.sort_by_key(|(_, conf)| {
        let valid = !conf_flag(conf, "image-invalid");
        (valid, conf_number(conf, "boot-requested-at"))
    });
    let (oldest, _) = order.first()?;
    let taken = order
        .iter()
        .rfind(|(_, conf)| !conf_flag(conf, "boot-other"));
    Some(match taken {
        Some((slot, _)) => ((*slot).to_string(), false),
        None => ((*oldest).to_string(), true),
    })
}

/// What a slot's grub.cfg says: its first `search` (kind: `fs-uuid`,
/// `part-uuid`, `label` or `file`; and its value), and the first `linux`
/// line's kernel and the `initrd` files after it (`steamenv_boot linux
/// ...` counts as `linux`).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct GrubCfg {
    pub search_kind: Option<String>,
    pub search_value: Option<String>,
    pub linux: Option<String>,
    pub cmdline: Option<String>,
    pub initrd: Vec<String>,
}

/// The kind and the value a `search` with the arguments ARGS looks for: its
/// first flag that names a kind, and its last word that is no flag.
fn search_of(args: &[&str]) -> Option<(String, String)> {
    // autorewritten
    let kind = args.iter().find_map(|arg| match *arg {
        "--fs-uuid" | "-u" => Some("fs-uuid"),
        "--part-uuid" => Some("part-uuid"),
        "--label" | "-l" => Some("label"),
        "--file" | "-f" => Some("file"),
        _ => None,
    })?;
    let value = args.iter().rfind(|arg| !arg.starts_with('-'))?;
    Some((kind.to_string(), (*value).to_string()))
}

pub(crate) fn parse_grub_cfg(text: &str) -> GrubCfg {
    // autorewritten
    let mut cfg = GrubCfg::default();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let command = words.strip_prefix(&["steamenv_boot"]).unwrap_or(&words);
        // (A comment's first word, `#` or `#...`, is none of these.)
        match command {
            ["search", args @ ..] if cfg.search_kind.is_none() => {
                (cfg.search_kind, cfg.search_value) = search_of(args).unzip();
            }
            ["linux", args @ ..] if cfg.linux.is_none() => {
                cfg.linux = args.first().copied().map(String::from);
                cfg.cmdline = Some(args.get(1..).unwrap_or_default().join(" "));
            }
            ["initrd", files @ ..] if cfg.linux.is_some() && cfg.initrd.is_empty() => {
                cfg.initrd = files.iter().copied().map(String::from).collect();
            }
            _ => {}
        }
    }
    cfg
}

/// The `search` GRUB's image has built in (grub-mkimage's early config,
/// `holo-grub-mkearlyconfig`): an EFI image keeps its embedded config and
/// memdisk uncompressed, so its text is read straight off the bytes, the
/// first line that names `search` and one of its kinds.  A line starts at
/// any `search`, whatever is before it, and ends at a line end or a NUL.
pub(crate) fn embedded_search(bytes: &[u8]) -> Option<(String, String)> {
    // autorewritten
    let mut rest = bytes;
    while let Some(at) = find_bytes(rest, b"search") {
        let found = search_line(&rest[at..]);
        if found.is_some() {
            return found;
        }
        rest = &rest[at + 6..];
    }
    None
}

/// `search_of` for the line BYTES begins with, when it is text and its
/// command is `search`.
fn search_line(bytes: &[u8]) -> Option<(String, String)> {
    let line = bytes.split(|b| matches!(b, b'\n' | b'\r' | 0)).next()?;
    let words: Vec<&str> = std::str::from_utf8(line).ok()?.split_whitespace().collect();
    search_of(words.strip_prefix(&["search"])?)
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// A partsets file: its `NAME PARTUUID` lines.
pub(crate) fn parse_partsets(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?, words.next()?))
        })
        .filter(|(name, _)| !name.starts_with('#'))
        .map(|(name, partuuid)| (name.to_string(), partuuid.to_string()))
        .collect()
}

/// `compsize -b -x`'s TOTAL line: (percent, disk, uncompressed, referenced).
pub(crate) fn parse_compsize(out: &str) -> Option<(u64, u64, u64, u64)> {
    // autorewritten
    let total = out
        .lines()
        .find(|line| line.trim_start().starts_with("TOTAL"))?;
    let numbers: Vec<u64> = total
        .split_whitespace()
        .skip(1)
        .map_while(|word| word.trim_end_matches('%').parse().ok())
        .collect();
    let [percent, disk, uncompressed, referenced, ..] = numbers[..] else {
        return None;
    };
    Some((percent, disk, uncompressed, referenced))
}

/// The eight partitions on the disk holding `/`, from the dump's disks:
/// (the roles found, by partlabel; the disk's other partlabels).  None when
/// `/` isn't on a partition named rootfs-A or rootfs-B.
pub(crate) fn find(disks: &[Value]) -> Option<(String, Vec<Role>, Vec<String>)> {
    // autoreviewed: original kept
    let parts = |d: &Value| -> Vec<Value> {
        d.get("partitions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    for d in disks {
        let ps = parts(d);
        let root = ps.iter().find(|p| {
            p.get("mounted_at")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|m| m.as_str() == Some("/")))
        });
        let Some(slf) = root
            .and_then(|p| p.get("partlabel").and_then(Value::as_str))
            .and_then(|l| l.strip_prefix("rootfs-"))
            .filter(|s| SLOTS.contains(s))
        else {
            continue;
        };
        let mut roles = Vec::new();
        let mut extra = Vec::new();
        for p in &ps {
            let Some(l) = p.get("partlabel").and_then(Value::as_str) else {
                continue;
            };
            if LABELS.contains(&l) {
                if !roles.iter().any(|r: &Role| r.partlabel == l) {
                    roles.push(Role::from_part(p, tree_path(l, slf)));
                }
            } else if !l.is_empty() {
                extra.push(l.to_string());
            }
        }
        return Some((slf.to_string(), roles, extra));
    }
    None
}

/// A boot record's lines, by slot.
type Confs = Vec<(&'static str, Vec<(String, String)>)>;

/// F(BASE) with ROLE readable at BASE: where the running system mounts it,
/// else a read-only mount of dump's own (unless `MAY_MOUNT` is false: an
/// update is running), removed after, which reads its current state and
/// writes nothing (`crate::rolog`).  None when it can't be read (a log that
/// needs a replay no snapshot can take: said in SAID, coded `fs_log`).
fn with_mounted<R>(
    sys: &Sys,
    r: &Role,
    may_mount: bool,
    said: &Coded,
    f: impl FnOnce(&str) -> R,
) -> Option<R> {
    // autorewritten
    if let Some(at) = &r.mounted_at {
        return Some(f(at));
    }
    let fstype = r.fstype.as_deref()?;
    let Role { partlabel, dev, .. } = r;
    if !may_mount || !sys.privileged || !safe_name(partlabel, b"-") {
        return None;
    }
    let node = r.node();
    let at = format!("{RUN_DIR}/steamos-{partlabel}");
    let words = RoMountWords {
        cant_make: format!("SteamOS: can't make {at} to read {partlabel} ({dev})"),
        mount_failed: format!(
            "SteamOS: a read-only mount of {partlabel} ({node}) at {at} failed, so boot.steamos doesn't say what it holds"
        ),
        still_mounted: format!(
            "SteamOS: {partlabel} is still mounted read-only at {at}; `umount {at}` when this dump is done"
        ),
    };
    crate::rolog::with_ro_mount(sys, fstype, &node, dev, &at, &words, f).unwrap_or_else(|e| {
        said.warn(
            sys,
            crate::rolog::FS_LOG,
            format!("SteamOS: {partlabel} ({dev}): {e}"),
        );
        None
    })
}

fn join(base: &str, rel: &str) -> String {
    format!("{}/{rel}", base.trim_end_matches('/'))
}

/// The ESP's part of boot.steamos, read at BASE.
fn esp_json(sys: &Sys, base: &str) -> (Obj, Confs) {
    // autorewritten
    let at = |rel: &str| join(base, rel);

    let mut flags = Obj::new();
    for flag in FLAGS {
        flags.put(flag, sys.exists(&at(&format!("efi/steamos/{flag}"))));
    }
    let mut resets = sys.list(&at(FACTORY_RESET));
    resets.retain(|file| file.to_ascii_lowercase().ends_with(".cfg"));

    let mut confs = Confs::new();
    let mut confs_json = Obj::new();
    for slot in SLOTS {
        let conf = sys
            .read(&at(&format!("{CONF_DIR}/{slot}.conf")))
            .map(|text| parse_conf(&text));
        confs_json.put(slot, conf.as_deref().map(conf_json));
        confs.extend(conf.map(|c| (slot, c)));
    }

    let json = Obj::new()
        .set("steamcl", sys.is_file(&at(STEAMCL)))
        .set("bootx64", sys.is_file(&at(BOOTX64)))
        .set(
            "steamcl_version",
            sys.read(&at(STEAMCL_VERSION))
                .and_then(|text| Some(text.lines().next()?.trim().to_string())),
        )
        .set("flags", flags)
        .set("factory_reset", !resets.is_empty())
        .set("factory_reset_files", resets)
        .set("confs", confs_json);
    (json, confs)
}

/// A boot record as an object (of a key that is there twice, the last value:
/// `conf_get`'s).
fn conf_json(conf: &[(String, String)]) -> Obj {
    let mut o = Obj::new();
    for (key, value) in conf {
        o.put(key, value.as_str());
    }
    o
}

/// One slot's efi partition, read at BASE; LOADER is the one its boot record
/// names (`conf_loader`).
fn efi_json(sys: &Sys, base: &str, loader: Option<&str>, o: &mut Obj) {
    // autorewritten
    let at = |rel: &str| join(base, rel);

    let grub_cfg = sys.read(&at(GRUB_CFG)).map(|text| {
        let cfg = parse_grub_cfg(&text);
        Obj::new()
            .set("search_kind", cfg.search_kind)
            .set("search_value", cfg.search_value)
            .set("linux", cfg.linux)
            .set("cmdline", cfg.cmdline)
            .set("initrd", cfg.initrd)
    });
    o.put("grub_cfg", grub_cfg);

    let grubx64 = sys.read_bytes(&at(GRUBX64)).map(|image| {
        let (kind, value) = embedded_search(&image).unzip();
        Obj::new()
            .set("bytes", image.len() as u64)
            .set("sha256", crate::bytes::sha256_hex(&image))
            .set("efi_program", efi_program(&image))
            .set("embedded_search_kind", kind)
            .set("embedded_search_value", value)
    });
    o.put("grubx64_efi", grubx64);

    let mut partsets = Obj::new();
    for file in PARTSET_FILES {
        if let Some(text) = sys.read(&at(&format!("{PARTSETS}/{file}"))) {
            let lines: Vec<Obj> = parse_partsets(&text)
                .into_iter()
                .map(|(name, partuuid)| Obj::new().set("name", name).set("partuuid", partuuid))
                .collect();
            partsets.put(file, lines);
        }
    }

    let loader = loader.map(|value| {
        let path = loader_path(value);
        let program = path.as_ref().and_then(|p| sys.read_bytes(&at(p)));
        Obj::new()
            .set("value", value)
            .set("path", path)
            .set("efi_program", program.is_some_and(|b| efi_program(&b)))
    });
    o.put("loader", loader);
    o.put("partsets", partsets);
    o.put("roothash", sys.exists(&at(ROOTHASH)));
}

/// One slot's rootfs, read at BASE; its kernels (`slot` S, the tree's DIR).
fn rootfs_json(sys: &Sys, base: &str, slot: &str, dir: &str, o: &mut Obj) -> Vec<Value> {
    // autorewritten
    let at = |rel: &str| join(base, rel);

    o.put(
        "manifest",
        sys.read(&at(MANIFEST)).map(|text| manifest_json(&text)),
    );
    let ro = sys
        .run("btrfs", &["property", "get", "-ts", base, "ro"])
        .and_then(|out| {
            let mut values = out.lines().filter_map(|l| l.trim().strip_prefix("ro="));
            values.next().map(|v| v == "true")
        });
    o.put("ro", ro);

    let boot = at("boot");
    let files = sys.list(&boot);
    let named = |prefix: &str| -> Vec<&str> {
        let names = files.iter().map(String::as_str);
        names.filter(|f| f.starts_with(prefix)).collect()
    };
    let vmlinuz = named("vmlinuz-");
    let size = |file: &str| sys.file_size(&format!("{boot}/{file}"));
    let kernels = vmlinuz
        .iter()
        .map(|file| {
            let version = file.trim_start_matches("vmlinuz-");
            Obj::new()
                .set("version", version)
                .set("dir", dir)
                .set("slot", slot)
                .set("vmlinuz_bytes", size(file))
                .set("initrd_bytes", size(&format!("initramfs-{version}.img")))
                .set("config", false)
                .set("running", false)
                .set("modules_installed", Value::Null)
                .build()
        })
        .collect();
    o.put("rootfs_rw_marker", sys.exists(&at(RW_MARKER)));
    // The rootfs's own /etc's file handle (`TYPE:HEX`), not the overlay's
    // over it on the booted slot: what the slot's var's /etc upper root's
    // trusted.overlay.origin names, which load rewrites to the restored
    // /etc's (crate::ovlorigin).  Left out where it can't be read (a
    // warning, when privileged).
    o.put_some("etc_handle", sys.tree_handle(base, "etc").map(|h| h.text()));
    o.put("vmlinuz", vmlinuz);
    o.put("initramfs", named("initramfs-"));
    o.put("compsize", compsize_json(sys, base));
    kernels
}

/// How long `compsize` may take: it reads every extent of a rootfs of 6 GiB,
/// which took more than the usual 30 seconds on a busy machine just started.
const COMPSIZE_LIMIT: Duration = Duration::from_secs(120);

/// `compsize`'s totals of the rootfs at BASE; None: it isn't there, or gave none.
fn compsize_json(sys: &Sys, base: &str) -> Option<Obj> {
    let out = sys.run_within("compsize", &["-b", "-x", base], COMPSIZE_LIMIT)?;
    let (percent, disk, uncompressed, referenced) = parse_compsize(&out)?;
    let totals = Obj::new()
        .set("percent", percent)
        .set("disk_bytes", disk)
        .set("uncompressed_bytes", uncompressed)
        .set("referenced_bytes", referenced);
    Some(totals)
}

/// The image's identity: the manifest's strings, integers and booleans.
fn manifest_json(text: &str) -> Obj {
    // autorewritten
    let Ok(Value::Obj(fields)) = crate::json::parse(text) else {
        return Obj::new().set("unparsed", true);
    };
    let mut o = Obj::new();
    for (key, value) in fields {
        if let Value::Str(_) | Value::UInt(_) | Value::Int(_) | Value::Bool(_) = value {
            o.put(&key, value);
        }
    }
    o
}

/// One slot's var, read at BASE.
fn var_json(sys: &Sys, base: &str, o: &mut Obj) {
    o.put("modules", sys.list(&join(base, MODULES)));
    o.put("dirlock", !sys.list(&join(base, DIRLOCK)).is_empty());
}

/// What dump reads of one slot.
struct SlotRead {
    json: Obj,
    kernels: Vec<Value>,
    profiles: Option<Record>,
    top_level: Option<Record>,
}

/// Slot S, whose partitions ROLE finds and whose boot record names LOADER.
fn read_slot<'a>(
    sys: &Sys,
    s: &str,
    booted: bool,
    role: &dyn Fn(&str) -> Option<&'a Role>,
    may_mount: bool,
    said: &Coded,
    loader: Option<&str>,
) -> SlotRead {
    // autorewritten
    let mut o = Obj::new().set("slot", s).set("booted", booted);
    let efi = role(&format!("efi-{s}")).and_then(|r| {
        with_mounted(sys, r, may_mount, said, |base| {
            efi_json(sys, base, loader, &mut o);
        })
    });

    let rootfs = role(&format!("rootfs-{s}"));
    // Whether something has the rootfs's fsid mounted already (its twin, the
    // booted slot): dump's mount then gets a temporary one, and what sysfs
    // has under this one is the twin's.  Asked before that mount.
    let held = rootfs
        .and_then(|r| r.uuid.as_deref())
        .is_some_and(|u| !sys.list(&format!("/sys/fs/btrfs/{u}/devices")).is_empty());

    // var first: its /etc upper's entries with an origin, paired below
    // with the rootfs's /etc while that is mounted (the other slot's two
    // are dump's own mounts, one at a time).  Its fields go after the
    // rootfs's.
    let var = role(&format!("var-{s}")).and_then(|r| {
        with_mounted(sys, r, may_mount, said, |base| {
            let mut fields = Obj::new();
            var_json(sys, base, &mut fields);
            (fields, sys.overlay_upper(&join(base, ETC_UPPER)))
        })
    });
    let var_read = var.is_some();
    let (var_fields, upper) = var.unwrap_or_default();

    let dir = if booted { "/boot" } else { "/var/mnt/boot" };
    let rootfs = rootfs.and_then(|r| {
        with_mounted(sys, r, may_mount, said, |base| {
            let kernels = rootfs_json(sys, base, s, dir, &mut o);
            if let Some(upper) = &upper {
                put_etc_origins(sys, base, r, upper, &mut o);
            }
            let (profiles, top_level) = own_mount_records(sys, base, r, held);
            (kernels, profiles, top_level)
        })
    });
    let read = Obj::new()
        .set("efi", efi.is_some())
        .set("rootfs", rootfs.is_some())
        .set("var", var_read);
    let (kernels, profiles, top_level) = rootfs.unwrap_or_default();

    o.0.extend(var_fields.0);
    o.put("read", read);
    SlotRead {
        json: o,
        kernels,
        profiles,
        top_level,
    }
}

/// Which of the copied-up entries of UPPER, a slot's /etc upper, carry an
/// origin that names their own lower file, in the /etc of its rootfs R at
/// BASE (`crate::ovlorigin::pair`): load rewrites those to the restored
/// file's handle.  Left out where it can't be told.
fn put_etc_origins(sys: &Sys, base: &str, r: &Role, upper: &UpperWalk, o: &mut Obj) {
    // autorewritten
    let pairing = if upper.absent {
        // No upper at all (ENOENT): nothing copied up, nothing to pair,
        // nothing missed.
        Some((Vec::new(), Vec::new()))
    } else {
        let uuid = r.uuid.as_deref().and_then(ovlorigin::uuid_bytes);
        sys.overlay_pair(&upper.entries, base, "etc", uuid)
    };
    let Some((paired, unpaired)) = pairing else {
        return;
    };
    let paired: Vec<Value> = paired.iter().map(Paired::json).collect();
    o.put("etc_origins", paired);
    o.put("etc_origins_unpaired", unpaired.len());
    // The entries it saw and left, and why: bs1-manifest tells them from
    // ones copied up after this read.
    let seen: Vec<Value> = unpaired.iter().map(Unpaired::json).collect();
    o.put("etc_origins_seen_unpaired", seen);
    // What the walk may have missed: its errors (each an entry or a subtree;
    // bs1-manifest gives such a slot no leniency, bs1-steamos preflight
    // stops), and when it started (an entry it never saw whose upper inode's
    // ctime is before this was there to be seen).
    o.put("etc_origins_walk_errors", upper.errors.len());
    o.put("etc_origins_walk_started", upper.started.as_str());
    // The note that there was no upper to walk (a fresh install's other
    // slot, before it boots).
    if upper.absent {
        o.put("etc_origins_upper_absent", true);
    }
}

/// The allocation profiles and the top level of a rootfs R that dump itself
/// mounted at BASE (the other slot's), read while sysfs and the mount are
/// there.  HELD: something else has its fsid mounted, so sysfs doesn't
/// speak of this one.
fn own_mount_records(
    sys: &Sys,
    base: &str,
    r: &Role,
    held: bool,
) -> (Option<Record>, Option<Record>) {
    // autorewritten
    let (None, Some("btrfs"), Some(uuid)) = (&r.mounted_at, r.fstype.as_deref(), r.uuid.as_deref())
    else {
        return (None, None);
    };
    let mut profiles = None;
    let mut features = None;
    if !held {
        profiles = btrfs_allocation(sys, uuid);
        let sysfs = format!("/sys/fs/btrfs/{uuid}/features");
        features = sys.is_dir(&sysfs).then(|| sys.list(&sysfs));
    }
    let top_level = top_level_json(sys, base, features.as_deref());
    let record = |value| Record {
        uuid: uuid.to_string(),
        dev: r.dev.clone(),
        value,
    };
    (profiles.map(record), Some(record(top_level)))
}

/// boot.steamos and what goes with it in the rest of the dump.
pub(crate) struct Dump {
    pub json: Value,
    /// `storage.backup_sources`: the eight, in place of the mounts'.
    pub sources: Vec<BackupSource>,
    /// The devices of the eight (the others' sources aren't in the tree).
    pub devices: Vec<String>,
    /// boot.kernels.installed's entries for the other slot's kernels.
    pub kernels: Vec<Value>,
    /// The allocation profiles and the `top_level` of the
    /// other rootfs, read during dump's own mount of it (sysfs has them only
    /// while it's mounted, and no mount reaches its top level after): to
    /// `crate::report::btrfs_json`, so load's mkfs.btrfs gets its -d/-m and
    /// its ro comes back.
    pub btrfs_profiles: Vec<Record>,
    pub btrfs_top_levels: Vec<Record>,
}

const ROOT_NOTE: &str = "SteamOS's booted rootfs, the btrfs top level: its /etc is an overlay (upper /var/lib/overlays/etc/upper), so read / through a non-recursive bind mount (mount --bind / DIR) to back up the raw lower /etc, the tree load restores";
const AUTOMOUNT_NOTE: &str = "SteamOS: an automount that unmounts after a minute idle; a backup holds it mounted while it reads it (a read-only bind of it into the backup tree keeps it busy), or mounts it read-only here as `mount` says";
const HINT_NOTE: &str = "SteamOS's other slot, not mounted on the running system: a backup mounts it read-only here as `mount` says (its `command`, `bko-holt ro-mount`, for the btrfs and ext4: the options alone read stale files if it wasn't cleanly unmounted), reads it, and unmounts it";
const PLAIN_NOTE: &str = "SteamOS: one of the eight partitions, at its path in the backup tree; mount it read-only here as `mount` says where nothing mounts it";

/// Whether systemd says UNIT is active, or being started; None when it gives
/// no answer (where commands run and there is a systemctl).
fn active(sys: &Sys, unit: &str) -> Option<bool> {
    if !sys.runs_commands() || !sys.installed("systemctl") {
        return Some(false);
    }
    match sys.run_any("systemctl", &["is-active", unit])?.trim() {
        "" => None,
        state => Some(matches!(state, "active" | "activating")),
    }
}

/// Whether steamcl finds a program to start on the efi partition of a slot,
/// as `read_slot` has it.  One that wasn't read counts as having one.
fn has_loader(slot: &Value) -> bool {
    let program = |key| slot.bool_at(&[key, "efi_program"]) == Some(true);
    slot.bool_at(&["read", "efi"]) != Some(true) || program("loader") || program("grubx64_efi")
}

/// The updaters' marks and services (RAUC, ATOMUPD: `active`'s answers).
fn pending_json(sys: &Sys, rauc: Option<bool>, atomupd: Option<bool>) -> Obj {
    let slot = sys.read_trim(SYNC_TRIGGER);
    Obj::new()
        .set("reboot_for_update", sys.exists(REBOOT_FOR_UPDATE))
        .set("sync_trigger", sys.exists(SYNC_TRIGGER))
        .set("sync_trigger_slot", slot)
        .set("rauc_active", rauc)
        .set("atomupd_active", atomupd)
}

/// The partition R at its path in the backup tree, SELF the booted slot.
fn backup_source(r: &Role, slf: &str) -> Option<BackupSource> {
    // autorewritten
    let path = tree_path(&r.partlabel, slf)?;
    let fstype = r.fstype.clone().unwrap_or_default();
    let from = r.mounted_at.clone().filter(|at| at == path);
    // Every entry nothing has mounted at its path says how.
    let mount = from.is_none().then(|| {
        let device = format!("/dev/disk/by-partlabel/{}", r.partlabel);
        MountHint {
            fstype: fstype.clone(),
            options: crate::abroot::ro_options(&fstype),
            command: crate::rolog::hint_command(&fstype, &device, path),
            device,
        }
    });
    let note = match path {
        "/" => ROOT_NOTE,
        "/efi" | "/esp" => AUTOMOUNT_NOTE,
        "/var/mnt" | "/var/mnt/var" | "/var/mnt/efi" => HINT_NOTE,
        _ => PLAIN_NOTE,
    };
    Some(BackupSource {
        path: path.to_string(),
        from,
        device: Some(r.dev.clone()),
        source: r.node(),
        subvol: (fstype == "btrfs").then(|| "/".to_string()),
        fstype,
        mount,
        note: Some(note.to_string()),
    })
}

/// boot.steamos for a running `SteamOS` system: OS is os-release's ID, DISKS
/// the dump's; OWN tells whether another disk is over one of the eight, which
/// refuses the dump (`refusal`).  None when this isn't `SteamOS`, or `/` isn't
/// on rootfs-A or rootfs-B (said).
pub(crate) fn read(
    sys: &Sys,
    os: Option<&str>,
    disks: &[Value],
    own: &crate::covered::OwnPlaces<'_>,
) -> Option<Dump> {
    // autorewritten
    if os != Some(OS_ID) {
        return None;
    }
    let Some((slf, roles, other_partitions)) = find(disks) else {
        sys.warn_refused("SteamOS: / is not on a GPT partition named rootfs-A or rootfs-B, so the dump has no boot.steamos: bko-holt load restores SteamOS's own layout only, and refuses this one", None);
        return None;
    };
    let role = |label: &str| roles.iter().find(|r| r.partlabel == label);
    let mut missing = LABELS.to_vec();
    missing.retain(|label| role(label).is_none());
    if !missing.is_empty() {
        sys.warn_refused(
            format!(
                "SteamOS: the disk holding / has no partition named {}: load refuses this layout",
                missing.join(", ")
            ),
            None,
        );
    }

    // An update running: dump makes no mounts of its own (RAUC writes the
    // other slot's partitions raw); the plan refuses such a dump anyway.
    let rauc = active(sys, "rauc.service");
    let atomupd = active(sys, "atomupd.service");
    let may_mount = rauc != Some(true);
    match rauc {
        Some(true) => sys.warn_refused("SteamOS: rauc.service is active (an update is being written): the other slot's partitions weren't mounted to read them, and load refuses this dump; dump again once it has finished", None),
        Some(false) => {}
        None => sys.warn("SteamOS: systemctl gave no answer about rauc.service, so whether an update is being written can't be told: if one is, the other slot is half-written in this backup; see that none is, or dump and back up again"),
    }

    let said = Coded::default();
    let (esp, confs) = role("esp")
        .and_then(|r| with_mounted(sys, r, may_mount, &said, |base| esp_json(sys, base)))
        .unzip();
    let mut confs = confs.unwrap_or_default();
    let mut boot_other = Obj::new();
    for (slot, conf) in &confs {
        boot_other.put(slot, conf_flag(conf, "boot-other"));
    }

    let mut slots = Vec::new();
    let mut kernels = Vec::new();
    let mut btrfs_profiles = Vec::new();
    let mut btrfs_top_levels = Vec::new();
    for s in SLOTS {
        let conf = confs.iter().find(|(slot, _)| *slot == s);
        let loader = conf.and_then(|(_, conf)| conf_loader(conf));
        let slot = read_slot(sys, s, s == slf, &role, may_mount, &said, loader);
        btrfs_profiles.extend(slot.profiles);
        btrfs_top_levels.extend(slot.top_level);
        if s != slf {
            kernels.extend(slot.kernels);
        }
        let json = slot.json.build();
        // The slot steamcl boots is one of those with a loader.
        if !has_loader(&json) {
            confs.retain(|(slot, _)| *slot != s);
        }
        slots.push(json);
    }
    let (selected, fallback) = selected(&confs).unzip();
    let esp = esp.map(|o| {
        o.set("selected", selected)
            .set("selected_fallback", fallback)
            .set("boot_other", boot_other)
    });

    let mut json = Obj::new()
        .set("self", slf.as_str())
        .set("other", other_slot(&slf))
        .set("roles", roles.iter().map(Role::json).collect::<Vec<_>>())
        .set("missing_roles", missing)
        .set("other_partitions", other_partitions)
        .set("esp", esp)
        .set("slots", slots)
        .set("pending", pending_json(sys, rauc, atomupd))
        .set("mounts_skipped", !may_mount)
        .set("warnings", said.warnings())
        .set("warning_codes", said.codes())
        .build();
    let unread = crate::load::steamos::unread(&json);
    // (Not root: said once for the whole dump.)
    if sys.privileged && may_mount && !unread.is_empty() {
        sys.warn_refused(format!("SteamOS: {} couldn't be read, so whether this system can be restored isn't known: load refuses this layout; dump and back up again once they can be read", unread.join(", ")), None);
    }

    let mut sources: Vec<BackupSource> = roles
        .iter()
        .filter_map(|r| backup_source(r, &slf))
        .collect();
    sources.sort_by(|a, b| a.path.cmp(&b.path));
    let refusals = own.refusals("SteamOS", &sources);
    if !refusals.is_empty() {
        json.put("refusals", refusals);
    }
    Some(Dump {
        json,
        sources,
        devices: roles.into_iter().map(|r| r.dev).collect(),
        kernels,
        btrfs_profiles,
        btrfs_top_levels,
    })
}

/// Why a dump can't be used, when it's `SteamOS`'s and refused.
pub(crate) fn refusal(v: &Value) -> Option<String> {
    let refusals = v.arr_at(&["boot", "steamos", "refusals"]);
    let texts: Vec<&str> = refusals.iter().filter_map(Value::as_str).collect();
    (!texts.is_empty()).then(|| texts.join("; "))
}

/// BOOT (the dump's boot section) with boot.steamos in it and the other
/// slot's kernels in boot.kernels.installed (the booted slot's are /boot's,
/// marked with their slot).
pub(crate) fn add_to_boot(mut boot: Value, d: Option<&Dump>) -> Value {
    // autorewritten
    let Some(d) = d else { return boot };
    if let Some(installed) = boot
        .at_mut(&["kernels", "installed"])
        .and_then(Value::as_array_mut)
    {
        if let Some(slf) = d.json.get_str("self") {
            for kernel in installed.iter_mut() {
                if kernel.get("slot").is_none() {
                    kernel.put("slot", slf);
                }
            }
        }
        installed.extend_from_slice(&d.kernels);
    }
    boot.put("steamos", d.json.clone());
    boot
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|&(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    // --- The eight partitions ---

    #[test]
    fn tree_paths() {
        // autorewritten
        for (label, path) in [
            ("esp", "/esp"),
            ("efi-A", "/efi"),
            ("efi-B", "/var/mnt/efi"),
            ("rootfs-A", "/"),
            ("rootfs-B", "/var/mnt"),
            ("var-A", "/var"),
            ("var-B", "/var/mnt/var"),
            ("home", "/home"),
        ] {
            assert_eq!(tree_path(label, "A"), Some(path), "{label}");
            // With B booted the slots change places.
            let twin = match label.split_once('-') {
                Some((kind, slot)) => format!("{kind}-{}", other_slot(slot)),
                None => label.to_string(),
            };
            assert_eq!(tree_path(&twin, "B"), Some(path), "{twin}");
        }
        for label in [
            "",
            "rootfs",
            "rootfs-",
            "rootfs-C",
            "rootfs-A-B",
            "esp-A",
            "esp-",
            "home-B",
            "verity-A",
        ] {
            assert_eq!(tree_path(label, "A"), None, "{label}");
        }
        // What isn't A counts as B's twin, but no partition is its own.
        assert_eq!(
            (other_slot("A"), other_slot("B"), other_slot("C")),
            ("B", "A", "A")
        );
        assert_eq!(tree_path("rootfs-A", "C"), Some("/var/mnt"));
        assert_eq!(tree_path("rootfs-B", "C"), None);
        assert_eq!(tree_path("rootfs-C", "C"), None);
    }

    /// A disk of the dump's: its partitions vda1, vda2 ..., each a partlabel
    /// and where it is mounted.
    fn disk(parts: &[(&str, &[&str])]) -> Value {
        // autorewritten
        let parts: Vec<Obj> = (1..)
            .zip(parts)
            .map(|(n, (label, mounts))| {
                let fstype = match label.split('-').next() {
                    Some("rootfs") => "btrfs",
                    Some("var" | "home") => "ext4",
                    _ => "vfat",
                };
                Obj::new()
                    .set("name", format!("vda{n}"))
                    .set("partlabel", *label)
                    .set("content", Obj::new().set("type", fstype))
                    .set("mounted_at", strings(mounts))
            })
            .collect();
        Obj::new().set("partitions", parts).build()
    }

    #[test]
    fn roles_are_found_on_the_disk_holding_the_root() {
        // autorewritten
        let disks = [
            // Passed over: no /, and / on a partition by another name (a second
            // one there doesn't count).
            disk(&[("rootfs-A", &["/mnt"]), ("esp", &[])]),
            disk(&[("root", &["/"]), ("rootfs-A", &["/"])]),
            disk(&[
                ("home", &["/srv", "/home"]),
                ("spare", &[]),
                ("esp", &["/boot/efi", "/media"]),
                ("", &[]),
                ("rootfs-B", &["/x", "/"]),
                ("home", &["/second"]),
                ("spare", &[]),
                ("var-A", &[]),
            ]),
            disk(&[("rootfs-A", &["/"])]),
        ];
        let (slf, roles, extra) = find(&disks).unwrap();
        assert_eq!(slf, "B");
        // In the disk's order, the first of two homes, at the tree's own path
        // where it is there too.
        let found: Vec<_> = roles
            .iter()
            .map(|r| (&*r.partlabel, &*r.dev, r.mounted_at.as_deref()))
            .collect();
        assert_eq!(
            found,
            [
                ("home", "vda1", Some("/home")),
                ("esp", "vda3", Some("/boot/efi")),
                ("rootfs-B", "vda5", Some("/")),
                ("var-A", "vda8", None),
            ]
        );
        assert_eq!(extra, ["spare", "spare"]);
        assert_eq!(find(&disks[..2]), None);
        assert_eq!(find(&[]), None);
    }

    #[test]
    fn a_role_has_the_partitions_fields() {
        // autorewritten
        let disk = crate::json::parse(
            r#"{"partitions": [{"name": "vda4", "path": "/dev/vda4", "partlabel": "rootfs-A",
                "uuid": "part-uuid", "type": "type-guid", "mounted_at": ["/"],
                "content": {"type": "btrfs", "uuid": "fs-uuid", "label": "rootfs"}}]}"#,
        )
        .unwrap();
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            find(&[disk]).unwrap().1,
            [Role {
                partlabel: "rootfs-A".into(),
                dev: "vda4".into(),
                path: "/dev/vda4".into(),
                partuuid: some("part-uuid"),
                type_guid: some("type-guid"),
                fstype: some("btrfs"),
                uuid: some("fs-uuid"),
                label: some("rootfs"),
                mounted_at: some("/"),
            }]
        );
    }

    // --- Boot records and loaders ---

    #[test]
    fn conf_lines() {
        // autorewritten
        assert_eq!(
            parse_conf("# a: 1\n  a : b=c \r\n\nk=v:w\n #x=1\nempty:\n: 5\nno separator\na: #2\n"),
            pairs(&[
                ("a", "b=c"),
                ("k", "v:w"),
                ("empty", ""),
                ("", "5"),
                ("a", "#2")
            ])
        );
        let c = parse_conf("title: old\ncomment:\ntitle: A\n");
        assert_eq!(conf_get(&c, "title"), Some("A"));
        assert_eq!(conf_get(&c, "comment"), Some(""));
        assert_eq!(conf_get(&c, "Title"), None);
        for (value, set) in [
            ("1", true),
            ("+7", true),
            ("007", true),
            ("0", false),
            ("", false),
            ("-1", false),
            ("1x", false),
            ("yes", false),
            // Past 64 bits.
            ("18446744073709551616", false),
        ] {
            assert_eq!(conf_flag(&pairs(&[("k", value)]), "k"), set, "{value:?}");
        }
        assert!(!conf_flag(&[], "k"));
        assert_eq!(conf_loader(&parse_conf("loader: \\a.efi")), Some("\\a.efi"));
        // The last one counts, an empty one too.
        assert_eq!(conf_loader(&parse_conf("loader: a.efi\nloader:\n")), None);
    }

    #[test]
    fn confs_and_selection() {
        // autorewritten
        let choice = |confs: &[(&str, &str)]| {
            let confs: Vec<_> = confs.iter().map(|(s, t)| (*s, parse_conf(t))).collect();
            selected(&confs)
        };
        let boots = |slot: &str| Some((slot.to_string(), false));
        let falls_back_to = |slot: &str| Some((slot.to_string(), true));

        let a = "boot-requested-at: 20261101120000\nboot-other: 0\nboot-attempts: 0\nimage-invalid: 0\ntitle: A\ncomment:\n";
        let b = "boot-requested-at: 20261120080000\nboot-other: 0\nimage-invalid: 0\n";
        // The newest wins, in whatever order they come.
        assert_eq!(choice(&[("A", a), ("B", b)]), boots("B"));
        assert_eq!(choice(&[("B", b), ("A", a)]), boots("B"));
        // boot-other on B (reboot-other from B): A.
        let b_other = "boot-requested-at: 20261127080000\nboot-other: 1\nimage-invalid: 0\n";
        assert_eq!(choice(&[("A", a), ("B", b_other)]), boots("A"));
        // An invalid image counts older than the rest, but isn't skipped.
        let b_bad = "boot-requested-at: 20261127080000\nimage-invalid: 1\n";
        let a_other = "boot-requested-at: 20261101120000\nboot-other: 1\n";
        assert_eq!(choice(&[("A", a), ("B", b_bad)]), boots("A"));
        assert_eq!(choice(&[("A", a_other), ("B", b_bad)]), boots("B"));
        // Both skipped: the last one walked, the oldest, flagged.
        assert_eq!(
            choice(&[("A", a_other), ("B", b_other)]),
            falls_back_to("A")
        );
        assert_eq!(
            choice(&[("B", b_other), ("A", a_other)]),
            falls_back_to("A")
        );
        // A tie is B (a fresh install's two zeros); one conf alone; none.
        let t = "boot-requested-at: 5\n";
        assert_eq!(choice(&[("A", t), ("B", t)]), boots("B"));
        assert_eq!(choice(&[("B", t)]), boots("B"));
        assert_eq!(choice(&[]), None);
        // What isn't a number is 0.
        assert_eq!(
            choice(&[("A", t), ("B", "boot-requested-at: soon")]),
            boots("A")
        );
    }

    #[test]
    fn efi_programs() {
        // autorewritten
        let program = |pe_at: u16, len: usize| {
            let mut b = vec![0; 1024];
            b[..2].copy_from_slice(b"MZ");
            b[0x3c..0x3e].copy_from_slice(&pe_at.to_le_bytes());
            let at = usize::from(pe_at);
            b[at..at + 6].copy_from_slice(b"PE\0\0\x64\x86");
            b.truncate(len);
            b
        };
        assert!(efi_program(&program(0x80, 512)));
        assert!(!efi_program(&program(0x80, 511)));
        assert!(efi_program(&program(0x17f, 512)));
        assert!(!efi_program(&program(0x180, 1024)));
        assert!(!efi_program(&[]));
        // Not MZ; an offset of four bytes; a program for another CPU.
        for (at, byte) in [(0, b'm'), (0x3e, 1), (0x3f, 1), (0x80, b'N'), (0x85, 0xaa)] {
            let mut b = program(0x80, 512);
            b[at] = byte;
            assert!(!efi_program(&b), "byte {at:#x}");
        }
    }

    #[test]
    fn loader_paths() {
        // autorewritten
        for (value, path) in [
            ("\\EFI\\steamos\\x.efi", Some("EFI/steamos/x.efi")),
            ("/EFI/x.efi", Some("EFI/x.efi")),
            ("\\/\\x.efi", Some("x.efi")),
            ("old\\x.efi", Some("SteamOS/old/x.efi")),
            ("", Some("SteamOS/")),
            ("/", None),
            ("..\\x.efi", None),
            ("/EFI/../x.efi", None),
            ("/EFI/..", None),
            ("/EFI/x..efi", Some("EFI/x..efi")),
        ] {
            assert_eq!(loader_path(value).as_deref(), path, "{value:?}");
        }
    }

    // --- A slot's texts ---

    /// 3.8.14's grub.cfg (the recovery image's, cut short), and the 3.9
    /// form that searches by PARTUUID.
    #[test]
    fn grub_cfgs() {
        // autorewritten
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            parse_grub_cfg(
                "# generated\nset timeout=0\ninsmod btrfs\nsearch --no-floppy --fs-uuid --set=root 651004c4-7509-4853-b71c-cacc991d8c8d\nmenuentry 'SteamOS' {\n  steamenv_boot linux /boot/vmlinuz-linux-neptune-612 console=tty1 rd.luks=0 rd.lvm=0 rd.md=0 rd.dm=0 loglevel=3 quiet\n  initrd /boot/amd-ucode.img /boot/initramfs-linux-neptune-612.img\n}\n",
            ),
            GrubCfg {
                search_kind: some("fs-uuid"),
                search_value: some("651004c4-7509-4853-b71c-cacc991d8c8d"),
                linux: some("/boot/vmlinuz-linux-neptune-612"),
                cmdline: some("console=tty1 rd.luks=0 rd.lvm=0 rd.md=0 rd.dm=0 loglevel=3 quiet"),
                initrd: strings(&[
                    "/boot/amd-ucode.img",
                    "/boot/initramfs-linux-neptune-612.img"
                ]),
            }
        );
        assert_eq!(
            parse_grub_cfg(
                "search --no-floppy --part-uuid --set=root 1d1b5c2e-0000-4000-8000-000000000004\nlinux /boot/vmlinuz-linux-neptune-72 x\n",
            ),
            GrubCfg {
                search_kind: some("part-uuid"),
                search_value: some("1d1b5c2e-0000-4000-8000-000000000004"),
                linux: some("/boot/vmlinuz-linux-neptune-72"),
                cmdline: some("x"),
                initrd: vec![],
            }
        );
        assert_eq!(parse_grub_cfg(""), GrubCfg::default());
    }

    #[test]
    fn the_first_whole_grub_commands_count() {
        // autorewritten
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            parse_grub_cfg(
                "#search -u commented\n# linux /commented\ninitrd /too-early\nsearch --no-floppy root\nsearch --file\nsearch -l first\nsearch -u second\nlinux\nlinux /k1  a   b\nlinux /k2\ninitrd\ninitrd /i1\ninitrd /i2\n",
            ),
            GrubCfg {
                search_kind: some("label"),
                search_value: some("first"),
                linux: some("/k1"),
                cmdline: some("a b"),
                initrd: strings(&["/i1"]),
            }
        );
        // A kernel's line without a kernel.
        let c = parse_grub_cfg("steamenv_boot\nlinux\ninitrd /i\n");
        assert_eq!((c.linux, c.cmdline), (None, some("")));
        assert!(c.initrd.is_empty());
    }

    #[test]
    fn search_kinds_and_values() {
        // autorewritten
        for (line, found) in [
            ("search -u x", Some(("fs-uuid", "x"))),
            ("search --fs-uuid x", Some(("fs-uuid", "x"))),
            ("search --part-uuid x", Some(("part-uuid", "x"))),
            ("search -l x", Some(("label", "x"))),
            ("search --label x", Some(("label", "x"))),
            ("search -f /x", Some(("file", "/x"))),
            ("search --file /x", Some(("file", "/x"))),
            // The first kind, the last word that is no option.
            ("search -f -u a b --set=root", Some(("file", "b"))),
            ("search x", None),
            ("search -u", None),
        ] {
            let found = found.map(|(kind, value)| (kind.to_string(), value.to_string()));
            assert_eq!(embedded_search(line.as_bytes()), found, "{line}");
            let c = parse_grub_cfg(line);
            assert_eq!(c.search_kind.zip(c.search_value), found, "{line}");
        }
    }

    #[test]
    fn embedded_config() {
        // autorewritten
        let mut img = vec![0u8; 64];
        img.extend_from_slice(b"searching for nothing\0");
        img.extend_from_slice(b"search --no-floppy --fs-uuid --set=root 651004c4-7509-4853-b71c-cacc991d8c8d\nset prefix=($root)/boot/grub\n");
        img.extend(vec![0xffu8; 32]);
        assert_eq!(
            embedded_search(&img),
            Some((
                "fs-uuid".into(),
                "651004c4-7509-4853-b71c-cacc991d8c8d".into()
            ))
        );
        for (image, value) in [
            (&b"no such line"[..], None),
            // The line's end: \n, \r, NUL.
            (b"search -u x\ny", Some("x")),
            (b"search -u x\ry", Some("x")),
            (b"search -u x\0y", Some("x")),
            // Passed over: no UTF-8, no command; the next one may be in its line.
            (b"searching search -u x", Some("x")),
            (b"search -u \xff\nsearch -u x", Some("x")),
            (b"search \xff search -u x", Some("x")),
            (b"\xffresearch -u x", Some("x")),
        ] {
            let found = embedded_search(image).map(|(_, value)| value);
            assert_eq!(found.as_deref(), value, "{}", image.escape_ascii());
        }
    }

    /// A `compsize` that is still reading when the usual time limit is over.
    #[test]
    fn a_slow_compsize_is_waited_for() {
        struct Slow;
        impl crate::sys::Runner for Slow {
            fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
                self.run_within(prog, args, crate::sys::TIME_LIMIT)
            }
            fn run_within(&self, _: &str, _: &[&str], limit: Duration) -> Option<String> {
                (limit > Duration::from_secs(45)).then(|| "TOTAL 53% 1 2 3\n".into())
            }
        }
        let sys = Sys::new("/nowhere", Box::new(Slow), true);
        assert_eq!(sys.run("compsize", &[]), None);
        let said = compsize_json(&sys, "/b/root").map(|o| o.build().compact());
        let totals = r#"{"percent":53,"disk_bytes":1,"uncompressed_bytes":2,"referenced_bytes":3}"#;
        assert_eq!(said.as_deref(), Some(totals));
    }

    #[test]
    fn partsets_and_compsize() {
        // autorewritten
        assert_eq!(
            parse_partsets("efi 1111\nrootfs 2222\n\nvar 3333\n"),
            pairs(&[("efi", "1111"), ("rootfs", "2222"), ("var", "3333")])
        );
        assert_eq!(
            parse_partsets("# efi 1\n  #efi 1\nalone\n\tefi\t#1 more\r\n"),
            pairs(&[("efi", "#1")])
        );

        let out = "Processed 41234 files, 39012 regular extents (39500 refs), 18000 inline.\nType       Perc     Disk Usage   Uncompressed Referenced  \nTOTAL       46%      1649267441   3584327680   3600000000  \nnone       100%       400000000    400000000    400000000  \nzstd        39%      1249267441   3184327680   3200000000  \n";
        assert_eq!(
            parse_compsize(out),
            Some((46, 1_649_267_441, 3_584_327_680, 3_600_000_000))
        );
        assert_eq!(parse_compsize("  TOTAL 1% 2 3 4 5\n"), Some((1, 2, 3, 4)));
        for bad in [
            "Type Perc\n",
            "TOTAL 1% 2 3\nTOTAL 1% 2 3 4\n",
            "TOTAL 1% 2 x 4\n",
        ] {
            assert_eq!(parse_compsize(bad), None, "{bad:?}");
        }
    }

    // --- The dump ---

    #[test]
    fn paths_below_a_mount() {
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(join("/esp", "efi/boot"), "/esp/efi/boot");
        assert_eq!(join("/esp//", "efi"), "/esp/efi");
    }

    /// The eight, A booted and B's three mounted out of their places, so that
    /// they are read without a mount of dump's own.
    const MOUNTED: [(&str, &[&str]); 8] = [
        ("esp", &["/esp"]),
        ("efi-A", &["/efi"]),
        ("efi-B", &["/b/efi"]),
        ("rootfs-A", &["/"]),
        ("rootfs-B", &["/b/root"]),
        ("var-A", &["/var"]),
        ("var-B", &["/b/var"]),
        ("home", &["/home"]),
    ];

    /// systemctl's answers when no update runs.
    fn no_update() -> FakeRunner {
        FakeRunner::default()
            .with("systemctl is-active rauc.service", "inactive\n")
            .with("systemctl is-active atomupd.service", "inactive\n")
    }

    /// What `read` makes of T with the partitions PARTS, and what it says.
    fn dump(t: &Tree, runner: FakeRunner, parts: &[(&str, &[&str])]) -> (Dump, Vec<String>) {
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let own = crate::covered::OwnPlaces::new(&sys, &[], &|_| None, &|_| None);
        let d = read(&sys, Some(OS_ID), &[disk(parts)], &own).unwrap();
        (d, sys.warnings())
    }

    /// An image `efi_program` takes.
    fn program() -> Vec<u8> {
        let mut b = vec![0; 512];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c] = 0x40;
        b[0x40..0x46].copy_from_slice(b"PE\0\0\x64\x86");
        b
    }

    fn compact(v: &Value, path: &[&str]) -> String {
        v.at(path).map_or_else(|| "absent".into(), Value::compact)
    }

    #[test]
    fn another_system_is_passed_over() {
        // autorewritten
        let t = Tree::new("steamos-another");
        let runner = no_update();
        let calls = runner.calls.clone();
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let own = crate::covered::OwnPlaces::new(&sys, &[], &|_| None, &|_| None);
        for os in [None, Some("arch")] {
            assert!(read(&sys, os, &[disk(&MOUNTED)], &own).is_none());
        }
        assert!(sys.warnings().is_empty() && calls.borrow().is_empty());
    }

    #[test]
    fn the_esp_in_the_dump() {
        // autorewritten
        let t = Tree::new("steamos-esp");
        t.file("/esp/efi/steamos/steamcl.efi", "x")
            .file("/esp/efi/steamos/steamcl-version", "\n1.0\n")
            .file("/esp/efi/steamos/steamcl-menu", "")
            .file("/esp/efi/steamos/factory-reset/a.CFG", "")
            .file("/esp/efi/steamos/factory-reset/notes.txt", "")
            .file(
                "/esp/SteamOS/conf/A.conf",
                "title: old\nboot-other: 1\ntitle: new\nloader: \\own.efi\n",
            )
            .file("/efi/own.efi", program());
        let (d, _) = dump(&t, no_update(), &MOUNTED);
        assert_eq!(
            compact(&d.json, &["esp"]),
            r#"{"steamcl":true,"bootx64":false,"steamcl_version":"","flags":{"steamcl-restricted":false,"steamcl-verbose":false,"steamcl-menu":true,"steamcl-nvram-debug":false},"factory_reset":true,"factory_reset_files":["a.CFG"],"confs":{"A":{"title":"new","boot-other":"1","loader":"\\own.efi"},"B":null},"selected":"A","selected_fallback":true,"boot_other":{"A":true}}"#
        );
        assert_eq!(
            compact(&d.json, &["slots", "0", "loader"]),
            r#"{"value":"\\own.efi","path":"own.efi","efi_program":true}"#
        );
        assert_eq!(compact(&d.json, &["slots", "1", "loader"]), "null");
    }

    /// A slot whose efi partition was read and has no program isn't booted;
    /// one whose efi partition wasn't read may be.
    #[test]
    fn a_slot_without_a_loader_is_not_selected() {
        // autorewritten
        let t = Tree::new("steamos-no-loader");
        t.file("/esp/SteamOS/conf/A.conf", "boot-requested-at: 1\n")
            .file(
                "/esp/SteamOS/conf/B.conf",
                "boot-requested-at: 2\nloader: ../x\n",
            );
        let selected = |parts: &[(&str, &[&str])]| {
            let (d, _) = dump(&t, no_update(), parts);
            compact(&d.json, &["esp", "selected"])
        };
        assert_eq!(selected(&MOUNTED), "null");
        t.file("/efi/EFI/steamos/grubx64.efi", program());
        assert_eq!(selected(&MOUNTED), "\"A\"");
        let mut unread = MOUNTED;
        unread[2].1 = &[];
        assert_eq!(selected(&unread), "\"B\"");
        // (A path with `..` is refused, not looked for.)
        let (d, _) = dump(&t, no_update(), &MOUNTED);
        assert_eq!(
            compact(&d.json, &["slots", "1", "loader"]),
            r#"{"value":"../x","path":null,"efi_program":false}"#
        );
    }

    #[test]
    fn a_slot_in_the_dump() {
        // autorewritten
        let t = Tree::new("steamos-slot");
        t.file("/b/efi/EFI/steamos/grub.cfg", "search -l b\nlinux /k q\n")
            .file("/b/efi/EFI/steamos/grubx64.efi", "search -f /x")
            .file("/b/efi/SteamOS/partsets/self", "efi 1\n")
            .file("/b/efi/SteamOS/partsets/dev", "")
            .file("/b/efi/SteamOS/roothash", "")
            .file(
                "/b/root/etc/steamos-atomupd/manifest.json",
                r#"{"version":"3.8","build":7,"below":-1,"release":false,"half":1.5,"none":null,"list":[1],"object":{},"version":"3.9"}"#,
            )
            .file("/b/root/boot/vmlinuz-k1", "123")
            .file("/b/root/boot/initramfs-k1.img", "12345")
            .file("/b/root/boot/vmlinuz-vmlinuz-k2", "1")
            .file("/b/root/boot/amd-ucode.img", "")
            .file("/b/root/.ROOTFS_RW", "")
            .file("/b/var/lib/modules/k1/x", "")
            .file("/b/var/lib/dirlock/policies/p", "")
            .file("/boot/vmlinuz-booted", "");
        let runner = no_update()
            .with(
                "btrfs property get -ts /b/root ro",
                "x\n ro=true \nro=false\n",
            )
            .with("compsize -b -x /b/root", "TOTAL 46% 1 2 3\n");
        let (mut d, _) = dump(&t, runner, &MOUNTED);
        let slot = d.json.at_mut(&["slots", "1"]).unwrap();
        assert!(slot.get_str("etc_origins_walk_started").is_some());
        slot.put("etc_origins_walk_started", "then");
        let sha256 = crate::bytes::sha256_hex(b"search -f /x");
        assert_eq!(
            slot.compact(),
            [
                r#"{"slot":"B","booted":false"#,
                r#""grub_cfg":{"search_kind":"label","search_value":"b","linux":"/k","cmdline":"q","initrd":[]}"#,
                &format!(
                    r#""grubx64_efi":{{"bytes":12,"sha256":"{sha256}","efi_program":false,"embedded_search_kind":"file","embedded_search_value":"/x"}}"#
                ),
                r#""loader":null"#,
                r#""partsets":{"self":[{"name":"efi","partuuid":"1"}],"dev":[]}"#,
                r#""roothash":true"#,
                r#""manifest":{"version":"3.9","build":7,"below":-1,"release":false}"#,
                r#""ro":true"#,
                r#""rootfs_rw_marker":true"#,
                r#""vmlinuz":["vmlinuz-k1","vmlinuz-vmlinuz-k2"]"#,
                r#""initramfs":["initramfs-k1.img"]"#,
                r#""compsize":{"percent":46,"disk_bytes":1,"uncompressed_bytes":2,"referenced_bytes":3}"#,
                r#""etc_origins":[],"etc_origins_unpaired":0,"etc_origins_seen_unpaired":[]"#,
                r#""etc_origins_walk_errors":0,"etc_origins_walk_started":"then","etc_origins_upper_absent":true"#,
                r#""modules":["k1"],"dirlock":true"#,
                r#""read":{"efi":true,"rootfs":true,"var":true}}"#,
            ]
            .join(",")
        );
        // The other slot's kernels only.
        let kernels: Vec<String> = d.kernels.iter().map(Value::compact).collect();
        assert_eq!(
            kernels,
            [
                r#"{"version":"k1","dir":"/var/mnt/boot","slot":"B","vmlinuz_bytes":3,"initrd_bytes":5,"config":false,"running":false,"modules_installed":null}"#,
                r#"{"version":"k2","dir":"/var/mnt/boot","slot":"B","vmlinuz_bytes":1,"initrd_bytes":null,"config":false,"running":false,"modules_installed":null}"#,
            ]
        );
        assert_eq!(
            compact(&d.json, &["slots", "0", "vmlinuz"]),
            r#"["vmlinuz-booted"]"#
        );
    }

    #[test]
    fn a_manifest_that_is_no_object() {
        let t = Tree::new("steamos-manifest");
        t.file("/etc/steamos-atomupd/manifest.json", "[1]");
        let (d, _) = dump(&t, no_update(), &MOUNTED);
        assert_eq!(
            compact(&d.json, &["slots", "0", "manifest"]),
            r#"{"unparsed":true}"#
        );
        assert_eq!(compact(&d.json, &["slots", "1", "manifest"]), "null");
    }

    /// The eight in the backup tree: read where they are mounted only if that
    /// is their place there.
    #[test]
    fn the_backup_sources() {
        // autorewritten
        let t = Tree::new("steamos-sources");
        let (d, said) = dump(&t, no_update(), &MOUNTED);
        assert!(said.is_empty(), "{said:?}");
        let hint = |label: &str| Some(format!("/dev/disk/by-partlabel/{label}"));
        for (source, (path, from, mount, note)) in d.sources.iter().zip([
            ("/", Some("/"), None, "SteamOS's booted rootfs"),
            ("/efi", Some("/efi"), None, "SteamOS: an automount"),
            ("/esp", Some("/esp"), None, "SteamOS: an automount"),
            ("/home", Some("/home"), None, "SteamOS: one of the eight"),
            ("/var", Some("/var"), None, "SteamOS: one of the eight"),
            ("/var/mnt", None, hint("rootfs-B"), "SteamOS's other slot"),
            ("/var/mnt/efi", None, hint("efi-B"), "SteamOS's other slot"),
            ("/var/mnt/var", None, hint("var-B"), "SteamOS's other slot"),
        ]) {
            assert_eq!(source.path, path);
            assert_eq!(source.from.as_deref(), from, "{path}");
            assert_eq!(
                source.mount.as_ref().map(|m| m.device.clone()),
                mount,
                "{path}"
            );
            assert!(source.note.as_ref().unwrap().starts_with(note), "{path}");
        }
        assert_eq!(d.sources.len(), 8);
        assert_eq!(d.sources[0].subvol.as_deref(), Some("/"));
        assert_eq!(d.sources[1].subvol, None);
        assert_eq!(d.sources[5].source, "/dev/vda5");
        assert_eq!(
            d.devices,
            [
                "vda1", "vda2", "vda3", "vda4", "vda5", "vda6", "vda7", "vda8"
            ]
        );
        let keys: Vec<&str> = d
            .json
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, _)| &**key)
            .collect();
        assert_eq!(
            keys,
            [
                "self",
                "other",
                "roles",
                "missing_roles",
                "other_partitions",
                "esp",
                "slots",
                "pending",
                "mounts_skipped",
                "warnings",
                "warning_codes"
            ]
        );
    }

    /// What dump says, and in what order.
    #[test]
    fn what_is_said() {
        // autorewritten
        let t = Tree::new("steamos-said");
        let begins = |said: &[String], with: &[&str]| {
            assert_eq!(said.len(), with.len(), "{said:#?}");
            for (text, start) in said.iter().zip(with) {
                assert!(text.starts_with(start), "{text:?} doesn't begin {start:?}");
            }
        };
        // Two missing, no answer about rauc, and a mount that fails.
        let mut parts = MOUNTED;
        parts[2].1 = &[];
        let parts: Vec<_> = parts
            .into_iter()
            .filter(|(label, _)| !["home", "var-A"].contains(label))
            .collect();
        let silent = no_update().with("systemctl is-active rauc.service", "\n");
        let (d, said) = dump(&t, silent, &parts);
        begins(
            &said,
            &[
                "SteamOS: the disk holding / has no partition named var-A, home: load refuses",
                "SteamOS: systemctl gave no answer about rauc.service, so",
                "SteamOS: a read-only mount of efi-B (/dev/vda3) at /run/bko-holt/steamos-efi-B failed, so",
                "SteamOS: efi-B couldn't be read, so",
            ],
        );
        assert_eq!(compact(&d.json, &["missing_roles"]), r#"["var-A","home"]"#);
        assert_eq!(compact(&d.json, &["pending", "rauc_active"]), "null");
        assert_eq!(
            compact(&d.json, &["slots", "1", "read"]),
            r#"{"efi":false,"rootfs":true,"var":true}"#
        );
        assert_eq!(compact(&d.json, &["slots", "1", "grub_cfg"]), "absent");

        // An update being written, or about to be: no mount is tried, and
        // what is unread for that isn't said again.
        for state in ["active\n", "activating\n"] {
            let runner = no_update().with("systemctl is-active rauc.service", state);
            let calls = runner.calls.clone();
            let mut parts = MOUNTED;
            (parts[0].1, parts[2].1) = (&[], &[]);
            let (d, said) = dump(&t, runner, &parts);
            begins(&said, &["SteamOS: rauc.service is active (an update"]);
            assert!(!calls.borrow().iter().any(|c| c.starts_with("mount")));
            assert_eq!(compact(&d.json, &["mounts_skipped"]), "true");
            assert_eq!(
                compact(&d.json, &["pending"]),
                r#"{"reboot_for_update":false,"sync_trigger":false,"sync_trigger_slot":null,"rauc_active":true,"atomupd_active":false}"#
            );
        }
    }

    #[test]
    fn add_to_boot_marks_slots() {
        // autorewritten
        let parsed = |text: &str| crate::json::parse(text).unwrap();
        let mut d = Dump {
            json: parsed(r#"{"self": "B"}"#),
            sources: vec![],
            devices: vec![],
            kernels: vec![parsed(r#"{"version": "linux-neptune-612", "slot": "A"}"#)],
            btrfs_profiles: vec![],
            btrfs_top_levels: vec![],
        };
        let boot = parsed(
            r#"{"loader": {}, "kernels": {"installed": [{"version": "linux-neptune-72"}, {"slot": "Z"}, {"slot": null}], "symlinks": {}}}"#,
        );
        assert_eq!(
            add_to_boot(boot.clone(), Some(&d)).compact(),
            r#"{"loader":{},"kernels":{"installed":[{"version":"linux-neptune-72","slot":"B"},{"slot":"Z"},{"slot":null},{"version":"linux-neptune-612","slot":"A"}],"symlinks":{}},"steamos":{"self":"B"}}"#
        );
        assert_eq!(add_to_boot(boot.clone(), None), boot);
        assert_eq!(
            add_to_boot(parsed("{}"), Some(&d)).compact(),
            r#"{"steamos":{"self":"B"}}"#
        );
        // No booted slot known: no mark, the others all the same.
        d.json = parsed("{}");
        assert_eq!(
            add_to_boot(parsed(r#"{"kernels": {"installed": [{}]}}"#), Some(&d)).compact(),
            r#"{"kernels":{"installed":[{},{"version":"linux-neptune-612","slot":"A"}]},"steamos":{}}"#
        );
    }

    #[test]
    fn refusals_are_joined() {
        // autorewritten
        let said = |refusals: &str| {
            let dump = format!(r#"{{"boot": {{"steamos": {{"refusals": {refusals}}}}}}}"#);
            refusal(&crate::json::parse(&dump).unwrap())
        };
        assert_eq!(
            said(r#"["one", 2, "three"]"#).as_deref(),
            Some("one; three")
        );
        assert_eq!(said("[]"), None);
        assert_eq!(said("[2]"), None);
        assert_eq!(said("null"), None);
        assert_eq!(refusal(&Value::Null), None);
    }
}
