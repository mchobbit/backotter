//! btrfs snapshots restored so that they share their extents
//! (docs/design/btrfs-snapshots.md): which subvolumes are shared snapshots,
//! what each is made from, where the backup holds them, which paths the
//! main restore leaves out, and the IDs they get.  Pure: the commands are
//! commands.rs's.

use crate::covered::trim;
use std::collections::{BTreeMap, BTreeSet};

/// A subvolume, as the layout lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Sub {
    /// Its path from the top level, without `<FS_TREE>/`.
    pub path: String,
    pub id: Option<u64>,
    /// The generation it was last written in: a snapshot's creation, for
    /// one never written after (snapper's read-only ones).
    pub generation: Option<u64>,
    pub uuid: Option<String>,
    pub parent_uuid: Option<String>,
    pub readonly: bool,
}

/// A mount load makes of the filesystem: where, and which subvolume
/// (`""` for the top level).
#[derive(Debug, Clone, PartialEq)]
pub struct Mount {
    pub target: String,
    pub subvol: String,
}

/// A shared snapshot: made after the main restore as a snapshot of `base`,
/// then made exact from the backup's `backup`.
#[derive(Debug, Clone, PartialEq)]
pub struct Shared {
    pub path: String,
    /// The source's ID.
    pub id: Option<u64>,
    /// The ID it gets here.
    pub new_id: u64,
    /// Where the backup holds its contents.
    pub backup: String,
    /// The subvolume it is snapshotted from, restored before it.
    pub base: String,
    /// The one it would be made from if all were made in the source's order.
    pub source_base: String,
    pub readonly: bool,
    /// What its restore may clone from: the backup path of a mounted
    /// subvolume of its family and that subvolume's path.
    pub clone_from: Option<(String, String)>,
    /// The subvolumes nested in it, a snapper slot's (transactional-update's
    /// `/etc`, one per slot: docs/design/aeon.md): made right after it,
    /// parents first, and filled by its restore.
    pub children: Vec<Child>,
    /// It has a mount of its own (`Own`), at `backup`: a live one
    /// is mounted there once it is made.
    pub mounted: bool,
    /// No mount showed it: `backup` is in the btrfs's row (`InRow`), and no place in the
    /// restored tree.
    pub in_row: bool,
}

/// A mounted snapshot: a subvolume with a mount of its own that is a copy of
/// a live one (docs/design/btrfs-snapshots.md, "Mounted snapshots").
#[derive(Debug, Clone, PartialEq)]
pub struct Own {
    pub path: String,
    /// The source's ID.
    pub id: Option<u64>,
    /// Its mount point, where the backup holds its contents.
    pub at: String,
    /// The live subvolume it is made from, and may clone from: its mount
    /// point and its path.
    pub live: (String, String),
    pub readonly: bool,
    /// Maybe a working part of the system (`Facts::is_part`).
    pub is_part: bool,
}

/// What `mounted_snapshots` has to know of the system besides its subvolumes
/// and mounts.
pub struct Facts<'a> {
    /// Every subvolume the layout lists, those load doesn't make included:
    /// the links between snapshots run through them too.
    pub all: &'a [Sub],
    /// Whether the system needs what is mounted at a place to start (`/`,
    /// /usr): never a snapshot to make later, whatever its record says.
    pub is_needed: &'a dyn Fn(&str) -> bool,
    /// Why the backup may not hold a mounted subvolume's own files, all of
    /// them, at its mount point; None: it does.
    pub not_held: &'a dyn Fn(&Mount) -> Option<String>,
    /// Whether it is mounted as what may be a working part of the system, a
    /// read-only /srv/www: restored with the live subvolumes then, before
    /// any snapshot, so filled in place.
    pub is_part: &'a dyn Fn(&Own) -> bool,
    /// What goes by a mounted snapshot's ID, so that it has to keep it.
    pub needs_id: &'a dyn Fn(&Own) -> Option<String>,
    /// The IDs that a line of fstab goes by.
    pub line_ids: &'a BTreeSet<u64>,
    pub is_live: LiveRule<'a>,
    /// Those that no mount showed, and the backup has all the same.
    pub in_row: &'a InRow,
    /// Not all may fit: of those that the system starts without, the newest come first.
    pub is_short: bool,
}

/// Each subvolume that the backup has only in its btrfs's row (load/toprow.rs), by its
/// path; and if it can be made as a snapshot, where the backup has it, and the mounted
/// subvolume nearest to it, as in `Own::live`.
pub type InRow = BTreeMap<String, Option<(String, (String, String))>>;

/// Whether the snapshot with this path, read-only or not, is a part of the live
/// system (`is_live`).
pub type LiveRule<'a> = &'a dyn Fn(&str, bool) -> bool;

/// Whether the subvolume PATH, which isn't mounted, is the live system's: what it
/// may start, STARTED, or has something of that nested in it; or a writable copy
/// that no tool for snapshots made.  (Call one that only the backup's row has
/// READONLY, whatever it is: what no mount showed isn't in use.)
pub(crate) fn is_live(started: &BTreeSet<String>, path: &str, readonly: bool) -> bool {
    let is_old = readonly || is_snappers(path) || timeshift_name(path).is_some();
    !is_old || started.iter().any(|s| under(s, path))
}

/// A subvolume nested in a shared snapshot that is a snapper slot.  Its
/// slot's snapshot of the base has an empty directory where it is (btrfs
/// snapshots don't take nested subvolumes): that goes, and it is made in
/// its place, before the slot's restore fills both.
#[derive(Debug, Clone, PartialEq)]
pub struct Child {
    pub path: String,
    /// Its path below the slot (`etc`).
    pub rest: String,
    /// The source's ID.
    pub id: Option<u64>,
    /// The ID it gets here.
    pub new_id: u64,
    /// The base's own subvolume at `rest`, restored before it: it is made
    /// as a snapshot of that, sharing its extents, or else made empty.
    pub base: Option<String>,
    pub readonly: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Plan {
    /// Backup paths where a mounted subvolume shows up a second time.
    pub aliases: Vec<String>,
    /// The same aliases, each with where its subvolume is mounted
    /// (`alias_mounts`): the mount-point directories it shows bare.
    pub alias_mounts: Vec<(String, String)>,
    /// Every mount point the backup read, this filesystem's and any
    /// other's (`backup_mount_points`): where the backup holds what was
    /// mounted there.  One below an alias is let through again after the
    /// alias's exclusion (`globs`).
    pub mount_points: Vec<String>,
    /// In the order they are made: the live system's first, then the others.  Of
    /// each group, each family's in its contents' (`gen`), which is the source's ID
    /// order but after a rollback, the families interleaved by source ID, each after
    /// its base.  Where not all may fit, the others in the reverse of that order, but for
    /// those that something goes by the ID of (`newest_first`).
    pub shared: Vec<Shared>,
    /// The mounted snapshots that, made again as snapshots, would lose an ID
    /// something goes by: made by format and mounted by the mount stage, as
    /// any subvolume, and filled after the main restore before `shared`,
    /// cloning what the live subvolume has.  In ID order, or the reverse, as `shared`.
    pub filled: Vec<Own>,
    /// Where the backup has the files beside a snapshot (by its path) that go
    /// with it when it fails (`commands::beside`): not beside its mount point.
    pub beside: BTreeMap<String, Vec<String>>,
    /// Where the restored tree shows the top level's names, `/` at its end; None:
    /// nowhere.
    pub top_at: Option<String>,
    /// The subvolumes that a line of fstab without `nofail` or `noauto` names,
    /// mounted or not, with that line's place: without a subvolume there the
    /// system stops as it starts.
    pub needed: BTreeMap<String, String>,
    /// The subvolumes whose ID a line of fstab or a boot entry goes by, with what that
    /// is, and whether it is a line without `nofail` or `noauto`.
    pub by_id: BTreeMap<String, (String, bool)>,
    /// The subvolumes that only the backup's row has (`InRow`), and that aren't made as
    /// snapshots, in the dump's order.
    pub rest: Vec<String>,
    /// Where the backup has what no mount of this btrfs showed: those, and the top level's
    /// own files.  None: it has no such row.
    pub rest_at: Option<String>,
    /// What the temporary names of those not whole yet start with, if this has any
    /// (`snapshots::free_prefix`).
    pub unfinished: String,
    pub notes: Vec<String>,
}

impl Plan {
    /// PATH is made after the main restore: a shared snapshot, or a
    /// subvolume nested in one (`Shared::children`).
    pub fn is_shared(&self, path: &str) -> bool {
        self.shared
            .iter()
            .any(|s| s.path == path || s.children.iter().any(|c| c.path == path))
    }

    /// The ID a subvolume made after the main restore gets here, by the
    /// source's ID.
    pub fn new_id_of(&self, src: u64) -> Option<u64> {
        self.shared.iter().find_map(|s| {
            if s.id == Some(src) {
                Some(s.new_id)
            } else {
                s.children
                    .iter()
                    .find(|c| c.id == Some(src))
                    .map(|c| c.new_id)
            }
        })
    }

    /// The ID PATH gets here, when it is made after the main restore.
    pub fn new_id_of_path(&self, path: &str) -> Option<u64> {
        self.shared.iter().find_map(|s| {
            if s.path == path {
                Some(s.new_id)
            } else {
                s.children.iter().find(|c| c.path == path).map(|c| c.new_id)
            }
        })
    }

    pub fn get(&self, path: &str) -> Option<&Shared> {
        self.shared.iter().find(|s| s.path == path)
    }

    /// What X may be made from: its base, or if that isn't there, what that was to be
    /// made from, and so on down to one that the main restore filled.
    pub fn bases(&self, x: &Shared) -> Vec<String> {
        let mut out = vec![x.base.clone()];
        loop {
            let last = &out[out.len() - 1];
            let of_filled = || self.filled.iter().find(|f| f.path == *last);
            let next = self.get(last).map(|b| b.base.clone());
            match next.or_else(|| of_filled().map(|f| f.live.1.clone())) {
                Some(b) if !out.contains(&b) => out.push(b),
                _ => return out,
            }
        }
    }

    /// The main restore's exclusions, as `--glob-file` lines: everything
    /// below an alias (its directory stays: the subvolume's root, whose
    /// metadata a backup of `/` holds only there) and below a shared
    /// snapshot's directory (which stays, empty: the backup has it).  A
    /// glob excludes only what it matches, not what is below it: hence
    /// `/**`.  Each path is escaped (`glob_literal`), so that one holding a
    /// glob metacharacter is matched as itself.  A mount point below an
    /// alias is let through again right after it (`alias_globs`): the
    /// caller puts `**` first when `lets_through`.
    pub fn globs(&self) -> Vec<String> {
        let mut g: Vec<String> = self
            .aliases
            .iter()
            .flat_map(|a| alias_globs(a, &self.mount_points))
            .collect();
        // (It leaves out a row's with all there is at `toprow::DIR`.)
        for s in self.shared.iter().filter(|s| !s.in_row) {
            let at = glob_literal(&s.backup);
            // One mounted later: not its directory either, which would go on
            // the directory of the filesystem below.
            if s.mounted {
                g.push(format!("!{at}"));
            }
            g.push(format!("!{at}/**"));
        }
        g.extend(
            self.filled
                .iter()
                .map(|f| format!("!{}/**", glob_literal(&f.at))),
        );
        g
    }

    /// The mounted snapshot that is made after the main restore, at
    /// the mount point AT.
    pub fn made_later_at(&self, at: &str) -> Option<&Shared> {
        self.shared
            .iter()
            .find(|s| s.mounted && trim(&s.backup) == trim(at))
    }

    /// Whether `globs` lets a path through again (a glob without `!`).
    pub fn lets_through(&self) -> bool {
        self.aliases
            .iter()
            .any(|a| below_alias(a, &self.mount_points).next().is_some())
    }

    /// The mount-point directories an alias shows bare, as globs that let
    /// them through again after `globs`' `!ALIAS/**` (stick-stacks.md E4).
    /// Under its mounts a subvolume's mount points are covered, so the
    /// backup holds those directories' own metadata (mode, owner, times,
    /// extended attributes) only where the subvolume shows again: openSUSE's
    /// `/.snapshots/1/snapshot/home` for the root's `/home`.  The mount
    /// stage makes them (`mkdir -p`), so without these they keep the
    /// restore's time.  Restored through the alias, which is the same
    /// subvolume, they get the source's, and so do their contents (`/**`):
    /// what the subvolume itself holds there, under the mount on the
    /// running system, which the backup too holds only through the alias
    /// (nothing is mounted over them there).  MicroOS's transactional-update
    /// writes into a new slot's own `/var` and `/usr/local`, which `@/var`
    /// and `@/usr/local` then cover: the booted slot's come back only so
    /// (HoltTest2 microos, 2026-12-15).  What
    /// `globs` leaves out below one of them stays out: the caller puts
    /// `excluded_again` after these.  `mount_points` are every mount the
    /// mount stage makes, as paths of the restored system (`/` for the
    /// root): each one directly on an aliased subvolume's mount (no other
    /// mount between) is one.  A glob without `!` means every path must be
    /// let through by one: the caller puts `**` first.
    pub fn alias_mount_point_globs(&self, mount_points: &[String]) -> Vec<String> {
        bare_mount_points(self.alias_mounts.iter(), mount_points)
            .iter()
            .flat_map(|p| {
                let g = glob_literal(p);
                [g.clone(), format!("{g}/**")]
            })
            .collect()
    }

    /// The same directories, as plain paths, of the aliases that lie below
    /// their own subvolume's mount (openSUSE's `/.snapshots/1/snapshot`, the
    /// root again below `/`): a filesystem loop, which `find` doesn't go
    /// into, so a listing of the tree has to name them (`atimes_cmd_in`).
    /// Any other alias `find` walks like the rest of the tree.
    pub fn looped_mount_points(&self, mount_points: &[String]) -> Vec<String> {
        bare_mount_points(
            self.alias_mounts.iter().filter(|(a, at)| under_dir(a, at)),
            mount_points,
        )
        .into_iter()
        .collect()
    }
}

/// LET (`Plan::alias_mount_point_globs`) with `excluded_again`'s lines,
/// to go after EXCLUDED (`Plan::globs`), in path order: each glob after
/// those of the paths it is below, and at one path `DIR` and `DIR/**`
/// before `!DIR/**`.  The last glob a path matches decides, so the deepest
/// rule over a path wins: an alias's or shared snapshot's exclusion below
/// a let-through directory keeps its contents out, and a mount-point
/// directory below such an alias (another alias's own: `/home/alice` on
/// `@alice` below `/home` on `@/home`, both shown again under the top
/// level) still comes through (review of ec7baa39).  A path's escaped
/// form (`glob_literal`) starts with its parent's, so sorting the strings
/// puts a parent first.
pub fn let_through_in_order(excluded: &[String], let_through: Vec<String>) -> Vec<String> {
    let again = excluded_again(excluded, &let_through);
    let mut all: Vec<(String, bool, String)> = let_through
        .into_iter()
        .map(|g| (glob_path(&g).to_string(), false, g))
        .chain(
            again
                .into_iter()
                .map(|g| (glob_path(&g).to_string(), true, g)),
        )
        .collect();
    // Stable: `DIR` stays before `DIR/**`.
    all.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    all.into_iter().map(|(_, _, g)| g).collect()
}

/// The path a glob line names: without its `!` and its `/**`.
pub(crate) fn glob_path(g: &str) -> &str {
    let p = g.strip_prefix('!').unwrap_or(g);
    p.strip_suffix("/**").unwrap_or(p)
}

/// Of EXCLUDED (`Plan::globs`' `!PATH/**` lines), those at or below a
/// directory whose contents LET (`Plan::alias_mount_point_globs`) lets
/// through again (`DIR/**`), to go after LET's line for that directory,
/// so that they stay out (`let_through_in_order`).  An alias or shared
/// snapshot nested where a mount point is (a subvolume mounted there that
/// shows again in the aliased one, or one made after the restore) keeps
/// its own way back.  The paths are escaped alike (`glob_literal`), so
/// they compare as they are.
pub fn excluded_again(excluded: &[String], let_through: &[String]) -> Vec<String> {
    let dirs: Vec<&str> = let_through
        .iter()
        .filter(|g| !g.starts_with('!'))
        .filter_map(|g| g.strip_suffix("/**"))
        .collect();
    excluded
        .iter()
        .filter(|g| {
            g.strip_prefix('!')
                .map(|p| p.strip_suffix("/**").unwrap_or(p))
                .is_some_and(|p| {
                    dirs.iter()
                        .any(|d| p == *d || p.starts_with(&format!("{d}/")))
                })
        })
        .cloned()
        .collect()
}

/// The mount-point directories each of ALIASES (with its subvolume's mount)
/// shows bare: `Plan::alias_mount_point_globs`.
fn bare_mount_points<'a>(
    aliases: impl Iterator<Item = &'a (String, String)>,
    mount_points: &[String],
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (alias, at) in aliases {
        for p in mount_points {
            if p == at || !under_dir(p, at) {
                continue;
            }
            let between = mount_points
                .iter()
                .any(|n| n != at && n != p && under_dir(n, at) && under_dir(p, n));
            if between {
                continue;
            }
            let rest = if at == "/" {
                p.trim_start_matches('/')
            } else {
                // Cut where `under_dir` compares: fstab may say `/home//`.
                p[at.trim_end_matches('/').len()..].trim_start_matches('/')
            };
            if rest.is_empty() {
                continue; // `at` itself, with other slashes
            }
            out.insert(join(alias, rest));
        }
    }
    out
}

/// PATH as a `--glob-file` pattern that matches only itself.  rustic-bko
/// reads each line of the file with the ignore crate's `OverrideBuilder`
/// (`rustic_core`'s blob/tree/excludes.rs): gitignore syntax, compiled by
/// globset with backslash escapes on, where `\` before any character makes
/// it literal.  `*`, `?`, `[`, `]`, `{`, `}` (and `\` itself) are special
/// there; `,` is only within `{}`, `!` and `^` only within `[]`, and a
/// line's leading `!`/`#` and trailing spaces don't arise in the middle of
/// a `!PATH/**` line.  A newline can't be written: the file is read by
/// lines.
pub(crate) fn glob_literal(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if matches!(c, '\\' | '*' | '?' | '[' | ']' | '{' | '}') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The mount points among MOUNT_POINTS strictly below the alias ALIAS:
/// the backup holds there what was mounted there, another filesystem or
/// another subvolume, not the aliased subvolume's files (audit meta-1).
fn below_alias<'a>(alias: &'a str, mount_points: &'a [String]) -> impl Iterator<Item = &'a String> {
    mount_points
        .iter()
        .filter(move |p| p.as_str() != alias && under_dir(p, alias))
}

/// The main restore's globs for the alias ALIAS: `!ALIAS/**`, then each
/// mount point below it let through again, its node and all below it
/// (rustic-bko's later glob wins; it restores the parents a path needs).
/// A glob without `!` means every path must be let through by one: the
/// caller puts `**` first.
pub fn alias_globs(alias: &str, mount_points: &[String]) -> Vec<String> {
    let mut g = vec![format!("!{}/**", glob_literal(alias))];
    for p in below_alias(alias, mount_points) {
        let p = glob_literal(p);
        g.push(format!("{p}/**"));
        g.push(p);
    }
    g
}

/// Every mount point the backup of the layout V read, as paths of the
/// restored system: `storage.backup_sources`' paths, or without them (an
/// older dump's, a layout given by hand) fstab's, but for swap, `noauto`
/// and bind lines and those whose subvolume was gone.  The backup holds
/// what was mounted there, so no subvolume shows again at or below one
/// (`covered`).
pub(crate) fn backup_mount_points(v: &crate::json::Value) -> Vec<String> {
    use crate::json::Value;
    let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).map(str::to_string);
    let arr = |path: &[&str]| v.at(path).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out: BTreeSet<String> = arr(&["storage", "backup_sources"])
        .iter()
        .filter_map(|b| s(b, "path"))
        .filter(|p| p.starts_with('/'))
        .collect();
    if out.is_empty() {
        for e in arr(&["storage", "fstab"]) {
            let o = s(&e, "options").unwrap_or_default();
            if s(&e, "type").as_deref() == Some("swap")
                || o.split(',').any(|x| matches!(x, "noauto" | "bind" | "rbind"))
                || super::unlisted::gone_subvolume(v, &e).is_some()
            {
                continue;
            }
            if let Some(f) = s(&e, "file").filter(|f| f.starts_with('/')) {
                out.insert(f);
            }
        }
    }
    out.into_iter().collect()
}

/// `inner` is `outer` or below it (`""` is the top level, above all).
pub(crate) fn under(inner: &str, outer: &str) -> bool {
    outer.is_empty() || inner == outer || inner.starts_with(&format!("{outer}/"))
}

fn join(target: &str, rest: &str) -> String {
    if rest.is_empty() {
        target.to_string()
    } else if target == "/" {
        format!("/{rest}")
    } else {
        format!("{target}/{rest}")
    }
}

/// The subvolume of the filesystem whose files the tree shows at P: of SUBS, or a
/// mounted one.
pub fn shown_at(subs: &[Sub], mounts: &[Mount], others: &[String], p: &str) -> Option<String> {
    let of_mount = |m: &Mount| (m.target.clone(), Some(m.subvol.clone()));
    let has_mount = |s: &&Sub| mounts.iter().any(|m| m.subvol == s.path);
    let inner = subs.iter().filter(|s| !has_mount(s));
    let inner =
        inner.filter_map(|s| Some((backup_path(mounts, others, &s.path)?, Some(s.path.clone()))));
    let all = mounts.iter().map(of_mount).chain(inner);
    let all = all.chain(others.iter().map(|o| (o.clone(), None)));
    let is_there = |(at, _): &(String, Option<String>)| under_dir(trim(p), trim(at));
    let deepest = |(at, sub): &(String, Option<String>)| (trim(at).len(), sub.is_some());
    all.filter(is_there).max_by_key(deepest)?.1
}

/// `p` below the subvolume `outer`, as a path from it.
fn rest_of<'a>(p: &'a str, outer: &str) -> &'a str {
    if outer.is_empty() {
        p
    } else {
        p[outer.len()..].trim_start_matches('/')
    }
}

/// Whether a mount other than `at` covers `path`, a path below `at`: one of
/// this filesystem's (`mounts`) or another mount point the backup read
/// (`others`, `backup_mount_points`), whose files the backup holds there.
fn covered(mounts: &[Mount], others: &[String], at: &str, path: &str) -> bool {
    cover(mounts, others, at, path).is_some()
}

/// The mount point that covers `path` (`covered`): the deepest, the one
/// whose files the backup holds there.
fn cover<'a>(mounts: &'a [Mount], others: &'a [String], at: &str, path: &str) -> Option<&'a str> {
    mounts
        .iter()
        .map(|m| m.target.as_str())
        .chain(others.iter().map(String::as_str))
        .filter(|t| *t != at && under_dir(t, at) && (path == *t || under_dir(path, t)))
        .max_by_key(|t| t.len())
}

/// The directory `p` is `dir` or below it.
pub(crate) fn under_dir(p: &str, dir: &str) -> bool {
    dir == "/" || p == dir || p.starts_with(&format!("{}/", dir.trim_end_matches('/')))
}

/// Where the backup holds the unmounted subvolume `path`: below the mount
/// of its deepest mounted ancestor, unless a mount covers it (`others`:
/// `covered`).
pub fn backup_path(mounts: &[Mount], others: &[String], path: &str) -> Option<String> {
    let (at, b) = place(mounts, path)?;
    (!covered(mounts, others, at, &b)).then_some(b)
}

/// The unmounted subvolume `path`, below the mount of its deepest mounted
/// ancestor: (that mount's target, where it lies there).
fn place<'a>(mounts: &'a [Mount], path: &str) -> Option<(&'a str, String)> {
    let m = mounts
        .iter()
        .filter(|m| m.subvol != path && under(path, &m.subvol))
        .max_by_key(|m| (m.subvol.len(), std::cmp::Reverse(m.target.clone())))?;
    Some((m.target.as_str(), join(&m.target, rest_of(path, &m.subvol))))
}

/// An unmounted subvolume that lies below a mount of its filesystem, but
/// whose place there another mount covers: the backup holds that mount's
/// files there, not the subvolume's (audit meta-1; `backup_path` is None).
#[derive(Debug, Clone, PartialEq)]
pub struct Hidden {
    pub subvol: String,
    /// The mount point it lies below.
    pub at: String,
    /// Where it lies.
    pub path: String,
    /// The mount point that covers it there.
    pub by: String,
}

/// `Hidden` for the unmounted subvolume `path`: None where no mount of
/// its filesystem is above it, or none covers it (`backup_path` has it).
pub fn hidden(mounts: &[Mount], others: &[String], path: &str) -> Option<Hidden> {
    let (at, b) = place(mounts, path)?;
    let by = cover(mounts, others, at, &b)?.to_string();
    Some(Hidden {
        subvol: path.to_string(),
        at: at.to_string(),
        path: b,
        by,
    })
}

/// Where a mounted subvolume shows up again, nested in another one mounted
/// (`others`: `covered`).
pub fn aliases(mounts: &[Mount], others: &[String]) -> Vec<String> {
    let out: BTreeSet<String> = alias_mounts(mounts, others)
        .into_iter()
        .map(|(a, _)| a)
        .collect();
    out.into_iter().collect()
}

/// `aliases`, each with the target of the mount of the subvolume it shows
/// again, by alias (a subvolume mounted twice: its first target).
pub fn alias_mounts(mounts: &[Mount], others: &[String]) -> Vec<(String, String)> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for inner in mounts {
        for outer in mounts {
            if inner.subvol == outer.subvol || !under(&inner.subvol, &outer.subvol) {
                continue;
            }
            let a = join(&outer.target, rest_of(&inner.subvol, &outer.subvol));
            if !covered(mounts, others, &outer.target, &a) {
                out.entry(a).or_insert_with(|| inner.target.clone());
            }
        }
    }
    out.into_iter().collect()
}

/// snapper's slot: `(X/.snapshots, N)` for `X/.snapshots/N/snapshot`.
pub(crate) fn snapper_slot(path: &str) -> Option<(&str, u64)> {
    let rest = path.strip_suffix("/snapshot")?;
    let (dir, n) = rest.rsplit_once('/')?;
    let n: u64 = n.parse().ok()?;
    (dir == ".snapshots" || dir.ends_with("/.snapshots")).then_some((dir, n))
}

/// Whether PATH is one of snapper's snapshots, wherever their subvolume is
/// (`@snapshots`, mounted at `/.snapshots`): `X/N/snapshot`, with its record in
/// `X/N`.
pub(crate) fn is_snappers(path: &str) -> bool {
    let at = path
        .strip_suffix("/snapshot")
        .and_then(|r| r.rsplit_once('/'));
    at.is_some_and(|(_, n)| n.parse::<u64>().is_ok())
}

/// The files beside the snapshot PATH that tell the tool that made it that it is
/// there.
pub(crate) fn beside(path: &str) -> &'static str {
    if is_snappers(path) {
        "info.xml grub-snapshot.cfg"
    } else if timeshift_name(path).is_some() {
        "info.json"
    } else {
        ""
    }
}

/// A subvolume nested in a snapper slot: `(X/.snapshots/N/snapshot, REST)`
/// for `X/.snapshots/N/snapshot/REST` (transactional-update's `/etc`).
pub(crate) fn slot_child(path: &str) -> Option<(&str, &str)> {
    let mut at = 0;
    while let Some(i) = path[at..].find("/snapshot/") {
        let end = at + i + "/snapshot".len();
        if snapper_slot(&path[..end]).is_some() {
            return Some((&path[..end], &path[end + 1..])).filter(|(_, r)| !r.is_empty());
        }
        at = end;
    }
    None
}

/// The shared snapshots of a filesystem with these subvolumes and mounts,
/// and the IDs everything gets, with no other mount point (tests).
#[cfg(test)]
pub fn plan(subs: &[Sub], mounts: &[Mount]) -> Plan {
    plan_among(subs, mounts, &[], &BTreeSet::new(), (&|_, _| false, false))
}

/// `plan_making`, with no mounted snapshot (tests).
#[cfg(test)]
pub fn plan_among(
    subs: &[Sub],
    mounts: &[Mount],
    others: &[String],
    line_ids: &BTreeSet<u64>,
    order: (LiveRule<'_>, bool),
) -> Plan {
    let own = (&[][..], &[][..]);
    plan_making(subs, mounts, others, own, &InRow::new(), line_ids, order)
}

/// The shared snapshots of a filesystem with these subvolumes and mounts,
/// among every mount point the backup read (OTHERS, `backup_mount_points`:
/// a path another filesystem covers holds its files, not a subvolume's),
/// and the IDs everything gets.  One of LINE_IDS, which a line of fstab goes by, no
/// other gets.  The last are `Facts::is_live` and `Facts::is_short`.  Of the mounted
/// snapshots, OWN are made after the main restore too, each from its live subvolume,
/// and FILLED are filled in place.  IN_ROW: `Facts::in_row`.
pub(crate) fn plan_making(
    subs: &[Sub],
    mounts: &[Mount],
    others: &[String],
    (own, filled): (&[Own], &[Own]),
    in_row: &InRow,
    line_ids: &BTreeSet<u64>,
    (is_live, is_short): (LiveRule<'_>, bool),
) -> Plan {
    let mount_points: BTreeSet<String> = mounts
        .iter()
        .map(|m| m.target.clone())
        .chain(others.iter().cloned())
        .collect();
    let mut plan = Plan {
        aliases: aliases(mounts, others),
        alias_mounts: alias_mounts(mounts, others),
        mount_points: mount_points.into_iter().collect(),
        ..Plan::default()
    };
    // Those the main restore fills: the mounted ones but OWN.
    let is_own = |p: &str| own.iter().any(|o| o.path == p);
    let has_mount = |p: &str| mounts.iter().any(|m| m.subvol == p);
    let mounted: BTreeSet<&str> = mounts
        .iter()
        .map(|m| m.subvol.as_str())
        .filter(|p| !is_own(p))
        .collect();
    let by_uuid: BTreeMap<&str, &Sub> = subs
        .iter()
        .filter_map(|s| Some((s.uuid.as_deref()?, s)))
        .collect();
    let mut cands: Vec<&Sub> = subs
        .iter()
        .filter(|s| !has_mount(&s.path))
        .filter(|s| {
            s.parent_uuid
                .as_deref()
                .is_some_and(|p| by_uuid.contains_key(p))
                || snapper_slot(&s.path).is_some()
        })
        // A slot's own nested subvolume goes with its slot: made after it,
        // as one of its children if the slot is shared, else by format.
        .filter(|s| slot_child(&s.path).is_none())
        .collect();
    // In the order their contents were last written: a chain from one to
    // the next changes least.  It is the ID order but after a rollback,
    // where snapper's old root (1) was written last of all.
    cands.sort_by_key(|s| {
        (
            s.generation.unwrap_or(u64::MAX),
            s.id.unwrap_or(u64::MAX),
            s.path.clone(),
        )
    });
    let cand_paths: BTreeSet<String> = cands.iter().map(|s| s.path.clone()).collect();
    // (family, shared).  First those of OWN, each a family of its own: what they are
    // made from is mounted, and others may be made from them.
    let with_family = |o: &Own| (format!("mounted:{}", o.path), of_own(o));
    let mut accepted: Vec<(String, Shared)> = own.iter().map(with_family).collect();
    for s in cands {
        let (backup, nearest) = match in_row.get(&s.path) {
            // (The note on the row says what becomes of it.)
            Some(None) => continue,
            Some(Some((at, live))) => (at.clone(), Some(live.clone())),
            None => match backup_path(mounts, others, &s.path) {
                Some(at) => (at, None),
                None => continue,
            },
        };
        let is_in_row = nearest.is_some();
        // What is mounted below its place is mounted, and restored, before the
        // snapshots are made.
        let is_below = |p: &&String| trim(p) != trim(&backup) && under_dir(trim(p), trim(&backup));
        if let Some(p) = plan.mount_points.iter().find(is_below) {
            plan.notes.push(format!("{}: {p} is mounted below it, so it is restored as a full copy, not as a snapshot sharing its extents", s.path));
            continue;
        }
        // Subvolumes nested in it: a snapper slot's are its children (each
        // slot's /etc, on transactional-update), unless one is mounted;
        // any other snapshot with one is restored in full.
        let inner: Vec<&Sub> = subs
            .iter()
            .filter(|o| o.path != s.path && under(&o.path, &s.path))
            .collect();
        if let Some(i) = inner
            .iter()
            .find(|i| snapper_slot(&s.path).is_none() || has_mount(&i.path))
        {
            plan.notes.push(format!("{}: {} is nested in it, so it is restored as a full copy, not as a snapshot sharing its extents", s.path, i.path));
            continue;
        }
        let family = match snapper_slot(&s.path) {
            Some((dir, _)) => format!("snapper:{dir}"),
            None => format!("origin:{}", s.parent_uuid.clone().unwrap_or_default()),
        };
        let restored = |p: &str, acc: &[(String, Shared)]| {
            mounted.contains(p) || acc.iter().any(|(_, a)| a.path == p)
        };
        let origin = s
            .parent_uuid
            .as_deref()
            .and_then(|p| by_uuid.get(p))
            .map(|o| o.path.clone())
            .filter(|o| restored(o, &accepted));
        // The family's live subvolume: for snapper, the one mounted where
        // the .snapshots directory's parent is in the backup.
        let anchor = match snapper_slot(&s.path) {
            _ if is_in_row => nearest,
            Some(_) => {
                let x = backup
                    .strip_suffix("/snapshot")
                    .and_then(|b| b.rsplit_once('/'))
                    .and_then(|(b, _)| b.strip_suffix("/.snapshots"))
                    .map(|x| if x.is_empty() { "/" } else { x });
                x.and_then(|x| mounts.iter().find(|m| m.target == x))
                    .map(|m| (m.target.clone(), m.subvol.clone()))
            }
            None => origin
                .as_ref()
                .and_then(|o| mounts.iter().find(|m| &m.subvol == o))
                .map(|m| (m.target.clone(), m.subvol.clone())),
        };
        let prev = accepted
            .iter()
            .rev()
            .find(|(f, _)| *f == family)
            .map(|(_, a)| a.path.clone());
        let Some(base) = prev
            .or(origin)
            .or_else(|| anchor.as_ref().map(|a| a.1.clone()))
        else {
            plan.notes.push(format!(
                "{}: nothing restored before it to make it from, so it is restored as a full copy",
                s.path
            ));
            continue;
        };
        // Its children, parents first.  (`base`: once it is known what this one is
        // made from.)
        let mut kids = inner.clone();
        kids.sort_by_key(|k| {
            (
                k.path.matches('/').count(),
                k.id.unwrap_or(u64::MAX),
                k.path.clone(),
            )
        });
        let children = kids
            .iter()
            .map(|k| Child {
                path: k.path.clone(),
                rest: rest_of(&k.path, &s.path).to_string(),
                id: k.id,
                new_id: 0,
                base: None,
                readonly: k.readonly,
            })
            .collect();
        accepted.push((
            family,
            Shared {
                path: s.path.clone(),
                id: s.id,
                new_id: 0,
                backup,
                source_base: base.clone(),
                base,
                readonly: s.readonly,
                clone_from: anchor,
                children,
                mounted: false,
                in_row: is_in_row,
            },
        ));
    }
    // IDs: format makes the rest in ID order; these come after, in
    // theirs, each shared snapshot's children right after it.
    let shared: BTreeSet<String> = accepted
        .iter()
        .flat_map(|(_, a)| {
            std::iter::once(a.path.clone()).chain(a.children.iter().map(|c| c.path.clone()))
        })
        .collect();
    let mut next = subs
        .iter()
        .filter(|s| !shared.contains(&s.path))
        .filter_map(|s| s.id)
        .max()
        .map_or(256, |m| m.saturating_add(1))
        .max(256);
    let kids = accepted.iter().flat_map(|(_, a)| &a.children);
    let kids: BTreeSet<String> = kids.map(|c| c.path.clone()).collect();
    let all = accepted.iter().map(|(_, a)| a);
    let ids: BTreeSet<u64> = all.flat_map(ids_of).flatten().collect();
    let origin = |p: &str| {
        let s = subs.iter().find(|s| s.path == p)?;
        Some(by_uuid.get(s.parent_uuid.as_deref()?)?.path.as_str())
    };
    // A child is a snapshot of the subvolume at the same place in the first of the
    // bases (`Plan::bases`) that has one made before it (mounted, so made by format, or
    // a child of an earlier shared one).
    let give_bases = |groups: &mut [Vec<(String, Shared)>; 2]| {
        let all = groups.iter().flatten();
        let bases = all.map(|(_, a)| (a.path.clone(), a.base.clone()));
        let bases: BTreeMap<String, String> = bases.collect();
        for (_, a) in groups.iter_mut().flatten() {
            for c in &mut a.children {
                let mut its = std::iter::successors(Some(&a.base), |b| bases.get(*b));
                c.base = its.find_map(|b| {
                    let cand = format!("{b}/{}", c.rest);
                    let is_mounted = mounted.contains(b.as_str());
                    let made = subs.iter().any(|o| o.path == cand)
                        && (is_mounted && !cand_paths.contains(&cand) || kids.contains(&cand));
                    made.then_some(cand)
                });
            }
        }
    };
    let mut groups = live_first(accepted, filled, is_live, origin);
    give_bases(&mut groups);
    let [live, late] = groups;
    let live = interleave(live, next, &ids);
    let free = live.iter().fold(next, |n, (_, a)| step(a, n, &ids).0);
    let mut groups = [live, interleave(late, free, &ids)];
    if is_short {
        newest_first(&mut groups, line_ids, origin);
        give_bases(&mut groups);
    }
    let mut assign = |path: &str, id: Option<u64>, notes: &mut Vec<String>| -> u64 {
        let keeps_its = id.filter(|id| keeps(*id, next, &ids));
        while keeps_its.is_none() && line_ids.contains(&next) {
            next += 1;
        }
        let new = match id {
            Some(id) if keeps_its.is_some() => id,
            Some(id) => {
                let why = if id < next {
                    "a subvolume made after it on the source is made first here"
                } else {
                    "too many IDs before it are no subvolume's here"
                };
                notes.push(format!(
                    "{path}: ID {id} on the source, {next} here ({why})"
                ));
                next
            }
            None => next,
        };
        next = new + 1;
        new
    };
    for (_, mut a) in groups.into_iter().flatten() {
        a.new_id = assign(&a.path, a.id, &mut plan.notes);
        for c in &mut a.children {
            c.new_id = assign(&c.path, c.id, &mut plan.notes);
        }
        plan.shared.push(a);
    }
    plan
}

/// ACCEPTED, each made from what is before it in the source's order, as two groups:
/// the live system's, and the others, which are made after those.  So a live one is
/// made from the first in its chain that isn't one of the others, nor one of FILLED
/// that is filled after it.  And one that a live one is a copy of (ORIGIN) is made from
/// that copy, so that the two still share.
fn live_first<'a>(
    accepted: Vec<(String, Shared)>,
    filled: &[Own],
    is_live: LiveRule<'_>,
    origin: impl Fn(&str) -> Option<&'a str>,
) -> [Vec<(String, Shared)>; 2] {
    // DECISION(live-snapshots-first): the btrfs snapshots that the live system needs are made
    // first, then the others. Alternative: all in the source's order, which can take less room,
    // but then a live one may wait for an old one. User, 2026-12-31.
    let (mut live, mut late): (Vec<_>, Vec<_>) = accepted
        .into_iter()
        .partition(|(_, a)| is_live(&a.path, a.readonly || a.in_row));
    let in_place = filled
        .iter()
        .filter(|o| !o.is_part && !is_live(&o.path, o.readonly))
        .map(|o| (o.path.clone(), o.live.1.clone()));
    let bases = late.iter().map(|(_, a)| (a.path.clone(), a.base.clone()));
    let bases: BTreeMap<String, String> = bases.chain(in_place).collect();
    for (_, a) in &mut live {
        while let Some(b) = bases.get(&a.base) {
            a.base.clone_from(b);
        }
    }
    for (_, a) in &mut late {
        let mut copies = live.iter().map(|(_, l)| &l.path);
        if let Some(copy) = copies.find(|l| origin(l) == Some(&a.path)) {
            a.base.clone_from(copy);
        }
    }
    [live, late]
}

/// The others, of the two groups, in the reverse of their order; but first, in their own,
/// those with one of LINE_IDS, which something goes by, so that they have it here too.
/// Each is made from the nearest one that is there by then.  That is, along the line of
/// what it would be made from in the source's order: the first of those that is there, or
/// that something there is a copy of (ORIGIN), or would be made from.
fn newest_first<'a>(
    [live, late]: &mut [Vec<(String, Shared)>; 2],
    line_ids: &BTreeSet<u64>,
    origin: impl Fn(&str) -> Option<&'a str>,
) {
    // DECISION(newest-snapshots-first): where not all btrfs snapshots fit, by the backup's
    // figures, load makes the newest first, and the IDs of the others change. Alternative: the
    // source's order, in which the newest would be the ones left out. User, 2026-12-25.
    let is_by_id = |a: &Shared| ids_of(a).flatten().any(|id| line_ids.contains(&id));
    let all = std::mem::take(late).into_iter();
    let (by_id, mut rest): (Vec<_>, Vec<_>) = all.partition(|(_, a)| is_by_id(a));
    rest.reverse();
    *late = by_id;
    late.append(&mut rest);
    // Each, what it is made from in the source's order, and what it is a copy of.
    let all = live.iter().chain(&*late);
    let all = all.map(|(_, a)| (a.path.clone(), a.source_base.clone(), origin(&a.path)));
    let all: Vec<(String, String, Option<&str>)> = all.collect();
    for (i, (_, a)) in late.iter_mut().enumerate() {
        let (there, to_come) = all.split_at(live.len() + i);
        let of = |p: &str| {
            let copy = there.iter().rev().find(|x| x.2 == Some(p));
            copy.or_else(|| there.iter().rev().find(|x| x.1 == p))
        };
        let mut at = a.path.as_str();
        let base = loop {
            if let Some((path, ..)) = of(at) {
                break path.as_str();
            }
            match to_come.iter().find(|x| x.0 == at) {
                Some((_, old, _)) => at = old,
                None => break at,
            }
        };
        a.base = base.to_string();
    }
}

/// The mounted snapshot O as one made after the main restore, from its live
/// subvolume.
fn of_own(o: &Own) -> Shared {
    Shared {
        path: o.path.clone(),
        id: o.id,
        new_id: 0,
        backup: o.at.clone(),
        base: o.live.1.clone(),
        source_base: o.live.1.clone(),
        readonly: o.readonly,
        clone_from: Some(o.live.clone()),
        children: vec![],
        mounted: true,
        in_row: false,
    }
}

/// `plan_among`, with the mounted snapshots made after the main restore as
/// well (`mounted_snapshots`); one that would lose an ID something goes by is
/// filled in place (`Plan::filled`).
pub fn plan_mounted(subs: &[Sub], mounts: &[Mount], others: &[String], f: &Facts<'_>) -> Plan {
    let (own, notes) = mounted_snapshots(mounts, others, f);
    // Those filled in place, with what goes by their IDs.
    let parts = own.iter().filter(|o| o.is_part);
    let mut kept: BTreeMap<String, String> =
        parts.map(|o| (o.path.clone(), String::new())).collect();
    // (To fill one in place for the newest first alone could cost a live one its ID.)
    let mut line_ids = f.line_ids.clone();
    if f.is_short {
        let by_id = own.iter().filter(|o| (f.needs_id)(o).is_some());
        line_ids.extend(by_id.filter_map(|o| o.id));
    }
    let mut plan = loop {
        let all = own.iter().cloned();
        let (filled, make): (Vec<_>, Vec<_>) = all.partition(|o| kept.contains_key(&o.path));
        let plan = plan_making(
            subs,
            mounts,
            others,
            (&make, &filled),
            f.in_row,
            &line_ids,
            (f.is_live, f.is_short),
        );
        // One filled in place is made by format, which can cost another its
        // ID: all over again.
        let moved = |o: &&Own| plan.get(&o.path).is_some_and(|x| x.id != Some(x.new_id));
        let lost: Vec<(String, String)> = make
            .iter()
            .filter(moved)
            .filter_map(|o| Some((o.path.clone(), (f.needs_id)(o)?)))
            .collect();
        if lost.is_empty() {
            break plan;
        }
        kept.extend(lost);
    };
    plan.notes.extend(notes);
    for o in own {
        let Some(why) = kept.get(&o.path) else {
            continue;
        };
        if o.is_part {
            plan.notes.push(format!(
                "{} (at {}): a snapshot that fstab mounts, maybe as a working part of the system: restored as the live subvolumes are, before any snapshot, and so filled in place; it shares with {} the files that are the same in both",
                o.path, o.at, o.live.1
            ));
            plan.filled.push(o);
            continue;
        }
        let id = o.id.map_or_else(String::new, |i| format!(" {i}"));
        plan.notes.push(format!(
            "{} (at {}): made again as a snapshot of {}, it would lose its ID{id}, and {why}: so it is filled in place instead, and shares with {} only the files that are the same in both",
            o.path, o.at, o.live.1, o.live.1
        ));
        plan.filled.push(o);
    }
    if f.is_short {
        plan.filled.reverse();
    }
    plan
}

/// NAME of `timeshift-btrfs/snapshots/NAME/@...`, where Timeshift keeps the
/// subvolumes of its snapshot NAME (its date): writable ones.
pub(crate) fn timeshift_name(path: &str) -> Option<&str> {
    let (name, sub) = path
        .strip_prefix("timeshift-btrfs/snapshots/")?
        .split_once('/')?;
    (!name.is_empty() && sub.starts_with('@') && !sub.contains('/')).then_some(name)
}

/// Whether S is a copy by its own record: read-only, or one of Timeshift's.
/// Not by its parent's UUID, which a live subvolume has too, once a snapshot
/// was put in its place (a rollback).
fn is_copy(s: &Sub) -> bool {
    s.readonly || timeshift_name(&s.path).is_some()
}

/// Whether S, one of ALL, is a snapshot by its own record: such a copy with a
/// link to another subvolume, or Timeshift's.  (Read-only with none, it is no
/// snapshot, or an older dump doesn't say.)
pub(crate) fn is_snapshot(s: &Sub, all: &[Sub]) -> bool {
    let has_one = || s.uuid.is_some() && all.iter().any(|o| o.parent_uuid == s.uuid);
    timeshift_name(&s.path).is_some() || is_copy(s) && (s.parent_uuid.is_some() || has_one())
}

/// The mounted snapshots the restore can make from a live subvolume, in ID
/// order; and a note for each other mounted one that is a snapshot, which is
/// restored in full.
fn mounted_snapshots(
    mounts: &[Mount],
    others: &[String],
    f: &Facts<'_>,
) -> (Vec<Own>, Vec<String>) {
    let mut all: Vec<&Sub> = f.all.iter().collect();
    all.sort_by_key(|s| (s.id.unwrap_or(u64::MAX), s.path.clone()));
    let (mut out, mut notes) = (Vec::new(), Vec::new());
    for s in all {
        let its: Vec<&Mount> = mounts.iter().filter(|m| m.subvol == s.path).collect();
        let Some(m) = its.first() else { continue };
        if !is_snapshot(s, f.all) || its.iter().any(|m| (f.is_needed)(trim(&m.target))) {
            continue;
        }
        match live_of(s, &its, mounts, others, f) {
            Ok(live) => {
                let mut o = Own {
                    path: s.path.clone(),
                    id: s.id,
                    at: trim(&m.target).to_string(),
                    live,
                    readonly: s.readonly,
                    is_part: false,
                };
                o.is_part = (f.is_part)(&o);
                out.push(o);
            }
            Err(why) => notes.push(format!(
                "{} (at {}): {why}, so it is restored as a full copy, not as a snapshot sharing its extents",
                s.path, m.target
            )),
        }
    }
    (out, notes)
}

/// The live subvolume that the mounted snapshot S, whose mounts are ITS, can
/// be made from: its mount point and its path; or why there is none.
fn live_of(
    s: &Sub,
    its: &[&Mount],
    mounts: &[Mount],
    others: &[String],
    f: &Facts<'_>,
) -> Result<(String, String), String> {
    let m = its[0];
    if let Some(second) = its.get(1) {
        return Err(format!("it is mounted at {} too", second.target));
    }
    let mut rest = f.all.iter().filter(|o| o.path != s.path);
    if let Some(i) = rest.find(|o| under(&o.path, &s.path)) {
        return Err(format!("{} is nested in it", i.path));
    }
    // Where the restored tree shows it: at its mount, and as an alias.
    let mut shown = vec![m.target.clone()];
    let aliases = alias_mounts(mounts, others).into_iter();
    shown.extend(aliases.filter(|(_, at)| *at == m.target).map(|(a, _)| a));
    let is_in = |p: &str| {
        let mut all = shown.iter().map(|at| trim(at));
        all.any(|at| trim(p) != at && under_dir(trim(p), at))
    };
    let mut points = mounts.iter().map(|m| &m.target).chain(others);
    if let Some(p) = points.find(|p| is_in(p)) {
        return Err(format!("{p} is mounted below it"));
    }
    if let Some(why) = (f.not_held)(m) {
        return Err(why);
    }
    let mut uuids: Vec<&str> = f.all.iter().filter_map(|o| o.uuid.as_deref()).collect();
    uuids.sort_unstable();
    if uuids.windows(2).any(|w| w[0] == w[1]) {
        return Err("two of the filesystem's subvolumes have one UUID".into());
    }
    nearest_live(s, f.all, mounts, f.not_held).ok_or_else(|| "no live subvolume that it is a snapshot of, or that was made from it, is mounted where the backup has it".into())
}

/// The live subvolume, of ALL, that is nearest to S by the links between snapshots, and
/// that the backup has at its mount (NOT_HELD: `Facts`): its mount point and its path.
pub(crate) fn nearest_live(
    s: &Sub,
    all: &[Sub],
    mounts: &[Mount],
    not_held: &dyn Fn(&Mount) -> Option<String>,
) -> Option<(String, String)> {
    let live = |o: &Sub| {
        let is_root = |m: &Mount| m.subvol == o.path && trim(&m.target) == "/";
        let m = mounts.iter().find(|m| m.subvol == o.path)?;
        let is_live = !is_copy(o) || mounts.iter().any(is_root);
        (is_live && not_held(m).is_none()).then(|| (trim(&m.target).to_string(), o.path.clone()))
    };
    nearest(s, all, live)
}

/// What IS gives for the nearest of ALL to S that it gives anything for, by the
/// links between snapshots, either way.
fn nearest<T>(s: &Sub, all: &[Sub], is: impl Fn(&Sub) -> Option<T>) -> Option<T> {
    let mut seen: BTreeSet<&str> = BTreeSet::from([s.path.as_str()]);
    let mut step: Vec<&Sub> = vec![s];
    while !step.is_empty() {
        let is_next = |o: &&Sub| {
            let mut from = step.iter();
            !seen.contains(o.path.as_str())
                && from.any(|x| {
                    x.uuid.is_some() && x.uuid == o.parent_uuid
                        || o.uuid.is_some() && o.uuid == x.parent_uuid
                })
        };
        let mut next: Vec<&Sub> = all.iter().filter(is_next).collect();
        next.sort_by_key(|o| (o.id.unwrap_or(u64::MAX), o.path.clone()));
        if let Some(found) = next.iter().find_map(|o| is(o)) {
            return Some(found);
        }
        seen.extend(next.iter().map(|o| o.path.as_str()));
        step = next;
    }
    None
}

/// A subvolume with the source's ID ID gets it here when NEXT is the next
/// free ID: the restore stage burns the gap, up to 4096 of them from one of IDS, the
/// source's of all that it makes, to the next.  (In the source's order those would be
/// made one by one, and as many IDs burnt.)
fn keeps(id: u64, next: u64, ids: &BTreeSet<u64>) -> bool {
    let mut last = next;
    let mut is_near = |i: u64| i - std::mem::replace(&mut last, i) <= 4096;
    id >= next && ids.range(next..id).all(|i| is_near(*i)) && is_near(id)
}

/// The source's IDs of A and its children.
fn ids_of(a: &Shared) -> impl Iterator<Item = Option<u64>> {
    std::iter::once(a.id).chain(a.children.iter().map(|c| c.id))
}

/// The next free ID after A and its children are made from NEXT, and how
/// many of them don't get the source's ID (plan's assign).
fn step(a: &Shared, next: u64, ids: &BTreeSet<u64>) -> (u64, usize) {
    ids_of(a).fold((next, 0), |(n, moved), id| match id {
        Some(id) if keeps(id, n, ids) => (id + 1, moved),
        Some(_) => (n + 1, moved + 1),
        None => (n + 1, moved),
    })
}

/// The shared snapshots in the order they are made, and so numbered, from
/// NEXT, the first free ID.  Each family's own order stays ACCEPTED's
/// (their contents', which its bases chain along); between families the
/// order shares nothing, but it costs IDs.  So the families are merged by
/// source ID: of their next members, the one with the lowest ID is made
/// first, so that a snapshot keeps its source ID whenever its own family's
/// order allows.  Each waits until what it is made from is made: its base
/// and its children's (another family's shared snapshot, as its origin).
/// Where a family's own order costs IDs (one can't keep its ID, as after a
/// rollback), taking that one first can cost another family's; then the
/// merge that takes the members that keep their IDs first, or ACCEPTED's
/// order, if one of those keeps more.
fn interleave(
    accepted: Vec<(String, Shared)>,
    next: u64,
    ids: &BTreeSet<u64>,
) -> Vec<(String, Shared)> {
    let moved = |o: &[usize]| {
        o.iter()
            .fold((next, 0), |(n, m), &i| {
                let (n, k) = step(&accepted[i].1, n, ids);
                (n, m + k)
            })
            .1
    };
    let mut best = merge(&accepted, next, ids, false);
    for o in [
        merge(&accepted, next, ids, true),
        (0..accepted.len()).collect(),
    ] {
        if moved(&o) < moved(&best) {
            best = o;
        }
    }
    // Each index once (merge takes every member of every family).
    let mut slots: Vec<Option<(String, Shared)>> = accepted.into_iter().map(Some).collect();
    best.into_iter().filter_map(|i| slots[i].take()).collect()
}

/// ACCEPTED's indices, its families merged (interleave): of the ready next
/// members, the lowest source ID first; with `KEEPING_FIRST`, those that keep
/// their IDs first.  ACCEPTED's own order has every base before what is
/// made from it, so its earliest member left is always ready; that is
/// taken if no other is (it can't arise).
fn merge(
    accepted: &[(String, Shared)],
    mut next: u64,
    ids: &BTreeSet<u64>,
    keeping_first: bool,
) -> Vec<usize> {
    let mut families: Vec<(&str, std::collections::VecDeque<usize>)> = Vec::new();
    for (i, (f, _)) in accepted.iter().enumerate() {
        match families.iter_mut().find(|(g, _)| g == f) {
            Some((_, q)) => q.push_back(i),
            None => families.push((f, std::collections::VecDeque::from([i]))),
        }
    }
    // What is made later: shared snapshots and their children not yet taken.
    let mut pending: BTreeSet<&str> = accepted
        .iter()
        .flat_map(|(_, a)| {
            std::iter::once(a.path.as_str()).chain(a.children.iter().map(|c| c.path.as_str()))
        })
        .collect();
    let mut out = Vec::new();
    loop {
        // (family, member) of each family's next member.
        let heads: Vec<(usize, usize)> = families
            .iter()
            .enumerate()
            .filter_map(|(k, (_, q))| Some((k, *q.front()?)))
            .collect();
        let ready = |a: &Shared| {
            !pending.contains(a.base.as_str())
                && a.children
                    .iter()
                    .all(|c| c.base.as_deref().is_none_or(|b| !pending.contains(b)))
        };
        let key = |i: usize| {
            let a = &accepted[i].1;
            (
                keeping_first && !a.id.is_some_and(|id| keeps(id, next, ids)),
                a.id.unwrap_or(u64::MAX),
                i,
            )
        };
        let Some((k, pick)) = heads
            .iter()
            .copied()
            .filter(|&(_, i)| ready(&accepted[i].1))
            .min_by_key(|&(_, i)| key(i))
            .or_else(|| heads.iter().copied().min_by_key(|&(_, i)| i))
        else {
            break;
        };
        families[k].1.pop_front();
        let a = &accepted[pick].1;
        pending.remove(a.path.as_str());
        for c in &a.children {
            pending.remove(c.path.as_str());
        }
        next = step(a, next, ids).0;
        out.push(pick);
    }
    out
}

// (Linux alone has btrfs, and the bench needs its `stat`, `sed` and `find`.)
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod mounted_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(path: &str, id: u64, uuid: &str, parent: Option<&str>, ro: bool) -> Sub {
        Sub {
            path: path.into(),
            id: Some(id),
            generation: Some(id),
            uuid: Some(uuid.into()),
            parent_uuid: parent.map(str::to_string),
            readonly: ro,
        }
    }

    fn m(target: &str, subvol: &str) -> Mount {
        Mount {
            target: target.into(),
            subvol: subvol.into(),
        }
    }

    /// openSUSE's: / is @/.snapshots/1/snapshot, /.snapshots is @/.snapshots.
    fn suse_mounts(root: &str) -> Vec<Mount> {
        vec![
            m("/", root),
            m("/.snapshots", "@/.snapshots"),
            m("/home", "@/home"),
            m("/var", "@/var"),
        ]
    }

    fn suse(extra: &[Sub]) -> Vec<Sub> {
        let mut v = vec![
            sub("@", 256, "u256", None, false),
            sub("@/var", 257, "u257", None, false),
            sub("@/home", 262, "u262", None, false),
            sub("@/.snapshots", 263, "u263", None, false),
            sub("@/.snapshots/1/snapshot", 264, "u264", None, false),
        ];
        v.extend_from_slice(extra);
        v
    }

    #[test]
    fn tumbleweed_one_snapshot() {
        let p = plan(
            &suse(&[sub(
                "@/.snapshots/2/snapshot",
                265,
                "u265",
                Some("u264"),
                true,
            )]),
            &suse_mounts("@/.snapshots/1/snapshot"),
        );
        assert_eq!(p.aliases, vec!["/.snapshots/1/snapshot".to_string()]);
        assert_eq!(p.shared.len(), 1);
        let s = &p.shared[0];
        assert_eq!(
            (s.backup.as_str(), s.base.as_str(), s.new_id, s.readonly),
            (
                "/.snapshots/2/snapshot",
                "@/.snapshots/1/snapshot",
                265,
                true
            )
        );
        assert_eq!(
            s.clone_from,
            Some(("/".into(), "@/.snapshots/1/snapshot".into()))
        );
        assert_eq!(
            p.globs(),
            vec![
                "!/.snapshots/1/snapshot/**".to_string(),
                "!/.snapshots/2/snapshot/**".into()
            ]
        );
        assert!(p.notes.is_empty());
    }

    #[test]
    fn a_chain_with_gaps_keeps_ids() {
        // autoreviewed: original kept
        let p = plan(
            &suse(&[
                sub("@/.snapshots/2/snapshot", 265, "u265", Some("u264"), true),
                sub("@/.snapshots/3/snapshot", 266, "u266", Some("u264"), true),
                sub("@/.snapshots/5/snapshot", 270, "u270", Some("u264"), true),
            ]),
            &suse_mounts("@/.snapshots/1/snapshot"),
        );
        let bases: Vec<(&str, &str, u64)> = p
            .shared
            .iter()
            .map(|s| (s.path.as_str(), s.base.as_str(), s.new_id))
            .collect();
        assert_eq!(
            bases,
            vec![
                ("@/.snapshots/2/snapshot", "@/.snapshots/1/snapshot", 265),
                ("@/.snapshots/3/snapshot", "@/.snapshots/2/snapshot", 266),
                ("@/.snapshots/5/snapshot", "@/.snapshots/3/snapshot", 270),
            ]
        );
    }

    /// A live one that is made first takes up the IDs before its own in one go, where
    /// the source's order would have done so from one snapshot to the next.
    #[test]
    fn a_live_one_keeps_its_id_past_the_others() {
        let mut subs = vec![
            sub("@", 256, "r", None, false),
            sub("@home", 264, "h", None, false),
            sub("@s/2", 7000, "b", Some("h"), true),
            sub("@next", 9000, "n", Some("r"), false),
        ];
        let ids = |subs: &[Sub]| {
            let ms = [m("/", "@"), m("/home", "@home"), m("/mnt/top", "")];
            let p = plan_among(subs, &ms, &[], &BTreeSet::new(), (&|_, ro| !ro, false));
            let its: Vec<_> = p
                .shared
                .iter()
                .map(|x| (x.path.clone(), x.new_id))
                .collect();
            (its, p.notes)
        };
        let of = |l: &[(&str, u64)]| -> Vec<(String, u64)> {
            l.iter().map(|(p, id)| (p.to_string(), *id)).collect()
        };
        // No order takes up as many as before 7000.
        let (its, notes) = ids(&subs);
        assert_eq!(its, of(&[("@next", 265), ("@s/2", 266)]));
        assert!(
            notes[0].ends_with("(too many IDs before it are no subvolume's here)"),
            "{notes:?}"
        );
        subs.push(sub("@s/1", 4000, "a", Some("h"), true));
        let (its, notes) = ids(&subs);
        assert_eq!(its, of(&[("@next", 9000), ("@s/1", 9001), ("@s/2", 9002)]));
        assert!(
            notes[0].ends_with("(a subvolume made after it on the source is made first here)"),
            "{notes:?}"
        );
    }

    #[test]
    fn after_a_rollback() {
        // snapper rollback 2: 3 is the old root's read-only copy, 4 the new
        // root (read-write, a snapshot of 2), the default and mounted at /.
        // The old root, 1, was written until the rollback: its gen is 3's.
        let mut subs = suse(&[
            sub("@/.snapshots/2/snapshot", 265, "u265", Some("u264"), true),
            sub("@/.snapshots/3/snapshot", 266, "u266", Some("u264"), true),
            sub("@/.snapshots/4/snapshot", 267, "u267", Some("u265"), false),
        ]);
        subs.iter_mut()
            .find(|s| s.id == Some(264))
            .unwrap()
            .generation = Some(266);
        let p = plan(&subs, &suse_mounts("@/.snapshots/4/snapshot"));
        assert_eq!(p.aliases, vec!["/.snapshots/4/snapshot".to_string()]);
        let got: Vec<(&str, &str, u64)> = p
            .shared
            .iter()
            .map(|s| (s.path.as_str(), s.base.as_str(), s.new_id))
            .collect();
        // In the order of their contents: 2 (made from the live root, as 1,
        // snapper's slot without a parent, comes later), 1, then 3 (1's copy).
        assert_eq!(
            got,
            vec![
                ("@/.snapshots/2/snapshot", "@/.snapshots/4/snapshot", 268),
                ("@/.snapshots/1/snapshot", "@/.snapshots/2/snapshot", 269),
                ("@/.snapshots/3/snapshot", "@/.snapshots/1/snapshot", 270),
            ]
        );
        assert_eq!(p.notes.len(), 3, "{:?}", p.notes);
        assert!(
            p.notes
                .iter()
                .any(|n| n.starts_with("@/.snapshots/1/snapshot: ID 264 on the source, 269 here")),
            "{:?}",
            p.notes
        );
    }

    /// `BackShot2` anduinos2: a deployment snapshot of @root (262) and a
    /// personal one of @home (263), two families; 262 was written after
    /// 263 was made.  The families interleave by ID: both keep theirs.
    #[test]
    fn two_families_keep_their_ids() {
        let root = "@snapshots/anduinos-btrfs-snapshots-manager/deployments/d1/root";
        let home = "@snapshots/anduinos-btrfs-snapshots-manager/personal/snapshots/p1/home";
        let mut subs = vec![
            sub("@root", 256, "r", None, false),
            sub("@home", 257, "h", None, false),
            sub("@snapshots", 258, "s", None, false),
            sub(root, 262, "d1", Some("r"), true),
            sub(home, 263, "p1", Some("h"), true),
        ];
        subs[3].generation = Some(31);
        subs[4].generation = Some(30);
        let p = plan(
            &subs,
            &[
                m("/", "@root"),
                m("/home", "@home"),
                m("/snapshots", "@snapshots"),
            ],
        );
        let got: Vec<(&str, &str, u64)> = p
            .shared
            .iter()
            .map(|s| (s.path.as_str(), s.base.as_str(), s.new_id))
            .collect();
        assert_eq!(
            got,
            vec![
                (root, "@root", 262),
                (home, "@home", 263)
            ]
        );
        assert!(p.notes.is_empty(), "{:?}", p.notes);
    }

    /// Each shared one's path, base and ID, where the writable ones are live and the
    /// others are made the newest first.  As in the source's order, each comes after its
    /// base, and its subvolumes after theirs, and the IDs go up.
    fn newest(subs: &[Sub], ms: &[Mount]) -> Vec<(String, String, u64)> {
        newest_by_id(subs, ms, &[])
    }

    /// The same, where something goes by the IDs BY_ID: these, and the live ones', are as
    /// in the source's order.
    fn newest_by_id(subs: &[Sub], ms: &[Mount], by_id: &[u64]) -> Vec<(String, String, u64)> {
        let of = |is_short| {
            let live: LiveRule<'_> = &|_, ro| !ro;
            let by_id = by_id.iter().copied().collect();
            plan_among(subs, ms, &[], &by_id, (live, is_short))
        };
        let (old, new) = (of(false), of(true));
        for p in [&old, &new] {
            let mut there: Vec<&str> = ms.iter().map(|m| &*m.subvol).collect();
            let mut last = 0;
            for x in &p.shared {
                let kids = x.children.iter();
                let kids = kids.map(|c| (&c.path, c.base.as_ref(), c.new_id));
                for (path, base, id) in
                    std::iter::once((&x.path, Some(&x.base), x.new_id)).chain(kids)
                {
                    let is_there = base.is_none_or(|b| {
                        there.contains(&&**b) || !p.shared.iter().any(|x| b.starts_with(&x.path))
                    });
                    assert!(is_there && id > last, "{path} of {base:?}: {p:?}");
                    there.push(path);
                    last = id;
                }
            }
        }
        let paths =
            |p: &Plan| -> BTreeSet<String> { p.shared.iter().map(|x| x.path.clone()).collect() };
        assert_eq!(paths(&old), paths(&new));
        let keeps = |x: &&Shared| !x.readonly || by_id.contains(&x.id.unwrap());
        for x in old.shared.iter().filter(keeps) {
            assert_eq!(x.new_id, new.get(&x.path).unwrap().new_id, "{new:?}");
        }
        let its = new.shared.iter();
        its.map(|x| (x.path.clone(), x.base.clone(), x.new_id))
            .collect()
    }

    fn made(l: &[(&str, &str, u64)]) -> Vec<(String, String, u64)> {
        let its = l.iter();
        its.map(|(a, b, id)| ((*a).into(), (*b).into(), *id))
            .collect()
    }

    /// Where not all may fit: each is made from the next newer one of its family.
    #[test]
    fn the_newest_come_first() {
        let slot = |n: u32| format!("@/.snapshots/{n}/snapshot");
        let [s1, s2, s3, s4, s5] = [1, 2, 3, 4, 5].map(slot);
        let of = |n: &str, id, parent, ro| sub(n, id, &format!("u{id}"), Some(parent), ro);
        let chain = suse(&[
            of(&s2, 265, "u264", true),
            of(&s3, 266, "u264", true),
            of(&s5, 270, "u264", true),
        ]);
        assert_eq!(
            newest(&chain, &suse_mounts(&s1)),
            made(&[(&s5, &s1, 270), (&s3, &s5, 271), (&s2, &s3, 272)])
        );
        // (`after_a_rollback`, whose 1 is live.)
        let mut back = suse(&[
            of(&s2, 265, "u264", true),
            of(&s3, 266, "u264", true),
            of(&s4, 267, "u265", false),
        ]);
        back[4].generation = Some(266);
        back[4].readonly = true;
        assert_eq!(
            newest(&back, &suse_mounts(&s4)),
            made(&[(&s3, &s4, 268), (&s1, &s3, 269), (&s2, &s1, 270)])
        );
        let two = [
            sub("@", 256, "r", None, false),
            sub("@home", 257, "h", None, false),
            sub("@s/r1", 260, "r1", Some("r"), true),
            sub("@s/h1", 261, "h1", Some("h"), true),
            sub("@s/r2", 262, "r2", Some("r"), true),
            sub("@s/h2", 263, "h2", Some("h"), true),
        ];
        let ms = [m("/", "@"), m("/home", "@home"), m("/mnt/top", "")];
        assert_eq!(
            newest(&two, &ms),
            made(&[
                ("@s/h2", "@home", 263),
                ("@s/r2", "@", 264),
                ("@s/h1", "@s/h2", 265),
                ("@s/r1", "@s/r2", 266),
            ])
        );
        // The live copies first, and each old one from its copy.
        let copies = [
            sub("@", 256, "r", None, false),
            sub("@home", 257, "h", None, false),
            sub("@s/1", 258, "s1", Some("h"), true),
            sub("@s/2", 259, "s2", Some("h"), true),
            sub("@w/1", 260, "w1", Some("s1"), false),
            sub("@w/2", 261, "w2", Some("s2"), false),
        ];
        assert_eq!(
            newest(&copies, &ms),
            made(&[
                ("@w/1", "@home", 260),
                ("@w/2", "@home", 261),
                ("@s/2", "@w/2", 262),
                ("@s/1", "@w/1", 263),
            ])
        );
    }

    /// Of those, one that something goes by the ID of keeps it, and comes first.
    #[test]
    fn what_goes_by_an_id_finds_it_with_the_newest_first() {
        let subs = [
            sub("@", 256, "r", None, false),
            sub("@w", 257, "w", Some("r"), false),
            sub("@1", 258, "s1", Some("w"), true),
            sub("@2", 259, "s2", Some("s1"), true),
            sub("@3", 260, "s3", Some("s2"), true),
        ];
        let ms = [m("/", "@"), m("/mnt/top", "")];
        let of = |by_id: &[u64]| newest_by_id(&subs, &ms, by_id)[1..].to_vec();
        let all = [("@3", "@w", 260), ("@2", "@3", 261), ("@1", "@2", 262)];
        assert_eq!(of(&[]), made(&all));
        let all = [("@1", "@w", 258), ("@3", "@1", 260), ("@2", "@3", 261)];
        assert_eq!(of(&[258]), made(&all));
        assert_eq!(of(&[258, 260]), made(&all));
        let all = [("@2", "@w", 259), ("@3", "@2", 260), ("@1", "@2", 261)];
        assert_eq!(of(&[259]), made(&all));
    }

    /// One that can't have its own ID doesn't get one that a line of fstab goes by.
    #[test]
    fn an_id_of_fstabs_is_no_others() {
        let mut subs = vec![
            sub("@", 256, "r", None, false),
            sub("@s/a", 300, "a", Some("r"), true),
            sub("@s/b", 280, "b", Some("r"), true),
            sub("@s/c", 301, "c", Some("r"), true),
        ];
        for (s, x) in subs.iter_mut().zip([900, 1, 2, 3]) {
            s.generation = Some(x);
        }
        let ms = [("/", "@"), ("/top", "")].map(|(t, s)| Mount {
            target: t.into(),
            subvol: s.into(),
        });
        let ids = |of: &[u64]| -> Vec<u64> {
            let of = of.iter().copied().collect();
            let p = plan_among(&subs, &ms, &[], &of, (&|_, _| false, false));
            p.shared.iter().map(|x| x.new_id).collect()
        };
        assert_eq!(ids(&[]), [300, 301, 302]);
        assert_eq!(ids(&[301]), [300, 302, 303]);
        assert_eq!(ids(&[300]), [300, 301, 302]);
    }

    /// A family's own order still costs IDs where it isn't the ID order:
    /// the rollback's chain as in `after_a_rollback`, with another family's
    /// snapshot (of @/home, written first of all) that keeps its ID.
    #[test]
    fn a_family_reorder_still_renumbers() {
        let mut subs = suse(&[
            sub("@/.snapshots/2/snapshot", 265, "u265", Some("u264"), true),
            sub("@/.snapshots/3/snapshot", 266, "u266", Some("u264"), true),
            sub("@/.snapshots/4/snapshot", 267, "u267", Some("u265"), false),
            sub("@/home/.pre-update", 271, "u271", Some("u262"), true),
        ]);
        subs.iter_mut()
            .find(|s| s.id == Some(264))
            .unwrap()
            .generation = Some(266);
        subs.iter_mut()
            .find(|s| s.id == Some(271))
            .unwrap()
            .generation = Some(263);
        let p = plan(&subs, &suse_mounts("@/.snapshots/4/snapshot"));
        let got: Vec<(&str, &str, u64)> = p
            .shared
            .iter()
            .map(|s| (s.path.as_str(), s.base.as_str(), s.new_id))
            .collect();
        assert_eq!(
            got,
            vec![
                ("@/.snapshots/2/snapshot", "@/.snapshots/4/snapshot", 268),
                ("@/.snapshots/1/snapshot", "@/.snapshots/2/snapshot", 269),
                ("@/.snapshots/3/snapshot", "@/.snapshots/1/snapshot", 270),
                ("@/home/.pre-update", "@/home", 271),
            ]
        );
        assert_eq!(p.notes.len(), 3, "{:?}", p.notes);
        assert!(
            p.notes
                .iter()
                .any(|n| n.starts_with("@/.snapshots/1/snapshot: ID 264 on the source, 269 here")),
            "{:?}",
            p.notes
        );
        // Two snapshots of @/home, the older (265) written after the newer:
        // their family's order, so 265 is renumbered.  The snapshot of @/var
        // (267) is made before it, not after: taken first, 265 would cost
        // 267 its ID too.
        let mut subs = suse(&[
            sub("@/home/a", 265, "a", Some("u262"), true),
            sub("@/home/b", 266, "b", Some("u262"), true),
            sub("@/var/.pre", 267, "v", Some("u257"), true),
        ]);
        subs[5].generation = Some(270);
        let p = plan(&subs, &suse_mounts("@/.snapshots/1/snapshot"));
        let got: Vec<(&str, &str, u64)> = p
            .shared
            .iter()
            .map(|s| (s.path.as_str(), s.base.as_str(), s.new_id))
            .collect();
        assert_eq!(
            got,
            vec![
                ("@/home/b", "@/home", 266),
                ("@/var/.pre", "@/var", 267),
                ("@/home/a", "@/home/b", 268)
            ]
        );
        assert_eq!(p.notes, vec!["@/home/a: ID 265 on the source, 268 here (a subvolume made after it on the source is made first here)".to_string()]);
    }

    /// One family's origin is another's shared snapshot: the snapshot of it
    /// is made after it, though its own ID is lower.
    #[test]
    fn a_cross_family_origin_comes_first() {
        // Made first, the snapshot of copy would keep 260 and copy 261.
        let mut subs = vec![
            sub("@", 256, "a", None, false),
            sub("@/snaps/of-copy", 260, "c", Some("b"), true),
            sub("@/snaps/copy", 261, "b", Some("a"), false),
        ];
        subs[1].generation = Some(270);
        let p = plan(&subs, &[m("/", "@")]);
        let got: Vec<(&str, &str, u64)> = p
            .shared
            .iter()
            .map(|s| (s.path.as_str(), s.base.as_str(), s.new_id))
            .collect();
        assert_eq!(
            got,
            vec![
                ("@/snaps/copy", "@", 261),
                ("@/snaps/of-copy", "@/snaps/copy", 262)
            ]
        );
        assert_eq!(p.notes, vec!["@/snaps/of-copy: ID 260 on the source, 262 here (a subvolume made after it on the source is made first here)".to_string()]);
    }

    #[test]
    fn a_subvolume_made_after_a_snapshot_moves_its_id() {
        let p = plan(
            &suse(&[
                sub("@/.snapshots/2/snapshot", 265, "u265", Some("u264"), true),
                sub("@/var/lib/docker", 266, "u266", None, false),
            ]),
            &suse_mounts("@/.snapshots/1/snapshot"),
        );
        assert_eq!(p.shared[0].new_id, 267);
        assert!(p.notes[0].contains("ID 265 on the source, 267 here"));
    }

    #[test]
    fn a_home_config_and_its_live_subvolume() {
        let p = plan(
            &suse(&[
                sub("@/home/.snapshots", 265, "u265", None, false),
                sub(
                    "@/home/.snapshots/1/snapshot",
                    266,
                    "u266",
                    Some("u262"),
                    true,
                ),
            ]),
            &suse_mounts("@/.snapshots/1/snapshot"),
        );
        let s = p.get("@/home/.snapshots/1/snapshot").unwrap();
        assert_eq!(
            (s.backup.as_str(), s.base.as_str()),
            ("/home/.snapshots/1/snapshot", "@/home")
        );
        assert_eq!(s.clone_from, Some(("/home".into(), "@/home".into())));
    }

    #[test]
    fn not_in_the_backup_or_nested() {
        // Arch's @snapshots unmounted: no backup path, handled as before.
        let subs = vec![
            sub("@", 256, "a", None, false),
            sub("@snapshots", 257, "b", None, false),
            sub("@snapshots/1/snapshot", 258, "c", Some("a"), true),
        ];
        assert!(plan(&subs, &[m("/", "@")]).shared.is_empty());
        // Mounted: restored through its mount.
        assert!(
            plan(
                &subs,
                &[
                    m("/", "@"),
                    m("/.snapshots", "@snapshots"),
                    m("/x", "@snapshots/1/snapshot")
                ]
            )
            .shared
            .is_empty()
        );
        // A subvolume nested in it.
        let mut subs2 = subs.clone();
        subs2.push(sub("@snapshots/1/snapshot/inner", 259, "d", None, false));
        let p = plan(&subs2, &[m("/", "@"), m("/.snapshots", "@snapshots")]);
        assert!(p.shared.is_empty());
        assert!(p.notes[0].contains("is nested in it"));
    }

    #[test]
    fn a_plain_snapshot_outside_snapper() {
        let subs = vec![
            sub("@", 256, "a", None, false),
            sub("@/backups/2026", 257, "b", Some("a"), true),
        ];
        let p = plan(&subs, &[m("/", "@")]);
        assert_eq!(p.shared.len(), 1);
        assert_eq!(
            (p.shared[0].backup.as_str(), p.shared[0].base.as_str()),
            ("/backups/2026", "@")
        );
        assert_eq!(p.shared[0].clone_from, Some(("/".into(), "@".into())));
    }

    /// `RustAudit1` H7-01: a path holding a glob metacharacter is excluded
    /// as itself.  A plain snapshot @/backups/pre[1] and an alias of
    /// @data[2024] under the mounted top level: their lines escape each
    /// metacharacter, where `!/backups/pre[1]/**` would have matched
    /// /backups/pre1 and not the snapshot's own directory.
    #[test]
    fn globs_escape_metacharacters() {
        let subs = vec![
            sub("@", 256, "a", None, false),
            sub("@data[2024]", 257, "d", None, false),
            sub("@/backups/pre[1]", 258, "b", Some("a"), true),
        ];
        let p = plan(
            &subs,
            &[m("/", "@"), m("/data", "@data[2024]"), m("/mnt/top", "")],
        );
        assert_eq!(p.shared.len(), 1);
        assert_eq!(p.shared[0].backup, "/backups/pre[1]");
        assert_eq!(
            p.aliases,
            vec!["/mnt/top/@".to_string(), "/mnt/top/@data[2024]".into()]
        );
        assert_eq!(
            p.globs(),
            vec![
                "!/mnt/top/@/**".to_string(),
                "!/mnt/top/@data\\[2024\\]/**".into(),
                "!/backups/pre\\[1\\]/**".into()
            ]
        );
        // Each metacharacter, and the backslash itself.
        for (path, want) in [
            ("/b/pre[1]", "/b/pre\\[1\\]"),
            ("/b/a*b", "/b/a\\*b"),
            ("/b/a?b", "/b/a\\?b"),
            ("/b/{x,y}", "/b/\\{x,y\\}"),
            ("/b/a\\b", "/b/a\\\\b"),
            ("/b/[!^]-,~#! ", "/b/\\[!^\\]-,~#! "),
        ] {
            assert_eq!(glob_literal(path), want, "{path}");
        }
        // Ordinary paths are unchanged, so are their plans.
        assert_eq!(
            glob_literal("/.snapshots/1/snapshot"),
            "/.snapshots/1/snapshot"
        );
        assert_eq!(
            glob_literal("/home/über café/x-y_z.@+%"),
            "/home/über café/x-y_z.@+%"
        );
        // globset's reading of a backslash escape (any character after it is
        // literal) gives the path back, and no metacharacter is left bare.
        for path in ["/a[b]c*d?e{f,g}h\\i", "/[[]]**??{{}}\\\\", "/plain"] {
            let g = glob_literal(path);
            let (mut back, mut it) = (String::new(), g.chars());
            while let Some(c) = it.next() {
                assert!(!"*?[]{}".contains(c), "{g}: bare {c}");
                back.push(if c == '\\' {
                    it.next().expect("a dangling escape")
                } else {
                    c
                });
            }
            assert_eq!(back, path);
        }
    }

    /// A mount point fstab writes with more slashes than it needs.
    #[test]
    fn bare_mount_points_below_extra_slashes() {
        let of = |at: &str, mps: &[&str]| -> Vec<String> {
            let a = [("/.btrfs/@home".to_string(), at.to_string())];
            let mps: Vec<String> = mps.iter().map(ToString::to_string).collect();
            bare_mount_points(a.iter(), &mps).into_iter().collect()
        };
        for at in ["/home", "/home/", "/home//", "/home///"] {
            assert_eq!(
                of(at, &[at, "/home/x", "/home//y", "/home/\u{e9}t\u{e9}", "/homes"]),
                ["/.btrfs/@home/x", "/.btrfs/@home/y", "/.btrfs/@home/\u{e9}t\u{e9}"],
                "{at}"
            );
        }
        // The same directory, written in two ways, isn't below itself.
        assert!(of("/home//", &["/home/"]).is_empty());
        assert_eq!(of("/", &["/", "/x"]), ["/.btrfs/@home/x"]);
    }

    /// E4: the mount points a snapper root shows bare in its slot (the
    /// alias of /), every one directly on the root, ESPs and nested
    /// subvolumes' mount points too, none on another mount; the top level
    /// mounted shows its subvolumes' too.
    #[test]
    fn alias_mount_points_let_through() {
        let p = plan(&suse(&[]), &suse_mounts("@/.snapshots/1/snapshot"));
        assert_eq!(
            p.alias_mounts,
            vec![("/.snapshots/1/snapshot".to_string(), "/".to_string())]
        );
        let mps: Vec<String> = [
            "/",
            "/.snapshots",
            "/home",
            "/var",
            "/var/lib/machines",
            "/boot/efi",
            "/boot/grub2/x86_64-efi",
            "/usr/local",
            "/run/bko-be/x",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            p.alias_mount_point_globs(&mps),
            [
                "/.snapshots/1/snapshot/.snapshots",
                "/.snapshots/1/snapshot/.snapshots/**",
                "/.snapshots/1/snapshot/boot/efi",
                "/.snapshots/1/snapshot/boot/efi/**",
                "/.snapshots/1/snapshot/boot/grub2/x86_64-efi",
                "/.snapshots/1/snapshot/boot/grub2/x86_64-efi/**",
                "/.snapshots/1/snapshot/home",
                "/.snapshots/1/snapshot/home/**",
                "/.snapshots/1/snapshot/run/bko-be/x",
                "/.snapshots/1/snapshot/run/bko-be/x/**",
                "/.snapshots/1/snapshot/usr/local",
                "/.snapshots/1/snapshot/usr/local/**",
                "/.snapshots/1/snapshot/var",
                "/.snapshots/1/snapshot/var/**",
            ]
        );
        // The slot is / again below /, a loop find won't go into: the
        // atimes' listing names the same directories.
        let bare = |g: Vec<String>| -> Vec<String> {
            g.into_iter().filter(|g| !g.ends_with("/**")).collect()
        };
        assert_eq!(
            p.looped_mount_points(&mps),
            bare(p.alias_mount_point_globs(&mps))
        );
        // Nothing the aliases' exclusions leave out lies below them here.
        assert!(excluded_again(&p.globs(), &p.alias_mount_point_globs(&mps)).is_empty());
        // No alias, nothing let through.
        let flat = plan(&suse(&[]), &[m("/", "@"), m("/home", "@/home")]);
        assert!(flat.alias_mount_point_globs(&mps).is_empty());
        assert!(flat.looped_mount_points(&mps).is_empty());
        // The top level mounted: / and /home show again under it; each
        // alias's own mount points, escaped.
        let ms = vec![m("/", "@"), m("/home", "@home"), m("/mnt/top", "")];
        let p = plan(&[], &ms);
        let mps: Vec<String> = ["/", "/home", "/home/a[1]", "/mnt/top"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            p.alias_mount_point_globs(&mps),
            [
                "/mnt/top/@/home",
                "/mnt/top/@/home/**",
                "/mnt/top/@/mnt/top",
                "/mnt/top/@/mnt/top/**",
                "/mnt/top/@home/a\\[1\\]",
                "/mnt/top/@home/a\\[1\\]/**",
            ]
        );
        // Of those only @ is a loop (/mnt/top/@ is below /, its own
        // mount); @home isn't below /home, so find lists it by itself.
        assert_eq!(
            p.looped_mount_points(&mps),
            ["/mnt/top/@/home", "/mnt/top/@/mnt/top"]
        );
        // A subvolume nested where a mount point is, mounted there and so
        // an alias itself in the top level's view (@/.snapshots below @):
        // its contents, the snapshots, stay left out after `/**`, and its
        // directory comes through.
        let ms = vec![
            m("/", "@"),
            m("/.snapshots", "@/.snapshots"),
            m("/mnt/top", ""),
        ];
        let p = plan(&[], &ms);
        let mps: Vec<String> = ["/", "/.snapshots", "/mnt/top"].map(String::from).to_vec();
        let lets = p.alias_mount_point_globs(&mps);
        assert_eq!(
            lets,
            [
                "/mnt/top/@/.snapshots",
                "/mnt/top/@/.snapshots/**",
                "/mnt/top/@/mnt/top",
                "/mnt/top/@/mnt/top/**",
            ]
        );
        assert_eq!(p.globs(), ["!/mnt/top/@/**", "!/mnt/top/@/.snapshots/**"]);
        assert_eq!(
            excluded_again(&p.globs(), &lets),
            ["!/mnt/top/@/.snapshots/**"]
        );
        // A shared snapshot's contents below one, and only those.
        let ex: Vec<String> = ["!/a/**", "!/a/b/c/**", "!/a/bc/**", "!/a/b/**"]
            .map(String::from)
            .to_vec();
        let lets: Vec<String> = ["/a/b", "/a/b/**"].map(String::from).to_vec();
        assert_eq!(excluded_again(&ex, &lets), ["!/a/b/c/**", "!/a/b/**"]);
        // A mount point below an alias that a let-through directory puts
        // out again (review of ec7baa39): @alice on /home/alice below
        // @/home on /home, nested in @, all shown again under the top
        // level.  /mnt/top/@/home/alice is @/home's own directory there,
        // with what @/home holds under @alice's mount: it comes through,
        // though @/home's alias, below @'s let-through /home, is left out.
        let ms = vec![
            m("/", "@"),
            m("/home", "@/home"),
            m("/home/alice", "@alice"),
            m("/mnt/top", ""),
        ];
        let p = plan(&[], &ms);
        let mps: Vec<String> = ["/", "/home", "/home/alice", "/mnt/top"]
            .map(String::from)
            .to_vec();
        let mut globs = vec!["**".to_string()];
        globs.extend(p.globs());
        let ordered = let_through_in_order(&globs, p.alias_mount_point_globs(&mps));
        assert_eq!(
            ordered,
            [
                "/mnt/top/@/home",
                "/mnt/top/@/home/**",
                "!/mnt/top/@/home/**",
                "/mnt/top/@/home/alice",
                "/mnt/top/@/home/alice/**",
                "/mnt/top/@/mnt/top",
                "/mnt/top/@/mnt/top/**",
            ]
        );
        globs.extend(ordered);
        // The glob file's rule for these literal globs: the last match
        // decides; `P/**` matches what is below P, not P.
        let kept = |path: &str| -> bool {
            let mut keep = false;
            for g in &globs {
                let (neg, g) = g
                    .strip_prefix('!')
                    .map_or((false, g.as_str()), |g| (true, g));
                let hit = g == "**"
                    || g == path
                    || g.strip_suffix("/**")
                        .is_some_and(|d| path.starts_with(&format!("{d}/")));
                if hit {
                    keep = !neg;
                }
            }
            keep
        };
        for (path, want) in [
            ("/etc", true),
            ("/mnt/top/@", true),
            ("/mnt/top/@/etc", false),
            ("/mnt/top/@/home", true),
            ("/mnt/top/@/home/bob", false),
            ("/mnt/top/@/home/alice", true),
            ("/mnt/top/@/home/alice/x", true),
            ("/mnt/top/@/mnt/top", true),
            ("/mnt/top/@alice", true),
            ("/mnt/top/@alice/x", false),
        ] {
            assert_eq!(kept(path), want, "{path}");
        }
    }

    #[test]
    fn aliases_and_covered_paths() {
        // The top level mounted too: every mounted subvolume shows again
        // under it.
        let ms = vec![m("/", "@"), m("/home", "@home"), m("/mnt/top", "")];
        assert_eq!(
            aliases(&ms, &[]),
            vec!["/mnt/top/@".to_string(), "/mnt/top/@home".into()]
        );
        // Nested and mounted where it is: no alias.
        assert!(aliases(&[m("/", "@"), m("/var", "@/var")], &[]).is_empty());
        assert_eq!(
            backup_path(&[m("/", "@"), m("/var", "@/var")], &[], "@/var/lib/x"),
            Some("/var/lib/x".into())
        );
        assert_eq!(
            backup_path(&[m("/", "@"), m("/var", "@/var")], &[], "@other"),
            None
        );
    }

    /// The microos guest's (docs/design/aeon.md, "What M1 found"): / is
    /// slot 2, the default; each slot has its /etc nested in it, 2's a
    /// snapshot of 1's, made after @/var's and the other subvolumes.
    fn microos(extra: &[Sub]) -> Vec<Sub> {
        let mut v = vec![
            sub("@", 256, "u256", None, false),
            sub("@/.snapshots", 257, "u257", None, false),
            sub("@/.snapshots/1/snapshot", 258, "u258", None, true),
            sub("@/home", 259, "u259", None, false),
            sub("@/var", 263, "u263", None, false),
            sub("@/boot/writable", 264, "u264", None, false),
            sub("@/.snapshots/1/snapshot/etc", 268, "u268", None, false),
            sub("@/.snapshots/2/snapshot", 269, "u269", Some("u258"), true),
            sub(
                "@/.snapshots/2/snapshot/etc",
                270,
                "u270",
                Some("u268"),
                false,
            ),
            sub("@/var/lib/machines", 272, "u272", None, false),
        ];
        // gen as on the guest: 1 written last at 29, its /etc at 45, 2 at 47,
        // 2's /etc (the live one) after everything.
        for (id, generation) in [(258, 29), (268, 45), (269, 47), (270, 87)] {
            v.iter_mut().find(|s| s.id == Some(id)).unwrap().generation = Some(generation);
        }
        v.extend_from_slice(extra);
        v
    }

    fn microos_mounts(root: &str) -> Vec<Mount> {
        vec![
            m("/", root),
            m("/.snapshots", "@/.snapshots"),
            m("/home", "@/home"),
            m("/var", "@/var"),
            m("/boot/writable", "@/boot/writable"),
        ]
    }

    #[test]
    fn slot_children() {
        assert_eq!(
            slot_child("@/.snapshots/1/snapshot/etc"),
            Some(("@/.snapshots/1/snapshot", "etc"))
        );
        assert_eq!(
            slot_child("@/.snapshots/12/snapshot/var/lib/x"),
            Some(("@/.snapshots/12/snapshot", "var/lib/x"))
        );
        assert_eq!(
            slot_child("@/home/.snapshots/3/snapshot/etc"),
            Some(("@/home/.snapshots/3/snapshot", "etc"))
        );
        for p in [
            "@/.snapshots/1/snapshot",
            "@/.snapshots/x/snapshot/etc",
            "@/snapshot/etc",
            "@/var/lib/machines",
            "@/.snapshots/1/snapshots/etc",
        ] {
            assert_eq!(slot_child(p), None, "{p}");
        }
    }

    /// Slot 1 is shared, made from the live root (2) with its /etc as a
    /// child, a snapshot of the live /etc; 2's /etc is made by format.
    /// Both get new IDs: @/var/lib/machines (272) is made first.
    #[test]
    fn microos_nested_etc() {
        let p = plan(&microos(&[]), &microos_mounts("@/.snapshots/2/snapshot"));
        assert_eq!(p.aliases, vec!["/.snapshots/2/snapshot".to_string()]);
        assert_eq!(p.shared.len(), 1, "{p:?}");
        let s = &p.shared[0];
        assert_eq!(
            (
                s.path.as_str(),
                s.backup.as_str(),
                s.base.as_str(),
                s.new_id,
                s.readonly
            ),
            (
                "@/.snapshots/1/snapshot",
                "/.snapshots/1/snapshot",
                "@/.snapshots/2/snapshot",
                273,
                true
            )
        );
        assert_eq!(
            s.clone_from,
            Some(("/".into(), "@/.snapshots/2/snapshot".into()))
        );
        assert_eq!(
            s.children,
            vec![Child {
                path: "@/.snapshots/1/snapshot/etc".into(),
                rest: "etc".into(),
                id: Some(268),
                new_id: 274,
                base: Some("@/.snapshots/2/snapshot/etc".into()),
                readonly: false
            }]
        );
        assert!(
            p.is_shared("@/.snapshots/1/snapshot/etc")
                && !p.is_shared("@/.snapshots/2/snapshot/etc")
                && !p.is_shared("@/.snapshots/2/snapshot")
        );
        assert_eq!(
            (p.new_id_of(258), p.new_id_of(268), p.new_id_of(269)),
            (Some(273), Some(274), None)
        );
        assert_eq!(p.new_id_of_path("@/.snapshots/1/snapshot/etc"), Some(274));
        // The child's contents are the slot's backup path's: one glob.
        assert_eq!(
            p.globs(),
            vec![
                "!/.snapshots/2/snapshot/**".to_string(),
                "!/.snapshots/1/snapshot/**".into()
            ]
        );
        assert_eq!(p.notes.len(), 2, "{:?}", p.notes);
        assert!(
            p.notes[0].starts_with("@/.snapshots/1/snapshot: ID 258 on the source, 273 here"),
            "{:?}",
            p.notes
        );
        assert!(
            p.notes[1].starts_with("@/.snapshots/1/snapshot/etc: ID 268 on the source, 274 here"),
            "{:?}",
            p.notes
        );
    }

    /// A pending update: slot 3 is the default, not booted (load mounts the
    /// booted slot, 2, at / to restore the backup's /).  3 is shared, made
    /// from 1 (its family's earlier member), its /etc from 1's /etc, the
    /// child made just before; and a slot whose /etc is mounted elsewhere
    /// falls back to a full copy.
    #[test]
    fn microos_pending_update() {
        let three = [
            sub("@/.snapshots/3/snapshot", 275, "u275", Some("u269"), true),
            sub(
                "@/.snapshots/3/snapshot/etc",
                276,
                "u276",
                Some("u270"),
                false,
            ),
        ];
        let p = plan(&microos(&three), &microos_mounts("@/.snapshots/2/snapshot"));
        let got: Vec<(&str, &str, u64, Vec<(&str, Option<&str>, u64)>)> = p
            .shared
            .iter()
            .map(|s| {
                (
                    s.path.as_str(),
                    s.base.as_str(),
                    s.new_id,
                    s.children
                        .iter()
                        .map(|c| (c.path.as_str(), c.base.as_deref(), c.new_id))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "@/.snapshots/1/snapshot",
                    "@/.snapshots/2/snapshot",
                    273,
                    vec![(
                        "@/.snapshots/1/snapshot/etc",
                        Some("@/.snapshots/2/snapshot/etc"),
                        274
                    )]
                ),
                (
                    "@/.snapshots/3/snapshot",
                    "@/.snapshots/1/snapshot",
                    275,
                    vec![(
                        "@/.snapshots/3/snapshot/etc",
                        Some("@/.snapshots/1/snapshot/etc"),
                        276
                    )]
                ),
            ]
        );
        // The newest first: 1's /etc is made from 3's.
        let ms = microos_mounts("@/.snapshots/2/snapshot");
        let [s1, s2, s3] = [1, 2, 3].map(|n| format!("@/.snapshots/{n}/snapshot"));
        assert_eq!(
            newest(&microos(&three), &ms),
            made(&[(&s3, &s2, 275), (&s1, &s3, 277)])
        );
        let order: (LiveRule<'_>, bool) = (&|_, _| false, true);
        let p = plan_among(&microos(&three), &ms, &[], &BTreeSet::new(), order);
        let etc = p.shared.iter().map(|x| &x.children[0]);
        let etc: Vec<_> = etc.map(|c| (c.base.clone().unwrap(), c.new_id)).collect();
        assert_eq!(
            etc,
            [(format!("{s2}/etc"), 276), (format!("{s3}/etc"), 278)]
        );
        // 3's /etc mounted somewhere: 3 is restored in full.
        let mut ms = microos_mounts("@/.snapshots/2/snapshot");
        ms.push(m("/mnt/etc3", "@/.snapshots/3/snapshot/etc"));
        let p = plan(&microos(&three), &ms);
        assert!(
            p.get("@/.snapshots/3/snapshot").is_none()
                && p.get("@/.snapshots/1/snapshot").is_some()
        );
        assert!(p.notes.iter().any(|n| n == "@/.snapshots/3/snapshot: @/.snapshots/3/snapshot/etc is nested in it, so it is restored as a full copy, not as a snapshot sharing its extents"), "{:?}", p.notes);
    }

    /// A slot that is made from its writable copy, which has no /etc of its own, still
    /// has its /etc from another slot's.
    #[test]
    fn a_slots_etc_where_its_copy_has_none() {
        let subs = microos(&[sub("@test", 280, "t", Some("u258"), false)]);
        let mut ms = microos_mounts("@/.snapshots/2/snapshot");
        ms.push(m("/mnt/top", ""));
        let p = plan_among(
            &subs,
            &ms,
            &[],
            &BTreeSet::new(),
            (&|p, _| p == "@test", false),
        );
        let s = p.get("@/.snapshots/1/snapshot").unwrap();
        let etc = s.children[0].base.as_deref();
        assert_eq!(
            (&*s.base, etc),
            ("@test", Some("@/.snapshots/2/snapshot/etc")),
            "{p:?}"
        );
    }

    /// A child keeps the source's ID where the IDs below it are free.
    #[test]
    fn a_child_keeps_its_id() {
        let subs = vec![
            sub("@", 256, "a", None, false),
            sub("@/.snapshots", 257, "b", None, false),
            sub("@/.snapshots/1/snapshot", 258, "c", None, false),
            sub("@/.snapshots/2/snapshot", 260, "d", Some("c"), true),
            sub("@/.snapshots/2/snapshot/etc", 263, "e", None, false),
        ];
        let p = plan(
            &subs,
            &[
                m("/", "@/.snapshots/1/snapshot"),
                m("/.snapshots", "@/.snapshots"),
            ],
        );
        let s = p.get("@/.snapshots/2/snapshot").unwrap();
        assert_eq!(s.new_id, 260);
        assert_eq!((s.children[0].new_id, &s.children[0].base), (263, &None));
        assert!(p.notes.is_empty(), "{:?}", p.notes);
    }

    #[test]
    fn snapper_slots() {
        assert_eq!(
            snapper_slot("@/.snapshots/12/snapshot"),
            Some(("@/.snapshots", 12))
        );
        assert_eq!(
            snapper_slot(".snapshots/1/snapshot"),
            Some((".snapshots", 1))
        );
        assert_eq!(snapper_slot("@/.snapshots/x/snapshot"), None);
        assert_eq!(snapper_slot("@/snaps/1/snapshot"), None);
        assert!(is_snappers("@snapshots/1/snapshot"));
        assert!(!is_snappers("@/x/snapshot") && !is_snappers("@/1/snapshots"));
    }

    /// A nested subvolume that another subvolume is mounted over (or
    /// above) isn't in the backup: the backup's path holds the covering
    /// mount's files, which a shared snapshot must never be made exact from.
    #[test]
    fn mutation_a_covered_subvolume_has_no_backup_path() {
        let ms = [m("/", "@"), m("/.snapshots", "@snaps")];
        for p in ["@/.snapshots", "@/.snapshots/1/snapshot"] {
            assert_eq!(backup_path(&ms, &[], p), None, "{p}");
        }
        // A leftover of snapper's default layout under the covering mount:
        // not shared, whatever the backup has at that path.
        let subs = [
            sub("@", 256, "a", None, false),
            sub("@snaps", 257, "b", None, false),
            sub("@/.snapshots/1/snapshot", 258, "c", Some("a"), true),
        ];
        let p = plan(&subs, &ms);
        assert!(p.shared.is_empty(), "{p:?}");
    }

    /// A slot's nested subvolumes are made parents first, whatever their
    /// IDs: making a parent removes what is at its place, and would take a
    /// child made before it with it.
    #[test]
    fn mutation_a_slots_nested_subvolumes_are_made_parents_first() {
        let subs = [
            sub("@", 256, "a", None, false),
            sub("@/.snapshots", 257, "b", None, false),
            sub("@/.snapshots/1/snapshot", 258, "c", None, false),
            sub("@/.snapshots/2/snapshot", 269, "d", Some("c"), true),
            sub("@/.snapshots/2/snapshot/etc", 300, "e", None, false),
            sub("@/.snapshots/2/snapshot/etc/inner", 280, "f", None, false),
        ];
        let p = plan(
            &subs,
            &[
                m("/", "@/.snapshots/1/snapshot"),
                m("/.snapshots", "@/.snapshots"),
            ],
        );
        let s = p.get("@/.snapshots/2/snapshot").unwrap();
        let order: Vec<&str> = s.children.iter().map(|c| c.rest.as_str()).collect();
        assert_eq!(order, ["etc", "etc/inner"]);
    }

    /// Audit meta-1: a subvolume shows again where no mount of any
    /// filesystem covers it.  The top level at /, `home` mounted at
    /// /mnt/oldhome: /home is its alias, unless another filesystem was
    /// mounted at /home (or above it, below /), where the backup holds that
    /// one's files.  One mounted below the alias, or a subvolume of this
    /// filesystem mounted there, is let through again after `!/home/**`.
    #[test]
    fn another_mount_on_or_below_an_alias() {
        let subs = [sub("home", 256, "u256", None, false), sub("data", 257, "u257", None, false)];
        let ms = [m("/", ""), m("/mnt/oldhome", "home")];
        let others = |o: &[&str]| -> Vec<String> { o.iter().map(|x| x.to_string()).collect() };
        // Nothing else: /home is the alias.
        let p = plan_among(&subs, &ms, &[], &BTreeSet::new(), (&|_, _| false, false));
        assert_eq!(p.aliases, ["/home"]);
        assert_eq!(p.globs(), ["!/home/**"]);
        assert!(!p.lets_through());
        // An ext4 at /home: no alias, nothing left out.
        for o in [others(&["/", "/home", "/mnt/oldhome"]), others(&["/home"])] {
            let p = plan_among(&subs, &ms, &o, &BTreeSet::new(), (&|_, _| false, false));
            assert!(p.aliases.is_empty(), "{o:?}: {:?}", p.aliases);
            assert!(p.globs().is_empty(), "{o:?}");
        }
        // Above it: the same.
        assert!(aliases(&[m("/", ""), m("/mnt/oldhome", "srv/home")], &others(&["/srv"])).is_empty());
        // Below it: the alias stays, the mount point is let through, the
        // later glob winning.
        let p = plan_among(
            &subs,
            &ms,
            &others(&["/home/data"]),
            &BTreeSet::new(),
            (&|_, _| false, false),
        );
        assert_eq!(p.aliases, ["/home"]);
        assert_eq!(p.globs(), ["!/home/**", "/home/data/**", "/home/data"]);
        assert!(p.lets_through());
        // A subvolume of this filesystem mounted below the alias: the same.
        let ms2 = [m("/", ""), m("/mnt/oldhome", "home"), m("/home/data", "data")];
        let p = plan_among(&subs, &ms2, &[], &BTreeSet::new(), (&|_, _| false, false));
        assert_eq!(p.aliases, ["/data", "/home"]);
        assert_eq!(
            p.globs(),
            ["!/data/**", "!/home/**", "/home/data/**", "/home/data"]
        );
        // A glob metacharacter is escaped in the let-through as well.
        assert_eq!(
            alias_globs("/home", &others(&["/home/a[1]", "/homes", "/home"])),
            ["!/home/**", "/home/a\\[1\\]/**", "/home/a\\[1\\]"]
        );
        // A covered unmounted subvolume has no backup path.
        assert_eq!(backup_path(&ms, &[], "srv/x"), Some("/srv/x".into()));
        assert_eq!(backup_path(&ms, &others(&["/srv"]), "srv/x"), None);
    }

    /// The mount points the backup read: `storage.backup_sources`' paths,
    /// else fstab's but for swap, noauto and bind lines.
    #[test]
    fn backup_mount_points_of_a_layout() {
        let fstab = r#"[{"file": "/", "type": "btrfs", "options": "defaults"},
            {"file": "/home", "type": "ext4", "options": "defaults"},
            {"file": "none", "type": "swap", "options": "sw"},
            {"file": "/swap", "type": "swap", "options": "sw"},
            {"file": "/mnt/usb", "type": "ext4", "options": "noauto,user"},
            {"file": "/srv/www", "type": "none", "options": "bind"},
            {"file": "/srv/r", "type": "none", "options": "rw,rbind"}]"#;
        let v = crate::json::parse(&format!(r#"{{"storage": {{"fstab": {fstab}}}}}"#)).unwrap();
        assert_eq!(backup_mount_points(&v), ["/", "/home"]);
        let v = crate::json::parse(&format!(
            r#"{{"storage": {{"fstab": {fstab}, "backup_sources": [{{"path": "/", "from": "/"}}, {{"path": "/data", "from": "/data"}}]}}}}"#
        ))
        .unwrap();
        assert_eq!(backup_mount_points(&v), ["/", "/data"]);
    }
}
