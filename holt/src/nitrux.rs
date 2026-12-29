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
    // autorewritten
    let without: Vec<&str> = luks
        .iter()
        .filter(|d| !kept.contains(d))
        .map(String::as_str)
        .collect();
    if without.is_empty() {
        return;
    }
    sys.warn(format!(
        "Nitrux: the LUKS2 header of {} isn't kept: load would make each container anew (its UUID kept, a new volume key, the passphrase given to load and a keyslot for /crypto_keyfile.bin, the source's key derivation costs). `bko-holt dump --keep-luks-header {}` keeps the source's keyslots as they are",
        without.join(", "),
        without.join(" --keep-luks-header ")
    ));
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
    let reasons: Vec<&str> = v
        .at(&["boot", "nitrux", "refusals"])?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mounts::parse_mountinfo;
    use crate::sys::{FakeRunner, SourceChroot};
    use crate::testutil::Tree;

    /// Run 7's `/` and the XFS below it, as /proc/self/mountinfo has them.
    const OVERLAY: &str = "22 1 0:27 / / rw,relatime - overlay overlayroot rw,lowerdir=/media/root-ro,upperdir=/media/root-rw//overlay,workdir=/media/root-rw/overlay-workdir/_,uuid=on\n";
    const REAL_ROOT: &str =
        "27 22 254:0 / /media/root-ro ro,relatime - xfs /dev/mapper/luks-x ro\n";
    /// The same XFS booted with overlayroot=disabled.
    const PLAIN_ROOT: &str = "27 1 254:0 / / rw,relatime - xfs /dev/mapper/luks-x rw\n";

    /// A source read where it's mounted.
    fn src(path: &str, dev: &str) -> BackupSource {
        // autorewritten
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

    fn paths(sources: &[BackupSource]) -> Vec<&str> {
        sources.iter().map(|s| s.path.as_str()).collect()
    }

    /// A system for `read`: Nitrux under NX Overlayroot as it should be,
    /// until a test changes a part.
    struct Machine {
        id: &'static str,
        mounts: String,
        sources: Vec<BackupSource>,
        files: Vec<(&'static str, &'static str)>,
        offline: bool,
    }

    /// What `read` makes of a `Machine`.
    struct Seen {
        json: Option<Value>,
        sources: Vec<BackupSource>,
        warnings: Vec<String>,
    }

    impl Machine {
        fn overlayroot() -> Self {
            // autorewritten
            Self {
                id: "nitrux",
                mounts: format!("{OVERLAY}{REAL_ROOT}"),
                sources: vec![
                    src("/boot/efi", "sda1"),
                    src("/home", "dm-1"),
                    src("/media/root-ro", "dm-0"),
                    src("/var/lib", "dm-2"),
                ],
                files: vec![("/proc/cmdline", "quiet overlayroot=tmpfs:swap=1\n")],
                offline: false,
            }
        }

        fn plain() -> Self {
            let mut m = Self::overlayroot();
            m.mounts = PLAIN_ROOT.into();
            m.sources[2] = src("/", "dm-0");
            m.files = vec![("/proc/cmdline", "overlayroot=disabled\n")];
            m
        }

        fn read(mut self) -> Seen {
            // autorewritten
            let tree = Tree::new("nitrux");
            for (path, text) in &self.files {
                tree.file(path, text);
            }
            let sys = Sys::new(tree.root(), Box::new(FakeRunner::default()), true)
                .with_source(self.offline.then(SourceChroot::default));
            let os = crate::osrel::parse(&format!("ID={}\n", self.id));
            let mounts = parse_mountinfo(&self.mounts);
            let dump = read(&sys, Some(&os), &mounts, &mut self.sources, &|dev| Fs {
                uuid: Some(format!("{dev}-uuid")),
                label: Some(format!("{dev}-label")),
                fstype: Some(if dev == "dm-0" { "xfs" } else { "f2fs" }.into()),
                luks: Some(format!("{dev}-luks")),
            });
            Seen {
                json: dump.map(|d| d.json),
                sources: self.sources,
                warnings: sys.warnings(),
            }
        }
    }

    impl Seen {
        fn get(&self, key: &str) -> &Value {
            self.json.as_ref().unwrap().get(key).unwrap()
        }

        fn strings(&self, key: &str) -> Vec<&str> {
            let list = self.get(key).as_array().unwrap();
            list.iter().map(|v| v.as_str().unwrap()).collect()
        }
    }

    /// Asserts that TEXTS has as many entries as WANTS, each with its want
    /// in it, in this order.
    #[track_caller]
    fn assert_each_has<T: AsRef<str> + std::fmt::Debug>(texts: &[T], wants: &[&str]) {
        assert_eq!(texts.len(), wants.len(), "{texts:#?} for {wants:#?}");
        for (text, want) in texts.iter().zip(wants) {
            assert!(text.as_ref().contains(want), "{want}: {text:?}");
        }
    }

    #[test]
    fn overlayroot_on_the_kernel_line() {
        // autorewritten
        for (cmdline, want) in [
            (
                "BOOT_IMAGE=/boot/vmlinuz root=UUID=x overlayroot=tmpfs:swap=1,recurse=0 quiet",
                Some("tmpfs:swap=1,recurse=0"),
            ),
            ("overlayroot=tmpfs overlayroot=disabled", Some("disabled")),
            ("overlayroot=tmpfs\toverlayroot=\n", Some("")),
            ("root=/dev/sda1 nx_rescue=1", None),
            ("xoverlayroot=tmpfs", None),
            ("overlayroot", None),
        ] {
            assert_eq!(overlayroot_arg(cmdline), want, "{cmdline}");
        }
    }

    /// Which `/` is NX Overlayroot's, and where the installer's own /etc
    /// is then read.
    #[test]
    fn which_root() {
        // autorewritten
        let is_overlayroot = |mountinfo: &str| overlayroot_mounted(&parse_mountinfo(mountinfo));
        let lower_is = |dir: &str| {
            let overlay = OVERLAY.replace("lowerdir=/media/root-ro", &format!("lowerdir={dir}"));
            format!("{overlay}{REAL_ROOT}")
        };
        let run7 = format!("{OVERLAY}{REAL_ROOT}");
        assert!(is_overlayroot(&run7));
        // As overlayroot's fstab line has it.
        assert!(is_overlayroot(&lower_is("/media/root-ro/")));
        // The first of two.
        assert!(is_overlayroot(&lower_is("/media/root-ro,lowerdir=/x")));
        // Other overlays.
        for dir in ["/media/root-ro:/x", "/sysroot", "/", "/media/root-ro/x"] {
            assert!(!is_overlayroot(&lower_is(dir)), "{dir}");
        }
        // The lower not mounted at its place.
        assert!(!is_overlayroot(OVERLAY));
        // overlayroot=disabled: the XFS itself at /.
        assert!(!is_overlayroot(PLAIN_ROOT));
        // An overlay, but not at /.
        let elsewhere = run7.replace(" / / rw", " / /mnt rw");
        assert!(!is_overlayroot(&elsewhere));
        // Of two overlays at / the last counts.
        let other = lower_is("/sysroot");
        assert!(!is_overlayroot(&format!("{run7}{other}")));
        assert!(is_overlayroot(&format!("{other}{run7}")));

        let nitrux = crate::osrel::parse("ID=nitrux\nVERSION_ID=\"7.0.0\"\n");
        let debian = crate::osrel::parse("ID=debian\nVERSION_ID=13\n");
        let run7 = parse_mountinfo(&run7);
        let plain = parse_mountinfo(PLAIN_ROOT);
        for (os, mounts, want) in [
            (Some(&nitrux), &run7, "/media/root-ro/etc/fstab"),
            (Some(&nitrux), &plain, "/etc/fstab"),
            // Not Nitrux: its own /etc/fstab, whatever the mounts.
            (Some(&debian), &run7, "/etc/fstab"),
            (None, &run7, "/etc/fstab"),
        ] {
            assert_eq!(real_path(os, mounts, "/etc/fstab"), want, "{os:?}");
        }
        assert_eq!(
            real_path(Some(&nitrux), &plain, "/etc/crypttab"),
            "/etc/crypttab"
        );
    }

    /// What `drop_binds` leaves of SOURCES, and what it refuses.
    fn without_binds(
        mut sources: Vec<BackupSource>,
        overlay: bool,
    ) -> (Vec<BackupSource>, Vec<String>) {
        let mut refusals = Vec::new();
        drop_binds(&mut sources, &mut refusals, overlay);
        (sources, refusals)
    }

    /// /Users and /System/* are binds of the tree's filesystems: left out;
    /// one of another filesystem is refused, and left out too.
    #[test]
    fn binds_left_out() {
        // autorewritten
        let (kept, refusals) = without_binds(
            vec![
                src("/", "dm-0"),
                src("/System", "dm-0"),
                src("/System/Boot", "dm-0"),
                src("/Users", "dm-1"),
                src("/boot/efi", "nvme0n1p1"),
                src("/home", "dm-1"),
                src("/var/lib", "dm-2"),
            ],
            true,
        );
        assert_eq!(paths(&kept), ["/", "/boot/efi", "/home", "/var/lib"]);
        assert!(refusals.is_empty(), "{refusals:?}");

        // One whose device isn't known goes by its source's name.
        let mut unknown = src("/System/Data", "sdc1");
        unknown.device = None;
        let (kept, refusals) = without_binds(
            vec![
                src("/", "dm-0"),
                src("/home", "dm-1"),
                src("/Users", "sdb1"),
                src("/System/Boot", "dm-0"),
                unknown,
            ],
            true,
        );
        assert_eq!(paths(&kept), ["/", "/home"]);
        assert_eq!(
            refusals,
            ["/Users (sdb1)", "/System/Data (/dev/sdc1)"].map(|bind| format!(
                "Nitrux: {bind} is mounted where mountbinds binds the system's own directories, but isn't one of the backup's filesystems (/, /home, /var/lib, /boot/efi): bko-holt doesn't know what it is"
            ))
        );

        // Names that only begin alike are an admin's own mounts.
        let own = vec![src("/Systemd", "sdb1"), src("/Users/x", "sdb2")];
        let (kept, refusals) = without_binds(own, true);
        assert_eq!(paths(&kept), ["/Systemd", "/Users/x"]);
        assert!(refusals.is_empty(), "{refusals:?}");
    }

    /// Inside the real root: the mounts NUTS's agent leaves are dropped,
    /// another filesystem is refused; without overlayroot it's an ordinary
    /// mount.
    #[test]
    fn binds_inside_the_real_root() {
        // autorewritten
        // One known only by where it's read from, one only by its path.
        let mut moved = src("/srv", "dm-1");
        moved.from = Some("/media/root-ro/srv".into());
        let mut unmounted = src("/media/root-ro/opt", "dm-1");
        unmounted.from = None;
        let (kept, refusals) = without_binds(
            vec![
                src("/", "dm-0"),
                src("/home", "dm-1"),
                src("/var/lib", "dm-2"),
                src("/media/root-ro/home", "dm-1"),
                src("/media/root-ro/var/lib", "dm-2"),
                moved,
                unmounted,
                src("/media/root-ro", "dm-0"),
                src("/media/root-rot", "sdb1"),
            ],
            true,
        );
        assert_eq!(
            paths(&kept),
            [
                "/",
                "/home",
                "/var/lib",
                "/media/root-ro",
                "/media/root-rot"
            ]
        );
        assert!(refusals.is_empty(), "{refusals:?}");

        let foreign = vec![src("/", "dm-0"), src("/media/root-ro/mnt", "sdb1")];
        let (kept, refusals) = without_binds(foreign.clone(), true);
        assert_eq!(paths(&kept), ["/"]);
        assert_each_has(
            &refusals,
            &["/media/root-ro/mnt (sdb1) is mounted inside the real root"],
        );
        let (kept, refusals) = without_binds(foreign.clone(), false);
        assert_eq!(kept, foreign);
        assert!(refusals.is_empty(), "{refusals:?}");
    }

    /// Under NX Overlayroot: the real root read at /media/root-ro as `/`,
    /// nothing of the tmpfs upper, and all of `boot.nitrux`.
    #[test]
    fn dump_under_overlayroot() {
        // autorewritten
        let mut m = Machine::overlayroot();
        // A source that has `/` already stays, behind the real root.
        let mut second = src("/", "sdc1");
        second.from = Some(UPPER.into());
        m.sources.push(second);
        m.sources.push(src("/media/root-ro/home", "dm-1"));
        m.sources.push(src("/media/root-rw", "tmpfs"));
        m.sources.push(src("/media/root-rw/overlay", "tmpfs"));
        m.sources.push(src("/media/root-rwx", "sdb1"));
        m.files.push(("/boot/efi/EFI/Nitrux/grubx64.efi", ""));
        let seen = m.read();
        assert_eq!(
            seen.json.as_ref().unwrap().compact(),
            concat!(
                r#"{"mode":"overlayroot","overlayroot":"tmpfs:swap=1","lower":"/media/root-ro","#,
                r#""root_uuid":"dm-0-uuid","root_label":"dm-0-label","root_luks_uuid":"dm-0-luks","#,
                r#""home_uuid":"dm-1-uuid","var_lib_uuid":"dm-2-uuid","#,
                r#""home_label":"dm-1-label","var_lib_label":"dm-2-label","#,
                r#""esp_uuid":"sda1-uuid","grub_efi":true,"nuts":[],"refusals":[]}"#
            )
        );
        assert_eq!(
            paths(&seen.sources),
            [
                "/",
                "/",
                "/boot/efi",
                "/home",
                "/media/root-rwx",
                "/var/lib"
            ]
        );
        let root = &seen.sources[0];
        assert_eq!(root.from.as_deref(), Some(LOWER));
        assert_eq!(root.note.as_deref(), Some(ROOT_NOTE));
        assert!(seen.warnings.is_empty(), "{:?}", seen.warnings);
    }

    /// Without the overlay the sources are only rid of the binds.
    #[test]
    fn dump_without_overlayroot() {
        // autorewritten
        let mut m = Machine::plain();
        m.sources.push(src("/media/root-rw", "sdb1"));
        m.sources.push(src("/media/root-ro/home", "sdb2"));
        m.sources.push(src("/Users", "dm-1"));
        let want = m.sources[..6].to_vec();
        let seen = m.read();
        assert_eq!(seen.get("mode").as_str(), Some("plain"));
        assert_eq!(seen.get("overlayroot").as_str(), Some("disabled"));
        assert!(seen.get("lower").is_null());
        assert_eq!(seen.get("grub_efi").as_bool(), Some(false));
        assert!(seen.strings("refusals").is_empty());
        assert_eq!(seen.sources, want);
    }

    /// In an opened source the overlay, the kernel line and the processes
    /// are the rescue system's; the ESP is still the machine's.
    #[test]
    fn dump_of_an_opened_source() {
        // autorewritten
        let mut m = Machine::plain();
        m.offline = true;
        m.mounts = OVERLAY.into();
        m.files = vec![
            ("/proc/cmdline", "overlayroot=tmpfs"),
            ("/proc/7/cmdline", "nuts-agent\0"),
            (NUTS_LOCK, ""),
            (NUTS_PENDING, ""),
            ("/boot/efi/EFI/Nitrux/grubx64.efi", ""),
        ];
        let seen = m.read();
        assert_eq!(seen.get("mode").as_str(), Some("offline"));
        assert!(seen.get("overlayroot").is_null());
        assert!(seen.get("lower").is_null());
        assert_eq!(seen.get("grub_efi").as_bool(), Some(true));
        assert!(seen.strings("nuts").is_empty());
        assert!(seen.strings("refusals").is_empty());
        assert!(seen.warnings.is_empty(), "{:?}", seen.warnings);
    }

    #[test]
    fn another_system_is_left_alone() {
        let mut m = Machine::overlayroot();
        m.id = "debian";
        m.sources.push(src("/Users", "dm-1"));
        let want = m.sources.clone();
        let seen = m.read();
        assert!(seen.json.is_none());
        assert_eq!(seen.sources, want);
    }

    /// The overlay has to be overlayroot's, and the kernel line has to say
    /// tmpfs.
    #[test]
    fn another_overlay_is_refused() {
        // autorewritten
        let refusals = |mounts: String, cmdline: &'static str| {
            let mut m = Machine::overlayroot();
            m.mounts = mounts;
            m.files = vec![("/proc/cmdline", cmdline)];
            let seen = m.read();
            assert_eq!(seen.get("mode").as_str(), Some("overlayroot"));
            assert_eq!(seen.get("lower").as_str(), Some(LOWER));
            seen.strings("refusals").join("; ")
        };
        let run7 = format!("{OVERLAY}{REAL_ROOT}");
        assert_eq!(refusals(run7.clone(), "overlayroot=tmpfs"), "");
        for (mounts, cmdline, want) in [
            (
                run7.clone(),
                "quiet",
                "(lowerdir /media/root-ro, overlayroot=(none) on",
            ),
            (
                run7.clone(),
                "overlayroot=tmpfsx",
                "(lowerdir /media/root-ro, overlayroot=tmpfsx on",
            ),
            (
                OVERLAY.into(),
                "overlayroot=tmpfs",
                "(lowerdir /media/root-ro, overlayroot=tmpfs on",
            ),
            (
                run7.replace("lowerdir=/media/root-ro", "lowerdir=//"),
                "overlayroot=tmpfs",
                "(lowerdir /, overlayroot=tmpfs on",
            ),
            (
                run7.replace("lowerdir=", "x="),
                "overlayroot=",
                "(lowerdir (none), overlayroot= on",
            ),
        ] {
            let got = refusals(mounts, cmdline);
            assert!(got.contains(want), "{want}: {got}");
            assert!(!got.contains("; Nitrux:"), "one refusal: {got}");
        }
    }

    /// The refusals of a system with nearly everything wrong, in their order.
    #[test]
    fn refusals_in_order() {
        // autorewritten
        let mut m = Machine::overlayroot();
        m.files = vec![("/proc/7/cmdline", "/usr/sbin/nuts-agent\0params\0")];
        m.sources = vec![src("/Users", "sdb1")];
        assert_each_has(
            &m.read().strings("refusals"),
            &[
                "isn't NX Overlayroot's tmpfs root",
                "nothing mounted at /media/root-ro is among the backup's sources",
                "/Users (sdb1)",
                "nothing is mounted at /, ",
                "nothing is mounted at /boot/efi, ",
                "nothing is mounted at /home, ",
                "nothing is mounted at /var/lib, ",
                "nuts-agent is running (pid 7)",
            ],
        );

        // A place whose device isn't known counts as empty; a root that
        // isn't XFS.
        let mut m = Machine::plain();
        m.sources[1].device = None;
        m.sources[2] = src("/", "sdb2");
        let seen = m.read();
        assert_each_has(
            &seen.strings("refusals"),
            &["nothing is mounted at /home, ", "/ is f2fs, not the XFS"],
        );
        assert!(seen.get("home_uuid").is_null());
        assert_eq!(seen.get("root_uuid").as_str(), Some("sdb2-uuid"));
    }

    /// `boot.nitrux.nuts`, the refusals and the warnings with FILES there.
    #[track_caller]
    fn assert_nuts(
        files: &[(&'static str, &'static str)],
        nuts: &[&str],
        refusals: &[&str],
        warnings: &[&str],
    ) {
        // autorewritten
        let mut m = Machine::overlayroot();
        m.files.extend(files);
        let seen = m.read();
        assert_eq!(seen.strings("nuts"), nuts);
        assert_each_has(&seen.strings("refusals"), refusals);
        assert_each_has(&seen.warnings, warnings);
    }

    #[test]
    fn nuts_at_work_or_not() {
        // autorewritten
        const HELPER: (&str, &str) = ("/proc/90/cmdline", "/usr/libexec/nuts-helper\0");
        const CHROOT: (&str, &str) = (
            "/proc/91/cmdline",
            "/bin/sh\0/usr/sbin/overlayroot-chroot\0/usr/sbin/nuts-agent\0",
        );
        const AGENT: (&str, &str) = ("/proc/92/cmdline", "/usr/sbin/nuts-agent\0params\0");
        const LOCK: (&str, &str) = (NUTS_LOCK, "");
        const VAR_LOCK: (&str, &str) = ("/var/run/nuts-cpp.lock", "");

        // The service idle.
        assert_nuts(&[HELPER], &[], &[], &[]);
        // An update under way.
        assert_nuts(
            &[LOCK, VAR_LOCK, HELPER, CHROOT],
            &["lock"],
            &[
                "Nitrux: /run/nuts-cpp.lock is there and nuts-helper (pid 90), overlayroot-chroot (pid 91) is running",
            ],
            &[],
        );
        // The agent's refusal stands for the lock's.
        assert_nuts(
            &[LOCK, HELPER, CHROOT, AGENT],
            &["lock", "agent"],
            &["nuts-agent is running (pid 92)"],
            &[],
        );
        assert_nuts(
            &[CHROOT, AGENT],
            &["agent"],
            &["nuts-agent is running (pid 92)"],
            &[],
        );
        // A lock that a dead update left.
        assert_nuts(
            &[VAR_LOCK],
            &["lock"],
            &[],
            &["/var/run/nuts-cpp.lock is there, but no NUTS process is running"],
        );
        // All that is only warned of.
        assert_nuts(
            &[
                CHROOT,
                ("/proc/93/cmdline", "xfsdump\0-l\0"),
                (NUTS_PENDING, ""),
            ],
            &["chroot", "xfsdump", "pending_reboot"],
            &[],
            &[
                "overlayroot-chroot is running (pid 91)",
                "xfsdump is running (pid 93)",
                "hasn't started yet (/run/nuts-cpp-pending-reboot)",
            ],
        );
    }

    /// Which processes are a program's: by argv[0], or by a shell's script.
    #[test]
    fn processes_of_a_program() {
        // autorewritten
        assert_nuts(
            &[
                ("/proc/1000/cmdline", "nuts-agent\0"),
                ("/proc/20/cmdline", "bash\0/usr/sbin/nuts-agent\0"),
                ("/proc/3/cmdline", "/bin/dash\0nuts-agent\0"),
            ],
            &["agent"],
            &["nuts-agent is running (pid 3, 20, 1000)"],
            &[],
        );
        // None of these: a kernel thread, no process, another program (also
        // one with the name as an argument), a shell with an option before the
        // script or with no script.
        assert_nuts(
            &[
                ("/proc/2/cmdline", ""),
                ("/proc/4x/cmdline", "nuts-agent\0"),
                ("/proc/5/cmdline", "/usr/sbin/nuts-agent2\0"),
                ("/proc/6/cmdline", "/opt/nuts-agent/x\0"),
                ("/proc/7/cmdline", "less\0nuts-agent\0"),
                ("/proc/8/cmdline", "bash\0-e\0nuts-agent\0"),
                ("/proc/9/cmdline", "/bin/sh"),
            ],
            &[],
            &[],
            &[],
        );
    }

    /// One warning for all containers whose header isn't kept.
    #[test]
    fn headers_not_kept() {
        // autorewritten
        let warnings = |luks: &[&str], kept: &[&str]| {
            let strings =
                |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
            let tree = Tree::new("nitrux-headers");
            let sys = Sys::new(tree.root(), Box::new(FakeRunner::default()), true);
            header_note(&sys, &strings(luks), &strings(kept));
            sys.warnings()
        };
        assert!(warnings(&[], &[]).is_empty());
        assert!(warnings(&["sda2", "sda3"], &["sda3", "sda2"]).is_empty());
        let w = warnings(&["sda3", "sda4", "sda2"], &["sda4"]);
        assert_each_has(&w, &["the LUKS2 header of sda3, sda2 isn't kept: "]);
        assert_each_has(
            &w,
            &["`bko-holt dump --keep-luks-header sda3 --keep-luks-header sda2` keeps"],
        );
    }

    #[test]
    fn boot_section_and_refusal() {
        // autorewritten
        let boot = || Obj::new().set("nitrux", "old").set("x", "y").build();
        let refused = |refusals: Vec<Value>| {
            let json = Obj::new().set("refusals", refusals).build();
            let boot = add_to_boot(boot(), Some(&Dump { json }));
            Obj::new().set("boot", boot).build()
        };
        assert_eq!(add_to_boot(boot(), None), boot());
        let two = refused(vec!["a".into(), true.into(), "b".into()]);
        assert_eq!(
            two.compact(),
            r#"{"boot":{"nitrux":{"refusals":["a",true,"b"]},"x":"y"}}"#
        );
        assert_eq!(refusal(&two).as_deref(), Some("a; b"));
        assert_eq!(refusal(&refused(vec!["a".into()])).as_deref(), Some("a"));
        assert_eq!(refusal(&refused(vec![true.into()])), None);
        assert_eq!(refusal(&refused(Vec::new())), None);
        // Another system's dump.
        assert_eq!(refusal(&Obj::new().build()), None);
    }
}
