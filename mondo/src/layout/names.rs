//! Which names of the file lists matter, and how much is below a directory.

use super::homes::{fscrypt, mark};
use std::collections::BTreeMap;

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
}

impl Names {
    /// How many big files there are.
    pub(super) fn all_bigs(&self) -> u64 {
        self.bigs.values().sum()
    }
}

const MIB: u64 = 1 << 20;
/// The loaders on the ESP, all together.
pub(super) const LOADERS_MAX: u64 = 16 * MIB;

/// Names that are wanted for being there.
pub(super) const THERE: [&str; 15] = [
    "ostree",
    "etc/multipath.conf",
    "etc/zfs/zpool.cache",
    "usr/bin/dracut",
    "usr/lib/dracut/dracut-init.sh",
    "usr/sbin/mkinitramfs",
    "usr/share/initramfs-tools/hooks",
    DPKG[0],
    DPKG[1],
    "usr/lib64/ld-linux-x86-64.so.2",
    "usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
    PROXMOX,
    TRUENAS[0],
    TRUENAS[1],
    MX,
];

/// That the package dracut or initramfs-tools is installed, by dpkg.  Its tool
/// is in dracut-core or initramfs-tools-core, which stay when it goes.
pub(super) const DPKG: [&str; 2] = [
    "var/lib/dpkg/info/dracut.md5sums",
    "var/lib/dpkg/info/initramfs-tools.md5sums",
];

/// What tells three systems that have Debian's name in os-release: `refuse`
/// and `grade` ask for these.  Proxmox VE's own version tool, of its package
/// pve-manager.
pub(super) const PROXMOX: &str = "usr/bin/pveversion";
/// `MARKS` in holt/src/truenas.rs.
pub(super) const TRUENAS: [&str; 2] = ["data/freenas-v1.db", "usr/local/bin/truenas-grub.py"];
pub(super) const MX: &str = "etc/mx-version";

/// And for what is in them.
pub(super) const SMALL: [&str; 14] = [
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
];

/// Whether NAME is a key of an encrypted disk that the system opens by itself,
/// or the setting of an old initramfs for one.
pub(super) fn key(name: &str) -> bool {
    let keys = name.strip_prefix("etc/cryptsetup-keys.d/");
    let one = [
        "etc/initramfs-tools/conf.d/cryptroot",
        "crypto_keyfile.bin",
        "boot/crypto_keyfile.bin",
    ];
    keys.is_some_and(|k| !k.is_empty()) || one.contains(&name)
}

/// Of a file that GRUB's scripts run after `/etc/default/grub`, its name in
/// `/etc/default/grub.d`.
fn grub_drop_in(name: &str) -> Option<&str> {
    let file = name.strip_prefix("etc/default/grub.d/")?;
    file.strip_suffix(".cfg")
        .is_some_and(|f| !f.contains('/'))
        .then_some(file)
}

/// Whether the filter keeps NAME.
pub fn wanted(name: &[u8]) -> bool {
    let below = |dir: &[u8]| name.strip_prefix(dir).is_some_and(|r| !r.is_empty());
    let child = |dir: &[u8]| {
        let rest = name.strip_prefix(dir);
        rest.is_some_and(|r| !r.is_empty() && !r.contains(&b'/'))
    };
    below(b"boot/")
        || below(b"efi/")
        || child(b"usr/lib/modules/")
        || child(b"lib/modules/")
        || child(b"etc/lvm/backup/")
        || std::str::from_utf8(name).is_ok_and(|n| grub_drop_in(n).is_some())
        || std::str::from_utf8(name)
            .is_ok_and(|n| key(n) || mark(n).is_some() || fscrypt(n).is_some())
        || THERE.iter().chain(&SMALL).any(|n| n.as_bytes() == name)
}

/// The most bytes of NAME that are read, if what is in it matters.
pub(super) fn small(name: &str) -> Option<u64> {
    let child = |dir: &str| name.strip_prefix(dir).filter(|r| !r.contains('/'));
    if matches!(name, "boot/grub/grub.cfg" | "boot/grub2/grub.cfg") {
        return Some(4 * MIB);
    }
    let entry = child("boot/loader/entries/").is_some_and(|n| n.strip_suffix(".conf").is_some());
    let volumes = child("etc/lvm/backup/").is_some();
    let on_esp = esp(name)
        .and_then(|(_, path)| vendor(path))
        .is_some_and(|(_, file)| {
            ["bootx64.csv", "grub.cfg"]
                .iter()
                .any(|n| file.eq_ignore_ascii_case(n))
        });
    let grub = grub_drop_in(name).is_some();
    (entry || volumes || on_esp || grub || SMALL.contains(&name)).then_some(MIB)
}

/// The ESP's mount point that NAME is below the `EFI/` of, and its path from
/// there: `boot/efi` and `EFI/ubuntu/shimx64.efi`.
pub(super) fn esp(name: &str) -> Option<(&'static str, &str)> {
    ["boot/efi", "efi", "boot"].into_iter().find_map(|mount| {
        let path = name.strip_prefix(mount)?.strip_prefix('/')?;
        let (top, rest) = path.split_once('/')?;
        // `/boot/efi` is a mount point, and not the `EFI/` of an ESP at `/boot`.
        let taken = mount == "boot" && top == "efi";
        (top.eq_ignore_ascii_case("efi") && !taken && !rest.is_empty()).then_some((mount, path))
    })
}

/// Of `EFI/ubuntu/grub.cfg`: `ubuntu` and `grub.cfg`.
pub(super) fn vendor(path: &str) -> Option<(&str, &str)> {
    let (dir, file) = path.split_once('/')?.1.split_once('/')?;
    (!file.contains('/')).then_some((dir, file))
}

/// Whether PATH on an ESP is one of the loaders that are compared.
pub(super) fn is_loader(path: &str) -> bool {
    let file = path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let program = file.strip_suffix(".efi").is_some();
    program && (file.starts_with("shim") || file.starts_with("grub"))
        || matches!(&file[..], "bootx64.efi" | "bootmgfw.efi")
}

/// Counts names for the deepest of some directories: all, and the big files.
pub(super) struct Counter(BTreeMap<Vec<u8>, (u64, u64)>);

impl Counter {
    /// DIRS without slashes at either end; `/`, `/usr`, `/etc` and `/var`
    /// always count.
    pub(super) fn new(dirs: impl IntoIterator<Item = String>) -> Self {
        let own = ["", "usr", "etc", "var"].map(String::from);
        let all = dirs.into_iter().chain(own);
        Self(all.map(|d| (d.into_bytes(), (0, 0))).collect())
    }

    pub(super) fn add(&mut self, name: &[u8], big: bool) {
        let mut dir = name;
        while let Some(i) = dir.iter().rposition(|&b| b == b'/') {
            dir = &dir[..i];
            if self.count(dir, name, big) {
                return;
            }
        }
        if !name.is_empty() {
            self.count(b"", name, big);
        }
    }

    fn count(&mut self, dir: &[u8], name: &[u8], big: bool) -> bool {
        let Some(n) = self.0.get_mut(dir) else {
            return false;
        };
        // mkfs makes it, not a user.
        let rest = &name[dir.len()..];
        let made = rest.strip_prefix(b"/").unwrap_or(rest) == b"lost+found";
        n.0 += u64::from(!made);
        n.1 += u64::from(!made && big);
        true
    }

    /// `Names::below` and `Names::bigs`.
    pub(super) fn done(self) -> (BTreeMap<String, u64>, BTreeMap<String, u64>) {
        let text = |d: &[u8]| String::from_utf8_lossy(d).into_owned();
        let big = self.0.iter().filter(|(_, n)| n.1 > 0);
        let big = big.map(|(d, n)| (text(d), n.1)).collect();
        (self.0.iter().map(|(d, n)| (text(d), n.0)).collect(), big)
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
            c.add(name.as_bytes(), name.starts_with("home") || name == "srv");
        }
        let (n, big) = c.done();
        let of = |d: &str| n[d];
        assert_eq!((of("boot/efi"), of("boot"), of("srv")), (2, 2, 0));
        // bin, boot, #12, srv, b.
        assert_eq!((of(""), of("usr"), of("etc"), of("var")), (5, 1, 0, 0));
        assert_eq!(big, [(String::new(), 2)].into());
    }
}
