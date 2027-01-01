// ---- audit 20261214 round 2, "r2stacks": unusual stack combinations ----

//! One test a finding (find-r2stacks.md): the real dump of a fake system
//! tree, then the real plan of it.  Each tree is `base` and the disks that
//! hold the stack in question.

use super::{MIB, put, run, s, uefi_shim};
use crate::json::Value;
use crate::load::commands::{self, Built, Cmd};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{Parsed, Stage};
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, lvm, md, misc};
use crate::sys::FakeRunner;
use crate::testutil::{TempDir, Tree};

/// The layout V planned onto other disks, PAIRS (source, target).
fn plan(v: &Value, pairs: &[(&str, &str)]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            ..Mapping::default()
        },
    )
}

/// STAGE's commands that run PROG.
fn cmds<'a>(b: &'a Built, stage: Stage, prog: &'a str) -> impl Iterator<Item = &'a Cmd> {
    b.stage(stage)
        .iter()
        .filter(move |c| c.argv.first().is_some_and(|p| p == prog))
}

/// Everything a restore of V says: the dump's warnings, the plan's
/// problems and notes.
fn said(v: &Value, b: &Built) -> Vec<String> {
    v.at(&["warnings"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .chain(b.problems.iter().cloned())
        .chain(b.notes.iter().cloned())
        .collect()
}

/// `uefi_shim` with initramfs-tools installed, so that the plan of it has no
/// problem of its own.
fn base() -> Tree {
    let t = uefi_shim();
    let status: String = [
        ("grub-efi-amd64-signed", "amd64", "1+2.12+9+deb13u2"),
        ("shim-signed", "amd64", "1.47+15.8-1"),
        ("initramfs-tools", "all", "0.148.3"),
    ]
    .iter()
    .map(|(n, a, v)| {
        format!("Package: {n}\nStatus: install ok installed\nArchitecture: {a}\nVersion: {v}\n\n")
    })
    .collect();
    t.file("/var/lib/dpkg/status", status);
    t
}

/// The dump's content type of partition NAME.
fn content_type<'a>(v: &'a Value, name: &str) -> &'a str {
    v.at(&["storage", "disks"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|d| d.get("partitions").and_then(Value::as_array))
        .flatten()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
        .map_or_else(
            || panic!("no partition {name}"),
            |p| s(p, &["content", "type"]),
        )
}

const PART_TYPE_DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
/// Each added disk's one partition: sectors 2048 to 32734.
const PART_START: u64 = 2048;
const PART_SECTORS: u64 = 30687;

/// A 16 MiB GPT disk NAME (sdb, sdc) added to T, its one partition (NAME1)
/// of type TYPE holding CONTENT from its start.
fn add_disk(t: &Tree, name: &str, minor: u32, type_guid: &str, content: &[u8]) {
    let mut img = vec![0u8; 16 * MIB];
    let disk_guid = format!("6f1c2c3d-0000-4000-8000-0000000000{minor:02}");
    let part_guid = format!("bbbbbbbb-0000-4000-8000-0000000000{minor:02}");
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: &disk_guid,
            parts: vec![(
                type_guid,
                &part_guid,
                PART_START,
                PART_START + PART_SECTORS - 1,
                0,
                "",
            )],
        },
    );
    put(&mut img, 2048, content);
    let part = format!("{name}1");
    t.disk(name, &format!("8:{minor}"), &img, 512).partition(
        name,
        &part,
        &format!("8:{}", minor + 1),
        1,
        PART_START,
        PART_SECTORS,
        &img,
    );
}

/// An ext4 of 4 MiB whose UUID is not the root's.
const DATA_UUID: &str = "d0111213-1415-1617-1819-1a1b1c1d1e1f";
fn data_ext4() -> Vec<u8> {
    let mut e = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "data");
    e[1024 + 4..1024 + 8].copy_from_slice(&1024u32.to_le_bytes());
    e[1024 + 104] = 0xd0;
    e
}

/// `uefi_shim`'s mountinfo and fstab with a line more in each (either may be
/// empty).
fn also(t: &Tree, mount: &str, fstab: &str) {
    t.file(
        "/proc/self/mountinfo",
        format!("26 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme1n1p2 rw,errors=remount-ro\n27 26 259:1 / /boot/efi rw,relatime shared:2 - vfat /dev/nvme1n1p1 rw,fmask=0077\n{mount}"),
    )
    .file(
        "/etc/fstab",
        format!("UUID=10111213-1415-1617-1819-1a1b1c1d1e1f / ext4 errors=remount-ro 0 1\nPARTUUID=0b5f04ed-e731-4ac6-933e-83ff25657722 /boot/efi vfat umask=0077 0 1\n{fstab}"),
    );
}

/// The member DEV of a RAID1 of RAID_DISKS, metadata META, on a partition of
/// `PART_SECTORS`: the array's DATA at the data offset (1 MiB with 1.2, the
/// member's start with 1.0 and 0.90, whose superblocks are at its end).
fn member(meta: &str, dev: u16, raid_disks: u32, data: &[u8]) -> Vec<u8> {
    let sectors = PART_SECTORS as usize;
    let size = sectors * 512;
    let (mut m, data_at) = match meta {
        "1.2" => {
            let mut m = md::sample::v1(size, 4096, "src:0", 1, u32::from(dev), dev);
            m[4096 + 92..4096 + 96].copy_from_slice(&raid_disks.to_le_bytes());
            (m, 2048)
        }
        "1.0" => {
            let at = ((sectors - 16) & !7) * 512;
            let mut m = md::sample::v1(size, at, "src:0", 1, u32::from(dev), dev);
            m[at + 92..at + 96].copy_from_slice(&raid_disks.to_le_bytes());
            m[at + 128..at + 136].fill(0); // data_offset
            (m, 0)
        }
        "0.90" => {
            let at = ((sectors & !127) - 128) * 512;
            let mut m = vec![0u8; size];
            // magic, 0.90.0, set_uuid0, ctime, level, size (KiB), raid_disks,
            // md_minor, set_uuid1..3: the UUID that 1.x's sample has.
            for (word, v) in [
                (0, 0xa92b_4efc_u32),
                (2, 90),
                (5, 0x3031_3233),
                (6, 1_762_300_000),
                (7, 1),
                (8, 15168),
                (10, raid_disks),
                (13, 0x3435_3637),
                (14, 0x3839_3a3b),
                (15, 0x3c3d_3e3f),
            ] {
                m[at + 4 * word..at + 4 * word + 4].copy_from_slice(&v.to_le_bytes());
            }
            (m, 0)
        }
        other => panic!("metadata {other}"),
    };
    put(&mut m, data_at, data);
    m
}

/// md0, a RAID1 with metadata META and a member on each of DISKS (sdb, sdc),
/// its content DATA.
fn add_md0(t: &Tree, meta: &str, disks: &[&str], data: &[u8]) {
    let n = u32::try_from(disks.len()).unwrap();
    for (i, (name, minor)) in disks.iter().zip([16u32, 32]).enumerate() {
        let dev = u16::try_from(i).unwrap();
        add_disk(t, name, minor, super::RAID, &member(meta, dev, n, data));
        t.file(&format!("/sys/block/{name}/{name}1/holders/md0"), "");
    }
    t.disk("md0", "9:0", data, 512)
        .file("/sys/block/md0/md/level", "raid1\n")
        .file("/sys/block/md0/md/raid_disks", format!("{n}\n"))
        .file("/sys/block/md0/md/metadata_version", format!("{meta}\n"))
        .file("/sys/block/md0/md/array_state", "clean\n")
        .file("/sys/block/md0/md/degraded", "0\n")
        .file(
            "/run/udev/data/b9:0",
            "S:md/0\nE:MD_UUID=30313233:34353637:38393a3b:3c3d3e3f\nE:MD_DEVNAME=0\n",
        )
        .file(
            "/etc/mdadm/mdadm.conf",
            format!("HOMEHOST <system>\nARRAY /dev/md/0 metadata={meta} UUID=30313233:34353637:38393a3b:3c3d3e3f\n"),
        );
    for (i, name) in disks.iter().enumerate() {
        t.file(&format!("/sys/block/md0/slaves/{name}1"), "")
            .file(
                &format!("/sys/block/md0/md/dev-{name}1/slot"),
                format!("{i}\n"),
            )
            .file(&format!("/sys/block/md0/md/dev-{name}1/state"), "in_sync\n");
    }
}

/// The plan's `mdadm --create`.
fn md_create(b: &Built) -> &Cmd {
    cmds(b, Stage::Assemble, "mdadm")
        .find(|c| c.argv.iter().any(|a| a == "--create"))
        .unwrap_or_else(|| panic!("no mdadm --create: {:?}", b.problems))
}

// r2stacks-1

/// A PV on an md RAID1: with metadata 1.0 and 0.90 the data starts at the
/// members' start, so each member shows the PV label too.  The PV is the
/// array all the same: pvcreate on a member of the array the plan has just
/// created fails (the array holds it), after the disks are repartitioned.
/// Metadata 1.2 is the control.
#[test]
fn r2stacks_1_pv_on_md_1_0_or_0_90_is_the_array() {
    let mut wrong = Vec::new();
    for meta in ["1.2", "1.0", "0.90"] {
        let v = pv_on_md0(meta);
        // The members really do show what they're meant to.
        for part in ["sdb1", "sdc1"] {
            assert_eq!(content_type(&v, part), "linux_raid_member", "{meta}");
        }
        let recorded = s(&v, PV_DEVICE);
        if let Some(w) = pvcreate_wrong(&v) {
            wrong.push(format!(
                "metadata {meta}: the dump's PV is on {recorded}; {w}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Where the dump records the first PV's device.
const PV_DEVICE: &[&str] = &[
    "storage",
    "lvm",
    "volume_groups",
    "0",
    "physical_volumes",
    "0",
    "device",
];

/// The dump of `base` with VG vg0 (/srv and swap) on md0, a RAID1 of
/// metadata META over sdb1 and sdc1.
fn pv_on_md0(meta: &str) -> Value {
    let pv = lvm::sample::pv(512, 1 << 20);
    let t = base();
    add_md0(&t, meta, &["sdb", "sdc"], &pv);
    t.disk("dm-0", "253:0", &data_ext4(), 512)
        .file("/sys/block/dm-0/dm/name", "vg0-root\n")
        .file(
            "/sys/block/dm-0/dm/uuid",
            "LVM-Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUvr00t00aaaabbbbccccddddeeeeffffff\n",
        )
        .file("/sys/block/dm-0/slaves/md0", "")
        .file("/sys/block/md0/holders/dm-0", "")
        .symlink("/dev/mapper/vg0-root", "../dm-0")
        .disk("dm-1", "253:1", &misc::sample::swap(1024, ""), 512)
        .file("/sys/block/dm-1/dm/name", "vg0-swap_1\n")
        .file(
            "/sys/block/dm-1/dm/uuid",
            "LVM-Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUvsw4p00aaaabbbbccccddddeeeeffffff\n",
        )
        .file("/sys/block/dm-1/slaves/md0", "")
        .file("/sys/block/md0/holders/dm-1", "")
        .symlink("/dev/mapper/vg0-swap_1", "../dm-1");
    also(
        &t,
        "28 26 253:0 / /srv rw,relatime shared:3 - ext4 /dev/mapper/vg0-root rw\n",
        "/dev/mapper/vg0-root /srv ext4 defaults 0 2\n/dev/mapper/vg0-swap_1 none swap sw 0 0\n",
    );
    run(&t, true, FakeRunner::default())
}

/// What is wrong with the plan of V's pvcreate: None when it runs on the
/// array mdadm creates, and on nothing else.
fn pvcreate_wrong(v: &Value) -> Option<String> {
    let b = plan(v, &[("nvme1n1", "nvme9n1"), ("sdb", "sdx"), ("sdc", "sdy")]);
    let array = md_create(&b).argv[2].clone();
    let pvcreate: Vec<&str> = cmds(&b, Stage::Assemble, "pvcreate")
        .filter_map(|c| c.argv.last().map(String::as_str))
        .collect();
    (pvcreate != [array.as_str()]).then(|| {
        format!(
            "mdadm creates {array}, then pvcreate runs on {pvcreate:?} (problems {:?})",
            b.problems
        )
    })
}

/// A dump made before the fix gives the PV as a member of the array (the
/// last one the scan saw): load takes the array for it, so that dump can
/// be restored as it is.
#[test]
fn r2stacks_1_a_dump_naming_a_member_as_the_pv_is_restored_onto_the_array() {
    for member in ["sdb1", "sdc1"] {
        let mut v = pv_on_md0("1.0");
        assert_eq!(s(&v, PV_DEVICE), "md0");
        *v.at_mut(PV_DEVICE).unwrap() = Value::from(member);
        assert_eq!(pvcreate_wrong(&v), None, "{member}");
        let l = Layout::from_json(v).unwrap();
        assert_eq!(l.str_at(PV_DEVICE), Some("md0"));
    }
}

// audit 20261221, untrusted-parsers-1: names that read as numbers

/// The dump of `base` with a VG on sdb1 whose one mounted LV (/srv) is its
/// `root`, METADATA the VG's text, and the LV's dm name DM.
fn vg_on_sdb1(metadata: &str, dm: &str) -> Value {
    let t = base();
    add_disk(
        &t,
        "sdb",
        16,
        super::LINUX,
        &lvm::sample::pv_with(512, 1 << 20, metadata),
    );
    t.disk("dm-0", "253:0", &data_ext4(), 512)
        .file("/sys/block/dm-0/dm/name", format!("{dm}\n"))
        .file(
            "/sys/block/dm-0/dm/uuid",
            "LVM-Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUvr00t00aaaabbbbccccddddeeeeffffff\n",
        )
        .file("/sys/block/dm-0/slaves/sdb1", "")
        .file("/sys/block/sdb/sdb1/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{dm}"), "../dm-0");
    also(
        &t,
        &format!("28 26 253:0 / /srv rw,relatime shared:3 - ext4 /dev/mapper/{dm} rw\n"),
        &format!("/dev/mapper/{dm} /srv ext4 defaults 0 2\n"),
    );
    run(&t, true, FakeRunner::default())
}

const VG_PAIRS: [(&str, &str); 2] = [("nvme1n1", "nvme9n1"), ("sdb", "sdx")];

/// VG 2024 with LV 100 is in the dump, with no warning, and load makes it.
#[test]
fn a_vg_and_lv_named_as_numbers_are_dumped_and_made() {
    let mut text = lvm::sample::METADATA
        .replacen("vg0 {", "2024 {", 1)
        .replace("\nroot {", "\n100 {");
    // Its one LV: swap_1 isn't active here.
    let (from, to) = (
        text.find("\nswap_1 {").unwrap(),
        text.find("\n}\n\n}\n# Generated").unwrap(),
    );
    text.replace_range(from..to, "");
    let text = lvm::sample::fitted(&text, 30687);
    let v = vg_on_sdb1(&text, "2024-100");
    let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    assert_eq!(s(vg, &["name"]), "2024");
    assert_eq!(s(vg, &["logical_volumes", "0", "name"]), "100");
    assert_eq!(s(vg, &["logical_volumes", "0", "active_device"]), "dm-0");
    assert_eq!(s(vg, &["physical_volumes", "0", "device"]), "sdb1");
    assert_eq!(unread_warnings(&v), Vec::<String>::new());
    let b = plan(&v, &VG_PAIRS);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(cmds(&b, Stage::Assemble, "pvcreate").count(), 1);
    assert!(
        cmds(&b, Stage::Format, "mke2fs")
            .chain(cmds(&b, Stage::Format, "mkfs.ext4"))
            .any(|c| c.argv.iter().any(|a| a.contains("2024"))),
        "{:?}",
        b.stage(Stage::Format)
    );
}

/// The dump's warnings of LVM metadata that can't be read.
fn unread_warnings(v: &Value) -> Vec<String> {
    let mut w = warnings(v);
    w.retain(|w| w.contains("LVM metadata"));
    w
}

/// METADATA with a syntax error.
fn bad_metadata() -> String {
    lvm::sample::METADATA.replacen("seqno = 4", "seqno 4", 1)
}

/// A PV whose metadata can't be read: the dump warns, and load's refusal
/// names the cause, once.  So does its refusal of a dump made before number
/// names were read, whose `metadata_error` is the only trace of the group.
#[test]
fn a_vg_whose_metadata_cant_be_read_is_warned_of_and_named_at_load() {
    let v = vg_on_sdb1(&bad_metadata(), "vg0-root");
    let w = unread_warnings(&v);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].starts_with(
            "sdb1: its LVM metadata can't be read (expected '=' or '{' after seqno), so the volume group on it isn't in the dump"
        ) && w[0].contains("backed up as usual"),
        "{w:?}"
    );
    let old = crate::json::parse(&v.compact().replace(
        "expected '=' or '{' after seqno",
        "expected a name, found Num(UInt(100))",
    ))
    .unwrap();
    for (v, why) in [
        (&v, "expected '=' or '{' after seqno"),
        (&old, "expected a name, found Num(UInt(100))"),
    ] {
        let b = plan(v, &VG_PAIRS);
        assert!(
            b.problems
                .contains(&"dm-0 holds ext4, but nothing in this layout makes dm-0".to_string()),
            "{:?}",
            b.problems
        );
        let named: Vec<&String> = b
            .problems
            .iter()
            .filter(|p| p.contains("the dump couldn't read the LVM metadata"))
            .collect();
        assert_eq!(named.len(), 1, "{:?}", b.problems);
        assert!(
            named[0].starts_with(&format!(
                "volume group vg0 isn't in this layout: the dump couldn't read the LVM metadata on sdb1 ({why});"
            )) && named[0].contains("/etc/lvm/backup"),
            "{named:?}"
        );
    }
}

/// The same PV with no LV of it active: the dump says that nothing on it is
/// backed up, and load refuses no more than it did.
#[test]
fn an_unread_pv_that_nothing_uses_is_no_refusal() {
    let t = base();
    let pv = lvm::sample::pv_with(512, 1 << 20, &bad_metadata());
    add_disk(&t, "sdb", 16, super::LINUX, &pv);
    let v = run(&t, true, FakeRunner::default());
    let w = unread_warnings(&v);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].starts_with("sdb1: ")
            && w[0].contains("nothing on it is backed up")
            && !w[0].contains("as usual"),
        "{w:?}"
    );
    let b = plan(&v, &VG_PAIRS);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// Another PV of the group, on sdc1, gives it: no warning.
#[test]
fn a_vg_that_another_pv_gives_is_not_warned_of() {
    let good = lvm::sample::METADATA.replacen(
        "physical_volumes {\n",
        "physical_volumes {\n\npv1 {\nid = \"Zz7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\npe_start = 2048\npe_count = 1\n}\n",
        1,
    );
    let t = base();
    let bad = lvm::sample::pv_with(512, 1 << 20, &bad_metadata());
    add_disk(&t, "sdb", 16, super::LINUX, &bad);
    let mut pv1 = lvm::sample::pv_with(512, 1 << 20, &good);
    pv1[512 + 32..512 + 64].copy_from_slice(b"Zz7n2maaaabbbbccccddddeeeeffffff");
    add_disk(&t, "sdc", 32, super::LINUX, &pv1);
    let v = run(&t, true, FakeRunner::default());
    let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    assert_eq!(
        ["0", "1"].map(|i| s(vg, &["physical_volumes", i, "device"])),
        ["sdc1", "sdb1"]
    );
    assert_eq!(unread_warnings(&v), Vec::<String>::new());
}

/// A PV of SECTORS with the group TEXT, both with other UUIDs than METADATA's.
fn another_pv(text: &str) -> Vec<u8> {
    let text = text
        .replacen("Yb3kFa-", "Zb3kFa-", 1)
        .replacen("Hc7n2m-", "Zz7n2m-", 1);
    let mut pv = lvm::sample::pv_with(512, 1 << 20, &text);
    pv[512 + 32..512 + 64].copy_from_slice(b"Zz7n2maaaabbbbccccddddeeeeffffff");
    pv
}

/// Each kind of group that LVM won't make or activate is warned of by the dump
/// and refused by load, once by each; a healthy one by neither.  None has a
/// volume active here.  The dump doesn't say of such a group that
/// --accept-empty is an answer: load takes none.
#[test]
fn a_group_that_load_refuses_is_warned_of_at_the_dump() {
    let fits = lvm::sample::fitted(lvm::sample::METADATA, PART_SECTORS);
    let status = r#"status = ["RESIZEABLE", "#;
    let exported = fits.replacen(status, r#"status = ["EXPORTED", "RESIZEABLE", "#, 1);
    assert_ne!(exported, fits);
    for (sdb, sdc, says) in [
        (&fits[..], None, None),
        (
            &exported[..],
            None,
            Some("volume group vg0 was exported (vgexport) "),
        ),
        (
            &fits[..],
            Some(&fits[..]),
            Some("the source has 2 volume groups named vg0 ("),
        ),
        (
            lvm::sample::METADATA,
            None,
            Some("volume group vg0: its physical volume on sdb1 takes 15 GiB (16103 MiB"),
        ),
    ] {
        let t = base();
        let pv = lvm::sample::pv_with(512, 1 << 20, sdb);
        add_disk(&t, "sdb", 16, super::LINUX, &pv);
        if let Some(text) = sdc {
            add_disk(&t, "sdc", 32, super::LINUX, &another_pv(text));
        }
        let v = run(&t, true, FakeRunner::default());
        let marks = v.arr_at(&["restore_refused"]);
        let is_it = |text: &str| says.is_some_and(|s| text.starts_with(&s[..30]));
        let of: Vec<&Value> = marks
            .iter()
            .filter(|m| m.get_str("text").is_some_and(is_it))
            .collect();
        assert_eq!(of.len(), usize::from(says.is_some()), "{marks:#?}");
        let b = plan(
            &v,
            &[("nvme1n1", "nvme9n1"), ("sdb", "sdx"), ("sdc", "sdy")],
        );
        let refused = b.problems.iter().filter(|p| is_it(p)).count();
        assert_eq!(refused, of.len(), "{:#?}", b.problems);

        let w = warnings(&v);
        let inactive: Vec<&String> = w
            .iter()
            .filter(|w| w.starts_with("LVM: not active"))
            .collect();
        let [inactive] = inactive.as_slice() else {
            panic!("{w:#?}");
        };
        let marked = marks.iter().find(|m| m.get_str("text") == Some(inactive));
        if let [mark] = of.as_slice() {
            let text = mark.get_str("text").unwrap();
            assert!(w.iter().any(|w| w == text), "{w:#?}");
            assert_eq!(mark.get_str("accept"), Some("--leave-out-vg"));
            assert!(text.contains("give load --leave-out-vg "), "{text}");
            assert!(marked.is_none(), "{inactive}");
            assert!(
                inactive.contains("bko-holt load refuses this layout for volume group vg0 itself, whatever --accept-empty gives: another warning says why, and what to do"),
                "{inactive}"
            );
        } else {
            assert_eq!(
                marked.and_then(|m| m.get_str("accept")),
                Some("--accept-empty"),
                "{inactive}"
            );
        }
    }
}

/// A mirror of sdb1 and sdc1, and sdd1, which was one of it and was removed
/// (`mdadm --fail`, `--remove`), its superblock still there: the kernel lists
/// it as no member.
#[test]
fn a_member_removed_from_a_running_array_is_left_blank() {
    let t = base();
    add_md0(&t, "1.2", &["sdb", "sdc"], &data_ext4());
    let old = member("1.2", 1, 2, &data_ext4());
    add_disk(&t, "sdd", 48, super::RAID, &old);
    also(
        &t,
        "28 26 9:0 / /srv rw,relatime shared:3 - ext4 /dev/md0 rw\n",
        "/dev/md0 /srv ext4 defaults 0 2\n",
    );
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(content_type(&v, "sdd1"), "linux_raid_member");
    let pairs = [
        ("nvme1n1", "nvme9n1"),
        ("sdb", "sdx"),
        ("sdc", "sdy"),
        ("sdd", "sdz"),
    ];
    let b = plan(&v, &pairs);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let create = &md_create(&b).argv;
    assert!(!create.iter().any(|a| a.contains("sdz")), "{create:?}");
    let blank = ("sdd1".to_string(), "linux_raid_member".to_string());
    assert_eq!(b.left_blank, [blank]);
    let notes: Vec<&String> = b.notes.iter().filter(|n| n.starts_with("sdd1: ")).collect();
    assert_eq!(
        notes,
        [
            "sdd1: it holds an old member of the md array md0 (UUID 30313233:34353637:38393a3b:3c3d3e3f), or a copy of one: the array ran without it when the dump was made, so load makes sdd1 with nothing on it, and not a part of the array; to have it in the array, add it on the restored system (mdadm --add)"
        ]
    );
}

/// A LUKS container on an LV of the missing group: assemble's refusal says
/// the cause too.
#[test]
fn a_container_on_a_vg_that_cant_be_read_names_it_at_load() {
    const LUKS_UUID: &str = "a3a3a3a3-0000-4000-8000-000000000003";
    let v = vg_on_sdb1(&bad_metadata(), "vg0-root");
    let t = v.compact().replacen(
        r#""dm_devices":["#,
        &format!(
            r#""dm_devices":[{{"name":"dm-1","slaves":["dm-0"],"dm":{{"dm_name":"c","target":"crypt","crypt_type":"LUKS2","luks_uuid":"{LUKS_UUID}"}},"content":null}},"#
        ),
        1,
    );
    let mut v = crate::json::parse(&t).unwrap();
    let dm0 = v
        .at_mut(&["storage", "dm_devices", "1", "content"])
        .unwrap();
    *dm0 = crate::json::parse(&format!(
        r#"{{"type":"crypto_LUKS","usage":"crypto","version":"2","uuid":"{LUKS_UUID}"}}"#
    ))
    .unwrap();
    let b = plan(&v, &VG_PAIRS);
    for want in [
        " sits on dm-0, which nothing in this layout makes",
        "volume group vg0 isn't in this layout: the dump couldn't read the LVM metadata on sdb1",
    ] {
        assert_eq!(
            b.problems.iter().filter(|p| p.contains(want)).count(),
            1,
            "{want}: {:?}",
            b.problems
        );
    }
}

// r2stacks-2

/// An NTFS or exFAT boot sector: as much of a volume as the probe reads.
fn windows_volume(ty: &str) -> Vec<u8> {
    let mut b = vec![0u8; 65536];
    if ty == "exfat" {
        b[3..11].copy_from_slice(b"EXFAT   ");
        b[72..80].copy_from_slice(&PART_SECTORS.to_le_bytes());
        b[100..104].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        b[105] = 1;
        b[108] = 9;
        b[109] = 3;
    } else {
        b[3..11].copy_from_slice(b"NTFS    ");
        b[11..13].copy_from_slice(&512u16.to_le_bytes());
        b[13] = 8;
        b[0x28..0x30].copy_from_slice(&(PART_SECTORS - 1).to_le_bytes());
        b[0x48..0x50].copy_from_slice(&0x0123_4567_89ab_cdefu64.to_le_bytes());
    }
    b[510..512].copy_from_slice(&[0x55, 0xaa]);
    b
}

/// Linux beside Windows, the Windows partition in fstab: BackOtter makes no
/// NTFS or exFAT, so the new partition is blank and can't be mounted.  A
/// mount of it fails after the disks are wiped, before anything is restored
/// (`nofail` is stripped).
#[test]
fn r2stacks_2_fstab_ntfs_or_exfat_partition_left_blank_is_not_mounted() {
    let mut wrong = Vec::new();
    for (volume, fstype, uuid) in [
        ("ntfs", "ntfs3", "0123456789ABCDEF"),
        ("ntfs", "ntfs-3g", "0123456789ABCDEF"),
        ("exfat", "exfat", "1234-5678"),
    ] {
        let t = base();
        add_disk(&t, "sdb", 16, PART_TYPE_DATA, &windows_volume(volume));
        let mounted_as = if fstype == "ntfs-3g" {
            "fuseblk"
        } else {
            fstype
        };
        also(
            &t,
            &format!(
                "28 26 8:17 / /mnt/windows rw,relatime shared:3 - {mounted_as} /dev/sdb1 rw\n"
            ),
            &format!("UUID={uuid} /mnt/windows {fstype} defaults,nofail 0 0\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        assert_eq!(content_type(&v, "sdb1"), volume);
        assert_eq!(s(&v, &["storage", "fstab", "2", "resolves_to"]), "sdb1");
        let b = plan(&v, &[("nvme1n1", "nvme9n1"), ("sdb", "sdz")]);
        // A mkfs of any kind on the new partition.
        let made = b.stage(Stage::Format).iter().any(|c| {
            c.argv.first().is_some_and(|p| p.starts_with("mk"))
                && c.argv.iter().any(|a| a == "/dev/sdz1")
        });
        let mount =
            cmds(&b, Stage::Mount, "mount").find(|c| c.argv.iter().any(|a| a == "/dev/sdz1"));
        if let Some(m) = mount.filter(|_| !made) {
            wrong.push(format!(
                "{fstype}: nothing is made on /dev/sdz1, yet the plan runs `{}` (problems {:?})",
                m.argv.join(" "),
                b.problems
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What the plan says of such a line: not mounted, its files into the
/// filesystem below; a WARNING when no `nofail` (or `noauto`) keeps the
/// restored system's boot from waiting for the empty partition.  The other
/// filesystems are still mounted.
#[test]
fn r2stacks_2_left_empty_line_is_said_and_warned_without_nofail() {
    for (opts, warned) in [
        ("defaults,nofail", false),
        ("noauto,x-systemd.automount", false),
        ("defaults", true),
    ] {
        let t = base();
        add_disk(&t, "sdb", 16, PART_TYPE_DATA, &windows_volume("ntfs"));
        also(
            &t,
            "28 26 8:17 / /mnt/windows rw,relatime shared:3 - ntfs3 /dev/sdb1 rw\n",
            &format!("UUID=0123456789ABCDEF /mnt/windows ntfs3 {opts} 0 0\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        let b = plan(&v, &[("nvme1n1", "nvme9n1"), ("sdb", "sdz")]);
        let notes: Vec<&String> = b
            .notes
            .iter()
            .filter(|n| n.contains("fstab's /mnt/windows (ntfs3) is on sdb1"))
            .collect();
        assert_eq!(notes.len(), 1, "{opts}: {:#?}", b.notes);
        assert!(
            notes[0].contains("the format stage leaves empty: not mounted for the restore")
                && notes[0].contains("is left out of the restore"),
            "{opts}: {}",
            notes[0]
        );
        assert_eq!(notes[0].starts_with("WARNING: "), warned, "{opts}: {}", notes[0]);
        assert_eq!(notes[0].contains("no nofail"), warned, "{opts}: {}", notes[0]);
        // / and the ESP are mounted as before; nothing at /mnt/windows.
        let dirs: Vec<&str> = cmds(&b, Stage::Mount, "mount")
            .filter_map(|c| c.argv.last().map(String::as_str))
            .collect();
        assert!(
            dirs.contains(&"/mnt/bko-target") && dirs.contains(&"/mnt/bko-target/boot/efi"),
            "{dirs:?}"
        );
        assert!(!dirs.iter().any(|d| d.contains("windows")), "{dirs:?}");
        assert!(b.problems.is_empty(), "{opts}: {:?}", b.problems);
    }
}

/// The layout V planned onto other disks, PAIRS, with load's arguments ARGS.
fn plan_args(v: &Value, pairs: &[(&str, &str)], args: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            ..Mapping::default()
        },
    )
}

/// The restore stage's globs: its glob file's lines, or its `--glob`s.
fn restore_globs(b: &Built) -> Vec<String> {
    let mut out = Vec::new();
    for c in b.stage(Stage::Restore) {
        if c.write.as_deref().is_some_and(|w| w.ends_with("restore.globs")) {
            out.extend(c.stdin.iter().flat_map(|t| t.lines().map(str::to_string)));
        }
        let mut it = c.argv.iter();
        while let Some(a) = it.next() {
            if a == "--glob" {
                out.extend(it.next().cloned());
            }
        }
    }
    out
}

/// A Windows volume bigger than the free space of the filesystem below
/// (the VM's W2: /data/win, 1 GiB of files over /data's 530 MiB free):
/// restored into /data, its files ended the restore on ENOSPC after the
/// wipe, and took /data's own files with them, which a rerun then reported
/// done, zero-filled.  What the backup has under the path is left out; the
/// directory itself comes back.  A mount point of the tree below it keeps
/// it all, as before (its files are there in the backup).
#[test]
fn r2stacks_2_left_empty_files_are_left_out_of_the_restore() {
    let repo = ["--repo", "/r", "--password-file", "/pw"];
    for volume in ["ntfs", "exfat"] {
        let t = base();
        add_disk(&t, "sdb", 16, PART_TYPE_DATA, &windows_volume(volume));
        let (fstype, uuid) = if volume == "ntfs" {
            ("ntfs3", "0123456789ABCDEF")
        } else {
            ("exfat", "1234-5678")
        };
        also(
            &t,
            &format!("28 26 8:17 / /data/win rw,relatime shared:3 - {fstype} /dev/sdb1 rw\n"),
            &format!("UUID={uuid} /data/win {fstype} defaults,nofail 0 0\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        let file = s(&v, &["storage", "fstab", "2", "file"]).to_string();
        let b = plan_args(&v, &[("nvme1n1", "nvme9n1"), ("sdb", "sdz")], &repo);
        let globs = restore_globs(&b);
        let want = format!("!{file}/**");
        assert!(globs.contains(&want), "{volume}: {want} in {globs:#?}");
        assert!(!globs.contains(&format!("!{file}")), "{volume}: {globs:#?}");
        let said = b
            .notes
            .iter()
            .find(|n| n.contains(&format!("fstab's {file} ({fstype})")))
            .unwrap_or_else(|| panic!("{volume}: {:#?}", b.notes));
        assert!(said.contains("is left out of the restore"), "{said}");
        // Its why says so.
        let why = b
            .stage(Stage::Restore)
            .iter()
            .find(|c| c.write.as_deref().is_some_and(|w| w.ends_with("restore.globs")))
            .and_then(|c| c.why.clone())
            .unwrap_or_default();
        assert!(why.contains("NTFS and exFAT mount points"), "{why}");
        assert!(b.problems.is_empty(), "{volume}: {:?}", b.problems);
    }

    // An ext4 mounted below the NTFS's mount point: nothing left out.
    let t = base();
    add_disk(&t, "sdb", 16, PART_TYPE_DATA, &windows_volume("ntfs"));
    add_disk(&t, "sdc", 32, super::LINUX, &data_ext4());
    also(
        &t,
        "28 26 8:17 / /mnt/windows rw,relatime shared:3 - ntfs3 /dev/sdb1 rw\n29 28 8:33 / /mnt/windows/linux rw,relatime shared:4 - ext4 /dev/sdc1 rw\n",
        &format!("UUID=0123456789ABCDEF /mnt/windows ntfs3 defaults,nofail 0 0\nUUID={DATA_UUID} /mnt/windows/linux ext4 defaults 0 2\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    let b = plan_args(
        &v,
        &[("nvme1n1", "nvme9n1"), ("sdb", "sdz"), ("sdc", "sdy")],
        &repo,
    );
    let globs = restore_globs(&b);
    assert!(
        !globs.iter().any(|g| g.contains("windows")),
        "{globs:#?}"
    );
    let said = b
        .notes
        .iter()
        .find(|n| n.contains("fstab's /mnt/windows (ntfs3)"))
        .unwrap_or_else(|| panic!("{:#?}", b.notes));
    assert!(said.contains("restored into the filesystem below"), "{said}");
    let dirs: Vec<&str> = cmds(&b, Stage::Mount, "mount")
        .filter_map(|c| c.argv.last().map(String::as_str))
        .collect();
    assert!(dirs.contains(&"/mnt/bko-target/mnt/windows/linux"), "{dirs:?}");
    assert!(!dirs.contains(&"/mnt/bko-target/mnt/windows"), "{dirs:?}");
}

/// The source's own disks in place (a resume, `--only mount` then
/// `--only restore`), the NTFS there intact: the mount stage mounts it as
/// found, as it always did, and the backup's files under it go back into
/// it, nothing left out (the VM's in-place round: they went onto the root
/// beneath it, hidden by it at boot).  `Mapping::windows_found` says which.
#[test]
fn r2stacks_2_ntfs_found_in_place_is_mounted() {
    let t = base();
    add_disk(&t, "sdb", 16, PART_TYPE_DATA, &windows_volume("ntfs"));
    also(
        &t,
        "28 26 8:17 / /mnt/windows rw,relatime shared:3 - ntfs3 /dev/sdb1 rw\n",
        "UUID=0123456789ABCDEF /mnt/windows ntfs3 defaults 0 0\n",
    );
    let v = run(&t, true, FakeRunner::default());
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&[
        "l.json".to_string(),
        "--repo".into(),
        "/r".into(),
    ]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![
                ("nvme1n1".into(), "nvme1n1".into()),
                ("sdb".into(), "sdb".into()),
            ],
            windows_found: vec!["sdb1".into()],
            ..Mapping::default()
        },
    );
    let m = cmds(&b, Stage::Mount, "mount")
        .find(|c| c.argv.iter().any(|a| a == "/dev/sdb1"))
        .unwrap_or_else(|| panic!("{:#?}", b.stage(Stage::Mount)));
    assert_eq!(m.argv.last().map(String::as_str), Some("/mnt/bko-target/mnt/windows"));
    assert!(m.argv.iter().any(|a| a == "ntfs3"), "{:?}", m.argv);
    assert!(
        !restore_globs(&b).iter().any(|g| g.contains("windows")),
        "{:#?}",
        restore_globs(&b)
    );
    let said: Vec<&String> = b.notes.iter().filter(|n| n.contains("/mnt/windows")).collect();
    assert_eq!(said.len(), 1, "{said:#?}");
    assert!(said[0].contains("mounted for the restore as found"), "{}", said[0]);
    assert!(!said[0].starts_with("WARNING"), "{}", said[0]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

// r2stacks-3

/// An ext4 on a partition, and one on an md array, that nothing had mounted
/// when the dump was made: no backup of files has what is on it, and the
/// restore makes it again, same UUID, empty.  It must say so (as it does for
/// an LV in that state).
#[test]
fn r2stacks_3_unmounted_filesystem_made_empty_is_said() {
    let mut wrong = Vec::new();
    for (name, dev) in [("sdb1", "/dev/sdz1"), ("md0", "/dev/md/0")] {
        let t = base();
        if name == "md0" {
            add_md0(&t, "1.2", &["sdb", "sdc"], &data_ext4());
        } else {
            add_disk(&t, "sdb", 16, super::LINUX, &data_ext4());
        }
        let v = run(&t, true, FakeRunner::default());
        let mut pairs = vec![("nvme1n1", "nvme9n1"), ("sdb", "sdz")];
        if name == "md0" {
            pairs.push(("sdc", "sdy"));
        }
        let b = plan(&v, &pairs);
        // It is made again, under the source's UUID.
        assert!(
            cmds(&b, Stage::Format, "mke2fs").any(|c| {
                c.argv.iter().any(|a| a == DATA_UUID) && c.argv.iter().any(|a| a == dev)
            }),
            "{name}: no mke2fs of {dev}: {:?}",
            b.problems
        );
        let said = said(&v, &b);
        if !said.iter().any(|l| {
            l.contains(name) && ["empty", "backup", "mounted"].iter().any(|w| l.contains(w))
        }) {
            wrong.push(format!(
                "{name}: its ext4 is made anew, empty, and no warning, problem or note says so: {said:#?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// r2stacks-4

/// bcache's superblock checksum: CRC-64 (ECMA-182, not reflected), all ones
/// in and out.
fn bcache_crc64(b: &[u8]) -> u64 {
    !b.iter().fold(!0u64, |mut crc, &x| {
        crc ^= u64::from(x) << 56;
        for _ in 0..8 {
            crc = (crc << 1) ^ (0x42f0_e1eb_a9ea_3693 * (crc >> 63));
        }
        crc
    })
}

/// A bcache superblock (`struct cache_sb_disk`, linux/bcache.h) at 4 KiB:
/// VERSION 1 a backing device's, 3 a cache device's; both of one cache set.
fn bcache_sb(version: u64) -> Vec<u8> {
    let mut img = vec![0u8; 65536];
    let sb = &mut img[4096..8192];
    sb[8..16].copy_from_slice(&8u64.to_le_bytes()); // offset, in sectors
    sb[16..24].copy_from_slice(&version.to_le_bytes());
    sb[24..40].copy_from_slice(&[
        0xc6, 0x85, 0x73, 0xf6, 0x4e, 0x1a, 0x45, 0xca, 0x82, 0x65, 0xf5, 0x7f, 0x48, 0xba, 0x6d,
        0x81,
    ]);
    sb[40..56].fill(if version == 1 { 0xb1 } else { 0xca }); // uuid
    sb[56..72].fill(0x5e); // set_uuid
    if version == 3 {
        sb[184..192].copy_from_slice(&28u64.to_le_bytes()); // nbuckets
        sb[194..196].copy_from_slice(&1024u16.to_le_bytes()); // bucket_size
        sb[196..198].copy_from_slice(&1u16.to_le_bytes()); // nr_in_set
    }
    sb[192..194].copy_from_slice(&8u16.to_le_bytes()); // block_size, sectors
    sb[204..206].copy_from_slice(&1u16.to_le_bytes()); // first_bucket
    // No journal buckets (`keys` 0): the sum ends where `d` starts.
    let sum = bcache_crc64(&sb[8..208]);
    sb[..8].copy_from_slice(&sum.to_le_bytes());
    img
}

/// / on the NVMe, /srv an ext4 on bcache0: backing device sdb1, cache sdc1.
/// The restore can't take those two for bcachefs: it can't run `bcachefs
/// format` on them, and if it can't build bcache it has to say so.  A spare
/// disk is mapped to bcache0, so that nothing else stops the plan.
#[test]
fn r2stacks_4_bcache_is_not_bcachefs() {
    let t = base();
    add_disk(&t, "sdb", 16, super::LINUX, &bcache_sb(1));
    add_disk(&t, "sdc", 32, super::LINUX, &bcache_sb(3));
    t.disk("bcache0", "252:0", &data_ext4(), 512)
        .file("/sys/block/bcache0/slaves/sdb1", "")
        .file("/sys/block/bcache0/slaves/sdc1", "")
        .file("/sys/block/sdb/sdb1/holders/bcache0", "")
        .file("/sys/block/sdc/sdc1/holders/bcache0", "");
    also(
        &t,
        "28 26 252:0 / /srv rw,relatime shared:3 - ext4 /dev/bcache0 rw\n",
        &format!("UUID={DATA_UUID} /srv ext4 defaults 0 2\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    let types = ["sdb1", "sdc1"].map(|p| content_type(&v, p));
    let b = plan(
        &v,
        &[
            ("nvme1n1", "nvme9n1"),
            ("sdb", "sdx"),
            ("sdc", "sdy"),
            ("bcache0", "sdz"),
        ],
    );
    let formats: Vec<String> = cmds(&b, Stage::Format, "bcachefs")
        .map(|c| c.argv.join(" "))
        .collect();
    let said = said(&v, &b);
    let mut wrong = Vec::new();
    if !formats.is_empty() {
        wrong.push(format!(
            "the dump records the backing and cache partitions as {types:?}; the plan runs {formats:#?}"
        ));
    }
    // A word on bcache itself, not bcachefs or the device's name.
    if !said.iter().any(|l| {
        l.replace("bcachefs", "")
            .replace("bcache0", "")
            .contains("bcache")
    }) {
        wrong.push(format!(
            "no warning, problem or note is about bcache: {said:#?}"
        ));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The `what` of each `unsupported` problem of B.
fn unsupported(b: &Built) -> Vec<String> {
    b.coded_problems()
        .iter()
        .filter(|p| p.code == crate::load::codes::ProblemCode::Unsupported)
        .filter_map(|p| p.str_field("what").map(str::to_string))
        .collect()
}

/// The dump's warnings.
fn warnings(v: &Value) -> Vec<String> {
    v.at(&["warnings"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// r2stacks-4 (B2): the dump records bcache as bcache, and warns of each
/// device; load refuses the layout (`unsupported`, `bcache`) and formats
/// nothing as bcachefs.
#[test]
fn b2_bcache_is_warned_at_dump_and_refused_at_load() {
    let t = base();
    add_disk(&t, "sdb", 16, super::LINUX, &bcache_sb(1));
    add_disk(&t, "sdc", 32, super::LINUX, &bcache_sb(3));
    t.disk("bcache0", "252:0", &data_ext4(), 512)
        .file("/sys/block/bcache0/slaves/sdb1", "")
        .file("/sys/block/bcache0/slaves/sdc1", "")
        .file("/sys/block/sdb/sdb1/holders/bcache0", "")
        .file("/sys/block/sdc/sdc1/holders/bcache0", "");
    also(
        &t,
        "28 26 252:0 / /srv rw,relatime shared:3 - ext4 /dev/bcache0 rw\n",
        &format!("UUID={DATA_UUID} /srv ext4 defaults 0 2\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(
        ["sdb1", "sdc1"].map(|p| content_type(&v, p)),
        ["bcache", "bcache"]
    );
    let w = warnings(&v);
    for want in [
        "sdb1 is a bcache backing device (the block-layer cache, not bcachefs): bko-holt load can't make bcache, and refuses to restore this layout",
        "sdc1 is a bcache cache device (the block-layer cache, not bcachefs): bko-holt load can't make bcache, and refuses to restore this layout",
    ] {
        assert!(w.iter().any(|l| l.starts_with(want)), "{want}\n{w:#?}");
    }
    let pairs = [
        ("nvme1n1", "nvme9n1"),
        ("sdb", "sdx"),
        ("sdc", "sdy"),
        ("bcache0", "sdz"),
    ];
    let b = plan(&v, &pairs);
    assert_eq!(unsupported(&b), ["bcache", "bcache"], "{:?}", b.problems);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("sdb1: a bcache backing device")
                && p.contains("load can't make bcache")),
        "{:?}",
        b.problems
    );
    assert_eq!(cmds(&b, Stage::Format, "bcachefs").count(), 0);

    // A dump an older bko-holt made: the same devices as bcachefs with no
    // devices (its nr_devices is a byte of bcache's feature_compat).
    let old = crate::json::parse(&v.compact().replace(
        r#""type":"bcache","usage":"other""#,
        r#""type":"bcachefs","usage":"filesystem","nr_devices":0"#,
    ))
    .unwrap();
    assert_eq!(content_type(&old, "sdb1"), "bcachefs");
    let b = plan(&old, &pairs);
    assert_eq!(unsupported(&b), ["bcache", "bcache"], "{:?}", b.problems);
    assert_eq!(cmds(&b, Stage::Format, "bcachefs").count(), 0);
    // The neighbour: bcachefs on one device is still made.
    let one = crate::json::parse(&v.compact().replace(
        r#""type":"bcache","usage":"other""#,
        r#""type":"bcachefs","usage":"filesystem","nr_devices":1"#,
    ))
    .unwrap();
    let b = plan(&one, &pairs);
    assert!(unsupported(&b).is_empty(), "{:?}", b.problems);
    assert_eq!(cmds(&b, Stage::Format, "bcachefs").count(), 2);
}

/// B2's neighbours: native md metadata (1.2, 1.0, 0.90) is neither warned
/// of nor refused as firmware RAID.
#[test]
fn b2_native_md_is_not_firmware_raid() {
    for meta in ["1.2", "1.0", "0.90"] {
        let t = base();
        add_md0(&t, meta, &["sdb", "sdc"], &data_ext4());
        also(
            &t,
            "28 26 9:0 / /srv rw,relatime shared:3 - ext4 /dev/md0 rw\n",
            &format!("UUID={DATA_UUID} /srv ext4 defaults 0 2\n"),
        );
        let v = run(&t, true, FakeRunner::default());
        let w = warnings(&v);
        assert!(
            !w.iter().any(|l| l.contains("firmware RAID")),
            "{meta}: {w:#?}"
        );
        let b = plan(
            &v,
            &[("nvme1n1", "nvme9n1"), ("sdb", "sdx"), ("sdc", "sdy")],
        );
        assert!(unsupported(&b).is_empty(), "{meta}: {:?}", b.problems);
        assert!(
            md_create(&b).argv.contains(&format!("--metadata={meta}")),
            "{meta}"
        );
    }
}

// r2stacks-5

/// What mdadm says to C, the plan's `mdadm --create`, run for real with
/// names that don't exist for the array and its members (so nothing can be
/// made): None where mdadm isn't installed.
fn mdadm_for_real(c: &Cmd) -> Option<String> {
    let tool = ["/usr/sbin/mdadm", "/sbin/mdadm", "/usr/bin/mdadm"]
        .into_iter()
        .find(|p| std::path::Path::new(p).is_file())?;
    let d = TempDir::new("r2stacks-mdadm");
    let argv = c.argv[1..].iter().map(|a| {
        if a == &c.argv[2] {
            "/dev/md/bko-r2stacks-none".to_string()
        } else if a.starts_with("/dev/") {
            d.path().join("none").display().to_string()
        } else {
            a.clone()
        }
    });
    let out = std::process::Command::new(tool)
        .args(argv)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    Some(String::from_utf8_lossy(&out.stderr).trim().to_string())
}

/// A mirror shrunk to one disk (`mdadm --grow --raid-devices=1 --force`):
/// mdadm creates an array of one device only with --force.  Without it the
/// create fails after the disks are repartitioned.
#[test]
fn r2stacks_5_md_array_of_one_disk_is_created_with_force() {
    let t = base();
    add_md0(&t, "1.2", &["sdb"], &data_ext4());
    also(
        &t,
        "28 26 9:0 / /srv rw,relatime shared:3 - ext4 /dev/md0 rw\n",
        &format!("UUID={DATA_UUID} /srv ext4 defaults 0 2\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(
        v.at(&["storage", "md_arrays", "0", "md", "raid_disks"])
            .and_then(Value::as_u64),
        Some(1)
    );
    let b = plan(&v, &[("nvme1n1", "nvme9n1"), ("sdb", "sdz")]);
    let create = md_create(&b);
    assert!(
        create.argv.iter().any(|a| a == "--raid-devices=1"),
        "{:?}",
        create.argv
    );
    let mdadm = mdadm_for_real(create);
    let refused = mdadm
        .as_deref()
        .is_some_and(|e| e.contains("unusual number of drives"));
    assert!(
        create.argv.iter().any(|a| a == "--force") && !refused,
        "`{}`\nmdadm: {mdadm:?}\nplan problems {:?}",
        create.argv.join(" "),
        b.problems
    );
}

/// Only an array of one device gets --force: mdadm's other checks (a
/// RAID5 made degraded, devices in use) stay on for every other array.
#[test]
fn r2stacks_5_an_array_of_two_disks_is_created_without_force() {
    let t = base();
    add_md0(&t, "1.2", &["sdb", "sdc"], &data_ext4());
    also(
        &t,
        "28 26 9:0 / /srv rw,relatime shared:3 - ext4 /dev/md0 rw\n",
        &format!("UUID={DATA_UUID} /srv ext4 defaults 0 2\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    let b = plan(
        &v,
        &[("nvme1n1", "nvme9n1"), ("sdb", "sdx"), ("sdc", "sdy")],
    );
    let create = md_create(&b);
    assert!(
        create.argv.iter().any(|a| a == "--raid-devices=2")
            && !create.argv.iter().any(|a| a == "--force"),
        "{:?}",
        create.argv
    );
}

/// mdadm reads --force only before the number of devices ("specify --force
/// before setting the number of drives").
#[test]
fn r2stacks_5_force_comes_before_the_number_of_devices() {
    let t = base();
    add_md0(&t, "1.0", &["sdb"], &data_ext4());
    also(
        &t,
        "28 26 9:0 / /srv rw,relatime shared:3 - ext4 /dev/md0 rw\n",
        &format!("UUID={DATA_UUID} /srv ext4 defaults 0 2\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    let b = plan(&v, &[("nvme1n1", "nvme9n1"), ("sdb", "sdz")]);
    let a = &md_create(&b).argv;
    let at = |w: &str| a.iter().position(|x| x == w);
    assert!(
        at("--force")
            .zip(at("--raid-devices=1"))
            .is_some_and(|(f, n)| f < n),
        "{a:?}"
    );
}
