//! A ZFS pool made anew: `zpool create`, its properties and its GUID.

use super::Builder;
use super::cmd::{
    Cmd, HOSTID_MAY_LACK, hostid_words, settled_loop, settled_unless_gone, under_hostid,
    unless_gone,
};
use super::datasets::zvols_of;
use super::names::{num, s};
use super::vdevs::{Aside, guid_text, unmade_classes, vdev_words};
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
    // autoreviewed: original kept
    fn any(v: &Value) -> bool {
        // autoreviewed: original kept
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
    let n = match v.as_str() {
        Some(text) => text.trim().parse().ok()?,
        None => v.as_u64()?,
    };
    (n != 5000).then_some(n)
}

/// The pool's own settings (`local_properties`) that `zpool create` or `zpool
/// set` gives it again, as NAME=VALUE: its properties, and its user
/// properties (NAME has a colon), which `zpool create -o` doesn't take.
fn own_settings(p: &Value) -> (Vec<String>, Vec<String>) {
    // autorewritten
    let (mut properties, mut user) = (Vec::new(), Vec::new());
    let local = p.get("local_properties").and_then(Value::as_object);
    for (k, v) in local.into_iter().flatten() {
        if POOL_PROPS_SKIP.contains(&k.as_str()) {
            continue;
        }
        let v = match v {
            Value::Str(text) => text.clone(),
            n => match n.as_u64() {
                Some(n) => n.to_string(),
                None => continue,
            },
        };
        let list = if k.contains(':') {
            &mut user
        } else {
            &mut properties
        };
        list.push(format!("{k}={v}"));
    }
    (properties, user)
}

/// The devices of LEAVES named more than once.
fn named_twice(leaves: &[String]) -> Vec<&str> {
    let mut twice: Vec<&str> = Vec::new();
    for (i, d) in leaves.iter().enumerate() {
        if leaves[..i].contains(d) && !twice.contains(&d.as_str()) {
            twice.push(d);
        }
    }
    twice
}

/// A pool being made.
struct NewPool<'p> {
    /// Its entry in the dump (`tools.imported_pools`).
    p: &'p Value,
    name: String,
    /// Its name on the system load runs on: another where that has a pool of
    /// this name already (an illumos rescue system's rpool); it keeps its own
    /// on the disks.
    here: String,
    /// The source's pool GUID, where the dump has it.
    guid: Option<String>,
}

/// What a pool's devices give: the words of `zpool create`, of each
/// `zpool add` after it, and the source's devices.
struct Vdevs {
    create: Vec<String>,
    adds: Vec<Vec<String>>,
    leaves: Vec<String>,
}

/// What `zpool create` runs under: the shell commands before and after it,
/// and what the step says of them.
#[derive(Default)]
struct Around {
    pre: Vec<String>,
    post: Vec<String>,
    said: Vec<String>,
}

impl Builder<'_> {
    /// The hostid in the source's labels of pool NAME (the dump's
    /// `storage.zfs.pools_from_labels`), where load runs on Linux (spl's
    /// hostid, `under_hostid`): what the restored pool is made and imported
    /// under (F6).  None without one, or with one of more than 32 bits.
    pub(crate) fn source_hostid(&self, name: &str) -> Option<u64> {
        // autorewritten
        if !self.on_linux() {
            return None;
        }
        self.layout
            .arr(&["storage", "zfs", "pools_from_labels"])
            .iter()
            .find(|l| l.get_str("name") == Some(name))
            .and_then(|l| num(l, "hostid"))
            .filter(|&h| h > 0 && h <= u64::from(u32::MAX))
    }

    /// Whether load runs on Linux.
    fn on_linux(&self) -> bool {
        self.fam.is_none_or(crate::other::Family::on_linux)
    }

    pub(super) fn pool(&mut self, p: &Value, out: &mut Vec<Cmd>) {
        // autorewritten
        let name = s(p, "name").unwrap_or_default();
        let Some(vdevs) = self.pool_vdevs(&name, p) else {
            return;
        };
        let labels = self.pool_labels(p);
        let pool = &NewPool {
            p,
            here: self.zname(&name),
            guid: labels.as_ref().and_then(|l| guid_text(l.get("pool_guid"))),
            name,
        };
        self.truenas_pool_name(&pool.name, &pool.here);
        self.pool_create(pool, &vdevs, out);
        self.pool_guid(pool, out);
        Self::pool_user_properties(pool, out);
        // zpool create mounts the pool's own dataset (FreeBSD's zroot, at
        // /zroot) at once; mount mounts it again in its place, after /.
        let q = shell_quote(&pool.here);
        let unmount =
            format!("[ \"$(zfs get -H -o value mounted {q})\" != yes ] || zfs unmount {q}");
        out.push(Cmd::new(&["sh", "-c", &unmount]).why("mount mounts every dataset in order"));
        // For its import again (`pool_rescan`) and open's (load/open.rs).
        let devices: Vec<(String, String)> = vdevs
            .leaves
            .into_iter()
            .map(|l| (l.clone(), self.names.node(&l)))
            .collect();
        let keys = self.pool_keys(&pool.name);
        if self.on_linux() && records_dev_strs(labels.as_ref(), p) {
            self.pool_rescan(pool, &devices, &keys, out);
        }
        self.pool_export(&pool.here);
        let renamed_mount = self.pool_mountpoint(pool, out);
        self.pools.push(pool.here.clone());
        self.pool_zvols(&pool.name, out);
        let zvols: Vec<String> = zvols_of(self.layout, &pool.name)
            .into_iter()
            .map(|(_, ds)| self.zname(&ds))
            .collect();
        self.open_pool(
            &pool.name,
            &pool.here,
            pool.guid.as_deref(),
            &devices,
            &keys,
            renamed_mount,
            &zvols,
        );
    }

    /// The devices of pool NAME (P), and what there is to say of them; None,
    /// a problem, where the dump has no vdev tree.
    fn pool_vdevs(&mut self, name: &str, p: &Value) -> Option<Vdevs> {
        // autorewritten
        let root = p
            .at(&["vdevs", "vdevs"])
            .and_then(Value::as_object)
            .and_then(|o| o.first())
            .and_then(|(_, r)| r.get("vdevs"));
        let Some(root) = root else {
            self.problems.push(format!("ZFS pool {name}: its vdev tree isn't in the dump (zpool status -j failed when it was made)"));
            return None;
        };
        let (mut runs, mut leaves) = (vec![], vec![]);
        let (mut problems, mut aside) = (vec![], vec![]);
        let mut add = |tree: &Value, class: &str, aside: &mut Vec<Aside>| {
            let (runs, leaves) = (&mut runs, &mut leaves);
            vdev_words(&self.names, tree, class, runs, leaves, &mut problems, aside);
        };
        add(root, "", &mut aside);
        // A spare made in a gone device's place (`one_of`) is the pool's
        // device now, no longer one of its spares.
        let promoted: Vec<String> = aside
            .iter()
            .filter(|a| a.gone.is_some())
            .filter_map(|a| a.kept.clone())
            .collect();
        let still_spare = |(name, v): &&(String, Value)| {
            let path = v.get_str("path").unwrap_or(name);
            let src = self.names.src_of_path(path);
            !src.is_some_and(|d| promoted.contains(&d))
        };
        for (key, class) in [("logs", "log"), ("l2cache", "cache"), ("spares", "spare")] {
            match p.at(&["vdevs", key]) {
                None | Some(Value::Null) => {}
                Some(Value::Obj(spares)) if key == "spares" => {
                    let left = spares.iter().filter(still_spare).cloned().collect();
                    add(&Value::Obj(left), class, &mut aside);
                }
                Some(tree) => add(tree, class, &mut aside),
            }
        }
        self.aside_notes(name, aside);
        self.left_labels(name, p, &leaves);
        let wont_fit = crate::load::zfs_be::wont_fit(p, &self.layout.v);
        self.notes.extend(wont_fit.map(|w| format!("WARNING: {w}")));
        self.problems.append(&mut problems);
        // zpool refuses a device named twice ("one or more vdevs refer to
        // the same device"), at assemble, after the wipe: a gone device's
        // old name that another device has now, say (audit lead-2).
        let twice = named_twice(&leaves);
        if !twice.is_empty() {
            self.problems.push(format!(
                "ZFS pool {name}: its vdev tree names {} more than once (a device gone when the dump was made, whose old name another device has now?), and zpool refuses that; dump again with the pool whole, or with the gone device detached (`zpool detach`)",
                twice.join(", ")
            ));
        }
        self.problems.extend(unmade_classes(name, p));
        let mut runs = runs.into_iter();
        Some(Vdevs {
            create: runs.next().unwrap_or_default(),
            adds: runs.collect(),
            leaves,
        })
    }

    /// `zpool create`, and a `zpool add` for each single disk after a mirror
    /// or raidz (`vdev_words`), in the source's order: -f as zpool create's,
    /// as zpool add refuses a mismatched replication level without it.
    fn pool_create(&mut self, pool: &NewPool<'_>, vdevs: &Vdevs, out: &mut Vec<Cmd>) {
        // autorewritten
        let NewPool { p, name, here, .. } = pool;
        let legacy = legacy_pool_version(p);
        let mut create = self.pool_create_words(pool, legacy, out);
        create.extend_from_slice(&vdevs.create);
        let adds = vdevs.adds.iter().map(|devices| {
            let mut add = vec!["zpool".to_string(), "add".into(), "-f".into(), here.clone()];
            add.extend_from_slice(devices);
            add
        });
        let why = match legacy {
            Some(v) => format!("ZFS pool {name}, at the source's version {v} (no feature flags)"),
            None => format!("ZFS pool {name}, with the source's feature flags only"),
        };
        let add_why = format!(
            "ZFS pool {name}: a single-disk vdev after a mirror or raidz, as the source's (in zpool create it would join that group)"
        );
        let mut around = self.least_ashift(name, p);
        let hostid = self.source_hostid(name);
        around.said.extend(hostid.map(hostid_words));
        if around.pre.is_empty() && hostid.is_none() {
            let step = |argv, why| Cmd {
                argv,
                why: Some(why),
                ..Cmd::default()
            };
            out.push(step(create, why));
            out.extend(adds.map(|add| step(add, add_why.clone())));
            return;
        }
        // All in one script, under the same least ashift and hostid.
        let quoted = |argv: Vec<String>| {
            let words: Vec<String> = argv.iter().map(|w| shell_quote(w)).collect();
            words.join(" ")
        };
        let mut lines = vec![quoted(create)];
        lines.extend(adds.map(quoted));
        let mut create = lines.join(" && ");
        if lines.len() > 1 {
            around.said.push(add_why);
            // One command, for `under_hostid`'s `9>&-`.
            if hostid.is_some() {
                create = format!("{{ {create}; }}");
            }
        }
        let Around { pre, post, said } = around;
        let script = match hostid {
            Some(h) => under_hostid(h, &pre, &create, &post),
            None => format!(
                "{}; {create}; s=$?; {}; exit $s",
                pre.join("; "),
                post.join("; ")
            ),
        };
        let c = Cmd::new(&["sh", "-c", &script]).why(format!("{why}; {}", said.join("; ")));
        out.push(match hostid {
            Some(_) => c.warns().may_lack(HOSTID_MAY_LACK),
            None => c,
        });
    }

    /// The words of `zpool create` before the devices.  LEGACY is the pool's
    /// version, if it has no feature flags: it is made at that, which takes
    /// no feature@ properties; left alone, zpool create would make it 5000,
    /// which the source's older ZFS or boot loader may not read.
    fn pool_create_words(
        &mut self,
        pool: &NewPool<'_>,
        legacy: Option<u64>,
        out: &mut Vec<Cmd>,
    ) -> Vec<String> {
        // autorewritten
        let NewPool { p, name, here, .. } = pool;
        let mut a: Vec<String> = ["zpool", "create", "-f", "-d", "-o", "cachefile=none"]
            .map(str::to_string)
            .to_vec();
        if here != name {
            a.extend(["-t".into(), here.clone()]);
        }
        let mut set = |flag: &str, setting: String| a.extend([flag.to_string(), setting]);
        for setting in own_settings(p).0 {
            set("-o", setting);
        }
        if let Some(v) = legacy {
            // (`POOL_PROPS_SKIP` keeps `own_settings` from naming it again.)
            set("-o", format!("version={v}"));
        } else {
            let features = p.get("features").and_then(Value::as_object);
            for (feature, state) in features.into_iter().flatten() {
                if matches!(state.as_str(), Some("enabled" | "active")) {
                    set("-o", format!("feature@{feature}=enabled"));
                }
            }
        }
        if let Some(ds) = self.dataset(name) {
            self.new_key(&ds, out);
            self.rules_later
                .extend(crate::load::zfs_be::rule_cmds(&ds, here));
            for (k, v) in self.ds_props(&ds, true) {
                set("-O", format!("{k}={v}"));
            }
        }
        set("-R", self.opts.target.clone());
        a.push(name.clone());
        a
    }

    /// The vdevs' ashift, from their labels, where the property of the pool
    /// NAME (P) is 0 (automatic): FreeBSD's installer raises the minimum to
    /// 12, and a pool made here would take the disk's 512-byte sectors (9).
    /// Set as that installer does it, through the minimum the system picks,
    /// so that the pool's own property stays 0.
    fn least_ashift(&mut self, name: &str, p: &Value) -> Around {
        // autorewritten
        let given = p.at(&["local_properties", "ashift"]).is_some()
            || !matches!(p.str_at(&["properties", "ashift"]), Some("0") | None);
        if given {
            return Around::default();
        }
        let labels = self.pool_labels(p);
        let vdevs = labels.iter().flat_map(|l| l.arr_at(&["top_level_vdevs"]));
        let Some(n) = vdevs.filter_map(|v| v.get_u64("ashift")).max() else {
            return Around::default();
        };
        let (pre, post) = if self.fam == Some(crate::other::Family::FreeBsd) {
            // OpenZFS's vfs.zfs.vdev.min_auto_ashift (FreeBSD 13 on); the old
            // vfs.zfs.min_auto_ashift only where it isn't, as its every use
            // prints "WARNING: sysctl vfs.zfs.min_auto_ashift is deprecated"
            // on the kernel's console (FreeBSD 15), which is the serial line
            // bko-rescue draws on (RT14, rt14v).
            (
                format!(
                    "ak=vfs.zfs.vdev.min_auto_ashift; sysctl -n $ak >/dev/null 2>&1 || ak=vfs.zfs.min_auto_ashift; old=$(sysctl -n $ak); sysctl $ak={n} >/dev/null"
                ),
                "[ -z \"$ak\" ] || sysctl $ak=$old >/dev/null".to_string(),
            )
        } else if self.on_linux() {
            let min = "/sys/module/zfs/parameters/zfs_vdev_min_auto_ashift";
            (
                format!("old=$(cat {min}); echo {n} > {min}"),
                format!("echo $old > {min}"),
            )
        } else {
            // illumos' ZFS (and NetBSD's) has no least ashift to set: a vdev
            // takes its disk's.  9, the least there is, needs nothing; more
            // is the pool's `ashift` property, which would no longer be 0, as
            // the source's: a note.
            if n > 9 {
                self.notes.push(format!(
                    "ZFS pool {name}: the source's vdevs have ashift {n}, its pool property 0 (automatic); this system's ZFS has no least ashift to set, so each vdev takes its disk's ({n} where its sectors are {} bytes or more, less on a disk with smaller ones)",
                    1u64 << n.min(16)
                ));
            }
            return Around::default();
        };
        Around {
            pre: vec![pre],
            post: vec![post],
            said: vec![format!("its vdevs' ashift {n}, as the source's")],
        }
    }

    fn pool_guid(&mut self, pool: &NewPool<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        let name = &pool.name;
        match &pool.guid {
            // illumos' zpool reguid has no -g.
            Some(_) if self.fam == Some(crate::other::Family::Illumos) => self.notes.push(format!(
                "ZFS pool {name}: illumos can't set a pool's GUID; it gets a new one"
            )),
            Some(g) => out.push(
                Cmd::new(&["zpool", "reguid", "-g", g, &pool.here])
                    .why("the source pool's GUID (vdev GUIDs can't be kept)"),
            ),
            None => self.notes.push(format!(
                "ZFS pool {name}: no pool GUID in the dump, so it gets a new one"
            )),
        }
    }

    /// (A ZFS before 2.2 has none.)
    fn pool_user_properties(pool: &NewPool<'_>, out: &mut Vec<Cmd>) {
        const SET: &str = r#"zpool set "$1" "$2" || printf '%s\n' "warning: this system's ZFS can't set the source's property $1 on pool $2" >&2"#;
        for setting in own_settings(pool.p).1 {
            out.push(
                Cmd::script(SET, &[setting.as_str(), pool.here.as_str()])
                    .warns()
                    .why("the source pool's user property"),
            );
        }
    }

    /// The encryption roots of pool NAME, by their names here, each with the
    /// file its key is in.
    fn pool_keys(&self, name: &str) -> Vec<(String, String)> {
        // autorewritten
        let below = format!("{name}/");
        self.layout
            .arr(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .filter_map(|ds| {
                let n = ds.get_str("name")?;
                let in_pool = n == name || n.starts_with(&below);
                if !in_pool || ds.get_str("encryptionroot") != Some(n) {
                    return None;
                }
                let key = match self.opts.key_file(n) {
                    Some(f) => f.to_string(),
                    None => format!("{RUN_DIR}/keys/{}", n.replace('/', "_")),
                };
                Some((self.zname(n), key))
            })
            .collect()
    }

    /// Close's export of the pool HERE.  (On Linux, udev and its workers'
    /// mount namespaces can keep the pool busy for a moment after the last
    /// unmount.)
    fn pool_export(&mut self, here: &str) {
        // autorewritten
        let export = ["zpool", "export", here];
        let listed = ["zpool", "list", "-H", "-o", "name", here];
        let gone = format!("{here}: not imported, nothing to export");
        let close = if self.on_linux() {
            settled_unless_gone(&listed, &gone, &export)
        } else {
            unless_gone(&listed, &gone, &export)
        };
        self.closers.push(close);
    }

    /// Under another name here, the pool's own dataset would mount at /<that
    /// name>: at the source's default place while load works, inherited again
    /// before the export (closers run last first).  Whether that was needed.
    fn pool_mountpoint(&mut self, pool: &NewPool<'_>, out: &mut Vec<Cmd>) -> bool {
        // autorewritten
        let NewPool { p, name, here, .. } = pool;
        let its_own = p.at(&["local_properties", "mountpoint"]).is_some()
            || self.dataset(name).is_some_and(|d| {
                // Received (`zfs recv`): its own too, set at the create.
                let source = d.str_at(&["properties", "mountpoint", "source"]);
                matches!(source, Some("local" | "received"))
            });
        if here == name || its_own {
            return false;
        }
        out.push(
            Cmd::new(&["zfs", "set", &format!("mountpoint=/{name}"), here])
                .why(format!("{here} mounts where {name} does")),
        );
        // Not imported (close run again, or after a stop before the export):
        // nothing to set back.
        let q = shell_quote(here);
        let back = format!(
            "zpool list -H -o name {q} >/dev/null 2>&1 || exit 0; zfs inherit mountpoint {q}"
        );
        self.closers.push(Cmd::new(&["sh", "-c", &back]));
        true
    }

    /// The zvols of pool NAME, now, each after its parents: what sits on them
    /// (LUKS: Ubuntu's keystore) is made next in this stage.
    fn pool_zvols(&mut self, name: &str, out: &mut Vec<Cmd>) {
        // autorewritten
        for (_, zvol) in zvols_of(self.layout, name) {
            let parents = zvol.match_indices('/').map(|(i, _)| &zvol[..i]);
            for ds in parents.chain([zvol.as_str()]) {
                if ds == name || self.datasets.contains(&self.zname(ds)) {
                    continue;
                }
                if let Some(ds) = self.dataset(ds) {
                    self.make_dataset(&ds, out);
                }
            }
        }
    }

    /// POOL, just made, exported and imported again by a scan of its own
    /// DEVICES (`pool_import`, as open's; under the source's hostid,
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
        pool: &NewPool<'_>,
        devices: &[(String, String)],
        keys: &[(String, String)],
        out: &mut Vec<Cmd>,
    ) {
        // autorewritten
        let NewPool { name, here, .. } = pool;
        let nodes: Vec<String> = devices.iter().map(|(_, node)| shell_quote(node)).collect();
        let script = format!(
            "{}; udevadm trigger --action=change {} || echo \"warning: udevadm trigger failed, so the pool's vdevs may get no devid or phys_path\" >&2; udevadm settle || echo \"warning: udevadm settle failed, so the pool's vdevs may get no devid or phys_path\" >&2",
            settled_loop(&["zpool", "export", here]),
            nodes.join(" ")
        );
        out.push(
            Cmd::new(&["sh", "-c", &script])
                .why(format!(
                    "ZFS pool {name}: exported, and its devices shown to udev again (their ids, the pool's GUID in its by-uuid link), for its import again"
                ))
                .warns()
                .may_lack(&["udevadm"]),
        );
        let (import, hostid) = self.pool_import(name, here, pool.guid.as_deref(), devices);
        let under = hostid.map_or_else(String::new, |h| format!(", {}", hostid_words(h)));
        out.push(import.why(format!(
            "ZFS pool {name}: imported again by a scan of its own devices, nothing mounted, so that its vdevs' labels and the restored zpool.cache record their devid and phys_path, as the source's do{under}"
        )));
        for (ds, key) in keys.iter().filter(|(ds, _)| ds == here) {
            out.push(crate::load::open::zfs_load_key(ds, key));
        }
    }
}
