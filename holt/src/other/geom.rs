//! What GEOM (`FreeBSD`) stacks on the disks and `bko-holt` can't make again:
//! a mirror or stripe of gmirror(8), gstripe(8), graid(8) and the like, a
//! journal of gjournal(8), a BSD disklabel's partitions in an MBR slice or on
//! a bare disk.  `load` finds nothing of them in the layout, so whoever backs
//! such a system up has to hear of it from `dump`, not at the restore.

use crate::json::Value;
use crate::load::codes::{Note, NoteCode, Problem, ProblemCode};
use crate::load::commands::Cmd;
use crate::mounts::FstabEntry;
use crate::sys::Sys;

/// One provider of `sysctl kern.geom.conftxt`: its class, its name, and the
/// scheme of the table it is a partition of (GPT, MBR, EBR, BSD).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Provider<'a> {
    class: &'a str,
    name: &'a str,
    scheme: Option<&'a str>,
}

/// The provider NAME and what it stands on, down to the disk; empty when
/// CONFTXT has no such provider.  (A mirror is there under each of its disks:
/// the first.)
fn stack<'a>(conftxt: &'a str, name: &str) -> Vec<Provider<'a>> {
    let mut at: Vec<Provider<'a>> = Vec::new();
    for l in conftxt.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        let (Some(Ok(depth)), Some(class), Some(n)) =
            (w.first().map(|d| d.parse::<usize>()), w.get(1), w.get(2))
        else {
            continue;
        };
        at.truncate(depth);
        at.push(Provider {
            class,
            name: n,
            scheme: w
                .iter()
                .position(|x| *x == "xs")
                .and_then(|i| w.get(i + 1).copied()),
        });
        if *n == name {
            at.reverse();
            return at;
        }
    }
    Vec::new()
}

/// The provider that SPEC, a label (/dev/ufs/X, /dev/ufsid/X, /dev/label/X),
/// is of, when that is a GELI one or a whole disk, whose contents the
/// partitions' names (`freebsd::resolve`) don't show: /dev/ada1p4.eli.
pub(super) fn labelled(sys: &Sys, spec: &str) -> Option<String> {
    let name = spec.strip_prefix("/dev/")?;
    let of_content = ["ufs/", "ufsid/", "msdosfs/", "ext2fs/"];
    if !of_content.iter().any(|d| name.starts_with(d)) {
        return None;
    }
    let conftxt = sys.run("sysctl", &["-n", "kern.geom.conftxt"])?;
    let on = stack(&conftxt, name);
    let under = on.iter().find(|p| p.class != "LABEL")?;
    matches!(under.class, "ELI" | "DISK").then(|| format!("/dev/{}", under.name))
}

/// What of STACK (`stack`'s) `load` doesn't make, for a message: "on
/// mirror/gm0, a gmirror(8) volume".
fn unmade(stack: &[Provider<'_>]) -> Option<String> {
    stack.iter().enumerate().find_map(|(i, p)| {
        let tool = match p.class {
            "MIRROR" => "gmirror(8)",
            "STRIPE" => "gstripe(8)",
            "CONCAT" => "gconcat(8)",
            "RAID" => "graid(8)",
            "RAID3" => "graid3(8)",
            "JOURNAL" => "gjournal(8)",
            "VIRSTOR" => "gvirstor(8)",
            "SHSEC" => "gshsec(8)",
            "MULTIPATH" => "gmultipath(8)",
            "CACHE" => "gcache(8)",
            "VINUM" => "gvinum(8)",
            "BDE" => "gbde(8)",
            "LINUX_LVM" => "geom_linux_lvm(4)",
            "PART" if p.scheme == Some("BSD") => {
                let on = stack.get(i + 1).map_or("the disk", |x| x.name);
                return Some(format!("a partition of the BSD disklabel on {on}"));
            }
            // (Tables that load doesn't write: APPLE, BSD64.)
            "PART" if !matches!(p.scheme, Some("GPT" | "MBR" | "EBR") | None) => {
                let on = stack.get(i + 1).map_or("the disk", |x| x.name);
                let table = p.scheme.unwrap_or_default();
                return Some(format!("a partition of the {table} partition table on {on}"));
            }
            _ => return None,
        };
        Some(if i == 0 {
            format!("a {tool} volume")
        } else {
            format!("on {}, a {tool} volume", p.name)
        })
    })
}

/// The /dev name of the device spec SPEC, where a disk may hold it: not a
/// memory disk's, a CD's or a FUSE file system's.
fn provider(spec: &str) -> Option<&str> {
    let n = spec.strip_prefix("/dev/")?;
    let unit = |p: &str| {
        n.strip_prefix(p)
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
    };
    (!n.starts_with("fuse") && !["md", "cd"].into_iter().any(unit)).then_some(n)
}

/// What `dump` found of a mount whose device it has on none of its disks:
/// `load` can't make that device again.
pub(super) struct Unplaced {
    /// Where it is mounted.
    pub file: String,
    pub spec: String,
    /// What the device is: "a gmirror(8) volume".
    pub what: String,
}

/// Each of MOUNTS (`mount -p`'s) that stands on something the dump has on no
/// disk (KNOWN says which it has).
pub(super) fn unplaced(
    sys: &Sys,
    mounts: &[FstabEntry],
    known: &dyn Fn(&str) -> bool,
) -> Vec<Unplaced> {
    let left: Vec<(&FstabEntry, &str)> = mounts
        .iter()
        .filter(|m| !known(&m.spec))
        .filter_map(|m| Some((m, provider(&m.spec)?)))
        .collect();
    if left.is_empty() {
        return Vec::new();
    }
    let conftxt = sys
        .ask("sysctl", &["-n", "kern.geom.conftxt"])
        .unwrap_or_default();
    left.into_iter()
        .filter_map(|(m, p)| {
            let on = stack(&conftxt, p);
            // (A UFS on a ZFS volume itself is the ZFS part's matter.  A volume
            // is GEOM's only with `volmode=geom`.)
            let volume = m.vfstype == "ufs"
                && p.starts_with("zvol/")
                && on.first().is_none_or(|v| v.class == "ZFS::ZVOL");
            if volume || on.last().is_some_and(|d| d.class == "MD") {
                return None;
            }
            Some(Unplaced {
                file: m.file.clone(),
                spec: m.spec.clone(),
                what: unmade(&on)
                    .unwrap_or_else(|| "which the dump finds on none of its disks".into()),
            })
        })
        .collect()
}

/// `dump`'s warning of each file system of MOUNTS (`mount -p`'s, in the order
/// they were mounted) that a later one covers: no backup of files reads it.
pub(super) fn warn_covered(sys: &Sys, mounts: &[FstabEntry]) {
    let below = |file: &str, top: &str| {
        file == top
            || file
                .strip_prefix(top)
                .is_some_and(|r| r.starts_with('/') || top == "/")
    };
    for (i, m) in mounts.iter().enumerate() {
        if !matches!(m.vfstype.as_str(), "ufs" | "zfs" | "msdosfs" | "ext2fs") {
            continue;
        }
        // (unionfs shows what is below it.)
        let over = mounts[i + 1..]
            .iter()
            .find(|o| o.vfstype != "unionfs" && below(&m.file, &o.file));
        if let Some(o) = over {
            sys.warn(format!("{} is mounted at {}, and {} was mounted over it at {} later: a backup doesn't have what is on {}. Unmount what covers it, then dump and back up again", m.spec, m.file, o.spec, o.file, m.spec));
        }
    }
}

/// The mount of MOUNTS (a dump's) that is seen at FILE: the last one there.
fn top<'a>(mounts: &'a [Value], file: &str) -> Option<&'a Value> {
    let there = |m: &&Value| m.get_str("target") == Some(file);
    mounts.iter().rev().find(there)
}

/// A UFS or FAT that load makes again and that was mounted nowhere when the
/// dump was made, or was covered by another at the same place (`warn_covered`
/// warns of that), or a GELI provider that wasn't attached: no backup of files
/// has what is on it.
pub(super) struct Unmounted {
    pub dev: String,
    /// Its type, and its label where it has one.
    is: String,
    /// A GELI provider that wasn't attached.
    shut: bool,
    covered: bool,
    /// Its line of fstab: the mount point, and ", noauto" where it is that.
    line: Option<(String, &'static str)>,
}

impl Unmounted {
    /// " (fstab's line for /data, noauto)".
    fn line_said(&self) -> String {
        self.line
            .as_ref()
            .map_or_else(String::new, |(f, how)| format!(" (fstab's line for {f}{how})"))
    }
}

/// The `Unmounted` of STORAGE, a dump's; no file systems where it doesn't
/// know the mounts.  Not an ESP: the boot stage sees to it.
pub(super) fn unmounted(storage: &Value) -> Vec<Unmounted> {
    let mounts = storage.arr_at(&["mounts"]);
    let known = mounts.iter().any(|m| m.get_str("target") == Some("/"));
    let disks = storage.arr_at(&["disks"]);
    disks
        .iter()
        .flat_map(|d| std::iter::once(d).chain(d.arr_at(&["partitions"])))
        .filter_map(|d| {
            let dev = d.get_str("name")?;
            let mut c = d.get("content")?;
            let geli = d.get("geli").filter(|_| c.get_str("type") == Some("geli"));
            let shut = geli.is_some_and(|g| g.get("attached") == Some(&Value::Bool(false)));
            if let Some(inside) = geli.and_then(|g| g.get("content")).filter(|_| !shut) {
                c = inside;
            }
            let ty = c.get_str("type")?;
            let files = ty == "ufs" || ty == "vfat" && !crate::load::unbacked::is_esp(d);
            let ours = shut || known && files;
            let of_dev = |m: &&Value| m.get_str("device") == Some(dev);
            let mut at = mounts.iter().filter(of_dev).filter_map(|m| m.get_str("target"));
            let covered = mounts.iter().any(|m| of_dev(&m));
            if !ours || at.any(|f| top(mounts, f).is_some_and(|m| of_dev(&m))) {
                return None;
            }
            let label = c.get_str("label").filter(|l| !l.is_empty());
            let is = match label {
                _ if shut => "GELI provider".to_string(),
                Some(l) => format!("{ty} \"{l}\""),
                None => ty.to_string(),
            };
            let line = storage
                .arr_at(&["fstab"])
                .iter()
                .find(|e| e.get_str("resolves_to") == Some(dev));
            Some(Unmounted {
                dev: dev.to_string(),
                is,
                shut,
                covered,
                line: line.and_then(|e| {
                    let opts = e.get_str("options").unwrap_or_default();
                    let off = opts.split(',').any(|o| o == "noauto");
                    Some((e.get_str("file")?.to_string(), if off { ", noauto" } else { "" }))
                }),
            })
        })
        .collect()
}

/// `dump`'s warning of the `unmounted` of STORAGE: at the restore it is too
/// late.
pub(super) fn warn_unmounted(sys: &Sys, storage: &Value) {
    for u in unmounted(storage).into_iter().filter(|u| !u.covered) {
        let (isnt, then) = if u.shut {
            ("attached", "attach and mount it")
        } else {
            ("mounted", "mount it")
        };
        sys.warn(format!("{}: its {} isn't {isnt}{}: a backup doesn't have what is on it, and bko-holt load makes it anew, empty. If it holds data, {then}, then dump and back up again (or back it up another way)", u.dev, u.is, u.line_said()));
    }
}

/// Whether FILE is mounted at every start: an fstab line without noauto.
fn at_start(fstab: &[Value], file: &str) -> bool {
    fstab.iter().any(|e| {
        e.get_str("file") == Some(file)
            && !e
                .get_str("options")
                .unwrap_or_default()
                .split(',')
                .any(|o| o == "noauto")
    })
}

/// `dump`'s warnings of the `unplaced`, with FSTAB as the dump has it.
pub(super) fn warn_unplaced(sys: &Sys, unplaced: &[Unplaced], fstab: &Value) {
    let fstab = fstab.as_array().map_or(&[][..], |a| a);
    for u in unplaced {
        let what = format!("{} is mounted from {}, {}", u.file, u.spec, u.what);
        let name = u.spec.trim_start_matches("/dev/");
        if u.file == "/" {
            sys.warn_refused(format!("{what}: bko-holt load can't make that again and refuses this layout, so this backup can't bring the system back onto new disks (its files can be restored by hand)"), None);
        } else if at_start(fstab, &u.file) {
            sys.warn_refused(format!("{what}: bko-holt load can't make that again and refuses this layout unless given --accept-empty {name}, which restores the files of {} into the file system above it", u.file), Some("--accept-empty"));
        } else {
            sys.warn(format!("{what}: bko-holt load doesn't make that again; what the backup has of {} goes into the file system above it", u.file));
        }
    }
}

impl crate::load::commands::Builder<'_> {
    /// The plan's problem for each mount the dump found on a device that load
    /// can't make (`not_on_disks`) and that the system mounts at each start:
    /// its files would go into the file system above, and rc(8) would stop in
    /// single-user mode at the line in fstab.  With `--accept-empty` a note.
    /// The names of all of them.
    pub(crate) fn unplaced_problems(&mut self) -> Vec<String> {
        let fstab = self.layout.arr(&["storage", "fstab"]).to_vec();
        let mounts = self.layout.arr(&["storage", "mounts"]).to_vec();
        let mut names = Vec::new();
        for m in &mounts {
            let (Some(file), Some(spec), Some(what)) = (
                m.get_str("target"),
                m.get_str("source"),
                m.get_str("not_on_disks"),
            ) else {
                continue;
            };
            let name = spec.trim_start_matches("/dev/");
            names.push(name.to_string());
            let root = file == "/";
            if !root && !at_start(&fstab, file) {
                self.notes.push(format!("WARNING: {file} was mounted from {spec}, {what}: load doesn't make that again, and what the backup has of {file} goes into the file system above it"));
                continue;
            }
            if !root && self.opts.accept_empty.iter().any(|a| a == name) {
                self.accepted.insert(name.to_string());
                self.notes.push(format!("--accept-empty: {spec} isn't made again: what the backup has under {file} is restored into the filesystem above; the restored fstab still names it, so make it (or take the line out) before booting the restored system, which stops in single-user mode otherwise"));
                continue;
            }
            let way = if root {
                "; / can't be left out, so no flag allows this".to_string()
            } else {
                format!(
                    "; its files would go into the filesystem above, and the restored system would stop at that line of its fstab. Move those files to a filesystem on a partition of a GPT or an MBR, then dump and back up again, or give --accept-empty {name} to restore without that mount"
                )
            };
            self.coded(
                Problem::new(
                    ProblemCode::FsUnrecognised,
                    format!(
                        "{file} was mounted from {spec}, {what}, which load can't make again{way}"
                    ),
                )
                .with("dev", name)
                .with("mount", file)
                .with("type", m.get_str("fstype").unwrap_or_default())
                .with("by", if root { "mounted" } else { "fstab" }),
            );
        }
        names
    }
}

impl crate::load::commands::Builder<'_> {
    /// `FreeBSD`: the mount stage's mounts of what the source had mounted
    /// where no fstab line mounts anything (by hand, by a script), on a
    /// partition whose file system load makes again; added to MS.  Without
    /// them that file system comes back empty, its files in the one above.
    /// (Linux's: load/unlisted.rs.)
    pub(crate) fn by_hand_mounts(&mut self, ms: &mut Vec<(String, Cmd)>) {
        for (at, kind, src, m) in self.no_fstab_line() {
            let Some(dev) = self.names.dev(&src) else {
                continue;
            };
            if ms.iter().any(|(p, c)| *p == at || c.argv.contains(&dev)) {
                continue;
            }
            // (ACLs that only its mount turned on: files' can't be set
            // without.)
            let options = m.get_str("options").unwrap_or_default();
            let mut o = vec!["rw"];
            o.extend(
                options
                    .split(',')
                    .filter(|x| matches!(*x, "acls" | "nfsv4acls")),
            );
            let dir = if at == "/" {
                self.notes.push(format!("fstab has no line for /: {src}, which it was mounted from when the dump was made, is mounted there for the restore; the restored system has to find it as the source did (by vfs.root.mountfrom in its loader.conf, as a rule)"));
                self.opts.target.clone()
            } else {
                self.notes.push(format!("the {kind} on {src} was mounted at {at} when the dump was made, though fstab has no line for it: mounted there for the restore, so that its files go back on it; the restored fstab doesn't list it, as the source's didn't"));
                format!("{}{at}", self.opts.target)
            };
            ms.push((
                at,
                Cmd::new(&["mount", "-t", &kind, "-o", &o.join(","), &dev, &dir])
                    .why(format!("{src}: mounted by no fstab line")),
            ));
        }
    }

    /// `by_hand_mounts`'s mounts: mount point, type, device, the dump's
    /// record.
    fn no_fstab_line(&self) -> Vec<(String, String, String, Value)> {
        if self.fam != Some(super::Family::FreeBsd) {
            return vec![];
        }
        let listed = self.layout.arr(&["storage", "fstab"]);
        let of = |m: &Value| {
            let (at, kind) = (m.get_str("target")?, m.get_str("fstype")?);
            let src = super::geli::fstab_src(self.layout, m, m.get_str("device")?.to_string());
            let dev = self.names.dev(&src)?;
            let ours = matches!(kind, "ufs" | "msdosfs")
                && !listed.iter().any(|e| {
                    // (Its line may name the place through a link.)
                    let same = e.get_str("file") == Some(at)
                        || e.get_str("resolves_to") == m.get_str("device");
                    same && !self.line_off(e)
                })
                && self.filesystems.iter().any(|(d, ..)| *d == dev)
                && crate::load::commands::safe_target_subpath(at);
            ours.then(|| (at.to_string(), kind.to_string(), src, m.clone()))
        };
        let mounts = self.layout.arr(&["storage", "mounts"]);
        mounts
            .iter()
            .enumerate()
            // (One that a later one covers has no files in the backup.)
            .filter(|(i, m)| {
                let at = m.get_str("target");
                mounts[i + 1..].iter().all(|x| x.get_str("target") != at)
            })
            .filter_map(|(_, m)| of(m))
            .collect()
    }

    /// Whether nothing was mounted by E, a line of fstab, when the dump was
    /// made: nothing at its place, or another file system over it there (whose
    /// files the backup has), though the dump knows the mounts.  Not said
    /// of /, nor, where nothing else was there, of an ESP or what is below
    /// /boot, which the restore needs.
    fn line_off(&self, e: &Value) -> bool {
        let (Some(file), Some(on)) = (e.get_str("file"), e.get_str("resolves_to")) else {
            return false;
        };
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let esps = self.layout.arr(&["boot", "esps"]);
        let esp = esps.iter().any(|x| x.get_str("device") == Some(on));
        let needed = esp || file == "/boot" || file.starts_with("/boot/");
        self.fam == Some(super::Family::FreeBsd)
            && file.starts_with('/')
            && file != "/"
            && mounts.iter().any(|m| m.get_str("target") == Some("/"))
            && match top(mounts, file) {
                Some(m) => m.get_str("device").is_some_and(|d| d != on),
                None => !needed && self.fstab_real_mount_point(e, file).is_none(),
            }
    }

    /// `FreeBSD`'s `unbacked_note` (load/unbacked.rs, whose words these are) for
    /// SRC, if it is one of the `unmounted`.
    pub(crate) fn bsd_unmounted_note(&mut self, src: &str) {
        let storage = self.layout.v.get("storage").cloned().unwrap_or(Value::Null);
        let Some(u) = unmounted(&storage).into_iter().find(|u| u.dev == src) else {
            return;
        };
        if self.not_restored(src) {
            return;
        }
        let (is, line) = (&u.is, u.line_said());
        let (was, then) = if u.shut {
            ("wasn't attached", "attach and mount it")
        } else if u.covered {
            ("was covered by another mount", "unmount what covers it")
        } else {
            ("was mounted nowhere", "mount it")
        };
        let text = format!("{src}: WARNING: its {is} is made anew, EMPTY: it {was} when the dump was made{line}, so no backup of files has what was on it, and whatever the target holds there is erased; if it holds data, {then} and back up again (or back it up another way) before restoring onto that disk");
        let mut n = Note::new(NoteCode::NotRestored, text)
            .with("device", src)
            .with("what", "unmounted_fs");
        if let Some((file, _)) = &u.line {
            n = n.with("mount", file.as_str());
        }
        self.coded_note(n);
    }

    /// `FreeBSD`: whether fstab's line E (at FILE, on SRC) isn't mounted for the
    /// restore, since it wasn't when the dump was made (`line_off`): what the
    /// backup has at FILE is the file system's below, whose files would go into
    /// this one.  Says so.  (Linux's: load/unlisted.rs `line_unmounted`.)
    pub(crate) fn bsd_line_unmounted(&mut self, e: &Value, file: &str, src: &str) -> bool {
        if !self.line_off(e) {
            return false;
        }
        let on = e.get_str("resolves_to");
        let mounts = self.layout.arr(&["storage", "mounts"]);
        if top(mounts, file).is_some() {
            self.notes.push(format!("another file system was mounted over fstab's {file} ({src}) when the dump was made: the backup has that one's files, and they go back onto it; the restored system mounts {file} as its fstab says"));
            return true;
        }
        let there = mounts.iter().find(|m| m.get_str("device") == on);
        let files = match there.and_then(|m| m.get_str("target")) {
            Some(at) => format!("its files come back through {at}, where it was mounted"),
            None => "it isn't for the restore either".into(),
        };
        self.notes.push(format!("fstab's {file} ({src}) wasn't mounted when the dump was made: {files}; what the backup has at {file} goes back into the file system below it"));
        true
    }

    /// The mount points of those that are FATs (`msdosfs_roots_spared`).
    pub(crate) fn by_hand_fats(&self) -> Vec<String> {
        let all = self.no_fstab_line().into_iter();
        all.filter(|(_, kind, ..)| kind == "msdosfs")
            .map(|(at, ..)| at)
            .collect()
    }
}

/// The driver a disk's name is of: "ada" of ada0; nvd is NVMe's nda.
fn driver(disk: &str) -> &str {
    match disk.trim_end_matches(|c: char| c.is_ascii_digit()) {
        "nvd" => "nda",
        d => d,
    }
}

/// `load`'s warning of the lines of FSTAB that name a partition by a disk of
/// another driver than the new one's (PAIRS, source and target): /dev/ada0p2
/// on what is nda0 now.  FreeBSD's installer writes such lines, and nothing
/// finds the root by them after a change from SATA to NVMe.
pub(super) fn renamed_disks(fstab: &[Value], pairs: &[(String, String)]) -> Option<String> {
    let other = |e: &Value| -> Option<(String, String, String)> {
        let (file, spec, on) = (
            e.get_str("file")?,
            e.get_str("spec")?,
            e.get_str("resolves_to")?,
        );
        let (old, new) = pairs.iter().find(|(old, new)| {
            let rest = on.strip_prefix(old.as_str());
            rest.is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_digit()))
                && driver(old) != driver(new.trim_start_matches("/dev/"))
        })?;
        let name = spec.strip_prefix("/dev/")?;
        // (By the disk's own name, or NVMe's other one.)
        let by_disk = driver(name.split(['p', 's', '.']).next()?) == driver(old);
        let starts = !e
            .get_str("options")
            .unwrap_or_default()
            .split(',')
            .any(|o| matches!(o, "noauto" | "failok"));
        let new = new.trim_start_matches("/dev/").to_string();
        (by_disk && starts && file.starts_with('/')).then(|| (file.to_string(), old.clone(), new))
    };
    let all: Vec<_> = fstab.iter().filter_map(other).collect();
    let (_, old, new) = all.first()?;
    let files: Vec<String> = all.iter().map(|(f, ..)| f.clone()).collect();
    let stop = if files.iter().any(|f| f == "/") {
        "stops at a `mountroot>` prompt"
    } else {
        "stops in single-user mode"
    };
    Some(format!("/etc/fstab names {} by the old disk's name, {old}, and the new disk is another kind of disk, {new} here: the restored system finds no {old} and {stop}. Before its first start, mount its root and put the new names in its /etc/fstab, and in its /etc/rc.conf and /boot/loader.conf where they name {old}. (A line by GPT label, /dev/gpt/..., in the source's fstab holds on any disk.)", crate::load::plan::and_list(&files)))
}

/// What `load` says of an fstab line FILE, SPEC, OPTIONS whose device the
/// dump found on none of its disks: FreeBSD's rc(8) stops in single-user mode
/// when such a line can't be mounted, unless it is noauto or failok.  None
/// for a line that asks for no disk.
pub(super) fn nowhere(file: &str, spec: &str, options: &str) -> Option<String> {
    provider(spec)?;
    let waits = !options.split(',').any(|o| matches!(o, "noauto" | "failok"));
    (file.starts_with('/') && file != "/" && waits).then(|| format!("/etc/fstab mounts {file} from {spec}, which the backup has on none of its disks (a gmirror(8) or gstripe(8) volume, or a BSD disklabel's partition, perhaps): bko-holt load doesn't make it. What the backup has of {file} goes into the file system above it, and the restored system stops in single-user mode at its first start until you change that line"))
}

/// The device of an fstab line FILE, SPEC that names its disk by the serial
/// number (GEOM's diskid/): what to say of it, None for any other line.
pub(super) fn by_serial(file: &str, spec: &str) -> Option<String> {
    let place = if file.starts_with('/') { file } else { "swap" };
    spec.starts_with("/dev/diskid/").then(|| format!("/etc/fstab names {place}'s disk by its serial number ({spec}). On a disk with another serial number that line finds nothing, and the restored system may stop in single-user mode at its first start until the line is changed: name the partition by a GPT label (/dev/gpt/...) instead"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;

    /// `kern.geom.conftxt` as FreeBSD 15.1 printed it (2026-12-28): two disks
    /// with a mirror per partition, a disk with an MBR and a BSD disklabel in
    /// its slice, a disklabel on a bare disk, and a memory disk.
    const GEOM: &str = "\
0 MD md0 67108864 512 u 0 s 512 f 0 fs 0 l 67108864 t vnode file /usr/swap0
0 DISK vtbd1 3221225472 512 hd 16 sc 63
1 PART vtbd1p3 2952224768 512 i 3 o 268980224 ty freebsd-ufs xs GPT xt 516e7cb6-6ecf-11d6-8ff8-00022d09712b
2 MIRROR mirror/root 2952224256 512
0 DISK vtbd0 3221225472 512 hd 16 sc 63
1 PART vtbd0p3 2952224768 512 i 3 o 268980224 ty freebsd-ufs xs GPT xt 516e7cb6-6ecf-11d6-8ff8-00022d09712b
2 MIRROR mirror/root 2952224256 512
1 PART vtbd0p1 524288 512 i 1 o 20480 ty freebsd-boot xs GPT xt 83bd6b9d-7f41-11dc-be0b-001560b84f0f
2 LABEL gptid/3b279c19-025b-11f2-afe8-d3d0da32385d 524288 512 i 0 o 0
0 DISK vtbd2 4294967296 512 hd 16 sc 63
1 PART vtbd2s1 4294935040 512 i 1 o 32256 ty freebsd xs MBR xt 165
2 PART vtbd2s1e 2415886848 512 i 5 o 1879048192 ty freebsd-ufs xs BSD xt 7
0 DISK vtbd3 3221225472 512 hd 16 sc 63
1 PART vtbd3a 2147483648 512 i 1 o 0 ty freebsd-ufs xs BSD xt 7
";

    fn warned(mounts: &str, geom: Option<&str>) -> (Vec<String>, bool) {
        let mut r = FakeRunner::default();
        if let Some(g) = geom {
            r = r.with("sysctl -n kern.geom.conftxt", g);
        }
        let sys = Sys::new("/nonexistent", Box::new(r), true);
        let mounts = crate::mounts::parse_fstab(mounts);
        let found = unplaced(&sys, &mounts, &|s| s == "/dev/vtbd0p9");
        // (fstab as what is mounted, but for /old.)
        let lines = mounts.iter().filter(|m| m.file != "/old");
        let fstab = Value::Arr(lines.map(|m| m.to_json(None)).collect());
        warn_unplaced(&sys, &found, &fstab);
        (sys.warnings(), sys.restore_refused().is_some())
    }

    /// Bsd-night U, a02 to a05: a root on a BSD disklabel's partition or a
    /// gmirror gave a dump without a word, which load then refused.
    #[test]
    fn what_stands_on_a_mirror_or_a_disklabel_is_warned_of() {
        let (w, refused) = warned("/dev/mirror/root / ufs rw 1 1\n", Some(GEOM));
        assert!(refused);
        assert_eq!(w.len(), 1);
        assert!(w[0].starts_with("/ is mounted from /dev/mirror/root, a gmirror(8) volume: bko-holt load can't make that again and refuses this layout, so"), "{w:?}");
        let (w, refused) = warned(
            "/dev/vtbd0p9 / ufs rw 1 1\n/dev/vtbd2s1e /usr ufs rw 2 2\n/dev/vtbd3a /old ufs rw 2 2\n",
            Some(GEOM),
        );
        assert!(refused);
        assert_eq!(w.len(), 2);
        assert!(
            w[0].starts_with(
                "/usr is mounted from /dev/vtbd2s1e, a partition of the BSD disklabel on vtbd2s1: "
            ) && w[0].contains("unless given --accept-empty vtbd2s1e,"),
            "{w:?}"
        );
        assert!(w[1].starts_with("/old is mounted from /dev/vtbd3a, a partition of the BSD disklabel on vtbd3: bko-holt load doesn't make that again; "), "{w:?}");
        let apm = "0 DISK vtbd1 314572800 512 hd 16 sc 63\n1 PART vtbd1s2 314563584 512 i 1 o 9216 ty freebsd-ufs xs APPLE xt FreeBSD-UFS\n";
        let (w, _) = warned("/dev/vtbd1s2 /a ufs rw 2 2\n", Some(apm));
        assert!(w[0].starts_with("/a is mounted from /dev/vtbd1s2, a partition of the APPLE partition table on vtbd1: "), "{w:?}");
    }

    /// Bsd-night U, j18: a UFS on a ZFS volume isn't refused here; one on a
    /// partition of a volume is.
    #[test]
    fn a_ufs_on_a_zfs_volume_is_left_to_zfs() {
        let vol = "/dev/zvol/tank/vol /vol ufs rw 0 0\n";
        let geom = "0 ZFS::ZVOL zvol/tank/vol 419430400 512\n1 PART zvol/tank/volp1 419389440 512 i 1 o 20480 ty freebsd-ufs xs GPT\n";
        for g in [GEOM, geom] {
            assert_eq!(warned(vol, Some(g)), (vec![], false));
        }
        let (w, _) = warned("/dev/zvol/tank/volp1 /vol ufs rw 0 0\n", Some(geom));
        assert_eq!(w.len(), 1, "{w:?}");
    }

    /// Bsd-night U, h06, h07: what nothing had mounted is in no backup, and
    /// neither dump nor load said so.
    #[test]
    fn what_nothing_had_mounted() {
        let storage = |mounts: &str| {
            crate::json::parse(&format!(
                r#"{{"disks": [{{"name": "da0", "content": {{"type": "vfat", "label": "STICK"}}, "partitions": []}},
                {{"name": "ada0", "content": null, "partitions": [
                  {{"name": "ada0p1", "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "content": {{"type": "vfat"}}}},
                  {{"name": "ada0p2", "type": "x", "content": {{"type": "ufs", "label": null}}}},
                  {{"name": "ada0p3", "type": "x", "content": {{"type": "ufs", "label": "old"}}}},
                  {{"name": "ada0p4", "type": "x", "content": {{"type": "ufs", "label": ""}}}},
                  {{"name": "ada0p5", "type": "x", "content": {{"type": "ntfs"}}}},
                  {{"name": "ada0p6", "type": "x", "content": {{"type": "geli"}}, "geli": {{"attached": false, "content": null}}}},
                  {{"name": "ada0p7", "type": "x", "content": {{"type": "geli"}}, "geli": {{"attached": true, "content": {{"type": "ufs"}}}}}},
                  {{"name": "ada0p8", "type": "x", "content": {{"type": "geli"}}, "geli": {{"attached": true, "content": null}}}}]}}],
                "mounts": [{mounts}],
                "fstab": [{{"file": "/usb", "options": "rw,noauto", "resolves_to": "ada0p4"}}]}}"#
            ))
            .unwrap()
        };
        let said = |v: &Value| -> Vec<String> {
            let all = unmounted(v);
            all.iter()
                .map(|u| format!("{}: {}{}", u.dev, u.is, u.line_said()))
                .collect()
        };
        assert_eq!(
            said(&storage(r#"{"target": "/", "device": "ada0p2"}"#)),
            [
                r#"da0: vfat "STICK""#,
                r#"ada0p3: ufs "old""#,
                "ada0p4: ufs (fstab's line for /usb, noauto)",
                "ada0p6: GELI provider",
                "ada0p7: ufs"
            ]
        );
        assert_eq!(said(&storage("")), ["ada0p6: GELI provider"]);
    }

    /// Bsd-night U: the installer's fstab, restored from SATA to NVMe.
    #[test]
    fn lines_by_the_name_of_another_kind_of_disk() {
        let fstab = |lines: &[(&str, &str, &str, &str)]| -> Vec<Value> {
            lines
                .iter()
                .map(|(spec, file, opts, on)| {
                    crate::json::Obj::new()
                        .set("spec", *spec)
                        .set("file", *file)
                        .set("options", *opts)
                        .set("resolves_to", *on)
                        .build()
                })
                .collect()
        };
        let all = fstab(&[
            ("/dev/ada0p2", "/", "rw", "ada0p2"),
            ("/dev/gpt/efiboot0", "/boot/efi", "rw", "ada0p1"),
            ("/dev/ada0p3", "none", "sw", "ada0p3"),
            ("/dev/ada0p4.eli", "/home", "rw", "ada0p4"),
            ("/dev/ada0p5", "/usb", "rw,noauto", "ada0p5"),
        ]);
        let to = |old: &str, new: &str| vec![(old.to_string(), new.to_string())];
        let w = renamed_disks(&all, &to("ada0", "nda0")).unwrap();
        assert!(w.starts_with("/etc/fstab names / and /home by the old disk's name, ada0, and the new disk is another kind of disk, nda0 here: the restored system finds no ada0 and stops at a `mountroot>` prompt. "), "{w}");
        assert_eq!(renamed_disks(&all, &to("ada0", "ada3")), None);
        assert_eq!(renamed_disks(&all, &to("ada01", "nda0")), None);
        let nvme = fstab(&[("/dev/nvd0p2", "/", "rw", "nda0p2")]);
        assert_eq!(renamed_disks(&nvme, &to("nda0", "/dev/nda1")), None);
        let w = renamed_disks(&nvme, &to("nda0", "/dev/vtbd1")).unwrap();
        assert!(w.contains("the old disk's name, nda0, "), "{w}");
        let data = fstab(&[("/dev/da1", "/data", "rw", "da1")]);
        let w = renamed_disks(&data, &to("da1", "ada1")).unwrap();
        assert!(w.contains("stops in single-user mode"), "{w}");
    }

    /// Bsd-night U: what a later mount covers is in no backup.
    #[test]
    fn a_covered_mount_is_said() {
        let t = crate::testutil::Tree::new("geom-covered");
        let r = crate::sys::FakeRunner::default();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let table = concat!(
            "/dev/vtbd0p2\t/\tufs\trw\t1 1\n",
            "devfs\t/dev\tdevfs\trw\t0 0\n",
            "/dev/vtbd0p4\t/data\tufs\trw\t2 2\n",
            "/dev/vtbd0p5\t/data/sub\tufs\trw\t2 2\n",
            "/dev/vtbd0p6\t/data2\tufs\trw\t2 2\n",
            "/home\t/data2\tunionfs\trw\t0 0\n",
            "/dev/vtbd1p1\t/data\tufs\trw\t2 2\n",
        );
        warn_covered(&sys, &crate::mounts::parse_fstab(table));
        let w = sys.warnings();
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].starts_with("/dev/vtbd0p4 is mounted at /data, and /dev/vtbd1p1 was mounted over it at /data later: "), "{w:?}");
        assert!(
            w[1].starts_with("/dev/vtbd0p5 is mounted at /data/sub, and "),
            "{w:?}"
        );
    }

    /// Bsd-night U: newfs -L on a whole disk, or inside GELI: the label is
    /// that provider's.
    #[test]
    fn a_label_of_a_whole_disk_or_inside_geli() {
        let tree = concat!(
            "0 DISK vtbd1 1048576 512 hd 16 sc 63\n",
            "1 LABEL ufs/backup 1048576 512 i 0 o 0\n",
            "0 DISK vtbd0 4194304 512 hd 16 sc 63\n",
            "1 PART vtbd0p2 1048576 512 i 2 o 20480 ty freebsd-ufs xs GPT xt 516e7cb6\n",
            "2 LABEL ufsid/6b31c18a36fb7b6b 1048576 512 i 0 o 0\n",
            "1 PART vtbd0p4 1048576 512 i 4 o 1069056 ty freebsd-ufs xs GPT xt 516e7cb6\n",
            "2 ELI vtbd0p4.eli 1044480 4096\n",
            "3 LABEL ufs/homefs 1044480 4096 i 0 o 0\n",
        );
        let t = crate::testutil::Tree::new("geom-labelled");
        let r = crate::sys::FakeRunner::default().with("sysctl -n kern.geom.conftxt", tree);
        let sys = Sys::new(t.root(), Box::new(r), true);
        let on = |s: &str| labelled(&sys, s);
        assert_eq!(on("/dev/ufs/backup").as_deref(), Some("/dev/vtbd1"));
        assert_eq!(on("/dev/ufs/homefs").as_deref(), Some("/dev/vtbd0p4.eli"));
        // (A partition's: `resolve` finds it.)
        assert_eq!(on("/dev/ufsid/6b31c18a36fb7b6b"), None);
        assert_eq!(on("/dev/ufs/none"), None);
        assert_eq!(on("/dev/vtbd1"), None);
    }

    #[test]
    fn a_line_by_the_disks_serial_number_is_said() {
        let w = by_serial("/data", "/dev/diskid/DISK-S1p2").unwrap();
        assert!(
            w.starts_with(
                "/etc/fstab names /data's disk by its serial number (/dev/diskid/DISK-S1p2)."
            ),
            "{w}"
        );
        assert!(
            by_serial("none", "/dev/diskid/DISK-S1p3")
                .unwrap()
                .contains("swap's disk")
        );
        assert_eq!(by_serial("/data", "/dev/gpt/diskid"), None);
    }

    /// Bsd-night U, a13: /data on a disklabel's partition of the second disk
    /// was left out with a note, and the restored system stopped at its first
    /// start ("Can't stat /dev/vtbd1s1a").
    #[test]
    fn a_line_of_a_device_the_backup_lacks_is_said() {
        let w = nowhere("/data", "/dev/vtbd1s1a", "rw").unwrap();
        assert!(w.starts_with("/etc/fstab mounts /data from /dev/vtbd1s1a, which the backup has on none of its disks"), "{w}");
        for (file, spec, options) in [
            ("/data", "/dev/vtbd1s1a", "rw,noauto"),
            ("/data", "/dev/vtbd1s1a", "failok,rw"),
            ("/", "/dev/vtbd1s1a", "rw"),
            ("none", "/dev/vtbd1s1b", "sw"),
            ("/tmp", "tmpfs", "rw"),
            ("/ram", "/dev/md0", "rw"),
        ] {
            assert_eq!(nowhere(file, spec, options), None, "{file} {spec}");
        }
    }

    #[test]
    fn what_no_disk_of_a_dump_holds_isnt() {
        let (w, _) = warned(
            "/dev/vtbd0p9 / ufs rw 1 1\n/dev/md0 /ram ufs rw 0 0\n/dev/cd0 /cd cd9660 ro 0 0\n/dev/fuse /mnt fusefs rw 0 0\nzroot/x /x zfs rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n/home/a /b nullfs rw 0 0\n",
            Some(GEOM),
        );
        assert!(w.is_empty(), "{w:?}");
        // A label on a memory disk; and no answer from GEOM.
        let (w, _) = warned(
            "/dev/ufs/ram /ram ufs rw 0 0\n",
            Some("0 MD md0 1 512 u 0\n1 LABEL ufs/ram 1 512 i 0 o 0\n"),
        );
        assert!(w.is_empty(), "{w:?}");
        let (w, refused) = warned("/dev/mirror/root / ufs rw 1 1\n", None);
        assert!(
            refused
                && w.iter()
                    .any(|w| w.contains("which the dump finds on none of its disks")),
            "{w:?}"
        );
    }
}
