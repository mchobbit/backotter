//! /etc/os-release, and the check that this is a system bko-holt supports.

use crate::json::{Obj, Value};
use crate::sys::Sys;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct OsRelease(pub Vec<(String, String)>);

impl OsRelease {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// os-release(5): KEY=VALUE lines, values optionally quoted the shell way.
pub fn parse(text: &str) -> OsRelease {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        if k.is_empty() || !k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            continue;
        }
        out.push((k.to_string(), unquote(v.trim())));
    }
    OsRelease(out)
}

/// A shell word: "double quoted" (with \\ \" \$ \` escapes), 'single
/// quoted', or bare.
pub fn unquote(v: &str) -> String {
    let b = v.as_bytes();
    if b.len() >= 2 && b[0] == b'"' && b[b.len() - 1] == b'"' {
        let inner = &v[1..v.len() - 1];
        let mut out = String::new();
        let mut it = inner.chars().peekable();
        while let Some(c) = it.next() {
            if c == '\\' {
                match it.peek() {
                    Some(&n @ ('\\' | '"' | '$' | '`')) => {
                        out.push(n);
                        it.next();
                    }
                    _ => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else if b.len() >= 2 && b[0] == b'\'' && b[b.len() - 1] == b'\'' {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

/// /etc/os-release, else /usr/lib/os-release; else, on `OpenIndiana`, which
/// has neither, one made from /etc/release.
pub fn read(sys: &Sys) -> Option<OsRelease> {
    sys.read("/etc/os-release")
        .or_else(|| sys.read("/usr/lib/os-release"))
        .map(|t| parse(&t))
        .or_else(|| {
            sys.read("/etc/release")
                .and_then(|t| openindiana_release(&t))
        })
}

/// `OpenIndiana` Hipster's /etc/release, whose first line (indented) is
/// "`OpenIndiana` Hipster 2026.10 (powered by illumos)": ID=openindiana,
/// `VERSION_ID` the snapshot.  Another system's /etc/release (Oracle
/// Solaris', `OpenIndiana`'s before Hipster) makes none.
pub fn openindiana_release(text: &str) -> Option<OsRelease> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut w = line.split_whitespace();
    if (w.next(), w.next()) != (Some("OpenIndiana"), Some("Hipster")) {
        return None;
    }
    let ver = w
        .next()
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()));
    let pretty = ver.map_or_else(
        || "OpenIndiana Hipster".to_string(),
        |v| format!("OpenIndiana Hipster {v}"),
    );
    let mut out = vec![
        ("ID".to_string(), "openindiana".to_string()),
        ("NAME".into(), "OpenIndiana Hipster".into()),
    ];
    if let Some(v) = ver {
        out.push(("VERSION_ID".into(), v.to_string()));
    }
    out.push(("PRETTY_NAME".into(), pretty));
    Some(OsRelease(out))
}

/// The systems bko-holt supports, as os-release's ID and the major part of
/// `VERSION_ID` ("*": any, for a rolling release that numbers its snapshots),
/// with how people name them.  Each has a whole-machine test in `HoltTest1All`
/// (testvm/holttest1d/README.md says which guests pass).  The Ubuntu-based ones use Debian's
/// boot tools (update-initramfs, update-grub).  KDE neon (Ubuntu 24.04 with
/// KDE's rolling Plasma) uses Ubuntu's; its test is `neon24` (UEFI, GRUB
/// through shim in EFI/neon) in `HoltTest1U`, docs/design/kde-neon.md.
/// elementary OS 8 (Ubuntu 24.04 underneath, distinst's installer) does too:
/// LVM VG `data` (LUKS `cryptdata` when encrypted), GRUB through shim in
/// EFI/ubuntu with its grub.cfg on the ESP; its tests are `elementary8` and
/// `elementary8-luks` in `HoltTest1U`, docs/design/elementary.md.  TUXEDO
/// OS 24.04 (Ubuntu 24.04 underneath, its own kernel) does too: LVM VG
/// `system` inside LUKS2 (`crypt_dev_<dev>`), an ext3 /boot, GRUB through
/// shim in EFI/tuxedo, shim also the fallback loader in EFI/BOOT
/// (docs/design/tuxedo.md).  Linux Lite 8.2 says it is Ubuntu 26.04
/// (`ID=ubuntu`, `VERSION_ID="26.04"`, only `PRETTY_NAME` names it), so the
/// Ubuntu 26.04 row takes it with no row of its own; its test is the
/// guest `linuxlite82` (testvm/make-linuxlite.sh; `HoltTest1` by hand, in
/// no family yet) and its scenario `scenarios/linuxlite.rs`.  Voyager
/// 26.04.1 and 13.7 say they are Ubuntu 26.04 and Debian 13 (only
/// `PRETTY_NAME` names them), so those two rows take them, with no
/// whole-machine test of their own (docs/design/voyager.md).  Arch
/// and Artix have mkinitcpio and grub-mkconfig, Alpine mkinitfs and
/// grub-mkconfig, Fedora dracut and grub2-mkconfig; `AerynOS`'s initramfs
/// comes prebuilt with its kernel, and systemd-boot boots it.  Chimera
/// Linux (musl, dinit, apk, FreeBSD's userland) has Debian's
/// initramfs-tools (update-initramfs) but no debconf,
/// and grub-mkconfig, or systemd-boot with gen-systemd-boot; its tests are
/// `chimera`, `chimera-uefi` and `chimera-zfs` in `HoltTest1Obscure`, and
/// `BackShot1` on the Thinkpad (root on ZFS, the ESP as /boot).  Bazzite, Aurora
/// and Fedora's atomic desktops under the Fedora row, are ostree systems
/// (`crate::ostree)`: the initramfs comes with the image and bootupd's GRUB
/// config is static, so load regenerates nothing there (load/ostree.rs).
/// Their whole-machine test is `kinoite44`, Bazzite's Kinoite base, in
/// `HoltTest1F`; `BackShot1` runs Bazzite itself on real hardware (44; no 45
/// has been restored yet, docs/design/bazzite45-aurora.md).  Gentoo
/// Linux (`OpenRC` or systemd, Portage) boots the way its owner put it
/// together: installkernel's install.conf names the initramfs generator,
/// and only dracut's (or none) is supported, with GRUB and grub-mkconfig;
/// its tests are `gentoo` (`OpenRC`, the Thinkpad's setup in small) and
/// `gentoo-systemd` (LVM on LUKS) in `HoltTest1G`, and `BackShot1` on the
/// Thinkpad itself (docs/design/gentoo.md).  `PikaOS` 4 (Debian sid with its
/// own kernel) boots by rEFInd, whose files are kept as restored, with
/// booster's initramfs (docs/design/pikaos.md); its tests are `pikaos4` and
/// `pikaos4-luks` in `HoltTest1Obscure`.  `AnduinOS` 2 (Ubuntu 26.04
/// underneath, `ID_LIKE=debian`) has dracut for its initramfs and its own
/// GRUB, signed on the machine with a MOK behind shim, which load keeps as
/// the ESP brings it back (docs/design/anduinos.md); its test is
/// `anduinos2` in `HoltTest1U`.  Kali Linux (Debian testing with its own
/// archive) boots as Debian 13 does on UEFI without shim: initramfs-tools,
/// GRUB in EFI/kali and update-grub (docs/design/kali.md); its test is
/// `kali` in `HoltTest1Obscure`.  Debian 14 forky boots as Debian 13 does
/// (initramfs-tools, GRUB through shim in EFI/debian, update-grub); while it
/// is testing its os-release has no `VERSION_ID`, so `VERSION_CODENAME=forky`
/// says which it is (`debian_forky`, docs/design/debian14.md); sid in forky's
/// cycle has the same os-release and is taken as Debian 14 too.
/// Parrot OS 7 (Debian 13 trixie with its
/// own archive, `ID_LIKE=debian`) boots as Kali does: initramfs-tools, GRUB
/// without shim in EFI/Parrot; its Calamares install keeps /boot inside a
/// LUKS1 root (`GRUB_ENABLE_CRYPTODISK=y`) with btrfs @ and @home, and the
/// crypttab key file `/crypto_keyfile.bin` in the initramfs, which load's
/// generic LUKS steps bring back (docs/design/parrot.md); no `HoltTest`
/// guest yet.  GNU Guix System is a store system, as
/// NixOS is (`crate::store)`: each generation's kernel and initrd are store
/// items that GRUB reads from /, so nothing is rebuilt, and on BIOS the
/// source's own boot.img and core.img are written to the new disk by the
/// rescue's grub-bios-setup (docs/design/guix.md); its tests
/// are `guix15` (UEFI) and `guix15-bios` in `HoltTest1Obscure`.  Vanilla OS 3
/// (Debian sid) runs `ABRoot` v2 (`crate::abroot)`: two roots on LVM thin LVs
/// and an init LV with their kernels, all restored as they were, with no
/// initramfs, grub-install or update-grub (docs/design/vanillaos.md); its
/// test is `vanilla3` in `HoltTest1Obscure`.  `SteamOS` 3 (Arch underneath,
/// `ID_LIKE=arch`) keeps two A/B slots on eight GPT partitions found by
/// partlabel (`crate::steamos`), all restored as they were, every PARTUUID
/// and fsid kept, with no mkinitcpio, grub-install or steamcl-install
/// (docs/design/steamos.md); its test is to be `steamos3` in
/// `HoltTest1Obscure`, not yet run.  Ubuntu Core 24 (all-snap, its
/// `/` the core24 base snap) is the files on the pc gadget's four
/// partitions (`crate::snapcore`), restored as they were with every LUKS2
/// header kept (`crate::luksheader`), and nothing regenerated
/// (docs/design/ubuntu-core.md); its tests are `uc24` and `uc24-fde` in
/// `HoltTest1U`.  Qubes OS 4.3's dom0 (Fedora 41 underneath, no `ID_LIKE`)
/// boots Xen through GRUB 2 without shim, with dracut and grub2-mkconfig's
/// `20_linux_xen`; its qubes' volumes are thin LVs and their snapshots, taken
/// as raw images (`crate::qubes`, docs/design/qubes.md); its test is `qubes43`
/// in `HoltTest1Obscure`.  Tiny Hat 1 (a written image: an MBR disk with
/// TINYHAT, its squashfs root, and THDATA's overlay upper) is the files on
/// its three partitions (`crate::tinyhat`), restored as they were with its
/// MBR code and GRUB's core.img in the gap after it (docs/design/tinyhat.md).
/// Puppy Linux TrixiePup64 Wayland 2606 (a frugal install: a GPT disk with
/// the ESP and an ext4 of sfs files and the save folder) is the files on
/// those two partitions (`crate::puppy`), restored as they were with no
/// chroot, and its NVRAM entry made again (docs/design/puppy.md).
/// `ZimaOS` 1.8 (the installer's eight GPT partitions with fixed PARTUUIDs)
/// is p1-p6 raw (p7 too, offline), p7 and p8 as files, nothing regenerated,
/// and its NVRAM entry made again (`crate::zimaos`, docs/design/zimaos.md).
/// EasyOS 7.5 (its author's MBR drive image: Limine on a small FAT, and an
/// ext4 working partition of sfs files and the session) is the files on
/// those two partitions (`crate::easyos`), restored as they were with
/// Limine's MBR code and stage 2 in the gap, nothing regenerated
/// (docs/design/easyos.md).
/// deepin 25 (its immutable system: ostree checkouts and overlay layers on
/// `/` and `/persistent`) is the four filesystems as they are on disk
/// (`crate::deepin`), restored with nothing regenerated and no chroot, and
/// its NVRAM entry made again (docs/design/deepin.md).
/// Obarun (Arch underneath, `ID_LIKE=arch`, 66 as init) boots as Arch does:
/// mkinitcpio with the encrypt hook, GRUB in EFI/obarun on the ESP at
/// /boot, grub-mkconfig; nothing in load knows 66 (docs/design/obarun.md);
/// its scenario is `scenarios/obarun.rs`.
pub const SUPPORTED: &[(&str, &str, &str)] = &[
    // antiX 26 too: its os-release is Debian 13's verbatim (antiX says so
    // only in /etc/lsb-release), runit with no systemd, BIOS GRUB on an MBR;
    // restored by Debian 13's path (docs/design/antix.md).  MX Linux 25 the
    // same way (docs/design/mx.md).  Both are told apart only for GRUB's
    // directory on an ESP shared with another system.
    // VitruvianOS (V\OS) 0.7.0's trixie build the same way: its os-release is
    // Debian 13's verbatim (only the package vos, /etc/vos and /system tell
    // it apart), its GRUB in EFI/Vitruvian (docs/design/vitruvian.md; its
    // scenario is `scenarios/vitruvian.rs`).
    // Voyager 13.7's too, by its os-release: Debian 13's but for PRETTY_NAME
    // and the live image's two lines; not tested (docs/design/voyager.md).
    ("debian", "13", "Debian 13"),
    ("linuxmint", "22", "Linux Mint 22"),
    // Linux Mint 27 "Adrien" (Ubuntu 26.04 resolute underneath,
    // ID_LIKE="ubuntu debian", VERSION_ID="27"): initramfs-tools, not
    // Ubuntu 26.04's dracut; Ubuntu's GRUB 2.14 through shim, installed by
    // Mint's live-installer (docs/design/mint27.md).  By the major; LMDE
    // (ID=linuxmint too) has numbers and a row of its own.
    ("linuxmint", "27", "Linux Mint 27"),
    // Linux Mint Debian Edition 7 "gigi" (Debian 13 trixie underneath:
    // ID=linuxmint, ID_LIKE=debian, VERSION_ID="7", NAME="LMDE"): told from
    // the Ubuntu-based Mints by its number alone (is_lmde).  Boots as
    // Debian 13 does: initramfs-tools, Debian's GRUB 2.12 through shim in
    // EFI/debian, update-grub (docs/design/lmde.md).  Not LMDE 6 (Debian
    // 12), nor an 8 until one is checked.
    ("linuxmint", "7", "LMDE 7"),
    ("ubuntu", "24", "Ubuntu 24.04"),
    ("ubuntu", "26", "Ubuntu 26.04"),
    ("zorin", "18", "Zorin OS 18"),
    ("neon", "24", "KDE neon"),
    // Ubuntu 24.04 underneath (ID_LIKE="ubuntu debian"): VERSION_ID is "8"
    // (VERSION="8.1"), so every 8.x point release; OS 9 when a guest shows it.
    ("elementary", "8", "elementary OS 8"),
    // TUXEDO OS (ID=tuxedo, ID_LIKE="ubuntu debian", VERSION_ID="24.04"):
    // Ubuntu 24.04 underneath, its own kernel, tux-install.sh's LVM VG
    // `system` inside LUKS2 with an ext3 /boot, initramfs-tools, GRUB
    // through shim in EFI/tuxedo (docs/design/tuxedo.md).  By the major;
    // not 22.04's TUXEDO OS 2/3, nor a 26.04 until one is checked.
    ("tuxedo", "24", "TUXEDO OS 24.04"),
    // Rolling: Arch's os-release has no VERSION_ID.
    ("arch", "", "Arch Linux"),
    // Each release by its own row, as Debian 12/13 and FreeBSD 14/15 are:
    // a Fedora 46 is checked before it's claimed.  45 (the Thinkpad's
    // Workstation, BackShot1) boots as 44 does: shim, grub2-mkconfig with
    // BLS entries, dracut.  Its atomic desktops aren't claimed by this row
    // (check_supported).
    ("fedora", "44", "Fedora 44"),
    ("fedora", "45", "Fedora 45"),
    // Ultramarine 45 (FyraLabs' Fedora 45 remix; ID=ultramarine,
    // ID_LIKE=fedora, so the Fedora rows don't take it) boots as Fedora 45
    // does: Anaconda's layout, shim and grub2-mkconfig with BLS entries,
    // dracut, LUKS2 under btrfs subvolumes root and home, SELinux enforcing
    // (docs/design/ultramarine.md, BackShot1 on the A100).  Its atomic
    // editions aren't claimed by this row (check_supported).
    ("ultramarine", "45", "Ultramarine 45"),
    // Nobara 44 (GloriousEggroll's Fedora 44 remix; ID=nobara,
    // ID_LIKE="rhel centos fedora", so the Fedora rows don't take it),
    // installed by Calamares: ext4 on LVM inside LUKS2 by default, shim
    // with EFI/fedora, grub2-mkconfig with BLS entries, dracut, SELinux off
    // (docs/design/nobara.md, BackShot1 on the A100).  Load picks those
    // tools by the target's files, as for Fedora.
    ("nobara", "44", "Nobara 44"),
    ("alpine", "3", "Alpine Linux 3"),
    // Rolling, like Arch.  Older installs have no VERSION_ID; ISOs from
    // late 2026 write the snapshot's date (VERSION_ID=20261102, with
    // BUILD_ID=rolling), so "*" takes either.
    ("artix", "*", "Artix Linux"),
    // Rolling: VERSION_ID is the snapshot's year and month (2026.11).
    ("aerynos", "*", "AerynOS"),
    // Solus (no ID_LIKE): eopkg, clr-boot-manager with shim and systemd-boot,
    // the ESP at /boot out of fstab (docs/design/solus.md).  A curated
    // rolling release whose VERSION_ID changes only with an ISO (4.9): by
    // the major, so a 5 is checked before it's claimed.
    ("solus", "4", "Solus 4"),
    ("debian", "12", "Debian 12"),
    // Debian 14 forky boots as 13 does: initramfs-tools, GRUB through shim
    // in EFI/debian, update-grub (docs/design/debian14.md).  Released, its
    // os-release says VERSION_ID="14" and this row takes it; while it is
    // testing it has none, and check_supported takes it by
    // VERSION_CODENAME=forky (debian_forky), sid in forky's cycle with it.
    ("debian", "14", "Debian 14"),
    ("devuan", "6", "Devuan 6"),
    // Peppermint OS's Devuan edition (Devuan 6 excalibur underneath, runit
    // or sysvinit, initramfs-tools; Calamares's encrypted install: a LUKS1
    // root holding /boot, its key file in crypttab and the initramfs,
    // GRUB_ENABLE_CRYPTODISK=y, shim and GRUB at the removable path only,
    // load/peppermint.rs).  Its os-release (ID=peppermint,
    // VERSION_CODENAME=excalibur) has no VERSION_ID and no ID_LIKE, so ""
    // here and the codename by peppermint_codename_ok: not the Debian
    // edition (VERSION_CODENAME=trixie, systemd), untested
    // (docs/design/peppermint.md).
    ("peppermint", "", "Peppermint OS (Devuan excalibur)"),
    ("pop", "24", "Pop!_OS 24.04"),
    // SparkyLinux 8 (Debian 13 trixie underneath, ID=sparky, ID_LIKE=debian,
    // so the Debian rows don't take it): VERSION_ID="8.4", taken by its major,
    // so every 8.x point release; a 9 is checked before it's claimed.
    // Calamares 3.3.14's encrypted install: an ESP and one LUKS1 ext4 root
    // holding /boot, its key file in crypttab and the initramfs,
    // GRUB_ENABLE_CRYPTODISK=y, initramfs-tools, GRUB in EFI/Sparky with
    // securebootfix's copy in EFI/debian (docs/design/sparky.md).
    ("sparky", "8", "SparkyLinux 8"),
    // Debian sid underneath, ABRoot v2 (crate::abroot): VERSION_ID="3.0",
    // taken by its major.  Not 2 (Orchid) until a guest shows it.
    ("vanilla", "3", "Vanilla OS 3"),
    // Lilidog (Debian 13 trixie underneath, ID_LIKE=debian, VERSION_ID="13",
    // by Debian's own installer) boots as Debian 13 does: initramfs-tools,
    // GRUB 2.12, update-grub; but GRUB is in a directory of its own name,
    // EFI/lilidog, and starts without shim, as the image's installs have no
    // grub-efi-amd64-signed (seen on installs of every edition,
    // docs/design/lilidog.md).  Each edition by its ID, spelled as shipped;
    // is_lilidog takes the other case.  waydog is both Waydogs, Noctalia's
    // too.  Not a 14 until one is checked; the Debian 12 edition says
    // ID=debian, and the Debian rows take it.
    // DECISION(lilidog-editions): every edition of Lilidog is supported, each by its own ID.
    // Alternative: Lilidog's own ID only. User, 2026-12-28.
    ("Lilidog", "13", "Lilidog 13"),
    ("Beardog", "13", "Beardog 13"),
    ("waydog", "13", "Waydog 13"),
    // Rolling, Arch-based.
    ("cachyos", "", "CachyOS"),
    ("void", "", "Void Linux"),
    // Nitrux 7 (ID=nitrux, ID_LIKE=linux, VERSION_ID="7.0.0"): Debian
    // testing underneath with no dpkg database (its installer's undebianize
    // removes it), OpenRC, an XFS root and f2fs /home and /var/lib each in
    // LUKS2, the root read-only under NX Overlayroot's tmpfs overlay
    // (crate::nitrux).  The backup is the real filesystems at their own
    // places, restored with nothing regenerated and no chroot
    // (load/nitrux.rs, docs/design/nitrux.md).  By the major (decision 1);
    // a Nitrux whose overlay isn't that layout is refused by dump.
    ("nitrux", "7", "Nitrux 7"),
    ("nixos", "26", "NixOS 26.05"),
    // A store system as NixOS is (crate::store), rolling between releases
    // (guix pull): os-release has no VERSION_ID (docs/design/guix.md,
    // decision 5), so one that starts writing it is checked before it's claimed.
    ("guix", "", "Guix System"),
    // Rolling: VERSION_ID is the snapshot's date.
    ("opensuse-tumbleweed", "*", "openSUSE Tumbleweed"),
    // Tumbleweed's packages on a read-only root that changes only through
    // transactional-update (crate::transactional): MicroOS (GRUB with
    // grub2-snapper-plugin) and Aeon (its GNOME desktop: systemd-boot with
    // sdbootutil's per-snapshot entries, LUKS2 unlocked by TPM2).  Both
    // rolling, VERSION_ID the snapshot's date, as Tumbleweed's is
    // (docs/design/aeon.md).  Aeon says ID=aeon (opensuse-microos and
    // opensuse-aeon only in its ID_LIKE), so each by its own row.
    ("opensuse-microos", "*", "openSUSE MicroOS"),
    ("aeon", "*", "Aeon"),
    // Leap 16 (Agama's installer): Tumbleweed's tools (zypper, dracut,
    // grub2, snapper on Btrfs, SELinux), released by point (16.0, 16.1), so
    // by the major; not 15.x, whose installer and tools differ
    // (docs/design/leap16.md, decision 2).
    ("opensuse-leap", "16", "openSUSE Leap 16"),
    ("rocky", "10", "Rocky Linux 10"),
    // AlmaLinux 10 (ID=almalinux, ID_LIKE="rhel centos fedora"): Rocky 10's
    // EL10 base, Anaconda's install (XFS on LVM inside LUKS2, the VG
    // almalinux_HOST), shim with EFI/almalinux, grub2-mkconfig with BLS
    // entries, dracut, SELinux enforcing (docs/design/alma.md, BackShot1).
    // VERSION_ID="10.3", by the major; never by ID_LIKE.  Load picks those
    // tools by the target's files, as for Rocky.
    ("almalinux", "10", "AlmaLinux 10"),
    // CentOS Stream 10 (ID="centos", ID_LIKE="rhel fedora", VERSION_ID="10"):
    // the EL10 base again, Anaconda's "Standard Partition" install (XFS on
    // three LUKS2 partitions, /, /home and swap, no LVM), shim with
    // EFI/centos, grub2-mkconfig with BLS entries, dracut, SELinux enforcing
    // (docs/design/centos.md).  Never by ID_LIKE, and not CentOS Linux 8 or
    // Stream 9 (their older tools).  Load picks those tools by the target's
    // files, as for Rocky and AlmaLinux.
    ("centos", "10", "CentOS Stream 10"),
    // Mageia 10 (DrakX's installer): urpmi and rpm, dracut writing
    // /boot/initrd-K.img, GRUB 2 in /boot/grub2 without shim
    // (docs/design/mageia.md).  VERSION_ID="10", by the major; not 9 (EOL,
    // its repositories frozen) nor an 11 until a guest shows it.  Never by
    // ID_LIKE ("mandriva fedora"): OpenMandriva and the rest aren't it.
    ("mageia", "10", "Mageia 10"),
    // PCLinuxOS (mylive-install's installer): DNF and rpm on sysvinit, Red
    // Hat's nash mkinitrd writing /boot/initrd-K.img, GRUB 2 in /boot/grub2
    // without shim (docs/design/pclinuxos.md).  Rolling: VERSION_ID is the
    // release package's year ("2026"), which an update moves to 2027, so a
    // row by the year would refuse every updated machine.  Never by ID_LIKE
    // ("mandriva"): OpenMandriva and the rest aren't it.
    ("pclinuxos", "*", "PCLinuxOS"),
    // OpenMandriva Lx ROME (Calamares's installer): dnf5 and rpm, dracut
    // writing /boot/initrd-K.img, GRUB 2 in /boot/grub2 without shim,
    // libarchive's bsdcpio as cpio (docs/design/openmandriva.md).  Rolling:
    // VERSION_ID follows the snapshot (26.09), so by ID, and ROME only: its
    // VERSION_CODENAME=rome is checked in check_supported (OpenMandriva Rock,
    // the fixed release, isn't it).  No ID_LIKE.
    ("openmandriva", "*", "OpenMandriva Lx ROME"),
    // dom0 on Fedora 41 (ID=qubes, no ID_LIKE), booting Xen through GRUB 2
    // without shim, its qubes' volumes thin LVs taken as raw images
    // (crate::qubes).  VERSION_ID="4.3": by the major here, and 4.2 or older
    // refused by its minor in check_supported (docs/design/qubes.md).
    ("qubes", "4", "Qubes OS 4.3"),
    // openmamba (an independent RPM distribution, dnf5, rpmdb in
    // /var/lib/rpm; no ID_LIKE): Calamares's install, a LUKS1 root holding
    // /boot (GRUB cryptodisk, its plain grub-* names, no shim) with
    // btrfs's @ subvolumes and snapper, host-only dracut
    // (docs/design/openmamba.md).  Rolling: VERSION_ID is the snapshot's
    // month (2026.11), so "*"; OPENMAMBA_MILESTONE=rolling required in
    // check_supported.  Load remakes its initramfs with dracut -H
    // (OPENMAMBA_DRACUT_EACH_KERNEL), as its kernel package does.
    ("openmamba", "*", "openmamba"),
    // Arch-based, rolling.
    ("omarchy", "*", "Omarchy"),
    // KaOS (its own repositories, not Arch's; dinit, dracut without its
    // systemd module, Limine on the ESP at /boot): rolling, and its
    // os-release has no VERSION_ID, so "*" (docs/design/kaos.md).  Its
    // initramfs is remade as linux's pacman hook makes it (load's
    // KAOS_DRACUT).
    ("kaos", "*", "KaOS"),
    // Arch-based, rolling; none has a VERSION_ID.  EndeavourOS boots by
    // systemd-boot with dracut, Manjaro by GRUB with mkinitcpio.  BigLinux
    // is Manjaro underneath (biglinux-name rewrites its os-release): GRUB,
    // mkinitcpio, btrfs with Timeshift.
    ("endeavouros", "", "EndeavourOS"),
    ("manjaro", "", "Manjaro"),
    ("biglinux", "", "BigLinux"),
    // Obarun (Arch underneath, ID_LIKE=arch, its own repositories, 66 as
    // init): rolling, BUILD_ID=rolling and no VERSION_ID; "*", as for Artix
    // and KaOS, since its images are dated (IMAGE_VERSION=2026.12.01 on the
    // ISO) and an os-release that starts writing one is still Obarun.
    // mkinitcpio with the encrypt hook, GRUB in EFI/obarun with
    // grub-mkconfig, as Arch (docs/design/obarun.md).  Never by ID_LIKE.
    ("obarun", "*", "Obarun Linux"),
    // Arch-based, rolling, no VERSION_ID: GRUB on btrfs, with dracut through
    // garuda-dracut-support, and snapper's snapshots nested in @.
    ("garuda", "", "Garuda Linux"),
    // Slackware 15.0 (VERSION_ID=15.0, unquoted; no ID_LIKE): LILO or
    // ELILO, the huge kernel or generic with mkinitrd, pkgtools
    // (docs/design/slackware.md).  By the major, so a 15.1 would pass: it's
    // checked before it's claimed.  -current (VERSION_CODENAME=current) is
    // taken by check_supported, not by this row: the Thinkpad runs a pinned
    // -current snapshot (docs/design/slackware.md, "Slackware -current").
    ("slackware", "15", "Slackware 15"),
    // Rolling: Chimera's os-release has no VERSION_ID at all (only its image
    // names carry the snapshot's date).  "*" rather than "", as for
    // AerynOS: a snapshot that starts writing one is still Chimera.
    ("chimera", "*", "Chimera Linux"),
    // Rolling: VERSION_ID is baselayout's version (2.18), not a release.
    // Funtoo, Calculate and the other ID_LIKE=gentoo systems aren't it.
    ("gentoo", "*", "Gentoo Linux"),
    // Built from Gentoo's packages (it has /etc/gentoo-release, but is
    // never taken as Gentoo: the os id wins), luet's packages, dracut by
    // mocaccino-dracut, GRUB reading /boot from a LUKS1 root
    // (docs/design/mocaccino.md).  Rolling: no VERSION_ID (CPE_NAME says
    // rolling), so "*".
    ("mocaccinoos", "*", "MocaccinoOS"),
    // ostree-based, on Fedora's atomic desktops (Kinoite): ID=bazzite,
    // VERSION_ID the Fedora release.  Fedora's own ostree editions
    // (Silverblue, Kinoite and the rest) say fedora, so the Fedora rows take
    // them (at FEDORA_ATOMIC's releases only, check_supported); ostree is told by its own markers
    // (crate::ostree::detect), and bootc's composefs backend, which has
    // the same os-release, is refused (crate::ostree::composefs_backend).
    ("bazzite", "44", "Bazzite 44"),
    ("bazzite", "45", "Bazzite 45"),
    // Built as Bazzite is, by the same project (Universal Blue), but
    // ID=aurora.  45 only: no one has looked at Aurora 44
    // (docs/design/bazzite45-aurora.md).
    ("aurora", "45", "Aurora 45"),
    // Debian sid underneath (ID_LIKE=debian), rolling, but VERSION_ID is
    // its release ("4", Nest): a PikaOS 5 is checked before it's claimed.
    ("pika", "4", "PikaOS 4"),
    // Ubuntu 26.04 underneath (ID_LIKE=debian only), with dracut, and
    // AnduinOS's own MOK-signed GRUB behind shim, kept from the ESP.  Not
    // 1.x: Ubuntu 24.04's casper, initramfs-tools and signed GRUB.
    ("anduinos", "2", "AnduinOS 2"),
    // Debian testing underneath (ID_LIKE=debian), rolling, with its own
    // archive: VERSION_ID is the snapshot's year.release (2026.3), as
    // AerynOS's is, so every snapshot (docs/design/kali.md, decision 2).
    ("kali", "*", "Kali Linux"),
    // Parrot OS 7 "echo" (Debian 13 trixie underneath, ID_LIKE=debian, its
    // own archive deb.parrotsec.io): VERSION_ID is the point release
    // ("7.5"), taken by its major, so every 7.x, all on trixie.  An 8 (a new
    // Debian base) is checked before it's claimed; never by ID_LIKE, and not
    // 6.x (Debian 12, lorikeet), untested (docs/design/parrot.md).
    ("parrot", "7", "Parrot OS 7"),
    // Rolling, Alpha: VERSION_ID is the daily build (202611270255), as
    // AerynOS's is a snapshot.  systemd-sysupdate with erofs /usr files on
    // a btrfs top level (crate::sysupdate): its markers, not this row, keep
    // a layout bko-holt hasn't seen from being taken (RootFSv3 with
    // etc-mstack, the testing edition only; docs/design/kde-linux.md).
    ("kde-linux", "*", "KDE Linux"),
    // Arch underneath (ID_LIKE=arch), an image system of two A/B slots on
    // GPT partlabels (crate::steamos): VERSION_ID is the release (3.9.5),
    // taken by its major, so 3.8, 3.9 and 3.10 alike (docs/design/steamos.md,
    // decision 1).  Not by ID_LIKE=arch: Arch's row doesn't take it.
    ("steamos", "3", "SteamOS 3"),
    // GNOME OS (systemd-sysupdate: /usr an erofs under dm-verity in A/B GPT
    // slots, taken raw by crate::rawpart; the btrfs root, TPM2-sealed LUKS2
    // where a TPM2 is): VERSION_ID is the GNOME major (51), IMAGE_VERSION the
    // build (51.1-66).  By the major, each its own row, since forward
    // compatibility isn't promised; the nightly (VERSION_ID master) isn't
    // claimed (docs/design/gnome-os.md, R1).
    ("org.gnome.os", "51", "GNOME OS 51"),
    // openKylin 3.0 (SP1 says VERSION_ID="3.0" too; no ID_LIKE): kylin's
    // ostree (deployments under /ostree/deploy/openkylin, its own overlays
    // on /etc, /usr and /var/lib) with an ostree-aware initramfs-tools, on
    // LVM inside an SM4 LUKS2 container (crate::ostree, load/ostree.rs;
    // docs/design/openkylin.md, "bko-holt support").  By the major: a 3.1
    // is checked before it's claimed.
    ("openkylin", "3", "openKylin 3.0"),
    // Not Linux (other/): os-release, or uname for those without one.
    ("freebsd", "14", "FreeBSD 14"),
    ("freebsd", "15", "FreeBSD 15"),
    ("hardenedbsd", "15", "HardenedBSD 15"),
    ("ghostbsd", "26", "GhostBSD 26"),
    // FreeBSD 13 underneath, with GPT partition types of its own
    // (other/freebsd.rs): VERSION_ID is the point release (4.1.0), taken by
    // its major.  A 5 may have another base and gets a row of its own
    // (docs/design/midnightbsd.md).
    ("midnightbsd", "4", "MidnightBSD 4"),
    ("netbsd", "11", "NetBSD 11"),
    ("alpinebsd", "1", "AlpineBSD 1"),
    ("openbsd", "8", "OpenBSD 8"),
    ("dragonfly", "6", "DragonFly 6"),
    ("haiku", "*", "Haiku"),
    // illumos: VERSION_ID is the release, r151058y.
    ("omnios", "*", "OmniOS"),
    // Rolling (Hipster): VERSION_ID is the snapshot (2026.10), from
    // /etc/release, as it has no os-release (openindiana_release).
    ("openindiana", "*", "OpenIndiana"),
    // Read off their disks (dump --disk): no VERSION_ID.
    ("redox", "", "Redox"),
    ("sculpt", "", "Sculpt OS"),
    // The base snap's os-release (core24): VERSION_ID="24".  Not 20 or 22,
    // whose FDE keys live otherwise, nor 26 until a guest shows it.
    ("ubuntu-core", "24", "Ubuntu Core 24"),
    // A written image, not an installed system (crate::tinyhat): its
    // /etc/os-release (ID=tinyhat, ID_LIKE=arch, VERSION_ID=1.0.8, from
    // 1.0.7 on) by the major; the layout is checked by its own markers (the
    // MBR id, TINYHAT, root.sfs, arch.cfg).  1.0.6 and older have none of
    // their own and are refused by those markers (docs/design/tinyhat.md,
    // decision 4).  Never by ID_LIKE=arch.
    ("tinyhat", "1", "Tiny Hat 1"),
    // Files on a partition, not an installed root (crate::puppy): its
    // os-release is made from DISTRO_SPECS (ID=puppy, VERSION_ID=2606),
    // never the merged root's (bdrv's ID=debian); told by PUPSTATE live and
    // by its frugal directory offline, and only TrixiePup64 Wayland
    // (DISTRO_FILE_PREFIX dpupt64w) by its own check (docs/design/puppy.md).
    ("puppy", "2606", "Puppy Linux TrixiePup64 Wayland 2606"),
    // Raw slots and two ext4s, not an installed root (crate::zimaos): p1-p6
    // (p7 too offline) byte for byte, p7 and p8 as files; 1.8.x only, by
    // check_supported's own clause (docs/design/zimaos.md, decision 5).
    ("zimaos", "1", "ZimaOS 1.8"),
    // Its author's drive image, not an installed root (crate::easyos): its
    // os-release is made from DISTRO_SPECS (ID=easyos, VERSION_ID=7.5.3),
    // never easy.sfs's (Devuan's ID=devuan, VERSION_ID=6); told by
    // DISTRO_NAME_NORMAL='EasyOS' live, by its working directory offline,
    // and only 7.5.x by its own check (docs/design/easyos.md).
    ("easyos", "7", "EasyOS 7.5"),
    // deepin 25's immutable system (ID=deepin, VERSION_ID="25", no
    // ID_LIKE): ostree checkouts and overlays across two filesystems, inside
    // LUKS2 and LVM or not, its own deployments and GRUB entries, restored
    // verbatim by a boot stage of its own (crate::deepin, load/deepin.rs,
    // docs/design/deepin.md).  Any other deepin 25 is refused by dump for
    // want of those files; 23, not ostree-based, isn't claimed.
    ("deepin", "25", "deepin 25"),
];

/// The `VERSION_ID` majors Slackware -current's os-release has carried
/// (`VERSION_CODENAME=current)`: 15 before `aaa_base` 16.0, 16 since.
pub const SLACKWARE_CURRENT_MAJORS: [&str; 2] = ["15", "16"];

/// Whether ID, `VERSION_ID` and `VERSION_CODENAME` are Slackware -current at a
/// `VERSION_ID` it has carried (`check_supported`; load's layout check too).
pub fn slackware_current(id: &str, version_id: &str, codename: Option<&str>) -> bool {
    id == "slackware"
        && codename == Some("current")
        && SLACKWARE_CURRENT_MAJORS.contains(&version_id.split('.').next().unwrap_or(""))
}

/// Whether ID and `VERSION_CODENAME` are `OpenMandriva` but not ROME (Rock,
/// or a codename bko-holt doesn't know): `SUPPORTED`'s row takes
/// `OpenMandriva` by ID, ROME only (`check_supported`; load's layout check
/// too).
pub fn openmandriva_not_rome(id: &str, codename: Option<&str>) -> bool {
    id == "openmandriva" && codename != Some("rome")
}

/// Ok unless this is Slackware -current on a MACHINE (`uname -m`) other
/// than `x86_64`: -current's support was built and checked on
/// Slackware64-current (ELILO and LILO, `x86_64` kernels) only, and Slackware
/// `AArch64`, -current only, says it is -current the same way.
pub fn check_slackware_current_machine(
    os: Option<&OsRelease>,
    machine: &str,
) -> Result<(), String> {
    let Some(os) = os else { return Ok(()) };
    let (id, ver) = (
        os.get("ID").unwrap_or(""),
        os.get("VERSION_ID").unwrap_or(""),
    );
    if slackware_current(id, ver, os.get("VERSION_CODENAME")) && machine != "x86_64" {
        return Err(format!(
            "this is Slackware -current on {machine}, and bko-holt supports -current on x86_64 (Slackware64-current) only"
        ));
    }
    Ok(())
}

/// Whether ID, `VERSION_ID` and `VERSION_CODENAME` are Debian 14 forky while
/// it is testing: ID=debian, no `VERSION_ID`, `VERSION_CODENAME=forky`
/// (base-files' "forky/sid"; docs/design/debian14.md).  Unstable (sid)
/// ships the same base-files during forky's cycle, so its os-release is
/// identical and it is taken as Debian 14 too: nothing in os-release tells
/// them apart (Debian never writes `VERSION_CODENAME=sid`), and sid boots as
/// forky does.  Not another codename with no `VERSION_ID` (a later testing,
/// and sid after forky's release), nor none at all (`check_supported`;
/// load's layout check too).
pub fn debian_forky(id: &str, version_id: &str, codename: Option<&str>) -> bool {
    id == "debian" && version_id.is_empty() && codename == Some("forky")
}

/// The `VERSION_CODENAME`s of Peppermint OS bko-holt supports: its
/// os-release has no `VERSION_ID`, so the codename alone says which edition
/// it is (excalibur: the Devuan 6 edition; trixie, the Debian edition, isn't
/// claimed until a restore of it is tested).
pub const PEPPERMINT_CODENAMES: [&str; 1] = ["excalibur"];

/// False only for Peppermint OS (ID=peppermint) under a `VERSION_CODENAME`
/// not in `PEPPERMINT_CODENAMES`, or none (`check_supported`; load's layout
/// check too).  Its row takes it by ID alone.
pub fn peppermint_codename_ok(id: &str, codename: Option<&str>) -> bool {
    id != "peppermint" || codename.is_some_and(|c| PEPPERMINT_CODENAMES.contains(&c))
}

/// Whether ID and `VERSION_ID` are Linux Mint Debian Edition's, whatever its
/// release: Mint's own ID, with LMDE's numbers (7 in 2025, when the
/// Ubuntu-based Mint was at 22).  Load goes by it, as LMDE has Debian's GRUB
/// and not Ubuntu's; which release is supported is `SUPPORTED`'s to say.
/// Under 20 are also the old Ubuntu-based Mints (17 to 19, say), for which
/// this is wrong: load refuses them before it asks (its layout check).
pub fn is_lmde(id: &str, version_id: &str) -> bool {
    let major = version_id.split('.').next().unwrap_or("");
    id == "linuxmint" && major.parse::<u32>().is_ok_and(|m| m < 20)
}

/// Whether ID is that of one of Lilidog's editions, in any case.  They ship
/// `ID="Lilidog"`, `ID="Beardog"` and `ID="waydog"`; os-release(5) wants
/// lower case, so the author may correct the first two.  No other system's
/// ID is matched without case.
pub fn is_lilidog(id: &str) -> bool {
    // DECISION(lilidog-id-case): the IDs of Lilidog's editions are taken in either spelling.
    // Alternative: only as shipped, with their capitals. Default, not asked.
    ["lilidog", "beardog", "waydog"].iter().any(|i| i.eq_ignore_ascii_case(id))
}

/// The releases at which Fedora's ostree editions are supported: any system
/// with ID=fedora and an `OSTREE_VERSION`, whatever its variant
/// (docs/design/bazzite.md, decision 2).  Silverblue and Kinoite are the ones
/// meant, and Kinoite the one looked at; the other atomic desktops, `CoreOS`
/// and `IoT` pass this check too.  Apart from the Fedora rows: a new one of
/// those says nothing about the ostree editions.
pub const FEDORA_ATOMIC: [&str; 2] = ["44", "45"];

/// Whether ID and `VERSION_ID` name a supported system: the same major version
/// ("22.3" is Mint 22).  Derivatives don't count by their `ID_LIKE`.  The ID
/// is matched as it is spelled, but for Lilidog's (`is_lilidog`).
pub fn supported(id: &str, version_id: &str) -> bool {
    let major = version_id.split('.').next().unwrap_or("");
    let same = |i: &str| i == id || (is_lilidog(id) && i.eq_ignore_ascii_case(id));
    SUPPORTED
        .iter()
        .any(|(i, v, _)| same(i) && (*v == major || *v == "*"))
}

/// "Debian 13, Linux Mint 22, ... or Zorin OS 18", for messages.
pub fn supported_names() -> String {
    let n: Vec<&str> = SUPPORTED.iter().map(|s| s.2).collect();
    match n.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => n.join(""),
    }
}

/// Ok on a supported system, else why not.
pub fn check_supported(os: Option<&OsRelease>) -> Result<(), String> {
    let Some(os) = os else {
        return Err(
            "no /etc/os-release or /usr/lib/os-release: can't tell which system this is".into(),
        );
    };
    let id = os.get("ID").unwrap_or("");
    let ver = os.get("VERSION_ID").unwrap_or("");
    // Slackware -current says what it is by VERSION_CODENAME=current, with
    // VERSION_ID the release it leads to: 15.0 (VERSION="15.0+") until
    // aaa_base 16.0, 16.0 since (VERSION="16.0", PRETTY_NAME "... (post 15.0
    // -current)").  Supported by that codename (docs/design/slackware.md,
    // "Slackware -current"), at those two only; a VERSION ending in "+"
    // under any other codename, or -current at another VERSION_ID, isn't
    // one bko-holt knows.
    if id == "slackware" {
        let codename = os.get("VERSION_CODENAME").unwrap_or("");
        if codename == "current" {
            if slackware_current(id, ver, Some(codename)) {
                return Ok(());
            }
            return Err(format!(
                "this is Slackware -current (ID=slackware, VERSION_ID={ver}, VERSION_CODENAME=current), and bko-holt dump supports -current only at VERSION_ID 15.0 or 16.0, which -current's os-release has carried so far"
            ));
        }
        if os.get("VERSION").is_some_and(|v| v.ends_with('+')) {
            return Err(format!(
                "this is a Slackware development tree (ID=slackware, VERSION_ID={ver}, VERSION={}, VERSION_CODENAME={codename}), and bko-holt dump supports only the Slackware 15.0 release and -current (VERSION_CODENAME=current)",
                os.get("VERSION").unwrap_or("")
            ));
        }
    }
    // ZimaOS: 1.8.x only (its row takes the major; docs/design/zimaos.md,
    // decision 5): the layout, grubenv's keys and the overlay's state were
    // read off 1.8.1, and another minor may lay them out otherwise.
    if id == crate::zimaos::OS_ID && ver.split('.').take(2).collect::<Vec<_>>() != ["1", "8"] {
        return Err(format!(
            "this is ZimaOS {ver} (ID=zimaos, VERSION_ID={ver}), and bko-holt dump supports ZimaOS 1.8 (1.8.x) only"
        ));
    }
    // Qubes OS: 4.3 and later (its row takes the major); 4.2's support
    // ended 2026-06-21, and its volumes and boot differ.
    if id == "qubes"
        && ver
            .split('.')
            .nth(1)
            .and_then(|m| m.parse::<u64>().ok())
            .is_some_and(|m| ver.starts_with("4.") && m < 3)
    {
        return Err(format!(
            "this is Qubes OS {ver} (ID=qubes, VERSION_ID={ver}), and bko-holt dump supports Qubes OS 4.3 and later only"
        ));
    }
    // OpenMandriva: ROME, the rolling release, only (its row is by ID).
    if openmandriva_not_rome(id, os.get("VERSION_CODENAME")) {
        return Err(format!(
            "this is OpenMandriva Lx {ver} (ID=openmandriva, VERSION_ID={ver}, VERSION_CODENAME={}), and bko-holt dump supports OpenMandriva Lx ROME (VERSION_CODENAME=rome) only, not Rock",
            os.get("VERSION_CODENAME").unwrap_or("")
        ));
    }
    // Fedora's ostree editions (ID=fedora with an OSTREE_VERSION: Silverblue,
    // Kinoite, and any other) are claimed at FEDORA_ATOMIC's releases only.
    if id == "fedora"
        && os.get("OSTREE_VERSION").is_some()
        && !FEDORA_ATOMIC.contains(&ver.split('.').next().unwrap_or(""))
    {
        return Err(format!(
            "this is a Fedora {ver} atomic desktop (ID=fedora, VERSION_ID={ver}, OSTREE_VERSION={}), and bko-holt dump supports Fedora's atomic desktops (Silverblue, Kinoite) at {} only",
            os.get("OSTREE_VERSION").unwrap_or(""),
            FEDORA_ATOMIC.join(" and ")
        ));
    }
    // Ultramarine's atomic editions (ostree, ID=ultramarine with an
    // OSTREE_VERSION) aren't its row's: that one is the Anaconda install.
    if id == "ultramarine" && os.get("OSTREE_VERSION").is_some() {
        return Err(format!(
            "this is an Ultramarine {ver} atomic edition (ID=ultramarine, VERSION_ID={ver}, OSTREE_VERSION={}), and bko-holt dump supports Ultramarine's Anaconda install only, not its atomic editions",
            os.get("OSTREE_VERSION").unwrap_or("")
        ));
    }
    // openmamba: its rolling distribution only, by OPENMAMBA_MILESTONE
    // (its row takes any VERSION_ID, the snapshot's month).  Its earlier
    // fixed releases (another milestone) weren't tested, nor an os-release
    // that names none (docs/design/openmamba.md).
    if id == "openmamba" && os.get("OPENMAMBA_MILESTONE") != Some("rolling") {
        return Err(format!(
            "this is {} (ID=openmamba, VERSION_ID={ver}, {}), and bko-holt dump supports only openmamba's rolling distribution (OPENMAMBA_MILESTONE=rolling)",
            os.get("PRETTY_NAME").unwrap_or("openmamba").trim(),
            os.get("OPENMAMBA_MILESTONE").map_or_else(
                || "no OPENMAMBA_MILESTONE".to_string(),
                |m| format!("OPENMAMBA_MILESTONE={m}")
            )
        ));
    }
    // Peppermint OS: its Devuan edition only, by VERSION_CODENAME (its row
    // is by ID, as it has no VERSION_ID).
    if !peppermint_codename_ok(id, os.get("VERSION_CODENAME")) {
        return Err(format!(
            "this is {} (ID=peppermint, VERSION_CODENAME={}), and bko-holt dump supports only Peppermint OS's Devuan edition (VERSION_CODENAME=excalibur)",
            os.get("PRETTY_NAME").unwrap_or("Peppermint OS").trim(),
            os.get("VERSION_CODENAME").unwrap_or("")
        ));
    }
    if supported(id, ver) || debian_forky(id, ver, os.get("VERSION_CODENAME")) {
        return Ok(());
    }
    let name = os
        .get("PRETTY_NAME")
        .map_or_else(|| format!("{id} {ver}"), str::to_string);
    Err(format!(
        "this is {} (ID={id}, VERSION_ID={ver}), and bko-holt dump supports only {} for now",
        name.trim(),
        supported_names()
    ))
}

/// `DISTRIB_ID` of /etc/lsb-release ("Ubuntu", "MX"), which many systems
/// have beside os-release, and a plain Debian doesn't.
fn distrib_id(sys: &Sys) -> Option<String> {
    let lsb = parse(&sys.read("/etc/lsb-release")?);
    lsb.get("DISTRIB_ID")
        .filter(|d| !d.is_empty())
        .map(str::to_string)
}

pub fn to_json(sys: &Sys, os: Option<&OsRelease>) -> Value {
    let g = |k: &str| os.and_then(|o| o.get(k)).map(str::to_string);
    Obj::new()
        .set("id", g("ID"))
        .set("version_id", g("VERSION_ID"))
        .set("version_codename", g("VERSION_CODENAME"))
        .set("pretty_name", g("PRETTY_NAME"))
        .set("debian_version", sys.read_trim("/etc/debian_version"))
        // MX Linux and antiX say what they are only here (load's
        // `Builder::gazelle`).  Left out where there is none.
        .set_some("distrib_id", distrib_id(sys))
        .set(
            "kernel_release",
            sys.read_trim("/proc/sys/kernel/osrelease"),
        )
        .set("kernel_version", sys.read_trim("/proc/sys/kernel/version"))
        .set("architecture", std::env::consts::ARCH)
        // The machine's, as `uname -m` says (crate::arch): what load holds
        // the dump to.  "architecture" is the dumping binary's own.
        .set("machine", crate::arch::machine(sys))
        .build()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const TRIXIE: &str = "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=trixie\nDEBIAN_VERSION_FULL=13.1\nID=debian\nHOME_URL=\"https://www.debian.org/\"\nSUPPORT_URL=\"https://www.debian.org/support\"\nBUG_REPORT_URL=\"https://bugs.debian.org/\"\n";

    #[test]
    fn parses_trixie() {
        let o = parse(TRIXIE);
        assert_eq!(o.get("ID"), Some("debian"));
        assert_eq!(o.get("VERSION_ID"), Some("13"));
        assert_eq!(o.get("VERSION_CODENAME"), Some("trixie"));
        assert_eq!(o.get("PRETTY_NAME"), Some("Debian GNU/Linux 13 (trixie)"));
        assert_eq!(o.get("NOPE"), None);
        assert!(check_supported(Some(&o)).is_ok());
    }

    #[test]
    fn quoting_and_junk() {
        let o = parse(
            "# comment\n\nA='single \"q\"'\nB=\"a\\\"b\\\\c\\$d\\`e\\x\"\n  C = bare \nnot a line\n=nokey\nBAD-KEY=1\nA=override\n",
        );
        assert_eq!(o.get("A"), Some("override"));
        assert_eq!(o.get("B"), Some("a\"b\\c$d`e\\x"));
        assert_eq!(o.get("C"), Some("bare"));
        assert_eq!(o.get("BAD-KEY"), None);
        assert_eq!(unquote("\""), "\"");
        assert_eq!(unquote("''"), "");
        assert_eq!(unquote("\"\""), "");
    }

    #[test]
    fn refuses_other_systems() {
        let buster =
            parse("ID=debian\nVERSION_ID=\"10\"\nPRETTY_NAME=\"Debian GNU/Linux 10 (buster)\"\n");
        let e = check_supported(Some(&buster)).unwrap_err();
        assert!(e.contains("Debian GNU/Linux 10 (buster)"), "{e}");
        assert!(check_supported(Some(&parse("ID=debian\nVERSION_ID=\"12\"\n"))).is_ok());
        let ubuntu = parse("ID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"26.04\"\n");
        assert!(check_supported(Some(&ubuntu)).is_ok());
        let ubuntu22 = parse("ID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"22.04\"\n");
        assert!(
            check_supported(Some(&ubuntu22))
                .unwrap_err()
                .contains("ubuntu 22.04")
        );
        assert!(
            check_supported(Some(&parse(
                "ID=zorin\nID_LIKE=\"ubuntu debian\"\nVERSION_ID=\"18\"\n"
            )))
            .is_ok()
        );
        // KDE neon User Edition's /etc/os-release (neon's base-files); not
        // the neon that was on Ubuntu 22.04, nor one on 26.04 yet.
        let neon = "PRETTY_NAME=\"KDE neon User Edition\"\nNAME=\"KDE neon\"\nVERSION_ID=\"24.04\"\nVERSION=\"User Edition\"\nVERSION_CODENAME=noble\nID=neon\nID_LIKE=\"ubuntu debian\"\nUBUNTU_CODENAME=noble\nLOGO=start-here-kde-neon\n";
        assert!(check_supported(Some(&parse(neon))).is_ok());
        assert!(check_supported(Some(&parse(&neon.replace("24.04", "22.04")))).is_err());
        assert!(check_supported(Some(&parse(&neon.replace("24.04", "26.04")))).is_err());
        // The refusal names the whole table, as supported_names() lists it.
        assert_eq!(
            e,
            format!(
                "this is Debian GNU/Linux 10 (buster) (ID=debian, VERSION_ID=10), and bko-holt dump supports only {} for now",
                supported_names()
            )
        );
        assert_eq!(supported_names().matches(", ").count() + 2, SUPPORTED.len());
        // Every SUPPORTED row, one line each, as dump matches it (ID and a
        // VERSION_ID its major takes): a row lost or mistyped fails here.
        // Each OS branch adds its own row's line.
        assert!(supported("debian", "13"));
        assert!(supported("linuxmint", "22.2"));
        assert!(supported("linuxmint", "27"));
        assert!(supported("linuxmint", "7"));
        assert!(supported("ubuntu", "24.04"));
        assert!(supported("ubuntu", "26.04"));
        assert!(supported("zorin", "18"));
        assert!(supported("neon", "24.04"));
        assert!(supported("elementary", "8.1"));
        assert!(supported("tuxedo", "24.04"));
        assert!(supported("arch", ""));
        assert!(supported("fedora", "44"));
        assert!(supported("fedora", "45"));
        assert!(supported("ultramarine", "45"));
        assert!(supported("nobara", "44"));
        assert!(supported("alpine", "3.24.3"));
        assert!(supported("artix", "20261102"));
        assert!(supported("aerynos", "2026.11"));
        assert!(supported("solus", "4.8"));
        assert!(supported("debian", "12"));
        assert!(supported("debian", "14"));
        assert!(supported("devuan", "6"));
        assert!(supported("peppermint", ""));
        assert!(supported("pop", "24.04"));
        assert!(supported("sparky", "8.4"));
        assert!(supported("vanilla", "3"));
        assert!(supported("Lilidog", "13"));
        assert!(supported("Beardog", "13"));
        assert!(supported("waydog", "13"));
        assert!(supported("cachyos", ""));
        assert!(supported("void", ""));
        assert!(supported("nixos", "26.05"));
        assert!(supported("guix", ""));
        assert!(supported("opensuse-tumbleweed", "20261101"));
        assert!(supported("opensuse-microos", "20261101"));
        assert!(supported("aeon", "20261101"));
        assert!(supported("opensuse-leap", "16.0"));
        assert!(supported("rocky", "10.2"));
        assert!(supported("almalinux", "10.3"));
        assert!(supported("centos", "10"));
        assert!(supported("mageia", "10"));
        assert!(supported("pclinuxos", "2026"));
        assert!(supported("openmandriva", "26.09"));
        assert!(supported("qubes", "4.3"));
        assert!(supported("openmamba", "2026.11"));
        assert!(supported("omarchy", "3.1"));
        assert!(supported("kaos", "2026.11"));
        assert!(supported("endeavouros", ""));
        assert!(supported("manjaro", ""));
        assert!(supported("biglinux", ""));
        assert!(supported("obarun", ""));
        assert!(supported("garuda", ""));
        assert!(supported("slackware", "15.0"));
        assert!(supported("chimera", "20261101"));
        assert!(supported("gentoo", "2.18"));
        assert!(supported("mocaccinoos", ""));
        assert!(supported("bazzite", "44"));
        assert!(supported("bazzite", "45"));
        assert!(supported("aurora", "45"));
        assert!(supported("pika", "4"));
        assert!(supported("anduinos", "2"));
        assert!(supported("kali", "2026.4"));
        assert!(supported("parrot", "7.5"));
        assert!(supported("nitrux", "7.0.0"));
        assert!(supported("kde-linux", "202611"));
        assert!(supported("steamos", "3.7"));
        assert!(supported("org.gnome.os", "51"));
        assert!(supported("openkylin", "3.0"));
        assert!(supported("freebsd", "14.3"));
        assert!(supported("freebsd", "15.0"));
        assert!(supported("hardenedbsd", "15.0"));
        assert!(supported("ghostbsd", "26.01"));
        assert!(supported("midnightbsd", "4.1.0"));
        assert!(supported("netbsd", "11.0"));
        assert!(supported("alpinebsd", "1"));
        assert!(supported("openbsd", "8.0"));
        assert!(supported("dragonfly", "6.4"));
        assert!(supported("haiku", "1"));
        assert!(supported("omnios", "r151056"));
        assert!(supported("openindiana", "2026.10"));
        assert!(supported("redox", ""));
        assert!(supported("sculpt", ""));
        assert!(supported("ubuntu-core", "24"));
        assert!(supported("tinyhat", "1"));
        assert!(supported("puppy", "2606"));
        assert!(supported("zimaos", "1.8"));
        assert!(supported("easyos", "7.5"));
        assert!(supported("deepin", "25"));
        for t in [
            "ID=devuan\nVERSION_ID=6\n",
            "ID=pop\nVERSION_ID=\"24.04\"\n",
            "ID=cachyos\nBUILD_ID=rolling\n",
            "ID=void\n",
            "ID=nixos\nVERSION_ID=\"26.05\"\n",
            "ID=\"opensuse-tumbleweed\"\nVERSION_ID=\"20261101\"\n",
            "ID=rocky\nVERSION_ID=\"10.2\"\n",
            "ID=\"almalinux\"\nVERSION_ID=\"10.3\"\n",
        ] {
            assert!(check_supported(Some(&parse(t))).is_ok(), "{t}");
        }
        assert!(check_supported(Some(&parse("ID=alpine\nVERSION_ID=3.24.3\n"))).is_ok());
        // alpine325's (Alpine 3.25.0): the major still covers it.
        assert!(check_supported(Some(&parse("ID=alpine\nVERSION_ID=3.25.0\n"))).is_ok());
        assert!(check_supported(Some(&parse("ID=artix\nNAME=\"Artix Linux\"\n"))).is_ok());
        // A real xfce-dinit install from artix-xfce-dinit-20261102.
        assert!(check_supported(Some(&parse("NAME=\"Artix Linux\"\nID=artix\nBUILD_ID=rolling\nVERSION_ID=20261102\nVARIANT=xfce-dinit\n"))).is_ok());
        assert!(
            check_supported(Some(&parse(
                "NAME=\"EndeavourOS\"\nID=\"endeavouros\"\nID_LIKE=\"arch\"\nBUILD_ID=rolling\n"
            )))
            .is_ok()
        );
        assert!(
            check_supported(Some(&parse(
                "NAME=\"Manjaro Linux\"\nID=manjaro\nID_LIKE=arch\nBUILD_ID=rolling\n"
            )))
            .is_ok()
        );
        // Garuda's real os-release (read 2026-11-14 from its ISO).
        assert!(check_supported(Some(&parse("NAME=\"Garuda Linux\"\nPRETTY_NAME=\"Garuda Linux\"\nID=garuda\nID_LIKE=arch\nBUILD_ID=rolling\nANSI_COLOR=\"38;2;23;147;209\"\nHOME_URL=\"https://garudalinux.org/\"\nLOGO=garudalinux\n"))).is_ok());
        // BigLinux's real os-release, as biglinux-name writes it.
        assert!(check_supported(Some(&parse("NAME=\"BigLinux based on Manjaro Linux\"\nPRETTY_NAME=\"BigLinux based on Manjaro Linux\"\nID=\"biglinux\"\nID_LIKE=arch\nBUILD_ID=rolling\n"))).is_ok());
        assert!(
            check_supported(Some(&parse(
                "ID=\"aerynos\"\nVERSION_ID=\"2026.11\"\nID_LIKE=\"linux\"\n"
            )))
            .is_ok()
        );
        assert!(check_supported(Some(&parse("ID=\"aerynos\"\nVERSION_ID=\"2027.01\"\n"))).is_ok());
        // KDE Linux's os-release as its 202611270255 image has it ([seen],
        // docs/design/kde-linux.md): every daily build, by "*".
        let kde = "NAME=\"KDE Linux\"\nPRETTY_NAME=\"KDE Linux\"\nID=kde-linux\nDEFAULT_HOSTNAME=\"$-????\"\nVERSION=\"2026-11-27 02:55\"\nVERSION_ID=202611270255\nBUILD_ID=unknownSHA\nIMAGE_ID=\"kde-linux\"\nIMAGE_VERSION=\"202611270255\"\nVARIANT=\"testing\"\nVARIANT_ID=\"testing\"\nKDE_LINUX_SYSUPDATE_ENDPOINT=sysupdate/v2\n";
        assert!(check_supported(Some(&parse(kde))).is_ok());
        assert!(check_supported(Some(&parse("ID=kde-linux\nVERSION_ID=202701010255\n"))).is_ok());
        // GNOME OS 51's os-release as gnomeos51 has it ([seen] GN2): every
        // 51.x build; not the nightly (VERSION_ID master), nor 52 or 50.
        let gnome = "NAME=\"GNOME OS\"\nVERSION=\"51\"\nVERSION_ID=\"51\"\nID=\"org.gnome.os\"\nID_LIKE=\"org.freedesktop.platform\"\nPRETTY_NAME=\"GNOME OS 51\"\nVARIANT_ID=\"su-user\"\nIMAGE_VERSION=\"51.1-66\"\nIMAGE_ID=\"user\"\n";
        assert!(check_supported(Some(&parse(gnome))).is_ok());
        for v in ["master", "52", "50"] {
            assert!(
                check_supported(Some(&parse(&format!("ID=org.gnome.os\nVERSION_ID={v}\n"))))
                    .is_err(),
                "{v}"
            );
        }
        // Not KDE neon, nor a derivative by its ID_LIKE.
        assert!(
            check_supported(Some(&parse("ID=kdeos\nID_LIKE=kde-linux\nVERSION_ID=1\n"))).is_err()
        );
        // Linux Mint 22.x; not 21, and not by another ID that says LMDE.
        let mint = parse("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\nVERSION_ID=\"22.3\"\n");
        assert!(check_supported(Some(&mint)).is_ok());
        assert!(check_supported(Some(&parse("ID=linuxmint\nVERSION_ID=\"21.3\"\n"))).is_err());
        assert!(
            check_supported(Some(&parse("ID=lmde\nID_LIKE=debian\nVERSION_ID=\"6\"\n"))).is_err()
        );
        assert!(!supported("debian", "130"));
        assert!(check_supported(Some(&parse("ID=arch\nBUILD_ID=rolling\n"))).is_ok());
        assert!(check_supported(Some(&parse("ID=fedora\nVERSION_ID=44\n"))).is_ok());
        assert!(check_supported(Some(&parse("ID=fedora\nVERSION_ID=43\n"))).is_err());
        assert!(check_supported(Some(&parse("ID=fedora\nVERSION_ID=46\n"))).is_err());
        // Debian testing/sid has no VERSION_ID; with no VERSION_CODENAME
        // either it isn't known to be Debian 14 (debian_forky).
        let nocode = parse("ID=debian\nPRETTY_NAME=\"Debian GNU/Linux forky/sid\"\n");
        assert!(check_supported(Some(&nocode)).is_err());
        // A derivative that claims VERSION_ID 13 isn't Debian.
        let devuan = parse("ID=devuan\nID_LIKE=debian\nVERSION_ID=13\n");
        assert!(check_supported(Some(&devuan)).is_err());
        assert!(check_supported(None).unwrap_err().contains("os-release"));
    }

    /// Linux Lite 8.2's /usr/lib/os-release (/etc/os-release links to it),
    /// from the vendor ISO's casper/filesystem.squashfs: Ubuntu's own file
    /// but for `PRETTY_NAME`.
    const LINUXLITE82: &str = "PRETTY_NAME=\"Linux Lite 8.2\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"26.04\"\nVERSION=\"26.04.1 LTS (Resolute Raccoon)\"\nVERSION_CODENAME=resolute\nID=ubuntu\nID_LIKE=debian\nHOME_URL=\"https://www.ubuntu.com/\"\nSUPPORT_URL=\"https://help.ubuntu.com/\"\nBUG_REPORT_URL=\"https://bugs.launchpad.net/ubuntu/\"\nPRIVACY_POLICY_URL=\"https://www.ubuntu.com/legal/terms-and-policies/privacy-policy\"\nUBUNTU_CODENAME=resolute\nLOGO=ubuntu-logo\n";

    /// Linux Lite 8.2 is supported by the Ubuntu 26.04 row (no row of its
    /// own); not at another Ubuntu major.
    #[test]
    fn linuxlite82() {
        let o = parse(LINUXLITE82);
        assert_eq!(o.get("ID"), Some("ubuntu"));
        assert_eq!(o.get("VERSION_ID"), Some("26.04"));
        assert_eq!(o.get("PRETTY_NAME"), Some("Linux Lite 8.2"));
        assert!(check_supported(Some(&o)).is_ok());
        assert_eq!(
            SUPPORTED
                .iter()
                .filter(|(i, v, _)| *i == "ubuntu" && *v == "26")
                .map(|r| r.2)
                .collect::<Vec<_>>(),
            ["Ubuntu 26.04"]
        );
        assert!(!supported_names().contains("Linux Lite"));
        let e = check_supported(Some(&parse(&LINUXLITE82.replace("26.04", "22.04")))).unwrap_err();
        assert!(
            e.starts_with("this is Linux Lite 8.2 (ID=ubuntu, VERSION_ID=22.04)"),
            "{e}"
        );
    }

    /// Voyager 26.04.1's /usr/lib/os-release (/etc/os-release links to it),
    /// from the vendor ISO's casper/filesystem.squashfs (the flatpak
    /// edition).
    const VOYAGER2604: &str = "PRETTY_NAME=\"Voyager 26.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"26.04\"\nVERSION=\"26.04 (Resolute Raccoon)\"\nVERSION_CODENAME=resolute\nID=ubuntu\nID_LIKE=debian\nHOME_URL=\"https://www.ubuntu.com/\"\nSUPPORT_URL=\"https://help.ubuntu.com/\"\nBUG_REPORT_URL=\"https://bugs.launchpad.net/ubuntu/\"\nPRIVACY_POLICY_URL=\"https://www.ubuntu.com/legal/terms-and-policies/privacy-policy\"\nUBUNTU_CODENAME=resolute\nLOGO=ubuntu-logo\n";

    /// Voyager 13.7's /etc/os-release (a regular file; /usr/lib/os-release
    /// is the same without the last two lines), from the vendor ISO's
    /// live/filesystem.squashfs.
    const VOYAGER13: &str = "PRETTY_NAME=\"Voyager 13.7 debian\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=trixie\nDEBIAN_VERSION_FULL=13.7\nID=debian\nHOME_URL=\"https://www.debian.org/\"\nSUPPORT_URL=\"https://www.debian.org/support\"\nBUG_REPORT_URL=\"https://bugs.debian.org/\"\nIMAGE_ID=live\nBUILD_ID=20260516T094204Z\n";

    /// Voyager 26.04.1 and 13.7 are taken by the Ubuntu 26.04 and Debian 13
    /// rows (no row of their own); not at a major that has no row.
    #[test]
    fn voyager() {
        for (text, id, ver, pretty, major, row, other) in [
            (
                VOYAGER2604,
                "ubuntu",
                "26.04",
                "Voyager 26.04.1 LTS",
                "26",
                "Ubuntu 26.04",
                "22.04",
            ),
            (
                VOYAGER13,
                "debian",
                "13",
                "Voyager 13.7 debian",
                "13",
                "Debian 13",
                "11",
            ),
        ] {
            let o = parse(text);
            assert_eq!(o.get("ID"), Some(id));
            assert_eq!(o.get("VERSION_ID"), Some(ver));
            assert_eq!(o.get("PRETTY_NAME"), Some(pretty));
            assert!(check_supported(Some(&o)).is_ok(), "{pretty}");
            assert_eq!(
                SUPPORTED
                    .iter()
                    .filter(|(i, v, _)| *i == id && *v == major)
                    .map(|r| r.2)
                    .collect::<Vec<_>>(),
                [row]
            );
            // VERSION_ID's line only: PRETTY_NAME has the number too.
            let old = text.replace(
                &format!("VERSION_ID=\"{ver}\"\n"),
                &format!("VERSION_ID=\"{other}\"\n"),
            );
            let e = check_supported(Some(&parse(&old))).unwrap_err();
            assert!(
                e.starts_with(&format!("this is {pretty} (ID={id}, VERSION_ID={other})")),
                "{e}"
            );
        }
        assert!(!supported_names().contains("Voyager"));
    }

    /// The installed forky system's /etc/os-release (base-files, Debian
    /// testing; the debian14 rehearsal, docs/design/debian14.md): no
    /// `VERSION_ID`, `VERSION_CODENAME=forky`.  Unstable's is the same file
    /// during forky's cycle.
    pub(crate) const FORKY: &str = "PRETTY_NAME=\"Debian GNU/Linux forky/sid\"\nNAME=\"Debian GNU/Linux\"\nVERSION_CODENAME=forky\nID=debian\nHOME_URL=\"https://www.debian.org/\"\nSUPPORT_URL=\"https://www.debian.org/support\"\nBUG_REPORT_URL=\"https://bugs.debian.org/\"\n";

    /// Debian 14: forky while testing (by its codename, no `VERSION_ID`;
    /// sid in forky's cycle, whose os-release is the same, with it) and
    /// released (`VERSION_ID="14"`, its row); not another release's codename
    /// with no `VERSION_ID`, not an empty one, not a derivative that says
    /// forky.
    #[test]
    fn debian14() {
        let o = parse(FORKY);
        assert_eq!(o.get("ID"), Some("debian"));
        assert_eq!(o.get("VERSION_ID"), None);
        assert_eq!(o.get("VERSION_CODENAME"), Some("forky"));
        // Testing, or sid in forky's cycle: the same os-release, taken alike.
        assert!(check_supported(Some(&o)).is_ok());
        assert!(debian_forky("debian", "", Some("forky")));
        // Released: VERSION_ID 14 (and a point release by its major).
        let released = "PRETTY_NAME=\"Debian GNU/Linux 14 (forky)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"14\"\nVERSION=\"14 (forky)\"\nVERSION_CODENAME=forky\nID=debian\n";
        assert!(check_supported(Some(&parse(released))).is_ok());
        assert!(supported("debian", "14"));
        assert!(supported("debian", "14.1"));
        assert!(supported_names().contains("Debian 12, Debian 14, Devuan 6"));
        // Not by the codename alone where there is a VERSION_ID that isn't
        // a supported one, nor any other codename (or none) without one:
        // a later testing (duke, or sid in its cycle, which says duke too)
        // or an older release's codename with its VERSION_ID gone.
        for (from, to) in [
            ("VERSION_CODENAME=forky\n", "VERSION_CODENAME=duke\n"),
            ("VERSION_CODENAME=forky\n", "VERSION_CODENAME=trixie\n"),
            ("VERSION_CODENAME=forky\n", "VERSION_CODENAME=\n"),
            ("VERSION_CODENAME=forky\n", ""),
            ("VERSION_CODENAME=forky\n", "VERSION_CODENAME=forky\nVERSION_ID=\"15\"\n"),
            ("ID=debian\n", "ID=devuan\nID_LIKE=debian\n"),
            ("ID=debian\n", "ID=forky-remix\nID_LIKE=debian\n"),
        ] {
            let e = check_supported(Some(&parse(&FORKY.replace(from, to)))).unwrap_err();
            assert!(
                e.starts_with("this is Debian GNU/Linux forky/sid (ID=")
                    && e.contains(", Debian 14, "),
                "{to}: {e}"
            );
        }
        assert!(!debian_forky("debian", "14", Some("forky")));
        assert!(!debian_forky("debian", "", None));
        assert!(!debian_forky("devuan", "", Some("forky")));
    }

    /// The chimera guest's /etc/os-release (snapshot 20261103): ID quoted,
    /// and no `VERSION_ID` line.
    const CHIMERA: &str = "NAME=\"Chimera\"\nID=\"chimera\"\nPRETTY_NAME=\"Chimera Linux\"\n";

    #[test]
    fn chimera() {
        let o = parse(CHIMERA);
        assert_eq!(o.get("ID"), Some("chimera"));
        assert_eq!(o.get("NAME"), Some("Chimera"));
        assert_eq!(o.get("PRETTY_NAME"), Some("Chimera Linux"));
        assert_eq!(o.get("VERSION_ID"), None);
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("chimera", ""));
        assert!(supported("chimera", "20261103"));
        assert!(supported_names().contains("Chimera Linux"));
        // Not by its likeness: another musl/apk system isn't Chimera.
        assert!(
            check_supported(Some(&parse("ID=\"chimera-ish\"\nID_LIKE=\"chimera\"\n"))).is_err()
        );
    }

    /// deepin 25's os-release as its installer leaves it
    /// (docs/design/deepin.md).
    pub(crate) const DEEPIN: &str = "PRETTY_NAME=\"Deepin 25\"\nNAME=\"Deepin\"\nVERSION_CODENAME=crimson\nID=deepin\nHOME_URL=\"https://www.deepin.org/\"\nBUG_REPORT_URL=\"https://bbs.deepin.org\"\nVERSION_ID=\"25\"\nVERSION=\"25\"\n";

    #[test]
    fn deepin() {
        let o = parse(DEEPIN);
        assert!(check_supported(Some(&o)).is_ok());
        assert!(crate::deepin::is_deepin(Some(&o)));
        assert!(supported_names().ends_with("or deepin 25"));
        // By the major; not 23 (no immutable system), nor UOS or another
        // system by its likeness.
        assert!(check_supported(Some(&parse("ID=deepin\nVERSION_ID=\"25.1\"\n"))).is_ok());
        for t in [
            "ID=deepin\nVERSION_ID=\"23\"\n",
            "ID=Deepin\nVERSION_ID=\"20.9\"\n",
            "ID=uos\nID_LIKE=deepin\nVERSION_ID=\"25\"\n",
        ] {
            assert!(check_supported(Some(&parse(t))).is_err(), "{t}");
        }
    }

    /// Nitrux 7.0.0's os-release (its ISO's squashfs and run 7's installed
    /// system alike; docs/design/nitrux.md).
    #[test]
    fn nitrux() {
        let o = parse(crate::scenarios::nitrux::OS_RELEASE);
        assert!(check_supported(Some(&o)).is_ok());
        assert!(crate::nitrux::is_nitrux(Some(&o)));
        assert!(supported_names().contains("Nitrux 7"));
        // By the major (decision 1); not 6, nor another system by its likeness.
        assert!(check_supported(Some(&parse("ID=nitrux\nVERSION_ID=\"7.1.0\"\n"))).is_ok());
        for t in [
            "ID=nitrux\nVERSION_ID=\"6.0.0\"\n",
            "ID=nitrux\nVERSION_ID=\"8.0.0\"\n",
            "ID=debian\nID_LIKE=nitrux\nVERSION_ID=\"7\"\n",
        ] {
            assert!(check_supported(Some(&parse(t))).is_err(), "{t}");
        }
    }

    /// KaOS 2026.11's os-release as its filesystem package writes it: no
    /// `VERSION_ID`, no `ID_LIKE` (docs/design/kaos.md; the installed
    /// system's own copy not read yet).
    const KAOS: &str = "NAME=\"KaOS\"\nPRETTY_NAME=\"KaOS\"\nID=kaos\nBUILD_ID=rolling\nANSI_COLOR=\"1;34\"\nHOME_URL=\"https://kaosx.us/\"\nLOGO=kaos\n";

    #[test]
    fn kaos() {
        let o = parse(KAOS);
        assert_eq!(o.get("ID"), Some("kaos"));
        assert_eq!(o.get("VERSION_ID"), None);
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("kaos", ""));
        assert!(supported("kaos", "2026.11"));
        assert!(supported_names().contains("Omarchy, KaOS, EndeavourOS"));
        // Not by its likeness.
        assert!(check_supported(Some(&parse("ID=kaos-ish\nID_LIKE=kaos\n"))).is_err());
    }

    /// Obarun's /usr/lib/os-release (/etc/os-release links to it), as the
    /// rehearsal's installed system has it (docs/design/obarun.md, run 2):
    /// `BUILD_ID=rolling`, no `VERSION_ID`, `ID_LIKE=arch` last.
    const OBARUN: &str = "NAME=\"Obarun Linux\"\nPRETTY_NAME=\"Obarun Linux\"\nID=obarun\nBUILD_ID=rolling\nANSI_COLOR=\"38;2;23;147;209\"\nHOME_URL=\"https://web.obarun.org/\"\nDOCUMENTATION_URL=\"https://wiki.obarun.org/\"\nSUPPORT_URL=\"https://forum.obarun.org/\"\nBUG_REPORT_URL=\"https://git.obarun.org/groups/pkg/-/issues\"\nID_LIKE=arch\n";

    #[test]
    fn obarun() {
        let o = parse(OBARUN);
        assert_eq!(o.get("ID"), Some("obarun"));
        assert_eq!(o.get("ID_LIKE"), Some("arch"));
        assert_eq!(o.get("VERSION_ID"), None);
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("obarun", ""));
        assert!(supported("obarun", "2026.12.01"));
        assert!(supported_names().contains("BigLinux, Obarun Linux, Garuda Linux"));
        // Not by its likeness: another ID_LIKE=arch system (Hyperbola,
        // Parabola, an unknown one) isn't Obarun, nor one like Obarun.
        for t in [
            "NAME=\"Hyperbola\"\nID=hyperbola\nID_LIKE=arch\nBUILD_ID=rolling\n",
            "ID=parabola\nID_LIKE=arch\n",
            "ID=obarun-ish\nID_LIKE=\"obarun arch\"\nBUILD_ID=rolling\n",
        ] {
            assert!(check_supported(Some(&parse(t))).is_err(), "{t}");
        }
    }

    /// `MidnightBSD`'s /etc/os-release as its rc.d/os-release writes it (the
    /// `midnightbsd41` guest's, read 2026-12-26; docs/design/midnightbsd.md).
    pub(crate) const MIDNIGHTBSD: &str = "NAME=MidnightBSD\nVERSION=4.1.0\nVERSION_ID=4.1.0\nID=midnightbsd\nANSI_COLOR=\"0;31\"\nPRETTY_NAME=\"MidnightBSD 4.1.0\"\nCPE_NAME=cpe:/o:midnightbsd:midnightbsd:4.1.0\nHOME_URL=https://www.MidnightBSD.org/\nBUG_REPORT_URL=https://bugreport.MidnightBSD.org/\n";

    /// Every `MidnightBSD` 4, not 3 or 5, whose base is another.
    #[test]
    fn midnightbsd() {
        let o = parse(MIDNIGHTBSD);
        assert_eq!(o.get("ID"), Some("midnightbsd"));
        assert_eq!(o.get("VERSION_ID"), Some("4.1.0"));
        assert_eq!(o.get("ID_LIKE"), None);
        assert_eq!(o.get("PRETTY_NAME"), Some("MidnightBSD 4.1.0"));
        assert!(check_supported(Some(&o)).is_ok());
        for v in ["4", "4.0.5", "4.1.0"] {
            assert!(supported("midnightbsd", v), "{v}");
        }
        for v in ["", "3.2.4", "5.0", "40.1"] {
            assert!(!supported("midnightbsd", v), "{v}");
            let t = MIDNIGHTBSD.replace("VERSION_ID=4.1.0", &format!("VERSION_ID={v}"));
            assert!(check_supported(Some(&parse(&t))).is_err(), "{v}");
        }
        assert!(supported_names().contains("GhostBSD 26, MidnightBSD 4, NetBSD 11"));
    }

    /// openmamba's /usr/lib/os-release (/etc/os-release links to it), as
    /// `openmamba-livecd-en-snapshot-20261210.x86_64.iso`'s squashfs has it
    /// (read 2026-12-15): `VERSION_ID` the snapshot's month, no `ID_LIKE`
    /// (docs/design/openmamba.md).
    pub(crate) const OPENMAMBA: &str = "NAME=openmamba\nVERSION=\"2026.11 (rolling)\"\nID=openmamba\nVERSION_ID=\"2026.11\"\nPRETTY_NAME=\"openmamba Linux 2026.11 for x86_64 (rolling)\"\nANSI_COLOR=\"0;32\"\nCPE_NAME=\"cpe:/o:openmamba:openmamba:2026.11\"\nHOME_URL=\"https://openmamba.org/\"\nBUG_REPORT_URL=\"https://forum.openmamba.org/\"\nOPENMAMBA_MILESTONE=\"rolling\"\nOPENMAMBA_CODENAME=\"rolling\"\nOPENMAMBA_FORUM_URL=\"https://forum.openmamba.org/\"\nOPENMAMBA_GIT_URL=\"https://git.openmamba.org/openmamba\"\n";

    #[test]
    fn openmamba() {
        let o = parse(OPENMAMBA);
        assert_eq!(o.get("ID"), Some("openmamba"));
        assert_eq!(o.get("VERSION_ID"), Some("2026.11"));
        assert_eq!(o.get("ID_LIKE"), None);
        assert_eq!(o.get("OPENMAMBA_MILESTONE"), Some("rolling"));
        assert!(check_supported(Some(&o)).is_ok());
        // Rolling: every snapshot's VERSION_ID, and none (the row; the
        // milestone is check_supported's, below).
        for v in ["2026.11", "2026.12", "2027.01", ""] {
            assert!(supported("openmamba", v), "{v}");
        }
        assert!(supported_names().contains("Qubes OS 4.3, openmamba, Omarchy"));
        // Not by its likeness.
        assert!(check_supported(Some(&parse("ID=openmamba-ish\nID_LIKE=openmamba\nVERSION_ID=2026.11\n"))).is_err());
        // The rolling distribution only (OPENMAMBA_MILESTONE): not a fixed
        // release's milestone, nor an os-release that names none.
        assert!(check_supported(Some(&parse("ID=openmamba\nVERSION_ID=2026.12\nOPENMAMBA_MILESTONE=rolling\n"))).is_ok());
        let e = check_supported(Some(&parse(&OPENMAMBA.replace("OPENMAMBA_MILESTONE=\"rolling\"", "OPENMAMBA_MILESTONE=\"2.5\"")))).unwrap_err();
        assert!(e.contains("OPENMAMBA_MILESTONE=2.5") && e.contains("only openmamba's rolling distribution"), "{e}");
        let e = check_supported(Some(&parse(&OPENMAMBA.replace("OPENMAMBA_MILESTONE=\"rolling\"\n", "")))).unwrap_err();
        assert!(e.contains(", no OPENMAMBA_MILESTONE)") && e.contains("only openmamba's rolling distribution"), "{e}");
    }

    /// Peppermint OS's Devuan edition, /usr/lib/os-release as
    /// `peppermint_devuan-amd64.iso`'s live.squashfs has it (built
    /// 2026-07-09, read 2026-12-12; /etc/os-release links to it): no
    /// `VERSION_ID`, no `ID_LIKE` (docs/design/peppermint.md).
    pub(crate) const PEPPERMINT_DEVUAN: &str = "PRETTY_NAME=\"PeppermintOS Devuan\"\nNAME=\"Peppermint\"\nID=\"peppermint\"\nVERSION_CODENAME=\"excalibur\"\nHOME_URL=\"https://peppermintos.com\"\nSUPPORT_URL=\"https://sourceforge.net/projects/peppermintos/\"\nBUG_REPORT_URL=\"https://sourceforge.net/p/peppermintos/pil/\"\n";
    /// The Debian edition's, from `peppermint_debian-amd64.iso` (built
    /// 2026-12-05): the same but for the name and the codename.
    const PEPPERMINT_DEBIAN: &str = "PRETTY_NAME=\"PeppermintOS Debian\"\nNAME=\"Peppermint\"\nID=\"peppermint\"\nVERSION_CODENAME=\"trixie\"\nHOME_URL=\"https://peppermintos.com\"\nSUPPORT_URL=\"https://sourceforge.net/projects/peppermintos/\"\nBUG_REPORT_URL=\"https://sourceforge.net/p/peppermintos/pil/\"\n";

    #[test]
    fn peppermint() {
        let o = parse(PEPPERMINT_DEVUAN);
        assert_eq!(o.get("ID"), Some("peppermint"));
        assert_eq!(o.get("VERSION_CODENAME"), Some("excalibur"));
        assert_eq!(o.get("VERSION_ID"), None);
        assert_eq!(o.get("ID_LIKE"), None);
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("peppermint", ""));
        assert!(peppermint_codename_ok("peppermint", Some("excalibur")));
        assert!(supported_names().contains("Devuan 6, Peppermint OS (Devuan excalibur), Pop!_OS"));
        // The Debian edition: refused by its codename, and said so.
        let e = check_supported(Some(&parse(PEPPERMINT_DEBIAN))).unwrap_err();
        assert!(
            e.contains("PeppermintOS Debian (ID=peppermint, VERSION_CODENAME=trixie)")
                && e.contains("only Peppermint OS's Devuan edition (VERSION_CODENAME=excalibur)"),
            "{e}"
        );
        assert!(!peppermint_codename_ok("peppermint", Some("trixie")));
        // No codename at all, or another one: not claimed.
        for t in [
            "ID=peppermint\n",
            "ID=peppermint\nVERSION_CODENAME=\"\"\n",
            "ID=peppermint\nVERSION_CODENAME=freia\n",
            "ID=peppermint\nVERSION_CODENAME=bookworm\n",
        ] {
            assert!(check_supported(Some(&parse(t))).is_err(), "{t}");
        }
        // A VERSION_ID it starts writing is checked before it's claimed.
        let e = check_supported(Some(&parse(&format!(
            "{PEPPERMINT_DEVUAN}VERSION_ID=\"2027\"\n"
        ))))
        .unwrap_err();
        assert!(e.contains("(ID=peppermint, VERSION_ID=2027)"), "{e}");
        // Not by its likeness, nor its base: the codename check is
        // Peppermint's only, and Devuan stays as it was.
        assert!(
            check_supported(Some(&parse(
                "ID=peppermint-ish\nID_LIKE=peppermint\nVERSION_CODENAME=excalibur\n"
            )))
            .is_err()
        );
        assert!(check_supported(Some(&parse("ID=devuan\nVERSION_CODENAME=excalibur\n"))).is_err());
        assert!(
            check_supported(Some(&parse(
                "ID=devuan\nVERSION_ID=6\nVERSION_CODENAME=excalibur\n"
            )))
            .is_ok()
        );
        for id in ["debian", "devuan", "kaos", "chimera"] {
            assert!(peppermint_codename_ok(id, None) && peppermint_codename_ok(id, Some("trixie")));
        }
    }

    /// The gentoo guest's /etc/os-release (baselayout 2.18), the same as the
    /// Thinkpad's: single quotes, `VERSION_ID` baselayout's, no `ID_LIKE`.
    const GENTOO: &str = "NAME='Gentoo'\nID='gentoo'\nPRETTY_NAME='Gentoo Linux'\nVERSION='2.18'\nVERSION_ID='2.18'\nHOME_URL='https://www.gentoo.org/'\nSUPPORT_URL='https://www.gentoo.org/support/'\nBUG_REPORT_URL='https://bugs.gentoo.org/'\nANSI_COLOR='1;32'\n";

    #[test]
    fn gentoo() {
        let o = parse(GENTOO);
        assert_eq!(o.get("ID"), Some("gentoo"));
        assert_eq!(o.get("NAME"), Some("Gentoo"));
        assert_eq!(o.get("PRETTY_NAME"), Some("Gentoo Linux"));
        assert_eq!(o.get("VERSION_ID"), Some("2.18"));
        assert_eq!(o.get("ANSI_COLOR"), Some("1;32"));
        assert_eq!(o.get("ID_LIKE"), None);
        assert!(check_supported(Some(&o)).is_ok());
        // Any baselayout: it isn't a release.
        assert!(supported("gentoo", "2.17"));
        assert!(supported("gentoo", ""));
        assert!(SUPPORTED.iter().any(|s| s.2 == "Gentoo Linux"));
        // Not by its likeness: Funtoo and Calculate say ID_LIKE=gentoo.
        for t in [
            "ID=funtoo\nID_LIKE=gentoo\nVERSION_ID=2.4\n",
            "ID=calculate\nID_LIKE=gentoo\nVERSION_ID=\"25\"\nPRETTY_NAME=\"Calculate Linux 25\"\n",
        ] {
            let e = check_supported(Some(&parse(t))).unwrap_err();
            assert!(e.contains("Gentoo Linux"), "{e}");
        }
    }

    /// Fedora Kinoite 45's /usr/lib/os-release, as read on 2026-12-26 (docs/design/bazzite45-aurora.md, P1).
    pub(crate) const KINOITE45: &str = r#"NAME="Fedora Linux"
VERSION="45.20261226.0 (Kinoite)"
RELEASE_TYPE=stable
ID=fedora
VERSION_ID=45
VERSION_CODENAME=""
PRETTY_NAME="Fedora Linux 45.20261226.0 (Kinoite)"
ANSI_COLOR="0;38;2;60;110;180"
LOGO=fedora-logo-icon
CPE_NAME="cpe:/o:fedoraproject:fedora:45"
DEFAULT_HOSTNAME="fedora"
HOME_URL="https://kinoite.fedoraproject.org"
DOCUMENTATION_URL="https://docs.fedoraproject.org/en-US/fedora-kinoite/"
SUPPORT_URL="https://ask.fedoraproject.org/"
BUG_REPORT_URL="https://pagure.io/fedora-kde/SIG/issues"
REDHAT_BUGZILLA_PRODUCT="Fedora"
REDHAT_BUGZILLA_PRODUCT_VERSION=45
REDHAT_SUPPORT_PRODUCT="Fedora"
REDHAT_SUPPORT_PRODUCT_VERSION=45
SUPPORT_END=2027-12-08
VARIANT="Kinoite"
VARIANT_ID=kinoite
OSTREE_VERSION='45.20261226.0'
"#;

    /// Bazzite 45's, as read then.
    pub(crate) const BAZZITE45: &str = r#"NAME="Bazzite"
VERSION="45.20261221 (Kinoite)"
RELEASE_TYPE=stable
ID=bazzite
ID_LIKE="fedora"
VERSION_ID=45
VERSION_CODENAME="Kinoite"
PRETTY_NAME="Bazzite"
ANSI_COLOR="0;38;2;138;43;226"
LOGO=bazzite-logo
CPE_NAME="cpe:/o:universal-blue:bazzite:45"
DEFAULT_HOSTNAME="bazzite"
HOME_URL="https://bazzite.gg"
DOCUMENTATION_URL="https://docs.bazzite.gg"
SUPPORT_URL="https://discord.bazzite.gg"
BUG_REPORT_URL="https://github.com/ublue-os/bazzite/issues/"
SUPPORT_END=2027-12-08
VARIANT="KDE"
VARIANT_ID=bazzite
OSTREE_VERSION='45.20261221'
BUILD_ID="Stable (F45.20261221)"
BOOTLOADER_NAME="Bazzite Stable (F45.20261221)"
IMAGE_ID="bazzite-45.20261221"
"#;

    /// Aurora 45's, as read then: the same on ostree and on bootc's composefs
    /// backend, and with no VARIANT.
    pub(crate) const AURORA45: &str = r#"NAME="Aurora"
VERSION="45.20261222.1"
RELEASE_TYPE=stable
ID=aurora
ID_LIKE="fedora"
VERSION_ID=45
VERSION_CODENAME="Stargazer"
PRETTY_NAME="Aurora (Version: 45.20261222.1)"
ANSI_COLOR="0;38;2;60;110;180"
LOGO=fedora-logo-icon
CPE_NAME="cpe:/o:universal-blue:aurora:45"
DEFAULT_HOSTNAME="aurora"
HOME_URL="https://getaurora.dev/"
DOCUMENTATION_URL="https://docs.getaurora.dev"
SUPPORT_URL="https://github.com/ublue-os/aurora/issues/"
BUG_REPORT_URL="https://github.com/ublue-os/aurora/issues/"
SUPPORT_END=2027-12-08
OSTREE_VERSION='45.20261222.1'
BUILD_ID="34ca6d5"
IMAGE_ID="aurora"
IMAGE_VERSION="45.20261222.1"
"#;

    /// The Thinkpad's /usr/lib/os-release (Bazzite 44.20261012), kinoite44's
    /// (Fedora Kinoite 44.20261111.0), and the three of 45.
    #[test]
    fn bazzite_and_kinoite() {
        let ok = |t: &str| check_supported(Some(&parse(t)));
        let b44 = "NAME=\"Bazzite\"\nVERSION=\"44.20261012.0 (Kinoite)\"\nID=bazzite\nID_LIKE=\"fedora\"\nVERSION_ID=44\nVARIANT_ID=bazzite\nPRETTY_NAME=\"Bazzite 44 (FROM Fedora Kinoite)\"\nOSTREE_VERSION='44.20261012.0'\n";
        let b = parse(b44);
        assert_eq!(b.get("ID"), Some("bazzite"));
        assert_eq!(b.get("OSTREE_VERSION"), Some("44.20261012.0"));
        assert_eq!(ok(b44), Ok(()));
        assert_eq!(ok(BAZZITE45), Ok(()));
        assert!(supported_names().contains("Bazzite 44, Bazzite 45, Aurora 45"));
        // Not the next Fedora major until a guest or a run shows it.
        let as46 = |t: &str| t.replace("VERSION_ID=45", "VERSION_ID=46");
        let e = ok(&as46(BAZZITE45)).unwrap_err();
        assert!(
            e.starts_with(
                "this is Bazzite (ID=bazzite, VERSION_ID=46), and bko-holt dump supports only "
            ),
            "{e}"
        );

        // Aurora by its own ID, at 45 only.
        let a = parse(AURORA45);
        assert_eq!(a.get("ID"), Some("aurora"));
        assert_eq!(a.get("VARIANT_ID"), None);
        assert_eq!(ok(AURORA45), Ok(()));
        assert!(ok(&as46(AURORA45)).is_err());
        assert!(ok(&AURORA45.replace("VERSION_ID=45", "VERSION_ID=44")).is_err());
        // Bluefin is neither, and ID_LIKE=fedora doesn't let it in.
        for v in ["44", "45"] {
            let t = format!("ID=bluefin\nID_LIKE=fedora\nVERSION_ID={v}\n");
            assert!(ok(&t).is_err(), "{v}");
        }

        // Fedora's own atomic desktops, by their OSTREE_VERSION.
        let k44 = "NAME=\"Fedora Linux\"\nVERSION=\"44.20261111.0 (Kinoite)\"\nID=fedora\nVERSION_ID=44\nVARIANT_ID=kinoite\nOSTREE_VERSION='44.20261111.0'\n";
        assert_eq!(ok(k44), Ok(()));
        assert_eq!(ok(KINOITE45), Ok(()));
        let silverblue = KINOITE45
            .replace("Kinoite", "Silverblue")
            .replace("kinoite", "silverblue");
        assert_eq!(ok(&silverblue), Ok(()));
        assert!(
            ok(&as46(KINOITE45))
                .unwrap_err()
                .contains("atomic desktops (Silverblue, Kinoite) at 44 and 45 only")
        );
        // Each of those releases has its Fedora row too.
        for v in FEDORA_ATOMIC {
            assert!(supported("fedora", v), "{v}");
        }
    }

    /// The Thinkpad's /etc/os-release, Fedora 45 Workstation (`BackShot1`,
    /// 2026-11-20).
    const FEDORA45: &str = "NAME=\"Fedora Linux\"\nVERSION=\"45 (Workstation Edition)\"\nRELEASE_TYPE=stable\nID=fedora\nVERSION_ID=45\nVERSION_CODENAME=\"\"\nPRETTY_NAME=\"Fedora Linux 45 (Workstation Edition)\"\nANSI_COLOR=\"0;38;2;60;110;180\"\nLOGO=fedora-logo-icon\nCPE_NAME=\"cpe:/o:fedoraproject:fedora:45\"\nDEFAULT_HOSTNAME=\"fedora\"\nHOME_URL=\"https://fedoraproject.org/\"\nDOCUMENTATION_URL=\"https://docs.fedoraproject.org/en-US/fedora/f45/\"\nSUPPORT_URL=\"https://ask.fedoraproject.org/\"\nBUG_REPORT_URL=\"https://bugzilla.redhat.com/\"\nREDHAT_BUGZILLA_PRODUCT=\"Fedora\"\nREDHAT_BUGZILLA_PRODUCT_VERSION=45\nREDHAT_SUPPORT_PRODUCT=\"Fedora\"\nREDHAT_SUPPORT_PRODUCT_VERSION=45\nSUPPORT_END=2027-11-24\nVARIANT=\"Workstation Edition\"\nVARIANT_ID=workstation\n";

    #[test]
    fn fedora45() {
        let o = parse(FEDORA45);
        assert_eq!(o.get("ID"), Some("fedora"));
        assert_eq!(o.get("VERSION_ID"), Some("45"));
        assert_eq!(o.get("VERSION_CODENAME"), Some(""));
        assert_eq!(o.get("VARIANT_ID"), Some("workstation"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("fedora", "45"));
        assert!(
            supported_names()
                .contains("Fedora 44, Fedora 45, Ultramarine 45, Nobara 44, Alpine Linux 3")
        );
    }

    /// An Ultramarine 45 /usr/lib/os-release: ID, VERSION_ID,
    /// VERSION_CODENAME and PRETTY_NAME as the dump of the system installed
    /// on g3 has them (BackShot1 run ultramarine-45-20261214-183514), NAME
    /// and VERSION as its BLS entries' titles, ID_LIKE as
    /// docs/design/ultramarine.md records it; the other fields in Fedora's
    /// shape, not copied from an installed system.
    const ULTRAMARINE45: &str = "NAME=\"Ultramarine\"\nVERSION=\"45 (Cyberdyne)\"\nID=ultramarine\nID_LIKE=fedora\nVERSION_ID=45\nVERSION_CODENAME=\"cyberdyne\"\nPLATFORM_ID=\"platform:f45\"\nPRETTY_NAME=\"Ultramarine 45\"\nANSI_COLOR=\"0;38;2;60;110;180\"\nLOGO=fedora-logo-icon\nCPE_NAME=\"cpe:/o:fyralabs:ultramarine:45\"\nDEFAULT_HOSTNAME=\"ultramarine\"\nHOME_URL=\"https://ultramarine-linux.org/\"\nSUPPORT_URL=\"https://ultramarine-linux.org/community\"\nBUG_REPORT_URL=\"https://github.com/Ultramarine-Linux/issues/issues\"\nVARIANT=\"KDE Plasma Edition\"\nVARIANT_ID=kde\n";

    #[test]
    fn ultramarine45() {
        let o = parse(ULTRAMARINE45);
        assert_eq!(o.get("ID"), Some("ultramarine"));
        assert_eq!(o.get("VERSION_ID"), Some("45"));
        assert_eq!(o.get("ID_LIKE"), Some("fedora"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("ultramarine", "45"));
        assert!(supported_names().contains("Fedora 45, Ultramarine 45, Nobara 44, Alpine Linux 3"));
        // Not the next release until a run shows it; and ID_LIKE=fedora
        // doesn't make it Fedora 44's.
        assert!(check_supported(Some(&parse(&ULTRAMARINE45.replace("45", "46")))).is_err());
        let u44 = parse("ID=ultramarine\nID_LIKE=fedora\nVERSION_ID=44\n");
        assert!(check_supported(Some(&u44)).is_err());
        // An atomic edition isn't the Anaconda install's row.
        let atomic = format!("{ULTRAMARINE45}OSTREE_VERSION='45.20261201.0'\n");
        assert!(
            check_supported(Some(&parse(&atomic)))
                .unwrap_err()
                .contains("not its atomic editions")
        );
    }

    /// A Nobara 44 /etc/os-release: ID, VERSION_ID and ID_LIKE as
    /// docs/design/nobara.md read them from the ISO's root file system; the
    /// other fields in Fedora's shape, not copied from an installed system.
    const NOBARA44: &str = "NAME=\"Nobara Linux\"\nVERSION=\"44 (KDE Plasma Desktop Edition)\"\nID=nobara\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=44\nPLATFORM_ID=\"platform:f44\"\nPRETTY_NAME=\"Nobara Linux 44 (KDE Plasma Desktop Edition)\"\nANSI_COLOR=\"0;38;2;60;110;180\"\nLOGO=nobara-logo-icon\nCPE_NAME=\"cpe:/o:nobaraproject:nobara:44\"\nDEFAULT_HOSTNAME=\"nobara\"\nHOME_URL=\"https://nobaraproject.org/\"\nVARIANT=\"KDE Plasma Desktop Edition\"\nVARIANT_ID=kde\n";

    #[test]
    fn nobara44() {
        let o = parse(NOBARA44);
        assert_eq!(o.get("ID"), Some("nobara"));
        assert_eq!(o.get("VERSION_ID"), Some("44"));
        assert_eq!(o.get("ID_LIKE"), Some("rhel centos fedora"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("nobara", "44"));
        assert!(supported_names().contains("Ultramarine 45, Nobara 44, Alpine Linux 3"));
        // Not the next release until a run shows it; and ID_LIKE naming
        // fedora doesn't make another ID Fedora 44's.
        assert!(check_supported(Some(&parse(&NOBARA44.replace("44", "45")))).is_err());
        assert!(
            check_supported(Some(&parse(
                "ID=nobaraish\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=44\n"
            )))
            .is_err()
        );
    }

    /// `PikaOS` 4's /etc/os-release (its base-files' source).
    const PIKA: &str = "PRETTY_NAME=\"PikaOS 4\"\nNAME=\"PikaOS\"\nVERSION_ID=\"4\"\nVERSION=\"4\"\nVERSION_CODENAME=nest\nID=pika\nID_LIKE=debian\nDEBIAN_CODENAME=sid\n";

    #[test]
    fn pikaos() {
        let o = parse(PIKA);
        assert_eq!(o.get("ID"), Some("pika"));
        assert_eq!(o.get("ID_LIKE"), Some("debian"));
        assert_eq!(o.get("VERSION_CODENAME"), Some("nest"));
        assert_eq!(o.get("DEBIAN_CODENAME"), Some("sid"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported_names().contains("Bazzite 44, Bazzite 45, Aurora 45, PikaOS 4"));
        // Not PikaOS 5 until a guest shows it, nor PikaOS 3 (Ubuntu-based).
        let e = check_supported(Some(&parse(&PIKA.replace("\"4\"", "\"5\"")))).unwrap_err();
        assert!(
            e.contains("(ID=pika, VERSION_ID=5)") && e.contains("Aurora 45, PikaOS 4,"),
            "{e}"
        );
        assert!(check_supported(Some(&parse(&PIKA.replace("\"4\"", "\"3\"")))).is_err());
        // Another ID_LIKE=debian system on sid isn't PikaOS, nor is a
        // derivative that claims its VERSION_ID.
        assert!(
            check_supported(Some(&parse(
                "PRETTY_NAME=\"Siduction\"\nID=siduction\nID_LIKE=debian\nVERSION_ID=\"4\"\n"
            )))
            .is_err()
        );
        assert!(
            check_supported(Some(&parse(
                "ID=pika-ish\nID_LIKE=\"pika debian\"\nVERSION_ID=\"4\"\n"
            )))
            .is_err()
        );
    }

    /// elementary OS 8.1's /etc/os-release (the elementary8 guest, built from
    /// elementaryos-8.1-stable-amd64.20260219.iso; `UBUNTU_CODENAME` is there
    /// twice).
    const ELEMENTARY: &str = "PRETTY_NAME=\"elementary OS 8\"\nNAME=\"elementary OS\"\nVERSION_ID=\"8\"\nVERSION=\"8.1\"\nVERSION_CODENAME=circe\nID=elementary\nID_LIKE=\"ubuntu debian\"\nUBUNTU_CODENAME=noble\nUBUNTU_VERSION_ID=\"24.04\"\nUBUNTU_CODENAME=noble\n";

    #[test]
    fn elementary() {
        let o = parse(ELEMENTARY);
        assert_eq!(o.get("ID"), Some("elementary"));
        assert_eq!(o.get("ID_LIKE"), Some("ubuntu debian"));
        assert_eq!(o.get("VERSION_ID"), Some("8"));
        assert_eq!(o.get("VERSION"), Some("8.1"));
        assert_eq!(o.get("VERSION_CODENAME"), Some("circe"));
        assert_eq!(o.get("UBUNTU_CODENAME"), Some("noble"));
        assert_eq!(o.get("PRETTY_NAME"), Some("elementary OS 8"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("elementary", "8.1"));
        assert!(supported_names().contains("KDE neon, elementary OS 8, TUXEDO OS 24.04, Arch Linux"));
        // Not 7 (Ubuntu 22.04's stack), nor a 9 until a guest shows it.
        let e = check_supported(Some(&parse(
            &ELEMENTARY
                .replace("VERSION_ID=\"8\"", "VERSION_ID=\"7\"")
                .replace("elementary OS 8\"", "elementary OS 7\""),
        )))
        .unwrap_err();
        assert!(
            e.contains("this is elementary OS 7 (ID=elementary, VERSION_ID=7)")
                && e.contains("elementary OS 8,"),
            "{e}"
        );
        assert!(
            check_supported(Some(&parse(
                &ELEMENTARY.replace("VERSION_ID=\"8\"", "VERSION_ID=\"9\"")
            )))
            .is_err()
        );
        // Not by its likeness: Ubuntu 24.04 is supported as ubuntu, but
        // another ID_LIKE="ubuntu debian" system claiming VERSION_ID 8 isn't.
        assert!(check_supported(Some(&parse("ID=elementary-remix\nID_LIKE=\"elementary ubuntu debian\"\nVERSION_ID=\"8\"\nUBUNTU_CODENAME=noble\n"))).is_err());
    }

    /// Linux Mint 27's /usr/lib/os-release, base-files 14ubuntu6mint27.0.2
    /// as linuxmint-27-xfce-64bit.iso's pool and squashfs have it
    /// (docs/design/mint27.md).
    pub(crate) const MINT27: &str = "NAME=\"Linux Mint\"\nVERSION=\"27 (Adrien)\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\nPRETTY_NAME=\"Linux Mint 27\"\nVERSION_ID=\"27\"\nHOME_URL=\"https://www.linuxmint.com/\"\nSUPPORT_URL=\"https://forums.linuxmint.com/\"\nBUG_REPORT_URL=\"http://linuxmint-troubleshooting-guide.readthedocs.io/en/latest/\"\nPRIVACY_POLICY_URL=\"https://www.linuxmint.com/\"\nVERSION_CODENAME=adrien\nUBUNTU_CODENAME=resolute\nLOGO=ubuntu-logo\n";

    /// Linux Mint 27 by its own row, and its point releases by the major;
    /// not the Mint releases between 22 and 27 nor after it (LMDE, by the
    /// same ID, has a row of its own: `lmde7`), and not another system by
    /// its `ID_LIKE`.
    #[test]
    fn mint27() {
        let o = parse(MINT27);
        assert_eq!(o.get("ID"), Some("linuxmint"));
        assert_eq!(o.get("ID_LIKE"), Some("ubuntu debian"));
        assert_eq!(o.get("VERSION_ID"), Some("27"));
        assert_eq!(o.get("VERSION_CODENAME"), Some("adrien"));
        assert_eq!(o.get("UBUNTU_CODENAME"), Some("resolute"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("linuxmint", "27.1"));
        assert!(supported_names().contains("Linux Mint 22, Linux Mint 27, "));
        for v in ["21", "23", "26", "28"] {
            let e = check_supported(Some(&parse(
                &MINT27.replace("VERSION_ID=\"27\"", &format!("VERSION_ID=\"{v}\"")),
            )))
            .unwrap_err();
            assert!(
                e.contains(&format!("this is Linux Mint 27 (ID=linuxmint, VERSION_ID={v})")),
                "{e}"
            );
        }
        assert!(check_supported(Some(&parse("ID=mint-remix\nID_LIKE=\"linuxmint ubuntu debian\"\nVERSION_ID=\"27\"\nUBUNTU_CODENAME=resolute\n"))).is_err());
    }

    /// LMDE 7's /usr/lib/os-release, as its ISO's squashfs has it
    /// (docs/design/lmde.md).
    pub(crate) const LMDE7: &str = "PRETTY_NAME=\"LMDE 7 (gigi)\"\nNAME=\"LMDE\"\nVERSION_ID=\"7\"\nVERSION=\"7 (gigi)\"\nVERSION_CODENAME=gigi\nID=linuxmint\nHOME_URL=\"https://www.linuxmint.com/\"\nSUPPORT_URL=\"https://forums.linuxmint.com/\"\nBUG_REPORT_URL=\"http://linuxmint-troubleshooting-guide.readthedocs.io/en/latest/\"\nPRIVACY_POLICY_URL=\"https://www.linuxmint.com/\"\nID_LIKE=debian\nDEBIAN_CODENAME=trixie\nDEBIAN_VERSION_FULL=13.0\n";

    /// LMDE 7 by its own row, under its own name; not LMDE 6 nor 8, and not
    /// by its `ID_LIKE` or `DEBIAN_CODENAME`.  LMDE's numbers are told from
    /// the Ubuntu-based Mint's.
    #[test]
    fn lmde7() {
        let o = parse(LMDE7);
        assert_eq!(o.get("ID"), Some("linuxmint"));
        assert_eq!(o.get("ID_LIKE"), Some("debian"));
        assert_eq!(o.get("VERSION_ID"), Some("7"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("linuxmint", "7.1"));
        assert!(SUPPORTED.contains(&("linuxmint", "7", "LMDE 7")));
        for v in ["6", "8", "70"] {
            let e = check_supported(Some(&parse(
                &LMDE7
                    .replace("VERSION_ID=\"7\"", &format!("VERSION_ID=\"{v}\""))
                    .replace("LMDE 7", &format!("LMDE {v}")),
            )))
            .unwrap_err();
            let (this, rest) = e.split_once("), and ").expect(&e);
            assert_eq!(this, format!("this is LMDE {v} (gigi) (ID=linuxmint, VERSION_ID={v}"));
            assert!(rest.contains("LMDE 7, "), "{rest}");
        }
        let other = LMDE7.replace("ID=linuxmint", "ID=mint-remix");
        assert!(check_supported(Some(&parse(&other))).is_err());
        for (id, v, lmde) in [
            ("linuxmint", "7", true),
            ("linuxmint", "6", true),
            ("linuxmint", "22.3", false),
            ("linuxmint", "27", false),
            ("linuxmint", "", false),
            ("debian", "13", false),
        ] {
            assert_eq!(is_lmde(id, v), lmde, "{id} {v}");
        }
    }

    /// Lilidog's /usr/lib/os-release, as the 26.12.08 image's squashfs and an
    /// install of it have it (docs/design/lilidog.md).
    pub(crate) const LILIDOG: &str = "ANSI_COLOR=\"0;34\"\nPRETTY_NAME=\"Lilidog GNU/Linux (trixie)\"\nNAME=\"Lilidog GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=\"trixie\"\nID=\"Lilidog\"\nID_LIKE=\"debian\"\nHOME_URL=\"https://sourceforge.net/projects/lilidog/\"\nSUPPORT_URL=\"https://sourceforge.net/p/lilidog/discussion/\"\nBUG_REPORT_URL=\"https://sourceforge.net/p/lilidog/discussion/\"\n";

    /// The other editions', from their own 26.12.08 images: the same text but
    /// for these (ID, `PRETTY_NAME`'s first word, NAME).
    pub(crate) fn lilidog_edition(id: &str) -> String {
        let (pretty, name) = match id {
            "waydog-noctalia" => ("Waydog", "Waydog Noctalia"),
            "waydog" => ("Waydog", "Waydog"),
            _ => (id, id),
        };
        let id = id.trim_end_matches("-noctalia");
        LILIDOG
            .replace("=\"Lilidog GNU/Linux (", &format!("=\"{pretty} GNU/Linux ("))
            .replace("=\"Lilidog GNU/Linux\"", &format!("=\"{name} GNU/Linux\""))
            .replace("ID=\"Lilidog\"", &format!("ID=\"{id}\""))
    }

    /// Every edition of Lilidog by its own row, its ID in either spelling;
    /// at 13 only, not by its `ID_LIKE`, and no other system's ID without
    /// case.
    #[test]
    fn lilidog() {
        let o = parse(LILIDOG);
        assert_eq!((o.get("ID"), o.get("VERSION_ID"), o.get("ID_LIKE")), (Some("Lilidog"), Some("13"), Some("debian")));
        assert_eq!(lilidog_edition("Lilidog"), LILIDOG);
        for (edition, label) in [
            ("Lilidog", "Lilidog 13"),
            ("Beardog", "Beardog 13"),
            ("waydog", "Waydog 13"),
            ("waydog-noctalia", "Waydog 13"),
        ] {
            let text = lilidog_edition(edition);
            let o = parse(&text);
            let id = o.get("ID").unwrap();
            assert!(check_supported(Some(&o)).is_ok(), "{text}");
            assert!(SUPPORTED.contains(&(id, "13", label)), "{id}");
            let lower = text.replace(&format!("ID=\"{id}\""), &format!("ID={}", id.to_lowercase()));
            assert!(check_supported(Some(&parse(&lower))).is_ok(), "{lower}");
            assert!(supported(id, "13.9"));
            for v in ["12", "14", ""] {
                let other = text.replace("VERSION_ID=\"13\"", &format!("VERSION_ID=\"{v}\""));
                let e = check_supported(Some(&parse(&other))).unwrap_err();
                assert!(e.contains(&format!("(ID={id}, VERSION_ID={v}), and ")), "{e}");
                assert!(e.contains(label), "{e}");
            }
            let other = text.replace(&format!("ID=\"{id}\""), &format!("ID=\"{id}-remix\""));
            assert!(check_supported(Some(&parse(&other))).is_err());
        }
        assert_eq!(
            ["Lilidog", "lilidog", "Beardog", "beardog", "Waydog", "waydog", "debian", "lilidog2", ""].map(is_lilidog),
            [true, true, true, true, true, true, false, false, false]
        );
        for (id, v) in [("Debian", "13"), ("Sparky", "8"), ("Ubuntu", "24.04"), ("LinuxMint", "7")] {
            assert!(!supported(id, v), "{id}");
        }
    }

    /// TUXEDO OS's /usr/lib/os-release (TUXEDO-OS-202610191505.iso's
    /// squashfs, docs/design/tuxedo.md): `PRETTY_NAME` has no version.
    pub(crate) const TUXEDO: &str = "NAME=\"TUXEDO OS\"\nVERSION=\"24.04.5 LTS\"\nID=tuxedo\nID_LIKE=\"ubuntu debian\"\nPRETTY_NAME=\"TUXEDO OS\"\nVERSION_ID=\"24.04\"\nHOME_URL=\"https://tuxedocomputers.com/\"\nSUPPORT_URL=\"https://support.tuxedocomputers.com/\"\nBUG_REPORT_URL=\"https://gitlab.com/tuxedocomputers/development/tuxedo_os/os\"\nPRIVACY_POLICY_URL=\"https://www.tuxedocomputers.com/en/Privacy-policy.tuxedo\"\nVERSION_CODENAME=noble\nUBUNTU_CODENAME=noble\n";

    /// TUXEDO OS 24.04 by its own row; not 22.04's, nor a 26.04, nor another
    /// system by its `ID_LIKE`.
    #[test]
    fn tuxedo() {
        let o = parse(TUXEDO);
        assert_eq!(o.get("ID"), Some("tuxedo"));
        assert_eq!(o.get("VERSION_ID"), Some("24.04"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported_names().contains("elementary OS 8, TUXEDO OS 24.04, Arch Linux"));
        for v in ["22.04", "26.04"] {
            let e = check_supported(Some(&parse(&TUXEDO.replace("24.04", v)))).unwrap_err();
            assert!(e.contains(&format!("this is TUXEDO OS (ID=tuxedo, VERSION_ID={v})")), "{e}");
        }
        assert!(check_supported(Some(&parse("ID=tuxedo-remix\nID_LIKE=\"tuxedo ubuntu debian\"\nVERSION_ID=\"24.04\"\n"))).is_err());
    }

    /// `AnduinOS` 2.0.5's /usr/lib/os-release (the anduinos2 guest's ISO,
    /// docs/design/anduinos.md).
    const ANDUINOS: &str = "PRETTY_NAME=\"AnduinOS 2.0.5\"\nNAME=\"AnduinOS\"\nVERSION_ID=\"2.0.5\"\nVERSION=\"2.0.5 (Resolute Ringtail)\"\nVERSION_CODENAME=resolute\nID=anduinos\nID_LIKE=debian\nUBUNTU_CODENAME=resolute\n";

    #[test]
    fn anduinos() {
        let o = parse(ANDUINOS);
        assert_eq!(o.get("ID"), Some("anduinos"));
        assert_eq!(o.get("ID_LIKE"), Some("debian"));
        assert_eq!(o.get("VERSION_ID"), Some("2.0.5"));
        assert_eq!(o.get("UBUNTU_CODENAME"), Some("resolute"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("anduinos", "2.0.0"));
        assert!(supported_names().contains("PikaOS 4, AnduinOS 2, "));
        // Not 1.x (Ubuntu 24.04's stack), nor a 3 until a guest shows it.
        let e = check_supported(Some(&parse(&ANDUINOS.replace("2.0.5", "1.1.2")))).unwrap_err();
        assert!(
            e.contains("this is AnduinOS 1.1.2 (ID=anduinos, VERSION_ID=1.1.2)")
                && e.contains("AnduinOS 2,"),
            "{e}"
        );
        assert!(check_supported(Some(&parse(&ANDUINOS.replace("\"2.0.5\"", "\"3.0\"")))).is_err());
        // Not by its likeness: another ID_LIKE=debian system on resolute,
        // claiming AnduinOS's VERSION_ID, isn't AnduinOS.
        let lookalike = ANDUINOS
            .replace("ID=anduinos", "ID=anduinos-remix")
            .replace("NAME=\"AnduinOS\"", "NAME=\"Remix\"");
        assert!(check_supported(Some(&parse(&lookalike))).is_err());
        assert!(check_supported(Some(&parse("ID=resolute-desktop\nID_LIKE=debian\nVERSION_ID=\"2.0.5\"\nUBUNTU_CODENAME=resolute\n"))).is_err());
    }

    /// Kali 2026.3's /usr/lib/os-release (base-files 2026.3.1, the kali
    /// guest's netinst ISO, docs/design/kali.md "What K1 found").
    const KALI: &str = "PRETTY_NAME=\"Kali GNU/Linux Rolling\"\nNAME=\"Kali GNU/Linux\"\nVERSION_ID=\"2026.3\"\nVERSION=\"2026.3\"\nVERSION_CODENAME=kali-rolling\nID=kali\nID_LIKE=debian\nHOME_URL=\"https://www.kali.org/\"\nSUPPORT_URL=\"https://forums.kali.org/\"\nBUG_REPORT_URL=\"https://bugs.kali.org/\"\nANSI_COLOR=\"1;31\"\n";

    #[test]
    fn kali() {
        let o = parse(KALI);
        assert_eq!(o.get("ID"), Some("kali"));
        assert_eq!(o.get("ID_LIKE"), Some("debian"));
        assert_eq!(o.get("VERSION_ID"), Some("2026.3"));
        assert_eq!(o.get("VERSION_CODENAME"), Some("kali-rolling"));
        assert_eq!(o.get("PRETTY_NAME"), Some("Kali GNU/Linux Rolling"));
        assert_eq!(o.get("ANSI_COLOR"), Some("1;31"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported_names().contains("AnduinOS 2, Kali Linux, "));
        // Rolling (decision 2): every snapshot, the next year's too, and
        // one with no VERSION_ID at all.
        for v in ["2026.4", "2027.1", "2025.4"] {
            assert!(
                check_supported(Some(&parse(&KALI.replace("2026.3", v)))).is_ok(),
                "{v}"
            );
        }
        assert!(
            check_supported(Some(&parse(&KALI.replace("VERSION_ID=\"2026.3\"\n", "")))).is_ok()
        );
        // Not by its likeness: a remix with its own ID, or a derivative that
        // names Kali in ID_LIKE and claims its VERSION_ID, isn't Kali.
        let remix = KALI
            .replace("ID=kali\n", "ID=kali-remix\n")
            .replace("NAME=\"Kali GNU/Linux\"", "NAME=\"Remix\"");
        let e = check_supported(Some(&parse(&remix))).unwrap_err();
        assert!(
            e.contains("(ID=kali-remix, VERSION_ID=2026.3)")
                && e.contains("AnduinOS 2, Kali Linux,"),
            "{e}"
        );
        assert!(check_supported(Some(&parse("ID=pentestos\nID_LIKE=\"kali debian\"\nVERSION_ID=\"2026.3\"\nVERSION_CODENAME=kali-rolling\n"))).is_err());
        // Debian testing itself (no VERSION_ID), even on Kali's codename.
        assert!(check_supported(Some(&parse("ID=debian\nVERSION_CODENAME=kali-rolling\nPRETTY_NAME=\"Debian GNU/Linux forky/sid\"\n"))).is_err());
    }

    /// Parrot OS 7.5's /etc/os-release, as the rehearsal's installed system
    /// had it (`Parrot-home-7.5_amd64.iso`, run 3 on cinqcent, 2026-12-12;
    /// docs/design/parrot.md).
    pub(crate) const PARROT: &str = "PRETTY_NAME=\"Parrot Security 7.5 (echo)\"\nNAME=\"Parrot Security\"\nVERSION_ID=\"7.5\"\nVERSION=\"7.5 (echo)\"\nVERSION_CODENAME=echo\nDEBIAN_VERSION_FULL=13.6\nID=parrot\nID_LIKE=debian\nHOME_URL=\"https://www.parrotsec.org/\"\nSUPPORT_URL=\"https://www.parrotsec.org/docs\"\nBUG_REPORT_URL=\"https://gitlab.com/parrotsec/\"\n";

    #[test]
    fn parrot() {
        let o = parse(PARROT);
        assert_eq!(o.get("ID"), Some("parrot"));
        assert_eq!(o.get("ID_LIKE"), Some("debian"));
        assert_eq!(o.get("VERSION_ID"), Some("7.5"));
        assert_eq!(o.get("VERSION_CODENAME"), Some("echo"));
        assert_eq!(o.get("DEBIAN_VERSION_FULL"), Some("13.6"));
        assert_eq!(o.get("PRETTY_NAME"), Some("Parrot Security 7.5 (echo)"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("parrot", "7.5"));
        assert!(SUPPORTED.contains(&("parrot", "7", "Parrot OS 7")));
        // Every 7.x point release (all on trixie), and a bare 7.
        for v in ["7.0", "7.4", "7.6", "7"] {
            assert!(
                check_supported(Some(&parse(
                    &PARROT.replace("\"7.5\"", &format!("\"{v}\""))
                )))
                .is_ok(),
                "{v}"
            );
        }
        // Not 6.x (Debian 12) nor an 8 until it's tested, and not one
        // without a VERSION_ID.
        for v in ["6.4", "8.0", "8"] {
            let e = check_supported(Some(&parse(
                &PARROT.replace("\"7.5\"", &format!("\"{v}\"")),
            )))
            .unwrap_err();
            assert!(
                e.contains(&format!("(ID=parrot, VERSION_ID={v})")) && e.contains("Parrot OS 7"),
                "{e}"
            );
        }
        assert!(
            check_supported(Some(&parse(&PARROT.replace("VERSION_ID=\"7.5\"\n", "")))).is_err()
        );
        // Not by its likeness: Debian 13's VERSION_ID under another ID that
        // names parrot in ID_LIKE, or Parrot's own codename on Debian.
        assert!(check_supported(Some(&parse("ID=parrot-remix\nID_LIKE=\"parrot debian\"\nVERSION_ID=\"7.5\"\nVERSION_CODENAME=echo\n"))).is_err());
        assert!(check_supported(Some(&parse("ID=debian\nVERSION_CODENAME=echo\n"))).is_err());
        // Debian 13 stays as it was.
        assert!(check_supported(Some(&parse("ID=debian\nVERSION_ID=\"13\"\n"))).is_ok());
    }

    /// Guix System's /etc/os-release, as gnu/system.scm writes it (a link
    /// into the store): ID=guix, no `VERSION_ID` (docs/design/guix.md; GX1
    /// checks it on the guest).
    const GUIX: &str = "NAME=\"Guix System\"\nID=guix\nPRETTY_NAME=\"Guix System\"\nLOGO=guix-icon\nHOME_URL=\"https://guix.gnu.org\"\nDOCUMENTATION_URL=\"https://guix.gnu.org/en/manual\"\nSUPPORT_URL=\"https://guix.gnu.org/en/help\"\nBUG_REPORT_URL=\"https://lists.gnu.org/mailman/listinfo/bug-guix\"\n";

    #[test]
    fn guix() {
        let o = parse(GUIX);
        assert_eq!(o.get("ID"), Some("guix"));
        assert_eq!(o.get("VERSION_ID"), None);
        assert_eq!(o.get("PRETTY_NAME"), Some("Guix System"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(check_supported(Some(&parse("ID=guix\n"))).is_ok());
        assert!(supported_names().contains("NixOS 26.05, Guix System, "));
        // A VERSION_ID (a release that starts writing one) is checked first.
        let e = check_supported(Some(&parse(&format!("{GUIX}VERSION_ID=1.5.0\n")))).unwrap_err();
        assert!(e.contains("(ID=guix, VERSION_ID=1.5.0)"), "{e}");
        // Guix the package manager on another system is that system.
        assert!(check_supported(Some(&parse("ID=guixish\n"))).is_err());
    }

    /// Slackware 15.0's /etc/os-release (aaa_base-15.0): `VERSION_ID` bare,
    /// no `ID_LIKE`, `VERSION_CODENAME=stable`.
    const SLACKWARE: &str = "NAME=Slackware\nVERSION=\"15.0\"\nID=slackware\nVERSION_ID=15.0\nPRETTY_NAME=\"Slackware 15.0 x86_64\"\nANSI_COLOR=\"0;34\"\nCPE_NAME=\"cpe:/o:slackware:slackware_linux:15.0\"\nHOME_URL=\"http://slackware.com/\"\nSUPPORT_URL=\"http://www.linuxquestions.org/questions/slackware-14/\"\nBUG_REPORT_URL=\"http://www.linuxquestions.org/questions/slackware-14/\"\nVERSION_CODENAME=stable\n";

    /// Slackware64-current's /etc/os-release since `aaa_base` 16.0, as the
    /// Thinkpad's pinned current-20261121 has it.
    const SLACKWARE_CURRENT: &str = "NAME=Slackware\nVERSION=\"16.0\"\nID=slackware\nVERSION_ID=16.0\nPRETTY_NAME=\"Slackware 15.0 x86_64 (post 15.0 -current)\"\nANSI_COLOR=\"0;34\"\nCPE_NAME=\"cpe:/o:slackware:slackware_linux:15.0\"\nHOME_URL=\"http://slackware.com/\"\nSUPPORT_URL=\"http://www.linuxquestions.org/questions/slackware-14/\"\nBUG_REPORT_URL=\"http://www.linuxquestions.org/questions/slackware-14/\"\nVERSION_CODENAME=current\n";

    #[test]
    fn slackware() {
        let o = parse(SLACKWARE);
        assert_eq!(o.get("ID"), Some("slackware"));
        assert_eq!(o.get("VERSION_ID"), Some("15.0"));
        assert_eq!(o.get("VERSION_CODENAME"), Some("stable"));
        assert_eq!(o.get("PRETTY_NAME"), Some("Slackware 15.0 x86_64"));
        assert_eq!(o.get("ID_LIKE"), None);
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported_names().contains("Garuda Linux, Slackware 15, Chimera Linux"));
        // 14.2 isn't 15.
        let e = check_supported(Some(&parse(&SLACKWARE.replace("15.0", "14.2")))).unwrap_err();
        assert!(
            e.contains("(ID=slackware, VERSION_ID=14.2)") && e.contains("Slackware 15,"),
            "{e}"
        );
        // -current before aaa_base 16.0: VERSION="15.0+", the codename.
        let current = SLACKWARE
            .replace("VERSION=\"15.0\"", "VERSION=\"15.0+\"")
            .replace("VERSION_CODENAME=stable", "VERSION_CODENAME=current");
        assert!(check_supported(Some(&parse(&current))).is_ok());
        assert!(
            check_supported(Some(&parse(
                &SLACKWARE.replace("VERSION_CODENAME=stable", "VERSION_CODENAME=current")
            )))
            .is_ok()
        );
        // VERSION's "+" under any other codename is no tree bko-holt knows.
        let e = check_supported(Some(&parse(
            &SLACKWARE.replace("VERSION=\"15.0\"", "VERSION=\"15.0+\""),
        )))
        .unwrap_err();
        assert!(
            e.contains("Slackware development tree")
                && e.contains("VERSION=15.0+")
                && e.contains("VERSION_CODENAME=stable"),
            "{e}"
        );
        assert!(
            check_supported(Some(&parse(
                &SLACKWARE
                    .replace("VERSION=\"15.0\"", "VERSION=\"15.0+\"")
                    .replace("VERSION_CODENAME=stable\n", "")
            )))
            .is_err()
        );
        // -current since aaa_base 16.0 (the Thinkpad's, 2026-11-22).
        let o = parse(SLACKWARE_CURRENT);
        assert_eq!(
            (o.get("VERSION_ID"), o.get("VERSION_CODENAME")),
            (Some("16.0"), Some("current"))
        );
        assert!(check_supported(Some(&o)).is_ok());
        // The 16.0 release, or a -current at a VERSION_ID it hasn't had, isn't.
        let e = check_supported(Some(&parse(
            &SLACKWARE_CURRENT.replace("VERSION_CODENAME=current", "VERSION_CODENAME=stable"),
        )))
        .unwrap_err();
        assert!(
            e.contains("(ID=slackware, VERSION_ID=16.0)") && e.contains("Slackware 15,"),
            "{e}"
        );
        assert!(
            check_supported(Some(&parse(
                &SLACKWARE_CURRENT.replace("VERSION_CODENAME=current\n", "")
            )))
            .is_err()
        );
        let e =
            check_supported(Some(&parse(&SLACKWARE_CURRENT.replace("16.0", "17.0")))).unwrap_err();
        assert!(
            e.contains(
                "Slackware -current (ID=slackware, VERSION_ID=17.0, VERSION_CODENAME=current)"
            ) && e.contains("only at VERSION_ID 15.0 or 16.0"),
            "{e}"
        );
        assert!(
            check_supported(Some(&parse(
                &SLACKWARE
                    .replace("15.0", "14.2")
                    .replace("VERSION_CODENAME=stable", "VERSION_CODENAME=current")
            )))
            .is_err()
        );
        assert!(
            slackware_current("slackware", "16.0", Some("current"))
                && slackware_current("slackware", "15.0", Some("current"))
        );
        // -current on x86_64 only (Slackware AArch64 is -current too).
        assert!(check_slackware_current_machine(Some(&o), "x86_64").is_ok());
        let e = check_slackware_current_machine(Some(&o), "aarch64").unwrap_err();
        assert!(
            e.contains("Slackware -current on aarch64")
                && e.contains("x86_64 (Slackware64-current) only"),
            "{e}"
        );
        assert!(
            check_slackware_current_machine(Some(&parse(SLACKWARE)), "aarch64").is_ok()
                && check_slackware_current_machine(None, "aarch64").is_ok()
        );
        assert!(
            !slackware_current("slackware", "16.0", Some("stable"))
                && !slackware_current("slackware", "16.0", None)
                && !slackware_current("slackware", "17.0", Some("current"))
                && !slackware_current("salix", "16.0", Some("current"))
        );
        // A derivative's -current is still not Slackware's.
        assert!(
            check_supported(Some(&parse(
                "ID=salix\nID_LIKE=slackware\nVERSION_ID=16.0\nVERSION_CODENAME=current\n"
            )))
            .is_err()
        );
        // A 15.1 passes by the major (the row's comment).
        assert!(supported("slackware", "15.1"));
        // Not by its likeness: a derivative claiming 15.0 isn't Slackware.
        assert!(
            check_supported(Some(&parse(
                "ID=salix\nID_LIKE=slackware\nVERSION_ID=15.0\n"
            )))
            .is_err()
        );
    }

    /// SteamOS 3.9.5's os-release as Valve's image writes it (S1 checks the
    /// installed one: docs/design/steamos.md).
    pub(crate) const STEAMOS: &str = "NAME=\"SteamOS\"\nPRETTY_NAME=\"SteamOS\"\nVERSION_CODENAME=holo\nID=steamos\nID_LIKE=arch\nANSI_COLOR=\"1;35\"\nHOME_URL=\"https://www.steampowered.com/\"\nDOCUMENTATION_URL=\"https://support.steampowered.com/\"\nSUPPORT_URL=\"https://support.steampowered.com/\"\nBUG_REPORT_URL=\"https://support.steampowered.com/\"\nLOGO=steamos\nVERSION_ID=3.9.5\nVARIANT_ID=steamdeck\nBUILD_ID=20261023.100\n";

    #[test]
    fn steamos() {
        let o = parse(STEAMOS);
        assert_eq!(o.get("ID"), Some("steamos"));
        assert!(check_supported(Some(&o)).is_ok());
        // 3.8 (the install images) and 3.10 (preview) by the major.
        assert!(supported("steamos", "3.8.14"));
        assert!(supported("steamos", "3.10.1"));
        assert!(
            supported_names()
                .contains("KDE Linux, SteamOS 3, GNOME OS 51, openKylin 3.0, FreeBSD 14")
        );
        // Not SteamOS 2 (Debian) or a 4 until a guest shows it.
        for v in ["2.195", "4.0"] {
            let e = check_supported(Some(&parse(&STEAMOS.replace("3.9.5", v)))).unwrap_err();
            assert!(
                e.contains(&format!("(ID=steamos, VERSION_ID={v})")) && e.contains("SteamOS 3,"),
                "{e}"
            );
        }
        // Not by its likeness: ID_LIKE=arch alone isn't Arch.
        assert!(
            check_supported(Some(&parse("ID=holoish\nID_LIKE=arch\nVERSION_ID=3.9\n"))).is_err()
        );
    }

    /// Vanilla OS 3's os-release (base-files v1.1.0: docs/design/vanillaos.md;
    /// V1 checks the installed one).
    pub(crate) const VANILLA: &str = "PRETTY_NAME=\"Vanilla OS 3.0\"\nNAME=\"Vanilla OS\"\nVERSION_ID=\"3.0\"\nVERSION=\"3.0 Reunion\"\nVERSION_CODENAME=reunion\nID=vanilla\nID_LIKE=debian\nHOME_URL=\"https://vanillaos.org/\"\n";

    #[test]
    fn vanilla() {
        let o = parse(VANILLA);
        assert_eq!(o.get("ID"), Some("vanilla"));
        assert_eq!(o.get("VERSION_ID"), Some("3.0"));
        assert!(check_supported(Some(&o)).is_ok());
        // 3.0 is taken by its major, as Alpine's 3.22 is; 3.1 too.
        assert!(supported("vanilla", "3.1"));
        assert!(supported_names().contains("SparkyLinux 8, Vanilla OS 3, "));
        // Not Orchid (2.0) until a guest shows it, nor a 4.
        for v in ["2.0", "4.0"] {
            let e = check_supported(Some(&parse(&VANILLA.replace("3.0", v)))).unwrap_err();
            assert!(
                e.contains(&format!("(ID=vanilla, VERSION_ID={v})")) && e.contains("Vanilla OS 3,"),
                "{e}"
            );
        }
        // Not by its likeness: ID_LIKE=debian alone isn't Debian 13.
        assert!(
            check_supported(Some(&parse(
                "ID=vanillish\nID_LIKE=debian\nVERSION_ID=\"3.0\"\n"
            )))
            .is_err()
        );
    }

    /// SparkyLinux 8.4's os-release.  ID, VERSION_ID and PRETTY_NAME are the
    /// ones recorded from the ISO's image (docs/design/sparky.md, "Release,
    /// checksum, signature", the Image row); NAME, VERSION, ID_LIKE=debian
    /// and VERSION_CODENAME are shaped like Debian's own file, not recorded.
    pub(crate) const SPARKY: &str = "PRETTY_NAME=\"SparkyLinux 8.4 (Seven-Sisters)\"\nNAME=\"SparkyLinux\"\nVERSION_ID=\"8.4\"\nVERSION=\"8.4 (Seven-Sisters)\"\nVERSION_CODENAME=trixie\nID=sparky\nID_LIKE=debian\n";

    #[test]
    fn sparky8() {
        let o = parse(SPARKY);
        assert_eq!(o.get("ID"), Some("sparky"));
        assert_eq!(o.get("VERSION_ID"), Some("8.4"));
        assert_eq!(
            o.get("PRETTY_NAME"),
            Some("SparkyLinux 8.4 (Seven-Sisters)")
        );
        assert!(check_supported(Some(&o)).is_ok());
        // Taken by its major: the next 8.x point release too.
        assert!(check_supported(Some(&parse(&SPARKY.replace("8.4", "8.5")))).is_ok());
        assert!(supported_names().contains("Pop!_OS 24.04, SparkyLinux 8, Vanilla OS 3"));
        // Not a 9 until one is checked, nor 7 (Debian 12 underneath).
        for v in ["9.0", "7.9"] {
            let e = check_supported(Some(&parse(&SPARKY.replace("8.4", v)))).unwrap_err();
            assert!(
                e.contains(&format!("(ID=sparky, VERSION_ID={v})")) && e.contains("SparkyLinux 8,"),
                "{e}"
            );
        }
        // Not by its likeness: with ID_LIKE=debian and Debian 13's
        // VERSION_ID, a Sparky still isn't taken by the Debian 13 row (it
        // would be if supported() fell back to ID_LIKE).
        assert!(check_supported(Some(&parse(&SPARKY.replace("\"8.4\"", "\"13\"")))).is_err());
    }

    /// The microos guest's /usr/lib/os-release (openSUSE's
    /// kvm-and-xen image of Snapshot20261111: docs/design/aeon.md, "What M1
    /// found").
    pub(crate) const MICROOS: &str = "NAME=\"openSUSE MicroOS\"\n# VERSION=\"20261111\"\nID=\"opensuse-microos\"\nID_LIKE=\"suse opensuse opensuse-tumbleweed microos sl-micro\"\nVERSION_ID=\"20261111\"\nPRETTY_NAME=\"openSUSE MicroOS\"\nSYSEXT_LEVEL=\"glibc-2.44\"\nANSI_COLOR=\"0;32\"\nCPE_NAME=\"cpe:/o:opensuse:microos:20261111\"\nBUG_REPORT_URL=\"https://bugzilla.opensuse.org\"\nSUPPORT_URL=\"https://bugs.opensuse.org\"\nHOME_URL=\"https://www.opensuse.org/\"\nDOCUMENTATION_URL=\"https://en.opensuse.org/Portal:MicroOS\"\nLOGO=\"distributor-logo-MicroOS\"\n";

    #[test]
    fn microos() {
        let o = parse(MICROOS);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID")),
            (Some("opensuse-microos"), Some("20261111"))
        );
        assert!(check_supported(Some(&o)).is_ok());
        // Rolling: any snapshot.
        assert!(supported("opensuse-microos", "20270101"));
        // Tumbleweed stays Tumbleweed: its own row, not MicroOS's by
        // ID_LIKE; and MicroOS isn't Tumbleweed by its ID_LIKE either.
        assert!(
            check_supported(Some(&parse(
                "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\nVERSION_ID=\"20261101\"\n"
            )))
            .is_ok()
        );
        assert!(supported_names().contains("openSUSE Tumbleweed, openSUSE MicroOS, "));
        // Aeon (and SL Micro, Leap Micro) aren't claimed by MicroOS's row.
        for id in ["opensuse-aeon", "sl-micro", "opensuse-leap-micro"] {
            let e = check_supported(Some(&parse(
                &MICROOS.replace("\"opensuse-microos\"", &format!("\"{id}\"")),
            )))
            .unwrap_err();
            assert!(
                e.contains(&format!("(ID={id}, VERSION_ID=20261111)")),
                "{e}"
            );
        }
    }

    /// The aeon guest's /usr/lib/os-release (Aeon-Installer Snapshot20261111,
    /// self-deployed by tik: docs/design/aeon.md, "What A1 found so far").
    pub(crate) const AEON: &str = "NAME=\"Aeon\"\n# VERSION=\"20261111\"\nID=\"aeon\"\nID_LIKE=\"suse opensuse opensuse-tumbleweed opensuse-microos opensuse-aeon microos\"\nVERSION_ID=\"20261111\"\nPRETTY_NAME=\"Aeon\"\nANSI_COLOR=\"0;32\"\nCPE_NAME=\"cpe:/o:opensuse:aeon:20261111\"\nBUG_REPORT_URL=\"https://aeondesktop.org/reportbug\"\nSUPPORT_URL=\"https://aeondesktop.org/bugs\"\nHOME_URL=\"https://aeondesktop.org/\"\nDOCUMENTATION_URL=\"https://aeondesktop.org/docs\"\n";

    #[test]
    fn aeon() {
        let o = parse(AEON);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID"), o.get("VERSION")),
            (Some("aeon"), Some("20261111"), None)
        );
        assert!(check_supported(Some(&o)).is_ok());
        // Rolling: any snapshot, later or earlier.
        for v in ["20270301", "20260101"] {
            assert!(
                check_supported(Some(&parse(&AEON.replace("20261111", v)))).is_ok(),
                "{v}"
            );
        }
        assert!(supported_names().contains("openSUSE MicroOS, Aeon, "));
        // By its own ID only: a system that names Aeon (or MicroOS) in its
        // ID_LIKE isn't taken by either row, nor is Aeon by MicroOS's.
        assert!(supported("aeon", "20261111") && !supported("opensuse-aeon", "20261111"));
        for id in ["opensuse-aeon", "aeon-ish", "kalpa"] {
            let e = check_supported(Some(&parse(
                &AEON.replace("ID=\"aeon\"", &format!("ID=\"{id}\"")),
            )))
            .unwrap_err();
            assert!(
                e.contains(&format!("(ID={id}, VERSION_ID=20261111)")),
                "{e}"
            );
        }
        assert!(
            check_supported(Some(&parse(
                &MICROOS.replace("ID=\"opensuse-microos\"", "ID=\"aeon\"")
            )))
            .is_ok()
        );
        assert!(
            check_supported(Some(&parse(
                "ID=\"opensuse-microos\"\nID_LIKE=\"aeon\"\nVERSION_ID=\"20261111\"\n"
            )))
            .is_ok()
        );
    }

    /// Leap 16.1's /etc/os-release (the Leap-16.1 offline ISO, Build60.2:
    /// docs/design/leap16.md).
    const LEAP16: &str = "NAME=\"openSUSE Leap\"\nVERSION=\"16.1\"\nID=\"opensuse-leap\"\nID_LIKE=\"suse opensuse\"\nVERSION_ID=\"16.1\"\nPRETTY_NAME=\"openSUSE Leap 16.1\"\n";

    #[test]
    fn leap16() {
        let o = parse(LEAP16);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID")),
            (Some("opensuse-leap"), Some("16.1"))
        );
        assert!(check_supported(Some(&o)).is_ok());
        // Every 16.x point release, 16.0 too.
        assert!(check_supported(Some(&parse(&LEAP16.replace("16.1", "16.0")))).is_ok());
        assert!(supported("opensuse-leap", "16.2"));
        assert!(
            supported_names().contains("openSUSE MicroOS, Aeon, openSUSE Leap 16, Rocky Linux 10")
        );
        // Not Leap 15.x (YaST, its older tools), nor a 17 until a guest shows it.
        for v in ["15.6", "17.0"] {
            let e = check_supported(Some(&parse(&LEAP16.replace("16.1", v)))).unwrap_err();
            assert!(
                e.contains(&format!(
                    "this is openSUSE Leap {v} (ID=opensuse-leap, VERSION_ID={v})"
                )) && e.contains("openSUSE Leap 16,"),
                "{e}"
            );
        }
        // Tumbleweed stays Tumbleweed (its own row, any snapshot), and
        // neither is the other by ID_LIKE.
        let tw = parse(
            "NAME=\"openSUSE Tumbleweed\"\nID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\nVERSION_ID=\"20261101\"\nPRETTY_NAME=\"openSUSE Tumbleweed\"\n",
        );
        assert_eq!(tw.get("ID"), Some("opensuse-tumbleweed"));
        assert!(check_supported(Some(&tw)).is_ok());
        assert!(!supported("opensuse-leap", "20261101"));
        assert!(
            check_supported(Some(&parse(
                "ID=opensuse-leap-micro\nID_LIKE=\"suse opensuse\"\nVERSION_ID=\"16.1\"\n"
            )))
            .is_err()
        );
    }

    /// Solus 4.9's /usr/lib/os-release (the Solus-Xfce-Release-2026-04-18
    /// ISO's root, docs/design/solus.md).
    const SOLUS: &str = "NAME=\"Solus\"\nVERSION=\"4.9\"\nID=\"solus\"\nVERSION_CODENAME=serenity\nVERSION_ID=\"4.9\"\nPRETTY_NAME=\"Solus 4.9 Serenity\"\nANSI_COLOR=\"1;34\"\nHOME_URL=\"https://getsol.us\"\nSUPPORT_URL=\"https://help.getsol.us/docs/user/contributing/getting-involved\"\nBUG_REPORT_URL=\"https://issues.getsol.us/\"\nLOGO=\"distributor-logo-solus\"\n";

    #[test]
    fn solus() {
        let o = parse(SOLUS);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID"), o.get("ID_LIKE")),
            (Some("solus"), Some("4.9"), None)
        );
        assert_eq!(o.get("PRETTY_NAME"), Some("Solus 4.9 Serenity"));
        assert!(check_supported(Some(&o)).is_ok());
        // Every 4.x ISO; not a 5 until a guest shows it, nor the 3.x before.
        assert!(supported("solus", "4.10"));
        assert!(supported_names().contains("AerynOS, Solus 4, Debian 12"));
        for v in ["5.0", "3.9999"] {
            let e = check_supported(Some(&parse(&SOLUS.replace("\"4.9\"", &format!("\"{v}\"")))))
                .unwrap_err();
            assert!(
                e.contains(&format!("(ID=solus, VERSION_ID={v})")) && e.contains("Solus 4,"),
                "{e}"
            );
        }
        // Not by its likeness: a remix with its own ID claiming 4.9 isn't Solus.
        let remix = SOLUS
            .replace("ID=\"solus\"", "ID=\"solus-remix\"")
            .replace("NAME=\"Solus\"", "NAME=\"Remix\"");
        assert!(check_supported(Some(&parse(&remix))).is_err());
        assert!(check_supported(Some(&parse("ID=solusos\nVERSION_ID=\"4.9\"\n"))).is_err());
    }

    /// openKylin 3.0 SP1's /etc/os-release (the ISO's, and the rehearsal's
    /// installed system, docs/design/openkylin.md).
    pub(crate) const OPENKYLIN3: &str = "NAME=\"openKylin\"\nFULL_NAME=\"openKylin\"\nVERSION=\"3.0 (huanghe)\"\nVERSION_US=\"3.0 (huanghe)\"\nID=openkylin\nPRETTY_NAME=\"openKylin 3.0\"\nVERSION_ID=\"3.0\"\nHOME_URL=\"https://www.openkylin.top/\"\nVERSION_CODENAME=huanghe\n";

    #[test]
    fn openkylin3() {
        let o = parse(OPENKYLIN3);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID"), o.get("ID_LIKE")),
            (Some("openkylin"), Some("3.0"), None)
        );
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported_names().contains("openKylin 3.0"));
        // Not 2.x (never checked) nor a 4 until a system shows it.
        for v in ["2.0", "4.0"] {
            let e = check_supported(Some(&parse(
                &OPENKYLIN3.replace("\"3.0\"", &format!("\"{v}\"")),
            )))
            .unwrap_err();
            assert!(
                e.contains(&format!("(ID=openkylin, VERSION_ID={v})")),
                "{e}"
            );
        }
        // Not Kylin's other systems by a likeness of name.
        assert!(check_supported(Some(&parse("ID=kylin\nVERSION_ID=\"3.0\"\n"))).is_err());
    }

    /// AlmaLinux 10.3's /etc/os-release (BackShot1's QEMU rehearsal's
    /// installed guest, docs/design/alma.md).
    const ALMA10: &str = "NAME=\"AlmaLinux\"\nVERSION=\"10.3 (Mauve Lion)\"\nRELEASE_TYPE=stable\nID=\"almalinux\"\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"10.3\"\nPLATFORM_ID=\"platform:el10\"\nPRETTY_NAME=\"AlmaLinux 10.3 (Mauve Lion)\"\nANSI_COLOR=\"0;34\"\nLOGO=\"fedora-logo-icon\"\nCPE_NAME=\"cpe:/o:almalinux:almalinux:10.3\"\nHOME_URL=\"https://almalinux.org/\"\nDOCUMENTATION_URL=\"https://wiki.almalinux.org/\"\nVENDOR_NAME=\"AlmaLinux\"\nVENDOR_URL=\"https://almalinux.org/\"\nBUG_REPORT_URL=\"https://bugs.almalinux.org/\"\n\nALMALINUX_MANTISBT_PROJECT=\"AlmaLinux-10\"\nALMALINUX_MANTISBT_PROJECT_VERSION=\"10.3\"\nREDHAT_SUPPORT_PRODUCT=\"AlmaLinux\"\nREDHAT_SUPPORT_PRODUCT_VERSION=\"10.3\"\nSUPPORT_END=2035-06-01\n";

    #[test]
    fn almalinux10() {
        let o = parse(ALMA10);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID"), o.get("ID_LIKE")),
            (Some("almalinux"), Some("10.3"), Some("rhel centos fedora"))
        );
        assert_eq!(o.get("PRETTY_NAME"), Some("AlmaLinux 10.3 (Mauve Lion)"));
        assert!(check_supported(Some(&o)).is_ok());
        // Every 10.x point release, by the major.
        assert!(supported("almalinux", "10.0") && supported("almalinux", "10.4"));
        assert!(supported_names().contains("Rocky Linux 10, AlmaLinux 10, "));
        // Not 9 (its older tools) nor an 11 until a guest shows it.
        for v in ["9.7", "11.0"] {
            let e = check_supported(Some(&parse(
                &ALMA10.replace("\"10.3\"", &format!("\"{v}\"")),
            )))
            .unwrap_err();
            assert!(
                e.contains(&format!("(ID=almalinux, VERSION_ID={v})"))
                    && e.contains("AlmaLinux 10,"),
                "{e}"
            );
        }
        // Never by ID_LIKE: another ID with the same ID_LIKE isn't AlmaLinux.
        // CentOS Stream 10 is supported by its own row (ID=centos, centos10
        // below), not by the EL10 rows: only that row takes it.
        assert!(
            check_supported(Some(&parse(
                "ID=\"alma\"\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"10\"\n"
            )))
            .is_err()
        );
        assert!(
            check_supported(Some(&parse(
                "ID=\"centos\"\nID_LIKE=\"rhel fedora\"\nVERSION_ID=\"10\"\n"
            )))
            .is_ok()
        );
        assert_eq!(SUPPORTED.iter().filter(|r| r.0 == "centos").count(), 1);
    }

    /// CentOS Stream 10's /etc/os-release, as centos-stream-release ships
    /// it (docs/design/centos.md; the rehearsal's boot 2 read ID and
    /// VERSION_ID): VERSION_ID is "10" alone, a stream with no point
    /// releases.
    const CENTOS10: &str = "NAME=\"CentOS Stream\"\nVERSION=\"10 (Coughlan)\"\nRELEASE_TYPE=development\nID=\"centos\"\nID_LIKE=\"rhel fedora\"\nVERSION_ID=\"10\"\nPLATFORM_ID=\"platform:el10\"\nPRETTY_NAME=\"CentOS Stream 10 (Coughlan)\"\nANSI_COLOR=\"0;31\"\nLOGO=\"fedora-logo-icon\"\nCPE_NAME=\"cpe:/o:centos:centos:10\"\nHOME_URL=\"https://centos.org/\"\nVENDOR_NAME=\"CentOS\"\nVENDOR_URL=\"https://centos.org/\"\nBUG_REPORT_URL=\"https://issues.redhat.com/\"\nREDHAT_SUPPORT_PRODUCT=\"Red Hat Enterprise Linux 10\"\nREDHAT_SUPPORT_PRODUCT_VERSION=\"CentOS Stream\"\n";

    #[test]
    fn centos10() {
        let o = parse(CENTOS10);
        assert_eq!(
            (
                o.get("ID"),
                o.get("VERSION_ID"),
                o.get("ID_LIKE"),
                o.get("NAME")
            ),
            (
                Some("centos"),
                Some("10"),
                Some("rhel fedora"),
                Some("CentOS Stream")
            )
        );
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("centos", "10"));
        // Its own row, by its ID (membership, not the table's order).
        assert!(
            SUPPORTED
                .iter()
                .any(|r| *r == ("centos", "10", "CentOS Stream 10"))
        );
        assert!(supported_names().contains("CentOS Stream 10"));
        // Not CentOS Linux 7 or 8, nor Stream 9 (their older tools), nor an
        // 11 until a guest shows it.
        for v in ["7", "8", "9", "11"] {
            let e = check_supported(Some(&parse(
                &CENTOS10.replace("VERSION_ID=\"10\"", &format!("VERSION_ID=\"{v}\"")),
            )))
            .unwrap_err();
            assert!(
                e.contains(&format!("(ID=centos, VERSION_ID={v})"))
                    && e.contains("CentOS Stream 10"),
                "{e}"
            );
        }
        // Never by ID_LIKE: RHEL (ID=rhel, ID_LIKE="centos fedora") and
        // another EL10 rebuild that names centos in its ID_LIKE aren't it.
        for t in [
            "ID=\"rhel\"\nID_LIKE=\"centos fedora\"\nVERSION_ID=\"10.1\"\n",
            "ID=\"circle\"\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"10\"\n",
            "ID=\"centos-stream\"\nID_LIKE=\"rhel fedora\"\nVERSION_ID=\"10\"\n",
        ] {
            assert!(check_supported(Some(&parse(t))).is_err(), "{t}");
        }
    }

    /// Mageia 10's /etc/os-release (the mageia10 guest, docs/design/mageia.md,
    /// "What M2 found").
    const MAGEIA: &str = "NAME=\"Mageia\"\nVERSION=\"10\"\nID=mageia\nVERSION_ID=10\nID_LIKE=\"mandriva fedora\"\nPRETTY_NAME=\"Mageia 10\"\nANSI_COLOR=\"1;36\"\nHOME_URL=\"https://www.mageia.org/\"\nSUPPORT_URL=\"https://www.mageia.org/support/\"\nBUG_REPORT_URL=\"https://bugs.mageia.org/\"\nPRIVACY_POLICY_URL=\"https://wiki.mageia.org/en/Privacy_policy\"\n";

    #[test]
    fn mageia() {
        let o = parse(MAGEIA);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID"), o.get("ID_LIKE")),
            (Some("mageia"), Some("10"), Some("mandriva fedora"))
        );
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported_names().contains(", Mageia 10, "));
        // 9 (EOL) and an 11 are refused by their own VERSION_ID.
        for v in ["9", "11"] {
            let e = check_supported(Some(&parse(
                &MAGEIA.replace("VERSION_ID=10", &format!("VERSION_ID={v}")),
            )))
            .unwrap_err();
            assert!(
                e.contains(&format!("(ID=mageia, VERSION_ID={v})")) && e.contains("Mageia 10,"),
                "{e}"
            );
        }
        // Not by likeness: an OpenMandriva that isn't ROME (its own row
        // takes ROME by VERSION_CODENAME), and a system that only says it's
        // like Mageia (ID_LIKE names fedora too, which never counts).
        assert!(
            check_supported(Some(&parse(
                "ID=openmandriva\nID_LIKE=\"mandriva fedora\"\nVERSION_ID=10\n"
            )))
            .is_err()
        );
        assert!(
            check_supported(Some(&parse(
                "ID=mageia-remix\nID_LIKE=mageia\nVERSION_ID=10\n"
            )))
            .is_err()
        );
        assert!(
            check_supported(Some(&parse(
                "ID=remix\nID_LIKE=\"mageia mandriva fedora\"\nVERSION_ID=44\n"
            )))
            .is_err()
        );
    }

    /// `PCLinuxOS`'s /etc/os-release (the pclinuxos guest, 2026-11's ISO).
    const PCLINUXOS: &str = "NAME=\"PCLinuxOS\"\nVERSION=\"2026\"\nID=pclinuxos\nVERSION_ID=2026\nID_LIKE=\"mandriva\"\nPRETTY_NAME=\"PCLinuxOS 2026\"\nANSI_COLOR=\"1;37\"\nHOME_URL=\"http://www.pclinuxos.com/\"\nSUPPORT_URL=\"http://www.pclinuxos.com/\"\n";

    #[test]
    fn pclinuxos() {
        let o = parse(PCLINUXOS);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID"), o.get("ID_LIKE")),
            (Some("pclinuxos"), Some("2026"), Some("mandriva"))
        );
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported_names().contains("Mageia 10, PCLinuxOS, "));
        // Next year's release package is still PCLinuxOS.
        assert!(
            check_supported(Some(&parse(
                &PCLINUXOS.replace("VERSION_ID=2026", "VERSION_ID=2027")
            )))
            .is_ok()
        );
        // Not by likeness: a Mageia that isn't 10, and a system that only
        // says it's like Mandriva.  (OpenMandriva has a row of its own:
        // ROME only, `openmandriva`.)
        for t in [
            "ID=mageia\nID_LIKE=\"mandriva fedora\"\nVERSION_ID=9\n",
            "ID=remix\nID_LIKE=mandriva\nVERSION_ID=2026\n",
            "ID=pclinuxos-remix\nID_LIKE=\"pclinuxos mandriva\"\nVERSION_ID=2026\n",
        ] {
            let e = check_supported(Some(&parse(t))).unwrap_err();
            assert!(e.contains("Mageia 10, PCLinuxOS, "), "{e}");
        }
    }

    /// `OpenMandriva` Lx ROME 26.09's /usr/lib/os-release, as the ISO's live
    /// root has it (docs/design/openmandriva.md; /etc/os-release links to
    /// it): no `ID_LIKE`, `VERSION_CODENAME=rome`.
    const OPENMANDRIVA: &str = "NAME=\"OpenMandriva Lx\"\nVERSION=\"26.09 (ROME) Rolling\"\nID=\"openmandriva\"\nVERSION_ID=\"26.09\"\nBUILD_ID=\"20260915.01\"\nPRETTY_NAME=\"OpenMandriva Lx 26.09 (ROME) Rolling\"\nVERSION_CODENAME=\"rome\"\nANSI_COLOR=\"1;43\"\nLOGO=\"openmandriva\"\nCPE_NAME=\"cpe:/o:openmandriva:openmandriva_lx:26.09\"\nHOME_URL=\"http://openmandriva.org/\"\nBUG_REPORT_URL=\"https://github.com/OpenMandrivaAssociation/distribution/issues\"\n";

    #[test]
    fn openmandriva() {
        let o = parse(OPENMANDRIVA);
        assert_eq!(
            (
                o.get("ID"),
                o.get("VERSION_ID"),
                o.get("VERSION_CODENAME"),
                o.get("ID_LIKE")
            ),
            (Some("openmandriva"), Some("26.09"), Some("rome"), None)
        );
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported_names().contains("PCLinuxOS, OpenMandriva Lx ROME, "));
        assert!(supported("openmandriva", "26.09"));
        // Rolling: the next snapshot's VERSION_ID is still ROME.
        assert!(
            check_supported(Some(&parse(
                &OPENMANDRIVA.replace("VERSION_ID=\"26.09\"", "VERSION_ID=\"27.03\"")
            )))
            .is_ok()
        );
        // Rock (the fixed release, its own codename), or none at all.
        for t in [
            OPENMANDRIVA.replace("VERSION_CODENAME=\"rome\"", "VERSION_CODENAME=\"rock\""),
            OPENMANDRIVA.replace("VERSION_CODENAME=\"rome\"\n", ""),
            "ID=openmandriva\nID_LIKE=\"mandriva fedora\"\nVERSION_ID=26.06\n".to_string(),
        ] {
            let e = check_supported(Some(&parse(&t))).unwrap_err();
            assert!(
                e.contains("ID=openmandriva") && e.contains("ROME (VERSION_CODENAME=rome) only"),
                "{e}"
            );
        }
        assert!(openmandriva_not_rome("openmandriva", Some("rock")));
        assert!(openmandriva_not_rome("openmandriva", None));
        assert!(!openmandriva_not_rome("openmandriva", Some("rome")));
        assert!(!openmandriva_not_rome("mageia", None));
        // Not by likeness: ROME's codename on another ID.
        assert!(
            check_supported(Some(&parse(
                "ID=openmandriva-remix\nID_LIKE=openmandriva\nVERSION_ID=26.09\nVERSION_CODENAME=rome\n"
            )))
            .is_err()
        );
    }

    #[test]
    fn reads_usr_lib_fallback() {
        let t = Tree::new("osrel");
        t.file("/usr/lib/os-release", TRIXIE);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(read(&s).unwrap().get("ID"), Some("debian"));
        t.file("/etc/os-release", "ID=other\n");
        assert_eq!(read(&s).unwrap().get("ID"), Some("other"));
        let empty = Tree::new("osrel-none");
        let s = Sys::new(empty.root(), Box::new(FakeRunner::default()), false);
        assert!(read(&s).is_none());
    }

    /// The oi2610 guest's /etc/release (`OpenIndiana` 2026.10, which has no
    /// os-release anywhere).
    const OI_RELEASE: &str = "             OpenIndiana Hipster 2026.10 (powered by illumos)\n        OpenIndiana Project, part of The Illumos Foundation (C) 2010-2026\n                        Use is subject to license terms.\n                           Assembled 30 October 2026\n";

    #[test]
    fn openindiana_from_etc_release() {
        let t = Tree::new("osrel-oi");
        t.file("/etc/release", OI_RELEASE);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let o = read(&s).unwrap();
        assert_eq!(o.get("ID"), Some("openindiana"));
        assert_eq!(o.get("NAME"), Some("OpenIndiana Hipster"));
        assert_eq!(o.get("VERSION_ID"), Some("2026.10"));
        assert_eq!(o.get("PRETTY_NAME"), Some("OpenIndiana Hipster 2026.10"));
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("openindiana", "2027.04"));
        // A leading blank line, and no snapshot after Hipster.
        let o = openindiana_release("\n\n  OpenIndiana Hipster\n").unwrap();
        assert_eq!(
            (o.get("VERSION_ID"), o.get("PRETTY_NAME")),
            (None, Some("OpenIndiana Hipster"))
        );
        assert!(check_supported(Some(&o)).is_ok());
        // os-release wins where there is one (OmniOS has both).
        t.file("/etc/os-release", "ID=omnios\nVERSION_ID=r151058y\n");
        assert_eq!(read(&s).unwrap().get("ID"), Some("omnios"));
    }

    #[test]
    fn other_etc_release_isnt_openindiana() {
        for rel in [
            "                             Oracle Solaris 11.4 X86\n  Copyright (c) 1983, 2024, Oracle and/or its affiliates.\n",
            "             OpenIndiana Development oi_151a X86\n",
            "OpenIndianaX Hipster 2026.10\n",
            "",
        ] {
            assert!(openindiana_release(rel).is_none(), "{rel}");
            let t = Tree::new("osrel-sunos");
            t.file("/etc/release", rel);
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
            assert!(read(&s).is_none(), "{rel}");
        }
        // Without an os-release, other::os_release makes one from uname
        // (ID=sunos), which is refused.
        let e = check_supported(Some(&parse(
            "ID=sunos\nVERSION_ID=\"5.11\"\nPRETTY_NAME=\"SunOS 5.11\"\n",
        )))
        .unwrap_err();
        assert!(
            e.contains("this is SunOS 5.11 (ID=sunos, VERSION_ID=5.11)")
                && e.contains("OmniOS, OpenIndiana,"),
            "{e}"
        );
        assert!(check_supported(Some(&parse("ID=solaris\nVERSION_ID=\"11.4\"\n"))).is_err());
    }

    /// The core24 base snap's os-release (docs/design/ubuntu-core.md, "What
    /// U1 found": core24 423 and 2307 alike).
    pub(crate) const UBUNTU_CORE: &str = "NAME=\"Ubuntu Core\"\nVERSION=\"24\"\nID=ubuntu-core\nPRETTY_NAME=\"Ubuntu Core 24\"\nVERSION_ID=\"24\"\nHOME_URL=\"https://snapcraft.io/\"\nBUG_REPORT_URL=\"https://bugs.launchpad.net/snappy/\"\n";

    #[test]
    fn ubuntu_core() {
        let o = parse(UBUNTU_CORE);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID")),
            (Some("ubuntu-core"), Some("24"))
        );
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported_names().ends_with(", Sculpt OS, Ubuntu Core 24, Tiny Hat 1, Puppy Linux TrixiePup64 Wayland 2606, ZimaOS 1.8, EasyOS 7.5 or deepin 25"));
        // UC20 and UC22 keep their FDE keys otherwise; UC26 isn't tested.
        for v in ["20", "22", "26"] {
            let e = check_supported(Some(&parse(
                &UBUNTU_CORE.replace("\"24\"", &format!("\"{v}\"")),
            )))
            .unwrap_err();
            assert!(
                e.contains(&format!("(ID=ubuntu-core, VERSION_ID={v})"))
                    && e.contains("Ubuntu Core 24"),
                "{e}"
            );
        }
        // Ubuntu's own row is another.
        assert!(check_supported(Some(&parse("ID=ubuntu\nVERSION_ID=\"24\"\n"))).is_ok());
    }

    /// Tiny Hat 1.0.8's /etc/os-release, as its squashfs has it
    /// (docs/design/tinyhat.md, "What TH1 found"; its usr/lib/os-release
    /// is archlinux32's).
    pub(crate) const TINYHAT: &str = "NAME=\"Tiny Hat\"\nPRETTY_NAME=\"Tiny Hat\"\nID=tinyhat\nID_LIKE=arch\nBUILD_ID=rolling\nVERSION_ID=1.0.8\n";

    #[test]
    fn tinyhat() {
        let o = parse(TINYHAT);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID")),
            (Some("tinyhat"), Some("1.0.8"))
        );
        assert!(check_supported(Some(&o)).is_ok());
        assert!(supported("tinyhat", "1.0.7"));
        assert!(supported("tinyhat", "1.0.9"));
        // A Tiny Hat 2 is checked before it's claimed; ID_LIKE=arch counts
        // for nothing, and archlinux32's os-release (the squashfs's
        // usr/lib/os-release) isn't supported.
        let e = check_supported(Some(&parse(&TINYHAT.replace("1.0.8", "2.0.0")))).unwrap_err();
        assert!(e.contains("(ID=tinyhat, VERSION_ID=2.0.0)"), "{e}");
        assert!(
            check_supported(Some(&parse(
                "NAME=\"Arch Linux 32\"\nID=arch32\nID_LIKE=arch\nBUILD_ID=rolling\n"
            )))
            .is_err()
        );
    }

    /// Qubes OS 4.3.2's dom0 (docs/design/qubes.md, "What Q0 found").
    #[test]
    fn qubes() {
        let q = "NAME=Qubes\nVERSION=\"4.3.2 (R4.3)\"\nID=qubes\nVERSION_ID=4.3\nPRETTY_NAME=\"Qubes OS 4.3.2 (R4.3)\"\n";
        let o = parse(q);
        assert_eq!(
            (o.get("ID"), o.get("VERSION_ID")),
            (Some("qubes"), Some("4.3"))
        );
        assert!(check_supported(Some(&o)).is_ok());
        let e = check_supported(Some(&parse(&q.replace("VERSION_ID=4.3", "VERSION_ID=4.2"))))
            .unwrap_err();
        assert!(e.contains("Qubes OS 4.3 and later only"), "{e}");
        assert!(
            check_supported(Some(&parse(&q.replace("VERSION_ID=4.3", "VERSION_ID=3.2")))).is_err()
        );
    }

    #[test]
    fn json_fields() {
        let t = Tree::new("osrel-json");
        t.debian13()
            .file("/proc/sys/kernel/osrelease", "6.12.48+deb13-amd64\n")
            .file(
                "/proc/sys/kernel/version",
                "#1 SMP PREEMPT_DYNAMIC Debian 6.12.48-1 (2025-09-20)\n",
            );
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let o = read(&s);
        let j = to_json(&s, o.as_ref());
        assert_eq!(j.get("id").and_then(Value::as_str), Some("debian"));
        assert_eq!(
            j.get("version_codename").and_then(Value::as_str),
            Some("trixie")
        );
        assert_eq!(
            j.get("debian_version").and_then(Value::as_str),
            Some("13.1")
        );
        assert_eq!(
            j.get("kernel_release").and_then(Value::as_str),
            Some("6.12.48+deb13-amd64")
        );
        assert!(
            j.get("kernel_version")
                .and_then(Value::as_str)
                .unwrap()
                .contains("Debian")
        );
        assert_eq!(
            j.get("architecture").and_then(Value::as_str),
            Some(std::env::consts::ARCH)
        );
    }
}
