//! Filesystems the source had mounted where no fstab line mounts them: a
//! mount by hand, a systemd .mount unit, udisks.  The backup follows the
//! running mounts (`crate::report::sources`), so it holds their files at
//! their mount points; when load makes the filesystem again (formats its
//! device), the mount stage mounts it there too, so that the restore puts
//! the files back on it and not into the directory of the filesystem below.
//! The restored fstab is the source's, untouched: it didn't list them, so
//! the restored one doesn't either.  The restore writes into every mount,
//! so a mount the source had read-only is mounted read-write here.
//!
//! Found on the A100 (2026-12-15, `BackShot1` of KDE neon 24.04): Debian's
//! ext4 on nvme0n1p3, mounted read-only at /mnt/debian by hand, its GRUB
//! first in `BootOrder`: load made it again empty and restored its files
//! into the root's /mnt/debian, and the restored machine stopped at
//! `grub>`.
//!
//! Left as before: a mount whose device load doesn't format (the backup
//! drive and other disks the dump doesn't have, a network or memory
//! filesystem, a raw volume or partition, an ESP the partition stage
//! writes byte for byte); ZFS datasets (mounted by name, `zfs mount` and
//! `legacy_mounts`); the systems whose own module builds the tree
//! (`fstab_tree`).  Where load writes the device but can't put the files
//! back on it (it makes no filesystem there: NTFS, exFAT, `--accept-empty`,
//! a raw image; only a directory of it was mounted, a bind mount whose
//! filesystem wasn't mounted whole; no btrfs subvolume known), the plan
//! says so in a note: the files go into the filesystem below.
//!
//! A filesystem mounted whole at two paths is restored at the first only
//! (an fstab one before any other, else the first by path): the second's
//! contents are left out of the restore, as the btrfs aliases' are, and
//! the restored system mounts it again where it wants it.  An fstab line
//! that mounts it elsewhere but wasn't mounted when backed up (noauto)
//! holds none of its files: it is mounted at both (with the options of
//! the mount by hand, which the first of the two sets), and that line's
//! directory is left out.  A btrfs subvolume reached at its own path
//! through a mounted parent subvolume (`MicroOS`'s /etc) needs no mount
//! of its own; one reached at another path through one mounted when
//! backed up, no other mount covering that path (a snapper snapshot), is
//! restored there, as without the mount by hand, and stays a shared
//! snapshot; one that isn't reached at all is added to the filesystem's
//! shared-snapshot plan (`btrfs_plans`) as one of its mounts, so that
//! format makes it and the aliases it shows are left out.

use super::commands::{Builder, Cmd, safe_target_subpath};
use super::shared::{self, glob_literal, under_dir};
use crate::json::Value;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// PATH without a trailing slash, `/` kept.
fn trim(p: &str) -> String {
    if p.len() > 1 {
        p.trim_end_matches('/').to_string()
    } else {
        p.to_string()
    }
}

/// A backup source the running system had mounted where no fstab line
/// mounts anything.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unlisted {
    /// Where the backup holds it (the backup source's `path`).
    pub path: String,
    /// Where the running system had it.
    pub from: String,
    /// The dump's device.
    pub device: String,
    pub fstype: String,
    /// A btrfs mount's subvolume, from the top level without a leading
    /// slash (`""` the top level).
    pub subvol: Option<String>,
    /// The mount's root (mountinfo's FSROOT): `/` for a whole filesystem.
    pub root: String,
    /// The mount's options and its superblock's, comma-joined.
    pub options: String,
}

impl Unlisted {
    /// Whether the mount showed the whole filesystem (a btrfs: the whole
    /// subvolume), not only a directory of it.
    fn whole(&self) -> bool {
        let r = self.root.trim_matches('/');
        match (&self.fstype[..], &self.subvol) {
            ("btrfs", Some(sv)) => r == sv.trim_matches('/'),
            ("btrfs", None) => true,
            _ => r.is_empty(),
        }
    }

    fn read_only(&self) -> bool {
        self.options.split(',').any(|o| o == "ro")
    }

    /// The filesystem it is, for telling a second mount of it: the device
    /// and, on btrfs, the subvolume.
    fn identity(&self) -> (String, String) {
        (self.device.clone(), self.subvol.clone().unwrap_or_default())
    }
}

/// Where the btrfs subvolume SV shows through the mounts MS (target,
/// subvolume), with the target of the mount of the subvolume it is nested
/// in that shows it there; the deepest such subvolume's first.  Not where
/// a mount at one of COVER (any filesystem's mount point) below that
/// target covers the path: there the files go into that mount.
fn shown_at(ms: &[shared::Mount], sv: &str, cover: &[String]) -> Vec<(String, String)> {
    let under = |inner: &str, outer: &str| {
        outer.is_empty() || inner == outer || inner.starts_with(&format!("{outer}/"))
    };
    let mut via: Vec<&shared::Mount> = ms
        .iter()
        .filter(|m| m.subvol != sv && under(sv, &m.subvol))
        .collect();
    via.sort_by_key(|m| std::cmp::Reverse(m.subvol.len()));
    via.into_iter()
        .map(|m| {
            let rest = if m.subvol.is_empty() {
                sv
            } else {
                sv[m.subvol.len()..].trim_start_matches('/')
            };
            let at = if m.target == "/" {
                format!("/{rest}")
            } else {
                format!("{}/{rest}", m.target)
            };
            (at, m.target.clone())
        })
        .filter(|(at, t)| {
            !cover
                .iter()
                .any(|c| c != t && under_dir(c, t) && under_dir(at, c))
        })
        .collect()
}

/// Where the filesystem U is mounted already, by WAY (a btrfs's) or
/// MOUNTED (`mounted_identities`', and the mount stage's so far), and
/// whether the backup holds its files there: one that does first.
fn first_mount(
    u: &Unlisted,
    way: Option<&BtrfsWay>,
    mounted: &[((String, String), String, bool)],
) -> Option<(String, bool)> {
    if let Some(BtrfsWay::Twice(at)) = way {
        return Some((at.clone(), true));
    }
    let id = u.identity();
    let at = |held: bool| {
        mounted
            .iter()
            .find(|(i, _, h)| *i == id && *h == held)
            .map(|(_, p, _)| (p.clone(), held))
    };
    at(true).or_else(|| at(false))
}

/// What becomes of a btrfs `Unlisted` (`btrfs_plans` decides, the mount
/// stage acts).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BtrfsWay {
    /// Mounted at its path: one of the plan's mounts.
    Mount(String),
    /// Reached at its path through a mounted parent subvolume.
    Through,
    /// The subvolume is mounted already, at this path, where the backup
    /// holds its files.
    Twice(String),
    /// Mounted at its path: one of the plan's mounts; fstab's lines mount
    /// the subvolume at these paths too, which weren't mounted when backed
    /// up, so the backup holds none of its files there.
    Unheld(Vec<String>),
}

impl Builder<'_> {
    /// Whether this layout's tree is fstab's: a Linux system whose own
    /// module doesn't build it (KDE Linux, GNOME OS, `SteamOS`, Ubuntu
    /// Core, Tiny Hat, Puppy, `EasyOS`).
    fn fstab_tree(&self) -> bool {
        let v = &self.layout.v;
        self.fam.is_none()
            && super::kdelinux::of(v).is_none()
            && super::gnomeos::of(v).is_none()
            && super::steamos::of(v).is_none()
            && super::snapcore::of(v).is_none()
            && super::tinyhat::of(v).is_none()
            && super::puppy::of(v).is_none()
            && super::easyos::of(v).is_none()
    }

    /// The backup sources the running system had mounted at a path no
    /// fstab line names, on a device the dump has, but `/`, ZFS datasets
    /// and raw images: by path, parents first.
    pub(crate) fn unlisted_sources(&self) -> Vec<Unlisted> {
        if !self.fstab_tree() {
            return Vec::new();
        }
        let fstab_files: Vec<String> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter_map(|e| s(e, "file"))
            .filter(|f| f.starts_with('/'))
            .map(|f| trim(&f))
            .collect();
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let mut out: Vec<Unlisted> = Vec::new();
        for b in self.layout.arr(&["storage", "backup_sources"]) {
            let (Some(path), Some(from), Some(device), Some(fstype)) =
                (s(b, "path"), s(b, "from"), s(b, "device"), s(b, "fstype"))
            else {
                continue;
            };
            let path = trim(&path);
            if path == "/"
                || !path.starts_with('/')
                || matches!(fstype.as_str(), "zfs" | "raw")
                || fstab_files.contains(&path)
                || out.iter().any(|u| u.path == path)
            {
                continue;
            }
            // The mount on top there, as the dump's mounts list it.
            let m = mounts
                .iter()
                .filter(|m| m.get("alias_of").is_none())
                .rfind(|m| s(m, "target").is_some_and(|t| trim(&t) == trim(&from)));
            let root = m.and_then(|m| s(m, "root")).unwrap_or_else(|| "/".into());
            let options = m
                .map(|m| {
                    format!(
                        "{},{}",
                        s(m, "options").unwrap_or_default(),
                        s(m, "super_options").unwrap_or_default()
                    )
                })
                .unwrap_or_default();
            let subvol = (fstype == "btrfs")
                .then(|| s(b, "subvol"))
                .flatten()
                .map(|v| v.trim_matches('/').to_string());
            out.push(Unlisted {
                path,
                from,
                device,
                fstype,
                subvol,
                root,
                options,
            });
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    /// The btrfs filesystem on DEVS (its devices), with the subvolumes
    /// SUBS (their paths) and the plan's mounts MS (fstab's): each
    /// `Unlisted` of it, and what becomes of it; MS gets those mounted.
    /// One whose subvolume isn't among SUBS (nor the top level) isn't
    /// made by format: none.  Called by `btrfs_plans`, which keeps the
    /// ways for the mount stage.
    pub(crate) fn unlisted_btrfs(
        &self,
        devs: &[String],
        subs: &[String],
        ms: &mut Vec<shared::Mount>,
    ) -> Vec<(String, BtrfsWay)> {
        let mut out = Vec::new();
        let all = self.unlisted_sources();
        let sources = self.layout.arr(&["storage", "backup_sources"]);
        // The paths the backup holds this filesystem's files at: those
        // the running system had it mounted at.
        let held: Vec<String> = sources
            .iter()
            .filter(|b| b.get("from").is_some_and(|f| !f.is_null()))
            .filter(|b| s(b, "device").is_some_and(|d| devs.contains(&d)))
            .filter_map(|b| s(b, "path"))
            .map(|p| trim(&p))
            .collect();
        // Every mount point, the backup's or the mount stage's, that may
        // cover where a subvolume shows through a parent.
        let mut points: Vec<String> = sources
            .iter()
            .filter_map(|b| s(b, "path"))
            .chain(
                self.layout
                    .arr(&["storage", "fstab"])
                    .iter()
                    .filter_map(|e| s(e, "file")),
            )
            .filter(|p| p.starts_with('/'))
            .map(|p| trim(&p))
            .collect();
        points.extend(all.iter().map(|u| u.path.clone()));
        for u in all.iter().cloned() {
            if u.fstype != "btrfs" || !devs.contains(&u.device) || !u.whole() {
                continue;
            }
            let Some(sv) = u.subvol.clone() else {
                continue;
            };
            if !sv.is_empty() && !subs.contains(&sv) {
                continue;
            }
            if ms.iter().any(|m| m.target == u.path) {
                continue;
            }
            let cover: Vec<String> = ms
                .iter()
                .map(|m| m.target.clone())
                .chain(points.iter().cloned())
                .filter(|p| *p != u.path)
                .collect();
            let shown = shown_at(ms, &sv, &cover);
            if shown.iter().any(|(at, _)| *at == u.path) {
                out.push((u.path.clone(), BtrfsWay::Through));
            } else if let Some(m) = ms
                .iter()
                .find(|m| m.subvol == sv && held.contains(&m.target))
            {
                out.push((u.path.clone(), BtrfsWay::Twice(m.target.clone())));
            } else if let Some((at, _)) = shown.into_iter().find(|(_, via)| held.contains(via)) {
                // Reached at its own path through a parent mounted when
                // backed up (a snapper snapshot under /.snapshots):
                // restored there, as without the mount by hand (a shared
                // snapshot stays one).
                out.push((u.path.clone(), BtrfsWay::Twice(at)));
            } else {
                // fstab's mounts of it that weren't mounted when backed
                // up (noauto) hold none of its files: its files are at
                // its path.
                let unheld: Vec<String> = ms
                    .iter()
                    .filter(|m| m.subvol == sv)
                    .map(|m| m.target.clone())
                    .collect();
                ms.push(shared::Mount {
                    target: u.path.clone(),
                    subvol: sv.clone(),
                });
                out.push((
                    u.path.clone(),
                    if unheld.is_empty() {
                        BtrfsWay::Mount(sv)
                    } else {
                        BtrfsWay::Unheld(unheld)
                    },
                ));
            }
        }
        out
    }

    /// The mount stage's mounts of the `Unlisted` load makes again, at
    /// their paths, added to MS (the stage's mounts so far, by path).  The
    /// paths of a filesystem's second mount go to `unlisted_globs`, left
    /// out of the restore.
    pub(crate) fn unlisted_mounts(&mut self, ms: &mut Vec<(String, Cmd)>) {
        let t = self.opts.target.clone();
        let have: Vec<String> = ms.iter().map(|(p, _)| trim(p)).collect();
        let all = self.unlisted_sources();
        let mut mounted = self.mounted_identities(&have);
        for u in &all {
            if have.contains(&u.path) {
                continue;
            }
            let what = format!("the {} on {}", u.fstype, u.device);
            let Some((dev, ty)) = self.unlisted_made(u) else {
                if let Some(n) = self.unlisted_unmade_note(u, &what) {
                    self.notes.push(n);
                }
                continue;
            };
            let empty = |why: &str| {
                format!(
                    "{what}, mounted at {} when backed up, is made again empty: {why}; what the backup has under {} goes into the filesystem below it",
                    u.from, u.path
                )
            };
            if !safe_target_subpath(&u.path) {
                self.notes
                    .push(empty("its path isn't a safe one under the target"));
                continue;
            }
            if !u.whole() {
                self.notes.push(empty(&format!(
                    "only its directory {} was mounted there (a bind mount, its filesystem not mounted whole), and load mounts whole filesystems",
                    u.root
                )));
                continue;
            }
            let way = if u.fstype == "btrfs" {
                let way = self
                    .unlisted_btrfs_ways
                    .iter()
                    .find(|(p, _)| *p == u.path)
                    .map(|(_, w)| w.clone());
                match (way, &u.subvol) {
                    (Some(BtrfsWay::Through), _) => continue,
                    (None, None) => {
                        self.notes
                            .push(empty("the dump doesn't say which btrfs subvolume it was"));
                        continue;
                    }
                    (None, Some(sv)) => {
                        self.notes.push(empty(&format!(
                            "its subvolume {} isn't one the dump lists for the filesystem",
                            if sv.is_empty() { "(the top level)" } else { sv }
                        )));
                        continue;
                    }
                    (w, _) => w,
                }
            } else {
                None
            };
            // A second mount of a filesystem mounted already.
            let first = first_mount(u, way.as_ref(), &mounted);
            let others = match (way, first) {
                (Some(BtrfsWay::Unheld(o)), _) => o,
                (_, Some((first, true))) => {
                    self.unlisted_twice(u, &what, &first, &all, &have);
                    continue;
                }
                (_, Some((other, false))) => vec![other],
                _ => Vec::new(),
            };
            let opts = self.unlisted_options(u, &ty);
            // btrfs's options are the filesystem's, which / sets first.
            let same = u.fstype != "btrfs";
            for other in &others {
                self.unlisted_unheld(u, &what, other, same);
                if same {
                    Self::unlisted_same_options(ms, other, &ty, &opts);
                }
            }
            let ro = if u.read_only() {
                ", read-write here (the source had it read-only)"
            } else {
                ""
            };
            self.notes.push(format!(
                "{what} was mounted at {} when backed up, though fstab has no line for it: mounted there for the restore{ro}, so that its files go back on it; the restored fstab doesn't list it, as the source's didn't",
                u.path
            ));
            let dir = format!("{t}{}", u.path);
            let c = Cmd::new(&["mount", "-t", &ty, "-o", &opts, &dev, &dir]);
            ms.push((
                u.path.clone(),
                c.why(format!(
                    "{}: mounted at {} when backed up, by no fstab line",
                    u.device, u.from
                )),
            ));
            mounted.push((u.identity(), u.path.clone(), true));
        }
    }

    /// The mount stage's mount at OTHER (an fstab line's) of a filesystem
    /// it mounts by hand too, with OPTS (`unlisted_options`, made as TY)
    /// instead of its own: a second mount of a mounted block device takes
    /// the first one's superblock and ignores its own options, and the
    /// stage mounts by depth, so OTHER may come first, and the restore
    /// writes through the mount by hand (a FAT's owner and masks, which its
    /// chown and chmod must match; f2fs's compression).
    fn unlisted_same_options(ms: &mut [(String, Cmd)], other: &str, ty: &str, opts: &str) {
        for (p, c) in ms.iter_mut() {
            if trim(p) == other
                && c.argv.len() == 7
                && c.argv[0] == "mount"
                && c.argv[1] == "-t"
                && c.argv[3] == "-o"
                && (c.argv[2] == ty || c.argv[2] == "auto")
            {
                c.argv[4] = opts.to_string();
            }
        }
    }

    /// U, WHAT the filesystem it is, mounted by an fstab line at OTHER too,
    /// where it wasn't mounted when backed up (noauto): the backup has its
    /// files at U's path, and at OTHER only the directory of the
    /// filesystem below, which isn't its root.  Mounted at both; OTHER's
    /// directory left out of the restore, so that its metadata isn't put
    /// on the filesystem's root.  SAME: OTHER's mount takes U's options
    /// (`unlisted_same_options`).
    fn unlisted_unheld(&mut self, u: &Unlisted, what: &str, other: &str, same: bool) {
        let opts = if same {
            format!(" (with the options of its mount at {})", u.path)
        } else {
            String::new()
        };
        self.notes.push(format!(
            "{what} is mounted at {other} by an fstab line, though it wasn't mounted there when backed up, and was mounted at {} by none: mounted at both for the restore{opts}, its files restored at {}; the backup's {other} (the directory of the filesystem below) is left out, so that it doesn't stand for the filesystem's root",
            u.path, u.path
        ));
        self.unlisted_globs
            .push(format!("!{}", glob_literal(other)));
    }

    /// The filesystems the plan mounts already at HAVE: (`Unlisted::identity`'s,
    /// path, whether the backup holds its files there).  By the backup
    /// sources at those paths (held), and by fstab's lines there that no
    /// backup source shows mounted (noauto, not mounted when backed up:
    /// not held), from the device they name; btrfs's are `btrfs_plans`'s.
    fn mounted_identities(&self, have: &[String]) -> Vec<((String, String), String, bool)> {
        let sources = self.layout.arr(&["storage", "backup_sources"]);
        let mut out: Vec<((String, String), String, bool)> = sources
            .iter()
            .filter(|b| b.get("from").is_some_and(|f| !f.is_null()))
            .filter_map(|b| {
                let path = trim(&s(b, "path")?);
                let dev = s(b, "device")?;
                let sv = (s(b, "fstype").as_deref() == Some("btrfs"))
                    .then(|| s(b, "subvol"))
                    .flatten()
                    .map(|v| v.trim_matches('/').to_string())
                    .unwrap_or_default();
                have.contains(&path).then_some(((dev, sv), path, true))
            })
            .collect();
        for e in self.layout.arr(&["storage", "fstab"]) {
            let (Some(file), Some(dev)) = (s(e, "file"), s(e, "resolves_to")) else {
                continue;
            };
            let file = trim(&file);
            if !have.contains(&file)
                || matches!(s(e, "type").as_deref(), Some("btrfs" | "swap" | "zfs"))
                || out.iter().any(|(_, p, _)| *p == file)
            {
                continue;
            }
            out.push(((dev, String::new()), file, false));
        }
        out
    }

    /// U's device here and the type the format stage makes on it, when
    /// it makes a filesystem there (not a raw image, not an unrecognised
    /// device `--accept-empty` lets through, not swap).
    fn unlisted_made(&self, u: &Unlisted) -> Option<(String, String)> {
        if self.unmade.contains(&u.device)
            || self.is_raw_volume(&u.device)
            || self.is_raw_partition(&u.device)
        {
            return None;
        }
        let dev = self.names.dev(&u.device)?;
        let ty = self
            .filesystems
            .iter()
            .find(|(d, ty, _)| *d == dev && ty != "swap")
            .map(|(_, ty, _)| ty.clone())?;
        Some((dev, ty))
    }

    /// What the plan says of U, WHAT the filesystem it is, when the format
    /// stage makes no filesystem on its device (`unlisted_made`), on a
    /// device load does write: the backup's files under its path go into
    /// the filesystem below.  None for a device load doesn't write (the
    /// backup drive, a disk left alone), which keeps its files.
    fn unlisted_unmade_note(&self, u: &Unlisted, what: &str) -> Option<String> {
        self.names.dev(&u.device)?;
        let below = format!(
            "what the backup has under {} goes into the filesystem below it",
            u.path
        );
        let not_mounted = |why: &str| {
            format!(
                "{what}, mounted at {} when backed up, isn't mounted for the restore: {why}; {below} as well",
                u.from
            )
        };
        let empty = |why: &str| {
            format!(
                "{what}, mounted at {} when backed up, is made again empty: {why}; {below}",
                u.from
            )
        };
        Some(if self.unmade.contains(&u.device) {
            empty("nothing load recognised was on it (--accept-empty)")
        } else if self.is_raw_volume(&u.device) || self.is_raw_partition(&u.device) {
            not_mounted("it is written from its image by the restore stage")
        } else if self
            .layout
            .device(&u.device)
            .is_some_and(|v| v.get("esp_image").is_some())
        {
            not_mounted("it is written as the source's with the partition table")
        } else {
            empty(&format!("load makes no {} there", u.fstype))
        })
    }

    /// U, WHAT the filesystem it is, mounted at FIRST already: left out of
    /// the restore at its own path, unless something of ALL or HAVE is
    /// mounted below it (restored through it, so it can't be).
    fn unlisted_twice(
        &mut self,
        u: &Unlisted,
        what: &str,
        first: &str,
        all: &[Unlisted],
        have: &[String],
    ) {
        if let Some(below) = all
            .iter()
            .map(|o| &o.path)
            .chain(have.iter())
            .find(|p| **p != u.path && under_dir(p, &u.path))
        {
            self.notes.push(format!(
                "{what} was mounted at {first} and at {} when backed up: restored at {first}, and its files at {} go into the filesystem below it as well, since {below} is mounted below it",
                u.path, u.path
            ));
        } else {
            self.notes.push(format!(
                "{what} was mounted at {first} and at {} when backed up: its files are restored at {first} only, {} left an empty directory (the restored system mounts it again where it wants it)",
                u.path, u.path
            ));
            self.unlisted_globs
                .push(format!("!{}/**", glob_literal(&u.path)));
        }
    }

    /// The options of the mount stage's mount of U, made as TY: those of
    /// the source's mount (when it was of TY) that decide how the files
    /// the restore writes are stored, or that the mount needs, never `ro`.
    /// A btrfs: its subvolume, compression (else `compress-force=zstd`
    /// where `btrfs_forces_zstd` says so), nodatacow and nodatasum (not
    /// with compress-force=zstd, which they would turn off: said).  A FAT:
    /// its short names and character sets, and the owner and masks that
    /// the restore's chown and chmod must match (vfat refuses a chown to
    /// another owner than the mount's, and a mode its masks don't show,
    /// unless `quiet`); `fat_time` adds its time zone.  An XFS: nouuid (a
    /// clone of another mounted beside it), and logdev= of the external
    /// log the format stage made it with.  An f2fs: its compression.
    fn unlisted_options(&mut self, u: &Unlisted, ty: &str) -> String {
        let same = u.fstype == ty;
        let src: Vec<&str> = if same {
            u.options.split(',').filter(|o| !o.is_empty()).collect()
        } else {
            Vec::new()
        };
        let mut o: Vec<String> = Vec::new();
        let keep = |o: &mut Vec<String>, f: &dyn Fn(&str) -> bool| {
            for x in &src {
                if f(x) && !o.iter().any(|y| y == x) {
                    o.push((*x).to_string());
                }
            }
        };
        match ty {
            "btrfs" => {
                match u.subvol.as_deref() {
                    Some("") => o.push("subvolid=5".into()),
                    Some(sv) => o.push(format!("subvol=/{sv}")),
                    None => {}
                }
                let c: Vec<String> = src
                    .iter()
                    .filter(|x| {
                        **x == "compress"
                            || x.starts_with("compress=")
                            || x.starts_with("compress-force")
                    })
                    .map(|x| (*x).to_string())
                    .collect();
                if let Some(c) = c.into_iter().next() {
                    o.push(c);
                    keep(&mut o, &|x| matches!(x, "nodatacow" | "nodatasum"));
                } else if self
                    .btrfs_fs_on(&u.device)
                    .is_some_and(|fs| self.btrfs_forces_zstd(&fs))
                {
                    // nodatacow and nodatasum turn compression off (btrfs
                    // takes the options in order): compress-force=zstd
                    // wins, as on fstab's mounts (the mount stage puts it
                    // last).
                    o.push("compress-force=zstd".into());
                    let off: Vec<&str> = ["nodatasum", "nodatacow"]
                        .into_iter()
                        .filter(|x| src.contains(x))
                        .collect();
                    if !off.is_empty() {
                        self.notes.push(format!(
                            "the btrfs on {}, mounted at {} with {} when backed up, is mounted for the restore without: it is written through compress-force=zstd (the source's btrfs is zstd-compressed, and no property or fstab option says so), which {} would turn off, and its files may not fit uncompressed",
                            u.device,
                            u.path,
                            off.join(","),
                            off.join(" and ")
                        ));
                    }
                } else {
                    keep(&mut o, &|x| matches!(x, "nodatacow" | "nodatasum"));
                }
            }
            "vfat" | "msdos" => keep(&mut o, &|x| {
                [
                    "shortname=",
                    "iocharset=",
                    "codepage=",
                    "utf8=",
                    "uid=",
                    "gid=",
                    "umask=",
                    "fmask=",
                    "dmask=",
                    "allow_utime=",
                ]
                .iter()
                .any(|p| x.starts_with(p))
                    || matches!(x, "utf8" | "quiet" | "showexec")
            }),
            "xfs" => {
                keep(&mut o, &|x| x == "nouuid");
                if let Some(l) = self.unlisted_xfs_log(u) {
                    o.push(format!("logdev={l}"));
                }
            }
            "f2fs" => keep(&mut o, &|x| {
                x.starts_with("compress_") || x.starts_with("nocompress_extension=")
            }),
            _ => {}
        }
        if o.is_empty() {
            "defaults".into()
        } else {
            o.join(",")
        }
    }

    /// The external log the format stage makes U's XFS with, here
    /// (`storage.xfs_external_logs`, as `mkfs_xfs` is given it).
    fn unlisted_xfs_log(&self, u: &Unlisted) -> Option<String> {
        let uuid = self
            .layout
            .device(&u.device)
            .and_then(|d| d.get("content"))
            .and_then(|c| s(c, "uuid"))?;
        let ld = self
            .layout
            .arr(&["storage", "xfs_external_logs"])
            .iter()
            .find(|l| s(l, "filesystem_uuid").as_deref() == Some(uuid.as_str()))
            .and_then(|l| s(l, "log_device"))?;
        self.names.dev(&ld)
    }
}

#[cfg(test)]
mod tests;
