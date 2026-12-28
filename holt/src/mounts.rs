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
/// the plain settings dmcrypt knows (said, not guessed at).
pub fn parse_dmcrypt(text: &str) -> (Vec<DmcryptEntry>, Vec<String>) {
    // autorewritten
    let mut entries = Vec::new();
    let mut other = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if take_setting(line, &mut entries).is_none() {
            other.push(line.to_string());
        }
    }
    (entries, other)
}

/// Takes LINE's setting into ENTRIES.  None, and nothing done, for a line that
/// isn't a plain setting dmcrypt knows, or is one of an entry before there is
/// any.
fn take_setting(line: &str, entries: &mut Vec<DmcryptEntry>) -> Option<()> {
    // autorewritten
    let (name, value) = line.split_once('=')?;
    if !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return None;
    }
    // An empty value is as good as none, and undoes an earlier one.
    let value = Some(shell_value(value)?).filter(|v| !v.is_empty());
    let slot = match name {
        "target" | "swap" => {
            entries.push(DmcryptEntry {
                name: value.unwrap_or_default(),
                swap: name == "swap",
                ..DmcryptEntry::default()
            });
            return Some(());
        }
        "source" => &mut entries.last_mut()?.source,
        "key" => &mut entries.last_mut()?.key,
        "header" => &mut entries.last_mut()?.header,
        "loop_file" => &mut entries.last_mut()?.loop_file,
        "remdev" => &mut entries.last_mut()?.remdev,
        "options" => &mut entries.last_mut()?.options,
        _ if DMCRYPT_OTHER.contains(&name) || name.starts_with("rc_") => return Some(()),
        _ => return None,
    };
    *slot = value;
    Some(())
}

/// A shell word's value: quotes taken off, a trailing comment dropped.  None
/// for what isn't one plain word (`$`, backquotes, an unclosed quote): dmcrypt
/// evals each line, and that is shell this reader won't guess at.
fn shell_value(v: &str) -> Option<String> {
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

    /// The end of the kernel's options, whatever is in it.
    #[test]
    fn kernel_subvol_is_the_rest() {
        for (opts, sv) in [
            ("rw,subvolid=256,subvol=/a,b", Some("/a,b")),
            ("rw,subvol=/a\\040b,subvol=c", Some("/a\\040b,subvol=c")),
            ("subvol=/", Some("/")),
            ("rw,subvolid=5", None),
        ] {
            assert_eq!(kernel_subvol(opts), sv, "{opts}");
        }
    }

    /// As mount 2.41.5 has them.
    #[test]
    fn last_value_as_mount_has_it() {
        for (opts, value) in [
            ("ro,k=a", Some("a")),
            ("k=a,k=b", Some("b")),
            (r#"k=a,k="b,c",ro"#, Some("b,c")),
            (r#"k=a,k="b"#, Some("a")),
            (r#"k=a,k="b,k=c"#, Some("a")),
            (r#"k=a,x="b,k=c"#, Some("a")),
            (r#"k=a,k=b""#, Some("a")),
            (r#"k=a,k="b",c""#, Some("b")),
            (r#"x="a,k=b"#, None),
        ] {
            assert_eq!(last_value(opts, "k="), value, "{opts}");
        }
    }

    const MOUNTINFO: &str = "22 1 0:21 / /sys rw,nosuid,nodev,noexec,relatime shared:7 - sysfs sysfs rw
26 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme1n1p2 rw,errors=remount-ro
27 26 259:1 / /boot/efi rw,relatime shared:2 - vfat /dev/nvme1n1p1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro
28 26 0:30 /@home /home rw,relatime shared:3 - btrfs /dev/vda5 rw,space_cache=v2,subvolid=257,subvol=/@home
29 26 0:40 / /mnt/my\\040disk rw master:1 propagate_from:2 - xfs /dev/sdb1 rw
30 26 0:41 / /tmp rw - tmpfs tmpfs rw
bogus line
31 x 0:1 / / - ext4 a b
";

    #[test]
    fn mountinfo() {
        let m = parse_mountinfo(MOUNTINFO);
        assert_eq!(m.len(), 6);
        assert_eq!(m[1].target, "/");
        assert_eq!(m[1].devno, "259:2");
        assert_eq!(m[1].source, "/dev/nvme1n1p2");
        assert_eq!(m[1].super_options, "rw,errors=remount-ro");
        assert_eq!(m[3].root, "/@home");
        assert_eq!(m[3].btrfs_subvol().as_deref(), Some("/@home"));
        assert_eq!(m[1].btrfs_subvol(), None);
        // Optional fields before the "-" are skipped, escapes undone.
        assert_eq!(m[4].target, "/mnt/my disk");
        assert_eq!(m[4].fstype, "xfs");
        let layout: Vec<&str> = m
            .iter()
            .filter(|x| is_layout_mount(x))
            .map(|x| x.target.as_str())
            .collect();
        assert_eq!(layout, vec!["/", "/boot/efi", "/home", "/mnt/my disk"]);
        let j = m[1].to_json(Some("nvme1n1p2"), Some((100, 40, 30)));
        assert_eq!(j.get("used_bytes").and_then(Value::as_u64), Some(60));
        assert_eq!(j.get("available_bytes").and_then(Value::as_u64), Some(30));
        assert_eq!(j.get("device").and_then(Value::as_str), Some("nvme1n1p2"));
        assert!(m[0].to_json(None, None).get("size_bytes").is_none());
    }

    /// Which mounts can be reached (audit exec-2-only): B's tree (40, 41)
    /// with A's root mounted over it (50) and A's ESP on that (51); a disk
    /// over A's /data (61 on 60); a /srv mount (71) that a later mount at
    /// /srv's parent covers (72, on the same parent).
    #[test]
    fn hidden_mounts() {
        let m = parse_mountinfo(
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
        let hid: Vec<u32> = m.iter().filter(|x| hidden(&m, x)).map(|x| x.id).collect();
        assert_eq!(hid, [40, 41, 60, 71]);
        // The kernel's order isn't needed: the same list backwards.
        let r: Vec<Mount> = m.iter().rev().cloned().collect();
        let hid: Vec<u32> = r.iter().filter(|x| hidden(&r, x)).map(|x| x.id).collect();
        assert_eq!(hid, [71, 60, 41, 40]);
        // A list with no mount IDs (the BSDs') hides nothing; nor does an
        // ordinary system's.
        let bsd: Vec<Mount> = m
            .iter()
            .map(|x| Mount {
                id: 0,
                parent: 0,
                ..x.clone()
            })
            .collect();
        assert!(!bsd.iter().any(|x| hidden(&bsd, x)));
        let plain = parse_mountinfo(MOUNTINFO);
        assert!(!plain.iter().any(|x| hidden(&plain, x)));
        let ostree = parse_mountinfo(OSTREE);
        assert!(!ostree.iter().any(|x| hidden(&ostree, x)));
    }

    /// Who hides a mount: the top of the stack at its place, or of the
    /// stack over a directory above it; of several, the one nearest the
    /// root, which is what a look-up of the path meets.
    #[test]
    fn covering_mounts() {
        let m = parse_mountinfo(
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
        let by = |id: u32| {
            let x = m.iter().find(|x| x.id == id).unwrap();
            covered_by(&m, x).map(|c| c.id)
        };
        assert_eq!([22, 30, 31, 32].map(by), [None, Some(32), Some(32), None]);
        // /a's stack covers all below it, whatever else is over them; not /ab.
        assert_eq!([40, 41, 42, 43].map(by), [Some(45); 4]);
        assert_eq!([44, 45, 50].map(by), [Some(45), None, None]);
        let seen = |at: &str| seen_at(&m, at).map(|x| x.id);
        assert_eq!(
            ["/", "/srv", "/a", "/a/b", "/ab", "/none"].map(seen),
            [Some(22), Some(32), Some(45), None, Some(50), None]
        );
        // With no mount IDs the last at a place is seen, and none is hidden.
        let bsd: Vec<Mount> = m
            .iter()
            .map(|x| Mount {
                id: 0,
                parent: 0,
                ..x.clone()
            })
            .collect();
        assert!(bsd.iter().all(|x| covered_by(&bsd, x).is_none()));
        assert_eq!(
            seen_at(&bsd, "/srv").map(|x| x.source.as_str()),
            Some("tmpfs")
        );
    }

    /// Whether a visible mount shows what another one does: the same
    /// filesystem from the same directory or one above it, with nothing
    /// else mounted over that directory there.
    #[test]
    fn mounts_that_show_another() {
        let m = parse_mountinfo(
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
        let of = |id: u32| m.iter().find(|x| x.id == id).unwrap();
        let shows = |v: u32, x: u32| shows(&m, of(v), of(x));
        // The top level shows @home; not @srv, another disk being mounted
        // over it there; a subvolume shows nothing of its neighbour.
        assert!(shows(24, 23) && !shows(24, 26) && !shows(22, 23));
        // / shows ct1, though a bind of the directory above it on itself is
        // mounted there: that shows it too.
        assert!(shows(22, 27) && shows(28, 27) && !shows(27, 28));
        // A bind of the whole on itself, and one of a directory of it.
        assert!(shows(41, 40) && !shows(42, 40) && shows(41, 42));
        // systemd-sysext's overlay: /usr is a layer of it.
        assert!(shows(51, 50) && !shows(51, 40) && !shows(50, 51));
        let other = Mount {
            super_options: "ro,lowerdir=/run/ext/usr:/usr2".into(),
            ..of(51).clone()
        };
        assert!(!super::shows(&m, &other, of(50)));
    }

    /// A mount that is a view of its own mount point.
    #[test]
    fn views_of_their_own_place() {
        let views = |target: &str, rest: &str| {
            parse_mountinfo(&format!("51 50 0:60 / {target} ro - {rest}\n"))[0].views_its_place()
        };
        assert!(views("/usr", "overlay sysext ro,lowerdir=/run/a:/usr"));
        assert!(views(
            "/usr",
            "overlay sysext ro,lowerdir+=/run/a,lowerdir+=/usr/"
        ));
        assert!(views(
            "/etc",
            "overlay overlay rw,lowerdir=/run/a,upperdir=/etc,workdir=/w"
        ));
        assert!(views("/a:b", "overlay o ro,lowerdir=/x:/a\\134:b"));
        assert!(views("/home/bob", "ecryptfs /home/bob rw"));
        // A union's branches; not a share's path on its server.
        assert!(views("/srv", "fuse.mergerfs /mnt/b:/srv rw"));
        assert!(views("/srv", "fuse.mhddfs /srv;/mnt/b rw"));
        assert!(views("/a:/b", "fuse.bindfs /a:/b rw"));
        assert!(!views("/srv", "fuse.mergerfs srv:mnt/b rw"));
        assert!(!views("/srv", "fuse.mergerfs /srv/a:/srv/b rw"));
        assert!(!views("/srv", "fuse.sshfs me@nas:/srv rw"));
        assert!(!views("/srv", "fuse.rclone :local:/srv rw"));
        assert!(!views("/srv", "nfs4 nas:/srv rw"));
        assert!(!views(
            "/usr",
            "overlay sysext ro,lowerdir=/run/a:/usr/share"
        ));
        assert!(!views(
            "/usr",
            "overlay overlay rw,lowerdir=/run/a,workdir=/usr"
        ));
        assert!(!views("/home/bob", "ecryptfs /home/.ecryptfs/bob rw"));
        assert!(!views("/", "tmpfs tmpfs rw"));
        // Of a directory there, or below.
        let within = |rest: &str| {
            parse_mountinfo(&format!("51 50 0:60 / /srv rw - {rest}\n"))[0].views_in("/srv")
        };
        assert!(within("overlay overlay rw,lowerdir=/a:/srv/base"));
        assert!(within("overlay overlay rw,lowerdir=/a,upperdir=/srv"));
        assert!(within("fuse.bindfs /srv/base rw"));
        assert!(within("fuse.mergerfs /mnt/b:/srv/a rw"));
        assert!(!within("fuse.mergerfs /mnt/b:/srv2 rw"));
        assert!(!within(
            "overlay overlay rw,lowerdir=/srv2:/a,workdir=/srv/w"
        ));
        assert!(!within("ext4 /dev/sdb1 rw"));
        assert_eq!(lower_dirs(r"/a:/b\:c:/d\\e"), ["/a", "/b:c", r"/d\e"]);
    }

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

    #[test]
    fn aliases() {
        let m = parse_mountinfo(OSTREE);
        let all: Vec<&Mount> = m.iter().filter(|x| is_layout_mount(x)).collect();
        assert_eq!(all.len(), 9);
        let alias = |t: &str| {
            alias_of(all.iter().find(|x| x.target == t).unwrap(), &all).map(|a| a.target.as_str())
        };
        assert_eq!(alias("/etc"), Some("/sysroot"));
        assert_eq!(
            alias("/sysroot/ostree/deploy/default/var"),
            Some("/sysroot")
        );
        // Subvolumes' own roots, the top level among them, never are.
        for t in ["/sysroot", "/var", "/var/home", "/mnt/top"] {
            assert_eq!(alias(t), None, "{t}");
        }
        assert_eq!(alias("/boot"), None);
        assert_eq!(alias("/data"), Some("/boot"));
        // A directory of a filesystem mounted nowhere else is all there is of it.
        assert_eq!(alias("/lone"), None);
        assert!(m[2].is_subvolume_root());
        assert!(!m[1].is_subvolume_root());
        assert!(strictly_under("/a/b", "/"));
        assert!(!strictly_under("/", "/"));
        assert!(!strictly_under("/ab", "/a"));
    }

    #[test]
    fn escapes() {
        assert_eq!(unescape("a\\040b\\011c\\012d\\134e"), "a b\tc\nd\\e");
        assert_eq!(unescape("\\04"), "\\04");
        assert_eq!(unescape("\\999"), "\\999");
        assert_eq!(unescape("\\400"), "\\400");
        assert_eq!(unescape("plain"), "plain");
        assert_eq!(unescape("end\\"), "end\\");
    }

    /// A complete escape as the field's last 4 bytes decodes (a path that
    /// ends in a space); a cut-off one stays as it is.
    #[test]
    fn escape_at_the_end() {
        assert_eq!(unescape("/mnt/trailing\\040"), "/mnt/trailing ");
        assert_eq!(unescape("\\040"), " ");
        assert_eq!(unescape("/mnt/my\\040dir"), "/mnt/my dir");
        assert_eq!(unescape("/mnt/cut\\04"), "/mnt/cut\\04");
        assert_eq!(unescape("/mnt/cut\\0"), "/mnt/cut\\0");
        assert_eq!(unescape("/mnt/cut\\"), "/mnt/cut\\");
        assert_eq!(unescape("\\040\\040\\011\\134"), "  \t\\");
        assert_eq!(unescape("a\\134\\040"), "a\\ ");
        let m = parse_mountinfo("30 26 0:40 / /mnt/a\\040b\\040 rw - tmpfs tmpfs\\040x rw\n");
        assert_eq!(
            (m[0].target.as_str(), m[0].source.as_str()),
            ("/mnt/a b ", "tmpfs x")
        );
    }

    #[test]
    fn fstab() {
        let f = parse_fstab(
            "# /etc/fstab: static file system information.
#
# <file system> <mount point>   <type>  <options>       <dump>  <pass>
# / was on /dev/vda3 during installation
UUID=2f1c0c47-3a54-4b3e-9e7c-1d2b3c4d5e6f /               btrfs   defaults,subvol=@rootfs 0       0
# /boot was on /dev/vda1 during installation
UUID=0d6e... /boot           ext4    defaults        0       2
/dev/mapper/vg0-swap none swap sw 0 0
/dev/sr0        /media/cdrom0   udf,iso9660 user,noauto     0       0
LABEL=My\\040Data /data xfs
short line
",
        );
        assert_eq!(f.len(), 5);
        assert_eq!(f[0].options, "defaults,subvol=@rootfs");
        assert_eq!(f[1].passno, 2);
        assert_eq!(f[2].file, "none");
        assert_eq!(f[4].spec, "LABEL=My Data");
        assert_eq!(f[4].options, "defaults");
        assert_eq!(f[4].freq, 0);
        let j = f[1].to_json(Some("vda1"));
        assert_eq!(j.get("resolves_to").and_then(Value::as_str), Some("vda1"));
        assert_eq!(j.get("type").and_then(Value::as_str), Some("ext4"));
    }

    /// Audit r2names-1: fstab(5)'s fields are separated by spaces and tabs
    /// only (libmount, getmntent); a no-break or ideographic space is a
    /// character of the label or mount point it's in.
    #[test]
    fn audit_r2names1_fstab_splits_on_space_and_tab_only() {
        let f = parse_fstab(
            "LABEL=Mes\u{a0}photos /data ext4 defaults 0 2\nUUID=x\t/mnt/a\u{3000}b\text4 defaults 0 2\n",
        );
        let got: Vec<(&str, &str, &str)> = f
            .iter()
            .map(|e| (e.spec.as_str(), e.file.as_str(), e.vfstype.as_str()))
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
        let f = parse_fstab(
            "a / ext4\nb // ext4\nc /home/ ext4\nd //home ext4\ne /./home/. ext4\nf /a//b\\040c/ ext4\ng /a/../b/ ext4\nh none swap\ni swap/ swap\n",
        );
        let got: Vec<&str> = f.iter().map(|e| e.file.as_str()).collect();
        assert_eq!(
            got,
            [
                "/", "/", "/home", "/home", "/home", "/a/b c", "/a/../b", "none", "swap/"
            ]
        );
    }

    /// crypttab's fields too: a no-break space is the name's.
    #[test]
    fn crypttab_splits_on_ascii_white_space_only() {
        let c = parse_crypttab("data\u{a0}2 UUID=abcd none luks\r\n");
        assert_eq!(c.len(), 1);
        assert_eq!(
            (
                c[0].name.as_str(),
                c[0].device.as_str(),
                c[0].options.as_str()
            ),
            ("data\u{a0}2", "UUID=abcd", "luks")
        );
    }

    #[test]
    fn crypttab() {
        let c = parse_crypttab(
            "# <target name> <source device> <key file> <options>\nvda5_crypt UUID=abcd none luks,discard\nhome /dev/sdb1 /etc/keys/home.key luks\nswap /dev/sdc1 /dev/urandom swap,cipher=aes-xts-plain64\nlonely\nnokey UUID=x\n",
        );
        assert_eq!(c.len(), 4);
        let j = c[0].to_json(Some("vda5"));
        assert!(j.get("key_file").unwrap().is_null());
        assert_eq!(
            j.get("options"),
            Some(&Value::from(vec!["luks", "discard"]))
        );
        assert_eq!(
            c[1].to_json(None).get("key_file").and_then(Value::as_str),
            Some("/etc/keys/home.key")
        );
        assert_eq!(c[3].key, "none");
        assert_eq!(c[3].to_json(None).get("options"), Some(&Value::Arr(vec![])));
    }

    #[test]
    fn dmcrypt() {
        let (e, other) = parse_dmcrypt(
            "# /etc/conf.d/dmcrypt\n#dmcrypt_retries=5\ndmcrypt_key_timeout=1\nsource='/dev/sdz9'\n\n\
             target=crypthome\nsource='UUID=1111-2222'\nkey='/etc/keys/home.key'\n\
             target=\"cryptdata\"  # the data volume\nsource=/dev/sdb1\nkey='/root/k.gpg:gpg'\noptions='--readonly'\n\
             swap=crypt-swap\nsource='/dev/sda2'\nkey=/dev/urandom\nwait=5\n\
             target=usb\nsource='LABEL=data'\nkey='/keys/usb.key'\nremdev='LABEL=KEYS'\n\
             target=bad\nsource=/dev/sdc1\nkey='/keys/usb.key:remdev'\n\
             target=plain\nsource=/dev/sdc2\nkey='/k:reg'\n\
             swap=s2\nsource=/dev/sdc3\n\
             if [ -e /x ]; then target=y; fi\nkey=\"$HOME/k\"\nfoo=bar\n",
        );
        assert_eq!(e.len(), 7, "{e:?}");
        assert_eq!(
            e[0],
            DmcryptEntry {
                name: "crypthome".into(),
                source: Some("UUID=1111-2222".into()),
                key: Some("/etc/keys/home.key".into()),
                ..DmcryptEntry::default()
            }
        );
        assert_eq!(e[0].key_path_mode(), Some(("/etc/keys/home.key", "reg")));
        assert_eq!(e[1].name, "cryptdata");
        assert_eq!(e[1].key_path_mode(), Some(("/root/k.gpg", "gpg")));
        assert_eq!(e[1].options.as_deref(), Some("--readonly"));
        assert!(e[2].swap);
        // remdev= is where key='s path is, not a mode: a reg key there,
        // written as crypttab's path:device.
        assert_eq!(e[3].key_path_mode(), Some(("/keys/usb.key", "reg")));
        assert_eq!(e[3].remdev.as_deref(), Some("LABEL=KEYS"));
        assert!(e[3].key_mode_known());
        let j = e[3].to_json(None, None);
        assert_eq!(
            j.get("key_file").and_then(Value::as_str),
            Some("/keys/usb.key:LABEL=KEYS")
        );
        assert_eq!(
            j.get("key_path").and_then(Value::as_str),
            Some("/keys/usb.key")
        );
        assert_eq!(j.get("key_mode").and_then(Value::as_str), Some("reg"));
        // `:remdev` is a mode dmcrypt refuses; `:reg` is the plain path.
        assert_eq!(e[4].key_path_mode(), Some(("/keys/usb.key", "remdev")));
        assert!(!e[4].key_mode_known());
        assert_eq!(
            e[4].to_json(None, None)
                .get("key_file")
                .and_then(Value::as_str),
            Some("/keys/usb.key:remdev")
        );
        assert_eq!(
            e[5].to_json(None, None)
                .get("key_file")
                .and_then(Value::as_str),
            Some("/k")
        );
        assert!(e[6].swap && e[6].key.is_none() && e[6].key_mode_known());
        assert!(
            e[6].to_json(None, None)
                .get("key_file")
                .is_some_and(Value::is_null)
        );
        // A source= before any target=, shell, a $ value, an unknown name.
        assert_eq!(
            other,
            vec![
                "source='/dev/sdz9'",
                "if [ -e /x ]; then target=y; fi",
                "key=\"$HOME/k\"",
                "foo=bar"
            ]
        );
        let j = e[0].to_json(Some("vda2"), Some(true));
        assert_eq!(
            j.get("device").and_then(Value::as_str),
            Some("UUID=1111-2222")
        );
        assert_eq!(
            j.get("key_file").and_then(Value::as_str),
            Some("/etc/keys/home.key")
        );
        assert_eq!(j.get("options"), Some(&Value::Arr(vec![])));
        assert_eq!(j.get("key_present").and_then(Value::as_bool), Some(true));
        let j = e[2].to_json(None, None);
        assert_eq!(j.get("type").and_then(Value::as_str), Some("swap"));
        assert_eq!(j.get("options"), Some(&Value::from(vec!["swap"])));
        assert!(j.get("resolves_to").unwrap().is_null());
    }

    #[test]
    fn swaps() {
        let s = parse_swaps(
            "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/zram0                              partition\t16777212\t0\t\t100\n/dev/nvme0n1p1                          partition\t4194300\t\t0\t\t10\n/swap\\040file file 1024 0 -2\nbad\n",
        );
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].file, "/dev/zram0");
        assert_eq!(s[0].priority, 100);
        assert_eq!(s[1].size_kib, 4_194_300);
        assert_eq!(s[2].file, "/swap file");
        assert_eq!(s[2].priority, -2);
        assert!(parse_swaps("").is_empty());
    }

    #[test]
    fn mdadm_conf() {
        let v = parse_mdadm_conf(
            "# mdadm.conf
HOMEHOST <system>
MAILADDR root
ARRAY /dev/md/0  metadata=1.2 UUID=a1b2c3d4:e5f6a7b8:c9d0e1f2:a3b4c5d6
   name=cinqcent:0
ARRAY /dev/md1 level=raid1 num-devices=2 UUID=00000000:11111111:22222222:33333333 # comment
",
        );
        assert_eq!(
            v.at(&["arrays", "0", "device"]).and_then(Value::as_str),
            Some("/dev/md/0")
        );
        assert_eq!(
            v.at(&["arrays", "0", "metadata"]).and_then(Value::as_str),
            Some("1.2")
        );
        assert_eq!(
            v.at(&["arrays", "0", "name"]).and_then(Value::as_str),
            Some("cinqcent:0")
        );
        assert_eq!(
            v.at(&["arrays", "1", "level"]).and_then(Value::as_str),
            Some("raid1")
        );
        assert_eq!(
            v.at(&["arrays", "1", "uuid"]).and_then(Value::as_str),
            Some("00000000:11111111:22222222:33333333")
        );
        assert_eq!(
            v.at(&["settings", "homehost"]).and_then(Value::as_str),
            Some("<system>")
        );
        assert_eq!(
            v.at(&["settings", "mailaddr"]).and_then(Value::as_str),
            Some("root")
        );
        let e = parse_mdadm_conf("   orphan continuation\n");
        assert_eq!(
            e.at(&["settings", "orphan"]).and_then(Value::as_str),
            Some("continuation")
        );
    }
}
