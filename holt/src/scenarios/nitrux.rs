//! Nitrux 7.0.0 (docs/design/nitrux.md, "bko-holt support (N3)"): the
//! QEMU rehearsal's install (run 7) in small, as the booted system shows
//! it.  GPT: p1 the ESP (vfat, no label) at /boot/efi, p2 `NX_ROOT`, p3
//! `NX_HOME`, p4 `NX_VAR_LIB`, p5 `SWAP`, each but the ESP a LUKS2 container
//! (two argon2id keyslots: the passphrase and `/crypto_keyfile.bin`) opened
//! as `luks-<UUID>`; XFS `NX_ROOT` holding /boot, f2fs `NX_HOME` and
//! `NX_VAR_LIB` (encrypt, extra_attr, inode_checksum, sb_checksum,
//! compression), swap.  NX Overlayroot's `/`: an overlay whose lower is the
//! XFS, read-only at /media/root-ro, and whose upper is a tmpfs at
//! /media/root-rw; /etc/fstab overlayroot's rewrite, the installer's own at
//! /media/root-ro/etc/fstab; `mountbinds`' /System/* (of /dev and of the
//! overlay) and /Users (of /home's f2fs).  GRUB unsigned in EFI/Nitrux, the
//! NVRAM entry "Nitrux"; grub.cfg with 10_linux's entries, the NUTS rescue
//! entry and the Intel Xe submenu; no dpkg database (undebianize).

use super::{LINUX, MIB, arr, efi_load_option, plan_text, put, run};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::{Built, Cmd};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{f2fs, fat, luks, misc, xfs};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// The image's one kernel.
const KV: &str = "7.2.6-nitrux";
/// The ESP's PARTUUID and vfat volume ID (run 7's).
const ESP_PART: &str = "764b1be1-c432-4acd-91bb-5b63fa4f8f0b";
const ESP_ID: u32 = 0xd7a1_35c1;
/// The four LUKS2 containers' UUIDs (run 7's).
const ROOT_LUKS: &str = "9ed98436-4681-4944-b12e-1768b25b3d19";
const HOME_LUKS: &str = "4d05d431-708d-4741-b48c-30a7199c4554";
const VARLIB_LUKS: &str = "977ff76c-66cb-420f-b3b0-593c138a9a62";
const SWAP_LUKS: &str = "2ddd1a9e-4759-4569-98be-3f0c21355c59";
/// The XFS root's UUID (run 7's), and the two f2fs ones.
const ROOT_XFS: &str = "3d9d2c18-aff5-4cf3-b8d6-92c0318f0e19";
const HOME_F2FS: &str = "0e170000-0000-4000-8000-00000000f2f1";
const VARLIB_F2FS: &str = "0e170000-0000-4000-8000-00000000f2f2";
/// The f2fs feature bits run 7's /home and /var/lib have: encrypt,
/// extra_attr, inode_checksum, sb_checksum, compression.
const F2FS_FEATURES: u32 = 0x0001 | 0x0008 | 0x0020 | 0x0800 | 0x2000;
/// Nitrux 7.0.0's /etc/os-release (the ISO's).
pub(crate) const OS_RELEASE: &str = "PRETTY_NAME=\"Nitrux 7.0.0\"\nNAME=\"Nitrux\"\nVERSION_ID=\"7.0.0\"\nVERSION=\"7.0.0\"\nID=nitrux\nID_LIKE=linux\nHOME_URL=\"https://nxos.org/\"\nSUPPORT_URL=\"https://nxos.org/\"\nBUG_REPORT_URL=\"https://github.com/Nitrux/nitrux-bug-tracker\"\nVERSION_CODENAME=nitrux\n";
/// overlay's options for `/` and every /System bind of it.
const OVL: &str = "rw,lowerdir=/media/root-ro,upperdir=/media/root-rw//overlay,workdir=/media/root-rw/overlay-workdir/_,uuid=on";
const F2FS_OPTS: &str = "rw,lazytime,background_gc=on,gc_merge,nodiscard,user_xattr,inline_xattr,acl,inline_data,inline_dentry,flush_merge,barrier,extent_cache,mode=adaptive,active_logs=6,alloc_mode=default,checkpoint_merge,fsync_mode=posix,compress_algorithm=zstd:6,compress_log_size=2,compress_chksum,compress_mode=fs,atgc,memory=normal,errors=continue,lookup_mode=perf";

/// A UUID's 16 bytes in the order they are written.
fn uuid_bytes(u: &str) -> Vec<u8> {
    let h = u.replace('-', "");
    (0..16)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// `xfs::sample::image` labelled `NX_ROOT`, with the root's UUID.
fn root_xfs() -> Vec<u8> {
    let mut s = xfs::sample::image("NX_ROOT");
    s[32..48].copy_from_slice(&uuid_bytes(ROOT_XFS));
    s
}

/// `f2fs::sample::image` with LABEL, UUID and run 7's features.
fn f2fs_fs(label: &str, uuid: &str) -> Vec<u8> {
    let mut s = f2fs::sample::image(label, F2FS_FEATURES);
    s[1024 + 108..1024 + 124].copy_from_slice(&uuid_bytes(uuid));
    s
}

/// A LUKS2 header as Calamares's kpmcore and luksbootkeyfile leave it:
/// two argon2id keyslots (the passphrase, then `/crypto_keyfile.bin`),
/// 512-byte sectors, no token, no label.
fn luks2(uuid: &str) -> Vec<u8> {
    let mut img = luks::sample::luks2_plain(uuid, "");
    let slot = |t: u32| {
        format!(
            r#"{{"type":"luks2","key_size":64,"af":{{"type":"luks1","stripes":4000,"hash":"sha256"}},"area":{{"type":"raw","offset":"{}","size":"258048","encryption":"aes-xts-plain64","key_size":64}},"kdf":{{"type":"argon2id","time":{t},"memory":1048576,"cpus":4,"salt":"c2FsdA=="}}}}"#,
            if t == 6 { 32768 } else { 290_816 }
        )
    };
    let json = format!(
        r#"{{"keyslots":{{"0":{},"1":{}}},"tokens":{{}},"segments":{{"0":{{"type":"crypt","offset":"16777216","size":"dynamic","iv_tweak":"0","encryption":"aes-xts-plain64","sector_size":512}}}},"digests":{{"0":{{"type":"pbkdf2","keyslots":["0","1"],"segments":["0"],"hash":"sha256","iterations":1000,"salt":"eA==","digest":"eA=="}}}},"config":{{"json_size":"12288","keyslots_size":"16744448"}}}}"#,
        slot(6),
        slot(5)
    );
    for off in [4096usize, 16384 + 4096] {
        let area = &mut img[off..off + 12288];
        area.fill(0);
        area[..json.len()].copy_from_slice(json.as_bytes());
    }
    img
}

/// The installer's fstab (Calamares's fstab module, run 7's bootstrap.log).
fn fstab() -> String {
    format!(
        "# /etc/fstab: static file system information.\n#\n# Use 'blkid' to print the universally unique identifier for a device; this may\n# be used with UUID= as a more robust way to name devices that works even if\n# disks are added and removed. See fstab(5).\n#\n# <file system> <mount point> <type>  <options>  <dump>  <pass>\nUUID=D7A1-35C1                            /boot/efi      vfat    umask=0077 0 2\n/dev/mapper/luks-{ROOT_LUKS} /              xfs     defaults,inode64,discard 0 1\n/dev/mapper/luks-{HOME_LUKS} /home          f2fs    defaults,compress_algorithm=zstd:6,compress_chksum,atgc,gc_merge,lazytime 0 2\n/dev/mapper/luks-{VARLIB_LUKS} /var/lib       f2fs    defaults,compress_algorithm=zstd:6,compress_chksum,atgc,gc_merge,lazytime 0 2\n/dev/mapper/luks-{SWAP_LUKS} swap           swap    defaults   0 0\ntmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0\n"
    )
}

/// overlayroot's rewrite of it, the running system's /etc/fstab (run 7).
fn fstab_rewritten() -> String {
    format!(
        "#\n#  This fstab is for overlayroot. You can find the real file at\n#  /media/root-ro/etc/fstab\n#  The original entry for '/' and other mounts has been updated to be placed\n#  under /media/root-ro.\n#  To permanently modify this (or any other file), you should change-root into\n#  a writable view of the underlying filesystem using:\n#      sudo overlayroot-chroot\n#\n# /etc/fstab: static file system information.\n#\n# <file system> <mount point> <type>  <options>  <dump>  <pass>\nUUID=D7A1-35C1 /boot/efi vfat umask=0077 0 2 # overlayroot:fs-unsupported\n#/dev/mapper/luks-{ROOT_LUKS} /media/root-ro/ xfs ro,defaults,inode64,discard,noauto 0 1\n/media/root-ro/ / overlay lowerdir=/media/root-ro/,upperdir=/media/root-rw/overlay/ 0 1\n/dev/mapper/luks-{HOME_LUKS} /home f2fs defaults,compress_algorithm=zstd:6,compress_chksum,atgc,gc_merge,lazytime 0 2\n/dev/mapper/luks-{VARLIB_LUKS} /var/lib f2fs defaults,compress_algorithm=zstd:6,compress_chksum,atgc,gc_merge,lazytime 0 2\n/dev/mapper/luks-{SWAP_LUKS} swap swap defaults 0 0\ntmpfs /tmp tmpfs defaults,noatime,mode=1777 0 0 # overlayroot:fs-virtual\n"
    )
}

fn crypttab() -> String {
    let line = |u: &str| format!("luks-{u} UUID={u}     /crypto_keyfile.bin luks\n");
    format!(
        "# /etc/crypttab: mappings for encrypted partitions.\n#\n# <name>               <device>                         <password> <options>\n{}{}{}{}",
        line(ROOT_LUKS),
        line(HOME_LUKS),
        line(VARLIB_LUKS),
        line(SWAP_LUKS)
    )
}

/// openrcdmcryptcfg's /etc/conf.d/dmcrypt (which Nitrux's own dmcrypt
/// service doesn't read).
fn dmcrypt() -> String {
    let e = |u: &str| {
        format!("\ntarget=luks-{u}\nsource=/dev/disk/by-uuid/{u}\nkey=/crypto_keyfile.bin\n")
    };
    format!("{}{}", e(HOME_LUKS), e(VARLIB_LUKS))
}

/// The kernel line's parameters after BOOT_IMAGE= (grubcfg's, shortened).
fn kernel_line() -> String {
    format!(
        "root=UUID={ROOT_XFS} apparmor=1 overlayroot=tmpfs:swap=1,recurse=0 quiet cryptdevice=UUID={ROOT_LUKS}:luks-{ROOT_LUKS} root=/dev/mapper/luks-{ROOT_LUKS} splash resume=/dev/mapper/luks-{SWAP_LUKS}"
    )
}

/// grub.cfg as grub-mkconfig and Nitrux's update-grub leave it (no `ro`):
/// 10_linux's entry and its submenu, the NUTS rescue entry (42_nx_rescue)
/// and the Intel Xe submenu (43_intel_xe_mode).
fn grub_cfg() -> String {
    let hex = ROOT_LUKS.replace('-', "");
    let head = format!(
        "\tinsmod part_gpt\n\tinsmod cryptodisk\n\tinsmod luks2\n\tinsmod xfs\n\tcryptomount -u {ROOT_LUKS}\n\tset root='cryptouuid/{hex}'\n\tsearch --no-floppy --fs-uuid --set=root --hint='cryptouuid/{hex}'  {ROOT_XFS}\n"
    );
    let k = KV;
    let line = kernel_line().replacen(&format!("root=UUID={ROOT_XFS} "), "", 1);
    format!(
        "insmod part_gpt\ninsmod cryptodisk\ninsmod luks2\ninsmod xfs\ncryptomount -u {ROOT_LUKS}\nset root='cryptouuid/{hex}'\nsearch --no-floppy --fs-uuid --set=root --hint='cryptouuid/{hex}'  {ROOT_XFS}\nmenuentry 'Nitrux GNU/Linux' --class nitrux --class gnu-linux --class gnu --class os $menuentry_id_option 'gnulinux-simple-{ROOT_XFS}' {{\n{head}\techo\t'Loading Linux {k} ...'\n\tlinux\t/boot/vmlinuz-{k} root=UUID={ROOT_XFS}   {line}\n\techo\t'Loading initial ramdisk ...'\n\tinitrd\t/boot/initrd.img-{k}\n}}\nsubmenu 'Advanced options for Nitrux GNU/Linux' $menuentry_id_option 'gnulinux-advanced-{ROOT_XFS}' {{\n\tmenuentry 'Nitrux GNU/Linux, with Linux {k}' --class nitrux $menuentry_id_option 'gnulinux-{k}-advanced-{ROOT_XFS}' {{\n{head}\t\tlinux\t/boot/vmlinuz-{k} root=UUID={ROOT_XFS}   {line}\n\t\tinitrd\t/boot/initrd.img-{k}\n\t}}\n}}\nmenuentry 'Enter Rescue Mode (Restore NUTS Backup)' --class nitrux --class gnu-linux --class gnu --class os {{\n    insmod part_gpt\n    insmod xfs\n    search --no-floppy --label --set=root NX_ROOT\n    echo 'Loading Rescue Mode...'\n    linux /boot/vmlinuz-{k} root=LABEL=NX_ROOT  nx_rescue=1\n    initrd /boot/initrd.img-{k}\n}}\nsubmenu 'Nitrux [Intel Xe mode]' {{\n  menuentry 'Nitrux [Intel Xe mode] ({k})' {{\n    search --no-floppy --fs-uuid --set=root {ROOT_XFS}\n    linux /boot/vmlinuz-{k} apparmor=1 i915.force_probe=!* xe.force_probe=* overlayroot=tmpfs:swap=1,recurse=0 root=UUID={ROOT_XFS}\n    initrd /boot/initrd.img-{k}\n  }}\n}}\n"
    )
}

/// What Nitrux mounts, as run 7's findmnt shows it: `/` the overlay
/// (overlayroot), the XFS read-only at /media/root-ro, the tmpfs upper,
/// the ESP, /home and /var/lib, /tmp, and mountbinds' /System/* and /Users.
fn mountinfo() -> String {
    let rw = "rw,relatime";
    let mut m = format!(
        "22 1 0:27 / / {rw} shared:1 - overlay overlayroot {OVL}\n\
         23 22 0:21 / /sys rw,nosuid,nodev,noexec,relatime shared:2 - sysfs sysfs rw\n\
         24 22 0:5 / /dev rw,nosuid,relatime shared:3 - devtmpfs udev rw,size=3973900k,mode=755\n\
         25 22 0:25 / /run rw,nosuid,nodev,noexec,relatime shared:4 - tmpfs tmpfs rw,size=262144k,mode=755\n\
         26 22 0:20 / /proc {rw} shared:5 - proc proc rw\n\
         27 22 254:0 / /media/root-ro ro,relatime shared:6 - xfs /dev/mapper/luks-{ROOT_LUKS} ro,inode64,logbufs=8,logbsize=32k,noquota\n\
         28 22 0:26 / /media/root-rw rw,nosuid,nodev,noexec,relatime shared:7 - tmpfs tmpfs-root rw,mode=755,inode64\n\
         29 22 259:1 / /boot/efi {rw} shared:8 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n\
         30 22 254:1 / /home {rw},lazytime shared:9 - f2fs /dev/mapper/luks-{HOME_LUKS} {F2FS_OPTS}\n\
         31 22 254:2 / /var/lib {rw},lazytime shared:10 - f2fs /dev/mapper/luks-{VARLIB_LUKS} {F2FS_OPTS}\n\
         32 22 0:30 / /tmp rw,noatime shared:11 - tmpfs tmpfs rw,inode64\n\
         33 22 0:5 / /System/Devices rw,nosuid,relatime shared:3 - devtmpfs udev rw,size=3973900k,mode=755\n"
    );
    for (i, (dir, at)) in [
        ("/boot", "/System/Boot"),
        ("/etc", "/System/Configuration"),
        ("/usr/sbin", "/System/Binaries/Administrative"),
        ("/usr/bin", "/System/Binaries/Standard"),
        ("/opt", "/System/Binaries/Optional"),
        ("/mnt", "/System/Filesystems/Internal"),
        ("/media", "/System/Filesystems/External"),
        ("/usr/lib", "/System/Libraries"),
        ("/usr/share", "/System/Shareable"),
        ("/var", "/System/Variable"),
    ]
    .iter()
    .enumerate()
    {
        m.push_str(&format!(
            "{} 22 0:27 {dir} {at} {rw} shared:1 - overlay overlayroot {OVL}\n",
            34 + i
        ));
    }
    m.push_str(&format!(
        "44 22 254:1 / /Users {rw},lazytime shared:9 - f2fs /dev/mapper/luks-{HOME_LUKS} {F2FS_OPTS}\n"
    ));
    m
}

/// A file that is the same in the merged `/` and in the real root at
/// /media/root-ro (one written through, or one this boot didn't change).
fn both(t: &Tree, path: &str, content: impl AsRef<[u8]>) {
    t.file(path, content.as_ref())
        .file(&format!("/media/root-ro{path}"), content.as_ref());
}

/// The running Nitrux of rehearsal 7, in small.
fn tree() -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-nitrux");
    let mut img = vec![0u8; 100 * MIB];
    // (start, last) sectors: the ESP, NX_ROOT, NX_HOME, NX_VAR_LIB, SWAP.
    let parts: [(&str, &str, u64, u64, &str); 5] = [
        (ESP, ESP_PART, 2048, 34815, "ESP"),
        (LINUX, "0e170000-0000-4000-8000-000000000002", 34816, 83967, "NX_ROOT"),
        (LINUX, "0e170000-0000-4000-8000-000000000003", 83968, 149_503, "NX_HOME"),
        (LINUX, "0e170000-0000-4000-8000-000000000004", 149_504, 182_271, "NX_VAR_LIB"),
        (LINUX, "0e170000-0000-4000-8000-000000000005", 182_272, 204_766, "SWAP"),
    ];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "0e170000-0000-4000-8000-00000000d15c",
            parts: parts.iter().map(|p| (p.0, p.1, p.2, p.3, 0, p.4)).collect(),
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, ESP_ID, ""));
    for (i, u) in [ROOT_LUKS, HOME_LUKS, VARLIB_LUKS, SWAP_LUKS].iter().enumerate() {
        put(&mut img, parts[i + 1].2 as usize, &luks2(u));
    }
    t.disk("nvme0n1", "259:0", &img, 512);
    for (i, (_, _, start, last, _)) in parts.iter().enumerate() {
        let n = i + 1;
        t.partition(
            "nvme0n1",
            &format!("nvme0n1p{n}"),
            &format!("259:{n}"),
            n as u32,
            *start,
            last - start + 1,
            &img,
        );
    }
    t.file("/sys/block/nvme0n1/device/model", "QEMU NVMe Ctrl\n")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../nvme0n1p1");
    let volumes = [
        (ROOT_LUKS, "nvme0n1p2", root_xfs()),
        (HOME_LUKS, "nvme0n1p3", f2fs_fs("NX_HOME", HOME_F2FS)),
        (VARLIB_LUKS, "nvme0n1p4", f2fs_fs("NX_VAR_LIB", VARLIB_F2FS)),
        (SWAP_LUKS, "nvme0n1p5", misc::sample::swap(1024, "swap")),
    ];
    for (i, (uuid, part, content)) in volumes.iter().enumerate() {
        let dm = format!("dm-{i}");
        let name = format!("luks-{uuid}");
        t.disk(&dm, &format!("254:{i}"), content, 512)
            .file(&format!("/sys/block/{dm}/dm/name"), format!("{name}\n"))
            .file(
                &format!("/sys/block/{dm}/dm/uuid"),
                format!("CRYPT-LUKS2-{}-{name}\n", uuid.replace('-', "")),
            )
            .file(&format!("/sys/block/{dm}/slaves/{part}"), "")
            .file(&format!("/sys/block/nvme0n1/{part}/holders/{dm}"), "")
            .symlink(&format!("/dev/mapper/{name}"), &format!("../{dm}"))
            .symlink(&format!("/dev/disk/by-uuid/{uuid}"), &format!("../../{part}"));
    }
    let k = KV;
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.file("/proc/self/mountinfo", mountinfo())
        .file(
            "/proc/swaps",
            "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/dm-3                               partition\t4194300\t\t0\t\t-1\n",
        )
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} {}\n", kernel_line()))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "nxtest\n")
        .file("/etc/fstab", fstab_rewritten())
        .file("/media/root-ro/etc/fstab", fstab())
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0002"),
            efi_load_option("Nitrux", 1, 2048, 32768, ESP_PART, "\\EFI\\Nitrux\\grubx64.efi"),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/boot/efi/EFI/Nitrux/grubx64.efi", vec![2u8; 400])
        .dir("/boot/efi/EFI/boot")
        .dir("/media/root-ro/boot/efi")
        .dir("/media/root-rw/overlay/etc")
        .dir("/System/Boot")
        .dir("/Users");
    both(&t, "/etc/os-release", OS_RELEASE);
    both(&t, "/etc/hostname", "nxtest\n");
    both(&t, "/etc/crypttab", crypttab());
    both(&t, "/etc/conf.d/dmcrypt", dmcrypt());
    both(&t, "/crypto_keyfile.bin", vec![7u8; 2048]);
    both(&t, "/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_TIMEOUT=1\nGRUB_DISTRIBUTOR='Nitrux'\nGRUB_CMDLINE_LINUX_DEFAULT='apparmor=1 overlayroot=tmpfs:swap=1,recurse=0 quiet'\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_ENABLE_CRYPTODISK=y\nGRUB_DISABLE_RECOVERY=\"true\"\nGRUB_DISABLE_OS_PROBER=false\n");
    both(&t, "/etc/initramfs-tools/initramfs.conf", "MODULES=dep\nCOMPRESS=zstd\n");
    both(&t, &format!("/boot/vmlinuz-{k}"), vec![b'k'; 19]);
    both(&t, &format!("/boot/initrd.img-{k}"), vec![b'i'; 24]);
    both(&t, &format!("/boot/config-{k}"), "");
    both(&t, &format!("/boot/System.map-{k}"), "");
    both(&t, "/boot/grub/grub.cfg", grub_cfg());
    both(&t, "/boot/grub/x86_64-efi/normal.mod", "x");
    both(&t, "/usr/sbin/update-grub", "#!/bin/sh\n");
    both(&t, "/usr/sbin/update-initramfs", "#!/bin/sh\n");
    t.symlink("/lib", "usr/lib")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .symlink("/media/root-ro/lib", "usr/lib")
        .dir(&format!("/media/root-ro/usr/lib/modules/{k}/kernel"));
    t
}

/// The dump of `tree()`.
pub(super) fn nitrux_dump() -> Value {
    run(&tree(), true, FakeRunner::default())
}

fn plan(v: &Value, extra: &[&str]) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json"].iter().chain(extra).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "nvme1n1".into())],
            ..Mapping::default()
        },
    )
}

fn stage(b: &Built, st: Stage) -> String {
    b.stage(st).iter().map(Cmd::shell).collect()
}

/// The dump of `tree()` changed by EDIT.
fn dump_with(edit: impl FnOnce(&Tree)) -> Value {
    let t = tree();
    edit(&t);
    run(&t, true, FakeRunner::default())
}

fn paths(v: &Value) -> Vec<String> {
    arr(v, &["storage", "backup_sources"])
        .iter()
        .filter_map(|b| b.str_at(&["path"]).map(str::to_string))
        .collect()
}

fn warnings(v: &Value) -> Vec<String> {
    arr(v, &["warnings"])
        .iter()
        .filter_map(|w| w.as_str().map(str::to_string))
        .collect()
}

/// Run 7 as dump reads it: the real root read at /media/root-ro as `/`,
/// /home, /var/lib and the ESP; never the overlay, its tmpfs upper or
/// mountbinds' /System/* and /Users; fstab, crypttab and dmcrypt the real
/// root's; `boot.nitrux`; no dpkg database, and nothing said of that.
#[test]
fn nitrux_dump_tree() {
    let v = nitrux_dump();
    assert_eq!(paths(&v), ["/", "/boot/efi", "/home", "/var/lib"]);
    let root = &arr(&v, &["storage", "backup_sources"])[0];
    assert_eq!(root.str_at(&["from"]), Some("/media/root-ro"));
    assert_eq!(root.str_at(&["device"]), Some("dm-0"));
    assert_eq!(root.str_at(&["fstype"]), Some("xfs"));
    assert_eq!(root.str_at(&["note"]), Some(crate::nitrux::ROOT_NOTE));
    assert_eq!(v.str_at(&["storage", "physical_root"]), Some("/media/root-ro"));
    for b in arr(&v, &["storage", "backup_sources"]) {
        let from = b.str_at(&["from"]).unwrap_or_default();
        assert!(!from.starts_with("/media/root-rw") && !from.starts_with("/System") && from != "/Users", "{from}");
    }
    // The installer's fstab, not overlayroot's rewrite.
    let fstab = arr(&v, &["storage", "fstab"]);
    let at = |f: &str| fstab.iter().find(|e| e.str_at(&["file"]) == Some(f));
    assert_eq!(at("/").and_then(|e| e.str_at(&["type"])), Some("xfs"));
    assert_eq!(at("/").and_then(|e| e.str_at(&["resolves_to"])), Some("dm-0"));
    assert!(at("/media/root-ro").is_none());
    assert_eq!(arr(&v, &["storage", "crypttab"]).len(), 4);
    assert_eq!(arr(&v, &["storage", "dmcrypt", "entries"]).len(), 2);
    let n = v.at(&["boot", "nitrux"]).unwrap();
    assert_eq!(n.str_at(&["mode"]), Some("overlayroot"));
    assert_eq!(n.str_at(&["overlayroot"]), Some("tmpfs:swap=1,recurse=0"));
    assert_eq!(n.str_at(&["lower"]), Some("/media/root-ro"));
    assert_eq!(n.str_at(&["root_uuid"]), Some(ROOT_XFS));
    assert_eq!(n.str_at(&["root_label"]), Some("NX_ROOT"));
    assert_eq!(n.str_at(&["root_luks_uuid"]), Some(ROOT_LUKS));
    assert_eq!(n.str_at(&["home_uuid"]), Some(HOME_F2FS));
    assert_eq!(n.str_at(&["var_lib_uuid"]), Some(VARLIB_F2FS));
    assert_eq!(n.str_at(&["home_label"]), Some("NX_HOME"));
    assert_eq!(n.str_at(&["var_lib_label"]), Some("NX_VAR_LIB"));
    assert_eq!(n.str_at(&["esp_uuid"]), Some("D7A1-35C1"));
    assert_eq!(n.at(&["grub_efi"]).and_then(Value::as_bool), Some(true));
    assert!(arr(n, &["refusals"]).is_empty());
    assert!(arr(n, &["nuts"]).is_empty());
    assert_eq!(crate::nitrux::refusal(&v), None);
    // No dpkg database: an empty package list, and no word of damage.
    let pk = v.at(&["boot", "packages"]).unwrap();
    assert!(pk.as_object().is_none_or(Vec::is_empty) && pk.as_array().is_none_or(Vec::is_empty), "{}", pk.compact());
    let w = warnings(&v);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].starts_with("Nitrux: the LUKS2 header of nvme0n1p2, nvme0n1p3, nvme0n1p4, nvme0n1p5 isn't kept"), "{w:?}");
    // The merged crypttab changed this boot (unsaved): the real root's is read.
    let v = dump_with(|t| {
        t.file("/etc/crypttab", "# changed in the overlay\n");
    });
    assert_eq!(arr(&v, &["storage", "crypttab"]).len(), 4);
}

/// What dump refuses, and what it only warns of.
#[test]
fn nitrux_dump_refusals() {
    let refused = |v: &Value, want: &str| {
        let r = crate::nitrux::refusal(v).unwrap_or_default();
        assert!(r.contains(want), "{want}: {r:?} {:?}", warnings(v));
        let b = plan(v, &[]);
        assert!(b.problems.iter().any(|p| p.starts_with("the dump refused this system: Nitrux") && p.contains(want)), "{:?}", b.problems);
    };
    // NUTS applying an update: its lock with nuts-helper alive (or its
    // overlayroot-chroot, a shell script), by either path; nuts-agent.
    const HELPER: &str = "/usr/lib/x86_64-linux-gnu/libexec/nuts-helper\0";
    refused(
        &dump_with(|t| { t.file("/run/nuts-cpp.lock", "").file("/proc/900/cmdline", HELPER); }),
        "/run/nuts-cpp.lock is there and nuts-helper (pid 900) is running",
    );
    refused(
        &dump_with(|t| { t.file("/var/run/nuts-cpp.lock", "").file("/proc/901/cmdline", "/bin/sh\0/usr/sbin/overlayroot-chroot\0/usr/sbin/nuts-agent\0/run/nuts-agent-params.ini\0"); }),
        "/var/run/nuts-cpp.lock is there and overlayroot-chroot (pid 901) is running",
    );
    refused(
        &dump_with(|t| { t.file("/proc/4242/cmdline", "/usr/sbin/nuts-agent\0/run/nuts-agent-params.ini\0"); }),
        "nuts-agent is running (pid 4242)",
    );
    // A stale lock (its helper killed since this start): a warning.
    let v = dump_with(|t| { t.file("/run/nuts-cpp.lock", ""); });
    assert_eq!(crate::nitrux::refusal(&v), None);
    assert!(warnings(&v).iter().any(|w| w.contains("/run/nuts-cpp.lock is there, but no NUTS process is running")), "{:?}", warnings(&v));
    // nuts-helper idle (a D-Bus service), no lock: nothing.
    let v = dump_with(|t| { t.file("/proc/900/cmdline", HELPER); });
    assert_eq!(crate::nitrux::refusal(&v), None);
    assert!(arr(&v, &["boot", "nitrux", "nuts"]).is_empty());
    // An overlayroot-chroot session, or xfsdump writing NUTS's backup: warnings.
    let v = dump_with(|t| {
        t.file("/proc/950/cmdline", "/bin/sh\0/usr/sbin/overlayroot-chroot\0")
            .file("/proc/951/cmdline", "/usr/sbin/xfsdump\0-l\0000\0");
    });
    assert_eq!(crate::nitrux::refusal(&v), None);
    let w = warnings(&v);
    assert!(w.iter().any(|w| w.contains("overlayroot-chroot is running (pid 950)")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("xfsdump is running (pid 951)")), "{w:?}");
    // NUTS's agent's mounts of NX_HOME and NX_VAR_LIB inside the real root,
    // left after an update: not read twice, nor restored into the XFS.
    let v = dump_with(|t| {
        t.file(
            "/proc/self/mountinfo",
            format!(
                "{}45 27 254:1 / /media/root-ro/home rw,relatime - f2fs /dev/mapper/luks-{HOME_LUKS} {F2FS_OPTS}\n46 27 254:2 / /media/root-ro/var/lib rw,relatime - f2fs /dev/mapper/luks-{VARLIB_LUKS} {F2FS_OPTS}\n",
                mountinfo()
            ),
        );
    });
    assert_eq!(crate::nitrux::refusal(&v), None);
    assert_eq!(paths(&v), ["/", "/boot/efi", "/home", "/var/lib"]);
    assert!(plan(&v, &[]).problems.is_empty());
    // Another filesystem mounted there: refused.
    refused(
        &dump_with(|t| {
            t.file("/proc/self/mountinfo", format!("{}45 27 259:2 / /media/root-ro/mnt rw,relatime - ext4 /dev/nvme0n1p2 rw\n", mountinfo()));
        }),
        "/media/root-ro/mnt (nvme0n1p2) is mounted inside the real root",
    );
    // Another overlay, or none on the kernel line.
    refused(
        &dump_with(|t| { t.file("/proc/self/mountinfo", mountinfo().replace("lowerdir=/media/root-ro", "lowerdir=/sysroot")); }),
        "isn't NX Overlayroot's tmpfs root",
    );
    refused(
        &dump_with(|t| { t.file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{KV} root=UUID={ROOT_XFS} quiet\n")); }),
        "overlayroot=(none)",
    );
    // /var/lib not mounted.
    let mi: String = mountinfo().lines().filter(|l| !l.contains(" /var/lib ")).map(|l| format!("{l}\n")).collect();
    refused(&dump_with(|t| { t.file("/proc/self/mountinfo", &mi); }), "nothing is mounted at /var/lib");
    // /Users a bind of another of the tree's filesystems: left out all the
    // same (one of a filesystem outside the tree: nitrux::tests).
    let v = dump_with(|t| { t.file("/proc/self/mountinfo", mountinfo().replace("44 22 254:1 / /Users", "44 22 254:2 / /Users")); });
    assert_eq!(crate::nitrux::refusal(&v), None);
    assert_eq!(paths(&v), ["/", "/boot/efi", "/home", "/var/lib"]);
    // An update applied, not yet started: a warning.
    let v = dump_with(|t| { t.file("/run/nuts-cpp-pending-reboot", ""); });
    assert_eq!(crate::nitrux::refusal(&v), None);
    assert!(warnings(&v).iter().any(|w| w.contains("NUTS applied an update")), "{:?}", warnings(&v));
    assert_eq!(arr(&v, &["boot", "nitrux", "nuts"]).len(), 1);
}

/// Run 7's mounts booted with overlayroot=disabled: the XFS at `/`, the
/// same binds.
fn mountinfo_disabled() -> String {
    mountinfo()
        .lines()
        .filter(|l| !l.contains(" /media/root-r"))
        .map(|l| {
            let l = l
                .replace(" 0:27 ", " 254:0 ")
                .replace(&format!("overlay overlayroot {OVL}"), &format!("xfs /dev/mapper/luks-{ROOT_LUKS} rw,inode64,logbufs=8,logbsize=32k,noquota"));
            format!("{l}\n")
        })
        .collect()
}

/// overlayroot=disabled: an ordinary system, read at `/`; and the restore
/// is the same.
#[test]
fn nitrux_overlayroot_disabled() {
    let v = dump_with(|t| {
        t.file("/proc/self/mountinfo", mountinfo_disabled())
            .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{KV} {} overlayroot=disabled\n", kernel_line()))
            .file("/etc/fstab", fstab());
    });
    assert_eq!(paths(&v), ["/", "/boot/efi", "/home", "/var/lib"]);
    let root = &arr(&v, &["storage", "backup_sources"])[0];
    assert_eq!(root.str_at(&["from"]), Some("/"));
    assert_eq!(root.str_at(&["note"]), None);
    let n = v.at(&["boot", "nitrux"]).unwrap();
    assert_eq!(n.str_at(&["mode"]), Some("plain"));
    assert_eq!(n.str_at(&["overlayroot"]), Some("disabled"));
    assert_eq!(n.str_at(&["root_uuid"]), Some(ROOT_XFS));
    assert_eq!(crate::nitrux::refusal(&v), None);
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(!b.notes.iter().any(|x| x == crate::nitrux::ROOT_NOTE));
}

/// The plan: the source's LUKS2 containers, XFS and f2fs (every feature,
/// the UUIDs and labels kept); a boot stage that regenerates nothing and
/// runs nothing in the restored tree; the source's UEFI entry.
#[test]
fn nitrux_plan() {
    let v = nitrux_dump();
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.codes.is_empty());
    assert!(b.notes.iter().any(|x| x == crate::load::nitrux::KEPT), "{:?}", b.notes);
    assert!(b.notes.iter().any(|x| x == crate::nitrux::ROOT_NOTE), "{:?}", b.notes);
    let assemble = stage(&b, Stage::Assemble);
    for u in [ROOT_LUKS, HOME_LUKS, VARLIB_LUKS, SWAP_LUKS] {
        assert!(assemble.contains(&format!("--type=luks2 ")) && assemble.contains(&format!("--uuid={u} ")), "{u}");
    }
    let format = stage(&b, Stage::Format);
    assert!(format.contains(&format!("uuid={ROOT_XFS},")) && format.contains(&format!("-L NX_ROOT /dev/mapper/luks-{ROOT_LUKS}")), "{format}");
    for (u, l, luks) in [(HOME_F2FS, "NX_HOME", HOME_LUKS), (VARLIB_F2FS, "NX_VAR_LIB", VARLIB_LUKS)] {
        assert!(
            format.contains(&format!("mkfs.f2fs -f -q -U {u} -l {l} -O encrypt,extra_attr,inode_checksum,sb_checksum,compression /dev/mapper/luks-{luks}")),
            "{format}"
        );
    }
    assert!(format.contains("mkfs.fat -F 32 -i D7A135C1 "), "{format}");
    let mount = stage(&b, Stage::Mount);
    assert!(mount.contains(&format!("mount -t xfs -o inode64,discard /dev/mapper/luks-{ROOT_LUKS} /mnt/bko-target\n")), "{mount}");
    assert!(mount.contains("/mnt/bko-target/var/lib\n") && mount.contains("/mnt/bko-target/home\n") && mount.contains("/mnt/bko-target/boot/efi\n"));
    let boot = stage(&b, Stage::Boot);
    let run: String = boot.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n");
    for no in ["chroot", "update-grub", "update-initramfs", "grub-install", "grub-mkconfig", "mount --rbind"] {
        assert!(!run.contains(no), "{no}: {boot}");
    }
    assert!(boot.contains("Nitrux: $n kernels"), "{boot}");
    assert!(boot.contains("luksAddKey --key-file=/run/bko-holt/keys/luks-"), "{boot}");
    // The key file's keyslot costs what the source's keyslot 1 did and
    // keeps its number (the user's decision, 2026-12-15; HoltTest nx1 had
    // cryptsetup's benchmark there): the temporary key's keyslot is 0.
    let cost = "--pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=5 --key-slot=1";
    for u in [ROOT_LUKS, HOME_LUKS, VARLIB_LUKS] {
        assert!(
            boot.contains(&format!("cryptsetup luksAddKey --key-file=/run/bko-holt/keys/luks-{u} {cost} ")),
            "{u}: {boot}"
        );
    }
    assert!(!b.notes.iter().any(|n| n.contains("benchmarked")), "{:?}", b.notes);
    assert!(b.pbkdf_memory.iter().all(|(_, m)| *m == 1_048_576) && !b.pbkdf_memory.is_empty());
    // --key-file (the typed passphrase): luksFormat's keyslot 0 is its; the
    // key file's is added beside it, keyslot 1, at that cost.
    // Without --key-file the temporary key goes in keyslot 2, which the
    // source doesn't use, so the key file takes its own 1.
    let asm = stage(&b, Stage::Assemble);
    for u in [ROOT_LUKS, HOME_LUKS, VARLIB_LUKS] {
        assert!(asm.contains(&format!("--uuid={u} --key-slot=2 --key-file=/run/bko-holt/keys/luks-{u} ")), "{u}: {asm}");
    }
    let gb = plan(&v, &["--key-file", &format!("luks-{ROOT_LUKS}=/root/disk-passphrase")]);
    // With it, luksFormat's keyslot is cryptsetup's 0, its key's.
    assert!(stage(&gb, Stage::Assemble).contains(&format!("--uuid={ROOT_LUKS} --key-file=/root/disk-passphrase ")));
    let given = stage(&gb, Stage::Boot);
    assert!(
        given.contains(&format!("cryptsetup luksAddKey --key-file=/root/disk-passphrase {cost} ")),
        "{given}"
    );
    // A third keyslot no token names: which one the key file opens can't
    // be told, so cryptsetup's benchmark, and a coded note says so.
    let mut three = v.clone();
    for p in three
        .at_mut(&["storage", "disks", "0", "partitions"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
    {
        if p.at(&["content", "uuid"]).and_then(Value::as_str) == Some(ROOT_LUKS) {
            let ks = p.at_mut(&["content", "keyslots"]).and_then(Value::as_array_mut).unwrap();
            let mut k = ks[1].clone();
            k.put("id", "2");
            ks.push(k);
        }
    }
    let b3 = plan(&three, &[]);
    // The temporary key past the source's three keyslots.
    assert!(stage(&b3, Stage::Assemble).contains(&format!("--key-slot=3 --key-file=/run/bko-holt/keys/luks-{ROOT_LUKS} ")));
    let boot3 = stage(&b3, Stage::Boot);
    assert!(boot3.contains(&format!("cryptsetup luksAddKey --key-file=/run/bko-holt/keys/luks-{ROOT_LUKS} /dev/")), "{boot3}");
    assert!(boot3.contains(&format!("cryptsetup luksAddKey --key-file=/run/bko-holt/keys/luks-{HOME_LUKS} {cost} ")), "{boot3}");
    let n = b3
        .note_codes
        .iter()
        .find(|n| n.text.contains("the keyslot of the restored key file /crypto_keyfile.bin, if one is added (none is when the key given opens the container already), gets cryptsetup's default PBKDF, benchmarked here"))
        .expect("a note");
    assert_eq!(n.code, crate::load::codes::NoteCode::LuksPbkdf);
    assert!(n.text.ends_with("2 could be the key file's (1, 2), and the dump doesn't say which it opens"), "{}", n.text);
    assert!(boot.contains(" /mnt/bko-target/crypto_keyfile.bin"), "{boot}");
    assert!(
        boot.contains("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label Nitrux --loader '\\EFI\\Nitrux\\grubx64.efi'"),
        "{boot}"
    );
    assert!(boot.contains("log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt"), "{boot}");
    assert!(!stage(&plan(&v, &["--no-nvram"]), Stage::Boot).contains("efibootmgr"));
    let _ = plan_text(&b);
}

/// Changed UUIDs are refused (decision 5), and so is a dump without
/// `boot.nitrux`.
#[test]
fn nitrux_plan_refusals() {
    let v = nitrux_dump();
    let b = plan(&v, &["--new-uuids"]);
    assert!(b.problems.iter().any(|p| p.starts_with("Nitrux with --new-uuids isn't restored")), "{:?}", b.problems);
    let mut w = v.clone();
    if let Some(Value::Obj(boot)) = w.get_mut("boot") {
        boot.retain(|(k, _)| k != "nitrux");
    }
    let b = plan(&w, &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Nitrux: the dump has nothing of its layout")), "{:?}", b.problems);
    // No GRUB on the ESP: told before anything is erased.
    let v = dump_with(|t| {
        std::fs::remove_file(t.p("/boot/efi/EFI/Nitrux/grubx64.efi")).unwrap();
    });
    assert_eq!(v.at(&["boot", "nitrux", "grub_efi"]).and_then(Value::as_bool), Some(false));
    let b = plan(&v, &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Nitrux: the dump found no GRUB at /boot/efi/EFI/Nitrux/grubx64.efi")), "{:?}", b.problems);
}

/// What the restored tree has mounted: (path under it, UUID, label).
type Mounted<'a> = &'a [(&'a str, &'a str, &'a str)];

/// The restored filesystems as load mounts them.
const MOUNTED: Mounted<'static> = &[
    ("/", ROOT_XFS, "NX_ROOT"),
    ("/home", HOME_F2FS, "NX_HOME"),
    ("/var/lib", VARLIB_F2FS, "NX_VAR_LIB"),
];

/// Runs the boot stage's check on T, with D, findmnt answering for M (a
/// stand-in first on PATH): its exit status and stderr.
fn check_with(t: &Tree, d: &Value, m: Mounted<'_>) -> (bool, String) {
    use std::os::unix::fs::PermissionsExt;
    let root = std::fs::canonicalize(t.root()).unwrap();
    let r = root.to_string_lossy();
    let bin = Tree::new("nitrux-findmnt");
    let table: String = m
        .iter()
        .map(|(p, u, l)| format!("{r}{}\t{u}\t{l}\n", p.trim_end_matches('/')))
        .collect();
    bin.file("/table", table).file(
        "/findmnt",
        "#!/bin/sh\nf=; m=; while [ $# -gt 0 ]; do case $1 in -o) f=$2; shift ;; -M) m=$2; shift ;; esac; shift; done\nawk -F '\\t' -v m=\"$m\" -v f=\"$f\" '$1 == m { print (f == \"UUID\" ? $2 : $3); x = 1 } END { exit !x }' \"$(dirname \"$0\")/table\"\n",
    );
    std::fs::set_permissions(bin.p("/findmnt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let script = crate::load::nitrux::check_script(&r, d);
    let path = format!("{}:{}", bin.root().to_string_lossy(), std::env::var("PATH").unwrap_or_default());
    let o = std::process::Command::new("sh").args(["-c", &script]).env("PATH", path).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stderr).into_owned())
}

fn check(t: &Tree, d: &Value) -> (bool, String) {
    check_with(t, d, MOUNTED)
}

/// os-prober's entry for a Debian on another disk (30_os-prober), and a
/// 40_custom one with a quoted path under `($root)`.
fn others() -> String {
    format!(
        "menuentry 'Debian GNU/Linux 13 (trixie) (on /dev/sda2)' --class debian $menuentry_id_option 'osprober-gnulinux-simple-1111' {{\n\tinsmod part_gpt\n\tinsmod ext2\n\tsearch --no-floppy --fs-uuid --set=root 1111-2222\n\tlinux /boot/vmlinuz-6.12.48+deb13-amd64 root=UUID=1111-2222 ro quiet\n\tinitrd /boot/initrd.img-6.12.48+deb13-amd64\n}}\nmenuentry 'Custom' {{\n\tlinux \"($root)/boot/vmlinuz-{KV}\" root=UUID={ROOT_XFS} quiet\n\tinitrd '($root)/boot/initrd.img-{KV}'\n}}\n"
    )
}

/// The boot stage's check on a restored tree: whole, then with each thing
/// the start needs missing; another system's entries and files are only
/// warnings.
#[test]
fn nitrux_check_script() {
    let v = nitrux_dump();
    let d = v.at(&["boot", "nitrux"]).unwrap();
    let restored = || {
        let t = Tree::new("nitrux-restored");
        t.file(&format!("/boot/vmlinuz-{KV}"), "k")
            .file(&format!("/boot/initrd.img-{KV}"), "i")
            .file("/boot/grub/grub.cfg", grub_cfg())
            .file("/boot/efi/EFI/Nitrux/grubx64.efi", "g");
        t
    };
    let t = restored();
    assert_eq!(check(&t, d), (true, String::new()));
    // Another system's entries (os-prober's, with files on its own disk),
    // and a custom one under ($root), quoted: warnings only.
    t.file("/boot/grub/grub.cfg", format!("{}{}", grub_cfg(), others()));
    let (ok, err) = check(&t, d);
    assert!(ok, "{err}");
    assert!(err.contains("Nitrux: warning: grub.cfg searches for the filesystem 1111-2222"), "{err}");
    assert!(err.contains("Nitrux: warning: grub.cfg: another system's linux /boot/vmlinuz-6.12.48+deb13-amd64 isn't on the restored /"), "{err}");
    assert!(err.contains("Nitrux: warning: grub.cfg: another system's initrd /boot/initrd.img-6.12.48+deb13-amd64 isn't on the restored /"), "{err}");
    assert_eq!(err.lines().count(), 3, "{err}");
    // ... and the custom entry's files are checked as Nitrux's own.
    std::fs::remove_file(t.p(&format!("/boot/initrd.img-{KV}"))).unwrap();
    let (ok, err) = check(&t, d);
    assert!(!ok && err.contains(&format!("grub.cfg: initrd /boot/initrd.img-{KV} isn't on the restored /")), "{err}");
    for (edit, want) in [
        (format!("/boot/vmlinuz-{KV}"), format!("grub.cfg: linux /boot/vmlinuz-{KV} isn't on the restored /")),
        (format!("/boot/initrd.img-{KV}"), format!("grub.cfg: initrd /boot/initrd.img-{KV} isn't on the restored /")),
        ("/boot/efi/EFI/Nitrux/grubx64.efi".into(), "/boot/efi/EFI/Nitrux/grubx64.efi (GRUB".into()),
        ("/boot/grub/grub.cfg".into(), "/boot/grub/grub.cfg isn't there".into()),
    ] {
        let t = restored();
        std::fs::remove_file(t.p(&edit)).unwrap();
        let (ok, err) = check(&t, d);
        assert!(!ok && err.contains(&want), "{edit}: {err}");
        assert!(err.trim_end().ends_with("of the things its start needs aren't in the restored tree"), "{err}");
    }
    let no_main = "grub.cfg has no entry as 10_linux writes it";
    let mapper = format!("root=/dev/mapper/luks-{ROOT_LUKS}");
    for (cfg, want) in [
        // No entry by the root's UUID: the Xe entry has one, but opens nothing.
        (grub_cfg().replace(&format!("linux\t/boot/vmlinuz-{KV} root=UUID={ROOT_XFS}"), &format!("linux\t/boot/vmlinuz-{KV} root=UUID=0000")), no_main),
        // The entries open another container: the font block's alone doesn't count.
        (grub_cfg().replace(&format!("\tcryptomount -u {ROOT_LUKS}"), "\tcryptomount -u 0000"), no_main),
        // The last root= (the booted one) another container's.
        (grub_cfg().replace(&mapper, "root=/dev/mapper/luks-0000"), "its last root= (the one initramfs-tools takes) is '/dev/mapper/luks-0000'"),
        // The mapper last, but no cryptdevice= of the container.
        (grub_cfg().replace(&format!("cryptdevice=UUID={ROOT_LUKS}:"), "cryptdevice=UUID=0000:"), no_main),
    ] {
        let t = restored();
        t.file("/boot/grub/grub.cfg", cfg);
        let (ok, err) = check(&t, d);
        assert!(!ok && err.contains(want), "{want}: {err}");
    }
    // GRUB's own form: the UUID without its dashes.
    let t = restored();
    t.file("/boot/grub/grub.cfg", grub_cfg().replace(&format!("\tcryptomount -u {ROOT_LUKS}"), &format!("\tcryptomount -u {}", ROOT_LUKS.replace('-', ""))));
    assert_eq!(check(&t, d), (true, String::new()));
    // The mounts: one missing, another filesystem, another label.
    let t = restored();
    for (m, want) in [
        (&MOUNTED[..2], "nothing is mounted at /var/lib in the restored tree"),
        (&[MOUNTED[0], ("/home", VARLIB_F2FS, "NX_HOME"), MOUNTED[2]][..], &*format!("the filesystem at /home is {VARLIB_F2FS}, not {HOME_F2FS}")),
        (&[("/", ROOT_XFS, "root"), MOUNTED[1], MOUNTED[2]][..], "the filesystem at / is labelled 'root', not 'NX_ROOT'"),
    ] {
        let (ok, err) = check_with(&t, d, m);
        assert!(!ok && err.contains(want), "{want}: {err}");
    }
}
