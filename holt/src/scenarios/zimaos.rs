// ---- ZimaOS 1.8.1 (crate::zimaos; the dump side) ------------------------------

use super::{LINUX, arr, ext4_with, put, s, u};
use crate::fatfs::testimg::{dir, fat16, file};
use crate::json::Value;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;
use crate::zimaos::tests::{GRUB_CFG_TEXT, MACHINE_ID, good_env, grubenv};
use crate::zimaos::{GUIDS, NAMES, code};

const P7_UUID: &str = "7a7a7a7a-1111-4222-8333-444455556677";
const P8_UUID: &str = "8a8a8a8a-1111-4222-8333-444455556688";
/// (first sector, sectors) of p1-p8 on the shrunk disk (the installer's
/// sizes are 128M, 24M, 6G, 24M, 6G, 8M, 96M and the rest).
const EXTENTS: [(u64, u64); 8] = [
    (2048, 32768),
    (34816, 128),
    (34944, 256),
    (35200, 128),
    (35328, 256),
    (35584, 64),
    (35648, 2048),
    (37696, 2048),
];
/// Where dump's own read-only mount of p7 goes offline.
const OWN_OVERLAY: &str = "/run/bko-holt/zimaos-overlay";

/// boot.vfat as the installer writes it (FAT, serial 5A49-4D41, label
/// casaos-boot), with grubenv ENV.
fn boot_vfat(env: &str) -> Vec<u8> {
    fat16(
        32768,
        0x5a49_4d41,
        "casaos-boot",
        &[dir(
            "EFI",
            vec![dir(
                "BOOT",
                vec![
                    file("BOOTX64.EFI", "MZgrub"),
                    file("GRUB.CFG", GRUB_CFG_TEXT),
                    file("grubenv", grubenv(env)),
                ],
            )],
        )],
    )
}

/// The slots' bytes: a squashfs's magic, then a pattern.
fn slot(n: u64, seed: u8) -> Vec<u8> {
    let mut b: Vec<u8> = (0..n * 512).map(|i| (i % 251) as u8 ^ seed).collect();
    b[..4].copy_from_slice(b"hsqs");
    b
}

/// zimaos-bootstrap.sh's disk, shrunk: the installer's eight partitions
/// (names, types, fixed PARTUUIDs), p1 boot.vfat, p2 and p3 slot A's
/// kernel and system, p4-p6 zeros, p7 and p8 ext4; MORE: a ninth.
fn disk(env: &str, more: bool) -> Vec<u8> {
    let mut img = vec![0u8; 40960 * 512];
    let mut parts: Vec<(&str, &str, u64, u64, u64, &str)> = (0..8)
        .map(|i| {
            let (a, n) = EXTENTS[i];
            (
                if i == 0 { ESP } else { LINUX },
                GUIDS[i],
                a,
                a + n - 1,
                0,
                NAMES[i],
            )
        })
        .collect();
    if more {
        parts.push((
            LINUX,
            "99999999-0000-4000-8000-000000000009",
            39744,
            39871,
            0,
            "mine",
        ));
    }
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "2a2a0000-0000-4000-8000-00000000d15c",
            parts,
        },
    );
    put(&mut img, 2048, &boot_vfat(env));
    put(&mut img, 34816, &slot(128, 0x11));
    put(&mut img, 34944, &slot(256, 0x22));
    put(&mut img, 35648, &ext4_with(NAMES[6], P7_UUID));
    put(&mut img, 37696, &ext4_with(NAMES[7], P8_UUID));
    img
}

/// p7's directories at BASE (`/mnt/overlay` live).
fn overlay_files(t: &Tree, base: &str) {
    t.file(&format!("{base}/upper_etc/hostname"), "zimatest\n")
        .file(
            &format!("{base}/upper_etc/ssh/sshd_config"),
            "PermitRootLogin prohibit-password\n",
        )
        .dir(&format!("{base}/work_etc/work"))
        .file(
            &format!("{base}/.etc-state/state.json"),
            "{\"active\": \"a72f\", \"version\": 1}",
        )
        .dir(&format!("{base}/var/lib/rauc"));
}

/// The rehearsal's mounts (step 0's findmnt), on vda: `/` slot A's
/// squashfs, p7 at /mnt/overlay (and two binds of its directories), /etc
/// the overlay, /var a tmpfs, p1 at /mnt/boot (BOOT_OPTS), p8 at
/// /var/lib/casaos_data and /DATA and binds of its hidden directories.
fn mountinfo(boot_opts: &str) -> String {
    [
        "20 1 254:3 / / ro,relatime shared:1 - squashfs /dev/vda3 ro,errors=continue".to_string(),
        "21 20 0:5 / /dev rw,relatime shared:2 - devtmpfs devtmpfs rw,mode=755".to_string(),
        "22 20 0:21 / /run rw,nosuid,nodev,relatime shared:3 - tmpfs tmpfs rw,mode=755".to_string(),
        "23 20 254:7 / /mnt/overlay rw,relatime shared:4 - ext4 /dev/vda7 rw".to_string(),
        "24 22 254:3 /etc /run/zimaos/etc-lower ro,relatime shared:5 - squashfs /dev/vda3 ro,errors=continue".to_string(),
        "25 20 0:30 / /etc rw,relatime shared:6 - overlay overlay rw,lowerdir=/run/zimaos/etc-lower,upperdir=/mnt/overlay/upper_etc,workdir=/mnt/overlay/work_etc,redirect_dir=nofollow,metacopy=off".to_string(),
        "26 20 0:31 / /var rw,nosuid,nodev,relatime shared:7 - tmpfs tmpfs rw,nr_inodes=1048576".to_string(),
        format!("27 20 254:1 / /mnt/boot {boot_opts} shared:8 - vfat /dev/vda1 {boot_opts},fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro"),
        "28 26 254:8 / /var/lib/casaos_data rw,relatime shared:9 - ext4 /dev/vda8 rw,commit=30".to_string(),
        "29 20 254:8 / /DATA rw,relatime shared:9 - ext4 /dev/vda8 rw,commit=30".to_string(),
        "30 20 254:8 /.opt /opt rw,relatime shared:9 - ext4 /dev/vda8 rw,commit=30".to_string(),
        "31 26 254:8 /.docker /var/lib/docker rw,relatime shared:9 - ext4 /dev/vda8 rw,commit=30".to_string(),
        "32 26 254:8 /.log /var/log rw,relatime shared:9 - ext4 /dev/vda8 rw,commit=30".to_string(),
        "33 26 254:7 /var/lib/rauc /var/lib/rauc rw,relatime shared:4 - ext4 /dev/vda7 rw".to_string(),
        "34 26 254:7 /var/lib/zerotier-one /var/lib/zerotier-one rw,relatime shared:4 - ext4 /dev/vda7 rw".to_string(),
    ]
    .iter()
    .map(|l| format!("{l}\n"))
    .collect()
}

const CMDLINE_A: &str = "BOOT_IMAGE=(hd0,gpt2)/bzImage rootwait net.naming-scheme=v250 systemd.machine_id=bba2f7eac7d44fc59962abe7628d76f5 fsck.repair=yes console=tty1 quiet splash root=PARTUUID=8d3d53e3-6d49-4c38-8349-aff6859e82fd rauc.slot=A\n";

/// ZimaOS 1.8.1 running from slot A of zimaos-bootstrap.sh's disk (vda),
/// /mnt/boot remounted read-only (as BackShot1 does for a live run).
fn live_tree(more: bool) -> Tree {
    let t = Tree::new("scn-zimaos");
    let img = disk(&good_env(), more);
    t.disk("vda", "254:0", &img, 512)
        .file("/sys/block/vda/device/model", "QEMU NVMe Ctrl");
    for (i, (a, n)) in EXTENTS.iter().enumerate() {
        t.partition(
            "vda",
            &format!("vda{}", i + 1),
            &format!("254:{}", i + 1),
            i as u32 + 1,
            *a,
            *n,
            &img,
        );
    }
    if more {
        t.partition("vda", "vda9", "254:9", 9, 39744, 128, &img);
    }
    t.file("/proc/self/mountinfo", mountinfo("ro,relatime"))
        .file("/proc/cmdline", CMDLINE_A)
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &format!("/sys/firmware/efi/efivars/Boot0002-{}", crate::efi::GLOBAL),
            super::efi_load_option("ZimaOS", 1, 2048, 32768, GUIDS[0], "\\EFI\\BOOT\\BOOTX64.EFI"),
        )
        .file(
            &format!("/sys/firmware/efi/efivars/BootOrder-{}", crate::efi::GLOBAL),
            crate::efi::real::unhex("07000000 0200"),
        )
        .file("/etc/os-release", "NAME=ZimaOS\nVERSION=1.8.1\nID=zimaos\nVERSION_ID=1.8.1\nPRETTY_NAME=\"ZimaOS 1.8.1\"\n")
        .file("/etc/hostname", "zimatest\n")
        .file("/proc/sys/kernel/osrelease", "6.12.25-zimaos\n")
        .file("/var/lib/casaos_data/.log/casaos/x.log", "x\n")
        .file("/var/lib/casaos_data/.ssh/authorized_keys", "ssh-ed25519 AAAA bko\n");
    overlay_files(&t, "/mnt/overlay");
    t
}

/// The report of the tree, as `crate::dump_with` builds it past
/// check_supported (which refuses ZimaOS until load's side lands), with the
/// refusal lib would make of it.
fn live_run(t: &Tree) -> (Value, Option<String>) {
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let os = crate::osrel::read(&sys);
    assert_eq!(os.as_ref().and_then(|o| o.get("ID")), Some("zimaos"));
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-12T00:00:00Z");
    assert_eq!(
        crate::json::parse(&v.compact()).unwrap().compact(),
        v.compact()
    );
    let r = crate::zimaos::refusal(&v).or_else(|| crate::report::refusal(&v));
    (v, r)
}

fn zz(v: &Value) -> &Value {
    v.at(&["boot", "zimaos"]).expect("boot.zimaos")
}

fn codes(v: &Value, k: &str) -> Vec<String> {
    arr(zz(v), &[k])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// backup_sources as (path, from, mount command's device, fstype).
fn sources(v: &Value) -> Vec<(String, Option<String>, Option<String>, String)> {
    arr(v, &["storage", "backup_sources"])
        .iter()
        .map(|b| {
            (
                s(b, &["path"]).to_string(),
                b.get("from").and_then(Value::as_str).map(str::to_string),
                b.at(&["mount", "device"])
                    .and_then(Value::as_str)
                    .map(str::to_string),
                s(b, &["fstype"]).to_string(),
            )
        })
        .collect()
}

fn raw_path(i: usize) -> String {
    format!("/.bko-holt/rawpart/{}.img", GUIDS[i])
}

/// A running ZimaOS 1.8.1, /mnt/boot read-only: p1-p6 raw by name and
/// fixed PARTUUID (each with its exact size and SHA-256), p7 and p8 files
/// where ZimaOS has them, nothing else in the tree (no `/`, no /DATA, no
/// bind); boot.zimaos says the slot, grubenv's keys, GRUB.CFG's
/// PARTUUIDs, the FAT's serial and label and p7's directories.  `dump`
/// itself still refuses it, at check_supported.
#[test]
fn zimaos_live() {
    let t = live_tree(false);
    let (v, refused) = live_run(&t);
    assert_eq!(refused, None, "{}", zz(&v).pretty());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let z = zz(&v);
    assert_eq!(z.get("live"), Some(&Value::Bool(true)));
    assert_eq!((s(z, &["disk"]), s(z, &["slot"])), ("vda", "A"));
    assert_eq!(s(z, &["cmdline", "root_partuuid"]), GUIDS[2]);
    assert!(codes(&v, "refusal_codes").is_empty());
    assert!(
        codes(&v, "warning_codes").is_empty(),
        "{:?}",
        codes(&v, "warning_codes")
    );
    let b = z.get("boot").unwrap();
    assert_eq!(b.get("read"), Some(&Value::Bool(true)));
    assert_eq!(s(b, &["fat_serial"]), "5A49-4D41");
    assert_eq!(s(b, &["fat_boot_label"]), "casaos-boot");
    assert_eq!(b.get("fallback"), Some(&Value::Bool(true)));
    let vars = b.at(&["grubenv", "vars"]).unwrap();
    for (k, want) in [
        ("ORDER", "A B"),
        ("A_OK", "1"),
        ("A_TRY", "0"),
        ("B_OK", "0"),
        ("B_TRY", "0"),
        ("MACHINE_ID", MACHINE_ID),
    ] {
        assert_eq!(s(vars, &[k]), want, "{k}");
    }
    assert_eq!(s(b, &["grubenv", "next_boot", "slot"]), "A");
    assert_eq!(
        arr(b, &["grub_cfg", "partuuids"]),
        &vec![Value::from(GUIDS[2]), Value::from(GUIDS[4])]
    );
    assert_eq!(
        s(b, &["grub_cfg", "sha256"]),
        crate::bytes::sha256_hex(GRUB_CFG_TEXT.as_bytes())
    );
    assert_eq!(arr(b, &["grub_cfg", "entries"]).len(), 4);
    let o = z.get("overlay").unwrap();
    for k in ["read", "upper_etc", "work_etc", "etc_state"] {
        assert_eq!(o.get(k), Some(&Value::Bool(true)), "{k}");
    }
    let roles: Vec<(&str, &str, bool)> = arr(z, &["partitions"])
        .iter()
        .map(|p| {
            (
                s(p, &["role"]),
                s(p, &["device"]),
                p.get("raw") == Some(&Value::Bool(true)),
            )
        })
        .collect();
    assert_eq!(
        roles,
        [
            ("boot", "vda1", true),
            ("kernel0", "vda2", true),
            ("system0", "vda3", true),
            ("kernel1", "vda4", true),
            ("system1", "vda5", true),
            ("bootstate", "vda6", true),
            ("overlay", "vda7", false),
            ("data", "vda8", false),
        ]
    );
    let p8_mounts: Vec<(&str, &str)> = arr(z, &["partitions", "7", "mounts"])
        .iter()
        .map(|m| (s(m, &["at"]), s(m, &["root"])))
        .collect();
    assert!(
        p8_mounts.contains(&("/DATA", "/")) && p8_mounts.contains(&("/var/log", "/.log")),
        "{p8_mounts:?}"
    );
    // The raw marks: exact size and SHA-256 of each partition's bytes.
    let img = std::fs::read(t.p("/dev/vda")).unwrap();
    let parts = arr(&v, &["storage", "disks", "0", "partitions"]);
    for (i, (a, n)) in EXTENTS.iter().enumerate() {
        let r = parts[i]
            .get("raw_partition")
            .cloned()
            .unwrap_or(Value::Null);
        if i < 6 {
            let bytes = &img[(*a as usize) * 512..((*a + *n) as usize) * 512];
            assert_eq!(s(&r, &["image"]), raw_path(i));
            assert_eq!(u(&r, &["size_bytes"]), n * 512);
            assert_eq!(
                s(&r, &["sha256"]),
                crate::bytes::sha256_hex(bytes),
                "p{}",
                i + 1
            );
            assert_eq!(
                r.get("empty"),
                Some(&Value::Bool(false)),
                "p{}: kept, not zeroed",
                i + 1
            );
            assert!(s(&r, &["why"]).contains(NAMES[i]));
        } else {
            assert!(r.is_null(), "p{}", i + 1);
        }
    }
    let mut want: Vec<(String, Option<String>, Option<String>, String)> = (0..6)
        .map(|i| (raw_path(i), None, None, "raw".to_string()))
        .collect();
    want.push((
        "/mnt/overlay".into(),
        Some("/mnt/overlay".into()),
        None,
        "ext4".into(),
    ));
    want.push((
        "/var/lib/casaos_data".into(),
        Some("/var/lib/casaos_data".into()),
        None,
        "ext4".into(),
    ));
    want.sort();
    let mut got = sources(&v);
    got.sort();
    assert_eq!(got, want);
    // Neither `/` nor /mnt/boot (raw) is a layout mount source; no root.
    assert!(
        v.at(&["storage", "physical_root"])
            .is_some_and(Value::is_null)
    );
    let notes: String = arr(&v, &["storage", "backup_sources"])
        .iter()
        .filter_map(|b| b.get("note").and_then(Value::as_str))
        .collect();
    assert!(
        notes.contains("trusted.overlay.*") && notes.contains("/DATA is the same file system"),
        "{notes}"
    );
    // dump refuses it: no supported-OS row yet.
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let e = crate::dump(&sys).unwrap_err();
    assert!(
        e.contains("ID=zimaos, VERSION_ID=1.8.1") && e.contains("supports only"),
        "{e}"
    );
}

/// Each live refusal, coded, saying why; the rest of the dump as it was.
#[test]
fn zimaos_live_refusals() {
    let edit = |t: &Tree, f: &str, from: &str, to: &str| {
        let x = std::fs::read_to_string(t.p(f)).unwrap();
        assert!(x.contains(from), "{f}: {from}");
        t.file(f, x.replace(from, to));
    };
    // /mnt/boot read-write, as ZimaOS mounts it.
    let t = live_tree(false);
    t.file("/proc/self/mountinfo", mountinfo("rw,relatime,sync"));
    let (v, r) = live_run(&t);
    let r = r.unwrap();
    assert!(
        r.contains("remount /mnt/boot read-only, or dump offline"),
        "{r}"
    );
    assert_eq!(codes(&v, "refusal_codes"), [code::BOOT_RW]);
    assert!(
        v.at(&["storage", "disks", "0", "partitions", "0", "raw_partition"])
            .is_none_or(Value::is_null)
    );
    // Slot B's system mounted read-write.
    let t = live_tree(false);
    let mi = mountinfo("ro,relatime")
        + "40 20 254:5 / /mnt/b rw,relatime shared:20 - ext4 /dev/vda5 rw\n";
    t.file("/proc/self/mountinfo", mi);
    let (v, r) = live_run(&t);
    assert!(r.unwrap().contains("casaos-system1"));
    assert_eq!(codes(&v, "refusal_codes"), [code::MOUNTED]);
    // ... but read-only (zimaos-etc-overlay mounts the other slot's
    // squashfs so) it is no refusal.
    let t = live_tree(false);
    let mi = mountinfo("ro,relatime")
        + "40 22 254:5 / /run/zimaos/other ro,relatime shared:20 - squashfs /dev/vda5 ro\n";
    t.file("/proc/self/mountinfo", mi);
    assert_eq!(live_run(&t).1, None);
    // The command line's slot isn't `/`'s.
    let t = live_tree(false);
    edit(&t, "/proc/cmdline", "rauc.slot=A", "rauc.slot=B");
    let (v, r) = live_run(&t);
    assert!(r.unwrap().contains("not slot B's squashfs"));
    assert_eq!(codes(&v, "refusal_codes"), [code::SLOT]);
    let t = live_tree(false);
    edit(
        &t,
        "/proc/cmdline",
        "root=PARTUUID=8d3d53e3",
        "root=PARTUUID=0d3d53e3",
    );
    let (v, _) = live_run(&t);
    assert_eq!(codes(&v, "refusal_codes"), [code::SLOT]);
    // p7 elsewhere, p8 at /DATA only.
    let t = live_tree(false);
    edit(
        &t,
        "/proc/self/mountinfo",
        " / /mnt/overlay ",
        " / /mnt/ovl ",
    );
    edit(
        &t,
        "/proc/self/mountinfo",
        "28 26 254:8 / /var/lib/casaos_data",
        "28 26 254:8 /.x /var/lib/casaos_data",
    );
    let (v, _) = live_run(&t);
    assert_eq!(
        codes(&v, "refusal_codes"),
        [code::OVERLAY_NOT_MOUNTED, code::DATA_NOT_MOUNTED]
    );
    // A ninth partition: not the installer's layout.
    let (v, r) = live_run(&live_tree(true));
    assert!(
        r.unwrap()
            .contains("other partitions besides the eight (vda9)")
    );
    assert_eq!(codes(&v, "refusal_codes"), [code::LAYOUT]);
}

/// Another system's dump is unchanged by this module: no boot.zimaos, and
/// a partition that happens to be named casaos-* is not raw.
#[test]
fn zimaos_rule_is_zimaos_only() {
    let t = live_tree(false);
    t.debian13();
    t.file(
        "/proc/self/mountinfo",
        "20 1 254:8 / / rw,relatime shared:1 - ext4 /dev/vda8 rw\n",
    );
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-12T00:00:00Z");
    assert!(v.at(&["boot", "zimaos"]).is_none());
    for p in arr(&v, &["storage", "disks", "0", "partitions"]) {
        assert!(
            p.get("raw_partition").is_none_or(Value::is_null),
            "{}",
            p.pretty()
        );
    }
}

/// The disk attached to the rescue system as vdb (`dump --disk /dev/vdb`).
fn offline_tree(env: &str) -> Tree {
    let t = Tree::new("scn-zimaos-offline");
    let img = disk(env, false);
    t.file("/dev/vdb", &img);
    // The partitions' nodes, which the raw marks' SHA-256 is read through.
    for (i, (a, n)) in EXTENTS.iter().enumerate() {
        t.file(
            &format!("/dev/vdb{}", i + 1),
            &img[(*a as usize) * 512..((*a + *n) as usize) * 512],
        );
    }
    overlay_files(&t, OWN_OVERLAY);
    t
}

fn offline_runner() -> FakeRunner {
    let o = crate::rolog::clean_options("ext4");
    FakeRunner::default()
        .with(
            "unsquashfs -cat /dev/vdb3 usr/lib/os-release",
            "NAME=ZimaOS\nID=zimaos\nVERSION_ID=1.8.1\nPRETTY_NAME=\"ZimaOS 1.8.1\"\n",
        )
        .with("dumpe2fs -h /dev/vdb7", crate::rolog::samples::EXT_CLEAN)
        .with(&format!("mount -t ext4 -o {o} /dev/vdb7 {OWN_OVERLAY}"), "")
        .with(&format!("umount {OWN_OVERLAY}"), "")
}

/// The disks' JSON as `crate::other::offline::report` reads them.
fn offline_disks(sys: &Sys, dev: &str) -> Vec<Value> {
    use crate::bytes::FileSource;
    let src = FileSource::open(&sys.p(dev)).unwrap();
    let name = dev.trim_start_matches("/dev/").to_string();
    let d = crate::other::RawDisk {
        name: name.clone(),
        path: dev.to_string(),
        size: crate::bytes::ByteSource::size(&src),
        sector: 512,
        model: None,
        serial: None,
    };
    let (table, found) = crate::other::read_disk(&src, &d, &|n, _| format!("{name}{n}"));
    let parts: Vec<Value> = found
        .iter()
        .map(|f| crate::other::found_json(f, vec![], crate::json::Obj::new()))
        .collect();
    let o = crate::other::disk_obj(&d, "disk", crate::json::Obj::new())
        .set(
            "partition_table",
            crate::other::table_json(table.as_ref(), &d),
        )
        .set("partitions", parts)
        .set("mounted_at", Vec::<String>::new());
    vec![o.build()]
}

/// Offline: p1-p7 raw (p7 too, decision 1), p8's files with the read-only
/// mount a backup makes for them, os-release out of the slot GRUB boots
/// next, p7's directories through a read-only mount of dump's own; `dump
/// --disk` itself refuses it, at check_supported, after its own checks.
#[test]
fn zimaos_offline() {
    let t = offline_tree(&good_env());
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let mut disks = offline_disks(&sys, "/dev/vdb");
    let z = crate::zimaos::offline(&sys, &mut disks).unwrap();
    assert!(z.refusals.is_empty(), "{:?}", z.refusals);
    assert_eq!(
        z.os.as_ref().and_then(|o| o.get("VERSION_ID")),
        Some("1.8.1")
    );
    let v = crate::zimaos::report(
        &sys,
        &z,
        disks,
        (false, true),
        vec![],
        "2026-12-12T00:00:00Z",
    );
    assert_eq!(s(&v, &["os", "id"]), "zimaos");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let zj = zz(&v);
    assert_eq!(zj.get("live"), Some(&Value::Bool(false)));
    assert_eq!(s(zj, &["slot"]), "A");
    assert_eq!(s(zj, &["os_release_from"]), "/dev/vdb3 usr/lib/os-release");
    assert!(
        codes(&v, "warning_codes").is_empty(),
        "{:?}",
        codes(&v, "warning_codes")
    );
    assert_eq!(
        s(zj, &["boot", "grubenv", "vars", "MACHINE_ID"]),
        MACHINE_ID
    );
    assert_eq!(zj.at(&["overlay", "etc_state"]), Some(&Value::Bool(true)));
    let img = std::fs::read(t.p("/dev/vdb")).unwrap();
    let parts = arr(&v, &["storage", "disks", "0", "partitions"]);
    for (i, (a, n)) in EXTENTS.iter().enumerate() {
        let r = parts[i]
            .get("raw_partition")
            .cloned()
            .unwrap_or(Value::Null);
        if i < 7 {
            let bytes = &img[(*a as usize) * 512..((*a + *n) as usize) * 512];
            assert_eq!(
                s(&r, &["sha256"]),
                crate::bytes::sha256_hex(bytes),
                "p{}",
                i + 1
            );
        } else {
            assert!(r.is_null());
        }
    }
    let mut want: Vec<(String, Option<String>, Option<String>, String)> = (0..7)
        .map(|i| (raw_path(i), None, None, "raw".to_string()))
        .collect();
    want.push((
        "/var/lib/casaos_data".into(),
        None,
        Some("/dev/vdb8".into()),
        "ext4".into(),
    ));
    want.sort();
    assert_eq!(sources(&v), want);
    let p8 = arr(&v, &["storage", "backup_sources"])
        .iter()
        .find(|b| s(b, &["path"]) == "/var/lib/casaos_data")
        .unwrap();
    assert_eq!(
        arr(p8, &["mount", "command"]),
        &vec![
            Value::from("bko-holt"),
            Value::from("ro-mount"),
            Value::from("/dev/vdb8"),
            Value::from("/var/lib/casaos_data")
        ]
    );
    // The whole of `dump --disk`: refused at check_supported only.
    let t = offline_tree(&good_env());
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let e = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-12T00:00:00Z")
        .unwrap_err();
    assert!(
        e.contains("ID=zimaos, VERSION_ID=1.8.1") && e.contains("supports only"),
        "{e}"
    );
}

/// Offline refusals: no slot GRUB would boot; no os-release in the slot's
/// squashfs; a partition of the disk mounted read-write on the rescue.
#[test]
fn zimaos_offline_refusals() {
    let run = |t: &Tree, r: FakeRunner| {
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut disks = offline_disks(&sys, "/dev/vdb");
        let z = crate::zimaos::offline(&sys, &mut disks).unwrap();
        let c: Vec<String> = arr(&z.json, &["refusal_codes"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        (c, z.refusals.join("; "))
    };
    let t = offline_tree("ORDER=A B\nA_OK=0\nA_TRY=0\nB_OK=0\nB_TRY=0\n");
    let (c, r) = run(&t, offline_runner());
    assert_eq!(c, [code::SLOT], "{r}");
    let t = offline_tree(&good_env());
    let (c, _) = run(&t, offline_runner().without("unsquashfs"));
    assert_eq!(c, [code::OS_RELEASE]);
    let t = offline_tree(&good_env());
    t.file(
        "/proc/self/mountinfo",
        "50 1 254:23 / /mnt/x rw,relatime - ext4 /dev/vdb7 rw\n",
    );
    let (c, r) = run(&t, offline_runner());
    assert_eq!(c, [code::MOUNTED], "{r}");
    assert!(r.contains("unmount it before dump --disk"), "{r}");
    // A disk with no ZimaOS partition is none of this module's.
    let t = Tree::new("scn-zimaos-none");
    let mut img = vec![0u8; 4096 * 512];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "11111111-0000-4000-8000-000000000000",
            parts: vec![(
                LINUX,
                "11111111-0000-4000-8000-000000000001",
                2048,
                4000,
                0,
                "data",
            )],
        },
    );
    t.file("/dev/vdb", &img);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let mut disks = offline_disks(&sys, "/dev/vdb");
    assert!(crate::zimaos::offline(&sys, &mut disks).is_none());
}
