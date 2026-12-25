//! Filesystems the source had mounted where no fstab line mounts them: a
//! mount by hand, a systemd .mount unit, udisks.  The backup follows the
//! running mounts (`crate::report::sources`), so it holds their files at
//! their mount points (but not those of one that another mount hid:
//! load/covered.rs); when load makes the filesystem again (formats its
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
//! the restored system mounts it again where it wants it.  (Of one that
//! another mount hid at one of the two see load/elsewhere.rs.)  An fstab line
//! that mounts it elsewhere but wasn't mounted when backed up
//! holds none of its files: it isn't mounted for the restore (below,
//! audit cmds2-7), its files come back through the mount by hand, and
//! what the backup has under that line's path goes back on the filesystem
//! below; one at /boot, an ESP or below /boot, mounted all the same, is
//! mounted at both (with the options of the mount by hand, which the
//! first of the two sets), and that line's directory is left out, but not
//! what the backup has in it, which goes onto the filesystem too.  A
//! btrfs subvolume reached at its own path through a mounted parent
//! subvolume (`MicroOS`'s /etc) needs no mount
//! of its own; one reached at another path through one mounted when
//! backed up, no other mount covering that path (a snapper snapshot), is
//! restored there, as without the mount by hand, and stays a shared
//! snapshot; one that isn't reached at all is added to the filesystem's
//! shared-snapshot plan (`btrfs_plans`) as one of its mounts, so that
//! format makes it and the aliases it shows are left out.
//!
//! Also left as before, with a note where the files go (audit cmds2-1):
//! one on an ostree system (load mounts fstab's lines only there); one on
//! a filesystem --reformat makes again (its fstab lines for the other mounts
//! of it are gone because the new type has no such roots, a btrfs's
//! subvolumes, and what is below the mount kept goes back into its
//! directories); and, said by layout.rs, one on a disk --pools leaves out.
//! `ABRoot` mounts its tree in its own module.  An ESP no fstab line
//! mounts at /efi or /boot (systemd's gpt-auto) is mounted like the rest,
//! so that its files go back on the new ESP: a running dump's too, since
//! the A100's neon (2026-12-15, the user's "fix it", a077652e), where
//! before its files went into the root's /efi or /boot directory, under
//! the restored system's gpt-auto mount of the new, empty ESP.  (The
//! audit branch's 84a3944d had left a running dump's one so, with a note,
//! pending the user's approval; stick-stacks.md D9 covers only the ESPs
//! `source open` mounts.)  One a dump made in an opened source marks
//! `gpt_auto` is load/espdir.rs's, mounted before.
//!
//! The other way (audit cmds2-7): an fstab line at whose place nothing was
//! mounted when the source was dumped (nothing in storage.mounts or the
//! backup sources), as it is `noauto`, or was unmounted, or names a disk that
//! was mounted elsewhere.  What the backup has at that place is the filesystem
//! below's own.  Mounted there for the restore, the line's filesystem got
//! those files, over its own of the same names, and the one below lost them (a
//! guest, 2026-12-24).  So it isn't mounted there: the files go back where the
//! source had them, the line's filesystem gets its own at the place where it was
//! read, if it was, and a note says so, and what the restored system then mounts
//! over what.  Mounted all the same are `noauto` lines at /boot and below, and
//! the ESPs, where the boot stage writes the loader, with a note; and, as the
//! dump doesn't tell of files at their places, of the lines without `noauto`
//! those that `needs_line` has.  A dump without backup sources (an older one)
//! can't tell: mounted, as before.

use super::commands::{Builder, Cmd, safe_target_subpath};
use super::elsewhere::skips;
use super::landing::{Dir, Goes, Landing, There, Told};
use super::shared::{self, glob_literal, under_dir};
use super::{RUN_DIR, shell_quote, target};
use crate::covered::{self, Seen};
use crate::json::Value;
use std::collections::BTreeSet;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// PATH without its trailing slashes, `/` kept.
fn trim(p: &str) -> String {
    let t = p.trim_end_matches('/');
    if t.is_empty() && p.starts_with('/') {
        "/".into()
    } else {
        t.to_string()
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

/// Whether the tree of the Linux layout V is fstab's: a system whose own
/// module doesn't build it (KDE Linux, GNOME OS, `SteamOS`, Ubuntu Core,
/// Tiny Hat, Puppy, `EasyOS`, `ABRoot`).
pub(crate) fn fstab_tree(v: &Value) -> bool {
    super::kdelinux::of(v).is_none()
        && super::gnomeos::of(v).is_none()
        && super::steamos::of(v).is_none()
        && super::snapcore::of(v).is_none()
        && super::tinyhat::of(v).is_none()
        && super::puppy::of(v).is_none()
        && super::easyos::of(v).is_none()
        && super::abroot::of(v).is_none()
}

/// Whether the mount stage mounts what the source, the Linux system of V,
/// had mounted where no fstab line mounts anything (the module doc).
pub(crate) fn follows_mounts(v: &Value) -> bool {
    fstab_tree(v) && super::ostree::of(v).is_none()
}

/// A second mount of a filesystem that the restore mounts already, WHAT: of its
/// directory DIR, read at AT, and at FIRST too, where it is restored.
#[derive(Debug)]
pub(crate) struct Twice {
    pub what: String,
    pub dir: Dir,
    pub at: String,
    pub first: String,
    pub why: Second,
}

/// What becomes of what the backup has at a second mount.
#[derive(Debug)]
pub(crate) enum Second {
    /// It is left out of the restore.
    Out,
    /// The same, and it isn't that filesystem's: with this mounted over it.
    Hidden(String),
    /// Something is mounted below, at this place, so it can't be left out.
    Below(String),
}

impl Twice {
    /// Its note; whether it is so of FIRST: `is_back`.
    fn text(&self, is_back: bool) -> String {
        let Self {
            what, at, first, ..
        } = self;
        match (&self.why, is_back) {
            (Second::Out, true) => format!(
                "{what} was mounted at {first} and at {at} when backed up: its files are restored at {first} only, {at} left an empty directory (the restored system mounts it again where it wants it)"
            ),
            (Second::Out, false) => format!(
                "{what} was mounted at {at} when backed up: its files there are left out of the restore"
            ),
            (Second::Below(below), true) => format!(
                "{what} was mounted at {first} and at {at} when backed up: restored at {first}, and its files at {at} go into the filesystem below it as well, since {below} is mounted below it"
            ),
            (Second::Below(below), false) => format!(
                "{what} was mounted at {at} when backed up: its files there go into the filesystem below it, since {below} is mounted below it"
            ),
            (Second::Hidden(over), _) => {
                let then = if is_back {
                    format!(" and is mounted at {first} for the restore")
                } else {
                    String::new()
                };
                format!(
                    "WARNING: what the backup has under {at} is left out of the restore: it is what was seen there, with {over}, and not the files of {what}, which was hidden there{then}; restore it by hand afterwards"
                )
            }
        }
    }
}

/// Why `Builder::unlisted_left` leaves a backup source alone.
enum Left {
    /// Said elsewhere (layout.rs), or nothing to say.
    Quiet,
    /// Said in this note.
    Said(String),
}

/// A line of fstab that isn't mounted for the restore, as nothing was mounted
/// at its place when the source was dumped (`Builder::unmounted_kind`).
#[derive(Debug)]
pub(crate) struct UnmountedLine {
    at: String,
    src: String,
    /// Its device here.
    dev: Option<String>,
    /// The subvolume, of a btrfs.
    subvol: Option<String>,
    noauto: bool,
    /// Its note as the mount stage first had it.
    note: String,
}

/// The filesystem of such a line, which the restored system mounts by itself, and
/// has others mounted below that: the directories for them are to be on it, as a
/// plain `mount -a` makes none.
#[derive(Debug)]
pub(crate) struct BareDisk {
    pub at: String,
    /// The device here.
    dev: String,
    subvol: Option<String>,
    /// The external log here, of an XFS.
    log: Option<String>,
    /// What the partition stage's record of each of its disks starts with, by
    /// target (`target::record_head`): another disk that has the target's name now
    /// isn't load's to change.
    records: Vec<(String, String)>,
    /// Those directories, from AT on.
    dirs: Vec<String>,
    /// Nothing of it is in the backup.
    pub is_empty: bool,
}

impl BareDisk {
    fn options(&self) -> Option<String> {
        let subvol = self.subvol.iter().map(|sv| format!("subvol=/{sv}"));
        let log = self.log.iter().map(|l| format!("logdev={l}"));
        let all: Vec<String> = subvol.chain(log).collect();
        (!all.is_empty()).then(|| all.join(","))
    }

    /// What `mount` gets for it, as a shell has that, before the place.
    pub(crate) fn source(&self) -> String {
        let options = self.options();
        let options = options.map(|o| format!("-o {} ", shell_quote(&o)));
        format!("{}{}", options.unwrap_or_default(), shell_quote(&self.dev))
    }

    /// Whether load made it anew in this session, as a shell's condition: only
    /// then is it load's to change.
    pub(crate) fn is_made(&self) -> String {
        let is_its = |(name, head): &(String, String)| {
            let record = shell_quote(&target::table_record(name));
            format!(
                "[ \"$(head -n {} {record})\" = {} ]",
                target::RECORD_HEAD,
                shell_quote(head)
            )
        };
        let all: Vec<String> = self.records.iter().map(is_its).collect();
        match &all[..] {
            [] => "false".into(),
            all => all.join(" && "),
        }
    }

    /// The step that makes the directories.
    pub(crate) fn make_dirs(&self) -> Cmd {
        let options = self.options().unwrap_or_else(|| "defaults".into());
        let count = self.records.len().to_string();
        let mut args = vec![RUN_DIR, &self.dev, &options, &self.at, &count];
        args.extend(self.records.iter().flat_map(|(t, head)| [&t[..], head]));
        args.extend(self.dirs.iter().map(String::as_str));
        Cmd::script(MAKE_DIRS, &args)
            .why(format!(
                "fstab's {}, which isn't mounted for the restore: the mount points on it, of what the restored system mounts below it",
                self.at
            ))
            .warns()
    }
}

/// The script of `BareDisk::make_dirs`: $1 RUN_DIR, $2 the device, $3 its options,
/// $4 its place, $5 how many disks it is on, and for each the target and what its
/// record is to start with; then the directories.  Without them the restore goes on:
/// the restored system lacks what it would mount there, and no more.
const MAKE_DIRS: &str = r#"run=$1 dev=$2 opts=$3 at=$4 n=$5; shift 5
m=$run/bare made=$n
while [ "$n" -gt 0 ]; do
  [ "$(head -n 3 "$run/partitioned/$1" 2>/dev/null)" = "$2" ] || made=0
  shift 2; n=$((n - 1))
done
all=; for d; do all="$all${all:+, }$at$d"; done
if [ "$made" = 0 ]; then
  echo "bko-holt: warning: fstab's $at ($dev) is left as it is, since load didn't make it anew in this session: if it lacks the directories for $all, the restored system can't mount what belongs there" >&2
  exit 0
fi
s=0
if mkdir -p "$m" && mount -o "$opts" "$dev" "$m"; then
  for d; do mkdir -p "$m$d" || s=1; done
  umount "$m" || { s=1; umount -l "$m"; }
else s=1; fi
[ "$s" = 0 ] ||
  echo "bko-holt: warning: couldn't make the directories for $all on fstab's $at ($dev): the restored system can't mount what belongs there until they are made" >&2
exit 0"#;

/// What its note says of a filesystem that the backup has no files of.
const NONE: &str =
    ": the backup has none of its files, so it is made empty and not mounted for the restore";

impl UnmountedLine {
    /// Its note, with what becomes of its FILES, and of what the backup has at
    /// its place (GOES).
    fn text(&self, files: &str, goes: &str) -> String {
        let Self { at, src, .. } = self;
        let is = if self.noauto { "is noauto and " } else { "" };
        let subvol = self.subvol.iter().filter(|sv| !sv.is_empty());
        let subvol: String = subvol.map(|sv| format!(", btrfs subvolume {sv}")).collect();
        format!(
            "fstab's {at} ({src}{subvol}) {is}wasn't mounted when the source was dumped{files}; {goes}"
        )
    }

    /// What it says of what the backup has at its place, of what is below that.
    fn goes_back(&self) -> String {
        let at = &self.at;
        format!("what the backup has under {at} is the filesystem below's own, and goes back there")
    }
}

/// What such a note says of a filesystem whose files come back at VIA, where the
/// source had it mounted BY_HAND or by another line.
fn back_through(via: &str, by_hand: bool) -> String {
    let had = if by_hand {
        "the source had it mounted with no fstab line and "
    } else {
        ""
    };
    format!(
        ", so it isn't mounted for the restore: its files come back through {via}, where {had}the backup has them"
    )
}

/// Whether E, a line of fstab, has the OPTION.
pub(super) fn has_option(e: &Value, option: &str) -> bool {
    let all = e.get_str("options").unwrap_or_default();
    all.split(',').any(|o| o == option)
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
    /// Fstab entry E at FILE, on SRC (a source name): whether nothing was
    /// mounted there when the source was dumped, though fstab has it (no
    /// x-systemd.automount, which the system mounts at the first access).
    /// `Some(false)`: so it isn't mounted for the restore either, as what the
    /// backup has there is the filesystem below's.  `Some(true)`: a `noauto`
    /// line at /boot or below, or an ESP's, mounted for the restore all the
    /// same, with a note.  None for any other line, one that isn't `noauto`
    /// included where the restore needs what it mounts (`needs_line`).  Says
    /// nothing (`line_unmounted` does): `btrfs_plans` asks it too.
    pub(crate) fn unmounted_kind(&self, e: &Value, file: &str, src: &str) -> Option<bool> {
        if has_option(e, "x-systemd.automount") {
            return None;
        }
        let sources = self
            .layout
            .v
            .at(&["storage", "backup_sources"])
            .and_then(Value::as_array)?;
        let at = trim(file);
        let here = |v: &Value, k: &str| s(v, k).is_some_and(|p| trim(&p) == at);
        if sources.iter().any(|b| here(b, "path"))
            || self
                .layout
                .arr(&["storage", "mounts"])
                .iter()
                .any(|m| here(m, "target"))
        {
            return None;
        }
        let esp = self
            .layout
            .arr(&["boot", "esps"])
            .iter()
            .any(|x| s(x, "device").as_deref() == Some(src));
        let boot = esp || under_dir(&at, "/boot") || at == "/efi";
        if !has_option(e, "noauto") && (boot || self.needs_line(e, &at, src)) {
            return None;
        }
        Some(boot)
    }

    /// Whether E, a line of fstab for SRC at AT, where nothing was mounted, is
    /// mounted for the restore all the same: on a system whose tree isn't
    /// fstab's; where the dump doesn't say that the backup has `/`; an ESP; where
    /// one that comes back at another place was hidden (load/elsewhere.rs), but by
    /// nothing that the backup has there; and where the boot stage needs what is
    /// there, unless that was read at another place, as then it comes back from
    /// that.
    fn needs_line(&self, e: &Value, at: &str, src: &str) -> bool {
        let v = &self.layout.v;
        let mut sources = v.arr_at(&["storage", "backup_sources"]).iter();
        let is_root = |b: &Value| b.get_str("path") == Some("/") && b.get_str("from").is_some();
        let device = super::layout::find_device(v, src);
        let entries = self.dumped.arr(&["storage", "mounts"]);
        let of = |e: &Value, k: &str| trim(e.get_str(k).unwrap_or_default());
        let is_above = |c: &covered::Cover| {
            let is_it = |e: &Value| of(e, "target") == c.target && of(e, "source") == c.source;
            c.target != at && entries.iter().any(is_it)
        };
        let mut hidden = self.moved.iter();
        let is_unread = hidden
            .any(|m| of(&entries[m.mount], "target") == at && !m.by.as_ref().is_some_and(is_above));
        self.fam.is_some()
            || is_unread
            || !follows_mounts(v)
            || at == "/"
            || !sources.any(is_root)
            || device.is_some_and(super::unbacked::is_esp)
            || super::elsewhere::for_the_boot(v, at) && !self.is_read(e, src)
    }

    /// Whether the backup was read from the filesystem on SRC, of a btrfs from
    /// the subvolume that E, a line of fstab, mounts of it.
    fn is_read(&self, e: &Value, src: &str) -> bool {
        let v = &self.layout.v;
        let entries = v.arr_at(&["storage", "mounts"]);
        let on = self.fs_on(src);
        let sources = v.arr_at(&["storage", "backup_sources"]).iter();
        let whole = sources.filter_map(|b| {
            let seen = self.hidden.seen_at(entries, b.get_str("from")?)?;
            let is_it = self.fs_of(seen) == on && covered::directory(seen).is_empty();
            is_it.then(|| shared::Mount {
                target: trim(b.get_str("path").unwrap_or_default()),
                subvol: covered::subvol(seen).unwrap_or_default(),
            })
        });
        let whole: Vec<shared::Mount> = whole.collect();
        let subvol = self.line_subvol(e, src).unwrap_or_default();
        whole.iter().any(|m| m.subvol == subvol)
            || shared::backup_path(&whole, &shared::backup_mount_points(v), &subvol).is_some()
    }

    /// The subvolume that E, a line of fstab for SRC, mounts, if that is a btrfs
    /// ("": the top level).
    fn line_subvol(&self, e: &Value, src: &str) -> Option<String> {
        let is_btrfs = self.layout.content(src)?.get_str("type") == Some("btrfs");
        let options = crate::mounts::unescape(e.get_str("options").unwrap_or_default());
        is_btrfs.then(|| covered::subvol_by(&self.layout.v, src, &options))
    }

    /// The place that E, a line of fstab at FILE, names in another way, where the
    /// source had it mounted: with a slash too many, or by a link (`leads_to`).
    fn other_name(&self, e: &Value, file: &str) -> Option<String> {
        let at = match e.get_str("leads_to") {
            Some(to) => trim(to),
            None => crate::sys::lexical_normal(file),
        };
        let v = &self.layout.v;
        let mut mounts = v.arr_at(&["storage", "mounts"]).iter();
        let is_it = |m: &Value| s(m, "target").is_some_and(|t| trim(&t) == at);
        let is_there = at != trim(file) && mounts.any(|m| is_it(m) && covered::names(v, e, m));
        is_there.then_some(at)
    }

    /// The line of fstab that names U's place in another way.
    fn line_by_other_name(&self, u: &Unlisted) -> Option<String> {
        let mut lines = self.layout.arr(&["storage", "fstab"]).iter();
        lines.find_map(|e| {
            let file = s(e, "file").filter(|f| f.starts_with('/'))?;
            let is_its = s(e, "resolves_to").as_ref() == Some(&u.device)
                && self.other_name(e, &file).as_ref() == Some(&u.path);
            is_its.then(|| trim(&file))
        })
    }

    /// `unmounted_kind`, said in a note; true when the line isn't mounted for
    /// the restore.
    pub(crate) fn line_unmounted(&mut self, e: &Value, file: &str, src: &str) -> bool {
        let Some(anyway) = self.unmounted_kind(e, file, src) else {
            return false;
        };
        let at = trim(file);
        if let Some(place) = self.other_name(e, file) {
            self.notes.push(format!(
                "fstab's {at} ({src}) is another name of {place}, where it was mounted when the source was dumped"
            ));
            return !anyway;
        }
        if anyway {
            // Mounted at both (`unlisted_unheld` says so and leaves this
            // line's directory out): not made empty.
            self.notes.push(match self.by_hand(src) {
                Some(via) => format!(
                    "fstab's {at} ({src}) is noauto and wasn't mounted when the source was dumped; mounted for the restore all the same, since the boot stage writes there: its files come back through {via}, where the source had it mounted with no fstab line and the backup has them"
                ),
                None => format!(
                    "fstab's {at} ({src}) is noauto and wasn't mounted when the source was dumped: the backup has none of its files, and it is made empty; mounted for the restore all the same, since the boot stage writes there"
                ),
            });
            return false;
        }
        let mut line = UnmountedLine {
            at,
            src: src.to_string(),
            dev: self.names.dev(src),
            subvol: self.line_subvol(e, src),
            noauto: has_option(e, "noauto"),
            note: String::new(),
        };
        // (`line_notes` corrects it, once the mount stage is known.)
        let files = self.by_hand(src).map(|via| back_through(&via, true));
        line.note = line.text(files.as_deref().unwrap_or(NONE), &line.goes_back());
        self.notes.push(line.note.clone());
        self.unmounted.push(line);
        true
    }

    /// Where the source had the filesystem on SRC mounted by no fstab line, at a
    /// place where the mount stage mounts it (`unlisted_mounts`): its files come
    /// back there.
    fn by_hand(&self, src: &str) -> Option<String> {
        let mut all = self.unlisted_sources().into_iter();
        let one = all.find(|u| {
            u.device == src
                && u.fstype != "btrfs"
                && u.whole()
                && safe_target_subpath(&u.path)
                && self.unlisted_made(u).is_some()
                && self.unlisted_hidden(u).is_none()
        });
        one.map(|u| u.path)
    }

    /// Corrects `line_unmounted`'s notes, now that MS, the mount stage's mounts,
    /// say what comes back where: where the files of that filesystem do, which
    /// may have been read at another place; and, of a line that the restored
    /// system mounts by itself, what is then below it.
    pub(crate) fn line_notes(&mut self, ms: &[(String, Cmd)]) {
        // (Other systems' mounts tell nothing of that.)
        if self.fam.is_some() || self.unmounted.is_empty() {
            return;
        }
        let landing = self.landing(ms, &self.tree_globs(ms));
        for line in &self.unmounted {
            let now = self.line_note(line, &landing);
            if let Some(n) = self.notes.iter_mut().find(|n| **n == line.note) {
                *n = now;
            }
        }
    }

    /// `bare_disks`, by MS, the mount stage's mounts.  (One whose files come back
    /// at another place has its directories by them.)
    pub(crate) fn disks_with_mount_points(&self, ms: &[(String, Cmd)]) -> Vec<BareDisk> {
        let lines: Vec<&UnmountedLine> = self.unmounted.iter().filter(|l| !l.noauto).collect();
        if self.fam.is_some() || lines.is_empty() {
            return Vec::new();
        }
        let landing = self.landing(ms, &self.tree_globs(ms));
        let places = ms.iter().map(|(p, _)| trim(p));
        let places: BTreeSet<String> = places.chain(lines.iter().map(|l| l.at.clone())).collect();
        let is_above = |a: &str, p: &str| a != p && under_dir(p, a);
        let bare = |line: &&UnmountedLine| {
            let dir = self.dir_on(&line.src, line.subvol.as_deref());
            if self.left_empty(&line.src).is_some() || landing.home(&dir).is_some() {
                return None;
            }
            let is_on_it = |p: &&String| {
                let mut between = places.iter().filter(|q| is_above(&line.at, q));
                is_above(&line.at, p) && !between.any(|q| is_above(q, p))
            };
            let dirs = places.iter().filter(is_on_it);
            let dirs: Vec<String> = dirs.map(|p| p[line.at.len()..].to_string()).collect();
            (!dirs.is_empty()).then_some(BareDisk {
                at: line.at.clone(),
                dev: line.dev.clone()?,
                subvol: line.subvol.clone(),
                log: self.xfs_log(&line.src),
                records: self.records_of(&line.src),
                dirs,
                is_empty: !landing.has_part_of(&dir),
            })
        };
        lines.iter().filter_map(bare).collect()
    }

    /// `BareDisk::records` of the filesystem on SRC.  None if a disk of it is no
    /// target.
    fn records_of(&self, src: &str) -> Vec<(String, String)> {
        let record = |d: &String| {
            let target = self.names.mapping.target_of(d)?;
            let path = target::table_record(target);
            let mut records = self.names.mapping.records.iter();
            let (_, its) = records.find(|(p, _)| *p == path)?;
            Some((target.to_string(), target::record_head(its)))
        };
        let all: Option<Vec<_>> = self.disks_under(src).iter().map(record).collect();
        all.unwrap_or_default()
    }

    /// The note of LINE, by LANDING.
    fn line_note(&self, line: &UnmountedLine, landing: &Landing<'_>) -> String {
        let UnmountedLine { at, src, .. } = line;
        let dir = self.dir_on(src, line.subvol.as_deref());
        let files = match landing.home(&dir) {
            Some(p) => back_through(&p, self.by_hand(src).as_ref() == Some(&p)),
            // (Other notes say what becomes of them.)
            None if landing.has_part_of(&dir) => ", so it isn't mounted for the restore".into(),
            None if self.left_empty(src).is_some() => {
                ": the backup has none of its files, and it isn't mounted for the restore, which leaves it as it is".into()
            }
            None => NONE.into(),
        };
        let on = match landing.goes(at) {
            Goes::On(q, Some(_)) if landing.is_home(at) => q,
            _ => {
                let goes = self.goes_where(landing, at);
                return line.text(&files, &format!("what the backup has under {at} {goes}"));
            }
        };
        if line.noauto {
            return line.text(&files, &line.goes_back());
        }
        let below = landing.made_at(on);
        let name = self.name_of(below);
        let mut lines = self.layout.arr(&["storage", "fstab"]).iter();
        let is_mounted = on == "/"
            || lines.any(|l| {
                l.get_str("file").map(trim).as_deref() == Some(on)
                    && !has_option(l, "noauto")
                    && covered::names(&self.layout.v, l, below)
            });
        let then = if is_mounted {
            format!("those files are then below it, on {name}")
        } else {
            format!("those files are on {name}, which it doesn't mount at {on} by itself")
        };
        let goes = format!(
            "{}; the restored system mounts {src} there, as fstab says, and {then}",
            line.goes_back()
        );
        line.text(&files, &goes)
    }

    /// Whether this layout's tree is fstab's (`fstab_tree`).
    fn fstab_tree(&self) -> bool {
        self.fam.is_none() && fstab_tree(&self.layout.v)
    }

    /// Why the mount stage leaves U alone, though it would otherwise be
    /// one of `unlisted_sources` (the module doc, audit cmds2-1):
    /// None when it isn't left alone for these reasons.
    fn unlisted_left(&self, u: &Unlisted) -> Option<Left> {
        let (path, dev, ty) = (&u.path, &u.device, &u.fstype);
        // --pools' left-out disks: not restored, and said so (layout.rs).
        if self
            .layout
            .arr(&["storage", "zfs", "left_out_paths"])
            .iter()
            .filter_map(Value::as_str)
            .any(|p| trim(p) == *path)
        {
            return Some(Left::Quiet);
        }
        let below = "its files are restored into the filesystem below, under that directory, where the restored system's own mount of it would hide them";
        // A filesystem --reformat makes again (`reformat::apply` marked its
        // device): the source's mounts of it, a btrfs's other subvolumes
        // above all, have no root of their own on the new type, and its
        // fstab lines for them are gone because of that, not because the
        // source had them with none (Fedora's /home on the root's btrfs:
        // VM re-check of batch 6).  Below the mount kept, the backup's
        // files go back into its directories, as --reformat's notes say.
        if let Some(to) = super::layout::find_device(&self.layout.v, dev)
            .filter(|d| d.at(&["content", "reformatted_from"]).is_some())
            .and_then(|d| d.at(&["content", "type"]).and_then(Value::as_str))
        {
            let kept = self
                .layout
                .arr(&["storage", "fstab"])
                .iter()
                .filter(|e| {
                    s(e, "resolves_to").as_deref() == Some(dev.as_str())
                        && s(e, "type").as_deref() != Some("swap")
                })
                .filter_map(|e| s(e, "file"))
                .map(|f| trim(&f))
                .any(|m| m == "/" || *path == m || path.starts_with(&format!("{m}/")));
            if kept {
                return Some(Left::Quiet);
            }
            let its_files = if self.is_left_out_below(path) {
                "left out of the restore"
            } else {
                "restored into the filesystem below, under that directory"
            };
            return Some(Left::Said(format!(
                "the source had {dev} ({ty}) mounted at {} with no fstab line, and --reformat makes {dev} {to}, where that mount has no root of its own, so it isn't mounted for the restore: its files are {its_files}, and the restored system's own mount of it (a .mount unit, say) needs changing for {to}",
                u.from
            )));
        }
        if super::ostree::of(&self.layout.v).is_some() {
            return Some(Left::Said(format!(
                "the source had {dev} ({ty}) mounted at {}, which no fstab line names; on an ostree system load mounts fstab's lines only, so it isn't mounted for the restore: {below}",
                u.from
            )));
        }
        None
    }

    /// The backup sources the running system had mounted at a path no
    /// fstab line names, on a device the dump has, but `/`, ZFS datasets
    /// and raw images, and those `unlisted_left` leaves alone: by path,
    /// parents first.
    pub(crate) fn unlisted_sources(&self) -> Vec<Unlisted> {
        let mut all = self.unlisted_candidates();
        all.retain(|u| self.unlisted_left(u).is_none());
        all
    }

    /// `unlisted_sources`, those `unlisted_left` leaves alone included.
    fn unlisted_candidates(&self) -> Vec<Unlisted> {
        if !self.fstab_tree() {
            return Vec::new();
        }
        let fstab_files: Vec<String> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| !skips(e))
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
                || self.stays_at(&path)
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
            .filter(|p| !self.stays_at(p))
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
                    .filter(|e| !skips(e))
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
            let is_read =
                |m: &&shared::Mount| held.contains(&m.target) && !self.isnt_read_by(m, &u);
            if shown.iter().any(|(at, _)| *at == u.path) {
                out.push((u.path.clone(), BtrfsWay::Through));
            } else if let Some(m) = ms.iter().filter(is_read).find(|m| m.subvol == sv) {
                out.push((u.path.clone(), BtrfsWay::Twice(m.target.clone())));
            } else if let Some((at, _)) = shown_at(ms, &sv, &[cover, self.not_read_at(&u)].concat())
                .into_iter()
                .find(|(_, via)| ms.iter().filter(is_read).any(|m| m.target == *via))
            {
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
        // What `unlisted_left` leaves alone, said (mounted already, as the
        // opened source's gpt-auto ESP by load/espdir.rs: nothing to say).
        for u in self.unlisted_candidates() {
            if have.contains(&u.path) {
                continue;
            }
            if let Some(Left::Said(n)) = self.unlisted_left(&u) {
                self.notes.push(n);
                self.tell_below(&u);
            }
        }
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
            if !safe_target_subpath(&u.path) {
                self.unlisted_empty(u, &what, "its path isn't a safe one under the target");
                continue;
            }
            if !u.whole() {
                let why = format!(
                    "only its directory {} was mounted there (a bind mount, its filesystem not mounted whole), and load mounts whole filesystems",
                    u.root
                );
                self.unlisted_empty(u, &what, &why);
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
                        let why = "the dump doesn't say which btrfs subvolume it was";
                        self.unlisted_empty(u, &what, why);
                        continue;
                    }
                    (None, Some(sv)) => {
                        let why = format!(
                            "its subvolume {} isn't one the dump lists for the filesystem",
                            if sv.is_empty() { "(the top level)" } else { sv }
                        );
                        self.unlisted_empty(u, &what, &why);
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
                // (load/elsewhere.rs says it of one that was hidden there.)
                if !self.stays_at(other) {
                    let last = ms.iter().rfind(|(p, _)| trim(p) == *other);
                    let onto = if last.is_none_or(|(_, c)| c.argv.contains(&dev)) {
                        &what
                    } else {
                        "what another fstab line mounts over it"
                    };
                    self.unlisted_unheld(u, &what, other, same, onto);
                }
                if same {
                    Self::unlisted_same_options(ms, other, &ty, &opts);
                }
            }
            let ro = if u.read_only() {
                ", read-write here (the source had it read-only)"
            } else {
                ""
            };
            let why = self
                .unlisted_hidden(u)
                .unwrap_or_else(|| "so that its files go back on it".into());
            let line = self.line_by_other_name(u);
            // (load/elsewhere.rs says it of one with a line for the place where
            // it was hidden.)
            if !self.is_moved(&u.device, u.subvol.as_deref()) {
                let (by, then) = match &line {
                    Some(line) => (format!(", by fstab's line for {line}"), ""),
                    None => (
                        ", though fstab has no line for it".into(),
                        "; the restored fstab doesn't list it, as the source's didn't",
                    ),
                };
                self.notes.push(format!(
                    "{what} was mounted at {} when backed up{by}: mounted there for the restore{ro}, {why}{then}",
                    u.path
                ));
            }
            let dir = format!("{t}{}", u.path);
            let c = Cmd::new(&["mount", "-t", &ty, "-o", &opts, &dev, &dir]);
            ms.push((
                u.path.clone(),
                c.why(format!(
                    "{}: mounted at {} when backed up, by {}",
                    u.device,
                    u.from,
                    line.map_or("no fstab line".into(), |l| format!("fstab's line for {l}"))
                )),
            ));
            mounted.push((u.identity(), u.path.clone(), true));
        }
    }

    /// The note of U, WHAT the filesystem it is, which is made again and, for
    /// WHY, isn't mounted.
    fn unlisted_empty(&mut self, u: &Unlisted, what: &str, why: &str) {
        self.notes.push(format!(
            "{what}, mounted at {} when backed up, is made again empty: {why}; {}",
            u.from,
            self.goes_below(u)
        ));
        self.tell_below(u);
    }

    /// What becomes of U's files where it isn't mounted.
    fn goes_below(&self, u: &Unlisted) -> String {
        let goes = if self.is_left_out_below(&u.path) {
            "is left out of the restore"
        } else {
            "goes into the filesystem below it"
        };
        format!("what the backup has under {} {goes}", u.path)
    }

    /// Keeps that a note says that of U's files.
    fn tell_below(&mut self, u: &Unlisted) {
        let there = if self.is_left_out_below(&u.path) {
            There::Out
        } else {
            There::Below
        };
        self.last.told.push(Told {
            at: u.path.clone(),
            there,
            of: Some(self.fs_on(&u.device)),
            onto: None,
        });
    }

    /// What goes onto U where another mount hid it when the dump was made
    /// (load/covered.rs): not its own files, which the backup doesn't have,
    /// or has at another place.
    fn unlisted_hidden(&self, u: &Unlisted) -> Option<String> {
        let c = self.hidden_by(&u.from, &u.device, u.subvol.as_deref())?;
        Some(format!(
            "so what the backup has under {} goes onto it: the files that were seen there, with {} mounted over {}{}",
            u.path,
            c.name(&self.layout.v),
            c.over(&u.from),
            match c.seen {
                Seen::Nothing => ", and not its own, which aren't in the backup",
                Seen::All | Seen::Moot => "",
                _ => ", and not the rest of its own, which aren't in the backup",
            }
        ))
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
    /// where it wasn't mounted when backed up (noauto, and mounted for the
    /// restore all the same: /boot, an ESP, below /boot, or a dump without
    /// backup sources; `line_unmounted`; a btrfs's, `BtrfsWay::Unheld`):
    /// the backup has its files at U's path, and at OTHER the directory of
    /// the filesystem below, or what was mounted there instead, which isn't
    /// its root.  Mounted at both; OTHER's directory left out of the restore,
    /// so that its metadata isn't put on the filesystem's root, but no files
    /// in it: they go ONTO what is mounted there.  SAME: OTHER's mount takes U's
    /// options (`unlisted_same_options`).
    ///
    /// Or it was mounted at OTHER as well, but the backup has none of its files
    /// from there: what was mounted over it hid it, an overlay of its own
    /// directories, say, which the dump doesn't list.  Or only a directory of it
    /// was mounted there.
    fn unlisted_unheld(&mut self, u: &Unlisted, what: &str, other: &str, same: bool, onto: &str) {
        let opts = if same {
            format!(" (with the options of its mount at {})", u.path)
        } else {
            String::new()
        };
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let seen = self.hidden.seen_at(mounts, other);
        let is_it =
            |e: &Value| e.get_str("device") == Some(&u.device) && covered::subvol(e) == u.subvol;
        let is_there = |e: &Value| {
            is_it(e)
                && covered::directory(e).is_empty()
                && s(e, "target").is_some_and(|t| trim(&t) == other)
        };
        let was_hidden = self.dumped.arr(&["storage", "mounts"]).iter().any(is_there);
        let was = if was_hidden {
            "where another mount hid it when backed up"
        } else if seen.is_some_and(is_it) {
            "though only a directory of it was mounted there when backed up"
        } else {
            "though it wasn't mounted there when backed up"
        };
        let below = match seen {
            Some(e) if !is_it(e) => format!("{} was mounted there", self.named(e)),
            _ if was_hidden => "what was mounted over it".into(),
            Some(_) => "that directory".into(),
            None => "the directory of the filesystem below".into(),
        };
        let files = if seen.is_none() && self.is_left_out_below(other) {
            String::new()
        } else {
            format!(", but files in it, if the backup has any, go onto {onto}")
        };
        self.notes.push(format!(
            "{what} is mounted at {other} by an fstab line, {was}, and was mounted at {} by none: mounted at both for the restore{opts}, its files restored at {}; the backup's {other} itself ({below}) is left out, so that it doesn't stand for the filesystem's root{files}",
            u.path, u.path
        ));
        self.unlisted_globs
            .push(format!("!{}", glob_literal(other)));
    }

    /// The filesystems the plan mounts already at HAVE: (`Unlisted::identity`'s,
    /// path, whether the backup holds its files there).  By the backup
    /// sources at those paths (held), and by fstab's lines there that no
    /// backup source shows mounted (noauto, not mounted when backed up; or
    /// hidden there, load/elsewhere.rs: not held), from the device they name;
    /// btrfs's are `btrfs_plans`'s.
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
                let its = (dev, sv);
                let is_held =
                    have.contains(&path) && !self.stays_at(&path) && !self.has_another(&its, &path);
                is_held.then_some((its, path, true))
            })
            .collect();
        for e in self.layout.arr(&["storage", "fstab"]) {
            let (Some(file), Some(dev)) = (s(e, "file"), s(e, "resolves_to")) else {
                continue;
            };
            let file = trim(&file);
            if skips(e)
                || !have.contains(&file)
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
        let below = self.goes_below(u);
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
    /// mounted below it (restored through it, so it can't be).  Where
    /// another mount hid it at FIRST, that gets what was seen there instead,
    /// and load/covered.rs says so; where at its own path, what is left out
    /// isn't its files.
    fn unlisted_twice(
        &mut self,
        u: &Unlisted,
        what: &str,
        first: &str,
        all: &[Unlisted],
        have: &[String],
    ) {
        let hid = |at: &str| self.hidden_by(at, &u.device, u.subvol.as_deref());
        let below = all
            .iter()
            .map(|o| &o.path)
            .chain(have.iter())
            .find(|p| **p != u.path && under_dir(p, &u.path));
        let why = match (below, hid(first), hid(&u.from)) {
            (_, Some(_), None) | (Some(_), _, Some(_)) => None,
            (Some(below), None, None) => Some(Second::Below(below.clone())),
            (None, _, Some(c)) => {
                let over = format!(
                    "{} mounted over {}",
                    c.name(&self.layout.v),
                    c.over(&u.from)
                );
                Some(Second::Hidden(over))
            }
            (None, None, None) => Some(Second::Out),
        };
        // (Of its own files, which are at FIRST as well, that says nothing.)
        let told = Told {
            at: u.path.clone(),
            there: if below.is_some() {
                There::Below
            } else {
                There::Out
            },
            of: hid(&u.from).map(|c| self.fs_over(c)),
            onto: None,
        };
        let left_out = below
            .is_none()
            .then(|| format!("!{}/**", glob_literal(&u.path)));
        if let Some(why) = why {
            let twice = Twice {
                what: what.to_string(),
                dir: self.dir_on(&u.device, u.subvol.as_deref()),
                at: u.path.clone(),
                first: first.to_string(),
                why,
            };
            self.last.told.push(told);
            self.notes.push(twice.text(true));
            self.last.twice.push(twice);
        }
        self.unlisted_globs.extend(left_out);
    }

    /// Corrects `unlisted_twice`'s notes of the filesystems whose files don't
    /// come back at their first mount, as the restore mounts another there, by
    /// LANDING, where the files of the backup go: what becomes of those at the
    /// second one.  None is left where a note says that already, or will, of
    /// ASTRAY.
    pub(super) fn twice_notes(&mut self, landing: &Landing<'_>, astray: &BTreeSet<Dir>) {
        for t in std::mem::take(&mut self.last.twice) {
            let is_hidden = matches!(t.why, Second::Hidden(_));
            let is_back = is_hidden || landing.is_home(&t.first) || landing.is_in_doubt(&t.first);
            if landing.shows(&t.first, &t.dir) && is_back {
                continue;
            }
            let (was, now) = (t.text(true), t.text(false));
            let is_said = !is_hidden && (astray.contains(&t.dir) || self.is_told_at(landing, &t));
            let Some(i) = self.notes.iter().position(|n| *n == was) else {
                continue;
            };
            if is_said {
                self.notes.remove(i);
            } else {
                self.notes[i] = now;
            }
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
                if let Some(l) = self.xfs_log(&u.device) {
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

    /// The external log the format stage makes the XFS on DEVICE with, here
    /// (`storage.xfs_external_logs`, as `mkfs_xfs` is given it).
    fn xfs_log(&self, device: &str) -> Option<String> {
        let uuid = self
            .layout
            .device(device)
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
