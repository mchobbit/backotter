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
use crate::zfs_be::BootEnv;

/// fstab's options for the mount stage's own mounts: without those that
/// only matter at the restored system's own boot, and without `ro`, since
/// the restore writes into every mount (ostree's fstab mounts / ro).  Nor
/// those that leave an old log unread, which a new filesystem doesn't have:
/// the kernel refuses them without `ro` (XFS's and F2FS's `norecovery`,
/// btrfs's `rescue=`; Linux 7.3) or no longer knows them (btrfs's old
/// `nologreplay`, `usebackuproot` and `recovery`), and ext4 writes without
/// its journal.
pub(crate) fn mount_options(o: &str) -> String {
    // autorewritten
    const AT_BOOT: [&str; 10] = [
        "defaults", "noauto", "auto", "nofail", "_netdev", "user", "users", "owner", "sw", "ro",
    ];
    const NO_LOG: [&str; 5] = [
        "norecovery",
        "nologreplay",
        "noload",
        "usebackuproot",
        "recovery",
    ];
    // util-linux's ro=vfs (or ro=fs) is read-only too (MicroOS's /).  x-*
    // (kept in utab) and X-* (not even there; Nobara's X-fstrim.notrim) are
    // libmount's userspace-only options, never the kernel's.
    const DROPPED: [&str; 5] = ["ro=", "rescue=", "x-", "X-", "comment="];
    let (mut keep, _) = split_options(o);
    keep.retain(|x| {
        !x.is_empty()
            && !AT_BOOT.contains(x)
            && !NO_LOG.contains(x)
            && !DROPPED.iter().any(|start| x.starts_with(start))
    });
    if keep.is_empty() {
        "defaults".to_string()
    } else {
        keep.join(",")
    }
}

/// OPTS, as `mount_options` gives them, with OPTION added.
fn with_option(opts: &str, option: &str) -> String {
    if opts == "defaults" {
        option.to_string()
    } else {
        format!("{opts},{option}")
    }
}

/// Whether an option of OPTS starts with one of STARTS.
fn names_option(opts: &str, starts: &[&str]) -> bool {
    let mut opts = opts.split(',');
    opts.any(|o| starts.iter().any(|start| o.starts_with(start)))
}

/// The options of `o` that change what a mount shows (util-linux 2.39's
/// `X-mount.subdir=`, a subdirectory of the filesystem, and
/// `X-mount.idmap=`, an ID-mapped view; `x-` spelled too): libmount's own,
/// which `mount_options` drops with every other `X-*`/`x-*`.  Mounted
/// without them, the restore would put the files at the filesystem's
/// root, or with the unmapped owners: a problem (`Builder::mount`).
pub(crate) fn view_options(o: &str) -> Vec<&str> {
    // autorewritten
    const VIEWS: [&str; 4] = [
        "X-mount.subdir",
        "x-mount.subdir",
        "X-mount.idmap",
        "x-mount.idmap",
    ];
    let (mut all, _) = split_options(o);
    all.retain(|x| VIEWS.contains(&x.split_once('=').map_or(*x, |(name, _)| name)));
    all
}

/// The options of the line E of fstab as libmount gives them to the kernel on
/// the source: fstab(5)'s octal escapes decoded (`subvol=@VirtualBox\040VMs`
/// is the subvolume `@VirtualBox VMs`); `mount -o` on a command line decodes
/// nothing (audit records-2).  The dump keeps fstab's spelling, which
/// --reformat writes back.
fn options_of(e: &Value) -> String {
    crate::mounts::unescape(e.get_str("options").unwrap_or_default())
}

/// The restored tree's mounts, as they are found.
#[derive(Default)]
struct Tree {
    /// Each one's mount point in the restored system, and its command.
    mounts: Vec<(String, Cmd)>,
    /// The directories to make for those that aren't `mount`s.
    mkdir: Vec<String>,
}

impl Tree {
    fn has(&self, at: &str) -> bool {
        self.mounts.iter().any(|(p, _)| p == at)
    }

    fn places(&self) -> Vec<String> {
        self.mounts.iter().map(|(p, _)| p.clone()).collect()
    }
}

/// A line of fstab on a device that load makes.
struct Line<'a> {
    e: &'a Value,
    /// Where it is mounted.
    file: String,
    ty: String,
    /// The source's device, and its node here.
    src: String,
    dev: String,
    /// The dump couldn't resolve its spec: SRC is what the source had mounted
    /// there.
    fell_back: bool,
}

/// The ZFS datasets with the mount points of a root.
struct ZfsRoots {
    /// The pools' `bootfs`.
    bootfs: Vec<String>,
    /// illumos: what the booted system's root is, and the boot environments
    /// that aren't booted (none of either elsewhere).
    illumos: Option<String>,
    illumos_others: Vec<BootEnv>,
    /// Linux, FreeBSD: the dataset the source had at `/`.
    booted: Option<String>,
    /// Any other with mountpoint=/ (a BE that isn't the booted one: the bootfs
    /// of an activation awaiting its reboot, one mounted elsewhere at dump
    /// time).  It and its descendants are left unmounted: mounted, it would
    /// cover the booted one, take its files, and leave the bootfs empty (audit
    /// zfs-1).  One restored through its sources is mounted there
    /// (`be_mount_cmds`).
    not_booted: Vec<String>,
}

/// The systems that aren't mounted by an fstab of theirs, or not by that
/// alone: what finds one in a layout, and the mounts of its tree.
type OwnMounts<'a> = (
    fn(&Value) -> Option<&Value>,
    fn(&mut Builder<'a>, &Value) -> Vec<(String, Cmd)>,
);

/// The mount of the `RedoxFS` on DEV at DIR, through its FUSE driver (it goes
/// to the background once the tree is up).  That daemon would hold load's
/// output pipe open: its own log.
fn redoxfs_mount(dev: &str, dir: &str) -> Cmd {
    let (dev, dir) = (shell_quote(dev), shell_quote(dir));
    let script = format!(
        "redoxfs {dev} {dir} >{RUN_DIR}/redoxfs.log 2>&1 </dev/null; i=0; until mountpoint -q {dir}; do i=$((i + 1)); [ $i -lt 60 ] || {{ cat {RUN_DIR}/redoxfs.log; exit 1; }}; sleep 1; done"
    );
    Cmd::new(&["sh", "-c", &script])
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
        // autorewritten
        let mut options = e.get_str("options").unwrap_or_default().split(',');
        if ty != "none" || options.any(|o| matches!(o, "bind" | "rbind" | "move")) {
            return ty;
        }
        let content = self.layout.content(src);
        let content = content.filter(|c| c.get_str("usage") == Some("filesystem"));
        let found = content.and_then(|c| c.get_str("type"));
        let Some(found) = found.filter(|t| !matches!(*t, "swap" | "")) else {
            return ty;
        };
        self.notes.push(format!(
            "fstab's {file} has type none on {src}, which isn't a bind: mounted for the restore as {found}, the file system the dump found there; fstab comes back as it was"
        ));
        found.to_string()
    }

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
        // autorewritten
        if self.fam != Some(crate::other::Family::FreeBsd) {
            return None;
        }
        let (spec, ty) = (e.get_str("spec")?, e.get_str("type")?);
        let mounts = self.layout.arr(&["storage", "mounts"]).iter();
        let mut its = mounts
            .filter(|m| {
                m.get("alias_of").is_none()
                    && m.get_str("source") == Some(spec)
                    && m.get_str("fstype") == Some(ty)
            })
            .filter_map(|m| m.get_str("target"));
        let at = its.next()?;
        let last = |p: &str| {
            let name = p.trim_end_matches('/').rsplit('/').next();
            name.map(str::to_string)
        };
        let is_other = at != file && at != "/" && safe_target_subpath(at);
        (is_other && its.next().is_none() && last(at) == last(file)).then(|| at.to_string())
    }

    /// The device (kernel name) the dump's mounts show at FILE, for fstab
    /// entry E of type TY whose spec didn't resolve: the file system itself
    /// (no bind or alias: its root, or the btrfs subvolume E's `subvol=`
    /// names), of TY (or E's `auto`, or one of E's comma list), not ZFS (its
    /// datasets are mounted by name).  None when another line of FSTAB at
    /// FILE resolves (a stale or alternate line beside the one the source
    /// mounted: that one is mounted), or when E names its subvolume by
    /// `subvolid=` only (no id the dump's mounts show).
    fn mounted_device_at(
        &self,
        layout: &Layout,
        fstab: &[Value],
        file: &str,
        ty: &str,
        e: &Value,
    ) -> Option<String> {
        // autorewritten
        let another = |l: &Value| {
            !std::ptr::eq(l, e)
                && l.get_str("file") == Some(file)
                && l.get_str("resolves_to").is_some()
        };
        if ty == "zfs" || fstab.iter().any(another) {
            return None;
        }
        let options = options_of(e);
        let root = match last_value(&options, "subvol=") {
            Some(subvol) => format!("/{}", subvol.trim_start_matches('/')),
            None if last_value(&options, "subvolid=").is_some() => return None,
            None => "/".to_string(),
        };
        let is_its = |m: &&Value| {
            let fstype = m.get_str("fstype").unwrap_or_default();
            m.get_str("target") == Some(file)
                && m.get("alias_of").is_none()
                && (ty == "auto" || ty.split(',').any(|t| t == fstype))
                && m.get_str("root") == Some(&root)
        };
        // The last one mounted there is the one seen.
        let seen = layout.arr(&["storage", "mounts"]).iter().rfind(is_its)?;
        s(seen, "device")
    }

    /// SRC's filesystem type when the format stage leaves it empty
    /// (`format`'s ntfs and exfat arm: `BackOtter` makes neither).
    pub(crate) fn left_empty(&self, src: &str) -> Option<String> {
        let ty = self.layout.content(src)?.get_str("type")?;
        matches!(ty, "ntfs" | "exfat").then(|| ty.to_string())
    }

    /// The mount stage's note for LINE, on an FS that `left_empty` gives: not
    /// mounted, and what the backup has under its place left out of the
    /// restore (`left_empty_globs`): put into the filesystem below, it would
    /// be hidden there once the partition holds a filesystem again, and took
    /// that filesystem's space, a Windows volume bigger than its free space
    /// ending the restore on ENOSPC (the VM's W2); a WARNING when the line
    /// would make the restored system's boot wait for it.  BELOW: a mount
    /// point of the restore is under its place, whose files the backup holds
    /// there too: then nothing is left out, and the files go into the
    /// filesystem below.
    fn left_empty_note(&mut self, line: &Line<'_>, fs: &str, below: bool) {
        // autorewritten
        let Line {
            e, file, ty, src, ..
        } = line;
        let what = if below {
            format!(
                "so what the backup has under {file} is restored into the filesystem below, under that directory, and takes its space"
            )
        } else {
            format!(
                "and what the backup has under {file} is left out of the restore (the directory itself restored), so that it neither fills the filesystem below nor lies hidden there; the snapshot keeps it, for a restore by hand once {src} holds a filesystem again"
            )
        };
        let note = format!(
            "fstab's {file} ({ty}) is on {src}, whose {fs} the format stage leaves empty: not mounted for the restore, {what}"
        );
        let mut options = e.get_str("options").unwrap_or_default().split(',');
        let waits = !options.any(|o| matches!(o, "nofail" | "noauto" | "x-systemd.automount"));
        self.notes.push(if waits {
            format!(
                "WARNING: {note}; the line has no nofail, so the restored system's boot can wait for that {fs} and stop (systemd's emergency mode) until the partition is formatted or the line gets nofail"
            )
        } else {
            note
        });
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

    /// The problems of fstab's line at FILE, of type TY, on SRC, with the
    /// options OPTS: a view, and what the dump misread (load/misread.rs), a
    /// type that is a piece of the mount point (A22), a mount point that isn't
    /// UTF-8 (records-7).
    fn line_problems(&mut self, file: &str, ty: &str, src: &str, opts: &str) {
        self.view_problem(file, opts);
        self.fstab_type_problem(file, ty, src);
        self.mount_point_problem(file, src);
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
        // autorewritten
        let at = file.trim_end_matches('/');
        let had = |d: &str, list: &str, place: &str| {
            let mut all = self.dumped.arr(&["storage", list]).iter();
            all.any(|x| {
                let here = x.get_str(place).map(|p| p.trim_end_matches('/'));
                x.get_str("device") == Some(d) && here == Some(at)
            })
        };
        let is_btrfs = |d: &str| {
            let content = self.layout.content(d);
            content.and_then(|c| c.get_str("type")) == Some("btrfs")
        };
        let named = e.arr_at(&["ambiguous", "devices"]).iter();
        let made: Vec<&str> = named
            .filter_map(Value::as_str)
            .filter(|d| *d != src && !self.is_raw_volume(d) && !self.is_pool_own(d))
            .filter(|d| is_btrfs(d))
            .filter(|d| had(d, "mounts", "target") || had(d, "backup_sources", "path"))
            .filter(|d| self.names.dev(d).is_some())
            .collect();
        if made.is_empty() {
            return false;
        }
        let spec = e.get_str("spec").unwrap_or_default();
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

    /// The VG/LV of SRC, if it is a raw volume that comes back empty
    /// (`accepted`).
    fn accepted_empty(&self, src: &str) -> Option<String> {
        let raw = self.raw_dms();
        let its = raw.iter().find(|d| d.get_str("name") == Some(src))?;
        crate::load::rawvol::raw_lv(its).filter(|lv| self.accepted.contains(lv))
    }

    /// The problems of E, a line of FSTAB at FILE, of type TY, that the restore
    /// doesn't mount, as it goes by what was read where (load/elsewhere.rs): the
    /// restored fstab has it all the same, so what refuses a line that is
    /// mounted refuses this one.  Not one that wouldn't be mounted anyway: of a
    /// device that isn't restored, or noauto and not mounted when the dump was
    /// made.
    fn skipped_line_problems(&mut self, fstab: &[Value], e: &Value, file: &str, ty: &str) {
        // autorewritten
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
            if !fell_back && !self.is_raw_partition(&src) {
                let empty = self.accepted_empty(&src).is_some();
                self.raw_clone_problem(e, file, &src, empty);
            }
            return;
        }
        let options = options_of(e);
        let has = |o: &str| options.split(',').any(|x| x == o);
        let mut mounts = self.dumped.arr(&["storage", "mounts"]).iter();
        let was_there = mounts.any(|m| m.get_str("target") == Some(file));
        if has("noauto") && !has("x-systemd.automount") && !was_there {
            return;
        }
        self.line_problems(file, ty, &src, &options);
    }

    pub(super) fn mount(&mut self) -> Vec<Cmd> {
        // autorewritten
        let layout = self.layout;
        let v = &layout.v;
        // Ubuntu Core's fstab is the base snap's binds and tmpfs, none of
        // them the backup's tree; Tiny Hat and EasyOS have none of their own,
        // and Puppy's is empty.  None of them has a `/` (`own_mounts`).
        let rootless = crate::load::snapcore::of(v).is_some()
            || crate::load::tinyhat::of(v).is_some()
            || crate::load::puppy::of(v).is_some()
            || crate::load::easyos::of(v).is_some();
        let by_fstab = !self.own_tree_note() && !rootless;
        let mut tree = Tree::default();
        // The lines on an NTFS or exFAT left empty (`left_empty`), not
        // mounted, with that type.
        let mut left_empty = Vec::new();
        if by_fstab {
            let fstab = layout.arr(&["storage", "fstab"]);
            for e in fstab {
                if let Some(line) = self.line(fstab, e, &tree) {
                    self.mount_line(line, &mut tree, &mut left_empty);
                }
            }
        }
        self.btrfs_fit_problems();
        self.zfs_mounts(&mut tree);
        self.own_mounts(&mut tree);
        // The ESPs the installed system never mounts (load/espdir.rs,
        // docs/design/stick-stacks.md D9): those a stick backup has under
        // /run/bko-esp, and gpt-auto's at /efi or /boot, which no fstab
        // line mounts.  Not where the system's own module has the tree.
        if by_fstab {
            tree.mounts.extend(self.tree_esp_mounts());
            let gpt_auto = self.gpt_auto_esp_mounts(&tree.places());
            tree.mounts.extend(gpt_auto);
        }
        // What the source had mounted where no fstab line mounts anything,
        // on a filesystem load makes again (load/unlisted.rs): mounted
        // there, so that its files go back on it.
        self.unlisted_mounts(&mut tree.mounts);
        self.by_hand_mounts(&mut tree.mounts);
        self.mount_hidden_esps(&mut tree.mounts);
        // What the backup has under the NTFS and exFAT lines is left out of
        // the restore, unless a mount point of the tree is below one (its
        // files are there in the backup too).
        for (line, _) in &left_empty {
            let under = format!("{}/", line.file.trim_end_matches('/'));
            if !tree.mounts.iter().any(|(p, _)| p.starts_with(&under)) {
                self.left_empty_paths.push(line.file.clone());
            }
        }
        self.leave_seconds_out(&tree.mounts);
        self.moved_notes(&tree.mounts);
        self.line_notes(&tree.mounts);
        self.over_notes(&tree.mounts);
        tree.mounts.sort_by(|(a, _), (b, _)| {
            let depth = |p: &str| if p == "/" { 0 } else { p.matches('/').count() };
            depth(a).cmp(&depth(b)).then(a.cmp(b))
        });
        self.covered_notes(&tree.mounts);
        for (line, fs) in &left_empty {
            let below = !self.left_empty_paths.contains(&line.file);
            self.left_empty_note(line, fs, below);
        }
        if !tree.has("/") && !rootless && crate::load::zimaos::of(v).is_none() {
            self.no_root_problem();
        }
        self.last.mounts.clone_from(&tree.mounts);
        self.mount_steps(tree)
    }

    /// Whether the system's tree is its own rather than fstab's, with a note
    /// for the lines of fstab that so aren't mounted.
    ///
    /// KDE Linux's tree is the btrfs top level and the ESP (load/kdelinux.rs):
    /// a line the user added is restored with /etc, and mounted by the
    /// restored system, but not here (its paths would be the top level's, not
    /// @system's).  `SteamOS`'s is its eight partitions (load/steamos.rs);
    /// fstab's own lines of those (/efi, /esp, /home) are mounted, from the
    /// roles.
    fn own_tree_note(&mut self) -> bool {
        // autorewritten
        let layout = self.layout;
        let v = &layout.v;
        let (os, tree) = if crate::load::kdelinux::of(v).is_some() {
            ("KDE Linux", "the btrfs top level and the ESP")
        } else if crate::load::gnomeos::of(v).is_some() {
            ("GNOME OS", "the root's btrfs top level and the ESP")
        } else if crate::load::steamos::of(v).is_some() {
            ("SteamOS", "its eight partitions")
        } else if crate::load::zimaos::of(v).is_some() {
            ("ZimaOS", "p7 and p8 where ZimaOS mounts them")
        } else {
            return false;
        };
        let lines = layout.arr(&["storage", "fstab"]).iter();
        let files: Vec<&str> = lines
            .filter(|e| e.get_str("type") != Some("swap"))
            .filter(|e| !crate::load::steamos::fstab_of_the_eight(v, e))
            .filter_map(|e| e.get_str("file").filter(|f| f.starts_with('/')))
            .collect();
        if !files.is_empty() {
            self.notes.push(format!(
                "{os}: fstab's {} {} not mounted for the restore: the tree is {tree}; the line comes back with /etc",
                files.join(", "),
                if files.len() == 1 { "is" } else { "are" }
            ));
        }
        true
    }

    /// The line E of FSTAB, if it is on a device that load makes; what there
    /// is to say of any other is said here.  TREE: what is mounted so far.
    fn line<'l>(&mut self, fstab: &[Value], e: &'l Value, tree: &Tree) -> Option<Line<'l>> {
        // autorewritten
        let file = s(e, "file").unwrap_or_default();
        let ty = s(e, "type").unwrap_or_default();
        if ty == "swap" || !file.starts_with('/') {
            return None;
        }
        if !safe_target_subpath(&file) {
            self.problems.push(format!(
                "fstab's {file:?} isn't a safe mount path under the target"
            ));
            return None;
        }
        if crate::load::elsewhere::skips(e) {
            self.skipped_line_problems(fstab, e, &file, &ty);
            return None;
        }
        // FreeBSD: mounted where the source had it, below a link's target; so
        // what hid it, hid it there.
        let file = self.fstab_real_mount_point(e, &file).unwrap_or(file);
        if self.was_hidden(e.get_str("spec").unwrap_or_default(), &file) {
            // (Said: `hidden_disks_note`, `bsd_unmounted_note`; and what becomes of
            // the line, where another disk's is mounted at its place.)
            if let Some(src) = s(e, "resolves_to") {
                let src = crate::other::geli::fstab_src(self.layout, e, src);
                self.bsd_line_unmounted(e, &file, &src);
            }
            return None;
        }
        // A spec the dump couldn't resolve (a dump before OG4 H-2's fix
        // took PARTLABEL=data,\040"x" as `data, "x`), for a mount point
        // the source had a device mounted on when it was dumped: that
        // device.  The backup's files under it are that file system's;
        // restored into the one below, the restored system's own mount
        // of it would hide them.  Once (two such lines: the first).
        let named = s(e, "resolves_to");
        let fell_back = named.is_none();
        let src = match named {
            None if !tree.has(&file) => self.mounted_device_at(self.layout, fstab, &file, &ty, e),
            named => named,
        };
        let Some(src) = src else {
            self.unresolved_note(e, &file, &ty);
            return None;
        };
        let src = crate::other::geli::fstab_src(self.layout, e, src);
        // Nothing recognised there and --accept-empty given: no
        // filesystem to mount (load/unrecognised.rs, which says so).
        if self.unmade.contains(&src) || !fell_back && self.pool_own_problem(e, &file, &src) {
            return None;
        }
        let Some(dev) = self.names.dev(&src) else {
            self.notes
                .push(format!("fstab's {file} is on {src}, which isn't restored"));
            return None;
        };
        Some(Line {
            e,
            file,
            ty,
            src,
            dev,
            fell_back,
        })
    }

    /// The note for fstab's line E at FILE, of type TY, on no device of the
    /// layout, unless something else mounts it.
    fn unresolved_note(&mut self, e: &Value, file: &str, ty: &str) {
        // autorewritten
        let spec = e.get_str("spec");
        // A legacy ZFS dataset fstab mounts (TrueNAS's boot-pool/grub,
        // perhaps): load/zfs_be.rs's legacy mounts mount it, as the source
        // had it mounted there.
        let mut sources = self.layout.arr(&["storage", "backup_sources"]).iter();
        let has_source = ty == "zfs"
            && sources.any(|b| b.get_str("path") == Some(file) && b.get_str("source") == spec);
        let spec = spec.unwrap_or_default();
        let is_efi = file.trim_end_matches('/') == "/boot/efi";
        let stand_in = is_efi.then(|| self.tree_esp_for_boot_efi()).flatten();
        if let Some((dev, _, _)) = stand_in {
            self.notes.push(format!(
                "fstab's {file} ({ty}) was on a disk missing from the backup: the ESP copy {dev} has its UUID now, and the boot stage mounts it there, with its own files (the missing disk's aren't in the backup)"
            ));
        } else if has_source || self.zvol_ufs(spec).is_some() {
            // (`zvol_mounts` has the latter, if the source had it mounted.)
        } else if ty == "zfs" && self.fam == Some(crate::other::Family::FreeBsd) {
            // (`legacy_mounts` has those the source had mounted.)
            let mut legacy = self.legacy_sources().iter();
            if !legacy.any(|(at, ds)| at == file && ds == spec) {
                self.notes.push(format!(
                    "fstab's {file} is the ZFS dataset {spec}, which wasn't mounted there when the dump was made; not mounted for the restore"
                ));
            }
        } else {
            self.notes.push(format!(
                "fstab's {file} ({ty}) isn't on the layout's disks; not mounted"
            ));
        }
    }

    /// Mounts LINE in TREE, or says why not.  One on an NTFS or exFAT that
    /// format leaves empty goes into `LEFT_EMPTY`: there is nothing to mount,
    /// and a mount of it would fail after the disks were written, before the
    /// restore (audit r2stacks-2); it is said once the tree's mount points are
    /// all known.
    fn mount_line<'l>(
        &mut self,
        mut line: Line<'l>,
        tree: &mut Tree,
        left_empty: &mut Vec<(Line<'l>, String)>,
    ) {
        // autorewritten
        let e = line.e;
        if let Some(fs) = self.left_empty(&line.src) {
            // On a disk this run doesn't partition, a node that holds that
            // filesystem now (the source's own disk in place: a resume, an
            // `--only mount`) is mounted as found, and the backup's files
            // under it go back into it.
            if !self.names.mapping.windows_found.contains(&line.src) {
                left_empty.push((line, fs));
                return;
            }
            self.windows_found_note(&line, &fs);
        }
        if self.is_raw_line(&line) || self.is_unmounted_line(&line) {
            return;
        }
        if line.fell_back {
            self.fell_back_note(&line);
        }
        line.ty = self.fstab_none_type(e, &line.file, &line.src, line.ty);
        let options = options_of(e);
        self.line_problems(&line.file, &line.ty, &line.src, &options);
        if line.ty == "redoxfs" {
            tree.mkdir.push(self.place(&line.file));
        }
        let options = self.with_own_devices(&line, mount_options(&options));
        let mount = self.line_mount(&line, options);
        tree.mounts.push((line.file, mount));
    }

    fn windows_found_note(&mut self, line: &Line<'_>, fs: &str) {
        // autorewritten
        let Line {
            e,
            file,
            ty,
            src,
            dev,
            ..
        } = line;
        // (`line_unmounted` says it of one that isn't mounted.)
        if self.unmounted_kind(e, file, src) != Some(false) {
            self.notes.push(format!(
                "fstab's {file} ({ty}) is on {src}, whose {fs} is on {dev} already, which this run doesn't partition: mounted for the restore as found, so what the backup has under {file} is restored into it"
            ));
        }
    }

    /// Whether LINE is on a raw volume or a raw partition (`crate::rawpart`),
    /// which has no filesystem until the restore stage writes its image, and
    /// is written unmounted, or comes back empty; says so.
    fn is_raw_line(&mut self, line: &Line<'_>) -> bool {
        // autorewritten
        let Line { e, file, src, .. } = line;
        if self.is_raw_partition(src) {
            self.notes.push(format!(
                "fstab's {file} is on {src}, a raw partition: written from its image by the restore stage, not mounted for the restore"
            ));
            return true;
        }
        if !self.is_raw_volume(src) {
            return false;
        }
        let empty = self.accepted_empty(src);
        if !line.fell_back && self.raw_clone_problem(e, file, src, empty.is_some()) {
            return true;
        }
        self.notes.push(match empty {
            Some(lv) => format!(
                "fstab's {file} is on {src} ({lv}), which comes back empty (--accept-empty): not mounted for the restore; the restored fstab still names it, so make its filesystem, or take that line out, before starting the restored system"
            ),
            None => format!(
                "fstab's {file} is on {src}, a raw volume: written from its image by the restore stage, not mounted for the restore"
            ),
        });
        true
    }

    /// Whether LINE isn't mounted since its btrfs subvolume was gone, or
    /// nothing was mounted at its place when the source was dumped: the backup
    /// has the files of what is below (load/unlisted.rs).
    fn is_unmounted_line(&mut self, line: &Line<'_>) -> bool {
        // autorewritten
        let Line {
            e, file, ty, src, ..
        } = line;
        if !(self.gone_line(e, file, src)
            || self.line_unmounted(e, file, src)
            || self.bsd_line_unmounted(e, file, src))
        {
            return false;
        }
        // (Whether it is mounted or not, a line that the dump misread is
        // refused.)
        let has = |o: &str| crate::load::unlisted::has_option(e, o);
        if !has("noauto") || has("x-systemd.automount") {
            self.line_problems(file, ty, src, &options_of(e));
        }
        true
    }

    fn fell_back_note(&mut self, line: &Line<'_>) {
        // autorewritten
        let Line {
            e, file, ty, src, ..
        } = line;
        let back = if self.is_hidden_at(file, src) {
            String::new()
        } else {
            format!(", so that the backup's files under {file} go back on it")
        };
        self.notes.push(format!(
            "fstab's {file} ({}, {ty}) names no device the dump could resolve; mounted from {src}, which the source had mounted there when it was dumped{back}",
            e.get_str("spec").unwrap_or_default()
        ));
    }

    /// The directory here of the restored system's P.
    fn place(&self, p: &str) -> String {
        let below = if p == "/" { "" } else { p };
        format!("{}{below}", self.opts.target)
    }

    /// OPTS (`mount_options`) of LINE, without those that name another device of
    /// its filesystem's as the source did: here that is none, or some other
    /// disk's, the source's own maybe.  An XFS's external log is named by its
    /// node here, on which format made it; one without a node is a problem.
    /// The others aren't needed: mkfs.xfs makes the log inside where the dump
    /// has no external one, load makes no realtime section, and the kernel
    /// knows a btrfs's devices.  (The restored fstab stays the source's.)
    fn with_own_devices(&mut self, line: &Line<'_>, opts: String) -> String {
        let Some(content) = self.layout.content(&line.src) else {
            return opts;
        };
        let naming: &[&str] = match content.get_str("type") {
            Some("xfs") => &["logdev=", "rtdev="],
            Some("btrfs") => &["device="],
            _ => return opts,
        };
        let (mut keep, _) = split_options(&opts);
        let names_log = keep.iter().any(|o| o.starts_with("logdev="));
        keep.retain(|o| *o != "defaults" && !naming.iter().any(|n| o.starts_with(n)));
        let log = content.get_str("uuid").and_then(|u| self.xfs_log(u));
        let node = log.and_then(|l| self.names.dev(l));
        let is_external =
            log.is_some() || content.get("log_internal").and_then(Value::as_bool) == Some(false);
        if naming.contains(&"logdev=") && node.is_none() && names_log && is_external {
            self.problems.push(format!(
                "fstab's {} is an XFS on {} with its log on another device ({}), which isn't restored: it can't be mounted without its log",
                line.file,
                line.src,
                log.unwrap_or("the dump doesn't say which")
            ));
        }
        let node = node.map(|n| format!("logdev={n}"));
        keep.extend(node.as_deref());
        if keep.is_empty() {
            "defaults".into()
        } else {
            keep.join(",")
        }
    }

    /// The command that mounts LINE, with the options OPTS (`mount_options`).
    fn line_mount(&self, line: &Line<'_>, mut opts: String) -> Cmd {
        // autorewritten
        let Line { e, file, ty, .. } = line;
        let dir = self.place(file);
        // A HAMMER2 PFS (DragonFly's vbd0s1d@ROOT): the same PFS here.
        let pfs = e.get_str("spec").and_then(|spec| spec.split_once('@'));
        let dev = match pfs {
            Some((_, pfs)) if ty == "hammer2" => format!("{}@{pfs}", line.dev),
            _ => line.dev.clone(),
        };
        if ty == "redoxfs" {
            return redoxfs_mount(&dev, &dir);
        }
        // Haiku's mount takes no option list worth giving.
        if self.fam == Some(crate::other::Family::Haiku) {
            return Cmd::new(&["mount", "-t", ty, &dev, &dir]);
        }
        // A transactional-update root names no subvolume: the default,
        // which during a pending update isn't the slot the backup's /
        // holds (load/transactional.rs).
        if file == "/"
            && may_mount_btrfs(e)
            && !names_option(&opts, &["subvol=", "subvolid="])
            && let Some(slot) = crate::load::transactional::booted_root(&self.layout.v)
        {
            opts = with_option(&opts, &format!("subvol={slot}"));
        }
        let more = self.restore_only_option(line, &opts);
        if let Some((option, _)) = more {
            opts = with_option(&opts, option);
        }
        if opts == "defaults" {
            opts = crate::other::Family::no_mount_options(self.fam).into();
        }
        let mount = Cmd::new(&["mount", "-t", ty, "-o", &opts, &dev, &dir]);
        match more {
            Some((_, why)) => mount.why(why),
            None => mount,
        }
    }

    /// The option LINE is mounted with for the restore only, OPTS being its
    /// own, and why.
    fn restore_only_option(
        &self,
        line: &Line<'_>,
        opts: &str,
    ) -> Option<(&'static str, &'static str)> {
        // autorewritten
        // A btrfs whose compression nothing the restore sees gave
        // (btrfs_forces_zstd): written through compress-force=zstd.
        let btrfs = self
            .btrfs_fs_on(&line.src)
            .filter(|_| may_mount_btrfs(line.e));
        if btrfs.is_some_and(|fs| self.btrfs_forces_zstd(&fs)) {
            return Some((
                "compress-force=zstd",
                "compress-force=zstd: the source's btrfs is zstd-compressed, and no property or fstab option says so",
            ));
        }
        // An ext whose superblock says panic (tune2fs -e panic, which
        // format keeps) and whose fstab names no errors=: mounted for
        // the restore with errors=remount-ro, so that an error there (a
        // failing or full target) fails the stage, settle seeing the
        // read-only superblock, instead of panicking the rescue system
        // mid-restore.  A mount option only: the superblock keeps the
        // source's.
        let content = self.layout.content(&line.src);
        let panics = matches!(line.ty.as_str(), "ext2" | "ext3" | "ext4")
            && content.and_then(|c| c.get_str("errors_behavior")) == Some("panic");
        (panics && !names_option(opts, &["errors="])).then_some((
            "errors=remount-ro",
            "errors=remount-ro for the restore only: the source's ext superblock says panic on an error (kept), which here would panic the rescue system instead of failing the stage",
        ))
    }

    /// Mounts the ZFS datasets in TREE.
    fn zfs_mounts(&mut self, tree: &mut Tree) {
        // autorewritten
        let layout = self.layout;
        let datasets = layout.arr(&["storage", "zfs", "tools", "datasets"]);
        let roots = self.zfs_roots(datasets);
        for ds in datasets {
            self.dataset_mount(ds, &roots, tree);
        }
        // A pool's boot dataset with mountpoint=legacy (OmniOS's cloud image:
        // the boot loader and the kernel mount it as /, fstab doesn't): mounted
        // as / with the system's mount, since zfs mount refuses legacy ones.
        if !tree.has("/") {
            let legacy = datasets
                .iter()
                .filter(|d| d.get_str("mountpoint") == Some("legacy"));
            let legacy: Vec<&str> = legacy.filter_map(|d| d.get_str("name")).collect();
            // (illumos: the booted one, which needn't be the bootfs.)
            let mut names = legacy.iter();
            let booted = names.find(|n| roots.illumos.as_deref() == Some(n));
            let is_bootfs = |n: &&&str| roots.bootfs.iter().any(|b| b == *n);
            if let Some(name) = booted.or_else(|| legacy.iter().find(is_bootfs)) {
                let type_flag = match self.fam {
                    Some(crate::other::Family::Illumos) => "-F",
                    _ => "-t",
                };
                let argv = [
                    "mount",
                    type_flag,
                    "zfs",
                    &self.zname(name),
                    &self.opts.target,
                ];
                tree.mounts.push(("/".into(), Cmd::new(&argv)));
            }
        }
        // Legacy datasets mounted at a backup source's path on the source
        // (TrueNAS's /boot/grub), and the inactive boot environments at
        // their sources' paths (load/zfs_be.rs).
        let legacy = self.legacy_mounts(&tree.places());
        tree.mounts.extend(legacy);
        tree.mounts.extend(self.zvol_mounts());
        let bes = self.be_mount_cmds();
        // (illumos' aren't `mount`s: zfs-mount makes no directory.)
        let target = &self.opts.target;
        tree.mkdir
            .extend(bes.iter().map(|(p, _)| format!("{target}{p}")));
        tree.mounts.extend(bes);
    }

    fn zfs_roots(&self, datasets: &[Value]) -> ZfsRoots {
        // autorewritten
        let pools = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"]);
        let bootfs = pools
            .iter()
            .filter_map(|p| p.str_at(&["properties", "bootfs"]));
        let booted = self.booted_zfs_root();
        let is_other = |name: &str| {
            booted
                .as_ref()
                .is_some_and(|b| name != b && !b.starts_with(&format!("{name}/")))
        };
        let not_booted = datasets
            .iter()
            .filter(|d| {
                d.get_str("mountpoint") == Some("/") && d.get_str("canmount") != Some("off")
            })
            .filter_map(|d| d.get_str("name"))
            .filter(|name| is_other(name));
        ZfsRoots {
            bootfs: bootfs.map(str::to_string).collect(),
            illumos: self.illumos_root(),
            illumos_others: self.illumos_other_bes(),
            not_booted: not_booted.map(str::to_string).collect(),
            booted,
        }
    }

    /// Mounts the ZFS dataset DS in TREE, if it is to be mounted.
    fn dataset_mount(&mut self, ds: &Value, roots: &ZfsRoots, tree: &mut Tree) {
        // autorewritten
        let name = ds.get_str("name").unwrap_or_default();
        let at = ds.get_str("mountpoint").unwrap_or_default();
        let canmount = ds.get_str("canmount").unwrap_or("on");
        // A root dataset is canmount=noauto, mounted by the initramfs
        // (root=ZFS=...); it was mounted when the dump was made.
        let was_mounted = ds.get_str("mounted") == Some("yes");
        let is_bootfs = roots.bootfs.iter().any(|b| b == name);
        // An inactive boot environment the dump has backup sources for
        // (crate::zfs_be): mounted at its sources' paths (`be_mount_cmds`).
        if self.in_restored_be(name) {
            return;
        }
        let is_other = roots.illumos_others.iter().any(|b| b.dataset == name);
        if is_other || !is_bootfs && !was_mounted {
            self.other_be_note(ds, name);
        }
        // Whatever it was mounted for then (beadm mount, a backup), or
        // the bootfs of an activation awaiting its reboot: its own
        // mountpoints are the booted one's, `/` and /var, and it would
        // cover them and take their files.
        let is_booted = roots.illumos.as_ref().is_none_or(|booted| booted == name);
        if roots.illumos_others.iter().any(|b| b.holds(name)) || at == "/" && !is_booted {
            return;
        }
        // FreeBSD: mounted where the source had it, and not at all where
        // it had it unmounted (load/zfs_be.rs).
        if self.fam == Some(crate::other::Family::FreeBsd) && at != "legacy" {
            if ds.get_str("mounted") == Some("no") || self.was_hidden(name, at) {
                return;
            }
            if let Some(elsewhere) = self.mounted_elsewhere(ds, at) {
                let dir = format!("{}{elsewhere}", self.opts.target);
                let mount = Cmd::new(&["mount", "-t", "zfs", &self.zname(name), &dir]);
                tree.mounts.push((elsewhere, mount.why(format!("where the source had it mounted when the dump was made, and so where the backup has its files; the restored system mounts it by its own settings (mountpoint={at})"))));
                tree.mkdir.push(dir);
                return;
            }
        }
        let can = at.starts_with('/') && canmount != "off";
        let is_auto = canmount != "noauto" || was_mounted;
        let is_in = |top: &&String| *top == name || name.starts_with(&format!("{top}/"));
        if let Some(top) = roots.not_booted.iter().find(is_in) {
            if can && is_auto {
                self.notes.push(format!(
                    "ZFS: {name} (mountpoint {at}) isn't mounted for the restore: {top} isn't the booted root ({}), and its mountpoint is the booted one's; it comes back empty",
                    roots.booted.as_deref().unwrap_or_default()
                ));
            }
            return;
        }
        if can && (is_auto || is_bootfs) {
            let mut argv = vec!["zfs", "mount"];
            // illumos won't mount over a directory that isn't empty (the
            // mount points the datasets' creation left): -O, overlaid.
            if self.fam == Some(crate::other::Family::Illumos) {
                argv.push("-O");
            }
            let dataset = self.zname(name);
            argv.push(&dataset);
            tree.mounts.push((at.to_string(), Cmd::new(&argv)));
        }
    }

    /// The note for the dataset DS, NAME, which isn't the booted one, where
    /// that is an illumos boot environment (POOL/ROOT/NAME, beadm's): not in
    /// the backup, so made but not filled (docs/design/openindiana.md,
    /// decision 3).
    fn other_be_note(&mut self, ds: &Value, name: &str) {
        if self.fam != Some(crate::other::Family::Illumos) || ds.get_str("type") == Some("volume") {
            return;
        }
        if let [_, "ROOT", be] = name.split('/').collect::<Vec<_>>()[..] {
            self.notes.push(format!("boot environment {be} ({name}) isn't the booted one: it comes back as an empty plain dataset (only the booted BE is restored)"));
        }
    }

    /// Mounts in TREE what a system mounts by its own rules.
    fn own_mounts(&mut self, tree: &mut Tree) {
        // autorewritten
        use crate::load::{
            abroot, easyos, gnomeos, kdelinux, puppy, snapcore, steamos, tinyhat, zimaos,
        };
        let layout = self.layout;
        // ABRoot: the init LV, the other root and /var, which no fstab line
        // mounts.
        if let Some(a) = abroot::of(&layout.v) {
            let its = self.abroot_mounts(a, &tree.places());
            tree.mounts.extend(its);
        }
        let systems: [OwnMounts<'_>; 8] = [
            // No fstab; the btrfs top level at / and the ESP at
            // @system/boot, the backup's tree.
            (kdelinux::of, Builder::kdelinux_mounts),
            // No fstab; the root's btrfs top level at / and the ESP where
            // gpt-auto had it, the backup's tree.
            (gnomeos::of, Builder::gnomeos_mounts),
            // Not fstab's; its eight partitions, the other slot as a chroot
            // at /var/mnt.
            (steamos::of, Builder::steamos_mounts),
            // Ubuntu Core: the four partitions at snap-bootstrap's mount
            // points; no `/`.
            (snapcore::of, Builder::snapcore_mounts),
            // The ESP, TINYHAT and THDATA at the backup's tree; no `/`.
            (tinyhat::of, Builder::tinyhat_mounts),
            // The frugal install's ext4 and the ESP at the backup's tree; no
            // `/`.
            (puppy::of, Builder::puppy_mounts),
            // p7 (live) and p8 at the backup's tree; no `/` (a slot's
            // squashfs, raw).
            (zimaos::of, Builder::zimaos_mounts),
            // The working partition and the FAT at the backup's tree; no `/`.
            (easyos::of, Builder::easyos_mounts),
        ];
        for (of, mounts) in systems {
            if let Some(system) = of(&layout.v) {
                tree.mounts.extend(mounts(self, system));
            }
        }
        // Solus: the ESP at /boot, which fstab leaves out
        // (docs/design/solus.md): the restore puts its files back on it.
        if self.solus_cbm() && !tree.has("/boot") {
            tree.mounts.extend(self.solus_esp_mount());
        }
    }

    fn no_root_problem(&mut self) {
        // autorewritten
        // A target mistyped: no fault of the backup's.
        let mapping = self.names.mapping;
        let mut disks = self.layout.disks.iter();
        let untargeted =
            !mapping.problems.is_empty() && disks.any(|d| mapping.target_of(&d.name).is_none());
        self.problems.push(if untargeted {
            "/ can't be restored while a disk of the source has no target".into()
        } else {
            "nothing in fstab or the ZFS datasets mounts /".into()
        });
    }

    /// The steps that mount TREE, in its order.
    fn mount_steps(&mut self, tree: Tree) -> Vec<Cmd> {
        // autorewritten
        let layout = self.layout;
        let is_tinyhat = crate::load::tinyhat::of(&layout.v).is_some();
        let easyos = crate::load::easyos::of(&layout.v);
        // openKylin's mount points the physical root lacks (load/ostree.rs).
        let absent = if self.fam.is_none() {
            crate::load::ostree::absent_mount_points(layout)
        } else {
            Vec::new()
        };
        let mut out = Vec::new();
        for (p, mut mount) in tree.mounts {
            let dir = self.place(&p);
            self.fat_time(&p, &mut mount);
            self.mount_points.push(dir.clone());
            let is_mount = mount.argv[0] == "mount";
            if is_mount && absent.contains(&p) {
                out.extend(self.ostree_absent_mount_cmds(&p, &dir, mount));
                continue;
            }
            if is_mount || tree.mkdir.contains(&dir) {
                out.push(Cmd::new(&["mkdir", "-p", &dir]));
            }
            match self.mount_if_made(&p, &mount) {
                Some(if_made) => {
                    out.push(if_made);
                    self.mounted_later.push((dir.clone(), mount));
                }
                None => out.push(mount),
            }
            for d in self.moved_dirs.iter().filter(|d| d.on == p) {
                let place = format!("{}{}", self.opts.target, d.at);
                out.push(Cmd::new(&["mkdir", "-p", &place]).why("the place of a filesystem that was hidden there: the backup may have only what was seen there, not this directory"));
            }
            // Tiny Hat's TINYHAT: no reserve on this mount (load/tinyhat.rs).
            if is_tinyhat && p == crate::tinyhat::BOOT_AT {
                out.push(crate::load::tinyhat::no_reserve(&dir));
            }
            // EasyOS: mke2fs's lost+found, where the source had none.
            out.extend(easyos.and_then(|e| self.easyos_lost_found(e, &p)));
        }
        out
    }

    /// The mount stage's command for C, the mount at P, where that is a
    /// mounted snapshot's that the restore stage makes: only if it is there,
    /// as after a restart of the rescue system.  Its directory stays empty
    /// till then: the main restore leaves it out.
    fn mount_if_made(&mut self, p: &str, c: &Cmd) -> Option<Cmd> {
        // autorewritten
        let layout = self.layout;
        let mut plans = self.btrfs.iter();
        let (uuid, path) = plans
            .find_map(|(uuid, plan)| Some((uuid.clone(), plan.made_later_at(p)?.path.clone())))?;
        let mut all = layout.arr(&["storage", "btrfs"]).iter();
        let fs = all.find(|f| f.get_str("uuid") == Some(&uuid));
        let dev = self.btrfs_dev(&uuid, fs)?;
        let mut args = vec![dev, btrfs_top(&uuid), path.clone(), RUN.to_string()];
        args.extend(c.argv.iter().cloned());
        Some(Cmd::script(MOUNT_IF_MADE, &args).why(format!(
            "{path}: made by the restore stage, which mounts it here then; mounted now only if an earlier restore stage made it"
        )))
    }
}
