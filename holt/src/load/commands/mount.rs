//! The mount stage: the restored tree, by the source's fstab and what was
//! mounted.

use super::Builder;
use super::btrfs::btrfs_top;
use super::cmd::{Cmd, safe_target_subpath};
use super::names::s;
use crate::json::Value;
use crate::load::layout::{Layout, may_mount_btrfs};
use crate::load::shtools::RUN;
use crate::load::{RUN_DIR, shell_quote};
use crate::mounts::{last_value, split_options};

/// fstab's options for the mount stage's own mounts: without those that
/// only matter at the restored system's own boot, and without `ro`, since
/// the restore writes into every mount (ostree's fstab mounts / ro).
pub(crate) fn mount_options(o: &str) -> String {
    let (all, _) = split_options(o);
    let keep: Vec<&str> = all
        .into_iter()
        .filter(|x| !x.is_empty())
        .filter(|x| {
            !matches!(
                *x,
                "defaults"
                    | "noauto"
                    | "auto"
                    | "nofail"
                    | "_netdev"
                    | "user"
                    | "users"
                    | "owner"
                    | "sw"
                    | "ro"
            )
        })
        // util-linux's ro=vfs (or ro=fs): read-only too (MicroOS's /).
        .filter(|x| !x.starts_with("ro="))
        // libmount's userspace-only options: x-* (kept in utab) and X-*
        // (not even there; Nobara's X-fstrim.notrim), never the kernel's.
        .filter(|x| !x.starts_with("x-") && !x.starts_with("X-") && !x.starts_with("comment="))
        .collect();
    if keep.is_empty() {
        "defaults".to_string()
    } else {
        keep.join(",")
    }
}

/// The options of `o` that change what a mount shows (util-linux 2.39's
/// `X-mount.subdir=`, a subdirectory of the filesystem, and
/// `X-mount.idmap=`, an ID-mapped view; `x-` spelled too): libmount's own,
/// which `mount_options` drops with every other `X-*`/`x-*`.  Mounted
/// without them, the restore would put the files at the filesystem's
/// root, or with the unmapped owners: a problem (`Builder::mount`).
pub(crate) fn view_options(o: &str) -> Vec<&str> {
    let (all, _) = split_options(o);
    all.into_iter()
        .filter(|x| {
            let k = x.split_once('=').map_or(*x, |(k, _)| k);
            matches!(
                k,
                "X-mount.subdir" | "x-mount.subdir" | "X-mount.idmap" | "x-mount.idmap"
            )
        })
        .collect()
}

/// `Builder::mount_if_made`: the btrfs's device, its top level's place, the
/// snapshot's path from there, and the command that mounts it.  (One without files
/// may be what a failure left there, and give way to the snapshot.)
const MOUNT_IF_MADE: &str = r#"dev=$1; top=$2; path=$3; shift 4
mkdir -p "$top" && mount -t btrfs -o subvolid=5,noatime "$dev" "$top" || exit
made=
[ ! -d "$top/$path" ] || [ "$(stat -c %i "$top/$path")" != 256 ] || [ -z "$(ls -A "$top/$path")" ] || made=y
umount "$top" || exit
if [ -n "$made" ]; then "$@"; else echo "$path: not made yet: the restore stage makes and mounts it"; fi"#;

impl Builder<'_> {
    /// The type the mount stage mounts fstab entry E (at FILE, on SRC) with:
    /// fstab's TY, except fstab's `none` on a device that isn't a bind or
    /// a move (openKylin's `UUID=... /data none rw,relatime`), where the
    /// kernel has no file system "none" to mount: the file system the dump
    /// found on SRC, said in a note.  The restored fstab is the source's,
    /// unchanged.
    fn fstab_none_type(&mut self, e: &Value, file: &str, src: &str, ty: String) -> String {
        if ty != "none"
            || s(e, "options")
                .unwrap_or_default()
                .split(',')
                .any(|o| matches!(o, "bind" | "rbind" | "move"))
        {
            return ty;
        }
        let Some(found) = self
            .layout
            .content(src)
            .filter(|c| s(c, "usage").as_deref() == Some("filesystem"))
            .and_then(|c| s(c, "type"))
            .filter(|t| t != "swap" && !t.is_empty())
        else {
            return ty;
        };
        self.notes.push(format!(
            "fstab's {file} has type none on {src}, which isn't a bind: mounted for the restore as {found}, the file system the dump found there; fstab comes back as it was"
        ));
        found
    }

    /// The device (kernel name) the dump's mounts show at FILE, for fstab
    /// entry E of type TY whose spec didn't resolve: the file system itself
    /// (no bind or alias: its root, or the btrfs subvolume E's `subvol=`
    /// names), of TY (or E's `auto`, or one of E's comma list), not ZFS (its
    /// datasets are mounted by name).  None when another line of FSTAB at
    /// FILE resolves (a stale or alternate line beside the one the source
    /// mounted: that one is mounted), or when E names its subvolume by
    /// `subvolid=` only (no id the dump's mounts show).
    /// FreeBSD: where the source had fstab's line E (FILE) mounted, when
    /// that is another path: a mount point below a link, which mount(8)
    /// resolved and `mount -p` shows resolved.  bsdinstall's boot-pool
    /// layout has fstab's /boot/efi, /boot being a link to bootpool/boot,
    /// so the ESP is mounted at /bootpool/boot/efi; mounted at /boot/efi
    /// here, the mount stage's directory would stand where the restore
    /// makes the link (and fail there), and the ESP's files would go
    /// nowhere the restored system has them.  Only the one mount of E's
    /// spec, of its type, a safe path that ends in FILE's last component.
    pub(crate) fn fstab_real_mount_point(&self, e: &Value, file: &str) -> Option<String> {
        if self.fam != Some(crate::other::Family::FreeBsd) {
            return None;
        }
        let (spec, ty) = (s(e, "spec")?, s(e, "type")?);
        let mut at = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .filter(|m| m.get("alias_of").is_none())
            .filter(|m| {
                s(m, "source").as_deref() == Some(spec.as_str())
                    && s(m, "fstype").as_deref() == Some(ty.as_str())
            })
            .filter_map(|m| s(m, "target"));
        let t = at.next()?;
        let last = |p: &str| {
            p.trim_end_matches('/')
                .rsplit('/')
                .next()
                .map(str::to_string)
        };
        (at.next().is_none()
            && t != file
            && safe_target_subpath(&t)
            && t != "/"
            && last(&t) == last(file))
        .then_some(t)
    }

    fn mounted_device_at(
        &self,
        layout: &Layout,
        fstab: &[Value],
        file: &str,
        ty: &str,
        e: &Value,
    ) -> Option<String> {
        if ty == "zfs" {
            return None;
        }
        if fstab.iter().any(|o| {
            !std::ptr::eq(o, e)
                && s(o, "file").as_deref() == Some(file)
                && s(o, "resolves_to").is_some()
        }) {
            return None;
        }
        let opts = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
        let root = match last_value(&opts, "subvol=") {
            Some(v) => format!("/{}", v.trim_start_matches('/')),
            None if last_value(&opts, "subvolid=").is_some() => return None,
            None => "/".to_string(),
        };
        layout
            .arr(&["storage", "mounts"])
            .iter()
            .filter(|m| s(m, "target").as_deref() == Some(file))
            .filter(|m| m.get("alias_of").is_none())
            .filter(|m| {
                let fstype = s(m, "fstype").unwrap_or_default();
                ty == "auto" || ty.split(',').any(|t| t == fstype)
            })
            // The last one mounted there is the one seen.
            .rfind(|m| s(m, "root").as_deref() == Some(root.as_str()))
            .and_then(|m| s(m, "device"))
    }

    /// SRC's filesystem type when the format stage leaves it empty
    /// (`format`'s ntfs and exfat arm: BackOtter makes neither).
    pub(crate) fn left_empty(&self, src: &str) -> Option<String> {
        self.layout
            .content(src)
            .and_then(|c| s(c, "type"))
            .filter(|t| matches!(t.as_str(), "ntfs" | "exfat"))
    }

    /// The mount stage's note for fstab line E (at FILE, of type TY) on
    /// SRC, whose FS `left_empty` gives: not mounted, and what the backup
    /// has under FILE left out of the restore (`left_empty_globs`): put into
    /// the filesystem below, it would be hidden there once the partition
    /// holds a filesystem again, and took that filesystem's space, a Windows
    /// volume bigger than its free space ending the restore on ENOSPC (the
    /// VM's W2); a WARNING when the line would make the restored system's
    /// boot wait for it.  BELOW: a mount point of the restore under FILE,
    /// whose files the backup holds there too: then nothing is left out,
    /// and the files go into the filesystem below, as before.
    fn left_empty_note(
        &mut self,
        e: &Value,
        file: &str,
        ty: &str,
        src: &str,
        fs: &str,
        below: bool,
    ) {
        let opts = s(e, "options").unwrap_or_default();
        let waits = !opts
            .split(',')
            .any(|o| matches!(o, "nofail" | "noauto" | "x-systemd.automount"));
        let mut n = if below {
            format!(
                "fstab's {file} ({ty}) is on {src}, whose {fs} the format stage leaves empty: not mounted for the restore, so what the backup has under {file} is restored into the filesystem below, under that directory, and takes its space"
            )
        } else {
            format!(
                "fstab's {file} ({ty}) is on {src}, whose {fs} the format stage leaves empty: not mounted for the restore, and what the backup has under {file} is left out of the restore (the directory itself restored), so that it neither fills the filesystem below nor lies hidden there; the snapshot keeps it, for a restore by hand once {src} holds a filesystem again"
            )
        };
        if waits {
            n = format!(
                "WARNING: {n}; the line has no nofail, so the restored system's boot can wait for that {fs} and stop (systemd's emergency mode) until the partition is formatted or the line gets nofail"
            );
        }
        self.notes.push(n);
    }

    /// fstab's line at FILE mounts with the options OPTS, one of `view_options`
    /// among them.
    fn view_problem(&mut self, file: &str, opts: &str) {
        let view = view_options(opts);
        if !view.is_empty() {
            self.problems.push(format!(
                "fstab's {file} mounts with {}: a subdirectory or an ID-mapped view of its filesystem, which the restore's mount doesn't make (mount_options drops libmount's X-* options); the backup's files under {file} would go back at the filesystem's root or with other owners",
                view.join(",")
            ));
        }
    }

    /// Whether SRC, which E, fstab's line at FILE, resolves to, is one of a
    /// thin pool's own devices, which it refuses. A thin pool's own devices
    /// (its data and metadata LVs, its -tpool, the visible pool LV, their
    /// raid1, mirror or cache sub-LVs) show the LV written first into the pool,
    /// and a dump from before the b1 btrfs-thin rerun's fix (audit D2: the sub-
    /// LVs) counted them among the devices a UUID names, so udev's link could
    /// make one fstab's pick: there is no filesystem of its own to mount, and a
    /// mount of it would write into the pool's data under its thin LVs.
    fn pool_own_problem(&mut self, e: &Value, file: &str, src: &str) -> bool {
        if !self.is_pool_own(src) {
            return false;
        }
        let spec = s(e, "spec").unwrap_or_default();
        self.problems.push(format!(
            "fstab's {file} ({spec}) is on {src}, one of a thin pool's own devices, which show only what was written first into the pool and hold no filesystem of their own: nothing can be mounted from it (a dump from an older bko-holt, which counted a thin pool's own devices among those a UUID names; dump again)"
        ));
        true
    }

    fn is_pool_own(&self, dev: &str) -> bool {
        let mut dms = self.layout.arr(&["storage", "dm_devices"]).iter();
        dms.any(|x| {
            x.get_str("name") == Some(dev) && crate::load::layout::thin_pool_own(&self.layout.v, x)
        })
    }

    /// Whether E, fstab's line at FILE, resolves to SRC, a raw volume (EMPTY:
    /// one that comes back empty), though load makes the btrfs it is of, which
    /// it refuses. A dump from before the b1 btrfs-thin rerun's fix took a
    /// mounted btrfs as mounted nowhere (its mount's device number is the
    /// filesystem's own), so of the btrfs on a thin origin and an idle thin
    /// snapshot of it (one UUID) fstab got the snapshot, a raw volume, by
    /// udev's link: what the backup has under FILE would be restored nowhere.
    /// Only that: a btrfs load makes that the source had mounted at FILE (in
    /// its mounts, or a backup source there).  An unmounted filesystem with a
    /// raw clone (an ext4 LV fstab mounts noauto and a dd copy of it the dump
    /// activated) has nothing of the backup under FILE: the note as before. (A
    /// thin pool's own devices, which show the LV written first into the pool,
    /// are no such device.)  Asked before --accept-empty is: that says the
    /// volume may come back empty, not that what the backup has under FILE may
    /// go nowhere. (By the mounts the dump found: `elsewhere::settle` takes
    /// some out.)
    fn raw_clone_problem(&mut self, e: &Value, file: &str, src: &str, empty: bool) -> bool {
        let at = file.trim_end_matches('/');
        let mounted_here = |d: &str| {
            let here = |x: &Value, k: &str| {
                x.get_str("device") == Some(d)
                    && x.get_str(k).is_some_and(|p| p.trim_end_matches('/') == at)
            };
            let has = |list: &str, k: &str| {
                let mut all = self.dumped.arr(&["storage", list]).iter();
                all.any(|x| here(x, k))
            };
            has("mounts", "target") || has("backup_sources", "path")
        };
        let btrfs = |d: &str| {
            let c = self.layout.content(d);
            c.and_then(|c| c.get_str("type")) == Some("btrfs")
        };
        let made: Vec<&str> = e
            .at(&["ambiguous", "devices"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|d| {
                *d != src
                    && !self.is_raw_volume(d)
                    && !self.is_pool_own(d)
                    && btrfs(d)
                    && mounted_here(d)
                    && self.names.dev(d).is_some()
            })
            .collect();
        if made.is_empty() {
            return false;
        }
        let spec = s(e, "spec").unwrap_or_default();
        let how = if empty {
            "that comes back empty (--accept-empty)"
        } else {
            "written back unmounted"
        };
        self.problems.push(format!(
            "fstab's {file} ({spec}) is on {src}, a raw volume {how}, though load makes {}, where the dump found that filesystem too: the backup's files under {file} would be restored nowhere (a dump from an older bko-holt, which didn't take a mounted btrfs as mounted; dump again)",
            made.join(" and ")
        ));
        true
    }

    /// The problems of E, a line of FSTAB at FILE, of type TY, that the restore
    /// doesn't mount, as it goes by what was read where (load/elsewhere.rs): the
    /// restored fstab has it all the same, so what refuses a line that is
    /// mounted refuses this one.  Not one that wouldn't be mounted anyway: of a
    /// device that isn't restored, or noauto and not mounted when the dump was
    /// made.
    fn skipped_line_problems(&mut self, fstab: &[Value], e: &Value, file: &str, ty: &str) {
        let opts = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
        let has = |o: &str| opts.split(',').any(|x| x == o);
        let mounts = self.dumped.arr(&["storage", "mounts"]);
        let was_there = mounts.iter().any(|m| m.get_str("target") == Some(file));
        let named = s(e, "resolves_to");
        let fell_back = named.is_none();
        let src = named.or_else(|| self.mounted_device_at(self.dumped, fstab, file, ty, e));
        let Some(src) = src.filter(|d| !self.unmade.contains(d)) else {
            return;
        };
        if !fell_back && self.pool_own_problem(e, file, &src) || self.names.dev(&src).is_none() {
            return;
        }
        if self.is_raw_volume(&src) {
            let raw = self.raw_dms();
            let its = raw.iter().find(|d| d.get_str("name") == Some(&src));
            let lv = its.and_then(crate::load::rawvol::raw_lv);
            let empty = lv.is_some_and(|f| self.accepted.contains(&f));
            if !fell_back && !self.is_raw_partition(&src) {
                self.raw_clone_problem(e, file, &src, empty);
            }
            return;
        }
        if has("noauto") && !has("x-systemd.automount") && !was_there {
            return;
        }
        self.view_problem(file, &opts);
        self.fstab_type_problem(file, ty, &src);
        self.mount_point_problem(file, &src);
    }

    pub(super) fn mount(&mut self) -> Vec<Cmd> {
        let target = self.opts.target.clone();
        // (mount point in the restored system, command)
        let mut ms: Vec<(String, Cmd)> = Vec::new();
        let mut out_mkdir: Vec<String> = Vec::new();
        // Ubuntu Core's fstab is the base snap's binds and tmpfs, none of
        // them the backup's tree (load/snapcore.rs mounts that).
        let own_tree = if crate::load::kdelinux::of(&self.layout.v).is_some() {
            Some(("KDE Linux", "the btrfs top level and the ESP"))
        } else if crate::load::gnomeos::of(&self.layout.v).is_some() {
            Some(("GNOME OS", "the root's btrfs top level and the ESP"))
        } else if crate::load::steamos::of(&self.layout.v).is_some() {
            Some(("SteamOS", "its eight partitions"))
        } else if crate::load::zimaos::of(&self.layout.v).is_some() {
            Some(("ZimaOS", "p7 and p8 where ZimaOS mounts them"))
        } else {
            None
        };
        let own_fstab = own_tree.map(|(os, tree)| {
            let files = self
                .layout
                .arr(&["storage", "fstab"])
                .iter()
                .filter(|e| s(e, "type").as_deref() != Some("swap"))
                .filter(|e| !crate::load::steamos::fstab_of_the_eight(&self.layout.v, e))
                .filter_map(|e| s(e, "file").filter(|f| f.starts_with('/')))
                .collect::<Vec<_>>();
            (os, tree, files)
        });
        // KDE Linux's tree is the btrfs top level and the ESP
        // (load/kdelinux.rs), not fstab's: a line the user added is
        // restored with /etc, and mounted by the restored system, but not
        // here (its paths would be the top level's, not @system's).
        // SteamOS's is its eight partitions (load/steamos.rs); fstab's own
        // lines of those (/efi, /esp, /home) are mounted, from the roles.
        if let Some((os, tree, files)) = own_fstab.as_ref().filter(|f| !f.2.is_empty()) {
            self.notes.push(format!(
                "{os}: fstab's {} {} not mounted for the restore: the tree is {tree}; the line comes back with /etc",
                files.join(", "),
                if files.len() == 1 { "is" } else { "are" }
            ));
        }
        let fstab = if crate::load::snapcore::of(&self.layout.v).is_some()
            || crate::load::tinyhat::of(&self.layout.v).is_some()
            || crate::load::puppy::of(&self.layout.v).is_some()
            || crate::load::easyos::of(&self.layout.v).is_some()
            || own_fstab.is_some()
        {
            &[][..]
        } else {
            self.layout.arr(&["storage", "fstab"])
        };
        // (fstab line, file, type, source, filesystem) of the lines on an
        // NTFS or exFAT left empty (`left_empty`), not mounted.
        let mut left_empty: Vec<(Value, String, String, String, String)> = Vec::new();
        for e in fstab {
            let file = s(e, "file").unwrap_or_default();
            let ty = s(e, "type").unwrap_or_default();
            if ty == "swap" || !file.starts_with('/') {
                continue;
            }
            if !safe_target_subpath(&file) {
                self.problems.push(format!(
                    "fstab's {file:?} isn't a safe mount path under the target"
                ));
                continue;
            }
            if crate::load::elsewhere::skips(e) {
                self.skipped_line_problems(fstab, e, &file, &ty);
                continue;
            }
            // FreeBSD: mounted where the source had it, below a link's
            // target (fstab_real_mount_point); so what hid it, hid it there.
            let file = self.fstab_real_mount_point(e, &file).unwrap_or(file);
            if self.was_hidden(&s(e, "spec").unwrap_or_default(), &file) {
                // (Said: `hidden_disks_note`, `bsd_unmounted_note`; and what becomes of
                // the line, where another disk's is mounted at its place.)
                if let Some(src) = s(e, "resolves_to") {
                    let src = crate::other::geli::fstab_src(self.layout, e, src);
                    self.bsd_line_unmounted(e, &file, &src);
                }
                continue;
            }
            // A spec the dump couldn't resolve (a dump before OG4 H-2's fix
            // took PARTLABEL=data,\040"x" as `data, "x`), for a mount point
            // the source had a device mounted on when it was dumped: that
            // device.  The backup's files under it are that file system's;
            // restored into the one below, the restored system's own mount
            // of it would hide them.  Once (two such lines: the first).
            let fell_back = s(e, "resolves_to").is_none();
            let resolved = s(e, "resolves_to").or_else(|| {
                if ms.iter().any(|(f, _)| *f == file) {
                    return None;
                }
                self.mounted_device_at(self.layout, fstab, &file, &ty, e)
            });
            let Some(src) = resolved else {
                // A legacy ZFS dataset fstab mounts (TrueNAS's boot-pool/grub,
                // perhaps): load/zfs_be.rs's legacy mounts mount it, as the
                // source had it mounted there.
                let legacy_source = ty == "zfs"
                    && self
                        .layout
                        .arr(&["storage", "backup_sources"])
                        .iter()
                        .any(|b| {
                            s(b, "path").as_deref() == Some(file.as_str())
                                && s(b, "source") == s(e, "spec")
                        });
                let stand_in = (file.trim_end_matches('/') == "/boot/efi")
                    .then(|| self.tree_esp_for_boot_efi())
                    .flatten();
                if let Some((dev, _, _)) = stand_in {
                    self.notes.push(format!(
                        "fstab's {file} ({ty}) was on a disk missing from the backup: the ESP copy {dev} has its UUID now, and the boot stage mounts it there, with its own files (the missing disk's aren't in the backup)"
                    ));
                } else if self.zvol_ufs(&s(e, "spec").unwrap_or_default()).is_some() {
                    // (`zvol_mounts` has it, if the source had it mounted.)
                } else if ty == "zfs"
                    && !legacy_source
                    && self.fam == Some(crate::other::Family::FreeBsd)
                {
                    // (`legacy_mounts` has those the source had mounted.)
                    let ds = s(e, "spec").unwrap_or_default();
                    if !self
                        .legacy_sources()
                        .iter()
                        .any(|(p, d)| *p == file && *d == ds)
                    {
                        self.notes.push(format!(
                            "fstab's {file} is the ZFS dataset {ds}, which wasn't mounted there when the dump was made; not mounted for the restore"
                        ));
                    }
                } else if !legacy_source {
                    self.notes.push(format!(
                        "fstab's {file} ({ty}) isn't on the layout's disks; not mounted"
                    ));
                }
                continue;
            };
            let src = crate::other::geli::fstab_src(self.layout, e, src);
            // Nothing recognised there and --accept-empty given: no
            // filesystem to mount (load/unrecognised.rs, which says so).
            if self.unmade.contains(&src) {
                continue;
            }
            if !fell_back && self.pool_own_problem(e, &file, &src) {
                continue;
            }
            let Some(dev) = self.names.dev(&src) else {
                self.notes
                    .push(format!("fstab's {file} is on {src}, which isn't restored"));
                continue;
            };
            // NTFS and exFAT: format leaves the partition empty, so there is
            // nothing to mount, and a mount of it would fail after the
            // disks were written, before the restore (audit r2stacks-2).
            // On a disk this run doesn't partition, a node that holds that
            // filesystem now (the source's own disk in place: a resume, an
            // `--only mount`) is mounted as found, as it always was, and the
            // backup's files under it go back into it
            // (`Mapping::windows_found`).
            let is_unmounted = self.unmounted_kind(e, &file, &src) == Some(false);
            if let Some(fs) = self.left_empty(&src) {
                if self.names.mapping.windows_found.contains(&src) {
                    // (`line_unmounted` says it of one that isn't mounted.)
                    if !is_unmounted {
                        self.notes.push(format!(
                            "fstab's {file} ({ty}) is on {src}, whose {fs} is on {dev} already, which this run doesn't partition: mounted for the restore as found, so what the backup has under {file} is restored into it"
                        ));
                    }
                } else {
                    // Said once the tree's mount points are all known.
                    left_empty.push((e.clone(), file.clone(), ty.clone(), src.clone(), fs));
                    continue;
                }
            }
            // A raw volume that comes back empty (`accepted`): its VG/LV.
            let empty = self
                .raw_dms()
                .iter()
                .find(|d| s(d, "name").as_deref() == Some(&src))
                .and_then(crate::load::rawvol::raw_lv)
                .filter(|f| self.accepted.contains(f));
            // A raw partition (crate::rawpart) has no filesystem until the
            // restore stage writes its image, and is written unmounted.
            if self.is_raw_volume(&src) && !self.is_raw_partition(&src) {
                if !fell_back && self.raw_clone_problem(e, &file, &src, empty.is_some()) {
                    continue;
                }
                if let Some(lv) = empty {
                    self.notes.push(format!(
                        "fstab's {file} is on {src} ({lv}), which comes back empty (--accept-empty): not mounted for the restore; the restored fstab still names it, so make its filesystem, or take that line out, before starting the restored system"
                    ));
                    continue;
                }
                self.notes.push(format!(
                    "fstab's {file} is on {src}, a raw volume: written from its image by the restore stage, not mounted for the restore"
                ));
                continue;
            }
            if self.is_raw_partition(&src) {
                self.notes.push(format!(
                    "fstab's {file} is on {src}, a raw partition: written from its image by the restore stage, not mounted for the restore"
                ));
                continue;
            }
            // A line whose btrfs subvolume was gone, or at whose place nothing
            // was mounted when the source was dumped: the backup has the files
            // of what is below (load/unlisted.rs).
            if self.gone_line(e, &file, &src)
                || self.line_unmounted(e, &file, &src)
                || self.bsd_line_unmounted(e, &file, &src)
            {
                // (Whether it is mounted or not, a line that the dump misread
                // is refused.)
                let has = |o: &str| crate::load::unlisted::has_option(e, o);
                if !has("noauto") || has("x-systemd.automount") {
                    let options = s(e, "options").unwrap_or_default();
                    self.view_problem(&file, &crate::mounts::unescape(&options));
                    self.fstab_type_problem(&file, &ty, &src);
                    self.mount_point_problem(&file, &src);
                }
                continue;
            }
            if fell_back {
                let back = if self.is_hidden_at(&file, &src) {
                    String::new()
                } else {
                    format!(", so that the backup's files under {file} go back on it")
                };
                self.notes.push(format!(
                    "fstab's {file} ({}, {ty}) names no device the dump could resolve; mounted from {src}, which the source had mounted there when it was dumped{back}",
                    s(e, "spec").unwrap_or_default()
                ));
            }
            let ty = self.fstab_none_type(e, &file, &src, ty);
            // The options as libmount gives them to the kernel on the
            // source: fstab(5)'s octal escapes decoded (`subvol=@VirtualBox\040VMs`
            // is the subvolume `@VirtualBox VMs`); `mount -o` on a command
            // line decodes nothing (audit records-2).  The dump keeps
            // fstab's spelling, which --reformat writes back.
            let raw = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
            self.view_problem(&file, &raw);
            let mut opts = mount_options(&raw);
            // A transactional-update root names no subvolume: the default,
            // which during a pending update isn't the slot the backup's /
            // holds (load/transactional.rs).
            if let Some(b) = (file == "/" && may_mount_btrfs(e))
                .then(|| crate::load::transactional::booted_root(&self.layout.v))
                .flatten()
            {
                if !opts
                    .split(',')
                    .any(|o| o.starts_with("subvol=") || o.starts_with("subvolid="))
                {
                    opts = if opts == "defaults" {
                        format!("subvol={b}")
                    } else {
                        format!("{opts},subvol={b}")
                    };
                }
            }
            // A HAMMER2 PFS (DragonFly's vbd0s1d@ROOT): the same PFS here.
            let dev =
                match s(e, "spec").and_then(|sp| sp.split_once('@').map(|(_, l)| l.to_string())) {
                    Some(l) if ty == "hammer2" => format!("{dev}@{l}"),
                    _ => dev,
                };
            // What the dump misread (load/misread.rs): a type that is a
            // piece of the mount point (A22), a mount point that isn't
            // UTF-8 (records-7).
            self.fstab_type_problem(&file, &ty, &src);
            self.mount_point_problem(&file, &src);
            let dir = format!("{target}{}", if file == "/" { "" } else { &file });
            // RedoxFS mounts through its FUSE driver (it goes to the
            // background once the tree is up).
            if ty == "redoxfs" {
                // Its daemon would hold load's output pipe open: its own log.
                let (qdev, qdir) = (shell_quote(&dev), shell_quote(&dir));
                let script = format!(
                    "redoxfs {qdev} {qdir} >{RUN_DIR}/redoxfs.log 2>&1 </dev/null; i=0; until mountpoint -q {qdir}; do i=$((i + 1)); [ $i -lt 60 ] || {{ cat {RUN_DIR}/redoxfs.log; exit 1; }}; sleep 1; done"
                );
                ms.push((file.clone(), Cmd::new(&["sh", "-c", &script])));
                out_mkdir.push(dir.clone());
                continue;
            }
            // Haiku's mount takes no option list worth giving.
            if self.fam == Some(crate::other::Family::Haiku) {
                ms.push((file.clone(), Cmd::new(&["mount", "-t", &ty, &dev, &dir])));
                continue;
            }
            // A btrfs whose compression nothing the restore sees gave
            // (btrfs_forces_zstd): written through compress-force=zstd.
            let force = may_mount_btrfs(e)
                && self
                    .btrfs_fs_on(&src)
                    .is_some_and(|fs| self.btrfs_forces_zstd(&fs));
            if force {
                opts = if opts == "defaults" {
                    "compress-force=zstd".to_string()
                } else {
                    format!("{opts},compress-force=zstd")
                };
            }
            // An ext whose superblock says panic (tune2fs -e panic, which
            // format keeps) and whose fstab names no errors=: mounted for
            // the restore with errors=remount-ro, so that an error there (a
            // failing or full target) fails the stage, settle seeing the
            // read-only superblock, instead of panicking the rescue system
            // mid-restore.  A mount option only: the superblock keeps the
            // source's.
            let calm = matches!(ty.as_str(), "ext2" | "ext3" | "ext4")
                && !opts.split(',').any(|o| o.starts_with("errors="))
                && self
                    .layout
                    .content(&src)
                    .and_then(|c| s(c, "errors_behavior"))
                    .is_some_and(|e| e == "panic");
            if calm {
                opts = if opts == "defaults" {
                    "errors=remount-ro".to_string()
                } else {
                    format!("{opts},errors=remount-ro")
                };
            }
            if opts == "defaults" {
                opts = crate::other::Family::no_mount_options(self.fam).into();
            }
            let c = Cmd::new(&["mount", "-t", &ty, "-o", &opts, &dev, &dir]);
            ms.push((
                file.clone(),
                if force {
                    c.why("compress-force=zstd: the source's btrfs is zstd-compressed, and no property or fstab option says so")
                } else if calm {
                    c.why("errors=remount-ro for the restore only: the source's ext superblock says panic on an error (kept), which here would panic the rescue system instead of failing the stage")
                } else {
                    c
                },
            ));
        }
        self.btrfs_fit_problems();
        let bootfs: Vec<String> = self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                p.at(&["properties", "bootfs"])
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect();
        // illumos: what the booted system's root is, and the boot
        // environments that aren't booted (none of either elsewhere).
        let illumos_root = self.illumos_root();
        let other_bes = self.illumos_other_bes();
        // Linux, FreeBSD: the dataset the source had at `/`.  Any other
        // with mountpoint=/ (a BE that isn't the booted one: the bootfs of
        // an activation awaiting its reboot, one mounted elsewhere at dump
        // time) and its descendants are left unmounted: mounted, it would
        // cover the booted one, take its files, and leave the bootfs empty
        // (audit zfs-1).  One restored through its sources is mounted
        // there (`be_mount_cmds`).
        let zfs_root = self.booted_zfs_root();
        let not_root: Vec<String> = match &zfs_root {
            None => Vec::new(),
            Some(r) => self
                .layout
                .arr(&["storage", "zfs", "tools", "datasets"])
                .iter()
                .filter(|d| {
                    s(d, "mountpoint").as_deref() == Some("/")
                        && s(d, "canmount").as_deref() != Some("off")
                })
                .filter_map(|d| s(d, "name"))
                .filter(|n| n != r && !r.starts_with(&format!("{n}/")))
                .collect(),
        };
        for ds in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let name = s(&ds, "name").unwrap_or_default();
            let mp = s(&ds, "mountpoint").unwrap_or_default();
            let canmount = s(&ds, "canmount").unwrap_or("on".into());
            // A root dataset is canmount=noauto, mounted by the initramfs
            // (root=ZFS=...); it was mounted when the dump was made.
            let was_mounted = s(&ds, "mounted").as_deref() == Some("yes");
            // An inactive boot environment the dump has backup sources for
            // (crate::zfs_be): mounted below, at its sources' paths.
            if self.in_restored_be(&name) {
                continue;
            }
            // An illumos boot environment (POOL/ROOT/NAME, beadm's) that
            // isn't the booted one: not in the backup, so made but not
            // filled (docs/design/openindiana.md, decision 3).
            if self.fam == Some(crate::other::Family::Illumos)
                && s(&ds, "type").as_deref() != Some("volume")
                && (other_bes.iter().any(|b| b.dataset == name)
                    || !bootfs.contains(&name) && !was_mounted)
            {
                if let [_, "ROOT", be] = name.split('/').collect::<Vec<_>>()[..] {
                    self.notes.push(format!("boot environment {be} ({name}) isn't the booted one: it comes back as an empty plain dataset (only the booted BE is restored)"));
                }
            }
            // Whatever it was mounted for then (beadm mount, a backup), or
            // the bootfs of an activation awaiting its reboot: its own
            // mountpoints are the booted one's, `/` and /var, and it would
            // cover them and take their files.
            if other_bes.iter().any(|b| b.holds(&name))
                || (mp == "/" && illumos_root.as_ref().is_some_and(|r| *r != name))
            {
                continue;
            }
            // FreeBSD: mounted where the source had it, and not at all where
            // it had it unmounted (load/zfs_be.rs).
            if self.fam == Some(crate::other::Family::FreeBsd) && mp != "legacy" {
                if s(&ds, "mounted").as_deref() == Some("no") || self.was_hidden(&name, &mp) {
                    continue;
                }
                if let Some(at) = self.mounted_elsewhere(&ds, &mp) {
                    let dir = format!("{target}{at}");
                    let c = Cmd::new(&["mount", "-t", "zfs", &self.zname(&name), &dir]);
                    ms.push((at.clone(), c.why(format!("where the source had it mounted when the dump was made, and so where the backup has its files; the restored system mounts it by its own settings (mountpoint={mp})"))));
                    out_mkdir.push(dir);
                    continue;
                }
            }
            if let Some(top) = not_root
                .iter()
                .find(|n| **n == name || name.starts_with(&format!("{n}/")))
            {
                if mp.starts_with('/') && canmount != "off" && (canmount != "noauto" || was_mounted)
                {
                    self.notes.push(format!(
                        "ZFS: {name} (mountpoint {mp}) isn't mounted for the restore: {top} isn't the booted root ({}), and its mountpoint is the booted one's; it comes back empty",
                        zfs_root.as_deref().unwrap_or_default()
                    ));
                }
                continue;
            }
            if !mp.starts_with('/')
                || canmount == "off"
                || (canmount == "noauto" && !bootfs.contains(&name) && !was_mounted)
            {
                continue;
            }
            // illumos won't mount over a directory that isn't empty (the
            // mount points the datasets' creation left): -O, overlaid.
            if self.fam == Some(crate::other::Family::Illumos) {
                ms.push((mp, Cmd::new(&["zfs", "mount", "-O", &self.zname(&name)])));
            } else {
                ms.push((mp, Cmd::new(&["zfs", "mount", &self.zname(&name)])));
            }
        }
        // A pool's boot dataset with mountpoint=legacy (OmniOS's cloud image:
        // the boot loader and the kernel mount it as /, fstab doesn't): mounted
        // as / with the system's mount, since zfs mount refuses legacy ones.
        if !ms.iter().any(|(p, _)| p == "/") {
            let ds = self
                .layout
                .v
                .at(&["storage", "zfs", "tools", "datasets"])
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let legacy: Vec<String> = ds
                .iter()
                .filter(|d| s(d, "mountpoint").as_deref() == Some("legacy"))
                .filter_map(|d| s(d, "name"))
                .collect();
            // (illumos: the booted one, which needn't be the bootfs.)
            if let Some(name) = legacy
                .iter()
                .find(|n| illumos_root.as_ref() == Some(n))
                .or_else(|| legacy.iter().find(|n| bootfs.contains(n)))
            {
                let fs_flag = if self.fam == Some(crate::other::Family::Illumos) {
                    "-F"
                } else {
                    "-t"
                };
                ms.push((
                    "/".into(),
                    Cmd::new(&["mount", fs_flag, "zfs", &self.zname(name), &target]),
                ));
            }
        }
        // Legacy datasets mounted at a backup source's path on the source
        // (TrueNAS's /boot/grub), and the inactive boot environments at
        // their sources' paths (load/zfs_be.rs).
        let have: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
        let extra = self.legacy_mounts(&have);
        ms.extend(extra);
        let extra = self.zvol_mounts();
        ms.extend(extra);
        let extra = self.be_mount_cmds();
        // (illumos' aren't `mount`s: zfs-mount makes no directory.)
        out_mkdir.extend(extra.iter().map(|(p, _)| format!("{target}{p}")));
        ms.extend(extra);
        // ABRoot (load/abroot.rs): the init LV, the other root and /var,
        // which no fstab line mounts.
        if let Some(a) = crate::load::abroot::of(&self.layout.v) {
            let have: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
            let extra = self.abroot_mounts(&a.clone(), &have);
            ms.extend(extra);
        }
        // KDE Linux (load/kdelinux.rs): no fstab; the btrfs top level at /
        // and the ESP at @system/boot, the backup's tree.
        if let Some(k) = crate::load::kdelinux::of(&self.layout.v) {
            let extra = self.kdelinux_mounts(&k.clone());
            ms.extend(extra);
        }
        // GNOME OS (load/gnomeos.rs): no fstab; the root's btrfs top level
        // at / and the ESP where gpt-auto had it, the backup's tree.
        if let Some(g) = crate::load::gnomeos::of(&self.layout.v) {
            let extra = self.gnomeos_mounts(&g.clone());
            ms.extend(extra);
        }
        // SteamOS (load/steamos.rs): not fstab's; its eight partitions, the
        // other slot as a chroot at /var/mnt.
        if let Some(st) = crate::load::steamos::of(&self.layout.v) {
            let extra = self.steamos_mounts(&st.clone());
            ms.extend(extra);
        }
        // Ubuntu Core (load/snapcore.rs): the four partitions at
        // snap-bootstrap's mount points; it has no fstab and no `/`.
        let snapcore = crate::load::snapcore::of(&self.layout.v).cloned();
        if let Some(sc) = &snapcore {
            let extra = self.snapcore_mounts(sc);
            ms.extend(extra);
        }
        // Tiny Hat (load/tinyhat.rs): the ESP, TINYHAT and THDATA at the
        // backup's tree; it has no fstab and no `/` either.
        let tinyhat = crate::load::tinyhat::of(&self.layout.v).cloned();
        if let Some(th) = &tinyhat {
            let extra = self.tinyhat_mounts(th);
            ms.extend(extra);
        }
        // Puppy (load/puppy.rs): the frugal install's ext4 and the ESP at
        // the backup's tree; its fstab is empty and there is no `/`.
        let puppy = crate::load::puppy::of(&self.layout.v).cloned();
        if let Some(pp) = &puppy {
            let extra = self.puppy_mounts(pp);
            ms.extend(extra);
        }
        // ZimaOS (load/zimaos.rs): p7 (live) and p8 at the backup's tree;
        // no fstab of its own here, and no `/` (a slot's squashfs, raw).
        if let Some(z) = crate::load::zimaos::of(&self.layout.v).cloned() {
            let extra = self.zimaos_mounts(&z);
            ms.extend(extra);
        }
        // EasyOS (load/easyos.rs): the working partition and the FAT at the
        // backup's tree; no fstab of its own and no `/`.
        let easyos = crate::load::easyos::of(&self.layout.v).cloned();
        if let Some(e) = &easyos {
            let extra = self.easyos_mounts(e);
            ms.extend(extra);
        }
        // Solus: the ESP at /boot, which fstab leaves out
        // (docs/design/solus.md): the restore puts its files back on it.
        if self.solus_cbm() && !ms.iter().any(|(p, _)| p == "/boot") {
            let extra = self.solus_esp_mount();
            ms.extend(extra);
        }
        // The ESPs the installed system never mounts (load/espdir.rs,
        // docs/design/stick-stacks.md D9): those a stick backup has under
        // /run/bko-esp, and gpt-auto's at /efi or /boot, which no fstab
        // line mounts.  Not where the system's own module has the tree.
        if own_fstab.is_none()
            && snapcore.is_none()
            && tinyhat.is_none()
            && puppy.is_none()
            && easyos.is_none()
        {
            let extra = self.tree_esp_mounts();
            ms.extend(extra);
            let have: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
            let extra = self.gpt_auto_esp_mounts(&have);
            ms.extend(extra);
        }
        // What the source had mounted where no fstab line mounts anything,
        // on a filesystem load makes again (load/unlisted.rs): mounted
        // there, so that its files go back on it.
        self.unlisted_mounts(&mut ms);
        self.by_hand_mounts(&mut ms);
        self.mount_hidden_esps(&mut ms);
        // The NTFS and exFAT lines not mounted: what the backup has under
        // them left out of the restore, unless a mount point of the tree is
        // below one (its files are there in the backup too).
        for (_, file, ..) in &left_empty {
            let under = format!("{}/", file.trim_end_matches('/'));
            if !ms.iter().any(|(p, _)| p.starts_with(&under)) {
                self.left_empty_paths.push(file.clone());
            }
        }
        self.leave_seconds_out(&ms);
        self.moved_notes(&ms);
        self.line_notes(&ms);
        self.over_notes(&ms);
        ms.sort_by(|a, b| {
            let depth = |p: &str| if p == "/" { 0 } else { p.matches('/').count() };
            depth(&a.0).cmp(&depth(&b.0)).then(a.0.cmp(&b.0))
        });
        self.covered_notes(&ms);
        for (e, file, ty, src, fs) in left_empty {
            let below = !self.left_empty_paths.contains(&file);
            self.left_empty_note(&e, &file, &ty, &src, &fs, below);
        }
        if !ms.iter().any(|(p, _)| p == "/")
            && snapcore.is_none()
            && tinyhat.is_none()
            && puppy.is_none()
            && crate::load::zimaos::of(&self.layout.v).is_none()
            && easyos.is_none()
        {
            // A target mistyped: no fault of the backup's.
            let mapping = self.names.mapping;
            let untargeted = !mapping.problems.is_empty()
                && self
                    .layout
                    .disks
                    .iter()
                    .any(|d| mapping.target_of(&d.name).is_none());
            self.problems.push(if untargeted {
                "/ can't be restored while a disk of the source has no target".into()
            } else {
                "nothing in fstab or the ZFS datasets mounts /".into()
            });
        }
        self.last.mounts.clone_from(&ms);
        // openKylin's mount points the physical root lacks (load/ostree.rs).
        let absent = if self.fam.is_none() {
            crate::load::ostree::absent_mount_points(self.layout)
        } else {
            Vec::new()
        };
        let mut out = Vec::new();
        for (p, mut c) in ms {
            let dir = if p == "/" {
                target.clone()
            } else {
                format!("{target}{p}")
            };
            self.fat_time(&p, &mut c);
            self.mount_points.push(dir.clone());
            if c.argv[0] == "mount" && absent.contains(&p) {
                out.extend(self.ostree_absent_mount_cmds(&p, &dir, c));
                continue;
            }
            if c.argv[0] == "mount" || out_mkdir.contains(&dir) {
                out.push(Cmd::new(&["mkdir", "-p", &dir]));
            }
            match self.mount_if_made(&p, &c) {
                Some(if_made) => {
                    out.push(if_made);
                    self.mounted_later.push((dir.clone(), c));
                }
                None => out.push(c),
            }
            for d in self.moved_dirs.iter().filter(|d| d.on == p) {
                out.push(Cmd::new(&["mkdir", "-p", &format!("{target}{}", d.at)]).why("the place of a filesystem that was hidden there: the backup may have only what was seen there, not this directory"));
            }
            // Tiny Hat's TINYHAT: no reserve on this mount (load/tinyhat.rs).
            if tinyhat.is_some() && p == crate::tinyhat::BOOT_AT {
                out.push(crate::load::tinyhat::no_reserve(&dir));
            }
            // EasyOS: mke2fs's lost+found, where the source had none.
            if let Some(c) = easyos.as_ref().and_then(|e| self.easyos_lost_found(e, &p)) {
                out.push(c);
            }
        }
        out
    }

    /// The mount stage's command for C, the mount at P, where that is a
    /// mounted snapshot's that the restore stage makes: only if it is there,
    /// as after a restart of the rescue system.  Its directory stays empty
    /// till then: the main restore leaves it out.
    fn mount_if_made(&mut self, p: &str, c: &Cmd) -> Option<Cmd> {
        let mut plans = self.btrfs.iter();
        let (uuid, path) =
            plans.find_map(|(u, b)| Some((u.clone(), b.made_later_at(p)?.path.clone())))?;
        let fss = self.layout.arr(&["storage", "btrfs"]).iter();
        let fs = fss
            .clone()
            .find(|f| s(f, "uuid").as_ref() == Some(&uuid))
            .cloned();
        let dev = self.btrfs_dev(&uuid, fs.as_ref())?;
        let mut args = vec![dev, btrfs_top(&uuid), path.clone(), RUN.to_string()];
        args.extend(c.argv.iter().cloned());
        Some(Cmd::script(MOUNT_IF_MADE, &args).why(format!(
            "{path}: made by the restore stage, which mounts it here then; mounted now only if an earlier restore stage made it"
        )))
    }
}
