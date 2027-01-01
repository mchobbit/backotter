//! What's mounted and how the system means to mount it: /proc/self/mountinfo,
//! /proc/swaps, /etc/fstab, /etc/crypttab, /etc/conf.d/dmcrypt and
//! /etc/mdadm/mdadm.conf.

use crate::json::{Obj, Value};

/// Undoes the kernel's and fstab's octal escapes (\040 for a space).  What
/// isn't a whole one, or is more than a byte (\400), stays as it is.
pub fn unescape(s: &str) -> String {
    // autorewritten
    // Hardly any path has one.
    if !s.contains('\\') {
        return s.to_string();
    }
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    loop {
        let (byte, after) = match rest {
            [
                b'\\',
                a @ b'0'..=b'3',
                b @ b'0'..=b'7',
                c @ b'0'..=b'7',
                after @ ..,
            ] => ((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'), after),
            [byte, after @ ..] => (*byte, after),
            [] => break,
        };
        out.push(byte);
        rest = after;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The options in OPTS, fstab's without their escapes, as mount splits them: a
/// comma in quotes is part of its option.  Apart, one whose quote isn't closed,
/// with all that is after it: to mount it is none.
pub(crate) fn split_options(opts: &str) -> (Vec<&str>, Option<&str>) {
    let mut quoted = false;
    let ends_option = |c: char| {
        quoted ^= c == '"';
        c == ',' && !quoted
    };
    let mut all: Vec<&str> = opts.split(ends_option).collect();
    let open = if quoted { all.pop() } else { None };
    (all, open)
}

/// The value of the option K (`subvol=`) in OPTS, as `split_options` takes them:
/// the last one's, without the quotes that it may be in.
pub(crate) fn last_value<'a>(opts: &'a str, k: &str) -> Option<&'a str> {
    let (all, _) = split_options(opts);
    let value = all.iter().rev().find_map(|o| o.strip_prefix(k))?;
    let unquoted = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
    Some(unquoted.unwrap_or(value))
}

/// The subvolume in OPTS, a btrfs mount's options as the kernel has them, with
/// its escapes: that is the last of them, and older kernels escape no comma in
/// it, so it is all the rest.
pub(crate) fn kernel_subvol(opts: &str) -> Option<&str> {
    opts.strip_prefix("subvol=")
        .or_else(|| opts.split_once(",subvol=").map(|(_, subvol)| subvol))
}

/// A subvolume as the kernel writes it, and with it `storage.mounts`,
/// `storage.backup_sources` and `storage.btrfs`' `mounted_subvolumes`, without
/// its slashes and escapes.
pub(crate) fn bare(subvol: &str) -> String {
    unescape(subvol).trim_matches('/').to_string()
}

/// A mount point as the kernel names it (mountinfo): what is mounted at
/// `/home/`, `//home` or `/./home` is at /home.  What isn't a path (`none`)
/// stays, and so does a `..`.
pub fn mount_point(path: &str) -> String {
    if !path.starts_with('/') {
        return path.to_string();
    }
    let names: Vec<&str> = path
        .split('/')
        .filter(|name| !matches!(*name, "" | "."))
        .collect();
    format!("/{}", names.join("/"))
}

/// Whether PATH is strictly below the directory DIR, as they are written: an
/// end slash isn't taken off.
pub(crate) fn below(dir: &str, path: &str) -> bool {
    (dir == "/" && path != "/")
        || path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// A line of /proc/self/mountinfo.  Other systems' lists have no mount IDs:
/// there `id` and `parent` are 0.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mount {
    pub id: u32,
    pub parent: u32,
    pub devno: String,
    /// The directory of the filesystem that is mounted (findmnt's FSROOT).
    pub root: String,
    pub target: String,
    pub options: String,
    pub fstype: String,
    pub source: String,
    pub super_options: String,
}

/// `/proc/self/mountinfo` (`proc_pid_mountinfo(5)`), less the lines that aren't
/// whole.
pub fn parse_mountinfo(text: &str) -> Vec<Mount> {
    text.lines().filter_map(mount_of).collect()
}

fn mount_of(line: &str) -> Option<Mount> {
    // autorewritten
    // Only one space ends a field: the source can be empty.
    let f: Vec<&str> = line.split(' ').collect();
    // After the options come any number of optional fields (`shared:1`), and
    // a lone `-` ends them.
    let dash = f.iter().position(|x| *x == "-")?;
    let (&[id, parent, devno, root, target, options, ..], &[_, fstype, source, ..]) =
        f.split_at(dash)
    else {
        return None;
    };
    Some(Mount {
        id: id.parse().ok()?,
        parent: parent.parse().ok()?,
        devno: devno.to_string(),
        root: unescape(root),
        target: unescape(target),
        options: options.to_string(),
        fstype: fstype.to_string(),
        source: unescape(source),
        super_options: f.get(dash + 3).copied().unwrap_or_default().to_string(),
    })
}

/// Virtual filesystems that say nothing about the disk layout.
///
/// erofs isn't here: an erofs view, KDE Linux's or GNOME OS's /usr, is left out
/// by `report::erofs_view`, which sees the device or image file under it; an
/// erofs on a plain partition stays a layout mount.
pub(crate) const PSEUDO: &[&str] = &[
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "tmpfs",
    "securityfs",
    "cgroup",
    "cgroup2",
    "pstore",
    "efivarfs",
    "bpf",
    "debugfs",
    "tracefs",
    "configfs",
    "fusectl",
    "mqueue",
    "hugetlbfs",
    "autofs",
    "binfmt_misc",
    "rpc_pipefs",
    "nsfs",
    "ramfs",
    "selinuxfs",
    "fuse.gvfsd-fuse",
    "fuse.portal",
    "nfsd",
    "overlay",
    "squashfs",
    "fuse.lxcfs",
];

/// Whether M is part of the disk layout: neither a virtual filesystem nor
/// Proxmox VE's own.
pub fn is_layout_mount(m: &Mount) -> bool {
    !PSEUDO.contains(&m.fstype.as_str()) && !is_pmxcfs(m)
}

/// Proxmox VE's cluster file system, pmxcfs: a FUSE view (`/dev/fuse on
/// /etc/pve type fuse`) of /var/lib/pve-cluster/config.db, which is a file
/// on `/` and comes back with it.  Only that mount: another plain `fuse`
/// mount is taken as one of the layout's.
pub fn is_pmxcfs(m: &Mount) -> bool {
    m.fstype == "fuse" && m.target == "/etc/pve"
}

/// Whether ROOT (a mount's FSROOT) is a strict subdirectory of ANC.
fn strictly_under(root: &str, anc: &str) -> bool {
    below(anc.trim_end_matches('/'), root.trim_end_matches('/'))
}

/// The mount M is an alias of, if any: another of MOUNTS of the same
/// filesystem whose FSROOT is a parent directory of M's, so M's files are
/// already in it (ostree's /etc, a bind of /root/ostree/deploy/S/deploy/C.N/etc
/// beside /sysroot's /root; its stateroot var; any bind of a directory).
/// Of several, the deepest, and of equally deep ones the first.  A btrfs
/// subvolume's own root is never an alias, though the top level (FSROOT /) is
/// mounted too: it's another subvolume, not a directory of one.
pub fn alias_of<'a>(m: &Mount, mounts: &[&'a Mount]) -> Option<&'a Mount> {
    // autorewritten
    let btrfs = m.fstype == "btrfs";
    if btrfs && m.is_subvolume_root() {
        return None;
    }
    mounts
        .iter()
        .copied()
        // Another is one with another ID: in a list without them none is.
        .filter(|o| o.id != m.id && o.devno == m.devno && o.fstype == m.fstype)
        .filter(|o| strictly_under(&m.root, &o.root))
        .filter(|o| !btrfs || o.is_subvolume_root())
        .min_by_key(|o| std::cmp::Reverse(o.root.len()))
}

impl Mount {
    /// The btrfs subvolume (subvol=) of a btrfs mount, as the kernel writes it
    /// (`bare`).
    pub fn btrfs_subvol(&self) -> Option<String> {
        kernel_subvol(&self.super_options).map(str::to_string)
    }

    /// Whether a btrfs mount shows a subvolume's own root (FSROOT is its
    /// subvol=), not a directory inside it.  A mount without subvol= (older
    /// kernels) counts as one.
    pub fn is_subvolume_root(&self) -> bool {
        // `root` has no escapes left for `bare` to undo.
        kernel_subvol(&self.super_options)
            .is_none_or(|subvol| bare(subvol) == self.root.trim_matches('/'))
    }

    /// Whether it is a union in user space of several directories.
    pub(crate) fn is_union(&self) -> bool {
        source_dirs(&self.fstype, &self.source).len() > 1
    }

    /// The directories this mount is a view of: an overlay's layers, or what
    /// another filesystem has as its source (`source_dirs`).
    fn views(&self) -> Vec<String> {
        // autorewritten
        if self.fstype != "overlay" {
            let dirs = source_dirs(&self.fstype, &self.source);
            return dirs.into_iter().map(str::to_string).collect();
        }
        let options = self.super_options.split(',');
        let mut layers = Vec::new();
        for (name, value) in options.filter_map(|o| o.split_once('=')) {
            match name {
                "lowerdir" => layers.extend(lower_dirs(&unescape(value))),
                "lowerdir+" | "upperdir" => layers.push(unescape(value)),
                _ => {}
            }
        }
        layers
    }

    /// Whether this mount is a view of what its mount point showed before:
    /// an overlay with that directory as a layer (systemd-sysext's over a
    /// /usr of its own), or a filesystem whose source that directory is.
    fn views_its_place(&self) -> bool {
        let at = self.target.trim_end_matches('/');
        self.views().iter().any(|d| d.trim_end_matches('/') == at)
    }

    /// Whether it is a view of the directory AT or of one below it: an
    /// overlay over /srv whose layers are /srv/base and /srv/up.
    pub(crate) fn views_in(&self, at: &str) -> bool {
        self.views().iter().any(|d| d == at || below(at, d))
    }

    /// The mount as layout.json has it.  DEVICE is the one that it is on;
    /// USAGE is the filesystem's size, what is free, and what of that is for
    /// ordinary users.
    pub fn to_json(&self, device: Option<&str>, usage: Option<(u64, u64, u64)>) -> Value {
        // autorewritten
        let mut o = Obj::new()
            .set("target", self.target.as_str())
            .set("source", self.source.as_str())
            .set("fstype", self.fstype.as_str())
            .set("devno", self.devno.as_str())
            .set("device", device)
            .set("root", self.root.as_str())
            .set("options", self.options.as_str())
            .set("super_options", self.super_options.as_str());
        if let Some((total, free, available)) = usage {
            o.put("size_bytes", total);
            o.put("used_bytes", total.saturating_sub(free));
            o.put("available_bytes", available);
        }
        o.build()
    }
}

/// The directories that SOURCE, of a mount of the type FSTYPE, names: the one
/// that it shows (ecryptfs, bindfs), or the several of a union in user space,
/// each with its whole path (`/a:/b`, as mergerfs has it with fsname=, or
/// `/a;/b`, mhddfs).  A union's whole source comes first, as it could be one
/// directory's name too.  By itself mergerfs leaves out what they all begin
/// with, and so names none.
pub(crate) fn source_dirs<'a>(fstype: &str, source: &'a str) -> Vec<&'a str> {
    // autorewritten
    let is_dir = |d: &str| d.starts_with('/') && !d.starts_with("/dev/");
    if !is_dir(source) {
        return vec![];
    }
    let mut dirs = vec![source];
    if fstype == "fuse" || fstype.starts_with("fuse.") {
        let branches: Vec<&str> = source.split([':', ';', ',']).collect();
        if branches.len() > 1 && branches.iter().all(|b| is_dir(b)) {
            dirs.extend(branches);
        }
    }
    dirs
}

/// The directories of an overlay's lowerdir=, a colon in one of them
/// written `\:`.
fn lower_dirs(list: &str) -> Vec<String> {
    // autorewritten
    let mut dirs = Vec::new();
    let mut dir = String::new();
    let mut chars = list.chars();
    while let Some(c) = chars.next() {
        match c {
            ':' => dirs.push(std::mem::take(&mut dir)),
            '\\' => dir.extend(chars.next()),
            _ => dir.push(c),
        }
    }
    dirs.push(dir);
    dirs
}

// The loops here that go from mount to mount are bounded by the list's length:
// in a list whose parents go round in a circle they'd never end.

/// The mount that hides M, one of ALL (/proc/self/mountinfo's list), at its
/// mount point: another mount is stacked on it there, or the mount it is
/// on is hidden, or another mount on that one covers a directory on the way
/// to M (`proc_pid_mountinfo(5)`: the topmost of the mounts stacked at a place
/// is the one that is no other's parent there, reachable only if the mount
/// above its place is).  Of several, the one a look-up of the path meets
/// first, on top of its stack.  None where M can be reached: where the list
/// has no mount IDs (0: the BSDs' and illumos' lists) it always can, and so
/// can a mount whose parent isn't listed (the namespace's root).
pub fn covered_by<'a>(all: &'a [Mount], m: &Mount) -> Option<&'a Mount> {
    // autorewritten
    let mut cover = None;
    let mut m = m;
    // From M down to the root.  A look-up comes the other way, so what is
    // found later is met earlier, and takes the place of what was found.
    for _ in 0..=all.len() {
        if m.id == 0 {
            break;
        }
        cover = stacked_on(all, m).map(|n| top(all, n)).or(cover);
        let Some(on) = under_stack(all, m) else {
            break;
        };
        cover = first_met(all, on, |dir| below(dir, &m.target)).or(cover);
        m = on;
    }
    cover
}

/// The mount of ALL that has M's mount point as a directory of its own: the
/// parent of the bottom one of the stack that M is in.
fn under_stack<'a>(all: &'a [Mount], m: &Mount) -> Option<&'a Mount> {
    // autorewritten
    let mut bottom = m;
    for _ in 0..=all.len() {
        let parent = all
            .iter()
            .find(|p| p.id == bottom.parent && p.id != bottom.id)?;
        if parent.target != m.target {
            return Some(parent);
        }
        bottom = parent;
    }
    None
}

/// What a look-up meets first after the mount ON: of the mounts of ALL that are
/// on that one, at a directory on the way, the one nearest the root (the first
/// of equals), on top of its stack.
fn first_met<'a>(
    all: &'a [Mount],
    on: &Mount,
    on_the_way: impl Fn(&str) -> bool,
) -> Option<&'a Mount> {
    all.iter()
        .filter(|n| n.parent == on.id && n.target != on.target && on_the_way(&n.target))
        .min_by_key(|n| n.target.len())
        .map(|n| top(all, n))
}

/// The mount of ALL stacked on M at its place.
fn stacked_on<'a>(all: &'a [Mount], m: &Mount) -> Option<&'a Mount> {
    all.iter()
        .find(|n| n.id != m.id && n.parent == m.id && n.target == m.target)
}

/// The topmost of the mounts of ALL stacked on M at its place; M itself
/// where none is.
fn top<'a>(all: &'a [Mount], m: &'a Mount) -> &'a Mount {
    let mut top = m;
    for _ in 0..all.len() {
        let Some(n) = stacked_on(all, top) else {
            break;
        };
        top = n;
    }
    top
}

/// Whether M, one of ALL, can't be reached at its mount point
/// (`covered_by`).  Another restore's tree mounted over the targets' hides
/// all of theirs (audit exec-2-only).
pub fn hidden(all: &[Mount], m: &Mount) -> bool {
    covered_by(all, m).is_some()
}

/// The mount of ALL that is seen at AT, a mount point.
pub fn seen_at<'a>(all: &'a [Mount], at: &str) -> Option<&'a Mount> {
    all.iter().rev().find(|m| m.target == at && !hidden(all, m))
}

/// Whether V, a mount of ALL that can be reached, shows all that M does:
/// the same filesystem, from the same directory (FSROOT) or one above it
/// (a btrfs's top level, or a parent subvolume, shows the subvolume too).
/// Asked in its turn is what is mounted over that directory on V (a bind of
/// the directory on itself shows it still), and what V is a view of
/// (`Mount::views_its_place`).
pub fn shows(all: &[Mount], v: &Mount, m: &Mount) -> bool {
    // autorewritten
    let mut v = v;
    for _ in 0..=all.len() {
        let next = if let Some(place) = place_on(v, m) {
            match first_met(all, v, |dir| dir == place || below(dir, &place)) {
                // (Without mount IDs none is known to be over it.)
                Some(over) if v.id != 0 => Some(over),
                _ => return true,
            }
        } else if v.views_its_place() {
            all.iter()
                .find(|u| u.id == v.parent && u.id != v.id && u.target == v.target)
        } else {
            None
        };
        let Some(next) = next else {
            return false;
        };
        v = next;
    }
    false
}

/// Where V has the directory that M shows, if that is one of V's filesystem
/// and in what V shows of it, whatever is mounted over it there.
fn place_on(v: &Mount, m: &Mount) -> Option<String> {
    if v.devno != m.devno || v.fstype != m.fstype {
        return None;
    }
    let (shown, wanted) = (v.root.trim_end_matches('/'), m.root.trim_end_matches('/'));
    let inside = wanted.strip_prefix(shown)?;
    (inside.is_empty() || inside.starts_with('/'))
        .then(|| format!("{}{inside}", v.target.trim_end_matches('/')))
}

/// What a dump doesn't say without the fstab (`Sys::read_or_warn`).
pub const FSTAB_SAYS: &str = "which file systems the system mounts when it starts";

#[derive(Debug, Clone, PartialEq)]
pub struct FstabEntry {
    pub spec: String,
    pub file: String,
    pub vfstype: String,
    pub options: String,
    pub freq: u32,
    pub passno: u32,
}

/// The fields of each line of TEXT, fstab or crypttab, that isn't a comment (of
/// a blank one, none).
/// White space is ASCII's, as for libmount and getmntent (spaces and tabs;
/// a CR is taken too): a no-break or ideographic space is a character of
/// the label or mount point it is in (audit r2names-1).
fn fields_by_line(text: &str) -> impl Iterator<Item = impl Iterator<Item = &str>> {
    text.lines()
        .map(str::trim_ascii_start)
        .filter(|line| !line.starts_with('#'))
        .map(str::split_ascii_whitespace)
}

/// fstab(5): six fields separated by white space (`fields_by_line`), the last
/// two optional, and the options too.  The mount point is the kernel's
/// (`mount_point`), however the line writes it.
pub fn parse_fstab(text: &str) -> Vec<FstabEntry> {
    // autorewritten
    let number = |field: Option<&str>| field.and_then(|n| n.parse().ok()).unwrap_or(0);
    fields_by_line(text)
        .filter_map(|mut fields| {
            Some(FstabEntry {
                spec: unescape(fields.next()?),
                file: mount_point(&unescape(fields.next()?)),
                vfstype: fields.next()?.to_string(),
                options: fields.next().unwrap_or("defaults").to_string(),
                freq: number(fields.next()),
                passno: number(fields.next()),
            })
        })
        .collect()
}

/// The BSDs' `mount -p`, whose lines look like fstab's but have names as they
/// are, their spaces too: a tab or tabs come after a name (or type or options),
/// and one space where it has 24 characters or more (for options: 8), so that
/// the next column stands in line.  A mount point starts with `/`.  A line that
/// isn't so is read as fstab's (`parse_fstab`).
pub fn parse_mount_p(text: &str) -> Vec<FstabEntry> {
    text.lines().flat_map(|l| mount_p_line(l).map_or_else(|| parse_fstab(l), |e| vec![e])).collect()
}

/// One line of `mount -p`, if it is one with a space in a name.
fn mount_p_line(line: &str) -> Option<FstabEntry> {
    if line.split_ascii_whitespace().count() <= 6 {
        return None; // No more words than columns.
    }
    let first = line.find('\t')?;
    let (spec, rest) = if first < 24 {
        (&line[..first], &line[first..])
    } else {
        let at = line.find(" /").filter(|at| *at >= 24)?;
        (&line[..at], &line[at + 1..])
    };
    let rest = rest.trim_start_matches('\t');
    let tab = rest.find('\t')?;
    // (A short mount point ends at the tab; a long one is before a space, the
    // type and the tab.)
    let (file, rest) = if tab < 24 { (&rest[..tab], &rest[tab..]) } else { rest[..tab].rsplit_once(' ').map(|(f, _)| (f, &rest[f.len() + 1..]))? };
    let mut f = rest.split_ascii_whitespace();
    let (vfstype, options) = (f.next()?.to_string(), f.next()?.to_string());
    if !file.starts_with('/') {
        return None;
    }
    Some(FstabEntry {
        spec: spec.to_string(),
        file: file.to_string(),
        vfstype,
        options,
        freq: f.next().and_then(|x| x.parse().ok()).unwrap_or(0),
        passno: f.next().and_then(|x| x.parse().ok()).unwrap_or(0),
    })
}

/// Whether autofs alone is mounted at AT in MI: an automount that waits.
pub fn only_autofs(mi: &[Mount], at: &str) -> bool {
    let mut there = mi.iter().filter(|m| m.target == at).peekable();
    there.peek().is_some() && there.all(|m| m.fstype == "autofs")
}

impl FstabEntry {
    /// The mount point, less a slash at its end, of a line that systemd made
    /// an automount of (`x-systemd.automount`), if it waits still in MI.
    pub fn waiting_at(&self, mi: &[Mount]) -> Option<&str> {
        let at = match self.file.as_str() {
            "/" => "/",
            file => file.trim_end_matches('/'),
        };
        let automount = self.options.split(',').any(|o| o == "x-systemd.automount");
        (automount && at.starts_with('/') && only_autofs(mi, at)).then_some(at)
    }

    pub fn to_json(&self, resolves_to: Option<&str>) -> Value {
        // autorewritten
        Obj::new()
            .set("spec", self.spec.as_str())
            .set("file", self.file.as_str())
            .set("type", self.vfstype.as_str())
            .set("options", self.options.as_str())
            .set("freq", self.freq)
            .set("passno", self.passno)
            .set("resolves_to", resolves_to)
            .build()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CrypttabEntry {
    pub name: String,
    pub device: String,
    pub key: String,
    pub options: String,
}

/// crypttab(5): name, device, key file ("none" or "-": ask), options, the last
/// two optional; separated as fstab's (`fields_by_line`).
pub fn parse_crypttab(text: &str) -> Vec<CrypttabEntry> {
    // autorewritten
    fields_by_line(text)
        .filter_map(|mut fields| {
            Some(CrypttabEntry {
                name: fields.next()?.to_string(),
                device: fields.next()?.to_string(),
                key: fields.next().unwrap_or("none").to_string(),
                options: fields.next().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

impl CrypttabEntry {
    /// The key file's path is configuration, not a secret: it's reported, its
    /// contents never are.
    pub fn to_json(&self, resolves_to: Option<&str>) -> Value {
        // autorewritten
        let key_file = match self.key.as_str() {
            "none" | "-" | "" => None,
            path => Some(path),
        };
        let options = self.options.split(',').filter(|o| !o.is_empty());
        Obj::new()
            .set("name", self.name.as_str())
            .set("device", self.device.as_str())
            .set("key_file", key_file)
            .set("options", options.collect::<Vec<_>>())
            .set("resolves_to", resolves_to)
            .build()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Swap {
    pub file: String,
    pub kind: String,
    pub size_kib: u64,
    pub used_kib: u64,
    pub priority: i64,
}

/// One entry of `OpenRC`'s /etc/conf.d/dmcrypt (sys-fs/cryptsetup's
/// `dmcrypt` service, Gentoo's and Alpine's): a `target=` (or `swap=`)
/// line and the settings after it, up to the next one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DmcryptEntry {
    /// The mapping's name (`target=` or `swap=`).
    pub name: String,
    /// `swap=`: dmcrypt runs mkswap on it at every start.
    pub swap: bool,
    /// `source=`: a device, or a blkid tag (`UUID=`, `LABEL=`, ...).
    pub source: Option<String>,
    /// `key=` as written: `PATH`, or `PATH:MODE` (`reg` or `gpg`; dmcrypt
    /// refuses any other).
    pub key: Option<String>,
    /// `header=`: a detached LUKS header file.
    pub header: Option<String>,
    /// `loop_file=`: a file opened through a loop device.
    pub loop_file: Option<String>,
    /// `remdev=`: the removable device `key=`'s path is on (relative to
    /// its root), mounted read-only while the volume opens.
    pub remdev: Option<String>,
    /// `options=`: cryptsetup's own command-line options.
    pub options: Option<String>,
}

/// The settings dmcrypt reads that change nothing about the volumes
/// (timeouts, gpg's options, mount hooks); `OpenRC`'s own `rc_` ones don't
/// either.
const DMCRYPT_OTHER: &[&str] = &[
    "dmcrypt_key_timeout",
    "dmcrypt_max_timeout",
    "dmcrypt_retries",
    "gpg_options",
    "pre_mount",
    "post_mount",
    "wait",
];

/// /etc/conf.d/dmcrypt, read as dmcrypt reads it (one line at a time, a
/// `target=` or `swap=` line starting an entry) but never run: the
/// entries, and the lines that are neither blank, a comment, nor one of
/// the plain settings dmcrypt knows (said, not guessed at).  After a
/// `target=` or `swap=` line that can't be read, the settings of its entry
/// are such lines too, not the entry before's.
pub fn parse_dmcrypt(text: &str) -> (Vec<DmcryptEntry>, Vec<String>) {
    // autorewritten
    let mut entries = Vec::new();
    let mut other = Vec::new();
    let mut unnamed = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if take_setting(line, &mut entries, &mut unnamed).is_none() {
            other.push(line.to_string());
        }
    }
    (entries, other)
}

/// Takes LINE's setting into ENTRIES.  None, and ENTRIES as it was, for a line
/// that isn't a plain setting dmcrypt knows, or is one of an entry before there
/// is any, or of an UNNAMED one: the last `target=` or `swap=` couldn't be read.
fn take_setting(line: &str, entries: &mut Vec<DmcryptEntry>, unnamed: &mut bool) -> Option<()> {
    // autorewritten
    let (name, value) = line.split_once('=')?;
    if !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return None;
    }
    let starts_entry = matches!(name, "target" | "swap");
    if starts_entry {
        *unnamed = true; // Until its value is read.
    }
    // An empty value is as good as none, and undoes an earlier one.
    let value = Some(shell_value(value)?).filter(|v| !v.is_empty());
    if starts_entry {
        *unnamed = false;
        entries.push(DmcryptEntry {
            name: value.unwrap_or_default(),
            swap: name == "swap",
            ..DmcryptEntry::default()
        });
        return Some(());
    }
    let entry = entries.last_mut().filter(|_| !*unnamed);
    let slot = match name {
        "source" => &mut entry?.source,
        "key" => &mut entry?.key,
        "header" => &mut entry?.header,
        "loop_file" => &mut entry?.loop_file,
        "remdev" => &mut entry?.remdev,
        "options" => &mut entry?.options,
        _ if DMCRYPT_OTHER.contains(&name) || name.starts_with("rc_") => return Some(()),
        _ => return None,
    };
    *slot = value;
    Some(())
}

/// A shell word's value: quotes taken off, a trailing comment dropped.  None
/// for what isn't one plain word (`$`, backquotes, an unclosed quote): dmcrypt
/// evals each line, and that is shell this reader won't guess at.
pub(crate) fn shell_value(v: &str) -> Option<String> {
    // autorewritten
    let v = v.trim();
    let quote = v.chars().next().filter(|c| matches!(c, '\'' | '"'));
    let (word, rest) = match quote {
        Some(q) => v[1..].split_once(q)?,
        None => v.split_at(v.find(char::is_whitespace).unwrap_or(v.len())),
    };
    let rest = rest.trim_start();
    let alone = rest.is_empty() || rest.starts_with('#');
    // In single quotes the shell takes every character as it is.
    let plain = quote == Some('\'') || !word.contains(['$', '`', '\\']);
    (alone && plain).then(|| word.to_string())
}

impl DmcryptEntry {
    /// The key file's path and dmcrypt's mode for it, split as dmcrypt
    /// splits `key=` (`mode=${key##*:}`, `key=${key%:*}`): what follows
    /// the last `:` is the mode, `reg` when there's no `:` or nothing
    /// after it.  dmcrypt knows only `reg` and `gpg` (`key_mode_known`);
    /// a key on a removable device is `remdev=`'s, not a mode.
    pub fn key_path_mode(&self) -> Option<(&str, &str)> {
        let key = self.key.as_deref()?;
        Some(match key.rsplit_once(':') {
            None => (key, "reg"),
            Some((path, "")) => (path, "reg"),
            Some(path_mode) => path_mode,
        })
    }

    /// Whether dmcrypt knows `key=`'s mode (no key: nothing to know).
    pub fn key_mode_known(&self) -> bool {
        self.key_path_mode()
            .is_none_or(|(_, mode)| matches!(mode, "reg" | "gpg"))
    }

    /// `key_file` in crypttab's shape: the path of a `reg` key on the
    /// system itself; a gpg key as written (`PATH:gpg`); a key on the
    /// removable device as crypttab's `path:device` (`PATH:REMDEV`); a
    /// mode dmcrypt refuses as written.  Only the first is a file the
    /// restore makes a keyslot of: the others hold a `:`.
    fn crypttab_key(&self) -> Option<String> {
        let (path, mode) = self.key_path_mode()?;
        match (mode, &self.remdev) {
            ("reg" | "gpg", Some(device)) => Some(format!("{path}:{device}")),
            ("reg", None) => Some(path.to_string()),
            _ => self.key.clone(),
        }
    }

    /// The entry as crypttab's are (`name`, `device`, `key_file`,
    /// `options`, `resolves_to`), so load finds it where it finds those
    /// (`Layout::crypttab_entry`), plus dmcrypt's own: `type` (`target` or
    /// `swap`), `key_path` and `key_mode` (`key=` split as dmcrypt splits
    /// it), `key_present` (the key file was there when the dump was made;
    /// none for a removable device's or a mode dmcrypt refuses),
    /// `header`, `loop_file`, `remdev` and `cryptsetup_options`.
    /// `key_file` is `crypttab_key`'s.  `options` is `swap` for a `swap=`
    /// entry, as crypttab's would say.
    pub fn to_json(&self, resolves_to: Option<&str>, key_present: Option<bool>) -> Value {
        // autorewritten
        let (key_path, key_mode) = self.key_path_mode().unzip();
        Obj::new()
            .set("name", self.name.as_str())
            .set("type", if self.swap { "swap" } else { "target" })
            .set("device", self.source.as_deref())
            .set("key_file", self.crypttab_key())
            .set("key_path", key_path)
            .set("key_mode", key_mode)
            .set("key_present", key_present)
            .set("header", self.header.as_deref())
            .set("loop_file", self.loop_file.as_deref())
            .set("remdev", self.remdev.as_deref())
            .set("cryptsetup_options", self.options.as_deref())
            .set("options", if self.swap { vec!["swap"] } else { vec![] })
            .set("resolves_to", resolves_to)
            .build()
    }
}

pub fn parse_swaps(text: &str) -> Vec<Swap> {
    // autoreviewed: original kept
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 5).then(|| Swap {
                file: unescape(f[0]),
                kind: f[1].to_string(),
                size_kib: f[2].parse().unwrap_or(0),
                used_kib: f[3].parse().unwrap_or(0),
                priority: f[4].parse().unwrap_or(0),
            })
        })
        .collect()
}

/// mdadm.conf: its ARRAY lines (device, then key=value words, which may
/// continue on lines starting with white space), plus the other keywords.
pub fn parse_mdadm_conf(text: &str) -> Value {
    // autoreviewed: original kept
    // Join continuation lines first.
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        let l = raw.split('#').next().unwrap_or("");
        if l.trim().is_empty() {
            continue;
        }
        if l.starts_with([' ', '\t']) {
            if let Some(last) = lines.last_mut() {
                last.push(' ');
                last.push_str(l.trim());
                continue;
            }
        }
        lines.push(l.trim().to_string());
    }
    let mut arrays = Vec::new();
    let mut other = Obj::new();
    for l in lines {
        let mut words = l.split_whitespace();
        let Some(kw) = words.next() else { continue };
        if kw.eq_ignore_ascii_case("ARRAY") {
            let mut a = Obj::new();
            for w in words {
                match w.split_once('=') {
                    Some((k, v)) => a.put(&k.to_ascii_lowercase(), v),
                    None => a.put("device", w),
                }
            }
            arrays.push(a.build());
        } else {
            other.put(
                &kw.to_ascii_lowercase(),
                words.collect::<Vec<_>>().join(" "),
            );
        }
    }
    Obj::new()
        .set("arrays", arrays)
        .set("settings", other)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Escapes, options and paths.

    #[test]
    fn escapes() {
        // autorewritten
        for (written, meant) in [
            ("plain", "plain"),
            ("", ""),
            (r"a\040b\011c\012d\134e", "a b\tc\nd\\e"),
            (r"/mnt/my\040dir", "/mnt/my dir"),
            // As the last 4 bytes too (a path that ends in a space).
            (r"/mnt/trailing\040", "/mnt/trailing "),
            (r"\040", " "),
            (r"\040\040\011\134", "  \t\\"),
            // Cut off, not octal, or past a byte: it stays.
            (r"/mnt/cut\04", r"/mnt/cut\04"),
            (r"/mnt/cut\0", r"/mnt/cut\0"),
            (r"/mnt/cut\", r"/mnt/cut\"),
            (r"\04", r"\04"),
            (r"\999", r"\999"),
            (r"\048\084\800", r"\048\084\800"),
            (r"\400\777", r"\400\777"),
            // What comes after it is read all the same.
            (r"\400\040", r"\400 "),
            (r"\\040", r"\ "),
            (r"a\134\040", r"a\ "),
            // Once: what an escape gives begins no other.
            (r"\134040", r"\040"),
            // They are bytes, not characters.
            (r"\303\251", "é"),
            (r"\377", "\u{fffd}"),
            (r"\é\04é", r"\é\04é"),
        ] {
            assert_eq!(unescape(written), meant, "{written}");
        }
    }

    #[test]
    fn options_split_as_mount_does() {
        // autorewritten
        for (opts, all, unclosed) in [
            ("", vec![""], None),
            ("ro", vec!["ro"], None),
            ("ro,,k=a,", vec!["ro", "", "k=a", ""], None),
            (
                r#"ro,k="b,c",x"d,"e,f"#,
                vec!["ro", r#"k="b,c""#, r#"x"d,"e"#, "f"],
                None,
            ),
            (r#"ro,k="b,c"#, vec!["ro"], Some(r#"k="b,c"#)),
            (r#"""#, vec![], Some(r#"""#)),
            // No backslash hides a quote.
            (r#"k="a\",b"#, vec![r#"k="a\""#, "b"], None),
        ] {
            assert_eq!(split_options(opts), (all, unclosed), "{opts}");
        }
    }

    /// As mount 2.41.5 has them.
    #[test]
    fn last_value_as_mount_has_it() {
        // autorewritten
        for (opts, value) in [
            ("ro,k=a", Some("a")),
            ("k=a,k=b", Some("b")),
            ("k=a,k=", Some("")),
            ("ro,xk=a", None),
            (r#"k=a,k="b,c",ro"#, Some("b,c")),
            (r#"k=a,k="""#, Some("")),
            (r#"k=a"b,c""#, Some(r#"a"b,c""#)),
            (r#"k=a,k="b"#, Some("a")),
            (r#"k=a,k="b,k=c"#, Some("a")),
            (r#"k=a,x="b,k=c"#, Some("a")),
            (r#"k=a,k=b""#, Some("a")),
            (r#"k=a,k="b",c""#, Some("b")),
            (r#"x="a,k=b"#, None),
        ] {
            assert_eq!(last_value(opts, "k="), value, "{opts}");
        }
        assert_eq!(last_value("rw,ro", "ro"), Some(""));
    }

    /// The end of the kernel's options, whatever is in it.
    #[test]
    fn kernel_subvol_is_the_rest() {
        // autorewritten
        for (opts, subvol) in [
            ("rw,subvolid=256,subvol=/a,b", Some("/a,b")),
            (r"rw,subvol=/a\040b,subvol=c", Some(r"/a\040b,subvol=c")),
            ("subvol=/", Some("/")),
            ("subvol=/a,subvol=/b", Some("/a,subvol=/b")),
            ("rw,subvol=", Some("")),
            ("rw,subvolid=5", None),
            ("rw,xsubvol=/a", None),
            ("", None),
        ] {
            assert_eq!(kernel_subvol(opts), subvol, "{opts}");
        }
    }

    #[test]
    fn bare_subvolumes() {
        // autorewritten
        for (subvol, name) in [
            ("/", ""),
            ("/@home", "@home"),
            (r"//a//b\040c/", "a//b c"),
            // A slash is one, escaped or not.
            (r"\057a/\057", "a"),
        ] {
            assert_eq!(bare(subvol), name, "{subvol}");
        }
    }

    #[test]
    fn mount_points() {
        // autorewritten
        for (path, kernels) in [
            ("/", "/"),
            ("///", "/"),
            ("/.", "/"),
            ("/home/", "/home"),
            ("//home/./a//b/.", "/home/a/b"),
            ("/a/../b/", "/a/../b"),
            ("/.a/...", "/.a/..."),
            (r"/a\040b", r"/a\040b"),
            // Not paths.
            ("none", "none"),
            ("home//a/", "home//a/"),
            ("./a", "./a"),
            ("", ""),
        ] {
            assert_eq!(mount_point(path), kernels, "{path}");
        }
    }

    #[test]
    fn what_is_below() {
        // autorewritten
        for (dir, path) in [
            ("/", "/a"),
            ("/", "none"),
            ("/a", "/a/b"),
            ("/a", "/a/b/c"),
            ("/a", "/a/"),
            ("", "/a"),
        ] {
            assert!(below(dir, path), "{path} is below {dir}");
        }
        for (dir, path) in [
            ("/", "/"),
            ("/a", "/a"),
            ("/a", "/ab"),
            ("/a/b", "/a"),
            ("/a/", "/a/b"),
            ("/a", "/"),
        ] {
            assert!(!below(dir, path), "{path} isn't below {dir}");
        }
    }

    // A mount.

    const MOUNTINFO: &str = r"22 1 0:21 / /sys rw,nosuid,nodev,noexec,relatime shared:7 - sysfs sysfs rw
26 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme1n1p2 rw,errors=remount-ro
27 26 259:1 / /boot/efi rw,relatime shared:2 - vfat /dev/nvme1n1p1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro
28 26 0:30 /@home /home rw,relatime shared:3 - btrfs /dev/vda5 rw,space_cache=v2,subvolid=257,subvol=/@home
29 26 0:40 / /mnt/my\040disk rw master:1 propagate_from:2 - xfs /dev/sdb1 rw
30 26 0:41 / /tmp rw - tmpfs tmpfs rw
bogus line
31 x 0:1 / / - ext4 a b
";

    /// kinoite44's mountinfo (B1): the /etc bind comes before /sysroot.
    const OSTREE: &str = "51 1 0:42 / / ro,relatime shared:1 - overlay composefs ro,seclabel,lowerdir+=/run/ostree/.private/cfsroot-lower,datadir+=/sysroot/ostree/repo/objects,redirect_dir=on,metacopy=on
48 51 0:37 /root/ostree/deploy/default/deploy/10e6a37f.1/etc /etc rw,relatime shared:2 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=258,subvol=/root
52 51 0:37 /root /sysroot ro,relatime shared:3 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=258,subvol=/root
53 52 0:37 /root/ostree/deploy/default/var /sysroot/ostree/deploy/default/var rw,relatime shared:4 - btrfs /dev/vda3 rw,seclabel,subvolid=258,subvol=/root
125 51 0:37 /var /var rw,relatime shared:215 - btrfs /dev/vda3 rw,seclabel,subvolid=256,subvol=/var
82 125 0:37 /home /var/home rw,relatime shared:203 - btrfs /dev/vda3 rw,seclabel,subvolid=257,subvol=/home
120 51 253:2 / /boot rw,relatime shared:209 - ext4 /dev/vda2 rw,seclabel
130 51 0:37 / /mnt/top rw - btrfs /dev/vda3 rw,subvolid=5,subvol=/
131 51 253:2 /srv/data /data rw - ext4 /dev/vda2 rw
132 51 253:9 /only /lone rw - ext4 /dev/vdb1 rw
";

    /// The one mount of LINE.
    fn mount(line: &str) -> Mount {
        let [m] = <[Mount; 1]>::try_from(parse_mountinfo(line)).unwrap();
        m
    }

    /// The mount of ALL with the ID.
    fn by_id(all: &[Mount], id: u32) -> &Mount {
        all.iter().find(|m| m.id == id).unwrap()
    }

    /// ALL as the BSDs' and illumos' lists have them.
    fn without_ids(all: &[Mount]) -> Vec<Mount> {
        let mut all = all.to_vec();
        for m in &mut all {
            (m.id, m.parent) = (0, 0);
        }
        all
    }

    #[test]
    fn mountinfo() {
        // autorewritten
        let all = parse_mountinfo(MOUNTINFO);
        let ids: Vec<u32> = all.iter().map(|m| m.id).collect();
        assert_eq!(ids, [22, 26, 27, 28, 29, 30]);
        assert_eq!(
            all[1],
            Mount {
                id: 26,
                parent: 1,
                devno: "259:2".into(),
                root: "/".into(),
                target: "/".into(),
                options: "rw,relatime".into(),
                fstype: "ext4".into(),
                source: "/dev/nvme1n1p2".into(),
                super_options: "rw,errors=remount-ro".into(),
            }
        );
        assert_eq!(all[3].root, "/@home");
        assert_eq!(all[3].btrfs_subvol().as_deref(), Some("/@home"));
        assert_eq!(all[1].btrfs_subvol(), None);
        // The optional fields, two of them here, are skipped.
        assert_eq!(all[4].target, "/mnt/my disk");
        assert_eq!(all[4].fstype, "xfs");
    }

    /// Which fields lose their escapes, and what a line can do without.
    #[test]
    fn mountinfo_fields() {
        // autorewritten
        assert_eq!(
            mount(r"+1 2 0:\060 /r\040 /t\040 rw\054 - f\040s s\040 o\040 more"),
            Mount {
                id: 1,
                parent: 2,
                devno: r"0:\060".into(),
                root: "/r ".into(),
                target: "/t ".into(),
                options: r"rw\054".into(),
                fstype: r"f\040s".into(),
                source: "s ".into(),
                super_options: r"o\040".into(),
            }
        );
        // A source can be empty, and the last field missing.
        let m = mount("30 26 0:41 / /tmp rw - tmpfs  rw\r\n");
        assert_eq!((m.source.as_str(), m.super_options.as_str()), ("", "rw"));
        let m = mount("30 26 0:41 / /tmp rw - tmpfs tmpfs");
        assert_eq!((m.source.as_str(), m.super_options.as_str()), ("tmpfs", ""));
        for line in [
            "",
            "-1 26 0:41 / /tmp rw - tmpfs tmpfs rw",
            "30 4294967296 0:41 / /tmp rw - tmpfs tmpfs rw",
            // A field too few, before the first `-` or after it.
            "30 26 0:41 / /tmp - tmpfs tmpfs rw - ext4 a rw",
            "30 26 0:41 / /tmp rw - tmpfs",
            "30 26 0:41 / /tmp rw -",
            "30 26 0:41 / /tmp rw tmpfs tmpfs rw",
            // Only one space is between two fields, and nothing else.
            "30  26 0:41 / /tmp rw - tmpfs tmpfs rw",
            "30\t26 0:41 / /tmp rw - tmpfs tmpfs rw",
        ] {
            assert_eq!(parse_mountinfo(line), [], "{line}");
        }
    }

    #[test]
    fn layout_mounts() {
        // autorewritten
        let targets = |all: &[Mount]| -> Vec<String> {
            let layout = all.iter().filter(|m| is_layout_mount(m));
            layout.map(|m| m.target.clone()).collect()
        };
        assert_eq!(
            targets(&parse_mountinfo(MOUNTINFO)),
            ["/", "/boot/efi", "/home", "/mnt/my disk"]
        );
        let of = |target: &str, fstype: &str| {
            let m = mount(&format!("30 26 0:41 / {target} rw - {fstype} x rw"));
            (is_layout_mount(&m), is_pmxcfs(&m))
        };
        assert_eq!(of("/etc/pve", "fuse"), (false, true));
        assert_eq!(of("/etc/pve", "ext4"), (true, false));
        assert_eq!(of("/mnt", "fuse"), (true, false));
        assert_eq!(of("/mnt", "fuse.sshfs"), (true, false));
        assert_eq!(of("/mnt", "fuse.lxcfs"), (false, false));
        assert_eq!(of("/usr", "erofs"), (true, false));
        assert_eq!(of("/usr", "squashfs"), (false, false));
    }

    #[test]
    fn mount_json() {
        // autorewritten
        let m = mount(r"26 1 259:2 /r /a\040b rw shared:1 - ext4 /dev/sda2 rw,x");
        assert_eq!(
            m.to_json(None, None).compact(),
            concat!(
                r#"{"target":"/a b","source":"/dev/sda2","fstype":"ext4","devno":"259:2","#,
                r#""device":null,"root":"/r","options":"rw","super_options":"rw,x"}"#
            )
        );
        assert_eq!(
            m.to_json(Some("sda2"), Some((100, 40, 30))).compact(),
            concat!(
                r#"{"target":"/a b","source":"/dev/sda2","fstype":"ext4","devno":"259:2","#,
                r#""device":"sda2","root":"/r","options":"rw","super_options":"rw,x","#,
                r#""size_bytes":100,"used_bytes":60,"available_bytes":30}"#
            )
        );
        // More free than there is in all: nothing used, not a panic.
        let j = m.to_json(None, Some((40, 100, 30)));
        assert_eq!(j.get("used_bytes").and_then(Value::as_u64), Some(0));
    }

    #[test]
    fn aliases() {
        // autorewritten
        let all = parse_mountinfo(OSTREE);
        let layout: Vec<&Mount> = all.iter().filter(|m| is_layout_mount(m)).collect();
        assert_eq!(layout.len(), 9);
        for (target, alias) in [
            ("/etc", Some("/sysroot")),
            ("/sysroot/ostree/deploy/default/var", Some("/sysroot")),
            // Subvolumes' own roots, the top level among them, never are.
            ("/sysroot", None),
            ("/var", None),
            ("/var/home", None),
            ("/mnt/top", None),
            ("/boot", None),
            ("/data", Some("/boot")),
            // A directory of a filesystem mounted nowhere else is all there is of it.
            ("/lone", None),
        ] {
            let m = layout.iter().find(|m| m.target == target).unwrap();
            let of = alias_of(m, &layout);
            assert_eq!(of.map(|o| o.target.as_str()), alias, "{target}");
        }
        assert!(by_id(&all, 52).is_subvolume_root());
        assert!(!by_id(&all, 48).is_subvolume_root());
    }

    /// The deepest of several, the first of equals; never one of another
    /// filesystem, or a btrfs mount that is a directory itself.
    #[test]
    fn alias_of_the_deepest() {
        // autorewritten
        let all = parse_mountinfo(
            "1 0 8:1 / /top rw - ext4 a rw
2 0 8:1 /a /a1 rw - ext4 a rw
3 0 8:1 /a /a2 rw - ext4 a rw
4 0 8:1 /a/b/c /m rw - ext4 a rw
5 0 8:2 /a/b /other-device rw - ext4 a rw
6 0 8:1 /a/b /other-type rw - ext3 a rw
7 0 8:1 /a/b/cd /beside rw - ext4 a rw
11 0 0:30 / /b/top rw - btrfs b rw,subvol=/
12 0 0:30 /@/x /b/x rw - btrfs b rw,subvol=/@
13 0 0:30 /@/x/y /b/y rw - btrfs b rw,subvol=/@
",
        );
        let list: Vec<&Mount> = all.iter().collect();
        let alias = |id: u32| alias_of(by_id(&all, id), &list).map(|o| o.id);
        assert_eq!([4, 7, 2, 1].map(alias), [Some(2), Some(2), Some(1), None]);
        assert_eq!([12, 13, 11].map(alias), [Some(11), Some(11), None]);
        // The mount asked about may be a copy; its own ID is never the answer.
        assert_eq!(
            alias_of(&by_id(&all, 4).clone(), &list).map(|o| o.id),
            Some(2)
        );
        let bsd = without_ids(&all);
        let list: Vec<&Mount> = bsd.iter().collect();
        assert!(bsd.iter().all(|m| alias_of(m, &list).is_none()));
    }

    #[test]
    fn strict_subdirectories() {
        // autorewritten
        for (root, anc, under) in [
            ("/a/b", "/", true),
            ("/a/b/", "/a/", true),
            ("/", "/", false),
            ("/a/", "/a", false),
            ("/ab", "/a", false),
            ("/", "/a", false),
        ] {
            assert_eq!(strictly_under(root, anc), under, "{root} under {anc}");
        }
    }

    #[test]
    fn subvolume_roots() {
        // autorewritten
        for (root, options, is_root) in [
            ("/@home", "rw,subvol=/@home", true),
            ("/@home/bob", "rw,subvol=/@home", false),
            // The kernel escapes both; FSROOT has lost its escapes by now.
            (r"/my\040home", r"rw,subvol=/my\040home", true),
            (r"/a\134040", r"rw,subvol=/a\134040", true),
            ("/any", "rw,subvolid=257", true),
            ("/", "rw,subvol=/", true),
        ] {
            let m = mount(&format!("1 0 0:30 {root} /m rw - btrfs b {options}"));
            assert_eq!(m.is_subvolume_root(), is_root, "{root} {options}");
        }
        let m = mount(r"1 0 0:30 / /m rw - btrfs b rw,subvol=/my\040home");
        assert_eq!(m.btrfs_subvol().as_deref(), Some(r"/my\040home"));
    }

    #[test]
    fn sources_that_are_directories() {
        // autorewritten
        for (fstype, source, dirs) in [
            ("ecryptfs", "/home/bob", vec!["/home/bob"]),
            ("fuse.bindfs", "/a", vec!["/a"]),
            ("ext4", "/dev/sda1", vec![]),
            ("none", "/dev", vec!["/dev"]),
            ("tmpfs", "tmpfs", vec![]),
            ("tmpfs", "", vec![]),
            // A union's, each with its whole path, after the source itself.
            ("fuse.mergerfs", "/a:/b", vec!["/a:/b", "/a", "/b"]),
            ("fuse.mhddfs", "/a;/b", vec!["/a;/b", "/a", "/b"]),
            ("fuse", "/a,/b", vec!["/a,/b", "/a", "/b"]),
            // Not one unless every part is a directory.
            ("fuse.mergerfs", "/a:", vec!["/a:"]),
            ("fuse.mergerfs", "/a:/b:c", vec!["/a:/b:c"]),
            ("fuse.mergerfs", "/a:/dev/b", vec!["/a:/dev/b"]),
            ("fuse.mergerfs", "a:/b", vec![]),
            // Not by FUSE.
            ("ecryptfs", "/a:/b", vec!["/a:/b"]),
            ("fuseblk", "/a:/b", vec!["/a:/b"]),
        ] {
            assert_eq!(source_dirs(fstype, source), dirs, "{fstype} {source}");
            let m = mount(&format!("1 0 0:60 / /m rw - {fstype} {source} rw"));
            assert_eq!(m.is_union(), dirs.len() > 1, "{fstype} {source}");
        }
    }

    #[test]
    fn lowerdirs() {
        // autorewritten
        for (list, dirs) in [
            (r"/a:/b\:c:/d\\e", vec!["/a", "/b:c", r"/d\e"]),
            ("/a::/b:", vec!["/a", "", "/b", ""]),
            ("", vec![""]),
            (r"/a\", vec!["/a"]),
            (r"/\é", vec!["/é"]),
        ] {
            assert_eq!(lower_dirs(list), dirs, "{list}");
        }
    }

    /// A mount that is a view of its own mount point.
    #[test]
    fn views_of_their_own_place() {
        // autorewritten
        let views = |target: &str, rest: &str| {
            mount(&format!("51 50 0:60 / {target} ro - {rest}")).views_its_place()
        };
        for (target, rest) in [
            ("/usr", "overlay sysext ro,lowerdir=/run/a:/usr"),
            ("/usr", "overlay sysext ro,lowerdir+=/run/a,lowerdir+=/usr/"),
            (
                "/etc",
                "overlay overlay rw,lowerdir=/run/a,upperdir=/etc,workdir=/w",
            ),
            // A colon that is the name's: escaped in lowerdir=, not in the
            // others, which are one path each.
            ("/a:b", r"overlay o ro,lowerdir=/x:/a\134:b"),
            ("/a:b", "overlay o ro,lowerdir+=/a:b"),
            ("/a:b", "overlay o ro,upperdir=/a:b"),
            // A comma is escaped by the kernel, and splits nothing.
            ("/a,b", r"overlay o ro,lowerdir=/x:/a\054b"),
            ("/", "overlay o ro,lowerdir=/"),
            ("/home/bob", "ecryptfs /home/bob rw"),
            // A union's branches.
            ("/srv", "fuse.mergerfs /mnt/b:/srv rw"),
            ("/srv", "fuse.mhddfs /srv;/mnt/b rw"),
            // One directory with such a name.
            ("/a:/b", "fuse.bindfs /a:/b rw"),
        ] {
            assert!(views(target, rest), "{target} {rest}");
        }
        for (target, rest) in [
            ("/srv", "fuse.mergerfs srv:mnt/b rw"),
            ("/srv", "fuse.mergerfs /srv/a:/srv/b rw"),
            // A share's path on its server.
            ("/srv", "fuse.sshfs me@nas:/srv rw"),
            ("/srv", "fuse.rclone :local:/srv rw"),
            ("/srv", "nfs4 nas:/srv rw"),
            ("/usr", "overlay sysext ro,lowerdir=/run/a:/usr/share"),
            ("/usr", "overlay overlay rw,lowerdir=/run/a,workdir=/usr"),
            ("/usr", "overlay overlay rw,lowerdir+=/run/a,datadir+=/usr"),
            // An overlay's source is only a name.
            ("/usr", "overlay /usr rw,lowerdir=/run/a"),
            ("/home/bob", "ecryptfs /home/.ecryptfs/bob rw"),
            ("/", "tmpfs tmpfs rw"),
        ] {
            assert!(!views(target, rest), "{target} {rest}");
        }
    }

    /// A mount that is a view of a directory at /srv, or below.
    #[test]
    fn views_within_a_place() {
        // autorewritten
        for (rest, within) in [
            ("overlay overlay rw,lowerdir=/a:/srv/base", true),
            ("overlay overlay rw,lowerdir=/a,upperdir=/srv", true),
            ("fuse.bindfs /srv/base rw", true),
            ("fuse.mergerfs /mnt/b:/srv/a rw", true),
            ("fuse.mergerfs /mnt/b:/srv2 rw", false),
            ("overlay overlay rw,lowerdir=/srv2:/a,workdir=/srv/w", false),
            ("ext4 /dev/sdb1 rw", false),
        ] {
            let m = mount(&format!("51 50 0:60 / /srv rw - {rest}"));
            assert_eq!(m.views_in("/srv"), within, "{rest}");
        }
    }

    // Covered mounts.

    /// Which mounts can be reached (audit exec-2-only): B's tree (40, 41)
    /// with A's root mounted over it (50) and A's ESP on that (51); a disk
    /// over A's /data (61 on 60); a /srv mount (71) that a later mount at
    /// /srv's parent covers (72, on the same parent).
    #[test]
    fn hidden_mounts() {
        // autorewritten
        let hidden_ids = |all: &[Mount]| -> Vec<u32> {
            let hid = all.iter().filter(|m| hidden(all, m));
            hid.map(|m| m.id).collect()
        };
        let mut all = parse_mountinfo(
            "22 22 0:1 / / rw - ext4 /dev/sda1 rw
30 22 0:30 / /mnt rw - tmpfs tmpfs rw
40 30 253:34 / /mnt/bko-target rw - ext4 /dev/vdc2 rw
41 40 253:33 / /mnt/bko-target/boot/efi rw - vfat /dev/vdc1 rw
50 40 253:18 / /mnt/bko-target rw - ext4 /dev/vdb2 rw
51 50 253:17 / /mnt/bko-target/boot/efi rw - vfat /dev/vdb1 rw
60 50 253:19 / /mnt/bko-target/data rw - ext4 /dev/vdb3 rw
61 60 253:49 / /mnt/bko-target/data rw - ext4 /dev/vdd1 rw
71 50 253:50 / /mnt/bko-target/srv/www rw - ext4 /dev/vde1 rw
72 50 253:51 / /mnt/bko-target/srv rw - ext4 /dev/vde2 rw
",
        );
        assert_eq!(hidden_ids(&all), [40, 41, 60, 71]);
        // The kernel's order isn't needed: the same list backwards.
        all.reverse();
        assert_eq!(hidden_ids(&all), [71, 60, 41, 40]);
        // A list with no mount IDs (the BSDs') hides nothing; nor does an
        // ordinary system's.
        for all in [
            without_ids(&all),
            parse_mountinfo(MOUNTINFO),
            parse_mountinfo(OSTREE),
        ] {
            assert_eq!(hidden_ids(&all), []);
        }
    }

    /// Who hides a mount: the top of the stack at its place, or of the
    /// stack over a directory above it; of several, the one nearest the
    /// root, which is what a look-up of the path meets.
    #[test]
    fn covering_mounts() {
        // autorewritten
        let all = parse_mountinfo(
            "22 1 8:1 / / rw - ext4 /dev/sda1 rw
30 22 8:17 / /srv rw - ext4 /dev/sdb1 rw
31 30 8:33 / /srv rw - ext4 /dev/sdc1 rw
32 31 0:50 / /srv rw - tmpfs tmpfs rw
40 22 8:49 / /a/b/c rw - ext4 /dev/sdd1 rw
41 40 8:50 / /a/b/c/d rw - ext4 /dev/sdd2 rw
42 41 0:51 / /a/b/c/d rw - tmpfs inner rw
43 22 8:65 / /a/b rw - ext4 /dev/sde1 rw
44 22 8:81 / /a rw - ext4 /dev/sdf1 rw
45 44 0:52 / /a rw - tmpfs outer rw
50 22 8:97 / /ab rw - ext4 /dev/sdg1 rw
",
        );
        let by = |id: u32| covered_by(&all, by_id(&all, id)).map(|c| c.id);
        assert_eq!([22, 30, 31, 32].map(by), [None, Some(32), Some(32), None]);
        // /a's stack covers all below it, whatever else is over them; not /ab.
        assert_eq!([40, 41, 42, 43].map(by), [Some(45); 4]);
        assert_eq!([44, 45, 50].map(by), [Some(45), None, None]);
        let seen = |at: &str| seen_at(&all, at).map(|m| m.id);
        assert_eq!(
            ["/", "/srv", "/a", "/a/b", "/ab", "/none"].map(seen),
            [Some(22), Some(32), Some(45), None, Some(50), None]
        );
        // With no mount IDs the last at a place is seen, and none is hidden.
        let bsd = without_ids(&all);
        assert!(bsd.iter().all(|m| covered_by(&bsd, m).is_none()));
        let seen = seen_at(&bsd, "/srv").unwrap();
        assert_eq!(seen.source, "tmpfs");
    }

    /// Each mount's ID, parent and place; and who covers it.
    fn covers(all: &[(u32, u32, &str)]) -> Vec<Option<u32>> {
        // autorewritten
        let mount = |&(id, parent, target): &(u32, u32, &str)| Mount {
            id,
            parent,
            target: target.into(),
            ..Mount::default()
        };
        let all: Vec<Mount> = all.iter().map(mount).collect();
        let by = |m| covered_by(&all, m).map(|c| c.id);
        all.iter().map(by).collect()
    }

    /// Lists the kernel doesn't make, or hardly.
    #[test]
    fn covers_in_odd_lists() {
        // autorewritten
        // Two at a place on the same parent don't hide each other, but both
        // hide what is below; the first is taken.
        assert_eq!(
            covers(&[(1, 0, "/"), (2, 1, "/a"), (3, 1, "/a"), (4, 1, "/a/b")]),
            [None, None, None, Some(2)]
        );
        // Two stacked on one: the first too.
        assert_eq!(
            covers(&[(1, 0, "/"), (2, 1, "/a"), (4, 2, "/a"), (3, 2, "/a")]),
            [None, Some(4), None, None]
        );
        // The parent isn't listed, or is the mount itself.
        assert_eq!(
            covers(&[(2, 9, "/a/b"), (3, 9, "/a"), (4, 4, "/a")]),
            [None; 3]
        );
        // On a listed mount whose ID is 0 one can be covered; that one can't.
        assert_eq!(
            covers(&[(0, 0, "/"), (1, 0, "/a/b"), (2, 0, "/a"), (3, 0, "/")]),
            [None, Some(2), None, None]
        );
    }

    /// Parents that go round in a circle: the search ends, and with the same
    /// answer.
    #[test]
    fn covers_in_a_circle_of_parents() {
        assert_eq!(covers(&[(1, 2, "/a"), (2, 1, "/a")]), [Some(2), Some(1)]);
        assert_eq!(
            covers(&[(1, 4, "/a/b"), (2, 1, "/a/b"), (3, 4, "/a"), (4, 1, "/a")]),
            [Some(2), Some(2), Some(3), Some(3)]
        );
    }

    /// Whether a visible mount shows what another one does: the same
    /// filesystem from the same directory or one above it, with nothing
    /// else mounted over that directory there.
    #[test]
    fn mounts_that_show_another() {
        // autorewritten
        let all = parse_mountinfo(
            "22 1 0:30 /@ / rw - btrfs /dev/sda2 rw,subvolid=256,subvol=/@
23 22 0:30 /@home /home rw - btrfs /dev/sda2 rw,subvolid=257,subvol=/@home
24 22 0:30 / /mnt/top rw - btrfs /dev/sda2 rw,subvolid=5,subvol=/
25 24 8:17 / /mnt/top/@srv rw - ext4 /dev/sdb1 rw
26 22 0:30 /@srv /srv rw - btrfs /dev/sda2 rw,subvolid=258,subvol=/@srv
27 22 0:30 /@/var/pool/ct1 /var/pool/ct1 rw - btrfs /dev/sda2 rw,subvolid=300,subvol=/@/var/pool/ct1
28 22 0:30 /@/var/pool /var/pool rw - btrfs /dev/sda2 rw,subvolid=256,subvol=/@
40 22 8:33 / /data rw - ext4 /dev/sdc1 rw
41 40 8:33 / /data rw - ext4 /dev/sdc1 rw
42 22 8:33 /sub /data2 rw - ext4 /dev/sdc1 rw
50 22 8:49 / /usr rw - ext4 /dev/sdd1 rw
51 50 0:60 / /usr ro - overlay sysext ro,lowerdir=/run/ext/usr:/usr,volatile
",
        );
        let shows = |v: u32, m: u32| shows(&all, by_id(&all, v), by_id(&all, m));
        // The top level shows @home; not @srv, another disk being mounted
        // over it there; a subvolume shows nothing of its neighbour.
        assert!(shows(24, 23) && !shows(24, 26) && !shows(22, 23));
        // / shows itself, whatever is mounted on it.
        assert!(shows(22, 22));
        // / shows ct1, though a bind of the directory above it on itself is
        // mounted there: that shows it too.
        assert!(shows(22, 27) && shows(28, 27) && !shows(27, 28));
        // A bind of the whole on itself, and one of a directory of it.
        assert!(shows(41, 40) && !shows(42, 40) && shows(41, 42));
        // systemd-sysext's overlay: /usr is a layer of it.
        assert!(shows(51, 50) && !shows(51, 40) && !shows(50, 51));
        let other = Mount {
            super_options: "ro,lowerdir=/run/ext/usr:/usr2".into(),
            ..by_id(&all, 51).clone()
        };
        assert!(!super::shows(&all, &other, by_id(&all, 50)));
        // Without IDs none is known to be over @srv, or under the overlay.
        let bsd = without_ids(&all);
        assert!(super::shows(&bsd, &bsd[2], &bsd[4]));
        assert!(!super::shows(&bsd, &bsd[11], &bsd[10]));
    }

    /// What is over the directory: the one nearest the root, on top of its
    /// stack, asked in its turn.
    #[test]
    fn mounts_over_what_another_shows() {
        // autorewritten
        let list = |over: &str| {
            parse_mountinfo(&format!(
                "1 0 8:1 / /m rw - ext4 a rw\n2 0 8:1 /a/b /x rw - ext4 a rw\n{over}"
            ))
        };
        for (over, shown) in [
            // Beside it, or below.
            ("3 1 8:2 / /m/ab rw - ext4 b rw\n", true),
            ("3 1 8:2 / /m/a/b/c rw - ext4 b rw\n", true),
            ("3 1 8:2 / /m/a/b rw - ext4 b rw\n", false),
            ("3 1 8:2 / /m/a rw - ext4 b rw\n", false),
            // The same filesystem, but not that directory; then that one.
            ("3 1 8:1 /ab /m/a/b rw - ext4 a rw\n", false),
            ("3 1 8:1 /a /m/a rw - ext4 a rw\n", true),
            // Of the same device number, but another type.
            ("3 1 8:1 /a /m/a rw - ext3 a rw\n", false),
            (
                "3 1 8:2 / /m/a/b rw - ext4 b rw\n4 1 8:1 /a /m/a rw - ext4 a rw\n",
                true,
            ),
            (
                "3 1 8:1 /a /m/a rw - ext4 a rw\n4 3 8:2 / /m/a rw - ext4 b rw\n",
                false,
            ),
            // Two at one place: the first.
            (
                "3 1 8:1 /a /m/a rw - ext4 a rw\n4 1 8:2 / /m/a rw - ext4 b rw\n",
                true,
            ),
        ] {
            let all = list(over);
            assert_eq!(shows(&all, &all[0], &all[1]), shown, "{over}");
        }
        // Over a directory of the root's own mount.
        let all = parse_mountinfo(
            "1 0 8:1 / / rw - ext4 a rw
2 1 8:2 / /a rw - ext4 b rw
3 1 8:1 /a /x rw - ext4 a rw
4 1 0:60 / /usr rw - overlay o rw,lowerdir=/usr
",
        );
        assert!(!shows(&all, &all[0], &all[2]));
        // An overlay of a directory of the mount it is on, not of a mount.
        assert!(!shows(&all, &all[3], &all[0]));
        // Overlays of their own places, each the other's parent: it ends.
        let all = parse_mountinfo(
            "1 2 0:60 / /m rw - overlay o rw,lowerdir=/m
2 1 0:61 / /m rw - overlay o rw,lowerdir=/m
3 0 8:1 / /x rw - ext4 a rw
",
        );
        assert!(!shows(&all, &all[0], &all[2]));
    }

    // fstab and crypttab.

    #[test]
    fn fstab() {
        // autorewritten
        let entries = parse_fstab(
            r"# /etc/fstab: static file system information.
#
# <file system> <mount point>   <type>  <options>       <dump>  <pass>
# / was on /dev/vda3 during installation
UUID=2f1c0c47-3a54-4b3e-9e7c-1d2b3c4d5e6f /               btrfs   defaults,subvol=@rootfs 0       0
# /boot was on /dev/vda1 during installation
UUID=0d6e... /boot           ext4    defaults        0       2
/dev/mapper/vg0-swap none swap sw 0 0
/dev/sr0        /media/cdrom0   udf,iso9660 user,noauto     0       0
LABEL=My\040Data /data xfs
short line
",
        );
        assert_eq!(entries.len(), 5);
        assert_eq!(entries[0].options, "defaults,subvol=@rootfs");
        assert_eq!(entries[1].passno, 2);
        assert_eq!(entries[2].file, "none");
        assert_eq!(
            entries[4],
            FstabEntry {
                spec: "LABEL=My Data".into(),
                file: "/data".into(),
                vfstype: "xfs".into(),
                options: "defaults".into(),
                freq: 0,
                passno: 0,
            }
        );
        assert_eq!(
            entries[1].to_json(Some("vda1")).compact(),
            concat!(
                r#"{"spec":"UUID=0d6e...","file":"/boot","type":"ext4","options":"defaults","#,
                r#""freq":0,"passno":2,"resolves_to":"vda1"}"#
            )
        );
        let j = entries[1].to_json(None);
        assert!(j.get("resolves_to").unwrap().is_null());
    }

    #[test]
    fn fstab_lines() {
        // autorewritten
        // Only the spec and the mount point lose their escapes; a `#` that
        // isn't the line's first is a field's.
        for (line, fields) in [
            (
                r"a\040 /b\040 c\040 d\040",
                ("a ", "/b ", r"c\040", r"d\040", 0, 0),
            ),
            ("\t a /b c #x 1 2 3\r", ("a", "/b", "c", "#x", 1, 2)),
            ("a#b /b c", ("a#b", "/b", "c", "defaults", 0, 0)),
            // What isn't a number, or is too large, is 0.
            ("a /b c d x -1", ("a", "/b", "c", "d", 0, 0)),
            (
                "a /b c d 4294967295 4294967296",
                ("a", "/b", "c", "d", u32::MAX, 0),
            ),
        ] {
            let all = parse_fstab(line);
            assert_eq!(all.len(), 1, "{line}");
            let e = &all[0];
            let (freq, passno) = (e.freq, e.passno);
            assert_eq!(
                (&*e.spec, &*e.file, &*e.vfstype, &*e.options, freq, passno),
                fields,
                "{line}"
            );
        }
        for line in ["", " \t", "\u{c}#a /b c", " # a /b c", "a /b", "#a /b c"] {
            assert_eq!(parse_fstab(line), [], "{line}");
        }
    }

    /// Audit r2names-1: fstab(5)'s fields are separated by spaces and tabs
    /// only (libmount, getmntent); a no-break or ideographic space is a
    /// character of the label or mount point it's in.
    #[test]
    fn audit_r2names1_fstab_splits_on_space_and_tab_only() {
        // autorewritten
        let entries = parse_fstab(
            "LABEL=Mes\u{a0}photos /data ext4 defaults 0 2\nUUID=x\t/mnt/a\u{3000}b\text4 defaults 0 2\n",
        );
        let got: Vec<(&str, &str, &str)> = entries
            .iter()
            .map(|e| (&*e.spec, &*e.file, &*e.vfstype))
            .collect();
        assert_eq!(
            got,
            [
                ("LABEL=Mes\u{a0}photos", "/data", "ext4"),
                ("UUID=x", "/mnt/a\u{3000}b", "ext4"),
            ]
        );
    }

    /// QA 24: the kernel has a mount at `/home/` or `//home` at /home, and so
    /// has everything that is compared with fstab's.
    #[test]
    fn fstab_mount_points_are_the_kernels() {
        // autorewritten
        for (written, kernels) in [
            ("/", "/"),
            ("//", "/"),
            ("/home/", "/home"),
            ("//home", "/home"),
            ("/./home/.", "/home"),
            (r"/a//b\040c/", "/a/b c"),
            (r"\057a\057", "/a"),
            ("/a/../b/", "/a/../b"),
            ("none", "none"),
            ("swap/", "swap/"),
        ] {
            let entries = parse_fstab(&format!("x {written} ext4\n"));
            assert_eq!(entries[0].file, kernels, "{written}");
        }
    }

    #[test]
    fn automounts_that_wait() {
        // autorewritten
        let mi = parse_mountinfo(
            "1 0 8:1 / / rw - autofs systemd-1 rw
2 1 0:40 / /waits rw - autofs systemd-1 rw
3 1 0:41 / /mounted rw - autofs systemd-1 rw
4 3 8:17 / /mounted rw - ext4 /dev/sdb1 rw
5 1 8:18 / /plain rw - ext4 /dev/sdb2 rw
6 1 0:42 / none rw - autofs systemd-1 rw
",
        );
        for (at, only) in [
            ("/waits", true),
            ("/", true),
            ("/mounted", false),
            ("/plain", false),
            ("/waits/", false),
            ("/nothing", false),
        ] {
            assert_eq!(only_autofs(&mi, at), only, "{at}");
        }
        let waits = |file: &str, options: &str| {
            let entry = FstabEntry {
                spec: "UUID=x".into(),
                file: file.into(),
                vfstype: "ext4".into(),
                options: options.into(),
                freq: 0,
                passno: 0,
            };
            entry.waiting_at(&mi).map(str::to_string)
        };
        let auto = "noauto,x-systemd.automount";
        assert_eq!(waits("/waits", auto).as_deref(), Some("/waits"));
        assert_eq!(waits("/waits//", auto).as_deref(), Some("/waits"));
        assert_eq!(waits("/", auto).as_deref(), Some("/"));
        assert_eq!(waits("//", auto), None);
        assert_eq!(waits("/mounted", auto), None);
        assert_eq!(waits("none", auto), None);
        assert_eq!(waits("/waits", "defaults"), None);
        assert_eq!(waits("/waits", "x-systemd.automount=1"), None);
        // systemd's split, not mount's: quotes hold nothing together.
        let quoted = r#"x="a,x-systemd.automount,b""#;
        assert_eq!(waits("/waits", quoted).as_deref(), Some("/waits"));
    }

    #[test]
    fn crypttab() {
        // autorewritten
        let entries = parse_crypttab(
            "# <target name> <source device> <key file> <options>
vda5_crypt UUID=abcd none luks,discard
home /dev/sdb1 /etc/keys/home.key luks
swap /dev/sdc1 /dev/urandom swap,cipher=aes-xts-plain64
lonely
nokey UUID=x
",
        );
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["vda5_crypt", "home", "swap", "nokey"]);
        assert_eq!(
            entries[0].to_json(Some("vda5")).compact(),
            concat!(
                r#"{"name":"vda5_crypt","device":"UUID=abcd","key_file":null,"#,
                r#""options":["luks","discard"],"resolves_to":"vda5"}"#
            )
        );
        assert_eq!(
            entries[1].to_json(None).compact(),
            concat!(
                r#"{"name":"home","device":"/dev/sdb1","key_file":"/etc/keys/home.key","#,
                r#""options":["luks"],"resolves_to":null}"#
            )
        );
        assert_eq!(
            entries[3],
            CrypttabEntry {
                name: "nokey".into(),
                device: "UUID=x".into(),
                key: "none".into(),
                options: String::new(),
            }
        );
        let j = entries[3].to_json(None);
        assert_eq!(j.get("options"), Some(&Value::Arr(vec![])));
    }

    /// crypttab's fields too: a no-break space is the name's.  Nothing in them
    /// is an escape, and an empty option is none.
    #[test]
    fn crypttab_splits_on_ascii_white_space_only() {
        // autorewritten
        let entries =
            parse_crypttab("data\u{a0}2 UUID=abcd none luks\r\n\t a\\040b\t/d\\040 - ,#x,,y, z\n");
        let fields: Vec<[&str; 4]> = entries
            .iter()
            .map(|e| [&*e.name, &*e.device, &*e.key, &*e.options])
            .collect();
        assert_eq!(
            fields,
            [
                ["data\u{a0}2", "UUID=abcd", "none", "luks"],
                [r"a\040b", r"/d\040", "-", ",#x,,y,"],
            ]
        );
        let j = entries[1].to_json(None);
        assert!(j.get("key_file").unwrap().is_null());
        assert_eq!(j.get("options"), Some(&Value::from(vec!["#x", "y"])));
    }

    // dmcrypt.

    #[test]
    fn dmcrypt() {
        // autorewritten
        let (entries, other) = parse_dmcrypt(
            r#"# /etc/conf.d/dmcrypt
#dmcrypt_retries=5
dmcrypt_key_timeout=1
source='/dev/sdz9'

target=crypthome
source='UUID=1111-2222'
key='/etc/keys/home.key'
target="cryptdata"  # the data volume
source=/dev/sdb1
key='/root/k.gpg:gpg'
options='--readonly'
swap=crypt-swap
source='/dev/sda2'
key=/dev/urandom
wait=5
target=usb
source='LABEL=data'
key='/keys/usb.key'
remdev='LABEL=KEYS'
target=bad
source=/dev/sdc1
key='/keys/usb.key:remdev'
target=plain
source=/dev/sdc2
key='/k:reg'
swap=s2
source=/dev/sdc3
if [ -e /x ]; then target=y; fi
key="$HOME/k"
foo=bar
"#,
        );
        let some = |v: &str| Some(v.to_string());
        let entry = |name: &str, source: &str, key: &str| DmcryptEntry {
            name: name.into(),
            source: some(source),
            key: some(key),
            ..DmcryptEntry::default()
        };
        assert_eq!(
            entries,
            [
                entry("crypthome", "UUID=1111-2222", "/etc/keys/home.key"),
                DmcryptEntry {
                    options: some("--readonly"),
                    ..entry("cryptdata", "/dev/sdb1", "/root/k.gpg:gpg")
                },
                DmcryptEntry {
                    swap: true,
                    ..entry("crypt-swap", "/dev/sda2", "/dev/urandom")
                },
                DmcryptEntry {
                    remdev: some("LABEL=KEYS"),
                    ..entry("usb", "LABEL=data", "/keys/usb.key")
                },
                entry("bad", "/dev/sdc1", "/keys/usb.key:remdev"),
                entry("plain", "/dev/sdc2", "/k:reg"),
                DmcryptEntry {
                    name: "s2".into(),
                    swap: true,
                    source: some("/dev/sdc3"),
                    ..DmcryptEntry::default()
                },
            ]
        );
        // A source= before any target=, shell, a $ value, an unknown name.
        assert_eq!(
            other,
            [
                "source='/dev/sdz9'",
                "if [ -e /x ]; then target=y; fi",
                "key=\"$HOME/k\"",
                "foo=bar"
            ]
        );
    }

    /// What a value may be; one that isn't is left as the line it was, and
    /// what an earlier line set stands.
    #[test]
    fn dmcrypt_values() {
        // autorewritten
        for (value, read) in [
            ("a", "a"),
            ("  a  ", "a"),
            ("a # it's \"$x", "a"),
            ("a\u{a0}#b", "a"),
            ("a#b", "a#b"),
            (" #x", "#x"),
            // Only as the first character is a quote one here.
            ("a\"b", "a\"b"),
            ("a'", "a'"),
            ("'a b'", "a b"),
            ("'a'#c", "a"),
            ("\"a b\" \t# c", "a b"),
            ("\"a'b\"", "a'b"),
            ("'a\"b'", "a\"b"),
            // Nothing is shell's in single quotes.
            (r"'$a`b\'", r"$a`b\"),
        ] {
            let (entries, other) = parse_dmcrypt(&format!("target=t\nkey=old\nkey={value}\n"));
            assert_eq!(entries[0].key.as_deref(), Some(read), "{value}");
            assert_eq!(other, [""; 0], "{value}");
        }
        for value in [
            "a b",
            " # x",
            "'a'b",
            "'a' b",
            "\"a\"\"b\"",
            "'a",
            "\"a",
            "'",
            "$a",
            "a`b`",
            r"a\b",
            "\"$a\"",
            r#""a\"b""#,
        ] {
            let line = format!("key={value}");
            let (entries, other) = parse_dmcrypt(&format!("target=t\nkey=old\n \t{line}\r\n"));
            assert_eq!(entries[0].key.as_deref(), Some("old"), "{value}");
            assert_eq!(other, [line.trim()], "{value}");
        }
    }

    #[test]
    fn dmcrypt_lines() {
        // autorewritten
        // Every setting has its own field; the last line of one counts, and
        // an empty value takes the setting back.
        let (entries, other) = parse_dmcrypt(
            "target=t\nsource=1\nkey=2\nheader=3\nloop_file=4\nremdev=5\noptions=6\n\
             swap=\nsource=a\nsource=b\nkey=a\nkey=\nheader=a\nheader=''\n",
        );
        let some = |v: &str| Some(v.to_string());
        assert_eq!(
            entries,
            [
                DmcryptEntry {
                    name: "t".into(),
                    swap: false,
                    source: some("1"),
                    key: some("2"),
                    header: some("3"),
                    loop_file: some("4"),
                    remdev: some("5"),
                    options: some("6"),
                },
                DmcryptEntry {
                    swap: true,
                    source: some("b"),
                    ..DmcryptEntry::default()
                },
            ]
        );
        assert_eq!(other, [""; 0]);
        // Settings that change nothing about the volumes.
        let quiet = "dmcrypt_key_timeout=1\ndmcrypt_max_timeout=1\ndmcrypt_retries=5\n\
                     gpg_options='-q'\npre_mount=x\npost_mount=x\nwait=5\nrc_need=\"a b\"\n\u{a0}\n #x\n";
        assert_eq!(parse_dmcrypt(quiet), (vec![], vec![]));
        // Lines that are none, the whole of each, in their order: a value that
        // is shell even where the name says nothing, a name that is no name or
        // not dmcrypt's, a setting (an empty one too) with no entry to be of.
        let lines = [
            "wait=$a",
            "rc_need=a b",
            "rc_a b=1",
            "source=/dev/sda1",
            "key=",
            "source",
            "key =x",
            "export key=1",
            "=x",
            "Target=x",
            "target=$x",
            "foo=1",
        ];
        assert_eq!(
            parse_dmcrypt(&lines.join("\n")),
            (vec![], lines.map(str::to_string).to_vec())
        );
    }

    /// After a `target=` or `swap=` line that can't be read, the settings are
    /// of an entry nobody knows: none goes to the one before.
    #[test]
    fn dmcrypt_settings_after_an_unreadable_name() {
        let entry = |name: &str, key: &str| DmcryptEntry {
            name: name.into(),
            source: Some(format!("UUID={name}")),
            key: Some(key.into()),
            ..DmcryptEntry::default()
        };
        let settings = [
            "source=UUID=B",
            "key=/etc/k2",
            "header=/h",
            "loop_file=/l",
            "remdev=/r",
            "options=-q",
        ];
        for start in ["target=\"$NAME\"", "swap=`x`", "target='b", "target=b c", r"swap=a\b"] {
            let lost = [&[start], &settings[..]].concat();
            let (entries, other) = parse_dmcrypt(&format!(
                "target=A\nsource=UUID=A\nkey=/etc/k1\n{}\nwait=5\ntarget=C\nsource=UUID=C\nkey=/etc/k3\n",
                lost.join("\n")
            ));
            assert_eq!(entries, [entry("A", "/etc/k1"), entry("C", "/etc/k3")], "{start}");
            assert_eq!(other, lost, "{start}");
        }
    }

    /// The path and mode of `key=`, whether dmcrypt knows the mode, and
    /// `key_file` as crypttab would have it: with no removable device, and
    /// with one.  `:reg` is the plain path; `remdev` is a mode dmcrypt refuses:
    /// that is where the path is, and remdev= says so.
    #[test]
    fn dmcrypt_keys() {
        // autorewritten
        for (key, path, mode, known, plain, on_device) in [
            ("/k", "/k", "reg", true, "/k", "/k:LABEL=K"),
            ("/k:", "/k", "reg", true, "/k", "/k:LABEL=K"),
            ("/k:reg", "/k", "reg", true, "/k", "/k:LABEL=K"),
            ("/k:gpg", "/k", "gpg", true, "/k:gpg", "/k:LABEL=K"),
            ("/k:remdev", "/k", "remdev", false, "/k:remdev", "/k:remdev"),
            ("/k:GPG", "/k", "GPG", false, "/k:GPG", "/k:GPG"),
            ("/a:b:gpg", "/a:b", "gpg", true, "/a:b:gpg", "/a:b:LABEL=K"),
            (":", "", "reg", true, "", ":LABEL=K"),
        ] {
            let mut e = DmcryptEntry {
                key: Some(key.into()),
                ..DmcryptEntry::default()
            };
            assert_eq!(e.key_path_mode(), Some((path, mode)), "{key}");
            assert_eq!(e.key_mode_known(), known, "{key}");
            let key_file = |e: &DmcryptEntry| {
                let j = e.to_json(None, None);
                j.get("key_file")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            assert_eq!(key_file(&e).as_deref(), Some(plain), "{key}");
            e.remdev = Some("LABEL=K".into());
            assert_eq!(key_file(&e).as_deref(), Some(on_device), "{key}");
        }
        let none = DmcryptEntry {
            remdev: Some("LABEL=K".into()),
            ..DmcryptEntry::default()
        };
        assert_eq!(none.key_path_mode(), None);
        assert!(none.key_mode_known());
        let j = none.to_json(None, None);
        assert!(j.get("key_file").unwrap().is_null());
    }

    #[test]
    fn dmcrypt_json() {
        // autorewritten
        let (entries, _) = parse_dmcrypt(
            "target=t\nsource=UUID=1\nkey=/k:gpg\nheader=/h\nloop_file=/l\nremdev=/dev/r\noptions=-r\nswap=s\n",
        );
        assert_eq!(
            entries[0].to_json(Some("vda2"), Some(true)).compact(),
            concat!(
                r#"{"name":"t","type":"target","device":"UUID=1","key_file":"/k:/dev/r","#,
                r#""key_path":"/k","key_mode":"gpg","key_present":true,"header":"/h","#,
                r#""loop_file":"/l","remdev":"/dev/r","cryptsetup_options":"-r","#,
                r#""options":[],"resolves_to":"vda2"}"#
            )
        );
        assert_eq!(
            entries[1].to_json(None, None).compact(),
            concat!(
                r#"{"name":"s","type":"swap","device":null,"key_file":null,"#,
                r#""key_path":null,"key_mode":null,"key_present":null,"header":null,"#,
                r#""loop_file":null,"remdev":null,"cryptsetup_options":null,"#,
                r#""options":["swap"],"resolves_to":null}"#
            )
        );
    }

    // Swaps and mdadm.conf.

    #[test]
    fn swaps() {
        // autorewritten
        let swaps = parse_swaps(
            "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority
/dev/zram0                              partition\t16777212\t0\t\t100
/dev/nvme0n1p1                          partition\t4194300\t\t12\t\t10
/swap\\040file file\\040 1024 0 -2
/odd file 18446744073709551616 -1 x more
bad
/four file 1 2
",
        );
        let got: Vec<(&str, &str, u64, u64, i64)> = swaps
            .iter()
            .map(|s| (&*s.file, &*s.kind, s.size_kib, s.used_kib, s.priority))
            .collect();
        assert_eq!(
            got,
            [
                ("/dev/zram0", "partition", 16_777_212, 0, 100),
                ("/dev/nvme0n1p1", "partition", 4_194_300, 12, 10),
                ("/swap file", r"file\040", 1024, 0, -2),
                // What isn't a number, or is too large, is 0.
                ("/odd", "file", 0, 0, 0),
            ]
        );
        assert_eq!(parse_swaps(""), []);
        // The first line is the heading, whatever it is.
        assert_eq!(parse_swaps("/a file 1 2 3\n"), []);
        assert_eq!(parse_swaps("\n/a\u{a0}file\u{a0}1 2 3\n").len(), 1);
    }

    #[test]
    fn mdadm_conf() {
        // autorewritten
        let conf = parse_mdadm_conf(
            "# mdadm.conf
HOMEHOST <system>
MAILADDR root
ARRAY /dev/md/0  metadata=1.2 UUID=a1b2c3d4:e5f6a7b8:c9d0e1f2:a3b4c5d6
   name=cinqcent:0
ARRAY /dev/md1 level=raid1 num-devices=2 UUID=00000000:11111111:22222222:33333333 # comment
",
        );
        assert_eq!(
            conf.compact(),
            concat!(
                r#"{"arrays":[{"device":"/dev/md/0","metadata":"1.2","#,
                r#""uuid":"a1b2c3d4:e5f6a7b8:c9d0e1f2:a3b4c5d6","name":"cinqcent:0"},"#,
                r#"{"device":"/dev/md1","level":"raid1","num-devices":"2","#,
                r#""uuid":"00000000:11111111:22222222:33333333"}],"#,
                r#""settings":{"homehost":"<system>","mailaddr":"root"}}"#
            )
        );
    }

    #[test]
    fn mdadm_conf_lines() {
        // autorewritten
        for (conf, arrays, settings) in [
            ("", "[]", "{}"),
            // Nothing before it to go on with: a line of its own.
            ("   orphan line\n", "[]", r#"{"orphan":"line"}"#),
            // A comment and a blank line between don't matter; a tab or a
            // space continues, no other white space does.
            (
                "A 1\n\n# x\n \t\n\u{a0}\n\t2 # y\n  3\n\u{a0}B  4 5\n\u{c}C",
                "[]",
                r#"{"a":"1 2 3","b":"4 5","c":""}"#,
            ),
            // A comment begins in a word too.
            ("array a=1#b c=2", r#"[{"a":"1"}]"#, "{}"),
            // ARRAY in any case, but the whole word.
            (
                "aRRay Name=X\nARRAYS x",
                r#"[{"name":"X"}]"#,
                r#"{"arrays":"x"}"#,
            ),
            // A repeated name stays where it was, with its last value.
            (
                "ARRAY /a UUID=1 b=2 uuid=3 /c =z d==e",
                r#"[{"device":"/c","uuid":"3","b":"2","":"z","d":"=e"}]"#,
                "{}",
            ),
            (
                "DEVICE a\nHOMEHOST h\ndevice b  c\n",
                "[]",
                r#"{"device":"b c","homehost":"h"}"#,
            ),
        ] {
            assert_eq!(
                parse_mdadm_conf(conf).compact(),
                format!(r#"{{"arrays":{arrays},"settings":{settings}}}"#),
                "{conf}"
            );
        }
    }

    /// `mount -p` of MidnightBSD 4.1 (BSD night Z, 2026-12-28), which writes
    /// the names' spaces as they are.
    #[test]
    fn mount_p_has_names_with_spaces() {
        let of = |l: &str| {
            let v = parse_mount_p(l);
            assert_eq!(v.len(), 1, "{l:?}");
            (v[0].spec.clone(), v[0].file.clone(), v[0].vfstype.clone(), v[0].options.clone())
        };
        let want = |a: &str, b: &str, c: &str, d: &str| (a.to_string(), b.to_string(), c.to_string(), d.to_string());
        assert_eq!(of("zroot/with space\t/zroot/with space\tzfs\trw,nfsv4acls \t0 0"), want("zroot/with space", "/zroot/with space", "zfs", "rw,nfsv4acls"));
        assert_eq!(of("zroot/a b\t\t/a b\t\t\tzfs\trw\t\t0 0"), want("zroot/a b", "/a b", "zfs", "rw"));
        assert_eq!(of("zroot/a name of many words /mnt/a place of many words zfs\trw,noatime,nfsv4acls \t0 0"), want("zroot/a name of many words", "/mnt/a place of many words", "zfs", "rw,noatime,nfsv4acls"));
        assert_eq!(of("zroot/a name of many words /at\t\t\tzfs\trw,noatime \t0 0"), want("zroot/a name of many words", "/at", "zfs", "rw,noatime"));
        // The plain ones, as before.
        assert_eq!(of("/dev/ufs/rootfs\t\t/\t\t\tufs\trw,noatime \t1 1"), want("/dev/ufs/rootfs", "/", "ufs", "rw,noatime"));
        assert_eq!(of("devfs /dev devfs rw 0 0"), want("devfs", "/dev", "devfs", "rw"));
    }
}
