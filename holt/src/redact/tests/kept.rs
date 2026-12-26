use super::*;

#[test]
fn kept_what_identifies_no_one() {
    let (r, red) = redact(&dump());
    let s = |p: &[&str]| r.at(p).and_then(Value::as_str).unwrap().to_string();
    // Types, sizes, models, device names, generic labels, pool names.
    assert_eq!(
        s(&["storage", "disks", "0", "partitions", "0", "type"]),
        "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
    );
    assert_eq!(
        s(&["storage", "disks", "0", "partitions", "1", "type"]),
        "0fc63daf-8483-4772-8e79-3d69d8477de4"
    );
    assert_eq!(
        r.at(&["storage", "disks", "0", "size_bytes"])
            .and_then(Value::as_u64),
        Some(512_110_190_592)
    );
    assert_eq!(
        s(&["storage", "disks", "0", "model"]),
        "Samsung SSD 870 EVO 500GB"
    );
    assert_eq!(
        s(&["storage", "disks", "0", "partitions", "0", "partlabel"]),
        "EFI System Partition"
    );
    assert_eq!(
        s(&[
            "storage",
            "disks",
            "0",
            "partitions",
            "0",
            "content",
            "label"
        ]),
        "EFI"
    );
    assert_eq!(s(&["storage", "zfs", "pools", "0", "name"]), "tank");
    assert_eq!(s(&["os", "id"]), "debian");
    assert_eq!(s(&["storage", "fstab", "0", "file"]), "/boot/efi");
    // Same keys, same shape.
    assert_eq!(keys(&r), keys(&dump()));
    let sum = red.summary(true);
    assert!(!red.summary(false).contains("alice"));
    assert!(sum.contains("alice-laptop -> host-1"), "{sum}");
    assert!(sum.contains("\"EFI\" (a default name)"), "{sum}");
    assert!(!sum.contains("0427e0213c4d4e42"), "{sum}");
}

#[test]
fn defaults_and_words_are_left_alone() {
    let d = parse(
        r#"{"host": {"hostname": "debian"}, "os": {"id": "debian"},
                "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"partlabel": "swap0"}, {"partlabel": "gptboot0"}],
                            "content": {"type": "zfs_member", "label": "tank"}}],
                            "md_arrays": [{"label": "ubuntu-server:0"}],
                            "mounts": [{"target": "/home/root", "data_offset": 1}]},
                "boot": {"loader": "debian", "path": "/EFI/debian/shimx64.efi"}}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(red.entries.is_empty(), "{:?}", red.entries);
    assert!(
        red.kept
            .iter()
            .any(|(k, w, _)| *k == Kind::Serial && w == "1")
    );
    // A hostname that is also a word the dump uses (a key part) is
    // replaced only where it's a hostname's whole value.
    let d = parse(r#"{"host": {"hostname": "data"}, "os": {"id": "debian"}, "x": {"data_offset": "data"}, "y": "/srv/data"}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(
        r.at(&["host", "hostname"]).and_then(Value::as_str),
        Some("host1")
    );
    assert_eq!(
        r.at(&["x", "data_offset"]).and_then(Value::as_str),
        Some("data")
    );
    assert_eq!(r.get("y").and_then(Value::as_str), Some("/srv/data"));
    assert_eq!(red.unredact("host1"), "data");
    // A disk signature of decimal digits stays out of longer numbers.
    let d = parse(r#"{"os": {"id": "debian"}, "t": {"disk_signature": "12345678"}, "p": "start=112345678901 0x12345678 12345678-01"}"#).unwrap();
    let (r, _) = redact(&d);
    assert_eq!(
        r.get("p").and_then(Value::as_str),
        Some("start=112345678901 0xbc000001 bc000001-01")
    );
}

#[test]
fn image_labels_and_build_paths_are_kept() {
    let d = parse(
        r#"{"host": {"hostname": "backotter"}, "os": {"id": "dragonfly", "kernel_version": "DragonFly v6.4.2-RELEASE #11: root@www.shiningsilence.com:/usr/obj/home/justin/release/6_4/sys/X86_64_GENERIC"},
                "storage": {"disks": [{"name": "da0", "serial": "1", "partitions": [
                    {"partlabel": "EFISYS"}, {"partlabel": "Appended2"}, {"partlabel": "Gap1"}, {"partlabel": "HAIKU ESP"},
                    {"partlabel": "BackOtter root"}, {"partlabel": "BackOtter config"},
                    {"content": {"type": "iso9660", "label": "Ubuntu-Server 26.04.1 LTS amd64"}}, {"content": {"type": "iso9660", "label": "ISO9660"}}]}]}}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    // A home directory is still a user's.
    let d = parse(r#"{"os": {"id": "debian"}, "x": "/home/alice/notes", "y": "HOME=/home/alice"}"#)
        .unwrap();
    let (r, _) = redact(&d);
    assert!(!r.pretty().contains("alice"), "{}", r.pretty());
}

/// `PikaOS`'s installers: the GTK one's GPT names, pikainstall's file
/// system labels (the 2.0.5 GTK installer's "`PikaOS`" on /boot too), and
/// its ISO's volume label, all kept.
#[test]
fn pikaos_labels_are_kept() {
    let d = parse(
        r#"{"os": {"id": "pika"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [
                {"partlabel": "linux-efi", "content": {"type": "vfat", "label": "EFI"}}, {"partlabel": "linux-boot", "content": {"type": "ext4", "label": "PikaBoot"}},
                {"partlabel": "linux-root", "content": {"type": "xfs", "label": "PikaRoot"}}, {"partlabel": "linux-home", "content": {"type": "xfs", "label": "PikaHome"}},
                {"partlabel": "linux-boot", "content": {"type": "ext4", "label": "PikaOS"}},
                {"content": {"type": "iso9660", "label": "PikaOS-4-amd64-v3"}}]}]}}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("pikaos-nest-gnome-4.0-amd64-v3"));
}

/// Kali: its installer's default hostname kept on another system's dump
/// too (not only as Kali's own os word), and its ISO's names as release
/// labels.
#[test]
fn kali_host_and_release_are_kept() {
    let d = parse(r#"{"os": {"id": "debian"}, "host": {"hostname": "kali"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "iso9660", "label": "Kali-2026.3-amd64"}}]}]}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("kali-linux-2026.3-installer-netinst-amd64"));
    assert!(!release_label("kali-desktop"));
}

/// Solus: the live system's and the solus49 guest's hostnames kept on
/// another system's dump too, the live ISO's volume label kept, and a
/// release label that names an architecture.
#[test]
fn solus_host_and_release_are_kept() {
    for h in ["solus", "solus49"] {
        let d = parse(&format!(r#"{{"os": {{"id": "debian"}}, "host": {{"hostname": "{h}"}}, "storage": {{"disks": [{{"name": "vda", "serial": "1", "partitions": [{{"content": {{"type": "iso9660", "label": "SolusLiveXfce"}}}}]}}]}}}}"#)).unwrap();
        let (r, red) = redact(&d);
        assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    }
    assert!(release_label("solus-4.9-xfce-x86_64"));
    assert!(!release_label("solus-desktop"));
}

/// Mageia's ISO volume labels (the classic DVD's and the Live ISOs') are
/// release labels; a bare "mageia" or a label without an architecture isn't.
#[test]
fn mageia_release_labels_are_kept() {
    assert!(release_label("mageia-10-x86_64"));
    assert!(release_label("mageia-10-live-xfce-x86_64"));
    assert!(!release_label("mageia-desktop"));
    assert!(!release_label("mageia10"));
}

/// The EL10 rebuilds' ISO volume labels are release labels, on another
/// system's dump too: Rocky's ("Rocky-10-2-x86_64-dvd") and AlmaLinux's
/// ("AlmaLinux-10-3-x86_64-dvd", whose first word is "almalinux").
#[test]
fn el10_release_labels_are_kept() {
    let d = parse(r#"{"os": {"id": "debian"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "iso9660", "label": "AlmaLinux-10-3-x86_64-dvd"}}, {"content": {"type": "iso9660", "label": "Rocky-10-2-x86_64-dvd"}}]}]}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("almalinux-10-3-x86_64-boot"));
    assert!(!release_label("almalinux-desktop"));
}

/// CentOS Stream 10's DVD volume label ("CentOS-Stream-10-BaseOS-x86_64",
/// the pinned 20261207.0 ISO's) is a release label, on another system's
/// dump too.
#[test]
fn centos_stream_release_label_is_kept() {
    let d = parse(r#"{"os": {"id": "debian"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "iso9660", "label": "CentOS-Stream-10-BaseOS-x86_64"}}]}]}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("centos-stream-10-baseos-x86_64"));
    assert!(!release_label("centos-home"));
}

/// Proxmox VE: its installer's default hostname kept (os-release says
/// Debian, so "proxmox" isn't an os word), and its ISO's names as
/// release labels.
#[test]
fn proxmox_host_and_release_are_kept() {
    let d = parse(r#"{"os": {"id": "debian", "product": "Proxmox VE 9.2"}, "host": {"hostname": "pve"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "iso9660", "label": "proxmox-ve_9.2-1-amd64"}}]}]}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("proxmox-ve_9.2-1-amd64"));
    assert!(!release_label("proxmox-backup"));
}

/// Guix System: "gnu" and "guix" kept as hostnames on another system's
/// dump too, and the installer's names as release labels.  Store paths
/// (base32 hashes) aren't identifiers.
#[test]
fn guix_hosts_and_release_are_kept() {
    for h in ["gnu", "guix"] {
        let d = parse(&format!(r#"{{"os": {{"id": "debian"}}, "host": {{"hostname": "{h}"}}, "boot": {{"store": {{"grub": "/gnu/store/0123456789abcdfghijklmnpqrsvwxyz-grub-2.12"}}}}, "storage": {{"disks": [{{"name": "vda", "serial": "1", "partitions": [{{"content": {{"type": "iso9660", "label": "guix-system-install-1.5.0.x86_64-linux"}}}}]}}]}}}}"#)).unwrap();
        let (r, red) = redact(&d);
        assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    }
    assert!(release_label("guix-system-install-1.5.0.x86_64-linux"));
    assert!(!release_label("guix-home"));
}

/// elementary OS: distinst's VG and LUKS mapping names kept on another
/// system's dump too, its own os words (ID, NAME, `VERSION_CODENAME`)
/// on its own, and its ISO's names as release labels.
#[test]
fn elementary_names_are_kept() {
    let d = parse(r#"{"os": {"id": "ubuntu"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "crypto_LUKS", "label": "cryptdata"}}, {"content": {"type": "iso9660", "label": "elementaryos-8.1-stable-amd64"}}]}], "lvm": {"volume_groups": [{"name": "data"}]}}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    let d = parse(r#"{"os": {"id": "elementary", "name": "elementary OS", "version_codename": "circe"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "ext4", "label": "elementary"}}, {"content": {"type": "ext4", "label": "circe"}}]}]}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("elementaryos-8.1-stable-amd64.20260219"));
    assert!(release_label("elementary os 8.1 amd64"));
    assert!(!release_label("elementary-tweaks"));
}

/// Vanilla OS: `ABRoot`'s fixed labels, partition names and VG names,
/// and the installer's hostname, kept on another system's dump too.
#[test]
fn vanilla_labels_and_host_are_kept() {
    let d = parse(r#"{"os": {"id": "debian"}, "host": {"hostname": "vanilla"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"partlabel": "vos-boot", "content": {"type": "ext4", "label": "vos-boot"}}, {"partlabel": "vos-efi", "content": {"type": "vfat", "label": "vos-efi"}}, {"partlabel": "vos-root"}, {"partlabel": "vos-var"}]}], "dm_devices": [{"name": "dm-4", "content": {"type": "btrfs", "label": "vos-a"}}, {"name": "dm-5", "content": {"type": "btrfs", "label": "vos-b"}}, {"name": "dm-0", "content": {"type": "ext4", "label": "vos-init"}}, {"name": "dm-7", "content": {"type": "btrfs", "label": "vos-var"}}], "lvm": {"volume_groups": [{"name": "vos-root", "creation_host": "vanilla"}]}}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
}

/// KDE Linux: its installer's GPT names and the live image's are kept,
/// and so is its os name as a hostname; a `DEFAULT_HOSTNAME`-made name
/// (`$-????`: kde-linux and four characters of the machine-id) is the
/// machine's, redacted as a host.  UKI and image file names keep their
/// versions.
#[test]
fn kdelinux_labels_kept_default_host_redacted() {
    let d = parse(r#"{"os": {"id": "kde-linux", "name": "KDE Linux", "variant_id": "testing"}, "host": {"hostname": "kde-linux"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"partlabel": "ESP", "content": {"type": "vfat", "label": ""}}, {"partlabel": "KDELinux", "content": {"type": "btrfs", "label": ""}}, {"partlabel": "KDELinuxLive"}, {"partlabel": "KDELinuxLiveExt"}]}]}, "boot": {"sysupdate": {"ukis": [{"path": "EFI/Linux/kde-linux_202611270255+3.efi"}]}}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    let d = parse(r#"{"os": {"id": "kde-linux", "name": "KDE Linux"}, "host": {"hostname": "kde-linux-a1b2"}, "x": "kde-linux-a1b2 boots kde-linux_202611270255.efi"}"#).unwrap();
    let (r, red) = redact(&d);
    let t = r.pretty();
    assert!(!t.contains("kde-linux-a1b2"), "{t}");
    assert!(t.contains("kde-linux_202611270255.efi"), "{t}");
    assert!(red.leaks(&t).is_empty(), "{:?}", red.leaks(&t));
}

/// A protective MBR without a signature (sfdisk's, 00000000-01) has
/// nothing to redact.
#[test]
fn protective_mbr_zero_signature_kept() {
    let d = parse(r#"{"os": {"id": "debian"}, "storage": {"disks": [{"name": "vda", "partition_table": {"type": "gpt",
            "protective_mbr": {"present": true, "entries": [{"number": 1, "type": "0xee", "uuid": "00000000-01"}]}}}]}}"#).unwrap();
    let (r, _) = redact(&d);
    assert_eq!(r.compact(), d.compact());
}

/// Qubes OS: dom0's hostname, the VG and pool names and the stock
/// qubes are kept; a qube the user named is redacted as a hostname,
/// in the LV names made from it too.
#[test]
fn qubes_names() {
    let d = parse(r#"{"os": {"id": "qubes"}, "host": {"hostname": "dom0"}, "storage": {"lvm": {"volume_groups": [{"name": "qubes_dom0", "logical_volumes": [{"name": "vm-pool"}, {"name": "vm-work-private"}, {"name": "vm-fedora-44-xfce-root"}, {"name": "vm-whonix-gateway-18-private"}]}]}, "qubes": {"volumes": [{"qube": "work", "vid": "qubes_dom0/vm-work-private"}, {"qube": "fedora-44-xfce"}, {"qube": "whonix-gateway-18"}, {"qube": "sys-net"}]}}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    let d = parse(r#"{"os": {"id": "qubes"}, "storage": {"lvm": {"volume_groups": [{"name": "qubes_dom0", "logical_volumes": [{"name": "vm-alicebank-private"}]}]}, "qubes": {"volumes": [{"qube": "alicebank", "vid": "qubes_dom0/vm-alicebank-private"}]}}}"#).unwrap();
    let (r, _) = redact(&d);
    let c = r.compact();
    assert!(!c.contains("alicebank") && c.contains("qubes_dom0"), "{c}");
    assert!(
        generic_qube("debian-13-xfce")
            && generic_qube("fedora-45-minimal")
            && generic_qube("sys-net-dm")
            && !generic_qube("fedora-work")
    );
    assert!(release_label("qubes-r4-3-2-x86-64"));
}
