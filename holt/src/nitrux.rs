//! Nitrux 7 (docs/design/nitrux.md): how dump reads it and what it records
//! of it (`boot.nitrux`).
//!
//! Nitrux is Debian testing underneath with OpenRC, installed by Calamares
//! as four filesystems, each but the ESP in its own LUKS2 container when
//! encrypted: XFS `NX_ROOT` at `/` (holding /boot), f2fs `NX_HOME` at /home
//! and `NX_VAR_LIB` at /var/lib, and the ESP at /boot/efi.  NX Overlayroot
//! (`overlayroot=tmpfs:...` on the kernel line) makes the root read-only:
//! the initramfs moves `NX_ROOT` to /media/root-ro (`LOWER`), puts a tmpfs
//! upper at /media/root-rw, and mounts the overlay of the two as `/`.
//! /etc/fstab is then overlayroot's rewrite of the installer's, which is
//! /media/root-ro/etc/fstab; crypttab and /etc/conf.d/dmcrypt are read
//! there too (`real_path`).  `mountbinds` binds /dev, the overlay's
//! /boot, /etc, /usr/* , /opt, /mnt, /media and /var at /System/* and
//! /home at /Users: aliases, never in the backup.
//!
//! The backup's tree is the four filesystems at their own places, as for
//! deepin and Puppy: `NX_ROOT` read at /media/root-ro and recorded as `/`
//! (its `from` says where), /home, /var/lib and /boot/efi.  The merged `/`
//! and the tmpfs upper are never read: they hold this boot's changes, which
//! Nitrux itself throws away at the next start (decision 4: left out, said
//! in `/`'s note).  A Nitrux booted with `overlayroot=disabled` (or whose
//! overlay isn't mounted) has its XFS at `/` and is read as it is; one
//! switched off, opened by `source open`, is the same tree.  Either way
//! `boot.nitrux` is recorded, and load's boot stage regenerates nothing
//! (load/nitrux.rs).
//!
//! Nitrux has no dpkg database (its installer's undebianize removes
//! /var/lib/dpkg and apt): the dump's package list is empty, which is no
//! damage.  NUTS, its updater, holds `/run/nuts-cpp.lock` while it unpacks
//! an update into `NX_ROOT` and `/var/lib/dpkg`, two filesystems a backup
//! would read at different moments: dump refuses while it is there, or
//! while `nuts-agent` runs.

use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::osrel::OsRelease;
use crate::report::BackupSource;
use crate::sys::Sys;

/// os-release's ID.
pub(crate) const OS_ID: &str = "nitrux";
/// Where NX Overlayroot mounts the real root, read-only.
pub(crate) const LOWER: &str = "/media/root-ro";
/// Its tmpfs, holding the overlay's upper and work directories.
pub(crate) const UPPER: &str = "/media/root-rw";
/// mountbinds' bind of /home.
pub(crate) const USERS: &str = "/Users";
/// mountbinds' binds of /dev and the overlay's directories are under it.
pub(crate) const SYSTEM: &str = "/System";
/// The backup's tree: the installer's four filesystems.
pub(crate) const TREE: [&str; 4] = ["/", "/boot/efi", "/home", "/var/lib"];
/// nuts-cpp's `UpdateManager::applyUpdate` holds this file from its start
/// to its end, on every path out (nuts-cpp a96f222d,
/// src/lib/UpdateManager.cpp; /var/run is a link to /run).  A crash leaves
/// it until the next start clears /run.
pub(crate) const NUTS_LOCK: &str = "/run/nuts-cpp.lock";
/// The same file by the path nuts-cpp names it.
const NUTS_LOCK_VAR: &str = "/var/run/nuts-cpp.lock";
/// Written once an update is applied: the disk holds a system the running
/// one hasn't started yet.
pub(crate) const NUTS_PENDING: &str = "/run/nuts-cpp-pending-reboot";
/// The program NUTS runs inside overlayroot-chroot to unpack an update
/// (`/usr/sbin/nuts-agent PARAMS`, its argv[0] that path).
const NUTS_AGENT: &str = "nuts-agent";
/// NUTS's D-Bus service (`/usr/lib/x86_64-linux-gnu/libexec/nuts-helper`,
/// org.nxos.nuts): `applyUpdate` runs in it, and nowhere else.
const NUTS_HELPER: &str = "nuts-helper";
/// overlayroot's script that remounts the real root read-write and chroots
/// into it (a shell script: argv[1] is its path).
const OVERLAYROOT_CHROOT: &str = "overlayroot-chroot";
/// GRUB on the ESP: grub-install --bootloader-id=Nitrux, no shim.
pub(crate) const GRUB_EFI: &str = "EFI/Nitrux/grubx64.efi";
/// `/`'s note in `storage.backup_sources` under overlayroot.
pub(crate) const ROOT_NOTE: &str = "Nitrux: / is the real root filesystem, read where NX Overlayroot mounts it read-only (/media/root-ro); never the merged overlay /, nor its tmpfs upper (/media/root-rw), whose changes Nitrux itself discards at the next start: this boot's changes under / that weren't written into the real root aren't in the backup (docs/design/nitrux.md)";

/// Whether os-release names Nitrux.
pub(crate) fn is_nitrux(os: Option<&OsRelease>) -> bool {
    os.and_then(|o| o.get("ID")) == Some(OS_ID)
}

/// `overlayroot=`'s value on a kernel command line, the last one given (as
/// overlayroot's init-bottom script takes it).  Nitrux's fork of that
/// script reads nothing else (no /etc/overlayroot.conf: a builtin empty
/// value, then the kernel line), so the kernel line is the whole of it;
/// any value but `tmpfs` or `tmpfs:...` leaves the root as it is.
pub(crate) fn overlayroot_arg(cmdline: &str) -> Option<&str> {
    cmdline
        .split_whitespace()
        .rev()
        .find_map(|word| word.strip_prefix("overlayroot="))
}

/// An overlay mount's lowerdir, its trailing slashes off (overlayroot
/// writes `/media/root-ro`, its fstab `/media/root-ro/`).
fn lowerdir(m: &Mount) -> Option<String> {
    let dir = m
        .super_options
        .split(',')
        .find_map(|option| option.strip_prefix("lowerdir="))?;
    match dir.trim_end_matches('/') {
        "" => Some("/".into()),
        trimmed => Some(trimmed.into()),
    }
}

/// The overlay mounted at `/`, if there is one (the last, if several).
fn root_overlay(mounts: &[Mount]) -> Option<&Mount> {
    mounts
        .iter()
        .rfind(|m| m.target == "/" && m.fstype == "overlay")
}

/// Whether MOUNTS are NX Overlayroot's root: `/` an overlay whose one
/// lower is `LOWER`, and `LOWER` mounted.
pub(crate) fn overlayroot_mounted(mounts: &[Mount]) -> bool {
    root_overlay(mounts).and_then(lowerdir).as_deref() == Some(LOWER)
        && mounts.iter().any(|m| m.target == LOWER)
}

/// Where dump reads the installed system's own copy of PATH (/etc/fstab,
/// /etc/crypttab, /etc/conf.d/dmcrypt): beneath `LOWER` on a Nitrux running
/// under NX Overlayroot, whose /etc/fstab is overlayroot's rewrite; PATH
/// itself anywhere else.
pub(crate) fn real_path(os: Option<&OsRelease>, mounts: &[Mount], path: &str) -> String {
    if is_nitrux(os) && overlayroot_mounted(mounts) {
        format!("{LOWER}{path}")
    } else {
        path.to_string()
    }
}

/// Takes the second mounts of the tree's filesystems out of SOURCES: what
/// mountbinds binds at /Users, at /System and under it, and under overlayroot
/// (OVERLAY) anything mounted inside the real root at `LOWER/...` (NUTS's
/// agent mounts `NX_HOME` and `NX_VAR_LIB` at its /home and /var/lib in
/// overlayroot-chroot, and may leave them; an admin's mount there).  One
/// whose device isn't that of a source in `TREE` is no second mount, but a
/// refusal: the tree would miss what it holds, or restore it into the real
/// root's own directory.
fn drop_binds(sources: &mut Vec<BackupSource>, refusals: &mut Vec<String>, overlay: bool) {
    // autorewritten
    let under = |path: &str, dir: &str| {
        path.strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    let is_bind = |s: &BackupSource| {
        let by_mountbinds = s.path == USERS || s.path == SYSTEM || under(&s.path, SYSTEM);
        let in_real_root =
            under(&s.path, LOWER) || s.from.as_deref().is_some_and(|from| under(from, LOWER));
        by_mountbinds || (overlay && in_real_root)
    };
    let tree_devices: Vec<&str> = sources
        .iter()
        .filter(|s| TREE.contains(&s.path.as_str()))
        .filter_map(|s| s.device.as_deref())
        .collect();
    let of_the_tree = |s: &BackupSource| {
        s.device
            .as_deref()
            .is_some_and(|device| tree_devices.contains(&device))
    };
    for s in sources.iter().filter(|s| is_bind(s) && !of_the_tree(s)) {
        let place = if s.path == USERS || s.path.starts_with(SYSTEM) {
            "where mountbinds binds the system's own directories"
        } else {
            "inside the real root at /media/root-ro (by NUTS's agent, or in an overlayroot-chroot session)"
        };
        refusals.push(format!(
            "Nitrux: {} ({}) is mounted {place}, but isn't one of the backup's filesystems (/, /home, /var/lib, /boot/efi): bko-holt doesn't know what it is",
            s.path,
            s.device.as_deref().unwrap_or(&s.source)
        ));
    }
    sources.retain(|s| !is_bind(s));
}

/// What dump found (`boot.nitrux`).
#[derive(Debug)]
pub(crate) struct Dump {
    pub json: Value,
}

/// A filesystem dump read: its UUID, label and type, by its device's name.
pub(crate) struct Fs {
    pub uuid: Option<String>,
    pub label: Option<String>,
    pub fstype: Option<String>,
    /// The UUID of the LUKS container it's in, if it is.
    pub luks: Option<String>,
}

/// Nitrux's part of the dump, when this is Nitrux.  SOURCES are the
/// generic backup sources (`/media/root-ro` among them under overlayroot);
/// here the real root becomes their `/`, and the second mounts and the
/// tmpfs upper go.  FS gives a device's filesystem.
pub(crate) fn read(
    sys: &Sys,
    os: Option<&OsRelease>,
    mounts: &[Mount],
    sources: &mut Vec<BackupSource>,
    fs: &dyn Fn(&str) -> Fs,
) -> Option<Dump> {
    // autorewritten
    if !is_nitrux(os) {
        return None;
    }
    // In an opened source the kernel line and the processes are the rescue
    // system's: they say nothing of the Nitrux on the disks.
    let offline = sys.offline_source();
    let cmdline = if offline {
        None
    } else {
        sys.read("/proc/cmdline")
    };
    let arg = cmdline.as_deref().and_then(overlayroot_arg);
    let mode = if offline {
        "offline"
    } else if root_overlay(mounts).is_some() {
        "overlayroot"
    } else {
        "plain"
    };
    let overlayroot = mode == "overlayroot";

    let mut refusals = Vec::new();
    if overlayroot {
        refusals.extend(foreign_overlay(mounts, arg));
        use_real_root(sources, &mut refusals);
    }
    drop_binds(sources, &mut refusals, overlayroot);
    let [root, esp, home, var_lib] = tree_filesystems(sources, fs, &mut refusals);
    if let Some(t) = root.fstype.as_deref().filter(|t| *t != "xfs") {
        refusals.push(format!(
            "Nitrux: / is {t}, not the XFS its installer makes (NUTS and its rescue entry need it)"
        ));
    }
    let nuts = if offline {
        Vec::new()
    } else {
        nuts_at_work(sys, &mut refusals)
    };
    Some(Dump {
        json: Obj::new()
            .set("mode", mode)
            .set("overlayroot", arg)
            .set("lower", overlayroot.then_some(LOWER))
            .set("root_uuid", root.uuid)
            .set("root_label", root.label)
            .set("root_luks_uuid", root.luks)
            .set("home_uuid", home.uuid)
            .set("var_lib_uuid", var_lib.uuid)
            .set("home_label", home.label)
            .set("var_lib_label", var_lib.label)
            .set("esp_uuid", esp.uuid)
            .set("grub_efi", sys.is_file(&format!("/boot/efi/{GRUB_EFI}")))
            .set("nuts", nuts)
            .set("refusals", refusals)
            .build(),
    })
}

/// The refusal of an overlay at `/` that isn't NX Overlayroot's; ARG is the
/// kernel line's `overlayroot=`.
fn foreign_overlay(mounts: &[Mount], arg: Option<&str>) -> Option<String> {
    // autorewritten
    let tmpfs = arg.is_some_and(|a| a == "tmpfs" || a.starts_with("tmpfs:"));
    if tmpfs && overlayroot_mounted(mounts) {
        return None;
    }
    let lower = root_overlay(mounts).and_then(lowerdir);
    Some(format!(
        "Nitrux: / is an overlay that isn't NX Overlayroot's tmpfs root over {LOWER} (lowerdir {}, overlayroot={} on the kernel line): bko-holt supports Nitrux as its installer sets it up, with overlayroot=tmpfs, or booted with overlayroot=disabled (docs/design/nitrux.md)",
        lower.as_deref().unwrap_or("(none)"),
        arg.unwrap_or("(none)")
    ))
}

/// Under overlayroot: the source read at `LOWER` becomes the backup's `/`,
/// and the tmpfs upper, with all that is mounted in it, is no source.
fn use_real_root(sources: &mut Vec<BackupSource>, refusals: &mut Vec<String>) {
    // autorewritten
    match sources.iter_mut().find(|s| s.from.as_deref() == Some(LOWER)) {
        Some(root) => {
            root.path = "/".into();
            root.note = Some(ROOT_NOTE.into());
        }
        None => refusals.push(format!(
            "Nitrux: nothing mounted at {LOWER} is among the backup's sources: the real root can't be backed up"
        )),
    }
    let in_upper = |from: &str| {
        from.strip_prefix(UPPER)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    sources.retain(|s| s.path == "/" || !s.from.as_deref().is_some_and(in_upper));
    // They were sorted by path, and the root's has just changed.
    sources.sort_by(|a, b| a.path.cmp(&b.path));
}

/// The filesystems at `TREE`'s places, in its order.  A place with none is
/// a refusal, and all of its `Fs` is unknown.
fn tree_filesystems(
    sources: &[BackupSource],
    fs: &dyn Fn(&str) -> Fs,
    refusals: &mut Vec<String>,
) -> [Fs; 4] {
    // autorewritten
    TREE.map(|place| {
        let source = sources.iter().find(|s| s.path == place);
        if let Some(device) = source.and_then(|s| s.device.as_deref()) {
            return fs(device);
        }
        refusals.push(format!(
            "Nitrux: nothing is mounted at {place}, where its installer puts a filesystem of its own (/, /home, /var/lib and the ESP at /boot/efi): a backup would miss its files; bko-holt supports Nitrux as its installer lays it out (a BIOS install, with no ESP, isn't supported)"
        ));
        Fs {
            uuid: None,
            label: None,
            fstype: None,
            luks: None,
        }
    })
}

/// What NUTS is doing on the running system, for `boot.nitrux.nuts`; a
/// refusal while it may be writing, a warning of what else a backup should
/// know.
///
/// (nuts-cpp a96f222d) nuts-helper's `applyUpdate` creates the lock (no pid
/// in it) before anything else and removes it on every return; only
/// nuts-agent, which it runs through overlayroot-chroot, writes the real
/// root and /var/lib.  A helper killed part-way leaves the lock in /run
/// until the next start, and NUTS itself won't run while it's there: such a
/// lock, with no NUTS process alive, is only a warning.
fn nuts_at_work(sys: &Sys, refusals: &mut Vec<String>) -> Vec<&'static str> {
    // autorewritten
    let mut seen = Vec::new();
    let agent = running(sys, NUTS_AGENT);
    let helper = running(sys, NUTS_HELPER);
    let chroot = running(sys, OVERLAYROOT_CHROOT);
    let lock = [NUTS_LOCK, NUTS_LOCK_VAR]
        .into_iter()
        .find(|path| sys.exists(path));
    if lock.is_some() {
        seen.push("lock");
    }
    if let Some(pids) = agent {
        refusals.push(format!(
            "Nitrux: {NUTS_AGENT} is running (pid {pids}): NUTS is unpacking an update into the real root; dump again when it's done"
        ));
        seen.push("agent");
    } else if let Some(lock) = lock {
        let alive: Vec<String> = [(NUTS_HELPER, helper), (OVERLAYROOT_CHROOT, chroot)]
            .into_iter()
            .filter_map(|(name, pids)| pids.map(|pids| format!("{name} (pid {pids})")))
            .collect();
        if alive.is_empty() {
            sys.warn(format!(
                "Nitrux: {lock} is there, but no NUTS process is running: an update stopped part-way since this start (NUTS itself won't run again until a restart clears it); check that / and /var/lib are whole before a backup you mean to keep"
            ));
        } else {
            refusals.push(format!(
                "Nitrux: {lock} is there and {} is running: NUTS is applying an update to / and /var/lib, and a backup now could pair a new /var/lib with an old /; dump again when it's done",
                alive.join(", ")
            ));
        }
    } else if let Some(pids) = chroot {
        sys.warn(format!(
            "Nitrux: {OVERLAYROOT_CHROOT} is running (pid {pids}): the real root is writable in its session, and what it changes while the backup reads / may be half in it"
        ));
        seen.push("chroot");
    }
    // nuts-helper's step before applyUpdate (no lock yet): xfsdump of the
    // real root into /home/.nuts, then zstd.
    if let Some(pids) = running(sys, "xfsdump") {
        sys.warn(format!(
            "Nitrux: xfsdump is running (pid {pids}): NUTS (or someone) is writing a dump of the real root, under /home/.nuts for NUTS's own; the backup may hold it half-written, and NUTS's update may follow"
        ));
        seen.push("xfsdump");
    }
    if sys.exists(NUTS_PENDING) {
        sys.warn(format!(
            "Nitrux: NUTS applied an update that this system hasn't started yet ({NUTS_PENDING}): the backup has the updated / and /var/lib, but the dump's kernel and versions are the running one's; restart before a backup you mean to keep"
        ));
        seen.push("pending_reboot");
    }
    seen
}

/// The process ids whose program is NAME, lowest first, as the messages
/// have them ("812, 1034"); None if it isn't running.
fn running(sys: &Sys, name: &str) -> Option<String> {
    // autorewritten
    let mut pids = sys.list("/proc");
    pids.retain(|entry| {
        !entry.is_empty()
            && entry.bytes().all(|c| c.is_ascii_digit())
            && sys
                .read(&format!("/proc/{entry}/cmdline"))
                .is_some_and(|cmdline| runs(&cmdline, name))
    });
    pids.sort_by_key(|pid| pid.parse::<u64>().unwrap_or(0));
    (!pids.is_empty()).then(|| pids.join(", "))
}

/// Whether CMDLINE (/proc's: the arguments, a NUL after each) is program
/// NAME's: argv[0]'s last component, or argv[1]'s where argv[0] is a shell
/// running a script.
fn runs(cmdline: &str, name: &str) -> bool {
    let mut args = cmdline
        .split('\0')
        .map(|arg| arg.rsplit_once('/').map_or(arg, |(_, last)| last));
    match args.next() {
        Some("sh" | "bash" | "dash") => args.next() == Some(name),
        program => program == Some(name),
    }
}

/// What dump says of the LUKS2 containers (LUKS, their devices; KEPT,
/// those whose header this dump kept): without the header, load makes a
/// new one.
pub(crate) fn header_note(sys: &Sys, luks: &[String], kept: &[String]) {
    let without: Vec<&str> = luks
        .iter()
        .filter(|d| !kept.contains(d))
        .map(String::as_str)
        .collect();
    if !without.is_empty() {
        sys.warn(format!(
            "Nitrux: the LUKS2 header of {} isn't kept: load would make each container anew (its UUID kept, a new volume key, the passphrase given to load and a keyslot for /crypto_keyfile.bin, the source's key derivation costs). `bko-holt dump{}` keeps the source's keyslots as they are",
            without.join(", "),
            without
                .iter()
                .map(|d| format!(" --keep-luks-header {d}"))
                .collect::<String>()
        ));
    }
}

/// BOOT (the dump's boot section) with `boot.nitrux` in it.
pub(crate) fn add_to_boot(mut boot: Value, d: Option<&Dump>) -> Value {
    if let Some(d) = d {
        boot.put("nitrux", d.json.clone());
    }
    boot
}

/// Why a dump can't be used, when it's Nitrux's and refused.
pub(crate) fn refusal(v: &Value) -> Option<String> {
    let r: Vec<&str> = v
        .at(&["boot", "nitrux", "refusals"])
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (!r.is_empty()).then(|| r.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mounts::parse_mountinfo;

    const OVL: &str = "rw,lowerdir=/media/root-ro,upperdir=/media/root-rw//overlay,workdir=/media/root-rw/overlay-workdir/_,uuid=on";

    #[test]
    fn overlayroot_on_the_kernel_line() {
        assert_eq!(
            overlayroot_arg(
                "BOOT_IMAGE=/boot/vmlinuz root=UUID=x overlayroot=tmpfs:swap=1,recurse=0 quiet"
            ),
            Some("tmpfs:swap=1,recurse=0")
        );
        assert_eq!(
            overlayroot_arg("overlayroot=tmpfs overlayroot=disabled"),
            Some("disabled")
        );
        assert_eq!(overlayroot_arg("root=/dev/sda1 nx_rescue=1"), None);
        assert_eq!(overlayroot_arg("xoverlayroot=tmpfs"), None);
    }

    /// Run 7's `/`, with or without its lower mounted; another overlay's;
    /// the XFS at `/` (overlayroot=disabled).
    #[test]
    fn which_root() {
        let lower = "27 22 254:0 / /media/root-ro ro,relatime - xfs /dev/mapper/luks-x ro\n";
        let ovl = format!("22 1 0:27 / / rw,relatime - overlay overlayroot {OVL}\n");
        let m = parse_mountinfo(&format!("{ovl}{lower}"));
        assert!(overlayroot_mounted(&m));
        let os = crate::osrel::parse("ID=nitrux\nVERSION_ID=\"7.0.0\"\n");
        assert_eq!(
            real_path(Some(&os), &m, "/etc/fstab"),
            "/media/root-ro/etc/fstab"
        );
        // Not Nitrux: its own /etc/fstab, whatever the mounts.
        let deb = crate::osrel::parse("ID=debian\nVERSION_ID=13\n");
        assert_eq!(real_path(Some(&deb), &m, "/etc/fstab"), "/etc/fstab");
        // A trailing slash, as overlayroot's fstab line has it.
        let m = parse_mountinfo(&format!("{}{lower}", ovl.replace("root-ro,", "root-ro/,")));
        assert!(overlayroot_mounted(&m));
        // The lower not mounted at its place.
        assert!(!overlayroot_mounted(&parse_mountinfo(&ovl)));
        // Another overlay (two lowers, another place).
        for o in [
            OVL.replace("lowerdir=/media/root-ro", "lowerdir=/media/root-ro:/x"),
            OVL.replace("lowerdir=/media/root-ro", "lowerdir=/sysroot"),
        ] {
            let m = parse_mountinfo(&format!(
                "22 1 0:27 / / rw - overlay overlayroot {o}\n{lower}"
            ));
            assert!(!overlayroot_mounted(&m), "{o}");
        }
        // overlayroot=disabled: the XFS itself at /.
        let m = parse_mountinfo("27 1 254:0 / / rw,relatime - xfs /dev/mapper/luks-x rw\n");
        assert!(!overlayroot_mounted(&m));
        assert_eq!(real_path(Some(&os), &m, "/etc/crypttab"), "/etc/crypttab");
    }

    fn src(path: &str, dev: &str) -> BackupSource {
        BackupSource {
            path: path.into(),
            from: Some(path.into()),
            device: Some(dev.into()),
            fstype: "f2fs".into(),
            source: format!("/dev/{dev}"),
            subvol: None,
            mount: None,
            note: None,
        }
    }

    /// /Users and /System/* are binds of the tree's filesystems: left out;
    /// one of another filesystem is refused.
    #[test]
    fn binds_left_out() {
        let mut s = vec![
            src("/", "dm-0"),
            src("/Users", "dm-1"),
            src("/boot/efi", "nvme0n1p1"),
            src("/home", "dm-1"),
            src("/var/lib", "dm-2"),
        ];
        let mut r = Vec::new();
        drop_binds(&mut s, &mut r, true);
        assert!(r.is_empty(), "{r:?}");
        assert_eq!(
            s.iter().map(|x| x.path.as_str()).collect::<Vec<_>>(),
            ["/", "/boot/efi", "/home", "/var/lib"]
        );
        let mut s = vec![
            src("/", "dm-0"),
            src("/home", "dm-1"),
            src("/Users", "sdb1"),
            src("/System/Boot", "dm-0"),
        ];
        drop_binds(&mut s, &mut r, true);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].contains("/Users (sdb1)"), "{r:?}");
        assert_eq!(s.len(), 2);
        // Inside the real root: NUTS's agent's mounts, dropped; another
        // filesystem, refused; without overlayroot, an ordinary mount.
        let mut r = Vec::new();
        let mut s = vec![
            src("/", "dm-0"),
            src("/home", "dm-1"),
            src("/var/lib", "dm-2"),
            src("/media/root-ro/home", "dm-1"),
            src("/media/root-ro/var/lib", "dm-2"),
        ];
        drop_binds(&mut s, &mut r, true);
        assert!(r.is_empty(), "{r:?}");
        assert_eq!(s.len(), 3);
        let mut s = vec![src("/", "dm-0"), src("/media/root-ro/mnt", "sdb1")];
        drop_binds(&mut s, &mut r, true);
        assert!(
            r[0].contains("/media/root-ro/mnt (sdb1) is mounted inside the real root"),
            "{r:?}"
        );
        let mut r = Vec::new();
        let mut s = vec![src("/", "dm-0"), src("/media/root-ro/mnt", "sdb1")];
        drop_binds(&mut s, &mut r, false);
        assert!(r.is_empty() && s.len() == 2, "{r:?}");
    }
}
