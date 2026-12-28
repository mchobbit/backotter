use super::spans::is_hex;

pub(super) const HOST_KEYS: [&str; 4] = ["hostname", "creation_host", "homehost", "nodename"];
pub(super) const SERIAL_KEYS: [&str; 4] = ["serial", "wwid", "serial_number", "wwn"];
pub(super) const LABEL_KEYS: [&str; 5] = [
    "label",
    "partlabel",
    "boot_sector_label",
    "volume_label",
    "fs_label",
];
pub(super) const GUID_KEYS: [&str; 6] = [
    "guid",
    "pool_guid",
    "top_guid",
    "vdev_guid",
    "load_guid",
    "vdev_root_guid",
];
pub(super) const HEX_KEYS: [&str; 5] = ["disk_signature", "duid", "hostid", "ufsid", "volume_id"];
/// Keys whose UUID values are well known, not identifiers.
pub(super) const TYPE_KEYS: [&str; 5] = [
    "type",
    "type_guid",
    "parttype",
    "partition_type",
    "vendor_guid",
];
/// EFI vendors and the like: the same on every machine.
pub(super) const WELL_KNOWN: [&str; 15] = [
    crate::efi::GLOBAL,
    crate::efi::LOADER,
    crate::efi::SHIM,
    "77fa9abd-0359-4d32-bd60-28f4e78f784b", // Microsoft
    "d719b2cb-3d3a-4596-a3bc-dad00e67656f", // EFI image security database
    "00000000-0000-0000-0000-000000000000",
    "ffffffff-ffff-ffff-ffff-ffffffffffff",
    // ZimaOS: the installer's fixed PARTUUIDs, the same on every install
    // (crate::zimaos; load holds a plan to them).
    crate::zimaos::GUIDS[0],
    crate::zimaos::GUIDS[1],
    crate::zimaos::GUIDS[2],
    crate::zimaos::GUIDS[3],
    crate::zimaos::GUIDS[4],
    crate::zimaos::GUIDS[5],
    crate::zimaos::GUIDS[6],
    crate::zimaos::GUIDS[7],
];
/// Hostnames installers give and live systems use: they identify no one.
pub(super) const GENERIC_HOSTS: [&str; 45] = [
    "",
    "(none)",
    "localhost",
    "localhost.localdomain",
    "localdomain",
    "<system>",
    "any",
    "debian",
    "ubuntu",
    "ubuntu-server",
    "fedora",
    "archlinux",
    "archiso",
    "alpine",
    "nixos",
    "freebsd",
    "midnightbsd",
    "openbsd",
    "netbsd",
    "dragonfly",
    "omnios",
    "openindiana",
    "haiku",
    "void",
    "voidlinux",
    "mint",
    "zorin",
    "pop-os",
    "rocky",
    "backotter",
    "rescue",
    // PikaOS's installer copies the live system's hostname into every install.
    "pikaos",
    // Kali's installer's default hostname.
    "kali",
    // Proxmox VE's installer's default hostname.
    "pve",
    // Guix System: its installer's and `guix system image`'s hostnames.
    "gnu",
    "guix",
    // Vanilla OS's installer names every install so (the first-setup
    // renames it), and LVM records it as each VG's creation_host.
    "vanilla",
    // TrueNAS's installer's default hostname.
    "truenas",
    // The ZFSBootMenu Void guests' hostnames (testvm/make-void-zfs.sh).
    "void-zbm",
    "void-zbm-enc",
    // Solus: its live system's hostname, and the solus49 guest's
    // (testvm/make-solus.sh names it after the guest).
    "solus",
    "solus49",
    // Qubes OS: dom0's hostname on every install.
    "dom0",
    // SteamOS: the hostname of every Deck image (docs/design/steamos.md).
    "steamdeck",
    // Tiny Hat: the hostname of every image (docs/design/tinyhat.md).
    "tinyhat",
];
/// Labels (lower case, trailing digits and '*' dropped) that installers
/// and partitioners write: kept, because they help and identify no one.
pub(super) const GENERIC_LABELS: [&str; 114] = [
    "",
    "efi",
    "esp",
    "efi system partition",
    "efi system",
    "efi-system",
    "efiboot",
    "bios",
    "biosboot",
    "bios boot partition",
    // Hybrid ISO images (xorriso: EFISYS, Gap1, Appended2...) and BackOtter's
    // and Haiku's own images.
    "efisys",
    "iso",
    "iso9660",
    "gap",
    "appended",
    "haiku esp",
    "backotter root",
    "backotter config",
    "bios boot",
    "boot",
    "root",
    "rootfs",
    "swap",
    "home",
    "var",
    "tmp",
    "usr",
    "srv",
    "data",
    "system",
    "grub",
    "grub2",
    "loader",
    "zfs",
    "zroot",
    "rpool",
    "bpool",
    "gptboot",
    "gptzfs",
    "gptswap",
    "freebsd",
    "freebsd-boot",
    "freebsd-zfs",
    "freebsd-swap",
    "freebsd-ufs",
    "midnightbsd",
    "mnbsd-boot",
    "mnbsd-zfs",
    "mnbsd-swap",
    "mnbsd-ufs",
    "haiku",
    "redox",
    "genode",
    "noname",
    "no name",
    "linux",
    "linux filesystem",
    "linux swap",
    "primary",
    "logical",
    "microsoft reserved partition",
    "basic data partition",
    "keystore-rpool",
    "nixboot",
    "nixos",
    "backotter",
    "zram",
    // PikaOS's installers: GPT names, and pikainstall's file system labels
    // (the 2.0.5 GTK installer's auto_xfs labels /boot's ext4 "PikaOS").
    "linux-efi",
    "linux-boot",
    "linux-root",
    "linux-home",
    "pikaboot",
    "pikaroot",
    "pikahome",
    "pikaos",
    // Vanilla OS's installer (ABRoot): the GPT names it gives and copies
    // to the file system labels, the VG names, and the roots' and init
    // LV's labels, the same on every install (crate::abroot).
    "vos-a",
    "vos-b",
    "vos-var",
    "vos-boot",
    "vos-init",
    "vos-efi",
    "vos-root",
    // elementary OS's installer (distinst): the LUKS mapping its encrypted
    // install opens the PV as (its VG is "data", above).
    "cryptdata",
    // Solus's live ISO (its volume label names no architecture, so
    // release_label doesn't take it).
    "soluslivexfce",
    // Ubuntu Core's pc gadget: GPT names and file system labels, and the
    // LUKS2 labels of its encrypted ones (crate::snapcore).
    "ubuntu-seed",
    "ubuntu-boot",
    "ubuntu-save",
    "ubuntu-data",
    "ubuntu-save-enc",
    "ubuntu-data-enc",
    // Qubes OS's installer: its VG and its two thin pools, the same on
    // every install (docs/design/qubes.md).
    "qubes_dom0",
    "root-pool",
    "vm-pool",
    // SteamOS: the GPT names of its two slots (crate::steamos; esp, home
    // and the filesystem labels efi, rootfs and var are above).
    "efi-a",
    "efi-b",
    "rootfs-a",
    "rootfs-b",
    "var-a",
    "var-b",
    // KDE Linux's installer and live image: the root partition's GPT name
    // (its ESP's is "ESP"), the live ISO's root and sysext partitions
    // (docs/design/kde-linux.md).
    "kdelinux",
    "kdelinuxlive",
    "kdelinuxliveext",
    // Tiny Hat: the labels of its boot partition and data partition, and
    // of machine mode's save file, the same on every disk
    // (docs/design/tinyhat.md).
    "tinyhat",
    "thdata",
    "thconfig",
    // Puppy Linux: FrugalPup's NVRAM entry ("Puppy Linux - Grub2", trailing
    // digits dropped) and the label of those it replaces, the same on
    // every install, which load makes again (crate::puppy).
    "puppy linux - grub",
    "puppy linux",
    // ZimaOS: the installer's GPT names (trailing digits dropped) and FAT
    // label, and its NVRAM entry's, the same on every install, which load
    // holds a plan to and makes again (crate::zimaos).
    "casaos-boot",
    "casaos-kernel",
    "casaos-system",
    "casaos-bootstate",
    "casaos-overlay",
    "casaos-data",
    "zimaos",
];
/// The qubes Qubes OS 4.3 makes itself (its initial setup's system and
/// default qubes, its templates, Whonix's): kept in qube names
/// (storage.qubes) and the LV names made from them; a qube the user named
/// is redacted like a hostname.
const GENERIC_QUBES: [&str; 14] = [
    "dom0",
    "sys-net",
    "sys-firewall",
    "sys-usb",
    "sys-whonix",
    "default-dvm",
    "default-mgmt-dvm",
    "personal",
    "work",
    "untrusted",
    "vault",
    "anon-whonix",
    "fedora-44-xfce",
    "debian-13-xfce",
];

/// A stock qube's name (`GENERIC_QUBES`, a template's fedora-N-* or
/// debian-N-*, or Whonix's whonix-*).
pub(super) fn generic_qube(q: &str) -> bool {
    let l = q.to_ascii_lowercase();
    let template = |p: &str| {
        l.strip_prefix(p)
            .and_then(|r| r.split_once('-'))
            .is_some_and(|(n, rest)| {
                !n.is_empty()
                    && n.bytes().all(|c| c.is_ascii_digit())
                    && ["xfce", "minimal", "gnome", "kde"]
                        .iter()
                        .any(|f| rest == *f || rest.starts_with(&format!("{f}-")))
            })
    };
    GENERIC_QUBES.contains(&l.as_str())
        || l.starts_with("whonix-")
        || template("fedora-")
        || template("debian-")
        || l.ends_with("-dm") && GENERIC_QUBES.contains(&l.trim_end_matches("-dm"))
}
/// Ubuntu names the datasets for /home and /root `USERDATA/home_ID` and
/// `USERDATA/root_ID`.
pub(super) const GENERIC_USERS: [&str; 3] = ["root", "home", "lost+found"];

/// Login names that say what an account is for, not whose it is
/// (`generic_login`).  Most are words of the logs and of paths too.
const GENERIC_LOGINS: [&str; 64] = [
    "root",
    "admin",
    "administrator",
    "alert",
    "alerts",
    "anonymous",
    "archive",
    "backup",
    "bko",
    "data",
    "disk",
    "docker",
    "download",
    "downloads",
    "files",
    "ftp",
    "git",
    "guest",
    "host",
    "local",
    "login",
    "mail",
    "mdadm",
    "media",
    "mirror",
    "monitor",
    "monitoring",
    "mount",
    "music",
    "nas",
    "nfs",
    "nobody",
    "operator",
    "photos",
    "postmaster",
    "public",
    "raid",
    "remote",
    "repo",
    "repository",
    "restic",
    "restore",
    "rsync",
    "rustic",
    "server",
    "service",
    "sftp",
    "share",
    "shared",
    "snapshot",
    "snapshots",
    "ssh",
    "storage",
    "store",
    "sync",
    "system",
    "target",
    "test",
    "toor",
    "user",
    "video",
    "videos",
    "webdav",
    "webmaster",
];

/// Whether U, a login name on a server or a folder under /media, is an
/// account's purpose, a system's name or a layout's word: kept, as it would
/// be replaced wherever the word is.
pub(super) fn generic_login(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    let l = l.as_str();
    GENERIC_LOGINS.contains(&l) || GENERIC_HOSTS.contains(&l) || GENERIC_LABELS.contains(&l)
}

/// A systemd-sysupdate slot's GPT name, which names a version, not anyone:
/// GNOME OS's `gnomeos_usr_<version>` and `gnomeos_usr_v_<version>`
/// (51.1-66, or "empty", its installer's empty pair), and sysupdate's own
/// `_empty` (crate::sysupdate::gnomeos).  LOW is lower case.
pub(super) fn sysupdate_slot_label(low: &str) -> bool {
    low == "_empty"
        || ["gnomeos_usr_v_", "gnomeos_usr_"].iter().any(|p| {
            low.strip_prefix(p).is_some_and(|v| {
                !v.is_empty()
                    && v.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b".,_-+".contains(&c))
            })
        })
}

/// The shortest string `Collector::learn_strip` takes.
pub const STRIP_MIN: usize = 3;

/// A release medium's volume label: a system's name, its version and an
/// architecture ("Ubuntu-Server 26.04.1 LTS amd64", "Fedora-S-dvd-x86_64-44").
pub(super) fn release_label(low: &str) -> bool {
    const SYSTEMS: [&str; 24] = [
        "ubuntu",
        "debian",
        "fedora",
        "rocky",
        "alma",
        // AlmaLinux's DVD and boot ISOs: "AlmaLinux-10-3-x86_64-dvd".
        "almalinux",
        // CentOS Stream's DVD: "CentOS-Stream-10-BaseOS-x86_64".
        "centos",
        "arch",
        "linuxmint",
        "mint",
        "pop",
        "zorin",
        "opensuse",
        "nixos",
        "pikaos",
        "kali",
        "proxmox",
        "guix",
        "truenas",
        "elementary",
        "elementaryos",
        "solus",
        "qubes",
        "mageia",
    ];
    const ARCHES: [&str; 5] = ["amd64", "x86_64", "x86-64", "arm64", "aarch64"];
    let first = low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap_or("");
    SYSTEMS.contains(&first)
        && ARCHES.iter().any(|a| low.contains(a))
        && low.bytes().any(|c| c.is_ascii_digit())
}

pub(super) fn is_mbr_partuuid(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 11
        && b[8] == b'-'
        && b[..8].iter().all(|&c| is_hex(c))
        && b[9..].iter().all(|&c| is_hex(c))
}

pub fn is_blob_key(key: &str) -> bool {
    is_hex_blob_key(key) || is_b64_key(key)
}

pub(super) fn is_hex_blob_key(key: &str) -> bool {
    key.ends_with("_hex") || key == "first_bytes"
}

pub fn is_b64_key(key: &str) -> bool {
    key == "b64" || key.ends_with("_b64")
}
