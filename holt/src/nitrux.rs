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
/// The program NUTS runs inside overlayroot-chroot to unpack an update.
const NUTS_AGENT: &str = "nuts-agent";
/// GRUB on the ESP: grub-install --bootloader-id=Nitrux, no shim.
pub(crate) const GRUB_EFI: &str = "EFI/Nitrux/grubx64.efi";
/// `/`'s note in `storage.backup_sources` under overlayroot.
pub(crate) const ROOT_NOTE: &str = "Nitrux: / is the real root filesystem, read where NX Overlayroot mounts it read-only (/media/root-ro); never the merged overlay /, nor its tmpfs upper (/media/root-rw), whose changes Nitrux itself discards at the next start: this boot's changes under / that weren't written into the real root aren't in the backup (docs/design/nitrux.md)";

/// Whether os-release names Nitrux.
pub(crate) fn is_nitrux(os: Option<&OsRelease>) -> bool {
    os.and_then(|o| o.get("ID")) == Some(OS_ID)
}

/// `overlayroot=`'s value on a kernel command line, the last one given (as
/// overlayroot's own `get_cmdline` takes it).
pub(crate) fn overlayroot_arg(cmdline: &str) -> Option<&str> {
    cmdline
        .split_whitespace()
        .filter_map(|w| w.strip_prefix("overlayroot="))
        .next_back()
}

/// An overlay mount's lowerdir, its trailing slashes off (overlayroot
/// writes `/media/root-ro`, its fstab `/media/root-ro/`).
fn lowerdir(m: &Mount) -> Option<String> {
    m.super_options
        .split(',')
        .find_map(|o| o.strip_prefix("lowerdir="))
        .map(|l| {
            let t = l.trim_end_matches('/');
            if t.is_empty() { "/".into() } else { t.into() }
        })
}

/// The overlay mounted at `/`, if `/` is one.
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

/// The process ids whose program is nuts-agent.
fn agents(sys: &Sys) -> Vec<String> {
    sys.list("/proc")
        .into_iter()
        .filter(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
        .filter(|p| {
            sys.read(&format!("/proc/{p}/cmdline")).is_some_and(|c| {
                let argv0 = c.split('\0').next().unwrap_or("");
                argv0.rsplit('/').next() == Some(NUTS_AGENT)
            })
        })
        .collect()
}

/// The aliases mountbinds makes, out of SOURCES: /Users and anything under
/// /System, each a bind of one of the tree's filesystems (the device of
/// one of `TREE`'s sources).  One that isn't is a refusal: the tree would
/// miss what it holds, or hold it twice.
fn drop_binds(sources: &mut Vec<BackupSource>, refusals: &mut Vec<String>) {
    let tree_devs: Vec<String> = sources
        .iter()
        .filter(|s| TREE.contains(&s.path.as_str()))
        .filter_map(|s| s.device.clone())
        .collect();
    let bind = |p: &str| p == USERS || p == SYSTEM || p.starts_with(&format!("{SYSTEM}/"));
    for s in sources.iter().filter(|s| bind(&s.path)) {
        if !s.device.as_ref().is_some_and(|d| tree_devs.contains(d)) {
            refusals.push(format!(
                "Nitrux: {} ({}) is mounted where mountbinds binds the system's own directories, but isn't one of the backup's filesystems (/, /home, /var/lib, /boot/efi): bko-holt doesn't know what it is",
                s.path,
                s.device.as_deref().unwrap_or(&s.source)
            ));
        }
    }
    sources.retain(|s| !bind(&s.path));
}

/// Nitrux's part of the dump, when this is Nitrux.  SOURCES are the
/// generic backup sources (`/media/root-ro` among them under overlayroot),
/// FS a device's filesystem.
#[allow(clippy::too_many_lines)]
pub(crate) fn read(
    sys: &Sys,
    os: Option<&OsRelease>,
    mounts: &[Mount],
    sources: &mut Vec<BackupSource>,
    fs: &dyn Fn(&str) -> Fs,
) -> Option<Dump> {
    if !is_nitrux(os) {
        return None;
    }
    let mut refusals: Vec<String> = Vec::new();
    let offline = sys.offline_source();
    let cmdline = if offline {
        None
    } else {
        sys.read("/proc/cmdline")
    };
    let arg = cmdline.as_deref().and_then(overlayroot_arg).map(str::to_string);
    let overlay = root_overlay(mounts);
    let mode = match (offline, overlay) {
        (true, _) => "offline",
        (false, None) => "plain",
        (false, Some(o)) => {
            let lower = lowerdir(o);
            let tmpfs = arg
                .as_deref()
                .is_some_and(|a| a == "tmpfs" || a.starts_with("tmpfs:"));
            if lower.as_deref() != Some(LOWER)
                || !mounts.iter().any(|m| m.target == LOWER)
                || !tmpfs
            {
                refusals.push(format!(
                    "Nitrux: / is an overlay that isn't NX Overlayroot's tmpfs root over {LOWER} (lowerdir {}, overlayroot={} on the kernel line): bko-holt supports Nitrux as its installer sets it up, with overlayroot=tmpfs, or booted with overlayroot=disabled (docs/design/nitrux.md)",
                    lower.as_deref().unwrap_or("(none)"),
                    arg.as_deref().unwrap_or("(none)")
                ));
            }
            "overlayroot"
        }
    };
    if mode == "overlayroot" {
        match sources.iter_mut().find(|s| s.from.as_deref() == Some(LOWER)) {
            Some(s) => {
                s.path = "/".into();
                s.note = Some(ROOT_NOTE.into());
            }
            None => refusals.push(format!(
                "Nitrux: nothing mounted at {LOWER} is among the backup's sources: the real root can't be backed up"
            )),
        }
        // What's under the merged / or the tmpfs upper is never a source.
        sources.retain(|s| {
            s.path == "/"
                || !s
                    .from
                    .as_deref()
                    .is_some_and(|f| f == UPPER || f.starts_with(&format!("{UPPER}/")))
        });
        sources.sort_by(|a, b| a.path.cmp(&b.path));
    }
    drop_binds(sources, &mut refusals);
    let at = |p: &str| sources.iter().find(|s| s.path == p);
    for p in TREE {
        if at(p).and_then(|s| s.device.as_ref()).is_none() {
            refusals.push(format!(
                "Nitrux: nothing is mounted at {p}, where its installer puts a filesystem of its own (/, /home, /var/lib and the ESP at /boot/efi): a backup would miss its files; bko-holt supports Nitrux as its installer lays it out (a BIOS install, with no ESP, isn't supported)"
            ));
        }
    }
    let of = |p: &str| at(p).and_then(|s| s.device.as_deref()).map(fs);
    let root = of("/");
    if let Some(t) = root.as_ref().and_then(|r| r.fstype.as_deref()) {
        if t != "xfs" {
            refusals.push(format!(
                "Nitrux: / is {t}, not the XFS its installer makes (NUTS and its rescue entry need it)"
            ));
        }
    }
    let mut nuts: Vec<String> = Vec::new();
    if !offline {
        for f in [NUTS_LOCK, NUTS_LOCK_VAR] {
            if sys.exists(f) && nuts.is_empty() {
                refusals.push(format!(
                    "Nitrux: {f} is there: NUTS is applying an update to / and /var/lib (or one stopped half-way since this start), and a backup now could pair a new /var/lib with an old /; dump again when it's done, or after a restart"
                ));
                nuts.push("lock".into());
            }
        }
        let jobs = agents(sys);
        if !jobs.is_empty() {
            refusals.push(format!(
                "Nitrux: {NUTS_AGENT} is running (pid {}): NUTS is unpacking an update into the real root; dump again when it's done",
                jobs.join(", ")
            ));
            nuts.push("agent".into());
        }
        if sys.exists(NUTS_PENDING) {
            sys.warn(format!(
                "Nitrux: NUTS applied an update that this system hasn't started yet ({NUTS_PENDING}): the backup has the updated / and /var/lib, but the dump's kernel and versions are the running one's; restart before a backup you mean to keep"
            ));
            nuts.push("pending_reboot".into());
        }
    }
    let uuid = |p: &str| of(p).and_then(|f| f.uuid);
    let esp = of("/boot/efi");
    Some(Dump {
        json: Obj::new()
            .set("mode", mode)
            .set("overlayroot", arg)
            .set("lower", (mode == "overlayroot").then_some(LOWER))
            .set("root_uuid", root.as_ref().and_then(|r| r.uuid.clone()))
            .set("root_label", root.as_ref().and_then(|r| r.label.clone()))
            .set("root_luks_uuid", root.as_ref().and_then(|r| r.luks.clone()))
            .set("home_uuid", uuid("/home"))
            .set("var_lib_uuid", uuid("/var/lib"))
            .set("esp_uuid", esp.and_then(|f| f.uuid))
            .set("grub_efi", sys.is_file(&format!("/boot/efi/{GRUB_EFI}")))
            .set("nuts", nuts)
            .set("refusals", refusals)
            .build(),
    })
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
            overlayroot_arg("BOOT_IMAGE=/boot/vmlinuz root=UUID=x overlayroot=tmpfs:swap=1,recurse=0 quiet"),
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
        assert_eq!(real_path(Some(&os), &m, "/etc/fstab"), "/media/root-ro/etc/fstab");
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
            let m = parse_mountinfo(&format!("22 1 0:27 / / rw - overlay overlayroot {o}\n{lower}"));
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
        drop_binds(&mut s, &mut r);
        assert!(r.is_empty(), "{r:?}");
        assert_eq!(
            s.iter().map(|x| x.path.as_str()).collect::<Vec<_>>(),
            ["/", "/boot/efi", "/home", "/var/lib"]
        );
        let mut s = vec![src("/", "dm-0"), src("/home", "dm-1"), src("/Users", "sdb1"), src("/System/Boot", "dm-0")];
        drop_binds(&mut s, &mut r);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].contains("/Users (sdb1)"), "{r:?}");
        assert_eq!(s.len(), 2);
    }
}
