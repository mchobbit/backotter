//! A ZFS pool made anew: `zpool create`, its properties and its GUID.

use super::Builder;
use super::cmd::{
    Cmd, HOSTID_MAY_LACK, hostid_words, settled_loop, settled_unless_gone, under_hostid,
    unless_gone,
};
use super::datasets::zvols_of;
use super::names::{num, s};
use super::vdevs::{guid_text, unmade_classes, vdev_words};
use crate::json::Value;
use crate::load::{RUN_DIR, shell_quote};

/// Pool properties `zpool create -o` can't or mustn't take.
/// (bootsize: illumos' zpool create -B, whose ESP the partition stage
/// writes as the source's instead.)
const POOL_PROPS_SKIP: [&str; 10] = [
    "cachefile",
    "altroot",
    "readonly",
    "bootfs",
    "guid",
    "load_guid",
    "name",
    "version",
    "health",
    "bootsize",
];

/// Whether the source records a `devid` or `phys_path` (a non-empty string)
/// for a vdev of pool P: in its labels' vdev tree (LABELS, the dump's
/// `pools_from_labels` entry) or in `zpool status -j`'s (P's `vdevs`).
/// A pool whose vdevs have none (a partition with no serial, say) is made
/// as before; one whose have is imported again (`Builder::pool_rescan`).
pub(crate) fn records_dev_strs(labels: Option<&Value>, p: &Value) -> bool {
    fn any(v: &Value) -> bool {
        match v {
            Value::Obj(kv) => kv.iter().any(|(k, x)| {
                (matches!(k.as_str(), "devid" | "phys_path")
                    && x.as_str().is_some_and(|s| !s.is_empty()))
                    || any(x)
            }),
            Value::Arr(a) => a.iter().any(any),
            _ => false,
        }
    }
    labels
        .and_then(|l| l.get("top_level_vdevs"))
        .is_some_and(any)
        || p.get("vdevs").is_some_and(any)
}

/// A legacy pool's version (28, say): its `version` property when that's a
/// number other than 5000.  A feature-flags pool's is 5000, or `-` as
/// `zpool get -p` gives it.
fn legacy_pool_version(p: &Value) -> Option<u64> {
    let v = p
        .at(&["local_properties", "version"])
        .or_else(|| p.at(&["properties", "version"]))?;
    let n = v
        .as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))?;
    (n != 5000).then_some(n)
}

impl Builder<'_> {
    /// The hostid in the source's labels of pool NAME (the dump's
    /// `storage.zfs.pools_from_labels`), where load runs on Linux (spl's
    /// hostid, `under_hostid`): what the restored pool is made and imported
    /// under (F6).  None without one, or with one of more than 32 bits.
    pub(crate) fn source_hostid(&self, name: &str) -> Option<u64> {
        if !self.fam.is_none_or(crate::other::Family::on_linux) {
            return None;
        }
        self.layout
            .arr(&["storage", "zfs", "pools_from_labels"])
            .iter()
            .find(|l| s(l, "name").as_deref() == Some(name))
            .and_then(|l| num(l, "hostid"))
            .filter(|&h| h > 0 && h <= u64::from(u32::MAX))
    }

    pub(super) fn pool(&mut self, p: &Value, out: &mut Vec<Cmd>) {
        let name = s(p, "name").unwrap_or_default();
        let mut words = vec![];
        let mut leaves = vec![];
        let mut probs = vec![];
        let root = p
            .at(&["vdevs", "vdevs"])
            .and_then(Value::as_object)
            .and_then(|o| o.first())
            .and_then(|(_, r)| r.get("vdevs"))
            .cloned();
        let Some(root) = root else {
            self.problems.push(format!("ZFS pool {name}: its vdev tree isn't in the dump (zpool status -j failed when it was made)"));
            return;
        };
        let mut aside = vec![];
        vdev_words(
            &self.names,
            &root,
            "",
            &mut words,
            &mut leaves,
            &mut probs,
            &mut aside,
        );
        // A spare made in a gone device's place (`one_of`) is the pool's
        // device now, no longer one of its spares.
        let promoted: Vec<String> = aside
            .iter()
            .filter(|a| a.gone.is_some())
            .filter_map(|a| a.kept.clone())
            .collect();
        for (k, class) in [("logs", "log"), ("l2cache", "cache"), ("spares", "spare")] {
            if let Some(t) = p.at(&["vdevs", k]).filter(|v| !v.is_null()) {
                let t = match t {
                    Value::Obj(o) if k == "spares" && !promoted.is_empty() => Value::Obj(
                        o.iter()
                            .filter(|(n, v)| {
                                let path = v.get("path").and_then(Value::as_str).unwrap_or(n);
                                !self
                                    .names
                                    .src_of_path(path)
                                    .is_some_and(|d| promoted.contains(&d))
                            })
                            .cloned()
                            .collect(),
                    ),
                    _ => t.clone(),
                };
                vdev_words(
                    &self.names,
                    &t,
                    class,
                    &mut words,
                    &mut leaves,
                    &mut probs,
                    &mut aside,
                );
            }
        }
        self.aside_notes(&name, aside);
        self.left_labels(&name, p, &leaves);
        self.notes.extend(
            crate::load::zfs_be::wont_fit(p, &self.layout.v).map(|w| format!("WARNING: {w}")),
        );
        // zpool refuses a device named twice ("one or more vdevs refer to
        // the same device"), at assemble, after the wipe: a gone device's
        // old name that another device has now, say (audit lead-2).
        let mut twice: Vec<&String> = Vec::new();
        for (i, d) in leaves.iter().enumerate() {
            if leaves[..i].contains(d) && !twice.contains(&d) {
                twice.push(d);
            }
        }
        if !twice.is_empty() {
            probs.push(format!(
                "ZFS pool {name}: its vdev tree names {} more than once (a device gone when the dump was made, whose old name another device has now?), and zpool refuses that; dump again with the pool whole, or with the gone device detached (`zpool detach`)",
                twice.iter().map(|d| d.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        probs.extend(unmade_classes(&name, p));
        self.problems.extend(probs);
        let mut a = vec![
            "zpool".to_string(),
            "create".into(),
            "-f".into(),
            "-d".into(),
            "-o".into(),
            "cachefile=none".into(),
        ];
        // The system load runs on has a pool of this name already (an
        // illumos rescue system's rpool): this one goes by another name
        // here, and keeps its own on the disks.
        let here = self.zname(&name);
        if here != name {
            a.extend(["-t".into(), here.clone()]);
        }
        self.truenas_pool_name(&name, &here);
        // The pool's own user properties: `zpool create -o` takes none.
        let mut own: Vec<String> = Vec::new();
        for (k, v) in p
            .get("local_properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if POOL_PROPS_SKIP.contains(&k.as_str()) {
                continue;
            }
            if let Some(v) = v
                .as_str()
                .map(str::to_string)
                .or_else(|| v.as_u64().map(|n| n.to_string()))
            {
                if k.contains(':') {
                    own.push(format!("{k}={v}"));
                    continue;
                }
                a.push("-o".into());
                a.push(format!("{k}={v}"));
            }
        }
        let mut min_ashift: Option<u64> = None;
        // The vdevs' ashift, from their labels, where the pool's property is
        // 0 (automatic): FreeBSD's installer raises the minimum to 12, and a
        // pool made here would take the disk's 512-byte sectors (9).
        let has_ashift = p
            .get("local_properties")
            .and_then(|l| l.get("ashift"))
            .is_some();
        if !has_ashift
            && matches!(
                p.at(&["properties", "ashift"]).and_then(Value::as_str),
                Some("0") | None
            )
        {
            let label_ashift = self.pool_labels(p).and_then(|l| {
                l.get("top_level_vdevs")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.get("ashift").and_then(Value::as_u64))
                    .max()
            });
            // As FreeBSD's installer does it: through the minimum the
            // system picks, so that the pool's own property stays 0.
            min_ashift = label_ashift;
        }
        // A legacy pool (version 28, no feature flags) is made at its own
        // version, which takes no feature@ properties; left alone, zpool
        // create would make it 5000, which the source's older ZFS or boot
        // loader may not read.  (POOL_PROPS_SKIP keeps the local-property
        // loop from naming the version again.)
        let legacy = legacy_pool_version(p);
        if let Some(v) = legacy {
            a.push("-o".into());
            a.push(format!("version={v}"));
        }
        for (f, state) in p
            .get("features")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if legacy.is_none() && matches!(state.as_str(), Some("enabled" | "active")) {
                a.push("-o".into());
                a.push(format!("feature@{f}=enabled"));
            }
        }
        if let Some(ds) = self.dataset(&name) {
            self.new_key(&ds, out);
            self.rules_later
                .extend(crate::load::zfs_be::rule_cmds(&ds, &here));
            for (k, v) in self.ds_props(&ds, true) {
                a.push("-O".into());
                a.push(format!("{k}={v}"));
            }
        }
        a.push("-R".into());
        a.push(self.opts.target.clone());
        a.push(name.clone());
        let mut runs = words.into_iter();
        a.extend(runs.next().unwrap_or_default());
        // A single disk after a mirror or raidz (vdev_words): added after
        // the create, in the source's order, -f as zpool create's (zpool
        // add refuses a mismatched replication level without it).
        let adds: Vec<Vec<String>> = runs
            .map(|r| {
                let mut add = vec!["zpool".to_string(), "add".into(), "-f".into(), here.clone()];
                add.extend(r);
                add
            })
            .collect();
        let why = match legacy {
            Some(v) => format!("ZFS pool {name}, at the source's version {v} (no feature flags)"),
            None => format!("ZFS pool {name}, with the source's feature flags only"),
        };
        let add_why = format!(
            "ZFS pool {name}: a single-disk vdev after a mirror or raidz, as the source's (in zpool create it would join that group)"
        );
        // What the create runs under, set before it and put back after:
        // the vdevs' minimum ashift, and the source's hostid (F6).
        let hostid = self.source_hostid(&name);
        let (mut pre, mut post, mut said) = (Vec::new(), Vec::new(), Vec::new());
        if let Some(n) = min_ashift {
            let p = "/sys/module/zfs/parameters/zfs_vdev_min_auto_ashift";
            match self.fam {
                // FreeBSD: OpenZFS's vfs.zfs.vdev.min_auto_ashift (FreeBSD 13 on);
                // the old vfs.zfs.min_auto_ashift only where it isn't, as its
                // every use prints "WARNING: sysctl vfs.zfs.min_auto_ashift is
                // deprecated" on the kernel's console (FreeBSD 15), which is the
                // serial line bko-rescue draws on (RT14, rt14v).
                Some(crate::other::Family::FreeBsd) => {
                    pre.push(format!("ak=vfs.zfs.vdev.min_auto_ashift; sysctl -n $ak >/dev/null 2>&1 || ak=vfs.zfs.min_auto_ashift; old=$(sysctl -n $ak); sysctl $ak={n} >/dev/null"));
                    post.push("[ -z \"$ak\" ] || sysctl $ak=$old >/dev/null".to_string());
                    said.push(format!("its vdevs' ashift {n}, as the source's"));
                }
                f if f.is_none_or(crate::other::Family::on_linux) => {
                    pre.push(format!("old=$(cat {p}); echo {n} > {p}"));
                    post.push(format!("echo $old > {p}"));
                    said.push(format!("its vdevs' ashift {n}, as the source's"));
                }
                // illumos' ZFS (and NetBSD's) has no least ashift to set: a
                // vdev takes its disk's.  9, the least there is, needs
                // nothing; more is the pool's `ashift` property, which
                // would no longer be 0, as the source's: a note.
                Some(_) if n > 9 => self.notes.push(format!(
                    "ZFS pool {name}: the source's vdevs have ashift {n}, its pool property 0 (automatic); this system's ZFS has no least ashift to set, so each vdev takes its disk's ({n} where its sectors are {} bytes or more, less on a disk with smaller ones)",
                    1u64 << n.min(16)
                )),
                _ => {}
            }
        }
        if let Some(h) = hostid {
            said.push(hostid_words(h));
        }
        if pre.is_empty() && hostid.is_none() {
            out.push(Cmd {
                argv: a,
                why: Some(why),
                ..Cmd::default()
            });
            for add in adds {
                out.push(Cmd {
                    argv: add,
                    why: Some(add_why.clone()),
                    ..Cmd::default()
                });
            }
        } else {
            // The single-disk vdevs' `zpool add`s in the same script, after
            // the create: under the same least ashift and hostid.
            let mut create = std::iter::once(&a)
                .chain(&adds)
                .map(|c| {
                    c.iter()
                        .map(|w| shell_quote(w))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>()
                .join(" && ");
            if !adds.is_empty() {
                said.push(add_why);
                // One command, for `under_hostid`'s `9>&-`.
                if hostid.is_some() {
                    create = format!("{{ {create}; }}");
                }
            }
            let script = match hostid {
                Some(h) => under_hostid(h, &pre, &create, &post),
                None => format!(
                    "{}; {create}; s=$?; {}; exit $s",
                    pre.join("; "),
                    post.join("; ")
                ),
            };
            let mut c = Cmd::new(&["sh", "-c", &script]).why(format!("{why}; {}", said.join("; ")));
            if hostid.is_some() {
                c = c.warns().may_lack(HOSTID_MAY_LACK);
            }
            out.push(c);
        }
        let guid = self
            .pool_labels(p)
            .and_then(|l| guid_text(l.get("pool_guid")));
        match &guid {
            // illumos' zpool reguid has no -g.
            Some(_) if self.fam == Some(crate::other::Family::Illumos) => self.notes.push(format!(
                "ZFS pool {name}: illumos can't set a pool's GUID; it gets a new one"
            )),
            Some(g) => out.push(
                Cmd::new(&["zpool", "reguid", "-g", g, &here])
                    .why("the source pool's GUID (vdev GUIDs can't be kept)"),
            ),
            None => self.notes.push(format!(
                "ZFS pool {name}: no pool GUID in the dump, so it gets a new one"
            )),
        }
        for p in own {
            // (A ZFS before 2.2 has none.)
            let set = r#"zpool set "$1" "$2" || printf '%s\n' "warning: this system's ZFS can't set the source's property $1 on pool $2" >&2"#;
            out.push(
                Cmd::script(set, &[p.as_str(), here.as_str()])
                    .warns()
                    .why("the source pool's user property"),
            );
        }
        // zpool create mounts the pool's own dataset (FreeBSD's zroot, at
        // /zroot) at once; mount mounts it again in its place, after /.
        let qhere = shell_quote(&here);
        out.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "[ \"$(zfs get -H -o value mounted {qhere})\" != yes ] || zfs unmount {qhere}"
                ),
            ])
            .why("mount mounts every dataset in order"),
        );
        // The leaves' devices here and the pool's encryption roots' keys:
        // for its import again (`pool_rescan`) and open's (load/open.rs).
        let leaf_devs: Vec<(String, String)> = leaves
            .iter()
            .map(|l| (l.clone(), self.names.node(l)))
            .collect();
        let keys: Vec<(String, String)> = self
            .layout
            .arr(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .filter_map(|ds| {
                let n = s(ds, "name")?;
                let in_pool = n == name || n.starts_with(&format!("{name}/"));
                let root = s(ds, "encryptionroot").as_deref() == Some(n.as_str());
                if !in_pool || !root {
                    return None;
                }
                let key = match self.opts.key_file(&n) {
                    Some(f) => f.to_string(),
                    None => format!("{RUN_DIR}/keys/{}", n.replace('/', "_")),
                };
                Some((self.zname(&n), key))
            })
            .collect();
        if self.fam.is_none_or(crate::other::Family::on_linux)
            && records_dev_strs(self.pool_labels(p).as_ref(), p)
        {
            self.pool_rescan(&name, &here, guid.as_deref(), &leaf_devs, &keys, out);
        }
        // (On Linux, udev and its workers' mount namespaces can keep the
        // pool busy for a moment after the last unmount.)
        let export = ["zpool", "export", here.as_str()];
        let listed = ["zpool", "list", "-H", "-o", "name", here.as_str()];
        let gone = format!("{here}: not imported, nothing to export");
        self.closers
            .push(if self.fam.map_or(true, crate::other::Family::on_linux) {
                settled_unless_gone(&listed, &gone, &export)
            } else {
                unless_gone(&listed, &gone, &export)
            });
        // Under another name here, the pool's own dataset would mount at
        // /<that name>: at the source's default place while load works,
        // inherited again before the export (closers run last first).
        let mut set_mp = false;
        if here != name
            && p.get("local_properties")
                .and_then(|l| l.get("mountpoint"))
                .is_none()
        {
            let local_mp = self.dataset(&name).and_then(|d| {
                d.at(&["properties", "mountpoint", "source"])
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
            if local_mp.as_deref() != Some("local") {
                set_mp = true;
                out.push(
                    Cmd::new(&["zfs", "set", &format!("mountpoint=/{name}"), &here])
                        .why(format!("{here} mounts where {name} does")),
                );
                // Not imported (close run again, or after a stop before
                // the export): nothing to set back.
                let q = shell_quote(&here);
                self.closers.push(Cmd::new(&[
                    "sh",
                    "-c",
                    &format!(
                        "zpool list -H -o name {q} >/dev/null 2>&1 || exit 0; zfs inherit mountpoint {q}"
                    ),
                ]));
            }
        }
        self.pools.push(here.clone());
        // Its zvols, now: what sits on them (LUKS: Ubuntu's keystore) is
        // made next in this stage.  Their parents first.
        for (_, zv) in zvols_of(self.layout, &name) {
            let mut chain: Vec<String> = Vec::new();
            let mut p = zv.as_str();
            while let Some((parent, _)) = p.rsplit_once('/') {
                chain.push(parent.to_string());
                p = parent;
            }
            for d in chain.into_iter().rev().chain([zv.clone()]) {
                if let Some(ds) = self
                    .dataset(&d)
                    .filter(|_| d != name && !self.datasets.contains(&self.zname(&d)))
                {
                    self.make_dataset(&ds, out);
                }
            }
        }
        // open: the pool imported, its keys loaded (load/open.rs).
        let zvols: Vec<String> = zvols_of(self.layout, &name)
            .into_iter()
            .map(|(_, ds)| self.zname(&ds))
            .collect();
        self.open_pool(
            &name,
            &here,
            guid.as_deref(),
            &leaf_devs,
            &keys,
            set_mp,
            &zvols,
        );
    }

    /// Pool NAME (HERE on this system, with the source's GUID where it has
    /// it), just made, exported and imported again by a scan of its own
    /// devices LEAVES (`pool_import`, as open's; under the source's hostid,
    /// F6), nothing mounted, and its own dataset's key loaded again where
    /// it is an encryption root (KEYS; the encryption roots below it aren't
    /// made yet): on Linux, a pool made here has no `devid` or `phys_path` in
    /// its vdevs' config (zpool create ran before udev had seen the new
    /// device, and its by-uuid link names the pool's GUID, which reguid has
    /// only now set), and the zpool.cache the boot stage writes from it
    /// would have none either, so the restored system's first import, from
    /// that cache, would never record them.  A scan's import does
    /// (libzutil's `update_vdev_config_dev_strs`), and so its labels and
    /// the cache carry them, as the source's did.  Only for a pool whose
    /// source records them (`records_dev_strs`; docs/design/zfs-vdev-devid.md).
    /// Only the export fails the first step: udev's trigger and settle
    /// after it are warnings, so an exported pool always reaches the import.
    fn pool_rescan(
        &mut self,
        name: &str,
        here: &str,
        guid: Option<&str>,
        leaves: &[(String, String)],
        keys: &[(String, String)],
        out: &mut Vec<Cmd>,
    ) {
        let devs = leaves
            .iter()
            .map(|(_, d)| shell_quote(d))
            .collect::<Vec<_>>()
            .join(" ");
        out.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "{}; udevadm trigger --action=change {devs} || echo \"warning: udevadm trigger failed, so the pool's vdevs may get no devid or phys_path\" >&2; udevadm settle || echo \"warning: udevadm settle failed, so the pool's vdevs may get no devid or phys_path\" >&2",
                    settled_loop(&["zpool", "export", here])
                ),
            ])
            .why(format!(
                "ZFS pool {name}: exported, and its devices shown to udev again (their ids, the pool's GUID in its by-uuid link), for its import again"
            ))
            .warns()
            .may_lack(&["udevadm"]),
        );
        let (c, hostid) = self.pool_import(name, here, guid, leaves);
        out.push(c.why(format!(
            "ZFS pool {name}: imported again by a scan of its own devices, nothing mounted, so that its vdevs' labels and the restored zpool.cache record their devid and phys_path, as the source's do{}",
            hostid.map_or_else(String::new, |h| format!(", {}", hostid_words(h)))
        )));
        for (ds, key) in keys.iter().filter(|(ds, _)| ds == here) {
            out.push(crate::load::open::zfs_load_key(ds, key));
        }
    }
}
