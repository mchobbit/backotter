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
        for l in d
            .get("links")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some(ds) = zvol_of(l).filter(|ds| ds.split('/').next() == Some(pool)) {
                out.push((name.clone(), ds));
            }
        }
    }
    out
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
        let name = s(ds, "name").unwrap_or_default();
        let fmt = s(ds, "keyformat").unwrap_or_default();
        if s(ds, "encryptionroot").as_deref() != Some(name.as_str())
            || self.opts.key_file(&name).is_some()
            || !matches!(fmt.as_str(), "raw" | "hex")
        {
            return;
        }
        let key_name = name.replace('/', "_");
        if key_name.is_empty() || matches!(key_name.as_str(), "." | "..") || key_name.contains('\0')
        {
            self.problems.push(format!(
                "ZFS encryption root {name:?}: invalid dataset name"
            ));
            return;
        }
        let key = format!("{RUN_DIR}/keys/{key_name}");
        let qkey = shell_quote(&key);
        out.push(Cmd::new(&[
            "mkdir",
            "-p",
            "-m",
            "700",
            &format!("{RUN_DIR}/keys"),
        ]));
        let make_key = if fmt == "raw" {
            format!("head -c 32 /dev/urandom > {qkey}")
        } else {
            format!("od -An -tx1 -N32 /dev/urandom | tr -d ' \\n' > {qkey}")
        };
        out.push(Cmd::new(&["sh", "-c", &format!("umask 077; {make_key}")]).why(format!("ZFS encryption root {name}: a new {fmt} key (the data is all rewritten by the restore)")));
    }

    pub(in crate::load) fn dataset(&self, name: &str) -> Option<Value> {
        self.layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)?
            .iter()
            .find(|d| s(d, "name").as_deref() == Some(name))
            .cloned()
    }

    /// What dataset NAME, made with no word of the create-time property K
    /// (normalization, utf8only, casesensitivity), takes from its parent as
    /// load makes it: the nearest ancestor's own value in the dump, which
    /// `ds_props` gives each it makes.  None for a pool's own dataset, or
    /// when no ancestor has the field.
    fn zpl_inherited(&self, name: &str, k: &str) -> Option<String> {
        let mut p = name;
        while let Some((parent, _)) = p.rsplit_once('/') {
            if let Some(v) = self
                .dataset(parent)
                .and_then(|d| s(&d, k))
                .filter(|v| v != "-")
            {
                return Some(v);
            }
            p = parent;
        }
        None
    }

    /// A dataset's own properties for `zfs create -o` / `zpool create -O`.
    /// Encryption keys come from --key-file or a temporary key file.
    pub(super) fn ds_props(&mut self, ds: &Value, _root: bool) -> Vec<(String, String)> {
        let name = s(ds, "name").unwrap_or_default();
        let mut out = vec![];
        let is_enc_root = s(ds, "encryptionroot").as_deref() == Some(name.as_str());
        for (k, v) in ds
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if DS_PROPS_SKIP.contains(&k.as_str()) {
                continue;
            }
            let val = v
                .get("value")
                .and_then(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .or_else(|| x.as_u64().map(|n| n.to_string()))
                })
                .unwrap_or_default();
            if k == "keylocation" {
                continue;
            }
            if matches!(k.as_str(), "encryption" | "keyformat" | "pbkdf2iters") && !is_enc_root {
                continue;
            }
            // A read-only dataset can't be restored into: made writable,
            // and read-only again at the end of the boot stage.
            if k == "readonly" && val == "on" {
                let here = self.zname(&name);
                if !self.readonly_later.contains(&here) {
                    self.readonly_later.push(here);
                }
                continue;
            }
            // What a quota counts can be more here than on the source (its
            // files were written before `compression` or `copies` was changed,
            // or shared blocks): the restore would stop at it.  Set at the end
            // of the boot stage.
            if matches!(k.as_str(), "quota" | "refquota") && val.parse().is_ok_and(|n: u64| n > 0) {
                let c = crate::load::zfs_be::quota_cmd(k, &val, &self.zname(&name));
                if !self.rules_later.iter().any(|x| x.argv == c.argv) {
                    self.rules_later.push(c);
                }
                continue;
            }
            let openzfs = self.fam.is_none_or(crate::other::Family::on_linux)
                || self.fam == Some(crate::other::Family::FreeBsd);
            let val = if k == "xattr" && val == "on" && openzfs && self.xattr_on_was_dir(&name) {
                "dir".into()
            } else {
                val
            };
            out.push((k.clone(), val));
        }
        // Properties set only when a dataset is made, which `zfs get -s
        // local` doesn't list: Debian's and Ubuntu's root pools have
        // normalization=formD and utf8only=on.
        if s(ds, "type").as_deref() == Some("volume") {
            if let Some(b) =
                num(ds, "volblocksize").filter(|_| !out.iter().any(|(k, _)| k == "volblocksize"))
            {
                out.push(("volblocksize".into(), b.to_string()));
            }
        } else {
            for (k, default) in [
                ("normalization", "none"),
                ("utf8only", "off"),
                ("casesensitivity", "sensitive"),
            ] {
                // A new dataset takes these from its parent, not from the
                // default (audit zfs-7): `normalization=none utf8only=off`
                // under Ubuntu's formD rpool, for names that aren't UTF-8.
                // So also said where the parent's, as made, differ.
                let from_parent = self.zpl_inherited(&name, k);
                if let Some(v) = s(ds, k).filter(|v| {
                    v != "-" && (v != default || from_parent.as_ref().is_some_and(|p| p != v))
                }) {
                    if !out.iter().any(|(x, _)| x == k) {
                        out.push((k.into(), v));
                    }
                }
            }
        }
        // Not encrypted under an encrypted parent (Ubuntu's keystore zvol,
        // which holds the parent's key): says so, or it would inherit.
        let enc = s(ds, "encryption").unwrap_or_default();
        if enc == "off" && !out.iter().any(|(k, _)| k == "encryption") {
            let mut p = name.as_str();
            while let Some((parent, _)) = p.rsplit_once('/') {
                if self
                    .dataset(parent)
                    .and_then(|d| s(&d, "encryption"))
                    .is_some_and(|e| e != "off")
                {
                    out.push(("encryption".into(), "off".into()));
                    break;
                }
                p = parent;
            }
        }
        if is_enc_root {
            // Set at creation, so `zfs get -s local` doesn't list them; the
            // dump has them as the dataset's own fields.
            for k in ["encryption", "keyformat"] {
                if let Some(v) = s(ds, k)
                    .filter(|v| !out.iter().any(|(x, _)| x == k) && v != "none" && v != "off")
                {
                    out.push((k.into(), v));
                }
            }
            let fmt = s(ds, "keyformat").unwrap_or_default();
            let key = match self.opts.key_file(&name) {
                Some(f) => f.to_string(),
                None => {
                    if !matches!(fmt.as_str(), "raw" | "hex") {
                        // A passphrase kept in a file inside the encrypted
                        // datasets (ZFSBootMenu's /etc/zfs/zroot.key) can't
                        // be read before they exist.
                        let kept = self.key_file_kept(ds).map(|p| format!(" (the source keeps its passphrase in {p}: give that passphrase)")).unwrap_or_default();
                        self.coded(Problem::new(ProblemCode::KeyNeeded, format!("ZFS encryption root {name}: give its new key with --key-file {name}=FILE{kept}")).with("name", &name).with("group", &name).with("kind", "zfs"));
                    }
                    format!("{RUN_DIR}/keys/{}", name.replace('/', "_"))
                }
            };
            out.push(("keylocation".into(), format!("file://{key}")));
        }
        out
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
        // Resolve /run keystores through mounts[].device and src_of_path,
        // normalize trailing slashes, and require the keystore block device
        // to be formatted whenever boot points keylocation at it.
        fn trim(p: &str) -> &str {
            if p == "/" {
                "/"
            } else {
                p.trim_end_matches('/')
            }
        }
        let mounts = self.layout.arr(&["storage", "mounts"]).to_vec();
        let fstab_mounts: Vec<String> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| s(e, "type").as_deref() != Some("swap"))
            .filter_map(|e| s(e, "file").map(|f| trim(&f).to_string()))
            .collect();
        for ds in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let name = s(&ds, "name").unwrap_or_default();
            if s(&ds, "encryptionroot").as_deref() != Some(name.as_str()) {
                continue;
            }
            let pool = name.split('/').next().unwrap_or("");
            if !self.pools.contains(&self.zname(pool)) {
                continue;
            }
            let fmt = s(&ds, "keyformat").unwrap_or_default();
            let need_random =
                self.opts.key_file(&name).is_none() && matches!(fmt.as_str(), "raw" | "hex");
            let refuse = |this: &mut Self| {
                if need_random {
                    let kept = this
                        .key_file_kept(&ds)
                        .map(|p| format!(" (the source keeps its {fmt} key in {p}: give that key)"))
                        .unwrap_or_default();
                    this.problem_once_coded(Problem::new(ProblemCode::KeyNeeded, format!("ZFS encryption root {name}: give its new key with --key-file {name}=FILE{kept}")).with("name", &name).with("group", &name).with("kind", "zfs"));
                }
            };
            let Some(path) = s(&ds, "keylocation")
                .and_then(|l| l.strip_prefix("file://").map(str::to_string))
                .filter(|p| safe_target_subpath(p))
            else {
                refuse(self);
                continue;
            };
            let Some(m) = mounts
                .iter()
                .filter_map(|m| Some((s(m, "target")?, s(m, "source")?, s(m, "device"))))
                .filter(|(t, _, _)| {
                    t == "/" || path.starts_with(&format!("{}/", t.trim_end_matches('/')))
                })
                .max_by_key(|(t, _, _)| trim(t).len())
            else {
                refuse(self);
                continue;
            };
            let base = trim(&m.0);
            if fstab_mounts.iter().any(|f| f == base)
                || (base != "/run" && !base.starts_with("/run/"))
            {
                refuse(self);
                continue;
            }
            let src_dev =
                m.2.clone()
                    .filter(|n| self.names.dev(n).is_some())
                    .or_else(|| self.names.src_of_path(&m.1))
                    .or_else(|| {
                        self.layout
                            .arr(&["storage", "dm_devices"])
                            .iter()
                            .chain(self.layout.arr(&["storage", "md_arrays"]))
                            .chain(self.layout.arr(&["storage", "disks"]))
                            .find_map(|d| {
                                let n = s(d, "name")?;
                                let mapper = d.at(&["dm", "mapper_path"]).and_then(Value::as_str);
                                if m.1 == format!("/dev/{n}") || Some(m.1.as_str()) == mapper {
                                    return Some(n);
                                }
                                d.get("partitions")
                                    .and_then(Value::as_array)
                                    .into_iter()
                                    .flatten()
                                    .find_map(|p| {
                                        let pn = s(p, "name")?;
                                        (m.1 == format!("/dev/{pn}")).then_some(pn)
                                    })
                            })
                    });
            let Some(dev) = src_dev
                .as_deref()
                .and_then(|n| self.names.dev(n))
                .filter(|d| self.filesystems.iter().any(|(f, _, _)| f == d))
            else {
                if m.1.starts_with("/dev/") || m.2.is_some() {
                    self.problem_once(format!("ZFS encryption root {name}: its key file {path} lives on {}, which this layout doesn't format", m.1));
                } else {
                    refuse(self);
                }
                continue;
            };
            let key = match self.opts.key_file(&name) {
                Some(f) => f.to_string(),
                None => match temp_key_name(&name) {
                    Some(k) => format!("{RUN_DIR}/keys/{k}"),
                    None => {
                        refuse(self);
                        continue;
                    }
                },
            };
            let mnt = format!("{RUN_DIR}/{KEYSTORE}");
            let base = m.0.trim_end_matches('/');
            let rel = &path[base.len()..];
            let dest = format!("{mnt}{rel}");
            let dir = dest
                .rsplit_once('/')
                .map(|(d, _)| d.to_string())
                .unwrap_or(mnt.clone());
            let from = out.len();
            out.push(Cmd::new(&["mkdir", "-p", &mnt]));
            out.push(
                Cmd::new(&["mount", &dev, &mnt])
                    .why(format!("{name}'s key file {path} lives on {}", m.1)),
            );
            out.push(Cmd::new(&["mkdir", "-p", &dir]));
            out.push(Cmd::new(&["install", "-m", "400", &key, &dest]));
            out.push(Cmd::new(&["umount", &mnt]));
            mark_on(
                out,
                from,
                &src_dev
                    .as_deref()
                    .map(|n| self.disks_under(n))
                    .unwrap_or_default(),
            );
        }
    }

    pub(super) fn datasets(&mut self, out: &mut Vec<Cmd>) {
        let pools: Vec<String> = self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| s(p, "name"))
            .collect();
        let mut list: Vec<Value> = self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        list.sort_by_key(|d| s(d, "name").unwrap_or_default());
        let mut on = OnMark::at(out.len());
        for ds in list {
            let name = s(&ds, "name").unwrap_or_default();
            on.next(
                out,
                self.pool_disks(name.split('/').next().unwrap_or_default()),
            );
            if pools.contains(&name) || self.datasets.contains(&self.zname(&name)) {
                continue; // the root dataset came with zpool create; zvols with assemble
            }
            self.make_dataset(&ds, out);
        }
        on.done(out);
        for p in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(n), Some(b)) = (
                s(p, "name"),
                p.at(&["properties", "bootfs"])
                    .and_then(Value::as_str)
                    .filter(|b| *b != "-"),
            ) {
                let b = self.bootfs_made(&n, b);
                out.push(
                    Cmd::new(&[
                        "zpool",
                        "set",
                        &format!("bootfs={}", self.zname(&b)),
                        &self.zname(&n),
                    ])
                    .made_on(self.pool_disks(&n)),
                );
            }
        }
        self.clone_notes();
        self.illumos_be_notes();
        self.unbacked_bootfs_note();
        self.unmounted_note();
    }

    pub(super) fn make_dataset(&mut self, ds: &Value, out: &mut Vec<Cmd>) {
        let ds = ds.clone();
        let name = s(&ds, "name").unwrap_or_default();
        // A clone keeps its origin's key, so its encryption root can be a
        // dataset that is neither it nor a parent of it (audit zfs-2).
        // Made as it is made here, it would be unencrypted and its files
        // restored in clear: refused.
        if let Some(root) = s(&ds, "encryptionroot").filter(|r| {
            !r.is_empty()
                && r != "-"
                && *r != name
                && !name.starts_with(&format!("{r}/"))
                && s(&ds, "encryption").map_or(true, |e| e != "off")
        }) {
            let origin = s(&ds, "origin")
                .filter(|o| o != "-")
                .map(|o| format!(" (a clone of {o})"))
                .unwrap_or_default();
            self.problem_once(format!("ZFS dataset {name}{origin} is encrypted with the key of {root}, which is neither it nor one of its parents: load can't make it so, and made otherwise it would be unencrypted, its files restored in clear; on the source, copy its files into a dataset that isn't a clone, under an encryption root that is it or one of its parents, then dump and back up again"));
        }
        self.new_key(&ds, out);
        {
            // -u (don't mount) is for filesystems; zfs refuses it for a volume.
            let mut a = vec!["zfs".to_string(), "create".into()];
            if s(&ds, "type").as_deref() == Some("volume") {
                // Sparse on the source (`zfs create -s`): no refreservation
                // set or received, where a thick one has it (audit cmds-6,
                // zfs-4).  Without -s, zfs reserves the whole volume, which
                // a pool that held it sparse may not have room for.
                if ds
                    .get("properties")
                    .and_then(Value::as_object)
                    .is_some_and(|p| {
                        // (None at all: `zfs get` failed at dump, so unknown.)
                        !p.is_empty() && !p.iter().any(|(k, _)| k == "refreservation")
                    })
                {
                    a.push("-s".into());
                }
                a.extend(["-V".into(), num(&ds, "volsize").unwrap_or(0).to_string()]);
                let pve = if self
                    .layout
                    .str_at(&["boot", "packages", "pve-manager"])
                    .is_some()
                {
                    "; Proxmox: VM disks are vzdump's or Proxmox Backup Server's to back up"
                } else {
                    ""
                };
                self.notes
                    .push(if ds.get("ufs").is_some_and(|u| !u.is_null()) {
                        self.zvol_ufs_said(&ds, &name)
                    } else {
                        format!(
                            "ZFS volume {name}: made empty; archivers back up files, not zvols{pve}"
                        )
                    });
            } else if self.fam != Some(crate::other::Family::Illumos) {
                a.push("-u".into());
            }
            for (k, v) in self.ds_props(&ds, false) {
                if k == "volsize" {
                    continue;
                }
                a.push("-o".into());
                a.push(format!("{k}={v}"));
            }
            let here = self.zname(&name);
            a.push(here.clone());
            // (volmode=none: no device node, nothing to wait for.)
            let node = !a.iter().any(|x| x == "volmode=none");
            out.push(Cmd {
                argv: a,
                ..Cmd::default()
            });
            if s(&ds, "type").as_deref() == Some("volume")
                && node
                && self.fam.map_or(true, crate::other::Family::on_linux)
            {
                out.push(zvol_wait(&here));
            }
            // illumos' zfs create has no -u: what it mounted, unmounted
            // (mount mounts every dataset in order).
            if self.fam == Some(crate::other::Family::Illumos)
                && s(&ds, "type").as_deref() != Some("volume")
            {
                let qhere = shell_quote(&here);
                out.push(Cmd::new(&["sh", "-c", &format!("[ \"$(zfs get -H -o value mounted {qhere})\" != yes ] || zfs unmount {qhere}")]));
            }
            let newfs = self.zvol_newfs(&ds, &here);
            out.extend(newfs);
            self.rules_later
                .extend(crate::load::zfs_be::rule_cmds(&ds, &here));
            self.datasets.push(here);
        }
    }

    /// A dataset's name here: its pool's in-core name when that differs
    /// (`Mapping::pool_names`).
    pub(crate) fn zname(&self, ds: &str) -> String {
        let (pool, rest) = match ds.split_once('/') {
            Some((p, r)) => (p, Some(r)),
            None => (ds, None),
        };
        match self
            .names
            .mapping
            .pool_names
            .iter()
            .find(|(s, _)| s == pool)
        {
            Some((_, h)) => rest.map_or_else(|| h.clone(), |r| format!("{h}/{r}")),
            None => ds.to_string(),
        }
    }
}
