//! A pool's datasets and zvols, their properties and their encryption keys,
//! and the keystores that hold such keys.

use super::Builder;
use super::cmd::{Cmd, OnMark, mark_on, safe_target_subpath, zvol_of, zvol_wait};
use super::keys::temp_key_name;
use super::names::{num, s};
use crate::json::Value;
use crate::load::codes::{Problem, ProblemCode};
use crate::load::layout::Layout;
use crate::load::{RUN_DIR, shell_quote};

/// Where format mounts what holds a pool's key file (`Builder::keystores`).
pub(crate) const KEYSTORE: &str = "keystore";

/// The volumes of the pool POOL that are devices in LAYOUT: (zdN, dataset).
pub(crate) fn zvols_of(layout: &Layout, pool: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    for d in layout.arr(&["storage", "disks"]) {
        let Some(name) = s(d, "name") else { continue };
        let links = d.arr_at(&["links"]).iter().filter_map(Value::as_str);
        let zvols = links.filter_map(zvol_of).filter(|ds| pool_of(ds) == pool);
        out.extend(zvols.map(|ds| (name.clone(), ds)));
    }
    out
}

/// The pool that dataset DS is in.
fn pool_of(ds: &str) -> &str {
    ds.split('/').next().unwrap_or(ds)
}

/// The datasets above DS, the nearest first.
fn parents(ds: &str) -> impl Iterator<Item = &str> {
    ds.rmatch_indices('/').map(|(i, _)| &ds[..i])
}

/// Whether SET has property K.
fn has(set: &[(String, String)], k: &str) -> bool {
    set.iter().any(|(x, _)| x == k)
}

/// Whether dataset DS is an encryption root: its key is its own.
fn is_encryption_root(ds: &Value) -> bool {
    ds.get_str("encryptionroot") == Some(ds.get_str("name").unwrap_or_default())
}

/// Whether dataset DS is a volume.
fn is_volume(ds: &Value) -> bool {
    ds.get_str("type") == Some("volume")
}

/// Whether the key format FMT is of a random key, which load can make anew.
fn is_random_key(fmt: &str) -> bool {
    matches!(fmt, "raw" | "hex")
}

/// The problem that encryption root NAME needs a key from the user; KEPT:
/// where the source keeps its own.
fn key_needed(name: &str, kept: Option<String>) -> Problem {
    let text = format!(
        "ZFS encryption root {name}: give its new key with --key-file {name}=FILE{}",
        kept.unwrap_or_default()
    );
    Problem::new(ProblemCode::KeyNeeded, text)
        .with("name", name)
        .with("group", name)
        .with("kind", "zfs")
}

/// A mount point without a / at its end.
fn trimmed(p: &str) -> &str {
    if p == "/" { p } else { p.trim_end_matches('/') }
}

/// Where an encryption root's new key goes (`Builder::keystores`).
struct Keystore {
    /// The source device with the file system that holds the source's key
    /// file, as its mount named it, and its node here.
    src: String,
    mounted: String,
    node: String,
    /// The key file on the source, and what of that is below the mount.
    path: String,
    below: String,
    /// The new key.
    key: String,
}

/// Where format puts the key of encryption root ROOT: BELOW in the file
/// system on NODE.
pub(crate) struct KeyPlace {
    pub root: String,
    pub node: String,
    pub below: std::path::PathBuf,
}

/// Why an encryption root's new key goes nowhere.
enum NoKeystore {
    /// Nothing the restore leaves alone holds the source's: the user gives a
    /// random key.
    NotHere,
    /// A problem.
    NotMade(String),
}

/// Dataset properties `zfs create -o` can't take.
const DS_PROPS_SKIP: [&str; 9] = [
    "pbkdf2salt",
    "objsetid",
    "guid",
    "createtxg",
    "keystatus",
    "encryptionroot",
    "mounted",
    // How many file systems and snapshots there are, which zfs keeps on every
    // dataset once a `filesystem_limit` or `snapshot_limit` is set anywhere
    // above it, and lists as its own (source `local`): zfs refuses a create
    // that names them.
    "filesystem_count",
    "snapshot_count",
];

impl Builder<'_> {
    /// An encryption root whose key is a file (keyformat raw or hex) that
    /// --key-file doesn't give: a new random key, which the restored
    /// system finds where the source kept it (see `keystores()`).
    pub(super) fn new_key(&mut self, ds: &Value, out: &mut Vec<Cmd>) {
        // autorewritten
        let name = ds.get_str("name").unwrap_or_default();
        let fmt = ds.get_str("keyformat").unwrap_or_default();
        if !is_encryption_root(ds) || self.opts.key_file(name).is_some() || !is_random_key(fmt) {
            return;
        }
        let Some(file) = temp_key_name(name) else {
            self.problems.push(format!(
                "ZFS encryption root {name:?}: invalid dataset name"
            ));
            return;
        };
        let dir = format!("{RUN_DIR}/keys");
        let key = shell_quote(&format!("{dir}/{file}"));
        let make = if fmt == "raw" {
            format!("umask 077; head -c 32 /dev/urandom > {key}")
        } else {
            format!("umask 077; od -An -tx1 -N32 /dev/urandom | tr -d ' \\n' > {key}")
        };
        out.push(Cmd::new(&["mkdir", "-p", "-m", "700", &dir]));
        out.push(Cmd::new(&["sh", "-c", &make]).why(format!(
            "ZFS encryption root {name}: a new {fmt} key (the data is all rewritten by the restore)"
        )));
    }

    /// The dump's record of dataset NAME.
    pub(in crate::load) fn dataset(&self, name: &str) -> Option<Value> {
        let all = self.layout.arr(&["storage", "zfs", "tools", "datasets"]);
        all.iter()
            .find(|d| d.get_str("name") == Some(name))
            .cloned()
    }

    /// What dataset NAME, made with no word of the create-time property K
    /// (normalization, utf8only, casesensitivity), takes from its parent as
    /// load makes it: the nearest ancestor's own value in the dump, which
    /// `ds_props` gives each it makes.  None for a pool's own dataset, or
    /// when no ancestor has the field.
    fn zpl_inherited(&self, name: &str, k: &str) -> Option<String> {
        parents(name)
            .filter_map(|p| s(&self.dataset(p)?, k))
            .find(|v| v != "-")
    }

    /// A dataset's own properties for `zfs create -o` / `zpool create -O`.
    /// Encryption keys come from --key-file or a temporary key file.
    pub(super) fn ds_props(&mut self, ds: &Value, _root: bool) -> Vec<(String, String)> {
        // autorewritten
        let name = ds.get_str("name").unwrap_or_default();
        let mut set = self.listed_props(ds, name);
        self.creation_props(ds, name, &mut set);
        // Not encrypted under an encrypted parent (Ubuntu's keystore zvol,
        // which holds the parent's key): says so, or it would inherit.
        let is_encrypted = |d: Value| d.get_str("encryption").is_some_and(|e| e != "off");
        if ds.get_str("encryption") == Some("off")
            && !has(&set, "encryption")
            && parents(name)
                .filter_map(|p| self.dataset(p))
                .any(is_encrypted)
        {
            set.push(("encryption".into(), "off".into()));
        }
        if is_encryption_root(ds) {
            self.encryption_props(ds, name, &mut set);
        }
        set
    }

    /// The properties `zfs get -s local` lists of dataset DS (NAME), but for
    /// those set at the end of the boot stage.
    fn listed_props(&mut self, ds: &Value, name: &str) -> Vec<(String, String)> {
        // autorewritten
        let mut set = vec![];
        let listed = ds.get("properties").and_then(Value::as_object);
        for (k, v) in listed.into_iter().flatten() {
            let of_root = matches!(k.as_str(), "encryption" | "keyformat" | "pbkdf2iters");
            if DS_PROPS_SKIP.contains(&k.as_str())
                || k == "keylocation"
                || (of_root && !is_encryption_root(ds))
            {
                continue;
            }
            let value = v.get("value");
            let mut value = value
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| value.and_then(Value::as_u64).map(|n| n.to_string()))
                .unwrap_or_default();
            if self.set_later(name, k, &value) {
                continue;
            }
            let openzfs = self.fam.is_none_or(crate::other::Family::on_linux)
                || self.fam == Some(crate::other::Family::FreeBsd);
            if k == "xattr" && value == "on" && openzfs && self.xattr_on_was_dir(name) {
                value = "dir".into();
            }
            set.push((k.clone(), value));
        }
        set
    }

    /// Whether property K=VALUE of dataset NAME would be in the restore's way,
    /// and so is set at the end of the boot stage (noted here):
    /// - readonly=on: nothing can be restored into it.
    /// - A quota: what it counts can be more here than on the source (its
    ///   files were written before `compression` or `copies` was changed, or
    ///   shared blocks), and the restore would stop at it.
    fn set_later(&mut self, name: &str, k: &str, value: &str) -> bool {
        // autorewritten
        let here = self.zname(name);
        if k == "readonly" && value == "on" {
            if !self.readonly_later.contains(&here) {
                self.readonly_later.push(here);
            }
            return true;
        }
        let is_quota = matches!(k, "quota" | "refquota");
        if is_quota && value.parse().is_ok_and(|n: u64| n > 0) {
            let c = crate::load::zfs_be::quota_cmd(k, value, &here);
            if !self.rules_later.iter().any(|x| x.argv == c.argv) {
                self.rules_later.push(c);
            }
            return true;
        }
        false
    }

    /// Adds to SET the properties of dataset DS (NAME) that are set only when
    /// one is made, which `zfs get -s local` doesn't list: Debian's and
    /// Ubuntu's root pools have normalization=formD and utf8only=on.
    fn creation_props(&self, ds: &Value, name: &str, set: &mut Vec<(String, String)>) {
        // autorewritten
        if is_volume(ds) {
            if let Some(bytes) = num(ds, "volblocksize").filter(|_| !has(set, "volblocksize")) {
                set.push(("volblocksize".into(), bytes.to_string()));
            }
            return;
        }
        for (k, default) in [
            ("normalization", "none"),
            ("utf8only", "off"),
            ("casesensitivity", "sensitive"),
        ] {
            let Some(v) = s(ds, k).filter(|v| v != "-") else {
                continue;
            };
            // A new dataset takes these from its parent, not from the
            // default (audit zfs-7): `normalization=none utf8only=off`
            // under Ubuntu's formD rpool, for names that aren't UTF-8.
            // So also said where the parent's, as made, differ.
            let differs = v != default || self.zpl_inherited(name, k).is_some_and(|p| p != v);
            if differs && !has(set, k) {
                set.push((k.into(), v));
            }
        }
    }

    /// Adds to SET how encryption root DS (NAME) is encrypted: set at
    /// creation, so `zfs get -s local` doesn't list them; the dump has them as
    /// the dataset's own fields.
    fn encryption_props(&mut self, ds: &Value, name: &str, set: &mut Vec<(String, String)>) {
        // autorewritten
        for k in ["encryption", "keyformat"] {
            let own = s(ds, k).filter(|v| v != "none" && v != "off");
            if let Some(v) = own.filter(|_| !has(set, k)) {
                set.push((k.into(), v));
            }
        }
        let key = match self.opts.key_file(name) {
            Some(file) => file.to_string(),
            None => {
                if !is_random_key(ds.get_str("keyformat").unwrap_or_default()) {
                    // A passphrase kept in a file inside the encrypted
                    // datasets (ZFSBootMenu's /etc/zfs/zroot.key) can't
                    // be read before they exist.
                    let kept = self.key_file_kept(ds).map(|p| {
                        format!(" (the source keeps its passphrase in {p}: give that passphrase)")
                    });
                    self.coded(key_needed(name, kept));
                }
                format!("{RUN_DIR}/keys/{}", name.replace('/', "_"))
            }
        };
        set.push(("keylocation".into(), format!("file://{key}")));
    }

    /// An encryption root whose key file lives on a filesystem this layout
    /// makes (Ubuntu's keystore: /run/keystore/rpool/system.key on LUKS on
    /// the zvol rpool/keystore): its new key goes there, so the restored
    /// system finds it where the source's was.  Only a mount that the dump
    /// leaves out of the backup is written: the deepest device-backed mount
    /// above the key file, not in fstab, at /run or under it (report.rs
    /// `not_backed_up()`'s rule).  Any other mount is backed up, so the
    /// restore would write the old key over the new one: a random raw/hex
    /// key then needs --key-file (refuse), and a given key or passphrase
    /// comes back with the restore, as backed up.
    pub(super) fn keystores(&mut self, out: &mut Vec<Cmd>) {
        // autorewritten
        for ds in self.layout.arr(&["storage", "zfs", "tools", "datasets"]) {
            let name = ds.get_str("name").unwrap_or_default();
            if !is_encryption_root(ds) || !self.pools.contains(&self.zname(pool_of(name))) {
                continue;
            }
            match self.keystore_of(ds, name) {
                Ok(store) => {
                    self.fill_keystore(name, &store, out);
                    self.key_places.push(KeyPlace {
                        root: name.to_string(),
                        node: store.node,
                        below: store.below.into(),
                    });
                }
                Err(NoKeystore::NotMade(why)) => self.problem_once(why),
                Err(NoKeystore::NotHere) => {
                    let fmt = ds.get_str("keyformat").unwrap_or_default();
                    if self.opts.key_file(name).is_none() && is_random_key(fmt) {
                        let kept = self.key_file_kept(ds).map(|p| {
                            format!(" (the source keeps its {fmt} key in {p}: give that key)")
                        });
                        self.problem_once_coded(key_needed(name, kept));
                    }
                }
            }
        }
    }

    /// The keystore of encryption root DS (NAME).
    fn keystore_of(&self, ds: &Value, name: &str) -> Result<Keystore, NoKeystore> {
        // autorewritten
        let path = ds
            .get_str("keylocation")
            .and_then(|l| l.strip_prefix("file://"))
            .filter(|p| safe_target_subpath(p))
            .ok_or(NoKeystore::NotHere)?;
        let is_above =
            |at: &str| at == "/" || path.starts_with(&format!("{}/", at.trim_end_matches('/')));
        let (at, mounted, device) = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .filter_map(|m| {
                Some((
                    m.get_str("target")?,
                    m.get_str("source")?,
                    m.get_str("device"),
                ))
            })
            .filter(|(at, _, _)| is_above(at))
            .max_by_key(|(at, _, _)| trimmed(at).len())
            .ok_or(NoKeystore::NotHere)?;
        let base = trimmed(at);
        let in_fstab = self.layout.arr(&["storage", "fstab"]).iter().any(|e| {
            e.get_str("type") != Some("swap") && e.get_str("file").map(trimmed) == Some(base)
        });
        if in_fstab || (base != "/run" && !base.starts_with("/run/")) {
            return Err(NoKeystore::NotHere);
        }
        let src = self.mounted_device(mounted, device);
        // Boot points keylocation at it, so it must be formatted here.
        let node = src
            .as_deref()
            .and_then(|src| self.names.dev(src))
            .filter(|node| self.filesystems.iter().any(|(made, _, _)| made == node));
        let (Some(src), Some(node)) = (src, node) else {
            return Err(if mounted.starts_with("/dev/") || device.is_some() {
                NoKeystore::NotMade(format!(
                    "ZFS encryption root {name}: its key file {path} lives on {mounted}, which this layout doesn't format"
                ))
            } else {
                NoKeystore::NotHere
            });
        };
        let key = match self.opts.key_file(name) {
            Some(file) => file.to_string(),
            None => {
                let file = temp_key_name(name).ok_or(NoKeystore::NotHere)?;
                format!("{RUN_DIR}/keys/{file}")
            }
        };
        Ok(Keystore {
            src,
            mounted: mounted.to_string(),
            node,
            path: path.to_string(),
            below: path[at.trim_end_matches('/').len()..].to_string(),
            key,
        })
    }

    /// The source device of a mount from SOURCE, on DEVICE as the dump has it.
    fn mounted_device(&self, source: &str, device: Option<&str>) -> Option<String> {
        // autorewritten
        if let Some(d) = device.filter(|d| self.names.dev(d).is_some()) {
            return Some(d.to_string());
        }
        self.names.src_of_path(source).or_else(|| {
            let is_it = |name: &str| source.strip_prefix("/dev/") == Some(name);
            ["dm_devices", "md_arrays", "disks"]
                .iter()
                .flat_map(|section| self.layout.arr(&["storage", section]))
                .find_map(|d| {
                    let name = d.get_str("name")?;
                    if is_it(name) || d.str_at(&["dm", "mapper_path"]) == Some(source) {
                        return Some(name);
                    }
                    let parts = d.arr_at(&["partitions"]).iter();
                    parts.filter_map(|p| p.get_str("name")).find(|p| is_it(p))
                })
                .map(str::to_string)
        })
    }

    /// Puts encryption root NAME's new key in STORE.
    fn fill_keystore(&self, name: &str, store: &Keystore, out: &mut Vec<Cmd>) {
        // autorewritten
        let mnt = format!("{RUN_DIR}/{KEYSTORE}");
        let dest = format!("{mnt}{}", store.below);
        let dir = dest.rsplit_once('/').map_or(mnt.as_str(), |(dir, _)| dir);
        let from = out.len();
        out.extend([
            Cmd::new(&["mkdir", "-p", &mnt]),
            Cmd::new(&["mount", &store.node, &mnt]).why(format!(
                "{name}'s key file {} lives on {}",
                store.path, store.mounted
            )),
            Cmd::new(&["mkdir", "-p", dir]),
            Cmd::new(&["install", "-m", "400", &store.key, &dest]),
            Cmd::new(&["umount", &mnt]),
        ]);
        mark_on(out, from, &self.disks_under(&store.src));
    }

    /// The pools' datasets, made in the order of their names.
    pub(super) fn datasets(&mut self, out: &mut Vec<Cmd>) {
        // autorewritten
        let pools = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"]);
        let all = self.layout.arr(&["storage", "zfs", "tools", "datasets"]);
        let name_of = |ds: &Value| s(ds, "name").unwrap_or_default();
        let mut all: Vec<&Value> = all.iter().collect();
        all.sort_by_key(|ds| name_of(ds));
        let mut on = OnMark::at(out.len());
        for ds in all {
            let name = name_of(ds);
            on.next(out, self.pool_disks(pool_of(&name)));
            // The root dataset came with zpool create; zvols with assemble.
            let is_pool = pools.iter().any(|p| p.get_str("name") == Some(&name));
            if !is_pool && !self.datasets.contains(&self.zname(&name)) {
                self.make_dataset(ds, out);
            }
        }
        on.done(out);
        for p in pools {
            let bootfs = p.str_at(&["properties", "bootfs"]).filter(|b| *b != "-");
            let (Some(pool), Some(bootfs)) = (p.get_str("name"), bootfs) else {
                continue;
            };
            let made = self.bootfs_made(pool, bootfs);
            let set = format!("bootfs={}", self.zname(&made));
            out.push(
                Cmd::new(&["zpool", "set", &set, &self.zname(pool)]).made_on(self.pool_disks(pool)),
            );
        }
        self.clone_notes();
        self.illumos_be_notes();
        self.unbacked_bootfs_note();
        self.unmounted_note();
    }

    /// Makes dataset or zvol DS, not mounted.
    pub(super) fn make_dataset(&mut self, ds: &Value, out: &mut Vec<Cmd>) {
        // autorewritten
        let name = ds.get_str("name").unwrap_or_default();
        self.foreign_key_problem(ds, name);
        self.new_key(ds, out);
        let is_illumos = self.fam == Some(crate::other::Family::Illumos);
        let mut argv = vec!["zfs".to_string(), "create".into()];
        if is_volume(ds) {
            argv.extend(self.volume_options(ds, name));
        } else if !is_illumos {
            // (Don't mount it; zfs refuses this for a volume.)
            argv.push("-u".into());
        }
        let set = self.ds_props(ds, false).into_iter();
        let set = set.filter(|(k, _)| k != "volsize");
        argv.extend(set.flat_map(|(k, v)| ["-o".into(), format!("{k}={v}")]));
        let here = self.zname(name);
        argv.push(here.clone());
        out.push(Cmd::new(&argv));
        if is_volume(ds) {
            // (volmode=none: no device node, nothing to wait for.)
            let has_node = !argv.iter().any(|a| a == "volmode=none");
            if has_node && self.fam.is_none_or(crate::other::Family::on_linux) {
                out.push(zvol_wait(&here));
            }
        } else if is_illumos {
            // illumos' zfs create has no -u: what it mounted, unmounted
            // (mount mounts every dataset in order).
            let q = shell_quote(&here);
            let unmount =
                format!("[ \"$(zfs get -H -o value mounted {q})\" != yes ] || zfs unmount {q}");
            out.push(Cmd::new(&["sh", "-c", &unmount]));
        }
        out.extend(self.zvol_newfs(ds, &here));
        self.rules_later
            .extend(crate::load::zfs_be::rule_cmds(ds, &here));
        self.datasets.push(here);
    }

    /// A clone keeps its origin's key, so the encryption root of DS (NAME) can
    /// be a dataset that is neither it nor a parent of it (audit zfs-2).
    /// Made as datasets are made here, it would be unencrypted and its files
    /// restored in clear: refused.
    fn foreign_key_problem(&mut self, ds: &Value, name: &str) {
        // autorewritten
        let Some(root) = ds.get_str("encryptionroot") else {
            return;
        };
        let is_its_own = root == name || name.starts_with(&format!("{root}/"));
        if matches!(root, "" | "-") || is_its_own || ds.get_str("encryption") == Some("off") {
            return;
        }
        let origin = ds
            .get_str("origin")
            .filter(|o| *o != "-")
            .map(|o| format!(" (a clone of {o})"))
            .unwrap_or_default();
        self.problem_once(format!("ZFS dataset {name}{origin} is encrypted with the key of {root}, which is neither it nor one of its parents: load can't make it so, and made otherwise it would be unencrypted, its files restored in clear; on the source, copy its files into a dataset that isn't a clone, under an encryption root that is it or one of its parents, then dump and back up again"));
    }

    /// `zfs create`'s options for zvol DS (NAME), and the note that it comes
    /// back empty.
    fn volume_options(&mut self, ds: &Value, name: &str) -> Vec<String> {
        // autorewritten
        let mut argv = Vec::new();
        // Sparse on the source (`zfs create -s`): no refreservation
        // set or received, where a thick one has it (audit cmds-6,
        // zfs-4).  Without -s, zfs reserves the whole volume, which
        // a pool that held it sparse may not have room for.
        // (No properties at all: `zfs get` failed at dump, so unknown.)
        let listed = ds.get("properties").and_then(Value::as_object);
        if listed.is_some_and(|p| !p.is_empty() && !p.iter().any(|(k, _)| k == "refreservation")) {
            argv.push("-s".into());
        }
        argv.extend(["-V".into(), num(ds, "volsize").unwrap_or(0).to_string()]);
        let note = if ds.get("ufs").is_some_and(|u| !u.is_null()) {
            self.zvol_ufs_said(ds, name)
        } else {
            let packages = ["boot", "packages", "pve-manager"];
            let pve = if self.layout.str_at(&packages).is_some() {
                "; Proxmox: VM disks are vzdump's or Proxmox Backup Server's to back up"
            } else {
                ""
            };
            format!("ZFS volume {name}: made empty; archivers back up files, not zvols{pve}")
        };
        self.notes.push(note);
        argv
    }

    /// A dataset's name here: its pool's in-core name when that differs
    /// (`Mapping::pool_names`).
    pub(crate) fn zname(&self, ds: &str) -> String {
        let pool = pool_of(ds);
        let mut renamed = self.names.mapping.pool_names.iter();
        match renamed.find(|(source, _)| source == pool) {
            Some((_, here)) => format!("{here}{}", &ds[pool.len()..]),
            None => ds.to_string(),
        }
    }
}
