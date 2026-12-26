use crate::covered;
use crate::json::{Value, parse};
use crate::load::Stage;
use crate::load::commands::{Built, Cmd, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;

/// The A100's KDE neon 24.04 (`BackShot1` run neon-24.04-20261215-203231),
/// its dump trimmed: nvme0n1p1 the ESP at /boot/efi and p2 the ext4 / (both
/// in fstab), p3 Debian's ext4 (`debian_root`) mounted read-only at
/// /mnt/debian by hand, and the backup drive's sda4 at /mnt/bs1-backup (no
/// disk of the dump: device null, no backup source).
fn neon() -> Value {
    parse(include_str!(
        "../../../tests/fixtures/neon-a100-nonfstab.json"
    ))
    .unwrap()
}

fn plan_of(v: &Value, pairs: &[(&str, &str)], extra: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string(), "--repo".into(), "/r".into()];
    a.extend(extra.iter().map(ToString::to_string));
    let crate::load::Parsed::Run(o) = crate::load::parse_args(&a).unwrap() else {
        unreachable!()
    };
    let m = Mapping {
        pairs: pairs
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect(),
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

fn neon_plan(v: &Value) -> Built {
    plan_of(v, &[("nvme0n1", "nvme0n1")], &[])
}

fn text(cmds: &[Cmd]) -> String {
    cmds.iter().map(Cmd::shell).collect()
}

/// The mount stage's mount commands, as lines.
fn mounts(b: &Built) -> Vec<String> {
    text(b.stage(Stage::Mount))
        .lines()
        .filter(|l| l.starts_with("mount ") || l.starts_with("zfs mount"))
        .map(str::to_string)
        .collect()
}

fn arr<'a>(v: &'a mut Value, path: &[&str]) -> &'a mut Vec<Value> {
    v.at_mut(path).unwrap().as_array_mut().unwrap()
}

fn add(v: &mut Value, path: &[&str], json: &str) {
    arr(v, path).push(parse(json).unwrap());
}

fn sort_sources(v: &mut Value) {
    arr(v, &["storage", "backup_sources"]).sort_by(|a, b| {
        a.get_str("path")
            .unwrap_or("")
            .cmp(b.get_str("path").unwrap_or(""))
    });
}

/// A mount of the dump's mounts and its backup source: DEV's FSTYPE at AT,
/// its mount root ROOT, OPTS its options.
fn mounted(v: &mut Value, at: &str, dev: &str, fstype: &str, root: &str, opts: &str) {
    add(
        v,
        &["storage", "mounts"],
        &format!(
            r#"{{"target": "{at}", "source": "/dev/{dev}", "fstype": "{fstype}", "device": "{dev}", "root": "{root}", "options": "{opts}", "super_options": "{opts}"}}"#
        ),
    );
    add(
        v,
        &["storage", "backup_sources"],
        &format!(
            r#"{{"path": "{at}", "from": "{at}", "device": "{dev}", "fstype": "{fstype}", "source": "/dev/{dev}", "subvol": null}}"#
        ),
    );
    sort_sources(v);
}

/// neon's p3 split: p3 at its sectors' first half, a new ext4 p4 (UUID
/// ...5572) at the second.
fn with_p4(v: &mut Value) {
    let parts = arr(v, &["storage", "disks", "0", "partitions"]);
    let mut p4 = parts[2].clone();
    let half = parts[2].get_u64("sectors").unwrap() / 2;
    let start = parts[2].get_u64("start_lba").unwrap() + half;
    parts[2].put("sectors", half);
    p4.put("name", "nvme0n1p4");
    p4.put("number", 4u64);
    p4.put("start_lba", start);
    p4.put("sectors", half);
    p4.put("uuid", "7c963e60-0000-4000-8000-000000000004");
    let c = p4.get_mut("content").unwrap();
    c.put("uuid", "7c963e60-a9e9-4688-9250-23110ccd5572");
    c.put("label", "data");
    parts.push(p4);
}

/// The bug as the A100 met it: the plan formats p3 and now mounts it at
/// /mnt/debian (read-write, after / and beside /boot/efi), so the restore
/// puts Debian's files back on it; the backup drive is left alone, the
/// fstab-driven mounts are as they were, and nothing else in the plan
/// names /mnt/debian.
#[test]
fn neon_mounts_debians_root_where_it_was() {
    let b = neon_plan(&neon());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let format = text(b.stage(Stage::Format));
    assert!(
        format.contains("-U 7c963e60-a9e9-4688-9250-23110ccd5571 -L debian_root"),
        "{format}"
    );
    assert_eq!(
        mounts(&b),
        [
            "mount -t ext4 -o defaults /dev/nvme0n1p2 /mnt/bko-target",
            "mount -t vfat -o tz=UTC /dev/nvme0n1p1 /mnt/bko-target/boot/efi",
            "mount -t ext4 -o defaults /dev/nvme0n1p3 /mnt/bko-target/mnt/debian",
        ]
    );
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains(
            "# nvme0n1p3: mounted at /mnt/debian when backed up, by no fstab line\nmount -t ext4"
        ),
        "{m}"
    );
    assert!(m.contains("mkdir -p /mnt/bko-target/mnt/debian\n"), "{m}");
    assert!(!m.contains("bs1-backup"), "{m}");
    assert!(
        b.notes.iter().any(|n| n
            == "the ext4 on nvme0n1p3 was mounted at /mnt/debian when backed up, though fstab has no line for it: mounted there for the restore, read-write here (the source had it read-only), so that its files go back on it; the restored fstab doesn't list it, as the source's didn't"),
        "{:?}",
        b.notes
    );
    assert!(
        b.mount_points
            .contains(&"/mnt/bko-target/mnt/debian".to_string())
    );
    // Nothing outside the mount stage names it (no fstab line is written;
    // the close stage's recursive umount takes it off) but the boot
    // stage's SELinux labels of the mount points, its directory on / with
    // them.
    for st in [Stage::Restore, Stage::Close] {
        assert!(!text(b.stage(st)).contains("mnt/debian"), "{st:?}");
    }
    let boot: Vec<String> = text(b.stage(Stage::Boot))
        .lines()
        .filter(|l| l.contains("mnt/debian"))
        .map(str::to_string)
        .collect();
    assert_eq!(boot.len(), 1, "{boot:?}");
    assert!(
        boot[0].contains(r#"setfiles -r "$r" "$f" "$r"/boot/efi "$r"/mnt/debian;"#),
        "{boot:?}"
    );
    // (close's `mountpoint -q` choice of it and umount-tree: audit r2rerun-1)
    assert!(text(b.stage(Stage::Close)).contains("then umount --recursive /mnt/bko-target;"));
    // The restore leaves nothing more out.
    assert!(!text(b.stage(Stage::Restore)).contains("restore.globs"));
}

/// Without the mount the plan is the old one, word for word, but for the
/// mount and its note: the fix changes nothing else.  A device load
/// doesn't make (the backup drive, a disk the mapping leaves out) is left
/// as before, unsaid.
#[test]
fn neon_without_the_mount_is_the_old_plan() {
    let mut v = neon();
    let mut old = v.clone();
    arr(&mut old, &["storage", "backup_sources"])
        .retain(|b| b.get_str("path") != Some("/mnt/debian"));
    let (b, o) = (neon_plan(&v), neon_plan(&old));
    for st in [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Restore,
        Stage::Close,
    ] {
        assert_eq!(text(b.stage(st)), text(o.stage(st)), "{st:?}");
    }
    // The boot stage labels one mount point more.
    assert_eq!(
        text(b.stage(Stage::Boot)).replace(r#" "$r"/mnt/debian;"#, ";"),
        text(o.stage(Stage::Boot))
    );
    let m = text(b.stage(Stage::Mount));
    let dropped: String = m
        .lines()
        .filter(|l| !l.contains("mnt/debian"))
        .flat_map(|l| [l, "\n"])
        .collect();
    assert_eq!(dropped, text(o.stage(Stage::Mount)));
    assert_eq!(b.notes.len(), o.notes.len() + 1);
    // The backup drive, in a dump made without --only-disk: its device
    // isn't in the dump.
    mounted(
        &mut v,
        "/mnt/bs1-backup",
        "sda4",
        "ext4",
        "/",
        "rw,relatime",
    );
    arr(&mut v, &["storage", "backup_sources"])
        .iter_mut()
        .filter(|b| b.get_str("path") == Some("/mnt/bs1-backup"))
        .for_each(|b| b.put("device", Value::Null));
    let c = neon_plan(&v);
    assert_eq!(mounts(&c), mounts(&b));
    assert_eq!(c.notes, b.notes);
    // A device the mapping doesn't restore.
    let mut v = neon();
    mounted(&mut v, "/media/usb", "sdz1", "vfat", "/", "rw");
    let c = neon_plan(&v);
    assert_eq!(mounts(&c), mounts(&b));
    assert_eq!(c.notes, b.notes);
}

/// The source mount's options never reach the mount stage's (`ro`
/// least of all: the restore writes into it).  A read-write one's note
/// doesn't speak of it.
#[test]
fn read_write_whatever_the_source_had() {
    let mut v = neon();
    for m in arr(&mut v, &["storage", "mounts"]) {
        if m.get_str("target") == Some("/mnt/debian") {
            m.put("options", "rw,noatime,nodev");
            m.put("super_options", "rw,errors=remount-ro");
        }
    }
    let b = neon_plan(&v);
    assert!(mounts(&b).contains(
        &"mount -t ext4 -o defaults /dev/nvme0n1p3 /mnt/bko-target/mnt/debian".to_string()
    ));
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("mounted there for the restore, so that its files go back on it")),
        "{:?}",
        b.notes
    );
}

/// Only a directory of the filesystem mounted there (a bind mount whose
/// filesystem the source didn't mount whole): not mounted, said.
#[test]
fn a_bind_mount_of_a_directory_is_said() {
    let mut v = neon();
    for m in arr(&mut v, &["storage", "mounts"]) {
        if m.get_str("target") == Some("/mnt/debian") {
            m.put("root", "/boot");
        }
    }
    let b = neon_plan(&v);
    assert_eq!(mounts(&b).len(), 2, "{:?}", mounts(&b));
    assert!(
        b.notes.iter().any(|n| n
            == "the ext4 on nvme0n1p3, mounted at /mnt/debian when backed up, is made again empty: only its directory /boot was mounted there (a bind mount, its filesystem not mounted whole), and load mounts whole filesystems; what the backup has under /mnt/debian goes into the filesystem below it"),
        "{:?}",
        b.notes
    );
}

/// Mounts nested either way: fstab's under a mount by hand, mounts by
/// hand under fstab's and under each other; each made after its parent.
#[test]
fn nested_either_way() {
    let mut v = neon();
    with_p4(&mut v);
    add(
        &mut v,
        &["storage", "fstab"],
        r#"{"spec": "UUID=7c963e60-a9e9-4688-9250-23110ccd5572", "file": "/mnt/debian/data", "type": "ext4", "options": "defaults,nofail", "freq": 0, "passno": 2, "resolves_to": "nvme0n1p4"}"#,
    );
    mounted(
        &mut v,
        "/mnt/debian/data",
        "nvme0n1p4",
        "ext4",
        "/",
        "rw,relatime",
    );
    let b = neon_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(
        mounts(&b)[2..],
        [
            "mount -t ext4 -o defaults /dev/nvme0n1p3 /mnt/bko-target/mnt/debian",
            "mount -t ext4 -o defaults /dev/nvme0n1p4 /mnt/bko-target/mnt/debian/data",
        ]
    );
    let mut v = neon();
    with_p4(&mut v);
    arr(&mut v, &["storage", "mounts"]).retain(|m| m.get_str("target") != Some("/mnt/debian"));
    arr(&mut v, &["storage", "backup_sources"])
        .retain(|m| m.get_str("path") != Some("/mnt/debian"));
    mounted(&mut v, "/boot/efi/x/deb", "nvme0n1p3", "ext4", "/", "ro");
    mounted(&mut v, "/boot/efi/x", "nvme0n1p4", "ext4", "/", "rw");
    let b = neon_plan(&v);
    assert_eq!(
        mounts(&b)[1..],
        [
            "mount -t vfat -o tz=UTC /dev/nvme0n1p1 /mnt/bko-target/boot/efi",
            "mount -t ext4 -o defaults /dev/nvme0n1p4 /mnt/bko-target/boot/efi/x",
            "mount -t ext4 -o defaults /dev/nvme0n1p3 /mnt/bko-target/boot/efi/x/deb",
        ]
    );
}

/// A filesystem mounted whole at two paths: mounted at the first (fstab's,
/// else the first by path), its files restored there; the second's left
/// out of the restore, said.
#[test]
fn mounted_twice_is_restored_once() {
    let mut v = neon();
    mounted(&mut v, "/srv/debian", "nvme0n1p3", "ext4", "/", "ro");
    mounted(
        &mut v,
        "/efi",
        "nvme0n1p1",
        "vfat",
        "/",
        "rw,shortname=mixed",
    );
    let b = neon_plan(&v);
    assert_eq!(mounts(&b).len(), 3, "{:?}", mounts(&b));
    assert!(mounts(&b)[2].ends_with(" /dev/nvme0n1p3 /mnt/bko-target/mnt/debian"));
    let r = text(b.stage(Stage::Restore));
    assert!(r.contains("!/srv/debian/**\n"), "{r}");
    assert!(r.contains("!/efi/**\n"), "{r}");
    assert!(r.contains("--glob-file /run/bko-holt/restore.globs"), "{r}");
    assert!(
        r.contains("# left out of the restore: what a filesystem mounted at two paths has at the one that doesn't hold its files (restored at the other; this one stays an empty directory); and the backup tool's own files"),
        "{r}"
    );
    assert!(
        b.notes.iter().any(|n| n
            == "the ext4 on nvme0n1p3 was mounted at /mnt/debian and at /srv/debian when backed up: its files are restored at /mnt/debian only, /srv/debian left an empty directory (the restored system mounts it again where it wants it)"),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "the vfat on nvme0n1p1 was mounted at /boot/efi and at /efi when backed up"
        )),
        "{:?}",
        b.notes
    );
    // Something mounted below the second, and a dump that doesn't tell whether
    // it has files that the first hid: none is left out, so the filesystem's
    // files go there too, said.
    let mut on_efi = v.clone();
    with_p4(&mut v);
    mounted(&mut v, "/srv/debian/data", "nvme0n1p4", "ext4", "/", "rw");
    let b = neon_plan(&v);
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("!/srv/debian/**\n"), "{r}");
    assert!(
        mounts(&b).contains(
            &"mount -t ext4 -o defaults /dev/nvme0n1p4 /mnt/bko-target/srv/debian/data".to_string()
        ),
        "{:?}",
        mounts(&b)
    );
    let why = "since /mnt/debian may not have all of them: the dump, one of an older bko-holt, doesn't tell. That copy takes space on the target, but it may have files that are nowhere else";
    assert!(b.notes.iter().any(|n| n.ends_with(why)), "{:?}", b.notes);
    // A dump that does: only what is mounted below goes there.
    with_p4(&mut on_efi);
    mounted(&mut on_efi, "/efi/data", "nvme0n1p4", "ext4", "/", "rw");
    for (mut v, first, second, its) in [
        (v, "/mnt/debian", "/srv/debian", "ext4 on nvme0n1p3"),
        (on_efi, "/boot/efi", "/efi", "vfat on nvme0n1p1"),
    ] {
        recorded(&mut v);
        let b = neon_plan(&v);
        let r = text(b.stage(Stage::Restore));
        let globs = format!("!{second}/**\n{second}/data/**\n{second}/data\n");
        assert!(r.contains(&globs) && r.contains("\n**\n"), "{r}");
        let below = format!(" /dev/nvme0n1p4 /mnt/bko-target{second}/data");
        let ms = mounts(&b);
        assert!(ms.iter().any(|m| m.ends_with(&below)), "{ms:?}");
        let said = format!(
            "the {its} was mounted at {first} and at {second} when backed up: its files are restored at {first} only, and what the backup has under {second} is left out, but for what was mounted below it, at {second}/data (the restored system mounts it again where it wants it)"
        );
        assert!(b.notes.contains(&said), "{:?}", b.notes);
    }
}

/// Makes V a dump that says what it had hidden, if anything.
fn recorded(v: &mut Value) {
    let storage = v.at_mut(&["storage"]).unwrap();
    storage.put(covered::RECORDED, true);
    storage.put(covered::ONLY_SEEN_AT, Vec::<Value>::new());
}

/// A FAT mounted by hand: the options of its source mount that decide the
/// names it writes and the modes it shows, and `fat_time`'s zone.
#[test]
fn a_fat_keeps_its_name_options() {
    let mut v = neon();
    with_p4(&mut v);
    let parts = arr(&mut v, &["storage", "disks", "0", "partitions"]);
    let mut c = parts[0].get("content").unwrap().clone();
    c.put("uuid", "2AFB-E885");
    parts[3].put("content", c);
    mounted(
        &mut v,
        "/efi2",
        "nvme0n1p4",
        "vfat",
        "/",
        "rw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro",
    );
    let b = neon_plan(&v);
    assert!(
        mounts(&b).contains(&"mount -t vfat -o fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,tz=UTC /dev/nvme0n1p4 /mnt/bko-target/efi2".to_string()),
        "{:?}",
        mounts(&b)
    );
}

/// `bios_mbr` with / on btrfs inside LUKS2 (cryptroot, dm-1): its
/// subvolumes SUBS added, and mounts by hand of (AT, SUBVOL) on dm-1.
fn luks_btrfs(subs: &[&str], at: &[(&str, &str)]) -> Value {
    let mut v = parse(&sample::luks_keyfile()).unwrap();
    for (i, sv) in subs.iter().enumerate() {
        add(
            &mut v,
            &["storage", "btrfs", "0", "subvolumes"],
            &format!(
                r#"{{"id": {}, "top_level": 5, "path": "<FS_TREE>/{sv}", "readonly": false}}"#,
                300 + i
            ),
        );
    }
    add(
        &mut v,
        &["storage", "mounts"],
        r#"{"target": "/", "source": "/dev/mapper/cryptroot", "fstype": "btrfs", "device": "dm-1", "root": "/@rootfs", "options": "rw", "super_options": "rw,subvol=/@rootfs"}"#,
    );
    v.at_mut(&["storage"])
        .unwrap()
        .put("backup_sources", Value::Arr(vec![]));
    add(
        &mut v,
        &["storage", "backup_sources"],
        r#"{"path": "/", "from": "/", "device": "dm-1", "fstype": "btrfs", "source": "/dev/mapper/cryptroot", "subvol": "/@rootfs"}"#,
    );
    add(
        &mut v,
        &["storage", "backup_sources"],
        r#"{"path": "/boot", "from": "/boot", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null}"#,
    );
    for (p, sv) in at {
        add(
            &mut v,
            &["storage", "mounts"],
            &format!(
                r#"{{"target": "{p}", "source": "/dev/mapper/cryptroot", "fstype": "btrfs", "device": "dm-1", "root": "/{sv}", "options": "ro,relatime", "super_options": "rw,compress=zstd:3,subvol=/{sv}"}}"#
            ),
        );
        add(
            &mut v,
            &["storage", "backup_sources"],
            &format!(
                r#"{{"path": "{p}", "from": "{p}", "device": "dm-1", "fstype": "btrfs", "source": "/dev/mapper/cryptroot", "subvol": "/{sv}"}}"#
            ),
        );
    }
    sort_sources(&mut v);
    v
}

fn vda_plan(v: &Value) -> Built {
    plan_of(v, &[("vda", "vdb")], &[])
}

/// On LUKS: a sibling subvolume by hand at /data is mounted there through
/// the opened mapping, with the source's compression; one nested in / at
/// its own path (/srv, `MicroOS`'s /etc's way) needs no mount and isn't
/// said; the top level by hand at /mnt/top is mounted by subvolid=5, and
/// where the subvolumes mounted elsewhere show again under it (aliases)
/// is left out of the restore.
#[test]
fn btrfs_subvolumes_by_hand() {
    let v = luks_btrfs(
        &["@data", "@rootfs/srv"],
        &[
            ("/data", "@data"),
            ("/srv", "@rootfs/srv"),
            ("/mnt/top", ""),
        ],
    );
    let b = vda_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let ms = mounts(&b);
    assert!(
        ms.contains(&"mount -t btrfs -o subvol=/@data,compress=zstd:3 /dev/mapper/cryptroot /mnt/bko-target/data".to_string()),
        "{ms:?}"
    );
    assert!(
        ms.contains(&"mount -t btrfs -o subvolid=5,compress=zstd:3 /dev/mapper/cryptroot /mnt/bko-target/mnt/top".to_string()),
        "{ms:?}"
    );
    assert!(!ms.iter().any(|m| m.ends_with("/srv")), "{ms:?}");
    assert!(!b.notes.iter().any(|n| n.contains("/srv")), "{:?}", b.notes);
    let r = text(b.stage(Stage::Restore));
    assert!(r.contains("!/mnt/top/@rootfs/**\n"), "{r}");
    assert!(r.contains("!/mnt/top/@data/**\n"), "{r}");
}

/// A subvolume by hand that the dump's list doesn't have: not mounted,
/// said.  A subvolume mounted twice (by fstab at /, by hand at
/// /mnt/root): restored at / only.
#[test]
fn btrfs_what_cant_be_mounted_is_said() {
    let v = luks_btrfs(&[], &[("/data", "@gone"), ("/mnt/root", "@rootfs")]);
    let b = vda_plan(&v);
    let ms = mounts(&b);
    assert_eq!(ms.len(), 2, "{ms:?}");
    assert!(
        b.notes.iter().any(|n| n
            == "the btrfs on dm-1, mounted at /data when backed up, is made again empty: its subvolume @gone isn't one the dump lists for the filesystem; what the backup has under /data goes into the filesystem below it"),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n
                .starts_with("the btrfs on dm-1 was mounted at / and at /mnt/root when backed up")),
        "{:?}",
        b.notes
    );
    assert!(text(b.stage(Stage::Restore)).contains("!/mnt/root/**\n"));
}

/// An ext4 LV that no fstab line mounts: mounted from its node.
#[test]
fn an_lv_by_hand() {
    let mut v = parse(&sample::fittable_lvm(false)).unwrap();
    // The swap LV holds an ext4 instead, mounted by hand at /var/lib/x.
    let dm = arr(&mut v, &["storage", "dm_devices"]);
    let mut c = dm[0].get("content").unwrap().clone();
    c.put("uuid", "e4e4e4e4-0000-4000-8000-000000000005");
    c.put("blocks", 131_072u64);
    c.put("size_bytes", 536_870_912u64);
    dm[1].put("content", c);
    v.at_mut(&["storage"])
        .unwrap()
        .put("backup_sources", Value::Arr(vec![]));
    add(
        &mut v,
        &["storage", "backup_sources"],
        r#"{"path": "/", "from": "/", "device": "dm-0", "fstype": "ext4", "source": "/dev/mapper/vg0-root", "subvol": null}"#,
    );
    add(
        &mut v,
        &["storage", "backup_sources"],
        r#"{"path": "/boot", "from": "/boot", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null}"#,
    );
    mounted(&mut v, "/var/lib/x", "dm-1", "ext4", "/", "rw");
    let b = vda_plan(&v);
    let ms = mounts(&b);
    let last = ms.last().unwrap();
    assert!(
        last.starts_with("mount -t ext4 -o defaults /dev/")
            && last.ends_with(" /mnt/bko-target/var/lib/x")
            && last.contains("swap"),
        "{ms:?}"
    );
}

/// neon's p4 (`with_p4`) holding CONTENT instead of an ext4.
fn p4_holds(v: &mut Value, content: &str) {
    with_p4(v);
    arr(v, &["storage", "disks", "0", "partitions"])[3].put("content", parse(content).unwrap());
}

/// A FAT udisks mounted (uid=, gid=, masks, showexec): the mount stage's
/// mount has them too, since vfat refuses the restore's chown to another
/// owner than the mount's, and a chmod to a mode its masks don't show
/// (EPERM, which fails the strict restore).
#[test]
fn a_fat_by_udisks_keeps_its_owner_and_masks() {
    let mut v = neon();
    let c = arr(&mut v, &["storage", "disks", "0", "partitions"])[0]
        .get("content")
        .unwrap()
        .clone();
    with_p4(&mut v);
    let mut c = c;
    c.put("uuid", "2AFB-E886");
    arr(&mut v, &["storage", "disks", "0", "partitions"])[3].put("content", c);
    mounted(
        &mut v,
        "/media/m/DATA",
        "nvme0n1p4",
        "vfat",
        "/",
        "rw,nosuid,nodev,relatime,uid=1000,gid=1000,fmask=0177,dmask=0077,allow_utime=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,showexec,utf8,flush,errors=remount-ro",
    );
    let b = neon_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        mounts(&b).contains(&"mount -t vfat -o uid=1000,gid=1000,fmask=0177,dmask=0077,allow_utime=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,showexec,utf8,tz=UTC /dev/nvme0n1p4 /mnt/bko-target/media/m/DATA".to_string()),
        "{:?}",
        mounts(&b)
    );
}

/// A filesystem load makes none of (NTFS), on a partition it writes:
/// not mounted, and the plan says where its files go.
#[test]
fn ntfs_by_hand_is_said() {
    let mut v = neon();
    p4_holds(
        &mut v,
        r#"{"type": "ntfs", "usage": "filesystem", "uuid": "0123456789ABCDEF", "label": "Win"}"#,
    );
    mounted(&mut v, "/mnt/win", "nvme0n1p4", "ntfs3", "/", "rw,relatime");
    let b = neon_plan(&v);
    assert!(
        !mounts(&b).iter().any(|m| m.contains("/mnt/win")),
        "{:?}",
        mounts(&b)
    );
    assert!(
        b.notes.iter().any(|n| n
            == "the ntfs3 on nvme0n1p4, mounted at /mnt/win when backed up, is made again empty: load makes no ntfs3 there; what the backup has under /mnt/win goes into the filesystem below it"),
        "{:?}",
        b.notes
    );
}

/// XFS: a clone mounted nouuid beside its original keeps nouuid (XFS
/// refuses a second filesystem of one UUID without it); one made with an
/// external log is mounted with logdev= of the log the format stage made
/// it with.
#[test]
fn xfs_keeps_nouuid_and_its_log() {
    let xfs = r#"{"type": "xfs", "usage": "filesystem", "uuid": "bc000000-0000-4000-8000-000000000001", "label": null,
                 "block_size": 4096, "blocks": 262144, "size_bytes": 1073741824, "ag_blocks": 65536, "ag_count": 4,
                 "log_blocks": 2560, "free_blocks": 200000, "features": ["crc", "finobt"]}"#;
    let mut v = neon();
    arr(&mut v, &["storage", "disks", "0", "partitions"])[2].put("content", parse(xfs).unwrap());
    p4_holds(&mut v, xfs);
    for m in arr(&mut v, &["storage", "mounts"]) {
        if m.get_str("target") == Some("/mnt/debian") {
            m.put("fstype", "xfs");
            m.put("super_options", "ro,attr2,inode64,logbufs=8,noquota");
        }
    }
    for b in arr(&mut v, &["storage", "backup_sources"]) {
        if b.get_str("path") == Some("/mnt/debian") {
            b.put("fstype", "xfs");
        }
    }
    mounted(
        &mut v,
        "/mnt/clone",
        "nvme0n1p4",
        "xfs",
        "/",
        "rw,relatime,nouuid,attr2,inode64,noquota",
    );
    let b = neon_plan(&v);
    let ms = mounts(&b);
    assert!(
        ms.contains(
            &"mount -t xfs -o defaults /dev/nvme0n1p3 /mnt/bko-target/mnt/debian".to_string()
        ),
        "{ms:?}"
    );
    assert!(
        ms.contains(&"mount -t xfs -o nouuid /dev/nvme0n1p4 /mnt/bko-target/mnt/clone".to_string()),
        "{ms:?}"
    );
    // p3's XFS with its log on p4.
    let mut v = neon();
    arr(&mut v, &["storage", "disks", "0", "partitions"])[2].put("content", parse(xfs).unwrap());
    p4_holds(&mut v, r#"{"type": "xfs_external_log", "usage": "other"}"#);
    for m in arr(&mut v, &["storage", "mounts"]) {
        if m.get_str("target") == Some("/mnt/debian") {
            m.put("fstype", "xfs");
            m.put(
                "super_options",
                "ro,attr2,inode64,logdev=/dev/nvme0n1p4,noquota",
            );
        }
    }
    for b in arr(&mut v, &["storage", "backup_sources"]) {
        if b.get_str("path") == Some("/mnt/debian") {
            b.put("fstype", "xfs");
        }
    }
    add(
        &mut v,
        &["storage", "xfs_external_logs"],
        r#"{"filesystem_uuid": "bc000000-0000-4000-8000-000000000001", "log_device": "nvme0n1p4"}"#,
    );
    let b = neon_plan(&v);
    assert!(
        text(b.stage(Stage::Format)).contains("logdev=/dev/nvme0n1p4"),
        "{}",
        text(b.stage(Stage::Format))
    );
    assert!(
        mounts(&b).contains(
            &"mount -t xfs -o logdev=/dev/nvme0n1p4 /dev/nvme0n1p3 /mnt/bko-target/mnt/debian"
                .to_string()
        ),
        "{:?}",
        mounts(&b)
    );
}

/// An fstab line (noauto) names p3 at /srv/zz, where it wasn't mounted
/// when backed up; it was mounted by hand at /mnt/debian, where the backup
/// has its files.  Mounted at /mnt/debian only, its files restored there:
/// a noauto line the source hadn't mounted isn't mounted for the restore
/// (audit cmds2-7), so the backup's /srv/zz (the root's directory) goes
/// back on the root, its metadata with it, not onto p3's root.  A note
/// says where p3's files come back.
#[test]
fn an_fstab_line_not_mounted_when_backed_up() {
    let mut v = neon();
    add(
        &mut v,
        &["storage", "fstab"],
        r#"{"spec": "UUID=7c963e60-a9e9-4688-9250-23110ccd5571", "file": "/srv/zz", "type": "ext4", "options": "noauto", "freq": 0, "passno": 0, "resolves_to": "nvme0n1p3"}"#,
    );
    let b = neon_plan(&v);
    let ms = mounts(&b);
    assert!(
        ms.contains(
            &"mount -t ext4 -o defaults /dev/nvme0n1p3 /mnt/bko-target/mnt/debian".to_string()
        ) && !ms.iter().any(|m| m.ends_with(" /mnt/bko-target/srv/zz")),
        "{ms:?}"
    );
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("!/srv/zz"), "{r}");
    assert!(!r.contains("!/mnt/debian"), "{r}");
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "fstab's /srv/zz (nvme0n1p3) is noauto and wasn't mounted when the source was dumped, so it isn't mounted for the restore: its files come back through /mnt/debian"
        )),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("/srv/zz") && n.contains("made empty")),
        "{:?}",
        b.notes
    );
}

/// Without --repo, the note on restoring by hand names the second mount
/// point to leave out.
#[test]
fn by_hand_leaves_out_the_second_mount() {
    let mut v = neon();
    mounted(&mut v, "/srv/debian", "nvme0n1p3", "ext4", "/", "ro");
    let l = Layout::from_json(v).unwrap();
    let crate::load::Parsed::Run(o) = crate::load::parse_args(&["l.json".to_string()]).unwrap()
    else {
        unreachable!()
    };
    let m = Mapping {
        pairs: vec![("nvme0n1".into(), "nvme0n1".into())],
        ..Mapping::default()
    };
    let b = build(&l, &o, &m);
    let r = text(b.stage(Stage::Restore));
    assert!(r.contains("leave out /srv/debian/** too"), "{r}");
}

/// A snapper snapshot (read-only, of @rootfs) mounted by hand at
/// /mnt/snap: reached at its own path through / already, so restored
/// there as without the mount (a shared snapshot of @rootfs still), and
/// /mnt/snap left out of the restore.
#[test]
fn a_snapshot_by_hand_stays_a_shared_snapshot() {
    let snap = "@rootfs/.snapshots/1/snapshot";
    let with_ids = |mut v: Value| {
        for sv in arr(&mut v, &["storage", "btrfs", "0", "subvolumes"]) {
            match sv.get_str("path") {
                Some("<FS_TREE>/@rootfs") => {
                    sv.put("uuid", "11111111-0000-4000-8000-000000000001");
                }
                Some(p) if p.ends_with("/snapshot") => {
                    sv.put("readonly", true);
                    sv.put("parent_uuid", "11111111-0000-4000-8000-000000000001");
                    sv.put("uuid", "11111111-0000-4000-8000-000000000002");
                }
                _ => {}
            }
        }
        v
    };
    let subs = ["@rootfs/.snapshots", snap];
    let old = vda_plan(&with_ids(luks_btrfs(&subs, &[])));
    let b = vda_plan(&with_ids(luks_btrfs(&subs, &[("/mnt/snap", snap)])));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(text(b.stage(Stage::Format)), text(old.stage(Stage::Format)));
    assert_eq!(mounts(&b), mounts(&old));
    let r = text(b.stage(Stage::Restore));
    assert!(r.contains("!/mnt/snap/**\n"), "{r}");
    let snapshot = "btrfs subvolume snapshot /run/bko-holt/btrfs/b7b7b7b7-0000-4000-8000-000000000003/@rootfs \"$d\"";
    assert!(
        text(old.stage(Stage::Restore)).contains(snapshot),
        "{}",
        text(old.stage(Stage::Restore))
    );
    assert!(r.contains(snapshot), "{r}");
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "the btrfs on dm-1 was mounted at /.snapshots/1/snapshot and at /mnt/snap when backed up"
        )),
        "{:?}",
        b.notes
    );
}

/// A btrfs fstab line (noauto) names @data at /mnt/data, where it wasn't
/// mounted when backed up; it was mounted by hand at /data, where the
/// backup has its files.  Mounted at /data only (a noauto line the source
/// hadn't mounted isn't mounted for the restore: audit cmds2-7), its files
/// restored there; the backup's /mnt/data (the root's directory) goes
/// back on the root.  Not left out at /data, as when /mnt/data held them.
#[test]
fn a_btrfs_fstab_line_not_mounted_when_backed_up() {
    let mut v = luks_btrfs(&["@data"], &[("/data", "@data")]);
    add(
        &mut v,
        &["storage", "fstab"],
        r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/mnt/data", "type": "btrfs", "options": "noauto,subvol=@data", "freq": 0, "passno": 0, "resolves_to": "dm-1"}"#,
    );
    let b = vda_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let ms = mounts(&b);
    assert!(
        ms.contains(&"mount -t btrfs -o subvol=/@data,compress=zstd:3 /dev/mapper/cryptroot /mnt/bko-target/data".to_string())
            && !ms.iter().any(|m| m.ends_with(" /mnt/bko-target/mnt/data")),
        "{ms:?}"
    );
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("!/mnt/data"), "{r}");
    assert!(!r.contains("!/data/**"), "{r}");
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "fstab's /mnt/data (dm-1, btrfs subvolume @data) is noauto and wasn't mounted when the source was dumped, so it isn't mounted for the restore: its files come back through /data"
        )),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("restored at /mnt/data only")),
        "{:?}",
        b.notes
    );
}

/// A subvolume nested in @rootfs at /home/m/vm, which @home's mount at
/// /home covers, mounted by hand at /mnt/vm: it shows nowhere through /,
/// so it is mounted at /mnt/vm, where the backup has its files.  The same
/// under an ext4 /home.
#[test]
fn a_nested_subvolume_under_another_mount_by_hand() {
    let home = r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/home", "type": "btrfs", "options": "subvol=@home", "freq": 0, "passno": 0, "resolves_to": "dm-1"}"#;
    let mut v = luks_btrfs(
        &["@home", "@rootfs/home/m/vm"],
        &[("/home", "@home"), ("/mnt/vm", "@rootfs/home/m/vm")],
    );
    add(&mut v, &["storage", "fstab"], home);
    let b = vda_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let ms = mounts(&b);
    assert!(
        ms.contains(&"mount -t btrfs -o subvol=/@rootfs/home/m/vm,compress=zstd:3 /dev/mapper/cryptroot /mnt/bko-target/mnt/vm".to_string()),
        "{ms:?}"
    );
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("!/mnt/vm"), "{r}");
    assert!(
        !b.notes.iter().any(|n| n.contains("/home/m/vm only")),
        "{:?}",
        b.notes
    );
    // /home on vda1 (an ext4 of the dump) instead.
    let mut v = luks_btrfs(&["@rootfs/home/m/vm"], &[("/mnt/vm", "@rootfs/home/m/vm")]);
    add(
        &mut v,
        &["storage", "fstab"],
        r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/home", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"}"#,
    );
    let b = vda_plan(&v);
    let ms = mounts(&b);
    assert!(
        ms.iter().any(|m| m.ends_with(" /mnt/bko-target/mnt/vm")),
        "{ms:?}"
    );
    assert!(!text(b.stage(Stage::Restore)).contains("!/mnt/vm"));
}

/// A FAT mounted by hand at /media/m/DATA (uid=, masks) that an fstab
/// line (noauto, umask=0077) names at /data: the noauto line the source
/// hadn't mounted isn't mounted for the restore (audit cmds2-7), so the
/// only mount of the device is the one by hand, with its options, which
/// the restore's chown and chmod there need; the backup's /data (the
/// root's directory) goes back on the root.
#[test]
fn a_fat_by_hand_and_noauto_share_the_options() {
    let mut v = neon();
    let c = arr(&mut v, &["storage", "disks", "0", "partitions"])[0]
        .get("content")
        .unwrap()
        .clone();
    with_p4(&mut v);
    let mut c = c;
    c.put("uuid", "2AFB-E886");
    arr(&mut v, &["storage", "disks", "0", "partitions"])[3].put("content", c);
    mounted(
        &mut v,
        "/media/m/DATA",
        "nvme0n1p4",
        "vfat",
        "/",
        "rw,relatime,uid=1000,gid=1000,fmask=0177,dmask=0077",
    );
    add(
        &mut v,
        &["storage", "fstab"],
        r#"{"spec": "UUID=2AFB-E886", "file": "/data", "type": "vfat", "options": "noauto,umask=0077", "freq": 0, "passno": 0, "resolves_to": "nvme0n1p4"}"#,
    );
    let b = neon_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let ms = mounts(&b);
    let at = |p: &str| ms.iter().position(|m| m.ends_with(p));
    let (None, Some(media)) = (
        at(" /mnt/bko-target/data"),
        at(" /mnt/bko-target/media/m/DATA"),
    ) else {
        panic!("{ms:?}")
    };
    assert!(
        ms[media].starts_with(
            "mount -t vfat -o uid=1000,gid=1000,fmask=0177,dmask=0077,tz=UTC /dev/nvme0n1p4 "
        ),
        "{ms:?}"
    );
    assert!(!text(b.stage(Stage::Restore)).contains("!/data"));
    assert!(
        b.notes.iter().any(|n| n.starts_with("fstab's /data (nvme0n1p4) is noauto")
            && n.contains("its files come back through /media/m/DATA")),
        "{:?}",
        b.notes
    );
}

/// The same FAT's noauto fstab line at /boot/data instead, which is
/// mounted for the restore all the same (the boot stage writes below
/// /boot): mounted at both, its files restored at /media/m/DATA, the
/// backup's /boot/data left out; no note says it comes back empty.
#[test]
fn a_fat_by_hand_and_a_boot_noauto_line_are_both_mounted() {
    let mut v = neon();
    let c = arr(&mut v, &["storage", "disks", "0", "partitions"])[0]
        .get("content")
        .unwrap()
        .clone();
    with_p4(&mut v);
    let mut c = c;
    c.put("uuid", "2AFB-E886");
    arr(&mut v, &["storage", "disks", "0", "partitions"])[3].put("content", c);
    mounted(
        &mut v,
        "/media/m/DATA",
        "nvme0n1p4",
        "vfat",
        "/",
        "rw,relatime,uid=1000,gid=1000,fmask=0177,dmask=0077",
    );
    add(
        &mut v,
        &["storage", "fstab"],
        r#"{"spec": "UUID=2AFB-E886", "file": "/boot/data", "type": "vfat", "options": "noauto,umask=0077", "freq": 0, "passno": 0, "resolves_to": "nvme0n1p4"}"#,
    );
    let b = neon_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let ms = mounts(&b);
    assert!(
        ms.iter().any(|m| m.ends_with(" /mnt/bko-target/boot/data")),
        "{ms:?}"
    );
    assert!(
        ms.iter().any(|m| m.ends_with(" /mnt/bko-target/media/m/DATA")),
        "{ms:?}"
    );
    assert!(text(b.stage(Stage::Restore)).contains("!/boot/data"));
    assert!(
        b.notes.iter().any(|n| n.starts_with("fstab's /boot/data (nvme0n1p4) is noauto")
            && n.contains("its files come back through /media/m/DATA")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("made empty")),
        "{:?}",
        b.notes
    );
}

/// A btrfs whose superblock has `compress_zstd` and nothing that says
/// so, mounted by hand with nodatasum and nodatacow: written through
/// compress-force=zstd, without nodatacow and nodatasum (which would
/// turn compression off again), and the plan says so.
#[test]
fn btrfs_forced_zstd_beats_nodatacow() {
    let mut v = luks_btrfs(&["@data"], &[("/data", "@data")]);
    v.at_mut(&["storage", "dm_devices", "0", "content"])
        .unwrap()
        .put("features", parse(r#"["compress_zstd"]"#).unwrap());
    for sv in arr(&mut v, &["storage", "btrfs", "0", "subvolumes"]) {
        sv.put("properties", parse("{}").unwrap());
    }
    for m in arr(&mut v, &["storage", "mounts"]) {
        if m.get_str("target") == Some("/data") {
            m.put("super_options", "rw,nodatasum,nodatacow,subvol=/@data");
        }
    }
    let b = vda_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let ms = mounts(&b);
    assert!(
        ms.contains(&"mount -t btrfs -o subvol=/@data,compress-force=zstd /dev/mapper/cryptroot /mnt/bko-target/data".to_string()),
        "{ms:?}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "the btrfs on dm-1, mounted at /data with nodatasum,nodatacow when backed up, is mounted for the restore without"
        )),
        "{:?}",
        b.notes
    );
}

/// An fstab line for `luks_btrfs`'s btrfs: at FILE, its type TY.
fn dm1_line(v: &mut Value, file: &str, ty: &str, opts: &str) {
    add(
        v,
        &["storage", "fstab"],
        &format!(
            r#"{{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "{file}", "type": "{ty}", "options": "{opts}", "freq": 0, "passno": 0, "resolves_to": "dm-1"}}"#
        ),
    );
}

/// The plan of what MAKE gives for a line's type is the same for `auto`, and
/// for a list, as for `btrfs`, but for that line's `-t`.
fn same_as_btrfs(make: &dyn Fn(&str) -> Value) {
    let want = vda_plan(&make("btrfs"));
    assert!(want.problems.is_empty(), "{:?}", want.problems);
    for ty in ["auto", "btrfs,auto", "ext4,btrfs"] {
        let b = vda_plan(&make(ty));
        for st in Stage::ALL {
            let got = text(b.stage(st)).replace(&format!("-t {ty} "), "-t btrfs ");
            assert_eq!(got, text(want.stage(st)), "{ty}: {st:?}");
        }
        assert_eq!(b.notes, want.notes, "{ty}");
        assert_eq!(b.problems, want.problems, "{ty}");
    }
}

const TIMESHIFT: &str = "timeshift-btrfs/snapshots/2026-11-15_10-00-01/@";
const SNAPPER: &str = "@rootfs/.snapshots/1/snapshot";

/// A Timeshift snapshot isn't made, unless a line of fstab mounts it, as this
/// one of type `auto`: with the snapshot not made, its mount failed.
#[test]
fn auto_line_of_a_timeshift_snapshot() {
    let make = |ty: &str| {
        let mut v = luks_btrfs(&[TIMESHIFT], &[("/mnt/old", TIMESHIFT)]);
        dm1_line(&mut v, "/mnt/old", ty, &format!("ro,subvol={TIMESHIFT}"));
        v
    };
    same_as_btrfs(&make);
    let b = vda_plan(&make("auto"));
    let made = format!("/{TIMESHIFT}\n");
    let f = text(b.stage(Stage::Format));
    assert!(f.contains(&made), "{f}");
}

#[test]
fn auto_line_of_a_snapper_snapshot() {
    same_as_btrfs(&|ty| {
        let subs = ["@rootfs/.snapshots", SNAPPER];
        let mut v = luks_btrfs(&subs, &[("/mnt/old", SNAPPER)]);
        dm1_line(&mut v, "/mnt/old", ty, &format!("ro,subvol={SNAPPER}"));
        v
    });
}

/// Its mount failed before the dump, or was taken off (nofail): not mounted
/// for the restore either (`line_unmounted`), whatever its type.
#[test]
fn auto_line_not_mounted_when_dumped() {
    same_as_btrfs(&|ty| {
        let mut v = luks_btrfs(&[TIMESHIFT], &[]);
        dm1_line(
            &mut v,
            "/mnt/old",
            ty,
            &format!("nofail,subvol={TIMESHIFT}"),
        );
        v
    });
}

#[test]
fn auto_line_of_a_plain_subvolume() {
    same_as_btrfs(&|ty| {
        let mut v = luks_btrfs(&["@data"], &[("/data", "@data")]);
        dm1_line(&mut v, "/data", ty, "subvol=@data");
        v
    });
}

#[test]
fn auto_line_of_the_top_level() {
    same_as_btrfs(&|ty| {
        let at = [("/data", "@data"), ("/mnt/top", "")];
        let mut v = luks_btrfs(&["@data", TIMESHIFT], &at);
        dm1_line(&mut v, "/data", "btrfs", "subvol=@data");
        dm1_line(&mut v, "/mnt/top", ty, "subvolid=5");
        v
    });
}

/// The top level mounted by hand, and a line of a subvolume that wasn't: that
/// line isn't taken for one of the top level.
#[test]
fn auto_line_beside_the_top_level_by_hand() {
    same_as_btrfs(&|ty| {
        let mut v = luks_btrfs(&["@data"], &[("/mnt/top", "")]);
        dm1_line(&mut v, "/data", ty, "nofail,subvol=@data");
        v
    });
}

#[test]
fn auto_line_of_the_root() {
    same_as_btrfs(&|ty| {
        let mut v = luks_btrfs(&["@rootfs/.snapshots", SNAPPER], &[]);
        for e in arr(&mut v, &["storage", "fstab"]) {
            if e.get_str("file") == Some("/") {
                e.put("type", ty);
            }
        }
        v
    });
}

/// A layout without its subvolumes' list (its dump couldn't read them).
#[test]
fn auto_line_without_a_subvolume_list() {
    same_as_btrfs(&|ty| {
        let mut v = luks_btrfs(&[], &[]);
        dm1_line(&mut v, "/data", ty, "nofail,subvol=@data");
        without_a_list(&mut v);
        v
    });
}

fn without_a_list(v: &mut Value) {
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put("subvolumes", Value::Null);
}

/// A default subvolume that the dump couldn't read: load refuses the layout,
/// and the dump says so, for a line that mounts it.  Not for an `auto` line that
/// is noauto where nothing was mounted: it goes on, with a note.
#[test]
fn auto_line_of_a_default_that_wasnt_read() {
    for (ty, opts, was_there, refused) in [
        ("btrfs", "noauto,user", false, true),
        ("auto", "noauto,user", false, false),
        ("btrfs,auto", "noauto,user", false, false),
        ("auto", "noauto,user", true, true),
        ("auto", "nofail", false, true),
    ] {
        let what = format!("{ty} {opts} {was_there}");
        let at = [("/data", "@data"), ("/mnt/top", "@data")];
        let mut v = luks_btrfs(&["@data"], &at[..=usize::from(was_there)]);
        let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
        fs.put("mounted", true);
        fs.put("default_subvolume", Value::Null);
        dm1_line(&mut v, "/mnt/top", ty, opts);
        let b = vda_plan(&v);
        let is_refused = |p: &String| p.contains("which fstab mounts at /mnt/top");
        assert_eq!(b.problems.iter().any(is_refused), refused, "{what}");
        assert_eq!(b.problems.len(), usize::from(refused), "{:?}", b.problems);
        let goes_on = |n: &String| n.contains("its default subvolume: it's left the top level");
        let ns = &b.notes;
        assert_eq!(ns.iter().any(goes_on), !refused, "{what}: {ns:?}");
        let marks = crate::load::layout::default_unread_warnings(&v);
        assert_eq!(marks.len(), usize::from(refused), "{what}: {marks:?}");
    }
}

/// A btrfs whose compression only an `auto` line gives keeps to that line's
/// (`btrfs_forces_zstd`), and one that nothing gives is forced on an `auto`
/// line too.
#[test]
fn auto_line_of_a_compressed_btrfs() {
    for opts in ["subvol=@data,compress=zstd:1", "subvol=@data"] {
        same_as_btrfs(&|ty| {
            let mut v = luks_btrfs(&["@data"], &[("/data", "@data")]);
            dm1_line(&mut v, "/data", ty, opts);
            compressed(&mut v);
            v
        });
    }
}

/// `luks_btrfs`'s btrfs written through zstd, with no property that says so.
fn compressed(v: &mut Value) {
    let c = v.at_mut(&["storage", "dm_devices", "0", "content"]);
    let features = parse(r#"["compress_zstd"]"#).unwrap();
    c.unwrap().put("features", features);
    for sv in arr(v, &["storage", "btrfs", "0", "subvolumes"]) {
        sv.put("properties", parse("{}").unwrap());
    }
}

/// @rootfs/var/www/html mounted by hand at /var/www, a directory above its
/// own place: that mount hides /var/www/html, so the backup has the files at
/// /var/www only.  Mounted there, nothing left out.
#[test]
fn a_nested_subvolume_by_hand_above_its_own_place() {
    let sv = "@rootfs/var/www/html";
    let b = vda_plan(&luks_btrfs(&[sv], &[("/var/www", sv)]));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("!/var/www"), "{r}");
    let ms = mounts(&b);
    let is_its = |m: &String| {
        m.contains(&format!("subvol=/{sv},")) && m.ends_with(" /mnt/bko-target/var/www")
    };
    assert!(ms.iter().any(is_its), "{ms:?}");
    let only = b.notes.iter().any(|n| n.contains("/var/www/html only"));
    assert!(!only, "{:?}", b.notes);
}

/// The same with a second mount by hand of it, at /srv/www: restored at the
/// first by path, the other left out.
#[test]
fn a_nested_subvolume_by_hand_above_its_own_place_and_elsewhere() {
    let sv = "@rootfs/var/www/html";
    let b = vda_plan(&luks_btrfs(&[sv], &[("/srv/www", sv), ("/var/www", sv)]));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("!/srv/www"), "{r}");
    assert!(r.contains("!/var/www/**\n"), "{r}");
    let ms = mounts(&b);
    let is_its = |m: &String| m.ends_with(" /mnt/bko-target/srv/www");
    assert!(ms.iter().any(is_its), "{ms:?}");
}

/// Such a one that was hidden itself, by a mount made later above it, or that an
/// older dump shows may have been: the backup has another's files at /var/www,
/// which don't go onto it.
#[test]
fn a_nested_subvolume_that_was_hidden_above_its_own_place() {
    let sv = "@var/www/html";
    let old = luks_btrfs(&["@var", sv], &[("/var/www", sv), ("/var", "@var")]);
    let mut new = old.clone();
    let by = r#"{"target": "/var", "source": "/dev/mapper/cryptroot", "fstype": "btrfs", "device": "dm-1", "root": "/@var", "subvol": "@var", "seen": "all"}"#;
    for m in arr(&mut new, &["storage", "mounts"]) {
        if m.get_str("target") == Some("/var/www") {
            m.put("covered_by", parse(by).unwrap());
        }
    }
    for v in [&old, &new] {
        let b = vda_plan(v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let r = text(b.stage(Stage::Restore));
        assert!(r.contains("!/var/www/**\n"), "{r}");
        let ms = mounts(&b);
        let is_its = |m: &String| m.ends_with(" /mnt/bko-target/var/www");
        assert!(!ms.iter().any(is_its), "{ms:?}");
        let is_said = |n: &String| n.contains("/var/www ") && n.contains("left out of the restore");
        assert!(b.notes.iter().any(is_said), "{:?}", b.notes);
    }
    // `mount --move` brought it there since: a newer dump says that of no mount
    // that it was hidden.
    let mut moved = old;
    recorded(&mut moved);
    let b = vda_plan(&moved);
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("!/var/www"), "{r}");
    let ms = mounts(&b);
    let is_its = |m: &String| m.ends_with(" /mnt/bko-target/var/www");
    assert!(ms.iter().any(is_its), "{ms:?}");
}

/// A subvolume by hand at /srv, below which fstab mounts the top level: that
/// shows it, where it is restored.
#[test]
fn a_subvolume_that_a_mount_below_it_shows() {
    let mut v = luks_btrfs(&["@data"], &[("/srv", "@data"), ("/srv/top", "")]);
    dm1_line(&mut v, "/srv/top", "btrfs", "subvolid=5");
    let b = vda_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let ms = mounts(&b);
    let is_its = |m: &String| m.ends_with(" /mnt/bko-target/srv");
    assert!(!ms.iter().any(is_its), "{ms:?}");
    let said = "at /srv when backed up: restored at /srv/top/@data, and its files at /srv go into";
    assert!(b.notes.iter().any(|n| n.contains(said)), "{:?}", b.notes);
    // Where the dump tells that nothing of it was hidden there: only there.
    recorded(&mut v);
    let b = vda_plan(&v);
    assert_eq!(mounts(&b), ms);
    let r = text(b.stage(Stage::Restore));
    let globs = "\n!/srv/**\n/srv/top/**\n/srv/top\n!/srv/top/@rootfs/**\n";
    assert!(r.contains(globs) && r.contains("\n**\n"), "{r}");
    // (And / has its own directory /srv there, with what is under the mount.)
    let own = "\n/srv/top/@rootfs/srv/**\n/srv/top/@rootfs/srv\n";
    assert!(r.contains(own) && r.contains("\n!/srv\n"), "{r}");
    let said = "its files are restored at /srv/top/@data only, and what the backup has under /srv is left out, but for what was mounted below it, at /srv/top, and for the files, if any, that the directory /srv has under that mount, which are in /srv/top/@rootfs/srv (";
    assert!(b.notes.iter().any(|n| n.contains(said)), "{:?}", b.notes);
}

/// A snapper snapshot by hand at /.snapshots, above its own place.
#[test]
fn a_snapshot_by_hand_above_its_own_place() {
    let subs = ["@rootfs/.snapshots", SNAPPER];
    let b = vda_plan(&luks_btrfs(&subs, &[("/.snapshots", SNAPPER)]));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("!/.snapshots/**"), "{r}");
    let ms = mounts(&b);
    let is_its = |m: &String| m.ends_with(" /mnt/bko-target/.snapshots");
    assert!(ms.iter().any(is_its), "{ms:?}");
}

/// The plan of what MAKE gives for a line's options is the same with K=VALUE in
/// quotes, after another K (WRONG), or before one from a quote on that isn't
/// closed, as with it alone, but for the option as that line has it.
fn same_as_plain(k: &str, value: &str, wrong: &str, make: &dyn Fn(&str) -> Value) {
    let plain = format!("{k}={value}");
    let want = vda_plan(&make(&plain));
    assert!(want.problems.is_empty(), "{:?}", want.problems);
    for said in [
        format!(r#"{k}="{value}""#),
        format!("{k}={wrong},{plain}"),
        format!(r#"{k}="{wrong}",{k}="{value}""#),
        format!(r#"{plain},{k}="{wrong}"#),
        format!(r#"{plain},x="a,{k}={wrong}"#),
    ] {
        let b = vda_plan(&make(&said.replace('"', r#"\""#)));
        for st in Stage::ALL {
            let mut cmds = b.stage(st).to_vec();
            for a in cmds.iter_mut().flat_map(|c| &mut c.argv) {
                *a = a.replace(&said, &plain);
            }
            assert_eq!(text(&cmds), text(want.stage(st)), "{said}: {st:?}");
        }
        assert_eq!(b.notes, want.notes, "{said}");
        assert_eq!(b.problems, want.problems, "{said}");
    }
}

/// A snapshot that is made only because a line mounts it.
#[test]
fn quoted_and_repeated_subvol_of_a_snapshot() {
    for sv in [TIMESHIFT, SNAPPER] {
        same_as_plain("subvol", sv, "@rootfs", &|o| {
            let subs = ["@rootfs/.snapshots", sv];
            let mut v = luks_btrfs(&subs, &[("/mnt/old", sv)]);
            dm1_line(&mut v, "/mnt/old", "btrfs", &format!("ro,{o}"));
            v
        });
    }
}

#[test]
fn quoted_and_repeated_subvolid_of_a_snapshot() {
    same_as_plain("subvolid", "300", "256", &|o| {
        let mut v = luks_btrfs(&[TIMESHIFT], &[("/mnt/old", TIMESHIFT)]);
        dm1_line(&mut v, "/mnt/old", "btrfs", &format!("ro,{o}"));
        v
    });
}

/// Mounted at the dump, or for the restore only: not said to be made without its
/// files.
#[test]
fn quoted_and_repeated_subvol_of_a_plain_subvolume() {
    for at in [&[("/data", "@data")][..], &[]] {
        same_as_plain("subvol", "@data", "@rootfs", &|o| {
            let mut v = luks_btrfs(&["@data"], at);
            let opts = format!("x-systemd.automount,{o}");
            dm1_line(&mut v, "/data", "btrfs", &opts);
            v
        });
    }
}

/// Without their list, the subvolumes made are those that fstab's lines name.
#[test]
fn quoted_and_repeated_subvol_without_a_subvolume_list() {
    same_as_plain("subvol", "@data", "@old", &|o| {
        let mut v = luks_btrfs(&[], &[("/data", "@data")]);
        dm1_line(&mut v, "/data", "btrfs", o);
        without_a_list(&mut v);
        v
    });
}

/// A line of a mount that another one hid.
#[test]
fn quoted_and_repeated_subvol_of_a_hidden_mount() {
    let make = |o: &str| {
        let at = [("/var/www", "@www"), ("/var", "@var")];
        let mut v = luks_btrfs(&["@var", "@www"], &at);
        dm1_line(&mut v, "/var", "btrfs", "subvol=@var");
        dm1_line(&mut v, "/var/www", "btrfs", o);
        let by = r#"{"target": "/var", "source": "/dev/mapper/cryptroot", "fstype": "btrfs", "device": "dm-1", "root": "/@var", "subvol": "@var", "seen": null}"#;
        for m in arr(&mut v, &["storage", "mounts"]) {
            if m.get_str("target") == Some("/var/www") {
                m.put("covered_by", parse(by).unwrap());
            }
        }
        v
    };
    same_as_plain("subvol", "@www", "@var", &make);
    same_as_plain("subvolid", "301", "300", &make);
}

/// The note of `dm1_line`'s at /mnt/old whose subvolume, SUBVOL, was gone.
fn gone_note(subvol: &str) -> String {
    format!(
        "fstab's /mnt/old (dm-1) names btrfs subvolume {subvol}, which the source didn't have either when it was dumped, so it isn't mounted for the restore; the restored fstab still lists it, as the source's did"
    )
}

/// V with a line at /mnt/old, of type TY and with OPTS, that names SUBVOL,
/// which was gone: the plan is V's own, and says so.
fn skips_the_line(v: &Value, ty: &str, opts: &str, subvol: &str) {
    let want = vda_plan(v);
    let mut v = v.clone();
    dm1_line(&mut v, "/mnt/old", ty, opts);
    let mut b = vda_plan(&v);
    for st in Stage::ALL {
        let got = text(b.stage(st));
        assert_eq!(got, text(want.stage(st)), "{ty} {opts}: {st:?}");
    }
    assert_eq!(b.problems, want.problems, "{ty} {opts}");
    let note = gone_note(subvol);
    let at = b.notes.iter().position(|n| *n == note);
    let at = at.unwrap_or_else(|| panic!("{ty} {opts}: {:?}", b.notes));
    b.notes.remove(at);
    assert_eq!(b.notes, want.notes, "{ty} {opts}");
}

/// A line that names a subvolume the source didn't have either (a deleted
/// snapshot's): its mount failed after the disks were written, and nothing
/// was restored.
#[test]
fn a_line_whose_subvolume_was_gone_is_skipped() {
    let mut v = luks_btrfs(&["@data"], &[("/data", "@data")]);
    // The backup drive's btrfs is another.
    let drive = r#"{"target": "/mnt/drive", "source": "/dev/sdb1", "fstype": "btrfs", "device": null, "root": "/@backup", "options": "rw", "super_options": "rw,subvol=/@backup"}"#;
    add(&mut v, &["storage", "mounts"], drive);
    let ts = format!("nofail,subvol={TIMESHIFT}");
    for (opts, subvol) in [
        (&ts[..], TIMESHIFT),
        ("noauto,ro,subvol=/@old/", "@old"),
        ("noauto,x-systemd.automount,subvol=@old", "@old"),
        (r"nofail,subvol=@my\\040old", "@my old"),
        ("nofail,subvolid=299", "ID 299"),
        ("nofail,subvolid=299,subvol=@old", "@old with ID 299"),
        // (Made again since, by another ID: no kernel mounts that.)
        ("nofail,subvolid=299,subvol=@data", "@data with ID 299"),
        // (The last one counts, and quotes don't.)
        (r#"nofail,subvol=@data,subvol=\"@old\""#, "@old"),
        (r#"nofail,subvolid=300,subvolid=\"299\""#, "ID 299"),
    ] {
        for ty in ["btrfs", "auto"] {
            skips_the_line(&v, ty, opts, subvol);
        }
    }
}

/// Nothing goes by the mount that such a line would make: not what a
/// subvolume shows below it, nor (an older dump's) what the backup read.
#[test]
fn nothing_goes_by_a_line_whose_subvolume_was_gone() {
    let nested = "@rootfs/mnt/old/vm";
    let mut v = luks_btrfs(&[nested], &[("/mnt/vm", nested)]);
    skips_the_line(&v, "btrfs", "nofail,subvol=@old", "@old");
    let sources = v.at_mut(&["storage"]).unwrap();
    sources.put("backup_sources", Value::Null);
    skips_the_line(&v, "btrfs", "nofail,subvol=@old", "@old");
}

/// But its compress option counts for the btrfs as any line's does: nothing is
/// forced on /.
#[test]
fn compress_on_a_line_whose_subvolume_was_gone() {
    let mut v = luks_btrfs(&["@data"], &[("/data", "@data")]);
    compressed(&mut v);
    let forced = |v: &Value| {
        let ms = mounts(&vda_plan(v));
        ms.iter().any(|m| m.contains("compress-force=zstd"))
    };
    assert!(forced(&v));
    let opts = "noauto,compress=zstd,subvol=@old";
    dm1_line(&mut v, "/mnt/old", "btrfs", opts);
    assert!(!forced(&v));
}

/// A line that names the second device of a btrfs, whose mounts name the first:
/// only one whose subvolume isn't listed is taken for gone.  (Mounted at the
/// first access, so that `line_unmounted` leaves both alone.)
#[test]
fn a_line_of_a_second_device_whose_subvolume_was_gone() {
    let mut v = luks_btrfs(&["@data"], &[("/data", "@data")]);
    let c = v.at(&["storage", "dm_devices", "0", "content"]);
    let c = c.unwrap().clone();
    arr(&mut v, &["storage", "disks", "0", "partitions"])[1].put("content", c);
    arr(&mut v, &["storage", "fstab"]).retain(|l| l.get_str("type") != Some("swap"));
    arr(&mut v, &["storage", "btrfs", "0", "devices"]).push("vda2".into());
    for (subvol, gone) in [("@old", true), ("@data", false)] {
        let opts = &format!("nofail,x-systemd.automount,subvol={subvol}");
        let mut v = v.clone();
        dm1_line(&mut v, "/mnt/old", "btrfs", opts);
        let l = arr(&mut v, &["storage", "fstab"]).last_mut().unwrap();
        l.put("spec", "/dev/vda2");
        l.put("resolves_to", "vda2");
        let b = vda_plan(&v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let ms = mounts(&b);
        let is_its = |m: &String| m.ends_with(" /mnt/bko-target/mnt/old");
        assert_eq!(ms.iter().any(is_its), !gone, "{opts}: {ms:?}");
        let said = b.notes.contains(&gone_note("@old").replace("dm-1", "vda2"));
        assert_eq!(said, gone, "{opts}: {:?}", b.notes);
    }
}

/// `luks_btrfs` with an ext4 on vda2, no swap.
fn with_an_ext4() -> Value {
    let mut v = luks_btrfs(&[], &[]);
    let parts = arr(&mut v, &["storage", "disks", "0", "partitions"]);
    let mut c = parts[0].get("content").unwrap().clone();
    c.put("uuid", "e4e4e4e4-0000-4000-8000-000000000005");
    parts[1].put("content", c);
    arr(&mut v, &["storage", "fstab"]).retain(|l| l.get_str("type") != Some("swap"));
    v
}

/// Another filesystem was mounted by hand where such a line is: it is mounted
/// there, as where fstab has no line.
#[test]
fn a_mount_by_hand_where_a_subvolume_was_gone() {
    let mut v = with_an_ext4();
    mounted(&mut v, "/mnt/old", "vda2", "ext4", "/", "rw");
    skips_the_line(&v, "btrfs", "nofail,subvol=@old", "@old");
    dm1_line(&mut v, "/mnt/old", "btrfs", "nofail,subvol=@old");
    let ms = mounts(&vda_plan(&v));
    let by_hand = "mount -t ext4 -o defaults /dev/vdb2 /mnt/bko-target/mnt/old";
    assert!(ms.contains(&by_hand.to_string()), "{ms:?}");
}

/// Only a directory of it was: that isn't mounted, as where fstab has no line,
/// and is said once.
#[test]
fn a_directory_by_hand_where_a_subvolume_was_gone() {
    let mut v = with_an_ext4();
    mounted(&mut v, "/mnt/old", "vda2", "ext4", "/sub", "rw");
    skips_the_line(&v, "btrfs", "nofail,subvol=@old", "@old");
}

/// What fstab mounts below such a line's place is mounted there, in the
/// filesystem below.
#[test]
fn a_mount_below_where_a_subvolume_was_gone() {
    let mut v = luks_btrfs(&["@data"], &[("/mnt/old/data", "@data")]);
    dm1_line(&mut v, "/mnt/old/data", "btrfs", "subvol=@data");
    skips_the_line(&v, "btrfs", "nofail,subvol=@old", "@old");
    dm1_line(&mut v, "/mnt/old", "btrfs", "nofail,subvol=@old");
    let b = vda_plan(&v);
    let m = text(b.stage(Stage::Mount));
    assert!(m.contains("mkdir -p /mnt/bko-target/mnt/old/data\n"), "{m}");
    assert!(m.contains(" /mnt/bko-target/mnt/old/data\n"), "{m}");
}

/// A line isn't taken for one of a subvolume that was gone where that is there,
/// or where the dump doesn't show that it was gone: mounted at the first access
/// (so nothing was, when the source was dumped), it is mounted as ever; else
/// `line_unmounted` says of it, if nothing was mounted there, why it isn't.
#[test]
fn a_line_whose_subvolume_may_be_there_isnt_taken_for_gone() {
    let old = [("/mnt/old", "@new")];
    let list = luks_btrfs(&["@data", TIMESHIFT, "@my data", "@a,b"], &[]);
    let mut none = list.clone();
    without_a_list(&mut none);
    // The list lacks one that was mounted.
    let part = luks_btrfs(&[], &[("/data", "@data")]);
    let mut no_mounts = list.clone();
    let storage = no_mounts.at_mut(&["storage"]).unwrap();
    storage.put("mounts", Value::Arr(vec![]));
    // Of another name by now, but mounted there.
    let renamed = luks_btrfs(&["@new"], &old);
    let is_old = |x: &Value, k: &str| x.get_str(k) == Some("/mnt/old");
    let mut by_mount = renamed.clone();
    arr(&mut by_mount, &["storage", "backup_sources"]).retain(|b| !is_old(b, "path"));
    // (An ostree system's /home, mounted at /var/home.)
    let mut by_source = renamed.clone();
    let mut entries = arr(&mut by_source, &["storage", "mounts"]).iter_mut();
    let m = entries.find(|m| is_old(m, "target")).unwrap();
    m.put("target", "/var/mnt/old");
    let mut sources = arr(&mut by_source, &["storage", "backup_sources"]).iter_mut();
    let b = sources.find(|b| is_old(b, "path")).unwrap();
    b.put("from", "/var/mnt/old");
    // It was mounted there, but hidden by the top level at /mnt, and is restored
    // where it was read (load/elsewhere.rs): what the backup has at /mnt/old is
    // the top level's, so the line isn't mounted over that.
    let at = [old[0], ("/mnt", ""), ("/srv/new", "@new")];
    let hidden = luks_btrfs(&["@new"], &at);
    let ts = format!("nofail,subvol={TIMESHIFT}");
    for (what, v, opts) in [
        ("listed", &list, "nofail,subvol=@data"),
        ("listed", &list, "nofail,subvol=/@data/"),
        ("listed", &list, "nofail,subvolid=300"),
        ("listed", &list, "nofail,subvolid=300,subvol=/@data"),
        // (The list has one space of any number.)
        ("listed", &list, r"nofail,subvol=@my\\040\\040data"),
        ("listed", &list, r#"nofail,subvol=\"@data\""#),
        ("listed", &list, r#"nofail,subvol=\"@a,b\""#),
        ("listed", &list, r#"nofail,subvolid=\"300\""#),
        ("listed", &list, "nofail,subvol=@old,subvol=@data"),
        ("listed", &list, "nofail,subvolid=299,subvolid=300"),
        ("a snapshot not in the backup", &list, &ts),
        ("the top level", &list, "nofail,subvol=/"),
        ("the top level", &list, "nofail,subvolid=5"),
        ("the top level", &list, "nofail,subvolid=0"),
        ("the default", &list, "nofail"),
        ("no list", &none, "nofail,subvol=@old"),
        ("part of the list", &part, "nofail,subvol=@old"),
        ("no mounts", &no_mounts, "nofail,subvol=@old"),
        ("renamed", &renamed, "nofail,subvol=@old"),
        ("renamed, a mount", &by_mount, "nofail,subvol=@old"),
        ("renamed, a source", &by_source, "nofail,subvol=@old"),
        ("renamed, hidden", &hidden, "nofail,subvol=@old"),
    ] {
        let auto = format!("x-systemd.automount,{opts}");
        let was_seen = matches!(what, "renamed" | "renamed, a mount" | "renamed, a source");
        for (opts, is_mounted) in [(&auto[..], true), (opts, was_seen)] {
            for ty in ["btrfs", "auto"] {
                let mut v = v.clone();
                dm1_line(&mut v, "/mnt/old", ty, opts);
                let b = vda_plan(&v);
                let ms = mounts(&b);
                let is_its = |m: &String| {
                    m.starts_with(&format!("mount -t {ty} "))
                        && m.ends_with(" /mnt/bko-target/mnt/old")
                };
                let is = ms.iter().any(is_its);
                assert_eq!(is, is_mounted, "{what}, {ty} {opts}: {ms:?}");
                let says = |s: &str| b.notes.iter().any(|n| n.contains(s));
                assert!(!says("didn't have either"), "{what}, {opts}: {:?}", b.notes);
                let unmounted = says("fstab's /mnt/old (dm-1") && says("wasn't mounted, as fstab");
                assert_eq!(unmounted, !is_mounted, "{what}, {opts}: {:?}", b.notes);
            }
        }
    }
}

/// Never /: that is said by the mount that fails.
#[test]
fn the_roots_line_is_never_skipped() {
    let mut v = luks_btrfs(&["@data"], &[("/data", "@data")]);
    let is_root = |e: &Value, k: &str| e.get_str(k) == Some("/");
    arr(&mut v, &["storage", "mounts"]).retain(|m| !is_root(m, "target"));
    arr(&mut v, &["storage", "backup_sources"]).retain(|b| !is_root(b, "path"));
    for l in arr(&mut v, &["storage", "fstab"]) {
        if is_root(l, "file") {
            l.put("options", "subvol=@old");
        }
    }
    let b = vda_plan(&v);
    let ms = mounts(&b);
    let is_its = |m: &String| m.contains("subvol=@old") && m.ends_with(" /mnt/bko-target");
    assert!(ms.iter().any(is_its), "{ms:?}");
}

/// A line whose subvolume was gone isn't mounted, but what refuses one that the
/// dump misread refuses this one too, as it does any that isn't mounted.
#[test]
fn a_misread_line_whose_subvolume_was_gone_is_refused() {
    let v = luks_btrfs(&["@data"], &[("/data", "@data")]);
    for (opts, refused) in [
        ("nofail,X-mount.subdir=x,subvol=@old", true),
        (
            "noauto,x-systemd.automount,X-mount.subdir=x,subvol=@old",
            true,
        ),
        ("noauto,X-mount.subdir=x,subvol=@old", false),
    ] {
        let mut v = v.clone();
        dm1_line(&mut v, "/mnt/old", "btrfs", opts);
        let b = vda_plan(&v);
        assert!(
            b.notes.contains(&gone_note("@old")),
            "{opts}: {:?}",
            b.notes
        );
        let is = |p: &str| p.contains("fstab's /mnt/old mounts with X-mount.subdir");
        let is = b.problems.iter().any(|p| is(p));
        assert_eq!(is, refused, "{opts}: {:?}", b.problems);
    }
}
