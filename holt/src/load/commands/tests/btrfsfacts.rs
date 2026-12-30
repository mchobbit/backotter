//! Tests of commands/btrfsfacts.rs.

use super::{built_from, text};
use crate::load::Stage;
use crate::load::commands::mkfs::mkfs_btrfs;
use crate::load::layout::sample;

/// `BigLinux`'s btrfs-fix: on a btrfs /boot, /boot and /usr/share/grub
/// defragmented uncompressed once grub.cfg is written, whatever type fstab
/// has it by; not with an ext4 /boot, nor on another system.  (A line whose
/// subvolume was gone makes no /boot a btrfs.)
#[test]
fn biglinux_boot_uncompressed() {
    let big = sample::bios_mbr().replace(
        r#""id": "debian", "version_id": "13""#,
        r#""id": "biglinux""#,
    );
    let defrag = "btrfs filesystem defragment --nocomp -r /mnt/bko-target";
    let bt = text(built_from(&big, &[]).stage(Stage::Boot));
    assert!(!bt.contains("defragment"), "{bt}");
    let boot_line = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    assert!(big.contains(boot_line));
    let b = built_from(&big.replace(boot_line, ""), &[]);
    let bt = text(b.stage(Stage::Boot));
    let cfg = bt
        .find("grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    let boot = bt.find(&format!("{defrag}/boot\n")).expect(&bt);
    let grub = bt.find(&format!("{defrag}/usr/share/grub\n")).expect(&bt);
    assert!(cfg < boot && boot < grub, "{bt}");
    assert!(b.stage(Stage::Boot).iter().any(|c| c.why.as_deref()
        == Some("/boot uncompressed, as BigLinux's installer leaves it (its btrfs-fix)")));
    let auto = big.replace(boot_line, "").replace(
        r#""type": "btrfs", "options""#,
        r#""type": "auto", "options""#,
    );
    assert_eq!(text(built_from(&auto, &[]).stage(Stage::Boot)), bt);
    // An ext4 /, and a line for a btrfs /boot whose subvolume was gone.
    let gone = big
        .replace(r#""file": "/boot""#, r#""file": "/""#)
        .replace(
            r#""file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs""#,
            r#""file": "/boot", "type": "btrfs", "options": "nofail,subvol=@boot""#,
        )
        .replace(
            r#""mounts": []"#,
            r#""mounts": [{"target": "/data", "fstype": "btrfs", "device": "vda3", "root": "/@rootfs", "super_options": "rw,subvol=/@rootfs"}]"#,
        );
    let b = built_from(&gone, &[]);
    assert!(b.notes.iter().any(|n| n.contains("didn't have either")));
    assert!(!text(b.stage(Stage::Boot)).contains("defragment"));
    let deb = sample::bios_mbr().replace(boot_line, "");
    assert!(!text(built_from(&deb, &[]).stage(Stage::Boot)).contains("defragment"));
}

#[test]
fn btrfs_device_uuid() {
    let c = crate::json::parse(r#"{"type": "btrfs", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "device": {"uuid": "94a415d0-e252-4362-aa38-8b6d9bb369c8"}}"#).unwrap();
    let fs = crate::json::parse("{}").unwrap();
    let one = mkfs_btrfs(&["/dev/vdb3".into()], &c, &fs).join(" ");
    assert!(
        one.ends_with("--device-uuid 94a415d0-e252-4362-aa38-8b6d9bb369c8 /dev/vdb3"),
        "{one}"
    );
    let two = mkfs_btrfs(&["/dev/vdb3".into(), "/dev/vdc3".into()], &c, &fs).join(" ");
    assert!(!two.contains("--device-uuid"), "{two}");
}
