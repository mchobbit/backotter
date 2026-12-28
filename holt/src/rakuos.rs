//! `RakuOS` 45 (docs/design/rakuos-support.md): a bootc image on ostree, whose
//! installer leaves two things out of /etc/fstab: the root, which only the
//! kernel command line names, and the EFI partition, which nothing mounts.
//! Both are in the tree that a backup reads and load makes from fstab, so
//! dump adds a line for each to its own list, `storage.fstab` (`derive`,
//! marked `derived`), from what is mounted.  The system's fstab stays as it
//! is.  The user mounts the EFI partition for the dump and the backup, as on
//! Solus.
//!
//! Only the layout of the installer's automatic partitioning is restored.
//! `refusals` says what else a layout has, in the same words for dump and
//! load.

use crate::json::{Obj, Value};
use crate::load::layout::{all_devices, device_in};
use crate::load::ostree::crypttab_problems;
use crate::load::unbacked::is_esp;
use crate::mounts::{self, FstabEntry, Mount};
use crate::osrel::OsRelease;
use crate::sys::Sys;

/// os-release's ID, the same for every edition.
pub(crate) const OS_ID: &str = "rakuos";
/// Where the installer makes a directory for the EFI partition.
const ESP_AT: &str = "/boot/efi";
const ENTRIES: &str = "/boot/loader/entries";
/// What the installer's automatic partitioning mounts.
const TREE: [&str; 3] = ["/", "/boot", ESP_AT];

/// Whether this is `RakuOS`, running from ostree.  Not one that `bko-holt
/// source open` opened, where /sysroot isn't its physical root.
fn running(sys: &Sys, os: Option<&OsRelease>, mounts: &[Mount]) -> bool {
    os.and_then(|o| o.get("ID")) == Some(OS_ID)
        && !sys.offline_source()
        && crate::ostree::detect(sys, mounts)
}

/// The lines that FSTAB, the system's, lacks for the physical root and for
/// the EFI partition mounted at /boot/efi, each with where it comes from.
/// None on another system.  UUID gives a mounted file system's.
pub(crate) fn derive(
    sys: &Sys,
    os: Option<&OsRelease>,
    mounts: &[Mount],
    fstab: &[FstabEntry],
    uuid: &dyn Fn(&Mount) -> Option<String>,
) -> Vec<(FstabEntry, String)> {
    if !running(sys, os, mounts) {
        return Vec::new();
    }
    let line = |file: &str, m: &Mount, options: String| {
        let has = |e: &FstabEntry| e.vfstype != "swap" && e.file == file;
        if fstab.iter().any(has) {
            return None;
        }
        let entry = FstabEntry {
            spec: format!("UUID={}", uuid(m)?),
            file: file.to_string(),
            vfstype: m.fstype.clone(),
            options,
            freq: 0,
            passno: 0,
        };
        Some((entry, format!("mounted at {}", m.target)))
    };
    // No `compress`: load sees that the source had it by its absence here
    // (load/commands.rs, `btrfs_forces_zstd`).
    let root = mounts::seen_at(mounts, crate::ostree::SYSROOT).and_then(|m| {
        let subvol = m.btrfs_subvol().map(|sv| format!("subvol={sv}"));
        line("/", m, subvol.unwrap_or_else(|| "defaults".into()))
    });
    let esp = mounts::seen_at(mounts, ESP_AT)
        .filter(|m| m.fstype == "vfat")
        .and_then(|m| line(ESP_AT, m, "umask=0077".into()));
    root.into_iter().chain(esp).collect()
}

/// `boot.rakuos`: the file system that the EFI partition's GRUB looks for
/// (`boot_uuid`), the repository's newer fs-verity setting (`fsverity`), and
/// the boot entries that couldn't be read (`unread_entries`), none of which
/// `boot.ostree` has.  PHYS: the physical root.
pub(crate) fn read(
    sys: &Sys,
    os: Option<&OsRelease>,
    mounts: &[Mount],
    phys: &str,
) -> Option<Value> {
    if !running(sys, os, mounts) {
        return None;
    }
    let boot_uuid = sys
        .read(&format!("{ESP_AT}/EFI/fedora/bootuuid.cfg"))
        .and_then(|t| boot_uuid(&t));
    let config = format!("{}/ostree/repo/config", phys.trim_end_matches('/'));
    let fsverity = sys.read(&config).and_then(|t| {
        let ini = crate::ostree::parse_ini(&t);
        crate::ostree::ini_get(&ini, "ex-integrity", "fsverity").map(str::to_string)
    });
    let mut unread = sys.list(ENTRIES);
    unread.retain(|f| f.ends_with(".conf") && sys.read(&format!("{ENTRIES}/{f}")).is_none());
    let mut o = Obj::new()
        .set("boot_uuid", boot_uuid)
        .set("fsverity", fsverity);
    o.put_some("unread_entries", (!unread.is_empty()).then_some(unread));
    Some(o.build())
}

/// The value of `set BOOT_UUID="UUID"` in bootupd's bootuuid.cfg.
fn boot_uuid(text: &str) -> Option<String> {
    text.lines().rev().find_map(|l| {
        let v = l.trim().strip_prefix("set ")?.trim_start();
        let v = v.strip_prefix("BOOT_UUID=")?.trim();
        Some(crate::osrel::unquote(v)).filter(|u| !u.is_empty())
    })
}

pub(crate) fn add_to_boot(mut boot: Value, rakuos: Option<Value>) -> Value {
    if let Some(r) = rakuos {
        boot.put("rakuos", r);
    }
    boot
}

/// Why a layout isn't restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) text: String,
    /// Dump writes no layout: the user can put it right at once.
    pub(crate) stops_dump: bool,
}

/// Why dump writes no layout, if `refusals` has such a reason.
pub(crate) fn refusal(v: &Value) -> Option<String> {
    let mut all = refusals(v).into_iter();
    all.find(|r| r.stops_dump).map(|r| r.text)
}

/// What keeps the layout V, a dump's or the one load restores, from being
/// restored; nothing where it isn't `RakuOS`'s.
pub(crate) fn refusals(v: &Value) -> Vec<Refusal> {
    if v.str_at(&["os", "id"]) != Some(OS_ID) {
        return Vec::new();
    }
    // (What couldn't be read would be taken for something that isn't there: a
    // boot loader, or the EFI partition's type.)
    if v.get("privileged").and_then(Value::as_bool) == Some(false) {
        return vec![Refusal {
            text: "RakuOS: only root can read the EFI partition and the disks, by which bko-holt tells whether this system can be restored: run bko-holt dump as root".into(),
            stops_dump: true,
        }];
    }
    let mut out = Vec::new();
    let mut other: Vec<String> = Vec::new();
    if v.at(&["boot", "ostree"]).is_none_or(Value::is_null) {
        other.push("the dump isn't of a running ostree system".into());
        return vec![other_layout(&other)];
    }
    let uefi = v.str_at(&["firmware", "mode"]) == Some("uefi");
    if !uefi {
        other.push("it started by BIOS".into());
    }
    if v.at(&["storage", "fstab"]).is_none_or(Value::is_null) {
        other.push("fstab couldn't be read".into());
        return vec![other_layout(&other)];
    }
    if lines(v, "/").any(|l| l.get("derived").is_none()) {
        other.push("fstab has a line for / (an older install, made with Anaconda, has one)".into());
        return vec![other_layout(&other)];
    }
    let boot = source(v, "/boot").and_then(|s| s.get_str("device"));
    let disk = boot.and_then(|b| disk_with(v, b));
    let mut esp_wrong = !uefi;
    if let (true, Some(b), Some(d)) = (uefi, boot, disk) {
        match efi_partition(v, b, d) {
            Ok(why) => other.extend(why),
            Err(text) => {
                esp_wrong = true;
                out.push(Refusal {
                    text,
                    stops_dump: true,
                });
            }
        }
    }
    let root = lines(v, "/").next();
    let container = root
        .and_then(|l| l.get_str("resolves_to"))
        .and_then(|r| crypt_under(v, r));
    if let Some(l) = root {
        other.extend(root_problems(v, l, disk));
    }
    if let Some(ty) = boot.and_then(|b| device_in(v, b)?.str_at(&["content", "type"])) {
        if ty != "ext4" {
            other.push(format!("/boot is {ty}, not ext4"));
        }
    }
    if boot.is_some() && disk.is_none() {
        other.push("/boot isn't on a partition of a disk".into());
    }
    for at in TREE {
        // (An EFI partition that is missing or wrong is said already.)
        if at != ESP_AT || !esp_wrong && is_mounted(v, ESP_AT) {
            other.extend(source_problem(v, at));
        }
    }
    other.extend(other_file_systems(v, disk));
    other.extend(lvm_members(v, disk));
    if !other.is_empty() {
        out.push(other_layout(&other));
    }
    out.extend(entry_problems(v, root, container).into_iter().map(later));
    out.extend(luks_problems(v, container, disk).into_iter().map(later));
    out.extend(crypttab_problems(v).into_iter().map(|p| {
        later(format!(
            "{p}. Take its line out of /etc/crypttab, then dump and back up again"
        ))
    }));
    out.extend(fsverity_problems(v).into_iter().map(later));
    out
}

/// A refusal with which dump still writes the layout.
fn later(text: String) -> Refusal {
    Refusal {
        text,
        stops_dump: false,
    }
}

fn other_layout(why: &[String]) -> Refusal {
    later(format!(
        "RakuOS: only the layout of the installer's automatic partitioning is restored so far (an EFI partition, /boot, and a btrfs root in subvolume @), and here {}",
        why.join("; ")
    ))
}

/// fstab's lines for AT, those that dump added among them.
fn lines<'a>(v: &'a Value, at: &'a str) -> impl Iterator<Item = &'a Value> {
    v.arr_at(&["storage", "fstab"])
        .iter()
        .filter(move |l| l.get_str("type") != Some("swap") && l.get_str("file") == Some(at))
}

/// The backup source at AT.
fn source<'a>(v: &'a Value, at: &str) -> Option<&'a Value> {
    let mut all = v.arr_at(&["storage", "backup_sources"]).iter();
    all.find(|s| s.get_str("path") == Some(at))
}

/// What is mounted at AT, the last where one is over another.
fn mounted<'a>(v: &'a Value, at: &str) -> Option<&'a Value> {
    let mut all = v.arr_at(&["storage", "mounts"]).iter().rev();
    all.find(|m| m.get_str("target") == Some(at))
}

fn is_mounted(v: &Value, at: &str) -> bool {
    mounted(v, at).is_some()
}

/// The disk that has the partition PART.
fn disk_with<'a>(v: &'a Value, part: &str) -> Option<&'a Value> {
    let mut disks = v.arr_at(&["storage", "disks"]).iter();
    disks.find(|d| {
        let mut parts = d.arr_at(&["partitions"]).iter();
        parts.any(|p| p.get_str("name") == Some(part))
    })
}

fn name(d: &Value) -> &str {
    d.get_str("name").unwrap_or("?")
}

/// The device NAME as a command takes it.
fn path(v: &Value, name: &str) -> String {
    let known = device_in(v, name).and_then(|d| d.get_str("path"));
    known.map_or_else(|| format!("/dev/{name}"), str::to_string)
}

/// The EFI partitions of DISK.
fn efi_partitions(disk: &Value) -> impl Iterator<Item = &Value> {
    disk.arr_at(&["partitions"]).iter().filter(|p| is_esp(p))
}

/// What is wrong with the EFI partitions, BOOT on DISK being /boot's
/// device.  Err: the one that `RakuOS` starts from isn't at /boot/efi.
fn efi_partition(v: &Value, boot: &str, disk: &Value) -> Result<Vec<String>, String> {
    let here: Vec<&str> = efi_partitions(disk).map(name).collect();
    let dev = if let Some(m) = mounted(v, ESP_AT) {
        let dev = m.get_str("device");
        if let Some(why) = not_the_esp(v, m, dev, boot, disk) {
            let shown = dev.map_or_else(
                || m.get_str("source").unwrap_or("?").to_string(),
                |d| path(v, d),
            );
            return Err(format!(
                "RakuOS: {shown}, mounted at {ESP_AT}, isn't the EFI partition RakuOS starts from: {why}. Unmount it, mount the right one there, and dump again"
            ));
        }
        dev
    } else {
        match here.as_slice() {
            [] => return Ok(vec!["/boot's disk has no EFI partition".into()]),
            [one] => {
                return Err(format!(
                    "RakuOS never mounts its EFI partition, which holds the boot loader, so a backup would lack it. Mount it and dump again: mount -o ro,umask=0077 {} {ESP_AT}. Leave it mounted until the backup is done, then unmount it",
                    path(v, one)
                ));
            }
            _ => None,
        }
    };
    // Another one comes back empty, and nothing would say so: load leaves an
    // EFI partition without a backup to the boot stage, which on ostree puts
    // nothing in it.
    let more: Vec<&str> = here.into_iter().filter(|p| Some(*p) != dev).collect();
    let mut why = Vec::new();
    if !more.is_empty() {
        why.push(format!(
            "/boot's disk has more than one EFI partition, and no backup has {}",
            more.join(" and ")
        ));
    }
    for d in v.arr_at(&["storage", "disks"]) {
        if name(d) != name(disk) {
            why.extend(efi_partitions(d).map(|p| {
                format!(
                    "{} on another disk is an EFI partition too, which no backup has: dump again with --only-disk {}",
                    name(p),
                    name(disk)
                )
            }));
        }
    }
    Ok(why)
}

/// Why M, mounted at /boot/efi from the device DEV, isn't the EFI partition
/// that `RakuOS` starts from, if it isn't.
fn not_the_esp(
    v: &Value,
    m: &Value,
    dev: Option<&str>,
    boot: &str,
    disk: &Value,
) -> Option<String> {
    let fs = m.get_str("fstype").unwrap_or("?");
    if fs != "vfat" {
        return Some(format!("it is {fs}, not vfat"));
    }
    if !dev.and_then(|d| device_in(v, d)).is_some_and(is_esp) {
        return Some("its partition isn't of the EFI type".into());
    }
    if !efi_partitions(disk).any(|p| p.get_str("name") == dev) {
        return Some("it isn't on the disk that holds /boot".into());
    }
    if esp(v).and_then(shims_dir).is_none() {
        return Some("it has no EFI/fedora/shim*.efi".into());
    }
    let named = v.str_at(&["boot", "rakuos", "boot_uuid"]);
    let have = device_in(v, boot).and_then(|d| d.str_at(&["content", "uuid"]));
    match (named, have) {
        (Some(n), Some(h)) if n.eq_ignore_ascii_case(h) => None,
        _ => Some(format!(
            "its EFI/fedora/bootuuid.cfg names the file system {}, and /boot is {}",
            named.unwrap_or("(none)"),
            have.unwrap_or("(unknown)")
        )),
    }
}

/// Whether FILE, one in `RakuOS`'s directory, is a shim.
pub(crate) fn is_shim(file: &str) -> bool {
    let f = file.to_ascii_lowercase();
    f.starts_with("shim") && f.ends_with(".efi") && !f.contains('/')
}

/// The EFI partition mounted at /boot/efi.
fn esp(v: &Value) -> Option<&Value> {
    let mut esps = v.arr_at(&["boot", "esps"]).iter();
    esps.find(|e| e.get_str("mounted_at") == Some(ESP_AT))
}

/// EFI/fedora as the EFI partition ESP spells it, if it has a shim there.
fn shims_dir(esp: &Value) -> Option<&str> {
    let mut files = esp.arr_at(&["contents", "files"]).iter();
    files.find_map(|f| {
        let (dir, file) = f.get_str("path")?.rsplit_once('/')?;
        (dir.eq_ignore_ascii_case("EFI/fedora") && is_shim(file)).then_some(dir)
    })
}

/// Where a backup of the layout V has `RakuOS`'s shim; None for another
/// system's, and where the dump saw none, which `refusals` refuses.
pub(crate) fn shim_dir(v: &Value) -> Option<String> {
    let ours = v.str_at(&["os", "id"]) == Some(OS_ID);
    let dir = esp(v).filter(|_| ours).and_then(shims_dir)?;
    Some(format!("{ESP_AT}/{dir}"))
}

/// What the boot stage runs after `check_script`, whose `$t` it uses: the
/// restored tree must have the shim.  Nothing on another system.  NODE gives
/// the restored one of a source's device.
pub(crate) fn shim_script(v: &Value, node: impl Fn(&str) -> Option<String>) -> String {
    let Some(dir) = shim_dir(v) else {
        return String::new();
    };
    let dev = esp(v).and_then(|e| e.get_str("device")).unwrap_or("?");
    let dev = node(dev).unwrap_or_else(|| dev.to_string());
    format!(
        r#"d={}; dev={}
ls "$t$d" 2>/dev/null | grep -qi '^shim.*[.]efi$' || {{ echo "RakuOS: no boot loader (shim*.efi) in $t$d, so the restored system wouldn't start: the EFI partition wasn't mounted while the backup was made. Copy the EFI directory from another backup to $t{ESP_AT} ($dev), then run the boot stage again (--only boot)" >&2; exit 1; }}
"#,
        crate::load::shell_quote(&dir),
        crate::load::shell_quote(&dev),
    )
}

/// The partition or other device under NAME, if that is a crypt mapping.
fn crypt_under<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    let d = device_in(v, name)?;
    let crypt = d.str_at(&["dm", "target"]) == Some("crypt");
    let under = d.arr_at(&["slaves"]).first().filter(|_| crypt)?;
    device_in(v, under.as_str()?)
}

/// What isn't the installer's about the root, LINE fstab's of it and DISK
/// /boot's.
fn root_problems(v: &Value, line: &Value, disk: Option<&Value>) -> Vec<String> {
    let mut why = Vec::new();
    let ty = line.get_str("type").unwrap_or("?");
    let options = line.get_str("options").unwrap_or("");
    if ty != "btrfs" {
        why.push(format!("the root is {ty}"));
    } else {
        match subvol(options).as_deref() {
            Some("@") => {}
            Some("") | None => why.push("the root is the top level of its btrfs".into()),
            Some(sv) => why.push(format!("the root is in subvolume {sv}")),
        }
    }
    let Some(dev) = line.get_str("resolves_to").and_then(|r| device_in(v, r)) else {
        why.push("the root's device isn't in the dump".into());
        return why;
    };
    let uuid = dev.str_at(&["content", "uuid"]);
    let members = |fs: &Value| fs.arr_at(&["devices"]).len() > 1;
    if dev
        .u64_at(&["content", "num_devices"])
        .is_some_and(|n| n > 1)
        || v.arr_at(&["storage", "btrfs"])
            .iter()
            .any(|fs| uuid.is_some() && fs.get_str("uuid") == uuid && members(fs))
    {
        why.push("the root is a btrfs of several devices".into());
    }
    let under = crypt_under(v, name(dev));
    let lvm = |d: &Value| d.str_at(&["dm", "target"]) == Some("lvm");
    let on = under
        .filter(|u| u.str_at(&["content", "type"]) == Some("crypto_LUKS"))
        .unwrap_or(dev);
    if lvm(dev) || under.is_some_and(lvm) {
        why.push("the root is on LVM".into());
    } else if disk.is_some_and(|d| disk_with(v, name(on)).map(name) != Some(name(d))) {
        why.push("the root isn't on a partition, encrypted by LUKS or not, of /boot's disk".into());
    }
    why
}

/// The subvolume in OPTIONS, a mount's, without its slashes.
fn subvol(options: &str) -> Option<String> {
    let options = mounts::unescape(options);
    mounts::last_value(&options, "subvol=").map(mounts::bare)
}

/// Why the backup doesn't have the file system that fstab has at AT.
fn source_problem(v: &Value, at: &str) -> Option<String> {
    let all: Vec<&Value> = lines(v, at).collect();
    let line = match all.as_slice() {
        [one] => one,
        [] => return Some(format!("fstab has no line for {at}")),
        all => return Some(format!("fstab has {} lines for {at}", all.len())),
    };
    let to = line.get_str("resolves_to").unwrap_or("?");
    let Some(s) = source(v, at) else {
        return Some(format!("{at} isn't in storage.backup_sources"));
    };
    let from = s.get_str("device").unwrap_or("?");
    (from != to).then(|| format!("{from} is mounted at {at}, and fstab's line names {to}"))
}

/// The file systems of the dump's disks that the installer doesn't make:
/// mounted, or in fstab.  DISK: /boot's.
fn other_file_systems(v: &Value, disk: Option<&Value>) -> Vec<String> {
    let mut found: Vec<(&str, &str)> = Vec::new();
    for s in v.arr_at(&["storage", "backup_sources"]) {
        let (at, src) = (s.get_str("path"), s.get_str("source").unwrap_or(""));
        let on = match s.get_str("device") {
            Some(d) => device_in(v, d).map(|_| d),
            // A pool, or a file system that names several devices.
            None => (s.get_str("fstype") == Some("zfs") || src.starts_with("/dev/")).then_some(src),
        };
        found.extend(at.zip(on));
    }
    for l in v.arr_at(&["storage", "fstab"]) {
        let on = l.get_str("resolves_to");
        let on = on.filter(|d| l.get_str("type") != Some("swap") && device_in(v, d).is_some());
        found.extend(l.get_str("file").zip(on));
    }
    found.retain(|(at, _)| !TREE.contains(at));
    found.sort_unstable();
    found.dedup_by_key(|(at, _)| *at);
    let text = |(at, on): (&str, &str)| {
        let todo = if disk.is_some_and(|d| is_on(v, on, name(d), 0)) {
            String::new()
        } else {
            format!(
                ": unmount {at} and take its line out of fstab, or leave its disk out with --only-disk"
            )
        };
        format!("there is another file system, at {at} ({on}){todo}")
    };
    found.into_iter().map(text).collect()
}

/// The disks and partitions that LVM is on.  DISK: /boot's.
fn lvm_members(v: &Value, disk: Option<&Value>) -> Vec<String> {
    let member = |d: &&Value| d.str_at(&["content", "type"]) == Some("LVM2_member");
    let text = |d: &Value| format!("LVM is on {}{}", name(d), leave_out(v, name(d), disk));
    let all: Vec<String> = all_devices(v).filter(member).map(text).collect();
    let groups = v.arr_at(&["storage", "lvm", "volume_groups"]);
    if all.is_empty() && !groups.is_empty() {
        return vec!["there is LVM".into()];
    }
    all
}

/// What to do about the device DEV where it isn't on DISK, /boot's.
fn leave_out(v: &Value, dev: &str, disk: Option<&Value>) -> &'static str {
    if disk.is_some_and(|d| is_on(v, dev, name(d), 0)) {
        ""
    } else {
        ": leave its disk out with --only-disk"
    }
}

/// Whether the device DEV is DISK, a partition of it, or on one.
fn is_on(v: &Value, dev: &str, disk: &str, depth: usize) -> bool {
    if dev == disk || disk_with(v, dev).is_some_and(|d| name(d) == disk) {
        return true;
    }
    let Some(d) = device_in(v, dev) else {
        return false;
    };
    let slaves = d.arr_at(&["slaves"]).iter().filter_map(Value::as_str);
    let members = d.arr_at(&["md", "members"]).iter();
    depth < 8
        && slaves
            .chain(members.filter_map(|m| m.get_str("device")))
            .any(|s| is_on(v, s, disk, depth + 1))
}

/// The boot entries that ostree starts a deployment from, each one's file
/// and the words of its kernel command line.
fn entries(v: &Value) -> Vec<(&Value, &str, Vec<String>)> {
    v.arr_at(&["boot", "ostree", "entries"])
        .iter()
        .map(|e| {
            let words = crate::boot::shell_words(e.get_str("options").unwrap_or("").trim());
            (e, e.get_str("file").unwrap_or("?"), words)
        })
        .filter(|(_, _, words)| words.iter().any(|w| w.starts_with("ostree=")))
        .collect()
}

/// The boot entries that wouldn't start the restored root, ROOT fstab's line
/// of it and CONTAINER what it is in, and the words that ask for another way
/// to open the container than a passphrase.
fn entry_problems(v: &Value, root: Option<&Value>, container: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    let todo =
        "The restored system starts from its boot entries, so bko-holt load refuses this layout";
    let luks = container.and_then(|c| c.str_at(&["content", "uuid"]));
    for file in v.arr_at(&["boot", "rakuos", "unread_entries"]) {
        out.push(format!(
            "RakuOS: the boot entry {} couldn't be read. {todo}; correct or remove that entry, then dump and back up again",
            file.as_str().unwrap_or("?")
        ));
    }
    let entries = entries(v);
    for (_, file, words) in &entries {
        // (Of a root that isn't a btrfs, all is said by then.)
        let root = root.filter(|l| l.get_str("type") == Some("btrfs"));
        if let Some(why) = root.and_then(|l| entry_problem(words, l, luks)) {
            out.push(format!(
                "RakuOS: the boot entry {file} {why}. {todo}; correct or remove that entry, then dump and back up again"
            ));
        }
        let bad: Vec<&str> = words
            .iter()
            .map(String::as_str)
            .filter(|w| !luks_word_restored(w, luks))
            .collect();
        if !bad.is_empty() {
            out.push(format!(
                "RakuOS: the boot entry {file} has {}, which isn't restored: only a passphrase is",
                bad.join(" and ")
            ));
        }
    }
    let booted = v.str_at(&["boot", "ostree", "booted_deployment"]);
    let starts = |(e, ..): &(&Value, &str, Vec<String>)| e.get_str("deployment") == booted;
    if booted.is_none() || !entries.iter().any(starts) {
        out.push(format!(
            "RakuOS: no boot entry in /boot/loader/entries starts the deployment that is running. {todo}; correct them, then dump and back up again"
        ));
    }
    out
}

/// Why the entry with WORDS doesn't start the root that fstab's LINE has, in
/// the container LUKS (its UUID), if it is in one.
fn entry_problem(words: &[String], line: &Value, luks: Option<&str>) -> Option<String> {
    let values =
        |k: &str| -> Vec<&str> { words.iter().filter_map(|w| w.strip_prefix(k)).collect() };
    let mut once = Vec::new();
    for k in ["root=", "rootflags=", "ostree="] {
        match values(k).as_slice() {
            [one] => once.push(*one),
            [] => return Some(format!("has no {k}")),
            all => return Some(format!("has {k} {} times", all.len())),
        }
    }
    // (`UUID=` and the file system's: dump wrote it.)
    let spec = line.get_str("spec").unwrap_or("");
    if !once[0].eq_ignore_ascii_case(spec) {
        return Some(format!("has root={}, and the root is {spec}", once[0]));
    }
    let want = subvol(line.get_str("options").unwrap_or("")).unwrap_or_default();
    match mounts::last_value(once[1], "subvol=").map(mounts::bare) {
        Some(sv) if sv == want => {}
        _ => {
            return Some(format!(
                "has rootflags={}, and the root is in subvolume {want}",
                once[1]
            ));
        }
    }
    let luks = luks.filter(|_| values("rd.luks.name=").is_empty())?;
    Some(format!(
        "has no rd.luks.name={luks}=root, which opens the encrypted disk"
    ))
}

/// Whether the restored system can do what the word W of an entry asks for,
/// if that is about LUKS: open the container LUKS as `root`.
/// `rd.luks.options=discard` is on every install, encrypted or not.
fn luks_word_restored(w: &str, luks: Option<&str>) -> bool {
    if !w.starts_with("rd.luks.") && !w.starts_with("luks.") {
        return true;
    }
    let ours = |k: &str, want: &str| {
        let pair = w.strip_prefix(k).and_then(|x| x.split_once('='));
        pair.zip(luks)
            .is_some_and(|((u, x), uuid)| u.eq_ignore_ascii_case(uuid) && x == want)
    };
    w == "rd.luks.options=discard"
        || ours("rd.luks.name=", "root")
        || ours("rd.luks.options=", "discard")
}

/// Every LUKS container but one of the root's, CONTAINER, that a passphrase
/// alone opens.  DISK: /boot's.
fn luks_problems(v: &Value, container: Option<&Value>, disk: Option<&Value>) -> Vec<String> {
    let is_luks = |d: &&Value| d.str_at(&["content", "type"]) == Some("crypto_LUKS");
    let text = |d: &Value| {
        let dev = path(v, name(d));
        if container.map(name) != Some(name(d)) {
            return Some(format!(
                "RakuOS: the encrypted disk {dev} isn't the root's, and no other is restored{}",
                leave_out(v, name(d), disk)
            ));
        }
        let c = d.get("content")?;
        let types: Vec<&str> = c
            .arr_at(&["tokens"])
            .iter()
            .map(|t| t.get_str("type").unwrap_or("?"))
            .collect();
        let tpm = types.contains(&"systemd-tpm2");
        let why = if c.get_str("version") != Some("2") {
            "isn't LUKS2".to_string()
        } else if c.get("json_error").is_some_and(|e| !e.is_null())
            || c.get("tokens").and_then(Value::as_array).is_none()
        {
            "has a header that couldn't be read whole, so what opens it isn't known".into()
        } else if tpm {
            "has a key in the computer's TPM (systemd-tpm2)".into()
        } else if !types.is_empty() {
            format!("has a token ({})", types.join(", "))
        } else if let [k, ..] = c.arr_at(&["key_files"]) {
            format!(
                "is opened by the key file {} too",
                k.get_str("key_file").unwrap_or("?")
            )
        } else {
            return None;
        };
        // (By itself, the TPM's token could open it, and no passphrase.)
        let todo = if tpm {
            format!(
                ". Check that a passphrase opens it (cryptsetup open --test-passphrase --disable-external-tokens {dev}), remove the TPM's key (systemd-cryptenroll --wipe-slot=tpm2 {dev}), then dump and back up again"
            )
        } else {
            String::new()
        };
        Some(format!(
            "RakuOS: the encrypted disk {dev} {why}. Only a LUKS2 disk opened by a passphrase alone is restored{todo}"
        ))
    };
    all_devices(v).filter(is_luks).filter_map(text).collect()
}

/// The settings that ask ostree for fs-verity, or that couldn't be read.
fn fsverity_problems(v: &Value) -> Vec<String> {
    let mut asks: Vec<(String, String)> = Vec::new();
    let phys = v
        .str_at(&["boot", "ostree", "physical_root"])
        .unwrap_or(crate::ostree::SYSROOT);
    let repo = format!("{}/ostree/repo/config", phys.trim_end_matches('/'));
    let newer = v.str_at(&["boot", "rakuos", "fsverity"]);
    if let Some(x) = newer.filter(|x| !matches!(*x, "no" | "maybe")) {
        asks.push((repo.clone(), format!("[ex-integrity] fsverity={x}")));
    }
    if v.str_at(&["boot", "ostree", "repo", "ex_fsverity", "required"]) == Some("true") {
        asks.push((repo.clone(), "[ex-fsverity] required=true".into()));
    }
    let prepare = v.at(&["boot", "ostree", "prepare_root"]);
    let composefs = prepare.and_then(|p| p.get_str("composefs"));
    if let Some(x) = composefs.filter(|x| matches!(*x, "verity" | "signed")) {
        let files = prepare.map_or(&[][..], |p| p.arr_at(&["files"]));
        let file = files.last().and_then(Value::as_str);
        asks.push((
            file.unwrap_or("prepare-root.conf").to_string(),
            format!("[composefs] enabled={x}"),
        ));
    }
    // (On the kernel command line it wins over the file.)
    for (_, file, words) in entries(v) {
        let word = |x: &&String| {
            let value = x.strip_prefix("ostree.prepare-root.composefs=");
            matches!(value, Some("verity" | "signed"))
        };
        asks.extend(words.iter().filter(word).map(|w| (file.into(), w.clone())));
    }
    let unread = v.arr_at(&["boot", "ostree", "unread"]).iter();
    let mut unread: Vec<&str> = unread.filter_map(Value::as_str).collect();
    let none = v.at(&["boot", "ostree", "repo"]).is_none_or(Value::is_null);
    if none && !unread.contains(&repo.as_str()) {
        unread.push(&repo);
    }
    let unread = unread.into_iter().map(|file| {
        format!(
            "RakuOS: {file} couldn't be read, so whether it asks for fs-verity, which a backup doesn't keep, isn't known: if it does, the restored system wouldn't start"
        )
    });
    asks.into_iter()
        .map(|(file, word)| {
            format!(
                "RakuOS: {file} asks for fs-verity ({word}), which a backup doesn't keep, so the restored system wouldn't start"
            )
        })
        .chain(unread)
        .collect()
}
