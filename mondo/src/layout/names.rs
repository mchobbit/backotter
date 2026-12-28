//! Which names of the file lists matter, and how much is below a directory.

use super::homes::{fscrypt, mark};
use std::collections::{BTreeMap, BTreeSet};

/// Without the first slash, everywhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    /// Those the filter wants, and the last set each is in (`None`: it is a
    /// big file).
    pub kept: BTreeMap<String, Option<u32>>,
    /// How many names are below each directory asked for (`""` is `/`).  A
    /// name counts once, for the deepest; `lost+found` doesn't count.
    pub below: BTreeMap<String, u64>,
    /// The same of the files that Mondo kept as big ones, those over 64 MiB,
    /// without the directories that have none.
    pub bigs: BTreeMap<String, u64>,
    /// How many sets there are, by the directories of `below` that have names of
    /// theirs.  Not the last one, which can be as small as it likes.
    pub sets: BTreeMap<Vec<String>, u64>,
    /// How much room the big files take, by the same directories as `bigs`.  One
    /// with several names counts once.
    pub big_bytes: BTreeMap<String, u64>,
}

impl Names {
    /// How many big files there are.
    pub(super) fn all_bigs(&self) -> u64 {
        self.bigs.values().sum()
    }
}

const MIB: u64 = 1 << 20;

/// The most bytes that are read of the loaders on the ESP, all together.
pub(super) const LOADERS_MAX: u64 = 16 * MIB;

/// What stands at the top of the file tree of every system that was seen here.  A
/// backup of the whole system has each by name, even those that Mondo doesn't look
/// into: so one that isn't there wasn't saved.
pub(super) const TOP: [&str; 13] = [
    "bin", "dev", "home", "lib", "lib64", "opt", "proc", "root", "run", "sbin", "srv", "sys", "tmp",
];

/// Names that are wanted for being there.
pub(super) const THERE: [&str; 22] = [
    "ostree",
    "etc/multipath.conf",
    "etc/zfs/zpool.cache",
    "usr/bin/dracut",
    "usr/lib/dracut/dracut-init.sh",
    "usr/sbin/mkinitramfs",
    "usr/share/initramfs-tools/hooks",
    DPKG[0],
    DPKG[1],
    DPKG_DB,
    RPM_DB[0],
    RPM_DB[1],
    "usr/lib64/ld-linux-x86-64.so.2",
    DEBIAN_LOADER,
    MARKS[0].0,
    MARKS[1].0,
    MARKS[2].0,
    MARKS[3].0,
    MARKS[4].0,
    MARKS[5].0,
    MARKS[6].0,
    MX,
];

/// Where Debian and what is made from it have the loader of programs, and no
/// other system.
pub(super) const DEBIAN_LOADER: &str = "usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2";

/// That the package dracut or initramfs-tools is installed, by dpkg.  Its tool
/// is in dracut-core or initramfs-tools-core, which stay when it goes.
pub(super) const DPKG: [&str; 2] = [
    "var/lib/dpkg/info/dracut.md5sums",
    "var/lib/dpkg/info/initramfs-tools.md5sums",
];

/// Where dpkg has its list of packages, and rpm its database: what a dump looks for
/// (`PackageDb` in holt/src/boot/packages.rs).  A Debian can have rpm's too, as a tool,
/// and a Fedora dpkg's.
pub(super) const DPKG_DB: &str = "var/lib/dpkg/status";
pub(super) const RPM_DB: [&str; 2] = ["var/lib/rpm", "usr/lib/sysimage/rpm"];

/// Files that only the system after each has.  In os-release all of these have
/// Debian's name, and `refuse` asks for the files.
///
/// Proxmox VE's own version tool, of its package pve-manager, was seen in the test
/// guests, and the two of `TrueNAS` are `MARKS` in holt/src/truenas.rs.  The four of
/// Backup Server and Mail Gateway are known from their packages: no such machine
/// was ever seen here.  Of their packages only these two are wanted: Backup
/// Server's client is for any Debian.  And dpkg's md5sums, not its `.list`, which
/// stays when a package is removed.
pub(super) const MARKS: [(&str, &str); 7] = [
    // First, for a Proxmox VE can have a Backup Server beside it.
    ("usr/bin/pveversion", "Proxmox VE"),
    ("data/freenas-v1.db", "TrueNAS"),
    ("usr/local/bin/truenas-grub.py", "TrueNAS"),
    ("usr/sbin/proxmox-backup-manager", BACKUP_SERVER),
    (
        "var/lib/dpkg/info/proxmox-backup-server.md5sums",
        BACKUP_SERVER,
    ),
    ("usr/bin/pmgversion", MAIL_GATEWAY),
    ("var/lib/dpkg/info/pmg-api.md5sums", MAIL_GATEWAY),
];
pub(super) const BACKUP_SERVER: &str = "Proxmox Backup Server";
pub(super) const MAIL_GATEWAY: &str = "Proxmox Mail Gateway";

/// What tells MX Linux, which has Debian's name too: `system` and `grade` ask
/// for it.
pub(super) const MX: &str = "etc/mx-version";

/// Names that are wanted for what is in them.
pub(super) const SMALL: [&str; 16] = [
    "etc/fstab",
    "etc/os-release",
    "usr/lib/os-release",
    "etc/hostname",
    "etc/crypttab",
    "etc/mdadm.conf",
    "etc/mdadm/mdadm.conf",
    "etc/raidtab",
    "etc/default/grub",
    "etc/kernel/cmdline",
    "etc/selinux/config",
    "etc/initramfs-tools/conf.d/resume",
    "etc/lvm/devices/system.devices",
    "etc/mke2fs.conf",
    GRUBENV[0],
    GRUBENV[1],
];

/// Where GRUB keeps what it notes at a start.
pub(super) const GRUBENV: [&str; 2] = ["boot/grub/grubenv", "boot/grub2/grubenv"];

/// The files beside os-release that say what system it is.  One that is a link leads
/// to another of them.
pub(super) const RELEASES: [&str; 7] = [
    "etc/debian_version",
    "etc/lsb-release",
    "etc/redhat-release",
    "etc/rocky-release",
    "etc/almalinux-release",
    "etc/centos-release",
    "usr/lib/fedora-release",
];

/// Whether NAME is a key of an encrypted disk that the system opens by itself,
/// or the setting of an old initramfs for one.
pub(super) fn key(name: &str) -> bool {
    let below = name.strip_prefix("etc/cryptsetup-keys.d/");
    below.is_some_and(|k| !k.is_empty())
        || matches!(
            name,
            "etc/initramfs-tools/conf.d/cryptroot"
                | "crypto_keyfile.bin"
                | "boot/crypto_keyfile.bin"
        )
}

/// Whether NAME is one of the files that GRUB's scripts run after
/// `/etc/default/grub`.
fn grub_drop_in(name: &str) -> bool {
    name.strip_prefix("etc/default/grub.d/")
        .and_then(|file| file.strip_suffix(".cfg"))
        .is_some_and(|file| !file.contains('/'))
}

/// Whether the filter keeps NAME.
pub fn wanted(name: &[u8]) -> bool {
    // autorewritten
    let below = |dir: &str| name.strip_prefix(dir.as_bytes()).filter(|r| !r.is_empty());
    let child = |dir| below(dir).is_some_and(|r| !r.contains(&b'/'));
    below("boot/").is_some()
        || below("efi/").is_some()
        || child("usr/lib/modules/")
        || child("lib/modules/")
        || child("etc/lvm/backup/")
        // The names above can have any bytes, the others have to be UTF-8.
        || std::str::from_utf8(name).is_ok_and(wanted_text)
}

/// `wanted`, for the names that have to be UTF-8.
fn wanted_text(name: &str) -> bool {
    key(name)
        || grub_drop_in(name)
        || mark(name).is_some()
        || fscrypt(name).is_some()
        || THERE.contains(&name)
        || SMALL.contains(&name)
        || TOP.contains(&name)
        || RELEASES.contains(&name)
}

/// The most bytes of NAME that are read, if what is in it matters.
pub(super) fn small(name: &str) -> Option<u64> {
    // autorewritten
    if matches!(name, "boot/grub/grub.cfg" | "boot/grub2/grub.cfg") {
        return Some(4 * MIB);
    }
    let child = |dir| name.strip_prefix(dir).filter(|r| !r.contains('/'));
    let entry = child("boot/loader/entries/").is_some_and(|n| n.strip_suffix(".conf").is_some());
    let volumes = child("etc/lvm/backup/").is_some();
    let on_esp = esp(name)
        .and_then(|(_, path)| vendor(path))
        .is_some_and(|(_, file)| {
            file.eq_ignore_ascii_case("bootx64.csv") || file.eq_ignore_ascii_case("grub.cfg")
        });
    let listed = SMALL.contains(&name) || RELEASES.contains(&name);
    (entry || volumes || on_esp || listed || grub_drop_in(name)).then_some(MIB)
}

/// The ESP's mount point that NAME is below the `EFI/` of, and its path from
/// there: `boot/efi` and `EFI/ubuntu/shimx64.efi`.
pub(super) fn esp(name: &str) -> Option<(&'static str, &str)> {
    ["boot/efi", "efi", "boot"].into_iter().find_map(|mount| {
        let path = name.strip_prefix(mount)?.strip_prefix('/')?;
        let (top, rest) = path.split_once('/')?;
        let in_efi = top.eq_ignore_ascii_case("efi") && !rest.is_empty();
        // `/boot/efi` is a mount point, and not the `EFI/` of an ESP at `/boot`.
        let other_mount = mount == "boot" && top == "efi";
        (in_efi && !other_mount).then_some((mount, path))
    })
}

/// Of `EFI/ubuntu/grub.cfg`: `ubuntu` and `grub.cfg`.
pub(super) fn vendor(path: &str) -> Option<(&str, &str)> {
    let (_efi, rest) = path.split_once('/')?;
    rest.split_once('/').filter(|(_, file)| !file.contains('/'))
}

/// Whether PATH on an ESP is one of the loaders that are compared.
pub(super) fn is_loader(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    file.strip_suffix(".efi").is_some_and(|program| {
        program.starts_with("shim")
            || program.starts_with("grub")
            || matches!(program, "bootx64" | "bootmgfw")
    })
}

/// What is counted for one directory.
#[derive(Default)]
struct Count {
    all: u64,
    big: u64,
    /// The room its big files take.
    bytes: u64,
}

/// Counts names for the deepest of some directories: all, and the big files.
pub(super) struct Counter {
    dirs: BTreeMap<Vec<u8>, Count>,
    /// The set that names are from, and which of the directories had one.
    set: Option<(u32, BTreeSet<Vec<u8>>)>,
    /// `Names::sets`, of those before it.
    sets: BTreeMap<BTreeSet<Vec<u8>>, u64>,
}

fn text(dir: &[u8]) -> String {
    String::from_utf8_lossy(dir).into_owned()
}

impl Counter {
    /// DIRS without slashes at either end; `/`, `/usr`, `/etc` and `/var`
    /// always count.
    pub(super) fn new(dirs: impl IntoIterator<Item = String>) -> Self {
        let own = ["", "usr", "etc", "var"].map(String::from);
        let all = dirs.into_iter().chain(own);
        Self {
            dirs: all.map(|d| (d.into_bytes(), Count::default())).collect(),
            set: None,
            sets: BTreeMap::new(),
        }
    }

    /// The deepest of the directories that NAME is below, and NAME from there.
    fn split<'n>(&self, name: &'n [u8]) -> (&'n [u8], &'n [u8]) {
        let mut dir = name;
        while let Some(slash) = dir.iter().rposition(|&b| b == b'/') {
            dir = &dir[..slash];
            if self.dirs.contains_key(dir) {
                return (dir, &name[slash + 1..]);
            }
        }
        (b"", name)
    }

    /// A name of SET, whose names come one after the other; `None` for a big file.
    pub(super) fn add(&mut self, name: &[u8], set: Option<u32>) {
        // autorewritten
        if name.is_empty() {
            return;
        }
        let (dir, rest) = self.split(name);
        if let Some(set) = set {
            self.in_set(set, dir);
        }
        // mkfs makes it, not a user.
        if rest == b"lost+found" {
            return;
        }
        if let Some(n) = self.dirs.get_mut(dir) {
            n.all += 1;
            n.big += u64::from(set.is_none());
        }
    }

    /// SET has a name of DIR.  A set is over, and counts, when another begins.
    fn in_set(&mut self, set: u32, dir: &[u8]) {
        // autorewritten
        match &mut self.set {
            Some((now, dirs)) if *now == set => {
                // Nearly every name is of a directory that is in it already.
                if !dirs.contains(dir) {
                    dirs.insert(dir.to_vec());
                }
            }
            _ => {
                let begun = (set, BTreeSet::from([dir.to_vec()]));
                if let Some((_, dirs)) = self.set.replace(begun) {
                    *self.sets.entry(dirs).or_default() += 1;
                }
            }
        }
    }

    /// The big file NAME takes BYTES.  Only for the first of its names.
    pub(super) fn room(&mut self, name: &[u8], bytes: u64) {
        let (dir, _) = self.split(name);
        if let Some(n) = self.dirs.get_mut(dir) {
            n.bytes = n.bytes.saturating_add(bytes);
        }
    }

    /// All that is counted, into NAMES.
    pub(super) fn done(self, names: &mut Names) {
        // autorewritten
        let each = |of: fn(&Count) -> u64| self.dirs.iter().map(move |(d, n)| (text(d), of(n)));
        let some = |(_, n): &(String, u64)| *n > 0;
        names.below = each(|n| n.all).collect();
        names.bigs = each(|n| n.big).filter(some).collect();
        names.big_bytes = each(|n| n.bytes).filter(some).collect();
        let sets = self.sets.iter();
        names.sets = sets
            .map(|(dirs, n)| (dirs.iter().map(|d| text(d)).collect(), *n))
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_takes_names_whole() {
        for name in [
            "boot/vmlinuz-6.1.0-58-amd64",
            "boot/efi/EFI/ubuntu/shimx64.efi",
            "efi/EFI",
            "ostree",
            "usr/lib/modules/6.1.0-58-amd64",
            "lib/modules/6.1.0",
            "etc/lvm/backup/rl_rocky10-lvm",
            "etc/fstab",
            "etc/multipath.conf",
            "usr/bin/dracut",
            ".fscrypt",
            "home/.fscrypt",
            "home/.ecryptfs/ann",
            "usr/sbin/proxmox-backup-manager",
            "var/lib/dpkg/info/pmg-api.md5sums",
            "home",
            "lib64",
        ] {
            assert!(wanted(name.as_bytes()), "{name}");
        }
        for name in [
            "",
            "boot",
            "boot/",
            "bootx/a",
            "usr/share/doc/grub-common/examples/grub.cfg",
            "usr/lib/modules",
            "usr/lib/modules/6.1.0/kernel",
            "etc/lvm/backup",
            "etc/lvm/backup/a/b",
            "etc/fstab.d",
            "etc/fstab2",
            "home/etc/fstab",
            "/etc/fstab",
            "ostree/repo",
            // The client is on many an ordinary system.
            "usr/bin/proxmox-backup-client",
            "var/lib/dpkg/info/proxmox-backup-client.md5sums",
            "var/lib/dpkg/info/proxmox-backup-server.list",
        ] {
            assert!(!wanted(name.as_bytes()), "{name}");
        }
        assert!(wanted(b"boot/\xff"));
        // What opens an encrypted disk, but not what the package brings.
        for (name, is) in [
            ("etc/cryptsetup-keys.d/root.key", true),
            ("etc/cryptsetup-keys.d/a/b", true),
            ("crypto_keyfile.bin", true),
            ("boot/crypto_keyfile.bin", true),
            ("etc/initramfs-tools/conf.d/cryptroot", true),
            ("etc/cryptsetup-keys.d/", false),
            ("etc/cryptsetup-keys.d", false),
            ("etc/cryptsetup-initramfs/conf-hook", false),
            ("home/crypto_keyfile.bin", false),
        ] {
            assert_eq!(key(name), is, "{name}");
            assert!(!is || wanted(name.as_bytes()), "{name}");
        }
    }

    #[test]
    fn what_is_read_and_how_much_of_it() {
        assert_eq!(small("boot/grub2/grub.cfg"), Some(4 << 20));
        for name in [
            "etc/fstab",
            "etc/lvm/backup/vg0",
            "boot/loader/entries/a.conf",
            "boot/efi/EFI/ubuntu/grub.cfg",
            "boot/efi/EFI/ubuntu/BOOTX64.CSV",
            "efi/efi/Rocky/bootx64.csv",
        ] {
            assert_eq!(small(name), Some(1 << 20), "{name}");
        }
        for name in [
            "boot/grub/fonts/unicode.pf2",
            "boot/loader/entries.srel",
            "boot/loader/entries/a.conf/b",
            "boot/efi/EFI/ubuntu/x/grub.cfg",
            "boot/efi/EFI/grub.cfg",
            "usr/bin/dracut",
        ] {
            assert_eq!(small(name), None, "{name}");
        }
    }

    #[test]
    fn an_esp_and_what_is_on_it() {
        let ubuntu = "EFI/ubuntu/shimx64.efi";
        assert_eq!(
            esp("boot/efi/EFI/ubuntu/shimx64.efi"),
            Some(("boot/efi", ubuntu))
        );
        assert_eq!(esp("efi/EFI/ubuntu/shimx64.efi"), Some(("efi", ubuntu)));
        assert_eq!(esp("boot/EFI/ubuntu/shimx64.efi"), Some(("boot", ubuntu)));
        assert_eq!(esp("boot/efi/efi/x"), Some(("boot/efi", "efi/x")));
        for name in [
            "boot/efi",
            "boot/efi/EFI",
            "boot/efi/EFI/",
            "boot/efi/x",
            "boot/grub/x",
            "EFI/a/b",
        ] {
            assert_eq!(esp(name), None, "{name}");
        }
        assert_eq!(vendor(ubuntu), Some(("ubuntu", "shimx64.efi")));
        assert_eq!(vendor("EFI/a"), None);
        for name in [
            ubuntu,
            "EFI/BOOT/BOOTX64.EFI",
            "EFI/Microsoft/Boot/bootmgfw.efi",
            "EFI/a/GRUBX64.EFI",
        ] {
            assert!(is_loader(name), "{name}");
        }
        for name in [
            "EFI/BOOT/fbx64.efi",
            "EFI/ubuntu/grub.cfg",
            "EFI/shim.efi/x",
        ] {
            assert!(!is_loader(name), "{name}");
        }
    }

    #[test]
    fn a_name_counts_once_for_the_deepest_directory() {
        let mut c = Counter::new([
            "boot".into(),
            "boot/efi".into(),
            "srv".into(),
            String::new(),
        ]);
        for name in [
            "",
            "bin",
            "boot",
            "boot/vmlinuz",
            "boot/lost+found",
            "boot/efi",
            "boot/efi/EFI",
            "boot/efi/EFI/a",
            "lost+found",
            "lost+found/#12",
            "srv",
            "srv/lost+found",
            "usr/lib/x",
            "home/a/b",
        ] {
            let big = name.starts_with("home") || name == "srv";
            c.add(name.as_bytes(), (!big).then_some(0));
        }
        let mut n = Names::default();
        c.done(&mut n);
        let of = |d: &str| n.below[d];
        assert_eq!((of("boot/efi"), of("boot"), of("srv")), (2, 2, 0));
        // bin, boot, #12, srv, b.
        assert_eq!((of(""), of("usr"), of("etc"), of("var")), (5, 1, 0, 0));
        assert_eq!(n.bigs, [(String::new(), 2)].into());
    }

    #[test]
    fn a_set_counts_for_all_the_directories_that_it_has_names_of() {
        let mut c = Counter::new(["home".into(), "boot".into()]);
        for (set, names) in [
            (0, "bin etc/a etc/b"),
            (1, "etc/c"),
            (2, "etc/d"),
            // The root of the file system is in its parent, as for `below`.
            (3, "home"),
            (4, "home/a home/b/c usr/d"),
            (5, "boot/x"),
        ] {
            for n in names.split(' ') {
                c.add(n.as_bytes(), Some(set));
            }
        }
        // In no set.
        c.add(b"home/film", None);
        c.room(b"home/film", 70 << 20);
        c.room(b"home/b/film", 1);
        c.room(b"swapfile", 5);
        let mut n = Names::default();
        c.done(&mut n);
        let dirs = |d: &str| d.split(' ').map(|d| d.replace('/', "")).collect::<Vec<_>>();
        // The last one isn't there.
        let want = [("/ etc", 1), ("etc", 2), ("/", 1), ("home usr", 1)];
        assert_eq!(n.sets, want.map(|(d, n)| (dirs(d), n)).into());
        let want = [(String::new(), 5), ("home".into(), (70 << 20) + 1)];
        assert_eq!(n.big_bytes, want.into());
        assert_eq!(n.bigs, [("home".to_string(), 1)].into());
        // Of one set nothing is known.
        let mut c = Counter::new([]);
        c.add(b"bin", Some(0));
        c.done(&mut n);
        assert_eq!((n.sets.len(), n.big_bytes.len()), (0, 0));
    }
}
