//! Every open point's level and what it says a wrong guess leads to, held to
//! each other: docs/design/mondo-testing.md, "The levels of today's codes".

use super::Level;
use super::facts::EspFile;
use super::fdisk::{PartKind, TableKind};
use super::make::{self, LEVELS};
use super::show::{self, USED};
use super::testing::*;
use super::{Answers, Bad, Facts, Found, NotUnderstood};
use crate::json::Value;
use std::collections::BTreeSet;

/// `deb` with a second disk whose one partition is `/srv`, with FILES.
fn data_disk(files: u64, row_id: &str) -> Facts {
    let mut f = deb();
    row(&mut f, &format!("/dev/vdb1 /srv ext4 1048576 {row_id}"));
    line(&mut f, "/dev/vdb1 /srv ext4 defaults 2");
    below(&mut f, "srv", files);
    here(&mut f.fdisk)[1] = disk(
        "/dev/vdb",
        12_884_901_888,
        TableKind::Dos,
        "11223344",
        &["1 2048 2097152 83"],
    );
    f
}

fn case(f: Facts, change: impl FnOnce(&mut Facts)) -> Facts {
    let mut f = f;
    change(&mut f);
    f
}

const ID: &str = "11111111-2222-3333-4444-555555555555";

/// A machine and the answers for it.
type Machine = (Facts, &'static [&'static str]);

/// Answers against the backup, one for each text of `overruled`.
fn overruled() -> Vec<Machine> {
    vec![
        (deb(), &["vda.id=11223344"]),
        (deb(), &["vda.sectors=33554433"]),
        (deb(), &["vda3.sectors=27551743"]),
        (deb(), &["vda1.type=0x07"]),
        (
            case(rlvm(), |f| f.lvm_backups.clear()),
            &["rl_rocky10-lvm/root.extents=3000"],
        ),
        (
            case(data_disk(0, ID), |f| {
                here(&mut f.config).loader_device = Some("/dev/vdb".into());
                if let Found::Here(m) = &mut f.mbr {
                    m.signature = 0x1122_3344;
                }
            }),
            &["boot.disk=vda"],
        ),
    ]
}

/// What fstab mounts, or somebody did, and the new system can't, or `load`
/// doesn't.
fn mounted() -> Vec<Machine> {
    vec![
        // Files are where a disk would be that wasn't there.
        (
            case(deb(), |f| {
                line(f, &format!("UUID={ID} /mnt/usb ext4 nofail"));
                below(f, "mnt/usb", 7);
            }),
            &[],
        ),
        // Its log was on a disk that isn't made.
        (
            case(data_disk(0, ID), |f| {
                here(&mut f.fstab)[5].options = "logdev=/dev/vdc1".into();
            }),
            &["vdb.use=yes"],
        ),
        (
            case(deb(), |f| {
                line(f, "/srv/a /export none bind");
                mount(f, "/dev/vda3 /export ext4 rw");
                below(f, "export", 5000);
                mount(f, "box:/x /srv nfs rw");
                below(f, "srv", 3);
            }),
            &[],
        ),
        // Something was on top of what fstab has, and that was to be seen elsewhere or not.
        (
            case(data_disk(3, ID), |f| {
                mount(f, "/dev/vdb1 /srv ext4 rw");
                mount(f, "tmpfs /srv tmpfs rw");
            }),
            &[],
        ),
        (
            case(data_disk(3, ID), |f| {
                mount(f, "/dev/vdb1 /srv ext4 rw");
                mount(f, "/dev/vdb1 /mnt/b ext4 rw");
                below(f, "mnt/b", 9);
                mount(f, "tmpfs /srv tmpfs rw");
            }),
            &[],
        ),
    ]
}

/// Numbers in `df` that nothing else in the log goes with.
fn odd_df() -> Vec<Machine> {
    vec![
        (case(deb(), |f| here(&mut f.df)[1].available = 480_000), &[]),
        (
            case(deb(), |f| {
                here(&mut f.df)[0].used += 1;
                let d = vda(f);
                d.sector_size = Some(4096);
                for p in &mut d.parts {
                    (p.start, p.sectors) = (p.start / 8, p.sectors / 8);
                }
            }),
            &[],
        ),
    ]
}

/// Backups of less than the whole system.
fn partial() -> Vec<Machine> {
    let only = |f: &mut Facts, list: &str| {
        f.include = Some(format!("|{list}"));
        let own = |n: &String| n.contains('/') || list.split('|').any(|l| l[1..] == *n);
        f.names.kept.retain(|n, _| own(n));
    };
    let some = "/bin|/boot|/etc|/lib|/lib64|/sbin|/usr|/var";
    vec![
        (case(deb(), |f| only(f, some)), &[]),
        (
            case(deb(), |f| only(f, &format!("{some}|/dev|/proc|/run|/sys"))),
            &[],
        ),
        (
            case(deb(), |f| f.own_list = Some("/root/files".into())),
            &[],
        ),
        (case(deb(), |f| f.include = None), &[]),
    ]
}

/// Machines whose layouts have every other code between them.
fn guessed() -> Vec<Machine> {
    vec![
        (deb(), &[]),
        (ubuefi(), &[]),
        (rlvm(), &[]),
        (
            case(deb(), |f| {
                here(&mut f.mounts)[0].source = "/dev/vda1".into();
            }),
            &[],
        ),
        (no_log(deb()), &[]),
        (no_log(ubuefi()), &[]),
        (no_log(rlvm()), &[]),
        (lost_group("defaults"), &[]),
        (lost_group("nofail"), &[]),
        (optional_disk(), &[]),
        (data_disk(3, ID), &[]),
        (data_disk(0, ID), &[]),
        (data_disk(0, ID), &["vdb.use=yes"]),
        (
            case(data_disk(3, ""), |f| {
                here(&mut f.fstab)[5].spec = "LABEL=data".into();
                here(&mut f.mountlist)[3].id = Some("data".into());
            }),
            &[],
        ),
        (
            case(no_log(deb()), |f| f.mbr = Found::Absent),
            &["vda.table=dos"],
        ),
        (
            case(no_log(deb()), |f| {
                f.mbr = Found::Absent;
                line(f, "PARTUUID=6fbfc5db-05 /mnt/usb ext4 noauto");
            }),
            &["vda.table=dos"],
        ),
        (
            case(rlvm(), |f| {
                for v in f.lvm_backups.values_mut() {
                    *v = Found::Absent;
                }
            }),
            &[],
        ),
        (
            case(rlvm(), |f| {
                here(&mut f.mountlist).pop();
                here(&mut f.fstab).pop();
                f.swaps = Found::Here(Vec::new());
                here(&mut f.config).xattrs = false;
            }),
            &[],
        ),
        (
            case(deb(), |f| {
                here(&mut f.fstab)[0].spec = "/dev/vda3".into();
                here(&mut f.fstab)[1].spec = "/dev/disk/by-id/ata-X-part1".into();
                line(f, &format!("UUID={ID} /mnt/usb ext4 defaults"));
                keep(f, "usr/bin/dracut var/lib/dpkg/info/dracut.md5sums");
                below(f, "mnt/work", 12);
                mount(f, "/home/.ecryptfs/ann/.Private /home/ann ecryptfs rw");
                f.hostname = Found::Bad(Bad::NotUnderstood(NotUnderstood {
                    what: "/etc/hostname".into(),
                    line: 2,
                    text: "LANG=\u{1b}[2J".into(),
                }));
            }),
            &[],
        ),
        (
            case(ubuefi(), |f| {
                f.esps[0].files.retain(|f| f.path.starts_with("EFI/BOOT/"));
                let p = vda(f).parts[1].clone();
                vda(f).parts.push(super::fdisk::Part {
                    device: "/dev/vda3".into(),
                    number: 3,
                    start: 33_552_384,
                    sectors: 34,
                    kind: PartKind::Gpt("Microsoft basic data".into()),
                    ..p
                });
            }),
            &[],
        ),
        (
            case(ubuefi(), |f| {
                f.esps[0].files[0] = plain("EFI/BOOT/BOOTX64.EFI");
                f.esps[0]
                    .files
                    .push(plain("EFI/Microsoft/Boot/bootmgfw.efi"));
            }),
            &[],
        ),
    ]
}

/// `data_disk` that the system can start without.
fn optional_disk() -> Facts {
    case(data_disk(0, ID), |f| {
        here(&mut f.fstab)[5].options = "defaults,nofail".into();
    })
}

/// A volume group that no record has a disk of, mounted with OPTIONS.
fn lost_group(options: &str) -> Facts {
    case(deb(), |f| {
        row(f, &format!("/dev/mapper/data-all /data ext4 lvm {ID}"));
        line(f, &format!("/dev/data/all /data ext4 {options} 2"));
    })
}

/// One whose backup has lost what other files say was there.
fn lost() -> Facts {
    case(ubuefi(), |f| {
        f.esps[0].files.retain(|f| !f.path.ends_with("shimx64.efi"));
        f.names.kept.remove("boot/vmlinuz-6.8.0-149-generic");
        f.fstab_copy = f.fstab.clone();
        here(&mut f.fstab)[2].options = "sw,pri=1".into();
    })
}

/// F with N sets of files in each of DIRS, which are its file systems' tops.
fn full(f: Facts, dirs: &[&str], n: u64) -> Facts {
    case(f, |f| {
        let of = |d: &&str| (vec![d.to_string()], n);
        f.names.sets = dirs.iter().map(of).collect();
    })
}

/// Those with a btrfs, an F2FS or a NILFS2.
fn other_systems() -> Vec<Machine> {
    const ROOTFS: (&str, &str, &str) = ("/", "subvol=@rootfs", "subvolid=256,subvol=/@rootfs");
    const TIMESHIFT: (&str, &str) = (
        "noauto,subvol=/timeshift-btrfs/snapshots/1/@",
        "subvolid=261,subvol=/timeshift-btrfs/snapshots/1/@",
    );
    let home = |listed, shown| on_btrfs(&[ROOTFS, ("/home", listed, shown)]);
    let named = || {
        case(on_btrfs(&[ROOTFS]), |f| {
            let line = cmdline(&format!("root=UUID={ROOT} rootflags=subvol=@rootfs ro"));
            f.cmdline = Found::Here(line.clone());
            f.grub_cfg
                .values_mut()
                .for_each(|g| here(g).cmdline = line.clone());
        })
    };
    // With `/boot`, and a block of GRUB's own.
    let whole = |block: &str| {
        case(on_btrfs(&[ROOTFS]), |f| {
            here(&mut f.fstab).retain(|l| l.file != "/boot");
            here(&mut f.mounts).retain(|m| m.target != "/boot");
            here(&mut f.mountlist).retain(|m| m.mount != "/boot");
            f.env_block = Found::Here(block.into());
        })
    };
    let is = |kind| case(deb(), |f| root_is(f, kind, "rw"));
    let all = vec![
        // Only fstab names the subvolume of `/`, and then the kernel's line too.
        home("subvol=@home", "subvolid=257,subvol=/@home"),
        named(),
        // Where fstab has another one than was there, and where nothing was there.
        home("subvol=@new", "subvolid=257,subvol=/@home"),
        home("subvol=@home", ""),
        // The boot menu has an old one, and fstab one by its number.
        case(named(), |f| {
            let mut old = f.grub_cfg.values().next().unwrap().clone();
            here(&mut old).cmdline = cmdline(&format!("root=UUID={ROOT} rootflags=subvol=@old"));
            f.loader_entries.insert("old.conf".into(), old);
        }),
        home("subvolid=300", ""),
        // Mounted by hand, and its own place is excluded.
        case(home("", "subvolid=259,subvol=/@rootfs/srv/nested"), |f| {
            f.exclude = Some("|/srv/nested".into());
        }),
        // One of Snapper's snapshots, and both of these elsewhere too.
        home("", "subvolid=259,subvol=/@rootfs/.snapshots/1/snapshot"),
        on_btrfs(&[
            ROOTFS,
            ("/home", "subvol=@new", "subvolid=257,subvol=/@home"),
            ("/mnt/a", "", "subvolid=258,subvol=/@new"),
            ("/mnt/b", "", "subvolid=257,subvol=/@home"),
        ]),
        // Files of two subvolumes go into one, and one's own place was hidden.
        on_btrfs(&[
            ROOTFS,
            ("/home", "subvol=@new", "subvolid=257,subvol=/@home"),
            ("/mnt/top", "", "subvolid=5,subvol=/"),
        ]),
        on_btrfs(&[
            ROOTFS,
            ("/srv/n", "subvol=@n", "subvolid=258,subvol=/@n"),
            ("/srv", "", "subvolid=259,subvol=/@srv"),
        ]),
        // A snapshot of Timeshift's that was somewhere else than its line says.
        on_btrfs(&[
            ROOTFS,
            ("/snap", TIMESHIFT.0, ""),
            ("/mnt/x", "", "subvolid=260,subvol=/@x"),
            ("/srv", "subvol=@srv", TIMESHIFT.1),
        ]),
        no_log(on_btrfs(&[ROOTFS])),
        whole("9+1"),
        case(whole("512+1"), |f| {
            line(f, "/swap/file none swap sw");
        }),
        is("f2fs"),
        is("nilfs2"),
        full(on_btrfs(&[ROOTFS]), &[""], 2000),
        full(is("nilfs2"), &[""], 2000),
    ];
    all.into_iter().map(|f| (f, &[][..])).collect()
}

fn machines() -> Vec<Machine> {
    let mut all = overruled();
    all.append(&mut other_systems());
    all.append(&mut guessed());
    all.append(&mut mounted());
    all.append(&mut partial());
    all.append(&mut odd_df());
    all.push((lost(), &[]));
    // What the user says it is, and the kernel's name says otherwise once.
    let nameless = |f: Facts| case(f, |f| f.os_release = Found::Absent);
    all.push((nameless(deb()), &["os=debian:12"]));
    all.push((nameless(deb()), &["os=debian:13"]));
    all.push((nameless(rlvm()), &["os=rocky:10"]));
    all.push((
        case(ubuefi(), |f| {
            let own = |e: &EspFile| e.path == "EFI/ubuntu/grubx64.efi";
            f.esps[0].files.retain(|e| !own(e));
            f.os_copy = Some("set 3 is damaged".into());
        }),
        &[],
    ));
    // More files than fit: on the one volume that can get a larger disk's room, on
    // a partition that can't, and on both.
    all.push((full(rlvm(), &[""], 2000), &[]));
    all.push((full(rlvm(), &["boot"], 100), &[]));
    all.push((full(rlvm(), &["", "boot"], 2000), &[]));
    all.push((
        case(rlvm(), |f| {
            for v in f.lvm_backups.values_mut() {
                let Found::Here(v) = v else { panic!() };
                let start = "/physical_volumes/0/pe_start_bytes";
                set(&mut v.group, start, 384u64 * 512);
            }
        }),
        &[],
    ));
    // `df` proves the size of every block, and hints at one.
    all.push((
        case(deb(), |f| {
            for r in here(&mut f.df) {
                (r.total, r.used) = (r.total | 1, r.used | 1);
            }
        }),
        &[],
    ));
    all.push((case(deb(), |f| here(&mut f.df)[1].total |= 1), &[]));
    // It wasn't empty.
    all.push((
        case(data_disk(0, ID), |f| inodes(f, "/dev/vdb1", 65536, 500)),
        &["vdb.use=yes"],
    ));
    // Red Hat's way of restoring doesn't put GRUB back.
    all.push((
        case(ubuefi(), |f| {
            f.esps[0].files.retain(|e| e.path != "EFI/ubuntu/grub.cfg");
            red_hat(f);
        }),
        &[],
    ));
    all.push((
        case(rlvm(), |f| {
            f.loader_entries.clear();
            f.names.kept.retain(|n, _| !n.starts_with("boot/loader/"));
        }),
        &[],
    ));
    all
}

/// Code, level and what a wrong guess leads to.  Who changes a text reads
/// here whether its level is still right; more than one line of a code is more
/// than one text.
const TABLE: [(&str, Level, &str); 94] = [
    (
        "may_not_fit",
        Level::Stop,
        "`unpack` stops for want of room, with the disks already erased.  Before that, `bko-mondo check --layout FILE` counts how much room the files need: it reads the whole backup, about as long as `unpack`, and writes nothing.  If they don't fit, restore onto a larger disk, with `--fit vda=fill-lv` in each `bko-holt load` command: / gets the new room",
    ),
    (
        "may_not_fit",
        Level::Stop,
        "`unpack` stops for want of room, with the disks already erased.  Before that, `bko-mondo check --layout FILE` counts how much room the files need: it reads the whole backup, about as long as `unpack`, and writes nothing.  If they don't fit, a larger disk alone doesn't help /boot: bko-mondo knows no `--fit` that makes it larger.  The files can be restored by themselves: mount a larger, empty file system, and give its mount point to `bko-mondo unpack --target DIR`, without --layout",
    ),
    (
        "may_not_fit",
        Level::Stop,
        "`unpack` stops for want of room, with the disks already erased.  Before that, `bko-mondo check --layout FILE` counts how much room the files need: it reads the whole backup, about as long as `unpack`, and writes nothing.  If they don't fit, restore onto a larger disk, with `--fit vda=fill-lv` in each `bko-holt load` command: / gets the new room.  And a larger disk alone doesn't help /boot: bko-mondo knows no `--fit` that makes it larger.  The files can be restored by themselves: mount a larger, empty file system, and give its mount point to `bko-mondo unpack --target DIR`, without --layout",
    ),
    (
        "ext_inodes",
        Level::Stop,
        "with very many small files the restore can run out of inodes",
    ),
    (
        "lvm_layout",
        Level::Stop,
        "a volume may be too small for its files, and stripes are gone",
    ),
    (
        "lvm_unchecked",
        Level::Stop,
        "volumes as they once were: the files may not fit",
    ),
    (
        "disk_size",
        Level::Stop,
        "a disk may be taken that is too small for something that no record has",
    ),
    (
        "overruled",
        Level::Stop,
        "a disk that would do may be refused as too small, or one too small taken",
    ),
    (
        "overruled",
        Level::Stop,
        "if yours is too few, the files don't fit",
    ),
    (
        "not_mounted",
        Level::Stop,
        "its files go into the file system above it; if they don't fit there, the restore stops halfway",
    ),
    (
        "not_mounted",
        Level::Stop,
        "its files go into the file system above it, and aren't encrypted there; if they don't fit there, the restore stops halfway",
    ),
    (
        "not_mounted",
        Level::Stop,
        "those files go into the file system above it once more; if they don't fit there, the restore stops halfway",
    ),
    (
        "not_mounted",
        Level::Stop,
        "its files go into the file system above it, and are hidden there when it is mounted again; if they don't fit there, the restore stops halfway",
    ),
    (
        "not_mounted",
        Level::Stop,
        "what was in the ext4 on vdb1 itself isn't in this backup: it must come from another one.  The files from /srv go into it instead; if they don't fit there, the restore stops halfway",
    ),
    (
        "not_mounted",
        Level::Stop,
        "of the ext4 on vdb1 itself this backup has only what was to be seen at /mnt/b.  The files from /srv go into it instead; if they don't fit there, the restore stops halfway",
    ),
    (
        "may_not_fit",
        Level::Stop,
        "`unpack` stops for want of room, with the disks already erased.  Before that, `bko-mondo check --layout FILE` counts how much room the files need: it reads the whole backup, about as long as `unpack`, and writes nothing.  If they don't fit, restore onto a larger disk, with `--fit vda=fill` in each `bko-holt load` command: / gets the new room",
    ),
    (
        "system_unproven",
        Level::Start,
        "something that nobody has seen yet can keep it from starting",
    ),
    (
        "ext_features",
        Level::Start,
        "the system doesn't start if its GRUB or its kernel can't read one of them",
    ),
    (
        "ext_features",
        Level::Start,
        "the system doesn't start if its GRUB or its kernel can't read one of them; if the blocks of a file system had another size, its numbers of blocks (all, free, kept for root), the groups of blocks and inodes, the first block and the room to grow were others too",
    ),
    (
        "xfs_features",
        Level::Start,
        "the system doesn't start if its GRUB or its kernel can't read one of them",
    ),
    (
        "fat_bits",
        Level::Start,
        "some old firmware may not read the EFI system partition",
    ),
    (
        "fs_uuid",
        Level::Start,
        "what names the old one doesn't find it",
    ),
    (
        "boot_disk",
        Level::Start,
        "the BIOS starts another disk, with whatever loader is on it",
    ),
    (
        "efi_entry",
        Level::Start,
        "the firmware may not find the system by itself, or show it by another name",
    ),
    (
        "efi_fallback",
        Level::Start,
        "firmware that doesn't try the fallback path doesn't find the system",
    ),
    (
        "generator",
        Level::Start,
        "made with the wrong one, the system may not start",
    ),
    (
        "table",
        Level::Start,
        "the machine doesn't start from the disk",
    ),
    (
        "sector_size",
        Level::Start,
        "if the sectors were smaller, the partitions aren't where the table says",
    ),
    (
        "sector_size",
        Level::Start,
        "on a disk with 4096-byte sectors the partitions aren't where the table says",
    ),
    (
        "types",
        Level::Start,
        "a partition with a special use isn't known by its type",
    ),
    (
        "bios_boot",
        Level::Start,
        "GRUB has no place for its core, and the machine doesn't start",
    ),
    (
        "bootable",
        Level::Start,
        "an old BIOS doesn't start from the disk",
    ),
    (
        "hardware_name",
        Level::Start,
        "then the system doesn't find it.  Edit the line after the restore, before the first start",
    ),
    (
        "device_name",
        Level::Start,
        "then the system doesn't find it.  Edit the line after the restore, before the first start",
    ),
    (
        "mount_missing",
        Level::Start,
        "the restored system waits for it at boot, and may stop there",
    ),
    (
        "mount_missing",
        Level::Start,
        "the restored system can't mount it at boot, and may stop there: take that option out of /etc/fstab before the first start",
    ),
    (
        "mount_missing",
        Level::Loss,
        "what is on that disk isn't in this backup.  The files that the backup has from there go into the file system above, where the log says they were",
    ),
    (
        "no_labels",
        Level::Start,
        "the system may not start until it is relabelled.  Right after `bko-mondo unpack`, give `touch /mnt/bko-target/.autorelabel`: the first start does it then",
    ),
    (
        "fstab_differs",
        Level::Start,
        "the restored system may not mount what it needs, and not start.  Look at /etc/fstab after the restore, before the first start",
    ),
    (
        "kernel_missing",
        Level::Start,
        "GRUB usually starts the newest kernel; if that is one of these, choose another in its menu",
    ),
    (
        "efi_shim",
        Level::Start,
        "with Secure Boot on, the firmware doesn't start the system",
    ),
    (
        "efi_grub",
        Level::Start,
        "the system doesn't start without it.  The last steps of the restore install GRUB again, which should put it back: look for it before the first start",
    ),
    (
        "efi_grub",
        Level::Start,
        "the system doesn't start without it, and the restore doesn't put it back: install the packages of GRUB and shim again before the first start",
    ),
    (
        "no_entries",
        Level::Start,
        "the menu is empty then, and the system doesn't start: nothing in the restore makes them again",
    ),
    (
        "os_release_copy",
        Level::Start,
        "a system that was made from this one can start in another way, and then doesn't start",
    ),
    (
        "os_answered",
        Level::Start,
        "GRUB is put back in the way of the system that you named, and another one may not start with that.  The restored system has no os-release that says what it is, until the package with that file is installed again",
    ),
    (
        "overruled",
        Level::Start,
        "what names the other one doesn't find it",
    ),
    (
        "overruled",
        Level::Start,
        "if yours is wrong, the disk isn't made as it was",
    ),
    (
        "overruled",
        Level::Start,
        "the BIOS starts another disk, with whatever loader is on it",
    ),
    (
        "starts",
        Level::Loss,
        "they aren't where they were; a partition that isn't recorded is lost",
    ),
    (
        "disk_left_out",
        Level::Loss,
        "What was on it isn't in this backup.  With vdb.use=yes it is made, empty",
    ),
    (
        "disk_left_out",
        Level::Loss,
        "What was on it isn't in this backup",
    ),
    (
        "disk_left_out",
        Level::Start,
        "the restored system waits for it at boot, and may stop there: put nofail into its line in /etc/fstab before the first start.  What was on it isn't in this backup.  With vdb.use=yes it is made, empty",
    ),
    (
        "disk_left_out",
        Level::Start,
        "the restored system waits for it at boot, and may stop there: put nofail into its line in /etc/fstab before the first start.  What was on it isn't in this backup",
    ),
    (
        "mount_empty",
        Level::Loss,
        "what was there is lost: it must come from another backup",
    ),
    (
        "mount_empty",
        Level::Loss,
        "if something was there, it is lost: it must come from another backup",
    ),
    (
        "mount_empty",
        Level::Loss,
        "nothing is gone, but the restored system looks for these files elsewhere: then move them",
    ),
    (
        "mount_empty",
        Level::Loss,
        "timeshift-btrfs/snapshots/1/@ has its files in the backup from /srv, and they go into @srv",
    ),
    (
        "empty_partition",
        Level::Loss,
        "what was there is lost: it must come from another backup",
    ),
    (
        "part_saved",
        Level::Loss,
        "whatever wasn't saved is gone after a restore: it must come from another backup",
    ),
    (
        "part_saved",
        Level::Start,
        "the restored system may not start before the missing directories are there again.  And whatever else wasn't saved is gone: it must come from another backup",
    ),
    (
        "empty_lv",
        Level::Loss,
        "what was there is lost: it must come from another backup",
    ),
    (
        "efi_fallback_owner",
        Level::Loss,
        "another system's fallback loader is replaced",
    ),
    (
        "encrypted_home",
        Level::Loss,
        "anyone who has the disk can read them; encrypt them again after the restore",
    ),
    (
        "btrfs_lost",
        Level::Loss,
        "gone are snapshots as such, and which subvolumes were read-only, quotas, settings such as `chattr +C`, and what files shared.  Snapper, Docker or `btrfs send` don't find what they made",
    ),
    (
        "subvolume_differs",
        Level::Loss,
        "what was in @new isn't in the backup, and @home doesn't get its files back",
    ),
    (
        "subvolume_differs",
        Level::Loss,
        "they were in the file system above, and what was in @home isn't in the backup",
    ),
    (
        "subvolume_differs",
        Level::Loss,
        "they were in the file system above, and what was in subvolid-300 isn't in the backup",
    ),
    (
        "subvolume_differs",
        Level::Loss,
        "@new has its files in the backup from /mnt/a, where they become plain files, and @home gets its files from /mnt/b",
    ),
    (
        "subvolume_differs",
        Level::Loss,
        "Snapper doesn't find them, and their files take their room once more",
    ),
    (
        "btrfs_devices",
        Level::Loss,
        "if there was another device, the files may not fit on this one, and nothing is on two disks any more",
    ),
    (
        "swap_file",
        Level::Loss,
        "the restored system has no swap there, and says so when it starts.  Then delete the file and make it anew: `btrfs filesystem mkswapfile --size SIZE FILE`",
    ),
    (
        "nilfs2_checkpoints",
        Level::Loss,
        "what was only in a checkpoint or a snapshot is gone",
    ),
    (
        "lvm_uuids",
        Level::Differs,
        "what names one of the old ids doesn't find it",
    ),
    (
        "lvm_start",
        Level::Differs,
        "the volumes lie elsewhere on the disk than they did.  Their files are the same, but can be slower to read and write",
    ),
    (
        "disk_id",
        Level::Differs,
        "what names the old one doesn't find it",
    ),
    (
        "disk_id",
        Level::Start,
        "PARTUUID=, as fstab or the kernel command line has it, is made of the old one, and doesn't find its partition",
    ),
    (
        "btrfs_default",
        Level::Start,
        "if it was another one, the kernel or its initramfs looks for / in the wrong subvolume",
    ),
    (
        "btrfs_features",
        Level::Start,
        "the system doesn't start if its GRUB or its kernel can't read one of them",
    ),
    (
        "subvolume_differs",
        Level::Start,
        "an entry with another one finds no system there: choose one that has this one",
    ),
    (
        "subvolume_differs",
        Level::Loss,
        "@new gets its files from /mnt/top/@new, and @home gets its files from /mnt/top/@home.  What the backup has from /mnt/top/@new goes into @new too, so that the files are mixed there: of two with one name the one that comes later in the backup stays",
    ),
    (
        "subvolume_differs",
        Level::Loss,
        "they were in that, and what was in @n isn't in the backup",
    ),
    (
        "subvolume_differs",
        Level::Loss,
        "what was in @srv isn't in the backup, and timeshift-btrfs/snapshots/1/@ doesn't get its files back",
    ),
    (
        "f2fs_features",
        Level::Start,
        "with others, such as `encrypt` or `casefold`, what used them is gone.  If / mounts it with an option for one, it isn't mounted, and the system doesn't start",
    ),
    (
        "nilfs2_features",
        Level::Start,
        "the system doesn't start if its GRUB or its kernel can't read it so",
    ),
    (
        "much_kept",
        Level::Differs,
        "programs find the file system full while there is room.  `tune2fs -m 5` on it makes that 5 %, also later",
    ),
    (
        "running_kernel",
        Level::Differs,
        "only the layout says it wrongly: which one starts is up to GRUB's menu, usually the newest",
    ),
    (
        "not_known",
        Level::Differs,
        "no file is lost by it; where `load` wants to know one of these, it goes by its own default",
    ),
    (
        "not_known",
        Level::Differs,
        "one of these records is damaged.  The layout goes by mountlist.txt and /etc/fstab, so compare what is above with what you know of the system",
    ),
    (
        "not_understood",
        Level::Differs,
        "what only this file says is not in the layout; a file of the system's own comes back as it was",
    ),
    (
        "btrfs_default",
        Level::Differs,
        "a mount that names no subvolume shows other files than on the old machine.  `btrfs subvolume set-default` changes it, also later",
    ),
    (
        "btrfs_names",
        Level::Differs,
        "what names one by its old name doesn't find it.  `mv` renames it, also later",
    ),
    (
        "grub_env",
        Level::Differs,
        "gone is what GRUB noted there at a start, such as the entry for the next one",
    ),
    (
        "grub_env",
        Level::Differs,
        "GRUB can complain at each start that its environment block is invalid",
    ),
];

#[test]
fn a_code_has_one_level_and_its_text_says_why() {
    let mut seen: Vec<(String, String, String)> = Vec::new();
    for (f, set) in machines() {
        for o in made(&f, set).arr_at(&["mondo", "open"]) {
            let get = |k| o.get_str(k).unwrap().to_string();
            let one = (get("code"), get("level"), get("risk"));
            if !seen.contains(&one) {
                seen.push(one);
            }
        }
    }
    let table = TABLE.map(|(c, l, r)| (c.to_string(), l.name().to_string(), r.to_string()));
    for one in &seen {
        assert!(table.contains(one), "{one:?} isn't in the table");
    }
    for one in &table {
        assert!(seen.contains(one), "no layout has {one:?}");
    }
    // Every code has a line, at its usual level.
    for (code, level) in LEVELS {
        let line = TABLE.iter().any(|t| (t.0, t.1) == (code, level));
        assert!(line, "{code}");
    }
    assert_eq!(LEVELS.len(), 58);
}

/// A console has 80 columns, and breaks a longer line in a word.
#[test]
fn every_page_fits_on_a_console() {
    for (f, set) in machines() {
        let mut page = Vec::new();
        show::text(&made(&f, set), None, &mut page).unwrap();
        let page = String::from_utf8(page).unwrap();
        for l in page.lines() {
            assert!(l.chars().count() <= 80, "{l}");
        }
    }
}

/// The extents of the volume in `GROUP/NAME.extents`.
fn extents(v: &Value, set: &str) -> Option<u64> {
    let name = set.strip_suffix(".extents")?.split_once('/')?.1;
    let groups = v.arr_at(&["storage", "lvm", "volume_groups"]).iter();
    let mut lvs = groups.flat_map(|g| g.arr_at(&["logical_volumes"]));
    let lv = lvs.find(|l| l.get_str("name") == Some(name))?;
    let all = lv.arr_at(&["segments"]).iter();
    all.map(|s| s.get_u64("extent_count")).sum()
}

/// What is offered says the value that is used where the page says so, and
/// another one where it doesn't.
#[test]
fn an_offer_of_the_same_value_is_called_that() {
    let mut n = BTreeSet::new();
    for (f, set) in machines() {
        let v = made(&f, set);
        for o in v.arr_at(&["mondo", "open"]) {
            let code = o.get_str("code").unwrap();
            for c in o.arr_at(&["change"]).iter().filter_map(Value::as_str) {
                let (name, _) = c.split_once('=').unwrap();
                let own = |s: &&&str| s.split_once('=').unwrap().0 != name;
                let mut all: Vec<&str> = set.iter().filter(own).copied().collect();
                all.push(c);
                let Ok(new) = make::make(&f, &answers(&all)) else {
                    assert!(!USED.contains(&code), "{code}: {c}");
                    continue;
                };
                let bare = |v: &Value| {
                    let parts = ["storage", "boot", "firmware", "os"];
                    parts.map(|k| v.get(k).map(Value::compact))
                };
                // One volume's size alone can move the others.
                let same = bare(&new) == bare(&v)
                    || code == "lvm_layout" && extents(&new, name) == extents(&v, name);
                assert_eq!(same, USED.contains(&code), "{code}: {c}");
                n.insert(code.to_string());
            }
        }
    }
    assert!(USED.iter().all(|c| n.contains(*c)), "{n:?}");
}

/// `change it` on the page is no empty promise: each is an answer that this
/// backup takes, and then the point is no longer a guess.
#[test]
fn every_change_that_is_offered_is_taken() {
    let mut n = 0;
    for (f, set) in machines() {
        for o in made(&f, set).arr_at(&["mondo", "open"]) {
            let change: Vec<&str> = o
                .arr_at(&["change"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if change.is_empty() {
                continue;
            }
            n += 1;
            let name = |a: &str| a.split_once('=').unwrap().0.to_string();
            let taken: Vec<String> = change.iter().map(|c| name(c)).collect();
            let rest = set.iter().filter(|s| !taken.contains(&name(s)));
            let all: Vec<&str> = rest.copied().chain(change.iter().copied()).collect();
            let code = o.get_str("code").unwrap();
            let answers = Answers::parse(&all).unwrap_or_else(|e| panic!("{code}: {e:?}"));
            match make::make(&f, &answers) {
                Ok(v) => {
                    let mut all = v.arr_at(&["mondo", "open"]).iter();
                    // With their sizes the volumes' places are still a guess.
                    let same = code != "lvm_layout" && all.any(|p| p == o);
                    assert!(!same, "{code} is still open");
                }
                // The other table has no place for these partitions, say.
                Err(s) => assert_ne!(s.why.code, make::USAGE, "{code}: {}", s.why.text),
            }
        }
    }
    assert!(n > 15, "{n}");
}

/// `load` makes a PARTUUID of an MBR's id, so what names one is lost with it.
#[test]
fn a_made_up_disk_id_is_worse_where_something_is_named_by_it() {
    let level = |f: &Facts| {
        let v = made(f, &["vda.table=dos"]);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all.find(|o| o.get_str("code") == Some("disk_id")).unwrap();
        o.get_str("level").unwrap().to_string()
    };
    let mut f = no_log(deb());
    f.mbr = Found::Absent;
    assert_eq!(level(&f), "differs");
    let mut by_fstab = f.clone();
    line(&mut by_fstab, "PARTUUID=6fbfc5db-05 /mnt/usb ext4 noauto");
    assert_eq!(level(&by_fstab), "start");
    let mut by_kernel = f.clone();
    by_kernel.kernel_cmdline = Found::Here(cmdline("ro resume=PARTUUID=6fbfc5db-05"));
    assert_eq!(level(&by_kernel), "start");
    // GPT's are written on the disk, and come back.
    f.kernel_cmdline = Found::Here(cmdline(&format!("ro resume=PARTUUID={ID}")));
    assert_eq!(level(&f), "differs");
}
