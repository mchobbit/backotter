// ---- ZimaOS 1.8.1 (crate::zimaos, load::zimaos) -------------------------------

use super::{LINUX, arr, put, s, u};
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
/// Where dump's own read-only mounts of p7 and p8 go offline.
const OWN_OVERLAY: &str = "/run/bko-holt/zimaos-overlay";
const OWN_DATA: &str = "/run/bko-holt/zimaos-data";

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

/// An ext4 as the installer's mkfs.ext4 makes p7 and p8 (its own
/// mke2fs.conf: orphan_file, metadata_csum and metadata_csum_seed among
/// the rest), labelled LABEL with UUID, of 256 4 KiB blocks (the shrunk
/// partitions' 1 MiB).
fn ext4_zima(label: &str, uuid: &str) -> Vec<u8> {
    let mut img = crate::probe::ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20 | 0x1000,
        0x2 | 0x40 | 0x80 | 0x200 | 0x2000,
        0x1 | 0x2 | 0x400,
        label,
    );
    img[1024 + 4..1024 + 8].copy_from_slice(&256u32.to_le_bytes());
    let b: Vec<u8> = (0..16)
        .map(|i| u8::from_str_radix(&uuid.replace('-', "")[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    img[1024 + 104..1024 + 120].copy_from_slice(&b);
    img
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
    disk_on(env, more, 512, 40960 * 512, EXTENTS[7].1)
}

/// `disk` in SS-byte sectors (the same bytes at the same offsets, only the
/// GPT's numbers differ), BYTES long, p8 P8 512-byte sectors long.
fn disk_on(env: &str, more: bool, ss: u64, bytes: usize, p8: u64) -> Vec<u8> {
    let mut img = vec![0u8; bytes];
    let k = ss / 512;
    let mut parts: Vec<(&str, &str, u64, u64, u64, &str)> = (0..8)
        .map(|i| {
            let (a, n) = EXTENTS[i];
            let n = if i == 7 { p8 } else { n };
            (
                if i == 0 { ESP } else { LINUX },
                GUIDS[i],
                a / k,
                (a + n) / k - 1,
                0,
                NAMES[i],
            )
        })
        .collect();
    if more {
        parts.push((
            LINUX,
            "99999999-0000-4000-8000-000000000009",
            39744 / k,
            39872 / k - 1,
            0,
            "mine",
        ));
    }
    write_gpt(
        &mut img,
        usize::try_from(ss).unwrap(),
        &GptSpec {
            disk_guid: "2a2a0000-0000-4000-8000-00000000d15c",
            parts,
        },
    );
    put(&mut img, 2048, &boot_vfat(env));
    put(&mut img, 34816, &slot(128, 0x11));
    put(&mut img, 34944, &slot(256, 0x22));
    put(&mut img, 35648, &ext4_zima(NAMES[6], P7_UUID));
    put(&mut img, 37696, &ext4_zima(NAMES[7], P8_UUID));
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
pub(super) fn live_tree(more: bool) -> Tree {
    live_tree_on(more, 40960 * 512, EXTENTS[7].1)
}

/// `live_tree` on a disk of BYTES, its p8 P8 sectors long.
fn live_tree_on(more: bool, bytes: usize, p8: u64) -> Tree {
    let t = Tree::new("scn-zimaos");
    let img = disk_on(&good_env(), more, 512, bytes, p8);
    t.disk("vda", "254:0", &img, 512)
        .file("/sys/block/vda/device/model", "QEMU NVMe Ctrl");
    for (i, (a, n)) in EXTENTS.iter().enumerate() {
        let n = if i == 7 { &p8 } else { n };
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

/// The report of the tree, as `crate::dump_with` builds it, with the
/// refusal lib would make of it.
pub(super) fn live_run(t: &Tree) -> (Value, Option<String>) {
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
/// PARTUUIDs, the FAT's serial and label and p7's directories; `dump`
/// itself takes it (the supported-OS row, 1.8.x).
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
    assert_eq!(z.at(&["data", "log"]), Some(&Value::Bool(true)));
    assert_eq!(s(b, &["grubenv", "machine_id"]), MACHINE_ID);
    // A bug report's redaction takes MACHINE_ID out (grubenv's, and the
    // command line's systemd.machine_id=).
    no_machine_id_redacted(&v);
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
    // dump takes it (the supported-OS row), and refuses 1.9.
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let d = crate::dump(&sys).unwrap();
    assert_eq!(zz(&d).get("live"), Some(&Value::Bool(true)));
    let t = live_tree(false);
    t.file(
        "/etc/os-release",
        "NAME=ZimaOS\nID=zimaos\nVERSION_ID=1.9.0\nPRETTY_NAME=\"ZimaOS 1.9.0\"\n",
    );
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let e = crate::dump(&sys).unwrap_err();
    assert!(e.contains("supports ZimaOS 1.8 (1.8.x) only"), "{e}");
}

/// grubenv changed since another dump in this boot (slot A tried once
/// more): p1 is read through its own node, as it is now and as its raw
/// image is, not through the whole disk's, whose cache (vda here) the
/// mounted partitions have kept: load's check holds the two to each other.
#[test]
fn zimaos_live_reads_p1_as_it_is_now() {
    let t = live_tree(false);
    let now = boot_vfat(&good_env().replace("A_TRY=0", "A_TRY=1"));
    t.file("/dev/vda1", &now);
    let (v, refused) = live_run(&t);
    assert_eq!(refused, None, "{}", zz(&v).pretty());
    assert_eq!(s(zz(&v), &["boot", "grubenv", "vars", "A_TRY"]), "1");
    let p1 = &arr(&v, &["storage", "disks", "0", "partitions"])[0];
    assert_eq!(
        s(p1, &["raw_partition", "sha256"]),
        crate::bytes::sha256_hex(&now)
    );
}

/// Each live refusal, coded, saying why; the rest of the dump as it was,
/// but no raw partition marked (nor read for its SHA-256): zimaos::live's
/// refusals come before the marks, as offline's do.
#[test]
fn zimaos_live_refusals() {
    let edit = |t: &Tree, f: &str, from: &str, to: &str| {
        let x = std::fs::read_to_string(t.p(f)).unwrap();
        assert!(x.contains(from), "{f}: {from}");
        t.file(f, x.replace(from, to));
    };
    let unmarked = |v: &Value| {
        for p in arr(v, &["storage", "disks", "0", "partitions"]) {
            assert!(
                p.get("raw_partition").is_none_or(Value::is_null),
                "{}",
                p.pretty()
            );
        }
        assert!(
            !sources(v).iter().any(|(_, _, _, ty)| ty == "raw"),
            "{:?}",
            sources(v)
        );
        assert!(
            arr(zz(v), &["partitions"])
                .iter()
                .all(|p| p.get("raw") == Some(&Value::Bool(false)))
        );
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
    unmarked(&v);
    // Slot B's system mounted read-write.
    let t = live_tree(false);
    let mi = mountinfo("ro,relatime")
        + "40 20 254:5 / /mnt/b rw,relatime shared:20 - ext4 /dev/vda5 rw\n";
    t.file("/proc/self/mountinfo", mi);
    let (v, r) = live_run(&t);
    assert!(r.unwrap().contains("casaos-system1"));
    assert_eq!(codes(&v, "refusal_codes"), [code::MOUNTED]);
    unmarked(&v);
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
    unmarked(&v);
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
    unmarked(&v);
    // A ninth partition: not the installer's layout.
    let (v, r) = live_run(&live_tree(true));
    assert!(
        r.unwrap()
            .contains("other partitions besides the eight (vda9)")
    );
    assert_eq!(codes(&v, "refusal_codes"), [code::LAYOUT]);
    unmarked(&v);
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
    // p8 as dump's own read-only mount sees it: booted once, so .log.
    t.file(&format!("{OWN_DATA}/.log/casaos/x.log"), "x\n");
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
        .with("dumpe2fs -h /dev/vdb8", crate::rolog::samples::EXT_CLEAN)
        .with(&format!("mount -t ext4 -o {o} /dev/vdb8 {OWN_DATA}"), "")
        .with(&format!("umount {OWN_DATA}"), "")
}

/// Whole disk NAME of this machine in /sys/block, with IMG's bytes, as
/// the kernel partitioned it: its partitions (`NAME` SEP N) at EXTENTS
/// (first sector, sectors) in sysfs too.
fn host_disk(t: &Tree, name: &str, sep: &str, img: &[u8], extents: &[(u64, u64)]) {
    t.disk(name, "254:64", img, 512);
    for (i, (a, n)) in extents.iter().enumerate() {
        let k = u32::try_from(i).unwrap() + 1;
        t.partition(name, &format!("{name}{sep}{k}"), "254:65", k, *a, *n, img);
    }
}

/// The redacted text of dump V (a bug report's) has no MACHINE_ID, in any
/// case or form.
fn no_machine_id_redacted(v: &Value) {
    assert!(v.compact().contains(MACHINE_ID), "the dump has it");
    let (rv, _) = crate::redact::redact(v);
    let text = rv.pretty().to_ascii_lowercase();
    assert!(
        !text.contains(MACHINE_ID),
        "MACHINE_ID left in the redacted dump"
    );
    let dashed = format!(
        "{}-{}-{}-{}-{}",
        &MACHINE_ID[0..8],
        &MACHINE_ID[8..12],
        &MACHINE_ID[12..16],
        &MACHINE_ID[16..20],
        &MACHINE_ID[20..]
    );
    assert!(!text.contains(&dashed));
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
/// --disk` itself takes it (the supported-OS row) after its own checks.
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
    assert_eq!(zj.at(&["data", "log"]), Some(&Value::Bool(true)));
    assert_eq!(s(zj, &["data", "how"]), "read-only mount");
    no_machine_id_redacted(&v);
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
    // The whole of `dump --disk`: taken (the supported-OS row).
    let t = offline_tree(&good_env());
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let v = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-12T00:00:00Z")
        .unwrap();
    assert_eq!(zz(&v).get("live"), Some(&Value::Bool(false)));
}

/// Offline refusals: no os-release in the squashfs of the slot GRUB boots
/// next, or one that isn't ZimaOS's; a partition of the disk mounted
/// read-write on the rescue; the fixed PARTUUIDs on another disk of the
/// rescue system that dump --disk wasn't given.  A refused dump marks (and
/// hashes) no raw partition.  A grubenv that selects no slot is no refusal:
/// GRUB boots its first entry, slot A's normal boot (p3), warned.
#[test]
#[allow(clippy::many_single_char_names)]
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
        if !c.is_empty() {
            assert!(z.raw_sources.is_empty());
            for p in arr(&disks[0], &["partitions"]) {
                assert!(p.get("raw_partition").is_none_or(Value::is_null), "{c:?}");
            }
        }
        (c, z.refusals.join("; "))
    };
    for env in [
        "ORDER=A B\nA_OK=0\nA_TRY=0\nB_OK=0\nB_TRY=0\n",
        "ORDER=A B\nA_OK=0\nA_TRY=3\nB_OK=0\nB_TRY=0\n",
        "ORDER=\nA_OK=0\nB_OK=0\n",
    ] {
        let t = offline_tree(env);
        let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
        let mut disks = offline_disks(&sys, "/dev/vdb");
        let z = crate::zimaos::offline(&sys, &mut disks).unwrap();
        assert!(z.refusals.is_empty(), "{env:?}: {:?}", z.refusals);
        assert_eq!(s(&z.json, &["slot"]), "A");
        assert_eq!(
            s(&z.json, &["os_release_from"]),
            "/dev/vdb3 usr/lib/os-release"
        );
        let nb = z.json.at(&["boot", "grubenv", "next_boot"]).unwrap();
        assert_eq!(
            (
                s(nb, &["slot"]),
                nb.get("rescue"),
                nb.get("fallback"),
                s(nb, &["note"])
            ),
            (
                "A",
                Some(&Value::Bool(false)),
                Some(&Value::Bool(true)),
                crate::zimaos::FALLBACK_NOTE
            )
        );
        // (and machine_id: these grubenvs have none)
        assert_eq!(
            arr(&z.json, &["warning_codes"])[0],
            Value::from(code::NEXT_BOOT_FALLBACK)
        );
        assert!(!z.raw_sources.is_empty());
        assert_eq!(
            z.os.as_ref().and_then(|o| o.get("ID")),
            Some(crate::zimaos::OS_ID)
        );
    }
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
    // The slot's os-release is another system's: refused here, never
    // handed to check_supported as that system.
    let t = offline_tree(&good_env());
    let deb = offline_runner().with(
        "unsquashfs -cat /dev/vdb3 usr/lib/os-release",
        "NAME=Debian\nID=debian\nVERSION_ID=13\nPRETTY_NAME=\"Debian 13\"\n",
    );
    let (c, r) = run(&t, deb);
    assert_eq!(c, [code::OS_RELEASE], "{r}");
    assert!(r.contains("says ID=debian, not zimaos"), "{r}");
    let sys = Sys::new(
        t.root(),
        Box::new(offline_runner().with(
            "unsquashfs -cat /dev/vdb3 usr/lib/os-release",
            "NAME=Debian\nID=debian\nVERSION_ID=13\nPRETTY_NAME=\"Debian 13\"\n",
        )),
        true,
    );
    let e = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-12T00:00:00Z")
        .unwrap_err();
    assert!(e.contains("says ID=debian"), "{e}");
    // Another disk of the rescue system (vdz, not given to dump --disk)
    // with the fixed PARTUUIDs: by-partuuid may resolve to it.
    let t = offline_tree(&good_env());
    host_disk(&t, "vdz", "", &disk(&good_env(), false), &EXTENTS);
    let (c, r) = run(&t, offline_runner());
    assert_eq!(c, [code::DUPLICATE], "{r}");
    assert!(
        r.contains("/dev/vdz, a disk of this machine not given to dump --disk"),
        "{r}"
    );
    // ... and dump --disk's own disk, seen in /sys/block too, isn't one;
    // nor is a disk with other PARTUUIDs.
    let t = offline_tree(&good_env());
    let img = std::fs::read(t.p("/dev/vdb")).unwrap();
    host_disk(&t, "vdb", "", &img, &EXTENTS);
    let mut other = vec![0u8; 4096 * 512];
    write_gpt(
        &mut other,
        512,
        &GptSpec {
            disk_guid: "11111111-0000-4000-8000-000000000000",
            parts: vec![(
                LINUX,
                "11111111-0000-4000-8000-000000000001",
                2048,
                4000,
                0,
                "casaos-data",
            )],
        },
    );
    host_disk(&t, "sda", "", &other, &[(2048, 1953)]);
    let (c, r) = run(&t, offline_runner());
    assert!(c.is_empty(), "{r}");
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let (host, unread) = crate::zimaos::host_disks(&sys);
    let mut names: Vec<&str> = host.iter().map(|(n, _)| n.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        (names, unread),
        (vec!["sda", "vdb"], Vec::<(String, String)>::new())
    );
    // p8 never booted (no .log): said in boot.zimaos.data, load refuses it.
    let t = offline_tree(&good_env());
    std::fs::remove_dir_all(t.p(&format!("{OWN_DATA}/.log"))).unwrap();
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let mut disks = offline_disks(&sys, "/dev/vdb");
    let z = crate::zimaos::offline(&sys, &mut disks).unwrap();
    assert!(z.refusals.is_empty());
    assert_eq!(z.json.at(&["data", "log"]), Some(&Value::Bool(false)));
    // ... and the dump says so at its end, as a mark load refuses.
    assert_eq!(
        *arr(&z.json, &["warning_codes"]),
        vec![Value::from(code::DATA_NO_LOG)]
    );
    assert!(sys.restore_refused().is_some());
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

/// `dump --disk OTHER ZIMAOS`: `ZimaOS`'s backup is of its one disk, so
/// another given beside it is refused (named, and the way out said), never
/// left out without a word; `ZimaOS`'s disk alone still reads.
#[test]
fn zimaos_offline_refuses_another_given_disk() {
    let t = offline_tree(&good_env());
    let mut other = vec![0u8; 4096 * 512];
    write_gpt(
        &mut other,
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
    t.file("/dev/vdc", &other);
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let mut disks = offline_disks(&sys, "/dev/vdc");
    disks.extend(offline_disks(&sys, "/dev/vdb"));
    let z = crate::zimaos::offline(&sys, &mut disks).unwrap();
    let codes: Vec<&str> = arr(&z.json, &["refusal_codes"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(codes, [code::OTHER_DISK], "{:?}", z.refusals);
    let said = z.refusals.join("; ");
    assert!(
        said.contains("given /dev/vdc besides ZimaOS's disk /dev/vdb")
            && said.contains("dump the ZimaOS disk alone (bko-holt dump --disk /dev/vdb)"),
        "{said}"
    );
    // The whole dump refuses too, whichever order the disks are given in.
    for devs in [["/dev/vdc", "/dev/vdb"], ["/dev/vdb", "/dev/vdc"]] {
        let devs: Vec<String> = devs.iter().map(|d| (*d).to_string()).collect();
        let err = crate::other::offline::report(&sys, &devs, "2026-12-13T00:00:00Z").unwrap_err();
        assert!(err.contains("given /dev/vdc besides"), "{err}");
    }
    let alone =
        crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-13T00:00:00Z");
    assert!(alone.is_ok(), "{alone:?}");
}

/// The rescue system's other disks (review item 2): only those the kernel
/// partitioned count (a device-mapper device or a loop device without
/// partition scanning gets no PARTUUIDs; a partition-scanned loop does); a
/// multipath or md disk given to dump --disk has its paths and members
/// (`slaves`, all the way down) as itself; a disk whose open or read fails,
/// or that doesn't answer within the time limit, is warned of
/// (`host_disk_unread`), never waited on for ever.
#[test]
#[allow(clippy::many_single_char_names)]
fn zimaos_offline_host_disks() {
    use crate::zimaos::{host_disks, host_disks_with, offline_with, read_command};
    use std::time::{Duration, Instant};
    let zimg = disk(&good_env(), false);
    let run = |t: &Tree, host: Option<&crate::zimaos::HostDisks>| {
        let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
        let mut disks = offline_disks(&sys, "/dev/vdb");
        let z = match host {
            Some(h) => offline_with(&sys, &mut disks, h).unwrap(),
            None => crate::zimaos::offline(&sys, &mut disks).unwrap(),
        };
        let c = |k: &str| -> Vec<String> {
            arr(&z.json, &[k])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        };
        (
            c("refusal_codes"),
            c("warning_codes"),
            z.refusals.join("; "),
            sys.warnings().join("; "),
        )
    };
    let names = |t: &Tree| {
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let (h, u) = host_disks(&sys);
        let mut n: Vec<String> = h.into_iter().map(|(n, _)| n).collect();
        n.sort();
        (n, u)
    };
    // Not partitioned by the kernel: a device-mapper copy of the disk, a
    // loop device without -P, an empty drive.  Not read, not refused.
    let t = offline_tree(&good_env());
    t.disk("dm-3", "254:3", &zimg, 512);
    t.disk("loop0", "7:0", &zimg, 512);
    t.disk("sr0", "11:0", &[], 512);
    assert_eq!(names(&t), (vec![], vec![]));
    let (c, w, r, _) = run(&t, None);
    assert!(c.is_empty() && w.is_empty(), "{c:?} {w:?} {r}");
    // A partition-scanned loop device (loop1p1...) with the fixed
    // PARTUUIDs: by-partuuid may take it.
    host_disk(&t, "loop1", "p", &zimg, &EXTENTS);
    assert_eq!(names(&t).0, ["loop1"]);
    let (c, _, r, _) = run(&t, None);
    assert_eq!(c, [code::DUPLICATE], "{r}");
    assert!(r.contains("/dev/loop1, a disk of this machine"), "{r}");
    // Multipath: the given disk (vdb, as dm-0 would be) over two paths,
    // one of them below another dm device; each path partitioned and
    // carrying the same table.  The same disk: no refusal.
    let t = offline_tree(&good_env());
    host_disk(&t, "sdx", "", &zimg, &EXTENTS);
    host_disk(&t, "sdy", "", &zimg, &EXTENTS);
    assert_eq!(names(&t).0, ["sdx", "sdy"]);
    let (c, _, r, _) = run(&t, None);
    assert_eq!(c, [code::DUPLICATE, code::DUPLICATE], "{r}");
    assert!(r.contains("/dev/sdx") && r.contains("/dev/sdy"), "{r}");
    t.dir("/sys/block/vdb/slaves/sdx")
        .dir("/sys/block/vdb/slaves/dm-9")
        .dir("/sys/block/dm-9/slaves/sdy");
    let (c, w, r, _) = run(&t, None);
    assert!(c.is_empty() && w.is_empty(), "{c:?} {w:?} {r}");
    // Unread: a read that fell short (EIO), an open that failed, a read
    // that never answered, a reader that died; each said, none waited on
    // past the limit.  Each disk is read by a process of its own
    // (`read_command`: here this test binary); these stand in for it.
    let say = |text: &str| {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "printf '%s' \"$1\"", "sh", text]);
        c
    };
    let eio = "zimaos-read-gpt fault a read at byte 512 came back short (an I/O error)\nzimaos-read-gpt done\n";
    let short = |p: &std::path::Path, ss: u64| {
        if p.ends_with("sdq") {
            say(eio)
        } else {
            read_command(p, ss)
        }
    };
    let t = offline_tree(&good_env());
    host_disk(&t, "sdq", "", &zimg, &EXTENTS);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let h = host_disks_with(&sys, Duration::from_secs(10), &short);
    let (c, w, r, warned) = run(&t, Some(&h));
    assert!(c.is_empty(), "{r}");
    assert_eq!(w, [code::HOST_DISK_UNREAD]);
    assert!(
        warned.contains(
            "/dev/sdq couldn't be read (a read at byte 512 came back short (an I/O error))"
        ),
        "{warned}"
    );
    // ... unless it is a path of the given disk.
    t.dir("/sys/block/vdb/slaves/sdq");
    let (_, w, ..) = run(&t, Some(&h));
    assert!(w.is_empty(), "{w:?}");
    // The PARTUUIDs read (the primary GPT), a later read short (the
    // backup's): known, so no "isn't known" warning; its fixed PARTUUIDs
    // refused as any other disk's (review M4).
    let t = offline_tree(&good_env());
    host_disk(&t, "sdq", "", &zimg, &EXTENTS);
    let known = format!(
        "zimaos-read-gpt gpt primary {}\nzimaos-read-gpt fault a read at byte 9 came back short (an I/O error)\nzimaos-read-gpt done\n",
        GUIDS.join(" ")
    );
    let backup = |p: &std::path::Path, ss: u64| {
        if p.ends_with("sdq") {
            say(&known)
        } else {
            read_command(p, ss)
        }
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let h = host_disks_with(&sys, Duration::from_secs(10), &backup);
    assert!(h.1.is_empty(), "{:?}", h.1);
    let (c, w, r, _) = run(&t, Some(&h));
    assert_eq!(c, [code::DUPLICATE], "{r}");
    assert!(w.is_empty(), "{w:?}");
    // The primary GPT short, the PARTUUIDs the backup's (which may be
    // stale): looked at (refused here), and warned of all the same
    // (review M-a).
    let stale = format!(
        "zimaos-read-gpt gpt backup {}\nzimaos-read-gpt fault a read at byte 512 came back short (an I/O error)\nzimaos-read-gpt done\n",
        GUIDS.join(" ")
    );
    let backup = |p: &std::path::Path, ss: u64| {
        if p.ends_with("sdq") {
            say(&stale)
        } else {
            read_command(p, ss)
        }
    };
    let h = host_disks_with(&sys, Duration::from_secs(10), &backup);
    assert_eq!(h.1.len(), 1, "{:?}", h.1);
    let (c, w, r, warned) = run(&t, Some(&h));
    assert_eq!(c, [code::DUPLICATE], "{r}");
    assert_eq!(w, [code::HOST_DISK_UNREAD]);
    assert!(
        warned.contains("/dev/sdq couldn't be read (a read at byte 512 came back short (an I/O error); the PARTUUIDs looked at are its backup GPT's, which may be stale)"),
        "{warned}"
    );
    // The backup's PARTUUIDs, none of them the fixed ones: warned only.
    let none = "zimaos-read-gpt gpt backup\nzimaos-read-gpt fault a read at byte 512 came back short (an I/O error)\nzimaos-read-gpt done\n";
    let backup = |p: &std::path::Path, ss: u64| {
        if p.ends_with("sdq") {
            say(none)
        } else {
            read_command(p, ss)
        }
    };
    let h = host_disks_with(&sys, Duration::from_secs(10), &backup);
    let (c, w, r, _) = run(&t, Some(&h));
    assert!(c.is_empty(), "{r}");
    assert_eq!(w, [code::HOST_DISK_UNREAD]);
    // An answer far over a pipe's buffer: read as it comes (never a
    // reader blocked on a full pipe until it is killed), kept only up to
    // its first 64 KiB, so its `done` past that isn't seen (review M-c).
    let big = |p: &std::path::Path, ss: u64| {
        if p.ends_with("sdq") {
            let mut c = std::process::Command::new("sh");
            c.args([
                "-c",
                "i=0; while [ $i -lt 4096 ]; do printf '%0255d\\n' 0; i=$((i+1)); done; echo 'zimaos-read-gpt done'",
            ]);
            c
        } else {
            read_command(p, ss)
        }
    };
    let h = host_disks_with(&sys, Duration::from_secs(60), &big);
    assert_eq!(
        h.1,
        [(
            "sdq".to_string(),
            "its reader gave no answer (exit status: 0)".to_string()
        )]
    );
    // A read that never answers (killed after the limit, not waited on),
    // an open that fails, a reader that dies; the given disk's answer
    // canned, so none of them starts this test binary (no answer within
    // the limit is a matter of the sleep alone).
    let given = format!(
        "zimaos-read-gpt gpt primary {}\nzimaos-read-gpt done\n",
        GUIDS.join(" ")
    );
    let unopened = "zimaos-read-gpt fault it can't be opened (No such file or directory (os error 2))\nzimaos-read-gpt done\n";
    let hung = |p: &std::path::Path, _: u64| {
        if p.ends_with("sdh") {
            let mut c = std::process::Command::new("sh");
            c.args(["-c", "exec sleep 30"]);
            c
        } else if p.ends_with("sdd") {
            let mut c = std::process::Command::new("sh");
            c.args(["-c", "exit 3"]);
            c
        } else if p.ends_with("sdn") {
            say(unopened)
        } else {
            say(&given)
        }
    };
    let t = offline_tree(&good_env());
    host_disk(&t, "sdh", "", &zimg, &EXTENTS);
    host_disk(&t, "sdn", "", &zimg, &EXTENTS);
    host_disk(&t, "sdd", "", &zimg, &EXTENTS);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let start = Instant::now();
    let (host, mut unread) = host_disks_with(&sys, Duration::from_secs(3), &hung);
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
    assert!(host.iter().all(|(n, _)| n == "vdb"), "{host:?}");
    unread.sort();
    assert_eq!(unread.len(), 3, "{unread:?}");
    assert_eq!(
        (unread[0].0.as_str(), unread[0].1.as_str()),
        ("sdd", "its reader gave no answer (exit status: 3)")
    );
    assert_eq!(
        (unread[1].0.as_str(), unread[1].1.as_str()),
        ("sdh", "no answer to its reads within 3s")
    );
    assert!(
        unread[2].0 == "sdn" && unread[2].1.starts_with("it can't be opened ("),
        "{unread:?}"
    );
    let (c, w, _, warned) = run(&t, Some(&(host, unread)));
    assert!(c.is_empty());
    assert_eq!(w, [code::HOST_DISK_UNREAD; 3]);
    assert!(
        warned.contains("/dev/sdh couldn't be read (no answer"),
        "{warned}"
    );
}

/// A GRUB.CFG other than 1.8.1's (`GRUB_CFG_SHA256`): warned, since
/// next_boot follows 1.8.1's selection; backed up raw all the same.
#[test]
fn zimaos_grub_cfg_not_the_releases() {
    let t = offline_tree(&good_env());
    let cfg = GRUB_CFG_TEXT.as_bytes();
    let edited = GRUB_CFG_TEXT.replacen("set timeout=1", "set timeout=5", 1);
    for dev in ["/dev/vdb", "/dev/vdb1"] {
        let mut b = std::fs::read(t.p(dev)).unwrap();
        let at = b.windows(cfg.len()).position(|w| w == cfg).unwrap();
        b[at..at + cfg.len()].copy_from_slice(edited.as_bytes());
        t.file(dev, &b);
    }
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let mut disks = offline_disks(&sys, "/dev/vdb");
    let z = crate::zimaos::offline(&sys, &mut disks).unwrap();
    assert!(z.refusals.is_empty(), "{:?}", z.refusals);
    assert_eq!(
        arr(&z.json, &["warning_codes"]),
        &vec![Value::from(code::GRUB_CFG_UNKNOWN)]
    );
    let w = sys.warnings().join("\n");
    assert!(
        w.contains(&format!("not 1.8.1's ({})", crate::zimaos::GRUB_CFG_SHA256)),
        "{w}"
    );
    assert!(!z.raw_sources.is_empty());
}

// ---- load (load::zimaos) ------------------------------------------------------

/// load's plan of V onto vdb (the source's vda or vdb), with EXTRA.
fn plan_of(v: &Value, extra: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["/run/x/l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let src = s(v, &["storage", "disks", "0", "name"]).to_string();
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![(src, "vdc".into())],
            ..Mapping::default()
        },
    )
}

fn stage_text(b: &crate::load::commands::Built, st: crate::load::Stage) -> String {
    b.stage(st)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect()
}

/// The plan's commands of stage ST, comments left out.
fn run_lines(b: &crate::load::commands::Built, st: crate::load::Stage) -> String {
    stage_text(b, st)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A second disk: load refuses it unless it is left out, so the dump marks it
/// as refused with that option.
#[test]
fn zimaos_second_disk_is_marked_as_refused() {
    let t = live_tree(false);
    super::audit_r2bugreport::add_data_disk(&t, "/mnt/data");
    let (v, r) = live_run(&t);
    assert_eq!(r, None);
    let marks = arr(&v, &["restore_refused"]);
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert_eq!(s(&marks[0], &["accept"]), "--leave-out-disk");
    assert!(
        s(&marks[0], &["text"]).starts_with("ZimaOS: nothing of the backup's tree is on sdk (")
            && s(&marks[0], &["text"])
                .contains("refuses this layout unless given --leave-out-disk sdk;")
            && s(&marks[0], &["text"]).ends_with("dump again with --only-disk vda"),
        "{marks:?}"
    );
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    assert_eq!(l.leave_out_disks(&["sdk".into()]).problems, [""; 0]);
}

fn live_dump() -> Value {
    let (v, r) = live_run(&live_tree(false));
    assert_eq!(r, None);
    v
}

fn offline_dump(env: &str) -> Value {
    let t = offline_tree(env);
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let mut disks = offline_disks(&sys, "/dev/vdb");
    let z = crate::zimaos::offline(&sys, &mut disks).unwrap();
    crate::zimaos::report(
        &sys,
        &z,
        disks,
        (false, true),
        vec![],
        "2026-12-12T00:00:00Z",
    )
}

/// What every ZimaOS plan has, live or offline: the installer's GPT as the
/// dump has it, the raw partitions left alone by format and written byte
/// for byte with their SHA-256 checked, only the tree's ext4s made (their
/// UUIDs, labels and features the dump's), mounted where ZimaOS has them
/// with no `/` and no fstab (nothing at /mnt/boot), and a boot stage that
/// regenerates nothing: the check, the old "ZimaOS" entries deleted and
/// legacy-installer's made, the log on p8.
fn common_plan(v: &Value, raw: usize) {
    use crate::load::Stage;
    let b = plan_of(v, &["--repo", "/run/x/repo", "--snapshot", "latest"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let part = stage_text(&b, Stage::Partition).to_ascii_lowercase();
    for i in 0..8 {
        let (a, n) = EXTENTS[i];
        let ty = if i == 0 { ESP } else { LINUX };
        let line = format!(
            "/dev/vdc{} : start={a}, size={n}, type={ty}, uuid={}, name=\"{}\"",
            i + 1,
            GUIDS[i],
            NAMES[i]
        );
        assert!(part.contains(&line.to_ascii_lowercase()), "{line}\n{part}");
    }
    assert!(!part.contains("/dev/vdc9"), "{part}");
    let fmt = run_lines(&b, Stage::Format);
    for i in 0..8 {
        let dev = format!("/dev/vdc{}", i + 1);
        let made: Vec<&str> = fmt
            .lines()
            .filter(|l| l.starts_with("mk") && l.split_whitespace().any(|w| w == dev))
            .collect();
        if i < raw {
            assert!(made.is_empty(), "{dev} is raw: {made:?}");
        } else {
            let [l] = made.as_slice() else {
                panic!("{dev}: {fmt}")
            };
            let uuid = if i == 6 { P7_UUID } else { P8_UUID };
            assert!(
                l.contains(&format!("-U {uuid}")) && l.contains(&format!("-L {}", NAMES[i])),
                "{l}"
            );
            for f in ["orphan_file", "metadata_csum_seed", "metadata_csum"] {
                assert!(l.contains(f), "{f}: {l}");
            }
        }
    }
    let m = run_lines(&b, Stage::Mount);
    let mounts: Vec<&str> = m.lines().filter(|l| l.starts_with("mount ")).collect();
    let mut want =
        vec!["mount -t ext4 -o defaults /dev/vdc8 /mnt/bko-target/var/lib/casaos_data".to_string()];
    if raw == 6 {
        want.insert(
            0,
            "mount -t ext4 -o defaults /dev/vdc7 /mnt/bko-target/mnt/overlay".to_string(),
        );
    }
    assert_eq!(mounts, want, "{m}");
    let r = run_lines(&b, Stage::Restore);
    for i in 0..8 {
        let w = format!("raw-write --size {} ", EXTENTS[i].1 * 512);
        let dev = format!("/dev/vdc{}", i + 1);
        let wrote = r
            .lines()
            .any(|l| l.contains(&w) && l.contains(&raw_path(i)) && l.contains(&dev));
        assert_eq!(wrote, i < raw, "p{}: {r}", i + 1);
    }
    assert_eq!(
        r.contains("!/mnt/overlay/work_etc/**"),
        raw == 6,
        "work_etc: {r}"
    );
    let bt = stage_text(&b, Stage::Boot);
    let run = run_lines(&b, Stage::Boot);
    for no in [
        "chroot",
        "grub-install",
        "grub-mkconfig",
        "grub-editenv",
        "dracut",
        "mkinitcpio",
        "update-initramfs",
        "--rbind",
        "mkfs",
        "mount ",
    ] {
        assert!(!run.contains(no), "{no}: {bt}");
    }
    assert!(
        run.contains("zimaos-check /run/x/l.json /dev/vdc --nvram"),
        "{bt}"
    );
    assert!(
        bt.contains(&format!(
            "it reads about {})",
            crate::load::zimaos::about(EXTENTS[..raw].iter().map(|(_, n)| n * 512).sum())
        )) && !bt.contains("a line on stderr"),
        "{bt}"
    );
    let dedupe = run
        .find("efi-dedupe /dev/vdc 1 '\\EFI\\BOOT\\BOOTX64.EFI' --label ZimaOS")
        .unwrap_or_else(|| panic!("{bt}"));
    let create = run
        .find("efibootmgr --quiet --create --disk /dev/vdc --part 1 --label ZimaOS --loader '\\EFI\\BOOT\\BOOTX64.EFI'")
        .unwrap_or_else(|| panic!("{bt}"));
    assert!(dedupe < create);
    assert!(
        run.contains("log-copy /mnt/bko-target/var/lib/casaos_data /mnt/bko-target/var/lib/casaos_data/.bko-holt"),
        "{bt}"
    );
    assert!(!run.contains("upper_etc/"), "{bt}");
    // Without --repo, the restore says what to leave out by hand.
    let b = plan_of(v, &[]);
    let r = stage_text(&b, Stage::Restore);
    assert_eq!(
        r.contains("ZimaOS: leave out /mnt/overlay/work_etc/** too"),
        raw == 6,
        "{r}"
    );
    // --no-nvram: no entry, said; the check gives no entry's command.
    let b = plan_of(v, &["--no-nvram"]);
    assert!(!stage_text(&b, Stage::Boot).contains("efibootmgr"));
    let run = run_lines(&b, Stage::Boot);
    assert!(
        run.contains("zimaos-check /run/x/l.json /dev/vdc") && !run.contains("--nvram"),
        "{run}"
    );
    let b = plan_of(v, &["--removable"]);
    assert!(!run_lines(&b, Stage::Boot).contains("--nvram"));
    assert!(b.notes.iter().any(|n| n.contains("no NVRAM entry is made")));
    // Each backup source is load's: a raw image written, or a mount point.
    for src in arr(v, &["storage", "backup_sources"]) {
        let path = s(src, &["path"]);
        if s(src, &["fstype"]) == "raw" {
            continue; // the raw-writes above
        }
        assert!(
            want.iter()
                .any(|l| l.ends_with(&format!("/mnt/bko-target{path}"))),
            "{path}"
        );
    }
    // Redacted for a bug report, it still plans.
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
}

/// A live dump planned (docs/design/zimaos.md, plan items 4-5): p1-p6 raw,
/// p7 and p8 as files, work_etc restored empty; the gate is p7's upper_etc.
#[test]
fn zimaos_load_plan_live() {
    let v = live_dump();
    assert_eq!(
        crate::other::restored_marker(&v),
        crate::load::zimaos::MARKER_LIVE
    );
    common_plan(&v, 6);
    let b = plan_of(&v, &[]);
    assert!(
        b.notes.iter().any(|n| n.contains("builds /etc once more")),
        "{:?}",
        b.notes
    );
}

/// A dump --disk planned (decision 1): p1-p7 raw, only p8 as files; the
/// gate is p8's .log.
#[test]
fn zimaos_load_plan_offline() {
    let v = offline_dump(&good_env());
    assert_eq!(
        crate::other::restored_marker(&v),
        crate::load::zimaos::MARKER_OFFLINE
    );
    common_plan(&v, 7);
    let b = plan_of(&v, &[]);
    assert!(!b.notes.iter().any(|n| n.contains("builds /etc once more")));
}

/// Set PATH in V to X (a number or a string).
fn set(v: &mut Value, path: &[&str], x: Value) {
    let (last, up) = path.split_last().unwrap();
    let mut at = v;
    for k in up {
        at = match at {
            Value::Obj(o) => o.iter_mut().find(|(n, _)| n == k).map(|(_, x)| x).unwrap(),
            Value::Arr(a) => &mut a[k.parse::<usize>().unwrap()],
            _ => panic!("{k}"),
        };
    }
    match at {
        Value::Obj(o) => {
            if let Some(e) = o.iter_mut().find(|(n, _)| n == last) {
                e.1 = x;
            } else {
                o.push(((*last).to_string(), x));
            }
        }
        Value::Arr(a) => a[last.parse::<usize>().unwrap()] = x,
        _ => panic!("{last}"),
    }
}

fn problem<'a>(b: &'a crate::load::commands::Built, start: &str) -> &'a str {
    b.problems
        .iter()
        .find(|p| p.contains(start))
        .unwrap_or_else(|| panic!("{start}: {:?}", b.problems))
}

/// Every load refusal, each saying why.
#[test]
fn zimaos_load_refusals() {
    let v = live_dump();
    // --new-uuids.
    let b = plan_of(&v, &["--new-uuids"]);
    let p = problem(&b, "ZimaOS with --new-uuids isn't restored");
    assert!(p.contains("root=PARTUUID="), "{p}");
    // A dump that refused the system (/mnt/boot read-write).
    let t = live_tree(false);
    t.file("/proc/self/mountinfo", mountinfo("rw,relatime,sync"));
    let (rv, _) = live_run(&t);
    let b = plan_of(&rv, &[]);
    problem(&b, "the dump refused this system: ZimaOS: p1");
    // p3's size changed (an edited layout): raw and the table both say so.
    let mut e = v.clone();
    set(
        &mut e,
        &["storage", "disks", "0", "partitions", "2", "size_bytes"],
        Value::from(512u64 * 512),
    );
    set(
        &mut e,
        &["storage", "disks", "0", "partitions", "2", "sectors"],
        Value::from(512u64),
    );
    let ends = |e: &mut Value, n: &str| {
        let p = e.at_mut(&["storage", "disks", "0", "partitions", n]).unwrap();
        let end = p.get_u64("start_lba").unwrap() + p.get_u64("sectors").unwrap() - 1;
        p.put("end_lba", Value::from(end));
    };
    ends(&mut e, "2");
    let b = plan_of(&e, &[]);
    let p = problem(&b, "isn't the installer's as the dump has it");
    assert!(
        p.contains("casaos-system0 (p3) is 256 KiB in this plan, 128 KiB in the dump"),
        "{p}"
    );
    // p8's size changed: refused without a fit, taken with one; a moved
    // start never.
    let mut e = v.clone();
    for (k, x) in [("size_bytes", 1024u64 * 512), ("sectors", 1024)] {
        set(
            &mut e,
            &["storage", "disks", "0", "partitions", "7", k],
            Value::from(x),
        );
    }
    ends(&mut e, "7");
    let p = problem(
        &plan_of(&e, &[]),
        "isn't the installer's as the dump has it",
    )
    .to_string();
    assert!(p.contains("casaos-data (p8) is 512 KiB in this plan, 1 MiB in the dump (only --fit-largest or --fit changes it)"), "{p}");
    let b = plan_of(&e, &["--fit-largest", "10"]);
    assert!(
        !b.problems
            .iter()
            .any(|p| p.contains("isn't the installer's")),
        "{:?}",
        b.problems
    );
    let b = plan_of(&e, &["--fit", "vda=fill"]);
    assert!(
        !b.problems
            .iter()
            .any(|p| p.contains("isn't the installer's"))
    );
    let mut e = v.clone();
    set(
        &mut e,
        &["storage", "disks", "0", "partitions", "7", "start_lba"],
        Value::from(37760u64),
    );
    ends(&mut e, "7");
    let p = problem(
        &plan_of(&e, &["--fit-largest", "10"]),
        "isn't the installer's",
    )
    .to_string();
    assert!(
        p.contains(
            "casaos-data (p8) starts at byte 19333120 in this plan, at 19300352 in the dump"
        ),
        "{p}"
    );
    // A fixed PARTUUID or name not the installer's.
    let mut e = v.clone();
    set(
        &mut e,
        &["storage", "disks", "0", "partitions", "4", "partlabel"],
        Value::from("mine"),
    );
    let p = problem(&plan_of(&e, &[]), "isn't the installer's").to_string();
    assert!(p.contains("is named \"mine\""), "{p}");
    // Not UEFI.
    let mut e = v.clone();
    set(&mut e, &["firmware", "mode"], Value::from("bios"));
    set(&mut e, &["boot", "loader", "firmware"], Value::from("bios"));
    problem(&plan_of(&e, &[]), "ZimaOS boots by UEFI only");
    // p7 taken as files offline, or not raw live.
    let mut e = v.clone();
    set(
        &mut e,
        &["storage", "disks", "0", "partitions", "1", "raw_partition"],
        Value::Null,
    );
    problem(
        &plan_of(&e, &[]),
        "vda2 (casaos-kernel0) is not a raw partition in the dump",
    );
    // The gate's file: no upper_etc live; never booted offline.
    let mut e = v.clone();
    set(
        &mut e,
        &["boot", "zimaos", "overlay", "upper_etc"],
        Value::Bool(false),
    );
    problem(&plan_of(&e, &[]), "the dump didn't see p7's upper_etc");
    // Offline, the dump's record of p8's .log (boot.zimaos.data): none, or
    // not read, refused, so the gate always opens after a whole restore.
    let mut o = offline_dump(&good_env());
    set(
        &mut o,
        &["boot", "zimaos", "data", "log"],
        Value::Bool(false),
    );
    let p = problem(&plan_of(&o, &[]), "the dump saw no .log on p8").to_string();
    assert!(p.contains("var/lib/casaos_data/.log"), "{p}");
    set(
        &mut o,
        &["boot", "zimaos", "data", "read"],
        Value::Bool(false),
    );
    problem(&plan_of(&o, &[]), "the dump couldn't read p8");
    // An empty MACHINE_ID with .log there is no refusal (a first boot
    // follows, as it would have on the source).
    let o = offline_dump("ORDER=A B\nA_OK=1\nA_TRY=0\nB_OK=0\nB_TRY=0\nMACHINE_ID=\n");
    let b = plan_of(&o, &[]);
    assert!(
        !b.problems.iter().any(|p| p.contains(".log")),
        "{:?}",
        b.problems
    );
    // --reformat: refused for ZimaOS as for every system with its own tree.
    let r = crate::load::reformat::work_out(
        &v,
        &[("/var/lib/casaos_data".to_string(), "xfs".to_string())],
    );
    assert!(
        r.problems
            .iter()
            .any(|p| p.contains("--reformat isn't built for ZimaOS")),
        "{:?}",
        r.problems
    );
}

/// Dumps with a second disk (sdk, a NAS's data disk: an ext4 on an MBR), each
/// with the dump that has `ZimaOS`'s disk alone: live, sdk mounted or not, and
/// `dump --disk`, which refuses a second one
/// (`zimaos_offline_refuses_another_given_disk`), so there it's put in by hand.
fn with_data_disk() -> [(&'static str, Value, Value); 3] {
    let t = live_tree(false);
    super::audit_r2bugreport::add_data_disk(&t, "/media/data");
    let (mounted, r) = live_run(&t);
    assert_eq!(r, None, "{}", zz(&mounted).pretty());
    t.file("/proc/self/mountinfo", mountinfo("ro,relatime"));
    let (idle, r) = live_run(&t);
    assert_eq!(r, None, "{}", zz(&idle).pretty());
    let live = live_dump();
    let alone = offline_dump(&good_env());
    let mut offline = alone.clone();
    let Some(Value::Arr(disks)) = offline.at_mut(&["storage", "disks"]) else {
        panic!("disks")
    };
    disks.extend(
        arr(&idle, &["storage", "disks"])
            .iter()
            .filter(|d| s(d, &["name"]) == "sdk")
            .cloned(),
    );
    [
        ("live, mounted", mounted, live.clone()),
        ("live, not mounted", idle, live),
        ("offline", offline, alone),
    ]
}

/// The plan's problems about a disk the backup doesn't have, coded.
fn other_disks(b: &crate::load::commands::Built) -> Vec<crate::load::codes::Problem> {
    let mut p = b.coded_problems().0;
    p.retain(|p| p.code == crate::load::codes::ProblemCode::DiskNotInBackup);
    p
}

/// Whether the plan says that a filesystem comes back empty (`not_restored`).
fn says_empty(b: &crate::load::commands::Built) -> bool {
    use crate::load::codes::NoteCode;
    b.coded_notes()
        .iter()
        .any(|n| n.code == NoteCode::NotRestored)
}

/// Another disk in the dump (docs/design/zimaos.md, M8), whose files aren't in
/// the backup: one problem, coded as every such system's (load/unbacked.rs).
/// --leave-out-disk leaves it out: the plan is then that of a dump without it.
#[test]
fn zimaos_load_other_disk() {
    for (what, v, alone) in with_data_disk() {
        let system = s(zz(&v), &["partitions", "0", "device"]).trim_end_matches('1');
        let b = super::audit_r2bugreport::planned_on(&v, system);
        let p = other_disks(&b);
        assert!(
            b.problems.len() == 1
                && p.len() == 1
                && p[0].field("disks") == Some(&Value::Arr(vec!["sdk".into()]))
                && p[0].field("system") == Some(&Value::Arr(vec![system.into()]))
                && p[0].str_field("os") == Some("ZimaOS")
                && p[0]
                    .text
                    .contains("aren't in the backup (the eight ZimaOS partitions only)"),
            "{what}: {:?}",
            b.coded_problems()
        );
        // And its filesystem is said to come back empty.
        assert!(says_empty(&b), "{what}: {:?}", b.notes);
        let l = crate::load::layout::Layout::from_json(v).unwrap();
        let left = l.leave_out_disks(&["sdk".to_string()]);
        assert!(left.problems.is_empty(), "{what}: {:?}", left.problems);
        for extra in [&[][..], &["--repo", "/run/x/repo", "--snapshot", "latest"]] {
            let (b, plain) = (plan_of(&left.layout.v, extra), plan_of(&alone, extra));
            assert!(
                b.problems.is_empty() && !says_empty(&b),
                "{what}: {:?} {:?}",
                b.problems,
                b.notes
            );
            assert_eq!(
                (&b.problems, &b.notes, &b.stages),
                (&plain.problems, &plain.notes, &plain.stages),
                "{what}"
            );
        }
    }
}

/// A data disk with what load can't make on itself, or what it can, over what
/// is left of an older table, in use or not: --leave-out-disk leaves it out,
/// and the plan is that of a dump without it (join review, finding 2).  So it
/// does one with the label of a pool that isn't imported, over a GPT's remains.
/// (Under a protective MBR alone the dump has the label, and load leaves no
/// such disk out: `zimaos_a_pools_disk`.)
#[test]
fn zimaos_data_disk_over_an_older_table() {
    use super::wholeitself::{all_over, lost};
    let erofs = crate::probe::misc::sample::erofs(2048, 12, "e");
    let ext4 = super::audit_probe::ext4(0x33, "share");
    let pool = super::wholeitself::vdev(vec![0u8; super::wholeitself::SIZE]);
    let alone = plan_of(&live_dump(), &[]);
    for (kind, fs) in [("erofs", erofs), ("ext4", ext4), ("zfs", pool)] {
        let mut imgs = vec![all_over(&fs, 0), all_over(&fs, 1)];
        if kind != "zfs" {
            imgs.push(lost(512, &fs));
        }
        for img in imgs {
            for mounted in [false, true] {
                let t = live_tree(false);
                t.disk("sdk", "8:160", &img, 512);
                if mounted && kind != "zfs" {
                    let at = format!("90 1 8:160 / /media/data rw - {kind} /dev/sdk rw\n");
                    t.file("/proc/self/mountinfo", mountinfo("ro,relatime") + &at);
                }
                let (v, r) = live_run(&t);
                assert_eq!(r, None, "{kind}");
                let b = super::audit_r2bugreport::planned_on(&v, "vda");
                assert_eq!(other_disks(&b).len(), 1, "{kind}: {:?}", b.problems);
                let l = crate::load::layout::Layout::from_json(v).unwrap();
                let left = l.leave_out_disks(&["sdk".to_string()]);
                assert_eq!(left.problems, [""; 0], "{kind}");
                let b = plan_of(&left.layout.v, &[]);
                assert_eq!(
                    (&b.problems, &b.notes, &b.stages),
                    (&alone.problems, &alone.notes, &alone.stages),
                    "{kind}, mounted: {mounted}"
                );
            }
        }
    }
}

/// The dump of T, a `ZimaOS`, where ZPOOL answers of the pools.
fn pool_dump(t: &Tree, zpool: FakeRunner) -> Value {
    t.file("/sys/module/zfs/version", "2.4.4\n");
    let sys = Sys::new(t.root(), Box::new(zpool), true);
    let os = crate::osrel::read(&sys);
    crate::report::build(&sys, os.as_ref(), "2026-12-12T00:00:00Z")
}

/// The option that dump V's mark names for the disks none of the tree is on.
fn marked(v: &Value) -> Option<String> {
    let marks = super::refusals(v);
    let of = |m: &&(String, Option<String>)| m.0.contains("nothing of the backup's tree is on");
    let (said, accept) = marks.iter().find(of).expect("a mark");
    assert_eq!(said.contains("--leave-out-disk"), accept.is_some(), "{said}");
    accept.clone()
}

/// The dump V without DISKS (`--leave-out-disk`): load's plan of it is that of a
/// dump that never had them, and the notes say of the pool tank, on ON, that it
/// isn't made.
fn left_out_with_tank(what: &str, v: &Value, disks: &[&str], on: &str) {
    let l = crate::load::layout::Layout::from_json(v.clone()).unwrap();
    let names: Vec<String> = disks.iter().map(ToString::to_string).collect();
    let left = l.leave_out_disks(&names);
    assert_eq!(left.problems, [""; 0], "{what}");
    let tank = format!("the ZFS pool tank (on {on}) isn't made either");
    let said = left.notes.iter().filter(|n| n.contains(&tank)).count();
    assert_eq!(said, 1, "{what}: {:?}", left.notes);
    let (b, alone) = (plan_of(&left.layout.v, &[]), plan_of(&live_dump(), &[]));
    assert_eq!(
        (&b.problems, &b.notes, &b.stages),
        (&alone.problems, &alone.notes, &alone.stages),
        "{what}"
    );
}

/// A pool in use on a data disk over what is left of an older GPT: the disk
/// has its table in the dump, as it had, and dump says what is on it.
/// --leave-out-disk leaves it out, and the pool with it.
#[test]
fn zimaos_a_pool_in_use_over_an_older_table() {
    use super::wholeitself::{SIZE, all_over, tank, vdev};
    let id = "/dev/disk/by-id/ata-DATA";
    for (parts, path) in [(0, "/dev/sdk"), (1, "/dev/sdk"), (0, id)] {
        let img = all_over(&vdev(vec![0u8; SIZE]), parts);
        let dump = || {
            let t = live_tree(false);
            t.disk("sdk", "8:160", &img, 512)
                .file("/run/udev/data/b8:160", "S:disk/by-id/ata-DATA\n")
                .symlink(id, "../../sdk");
            let at = "90 1 0:60 / /media/srv rw - zfs tank/srv rw\n";
            t.file("/proc/self/mountinfo", mountinfo("ro,relatime") + at);
            pool_dump(&t, tank(path))
        };
        let (v, old) = (dump(), crate::wholedisk::as_before::dumps(dump));
        assert_eq!(super::refusals(&v), super::refusals(&old), "{parts}");
        let said =
            "sdk: zfs_member is on the disk itself (in use by the ZFS pool tank), over a GPT";
        let w = super::warning_texts(&v);
        assert!(w.iter().any(|w| w.starts_with(said)), "{parts}: {w:?}");
        assert_eq!(marked(&v).as_deref(), Some("--leave-out-disk"));
        let b = super::audit_r2bugreport::planned_on(&v, "vda");
        assert_eq!(other_disks(&b).len(), 1, "{parts}: {:?}", b.problems);
        left_out_with_tank(path, &v, &["sdk"], "sdk, mounted at /media/srv");
    }
}

/// A pool on two data disks, or with a cache on another: --leave-out-disk leaves
/// it out with both, and refuses one alone, whose pool it would break.  Nor does
/// dump's mark name the option for a pool that is on the system's disk too, or
/// on what load doesn't know.
#[test]
fn zimaos_a_pool_on_several_disks() {
    use super::wholeitself::{SIZE, all_over, tank_on, vdev};
    let (k, l, own) = ("/dev/sdk", "/dev/sdl", "/dev/vda9");
    let img = all_over(&vdev(vec![0u8; SIZE]), 0);
    let dump = |more: bool, zpool: FakeRunner| {
        let t = live_tree(more);
        t.disk("sdk", "8:160", &img, 512)
            .disk("sdl", "8:176", &img, 512);
        pool_dump(&t, zpool)
    };
    for (what, zpool) in [
        ("a mirror", tank_on(&[k, l], &[])),
        ("a cache", tank_on(&[k], &[l])),
    ] {
        let v = dump(false, zpool);
        assert_eq!(marked(&v).as_deref(), Some("--leave-out-disk"), "{what}");
        left_out_with_tank(what, &v, &["sdk", "sdl"], "sdk, sdl");
        let l = crate::load::layout::Layout::from_json(v).unwrap();
        for (one, other) in [("sdk", "sdl"), ("sdl", "sdk")] {
            let left = l.leave_out_disks(&[one.to_string()]);
            let said = format!("tank is on kept and left-out disks (it is on {other} too); bko-holt load can't do half of it; give --leave-out-disk {other} too");
            assert!(
                left.problems.len() == 1 && left.problems[0].contains(&said),
                "{what}: {:?}",
                left.problems
            );
        }
    }
    for (what, zpool) in [
        ("the system's disk", tank_on(&[k, own], &[])),
        ("a cache on the system's disk", tank_on(&[k], &[own])),
        ("a file", tank_on(&[k, "/DATA/half.img"], &[])),
    ] {
        assert_eq!(marked(&dump(true, zpool)), None, "{what}");
    }
}

/// A pool in a LUKS container on a data disk, with an older table under it or
/// none: imported, with a mounted volume of its own, or not.  It is left out with
/// the disk.
#[test]
fn zimaos_a_pool_in_luks() {
    use super::wholeitself::{SIZE, all_over, roomy, tank, vdev};
    let id = "4f3a0b1c-0000-4000-8000-000000000001";
    let luks = crate::probe::luks::sample::luks2(id, "");
    let mut bare = vec![0u8; SIZE];
    bare[..luks.len()].copy_from_slice(&luks);
    let none = || {
        FakeRunner::default()
            .with("zpool list -H -o name", "")
            .with("zpool list -H -o name,altroot", "")
            .with("zpool status -P", "no pools available\n")
    };
    for img in [bare, all_over(&luks, 0), all_over(&luks, 1)] {
        for imported in [true, false] {
            let t = live_tree(false);
            t.disk("sdk", "8:160", &img, 512)
                .disk("dm-0", "253:0", &vdev(vec![0u8; SIZE]), 512)
                .file("/sys/block/dm-0/dm/name", "data\n")
                .file(
                    "/sys/block/dm-0/dm/uuid",
                    format!("CRYPT-LUKS2-{}-data\n", id.replace('-', "")),
                )
                .file("/sys/block/dm-0/slaves/sdk", "")
                .file("/sys/block/sdk/holders/dm-0", "")
                .symlink("/dev/mapper/data", "../dm-0");
            roomy(&t, &["sdk", "dm-0"]);
            let zpool = if imported {
                let vm = super::audit_probe::ext4(0x34, "vm");
                t.disk("zd0", "230:0", &vm, 512)
                    .file("/run/udev/data/b230:0", "S:zvol/tank/vm\n")
                    .symlink("/dev/zvol/tank/vm", "../../zd0");
                roomy(&t, &["zd0"]);
                let at = "90 1 230:0 / /media/vm rw - ext4 /dev/zd0 rw\n";
                t.file("/proc/self/mountinfo", mountinfo("ro,relatime") + at);
                tank("/dev/mapper/data")
            } else {
                none()
            };
            let v = pool_dump(&t, zpool);
            let what = format!("imported: {imported}");
            assert_eq!(marked(&v).as_deref(), Some("--leave-out-disk"), "{what}");
            left_out_with_tank(&what, &v, &["sdk"], "dm-0");
        }
    }
}

/// A data disk that is a pool's, with no table: dump's mark names the option
/// that leaves it out, as for any other data disk, and load takes that.
#[test]
fn zimaos_a_pools_disk() {
    use super::wholeitself::{SIZE, vdev};
    let t = live_tree(false);
    t.disk("sdk", "8:160", &vdev(vec![0u8; SIZE]), 512);
    let v = live_run(&t).0;
    left_out_with_tank("whole", &v, &["sdk"], "sdk");
    let plain = live_tree(false);
    super::audit_r2bugreport::add_data_disk(&plain, "/media/data");
    let end =
        "refuses this layout unless given --leave-out-disk sdk; or dump again with --only-disk vda";
    for v in [v, live_run(&plain).0] {
        assert_eq!(marked(&v).as_deref(), Some("--leave-out-disk"));
        let marks = super::refusals(&v);
        assert!(marks.iter().any(|m| m.0.ends_with(end)), "{marks:?}");
    }
}

/// A data disk with LVM: vg0's `root` is a mounted ext4, and its `swap_1`,
/// which holds nothing known, a raw volume: one of the backup's sources.  The
/// disk is refused all the same, and can be left out.
#[test]
fn zimaos_other_disk_with_a_raw_lv() {
    let t = live_tree(false);
    let pv = crate::probe::lvm::sample::pv(512, 1 << 20);
    t.disk("sdk", "8:160", &pv, 512);
    for (i, lv, id, img) in [
        (0, "root", "r00t00", super::audit_probe::ext4(0x33, "share")),
        (1, "swap_1", "sw4p00", vec![0; super::MIB]),
    ] {
        let dm = format!("dm-{i}");
        let uuid = format!("LVM-Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv{id}aaaabbbbccccddddeeeeffffff\n");
        t.disk(&dm, &format!("253:{i}"), &img, 512)
            .file(&format!("/sys/block/{dm}/dm/name"), format!("vg0-{lv}\n"))
            .file(&format!("/sys/block/{dm}/dm/uuid"), uuid)
            .file(&format!("/sys/block/{dm}/slaves/sdk"), "")
            .file(&format!("/sys/block/sdk/holders/{dm}"), "");
    }
    let share = "90 1 253:0 / /media/share rw,relatime - ext4 /dev/mapper/vg0-root rw\n";
    t.file("/proc/self/mountinfo", mountinfo("ro,relatime") + share);
    let (v, _) = live_run(&t);
    let raw = "/.bko-holt/raw/vg0/swap_1.img";
    assert!(sources(&v).iter().any(|x| x.0 == raw), "{:?}", sources(&v));
    let b = super::audit_r2bugreport::planned_on(&v, "vda");
    let p = other_disks(&b);
    assert!(
        p.len() == 1 && p[0].field("disks") == Some(&Value::Arr(vec!["sdk".into()])),
        "{:?} {:?}",
        b.problems,
        b.notes
    );
    let left = crate::load::layout::Layout::from_json(v)
        .unwrap()
        .leave_out_disks(&["sdk".to_string()]);
    assert!(left.problems.is_empty(), "{:?}", left.problems);
    let b = plan_of(&left.layout.v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// `ZimaOS`'s disk is the one with p1, also in a layout without the backup's
/// sources.  The other disk is refused all the same, and it alone can be left
/// out.
#[test]
fn zimaos_other_disk_whatever_the_sources() {
    let t = live_tree(false);
    super::audit_r2bugreport::add_data_disk(&t, "/media/data");
    let (v, _) = live_run(&t);
    for (what, sources) in [("missing", Value::Null), ("none", Value::Arr(Vec::new()))] {
        let mut e = v.clone();
        set(&mut e, &["storage", "backup_sources"], sources);
        let b = super::audit_r2bugreport::planned_on(&e, "vda");
        let p = other_disks(&b);
        assert!(
            p.len() == 1
                && p[0].field("disks") == Some(&Value::Arr(vec!["sdk".into()]))
                && p[0].field("system") == Some(&Value::Arr(vec!["vda".into()])),
            "{what}: {:?}",
            b.coded_problems()
        );
        let l = crate::load::layout::Layout::from_json(e).unwrap();
        let left = |d: &str| l.leave_out_disks(&[d.to_string()]);
        assert_eq!(left("sdk").problems, Vec::<String>::new(), "{what}");
        assert_eq!(left("sdk").layout.disks.len(), 1, "{what}");
        assert_eq!(left("vda").problems.len(), 1, "{what}");
        assert_eq!(left("vda").layout.disks.len(), 2, "{what}");
    }
    // A dump that refused the layout before it named a p1 (two disks have
    // ZimaOS's PARTUUIDs): refused for that, and the plan says of no disk or
    // filesystem that it isn't in the backup.
    let t = live_tree(false);
    host_disk(&t, "vdz", "", &disk(&good_env(), false), &EXTENTS);
    let (v, _) = live_run(&t);
    assert_eq!(codes(&v, "refusal_codes"), [code::DUPLICATE]);
    let b = plan_of(&v, &[]);
    problem(&b, "the plan has no disk holding the dump's p1");
    assert!(
        other_disks(&b).is_empty() && !says_empty(&b),
        "{:?} {:?}",
        b.problems,
        b.notes
    );
}

/// The whole command line with a second disk in the dump, on a machine with a
/// blank target for each: without --leave-out-disk exit 4, naming it; with it
/// exit 0, one target, and nothing printed names the other target or a
/// partition of the disk left out.  `ZimaOS`'s own disk can't be left out.
#[test]
fn zimaos_leave_out_disk() {
    use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS, Parsed, layout::Layout, target};
    let t = Tree::new("scn-zimaos-leave-out");
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let blank = vec![0u8; 72 * super::MIB];
    t.disk("vdc", "253:32", &blank, 512)
        .disk("vdd", "253:48", &blank, 512);
    // The rescue's tools, so that nothing else is a plan problem.
    for p in [
        "wipefs",
        "dd",
        "sh",
        "udevadm",
        "sfdisk",
        "mke2fs",
        "tune2fs",
        "mkdir",
        "mount",
        "efibootmgr",
        "bash",
        "umount",
    ] {
        t.file(&format!("/usr/sbin/{p}"), "");
    }
    t.bko_holt();
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    for (what, v, _) in with_data_disk() {
        let system = s(zz(&v), &["partitions", "0", "device"]).trim_end_matches('1');
        let map = format!("{system}=vdc");
        let opts = |a: &[&str]| {
            let mut x = vec!["l.json".to_string(), "--map".to_string(), map.clone()];
            x.extend(a.iter().map(ToString::to_string));
            let Ok(Parsed::Run(o)) = crate::load::parse_args(&x) else {
                panic!("{x:?}")
            };
            o
        };
        let text = v.pretty();
        let run = |a: &[&str]| crate::load::run(&opts(a), &text, &sys);
        // --commit: refused before anything is written.
        for commit in [&[][..], &["--through", "mount", "--commit"]] {
            let (code, out, err) = run(&[&["--map", "sdk=vdd"], commit].concat());
            assert!(
                code == EXIT_PLAN_PROBLEMS
                    && format!("{out}{err}").contains("give load --leave-out-disk sdk; or dump"),
                "{what}: {code} {out}{err}"
            );
        }
        let (code, out, err) = run(&["--leave-out-disk", "sdk"]);
        assert!(
            code == EXIT_OK
                && !out.contains("# Problems")
                && out.contains("--leave-out-disk: source disk sdk (")
                && out.contains("/dev/vdc8"),
            "{what}: {code} {out}{err}"
        );
        for no in ["vdd", "sdk1"] {
            assert!(!out.contains(no), "{what}: {no}: {out}");
        }
        // Its own disk named too: refused, not passed by.
        let (code, out, err) = run(&["--leave-out-disk", "sdk", "--leave-out-disk", system]);
        let why = format!("--leave-out-disk {system}: it holds ZimaOS's backup tree (");
        assert!(
            code == EXIT_PLAN_PROBLEMS && format!("{out}{err}").contains(&why),
            "{what}: {code} {out}{err}"
        );
        let l = Layout::from_json(v.clone()).unwrap();
        let p = target::prepare(&l, &opts(&["--leave-out-disk", "sdk"]), &sys);
        assert_eq!(p.mapping.pairs, [(system.to_string(), "vdc".to_string())]);
    }
}

/// The data disk left out, encrypted with a TPM's enrolment and recognised here
/// by its serial: the plan's `tokens` don't have the enrolment, which stays as
/// it is, and report-bug's pairs don't have the disk, which load would refuse
/// (`--map` of a disk left out).
#[test]
fn zimaos_left_out_disk_has_no_enrolment_and_no_pair() {
    use crate::load::Parsed;
    let t = Tree::new("scn-zimaos-left-out-luks");
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let blank = vec![0u8; 72 * super::MIB];
    t.disk("vdc", "253:32", &blank, 512)
        .disk("vdd", "253:48", &blank, 512);
    t.file("/sys/block/vdd/device/model", "NAS DISK\n")
        .file("/sys/block/vdd/device/serial", "NAS-77\n");
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    for (what, mut v, _) in with_data_disk() {
        let system = s(zz(&v), &["partitions", "0", "device"]).trim_end_matches('1').to_string();
        let Some(Value::Arr(disks)) = v.at_mut(&["storage", "disks"]) else {
            panic!("disks")
        };
        let sdk = disks.iter_mut().find(|d| s(d, &["name"]) == "sdk").unwrap();
        sdk.put("model", "NAS DISK");
        sdk.put("serial", "NAS-77");
        let luks = r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "a1a1a1a1-0000-4000-8000-000000000002", "label": null, "version": "2", "tokens": [{"type": "systemd-tpm2"}]}"#;
        *sdk.at_mut(&["partitions", "0", "content"]).unwrap() = crate::json::parse(luks).unwrap();
        let text = v.pretty();
        let opts = |a: &[&str]| {
            let map = format!("{system}=vdc");
            let x: Vec<String> = ["l.json", "--map", &map].iter().chain(a).map(ToString::to_string).collect();
            let Ok(Parsed::Run(o)) = crate::load::parse_args(&x) else {
                panic!("{x:?}")
            };
            o
        };
        let tokens = |a: &[&str]| {
            let (_, out, _) = crate::load::run(&opts(a), &text, &sys);
            arr(&crate::json::parse(&out).unwrap(), &["tokens"]).len()
        };
        assert_eq!(tokens(&["--json"]), 1, "{what}");
        assert_eq!(tokens(&["--json", "--leave-out-disk", "sdk"]), 0, "{what}");
        let pairs = |a: &[&str]| {
            let mut p = crate::load::disk_pairs(&opts(a), &text, &sys).0;
            p.sort();
            p
        };
        let own = (system.clone(), "vdc".to_string());
        assert_eq!(pairs(&[]), [("sdk".into(), "vdd".into()), own.clone()], "{what}");
        assert_eq!(pairs(&["--leave-out-disk", "sdk"]), [own], "{what}");
    }
}

/// A NAS has several data disks, and a bay may hold a blank one: one problem
/// names all those in use, since bko-rescue and bko-stick-restore read only
/// the first such problem; with them left out the plan is that of a dump
/// without them.  With one of two left out the other is still refused.  A
/// blank disk needs no target and is no problem.
#[test]
fn zimaos_several_data_disks() {
    let t = live_tree(false);
    super::audit_r2bugreport::add_data_disk(&t, "/media/data");
    let more = super::audit_probe::ext4(0x44, "more");
    t.disk("vdx", "254:32", &more, 512)
        .disk("vdy", "254:48", &[0; 4096], 512);
    let (v, _) = live_run(&t);
    let p = other_disks(&super::audit_r2bugreport::planned_on(&v, "vda"));
    assert!(
        p.len() == 1
            && p[0].field("disks") == Some(&Value::Arr(vec!["sdk".into(), "vdx".into()]))
            && p[0].field("system") == Some(&Value::Arr(vec!["vda".into()]))
            && p[0].text.contains(
                "give load --leave-out-disk sdk --leave-out-disk vdx; or dump again with --only-disk vda"
            ),
        "{p:?}"
    );
    let layout = crate::load::layout::Layout::from_json(v).unwrap();
    let left = layout.leave_out_disks(&["sdk".to_string(), "vdx".to_string()]);
    assert!(left.problems.is_empty(), "{:?}", left.problems);
    let (b, plain) = (plan_of(&left.layout.v, &[]), plan_of(&live_dump(), &[]));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!((&b.notes, &b.stages), (&plain.notes, &plain.stages));
    let left = layout.leave_out_disks(&["sdk".to_string()]);
    let p = other_disks(&plan_of(&left.layout.v, &[]));
    assert!(
        p.len() == 1 && p[0].field("disks") == Some(&Value::Arr(vec!["vdx".into()])),
        "{p:?}"
    );
}

/// A data disk with an erofs on the whole of it, under the protective MBR that
/// a GPT left, a table load can't make: both problems about it name
/// --leave-out-disk, and neither sends to a shell, since bko-rescue and
/// bko-stick-restore offer it (`disk_not_in_backup`).  (Of a FAT on the whole
/// disk there is one problem alone: load makes that.)
#[test]
fn zimaos_leave_out_a_table_load_cant_make() {
    let t = live_tree(false);
    let mut img = vec![0u8; 8 * super::MIB];
    let fs = crate::probe::misc::sample::erofs(2048, 12, "e");
    img[..fs.len()].copy_from_slice(&fs);
    crate::parttable::build::mbr_entry(&mut img[..512], 0, 0, 0xee, 1, 16383);
    t.disk("sdk", "8:160", &img, 512);
    let (v, _) = live_run(&t);
    let b = super::audit_r2bugreport::planned_on(&v, "vda");
    assert_eq!(other_disks(&b).len(), 1, "{:?}", b.problems);
    let p = problem(&b, "load can't make such a table");
    assert!(
        p.contains("give load --leave-out-disk sdk to restore without that disk")
            && !p.contains("in a shell"),
        "{p}"
    );
}

/// `bko-holt zimaos-check`: the source's own disk passes as its restore;
/// a changed MACHINE_ID, GRUB.CFG, partition name or p3 size each fails,
/// said, and so does a raw partition whose bytes aren't the dump's (a
/// restore whose raw write broke off); the boot stage runs it bare, before
/// the NVRAM entry, so any of these fails the stage there.
#[test]
fn zimaos_check_reads_the_restored_disk() {
    use crate::bytes::FileSource;
    use crate::load::Stage;
    use crate::load::zimaos::check;
    let v = live_dump();
    let t = Tree::new("scn-zimaos-check");
    let img = disk(&good_env(), false);
    t.file("/dev/vdc", &img);
    let c = check(&v, &FileSource::open(&t.p("/dev/vdc")).unwrap(), 512);
    assert!(c.errors.is_empty(), "{:?}", c.errors);
    assert!(
        c.summary.contains(&format!("MACHINE_ID={MACHINE_ID}"))
            && c.summary.contains("p1-p6 are the dump's byte for byte"),
        "{}",
        c.summary
    );
    // Through the command, as the boot stage runs it.
    std::fs::write(t.p("/l.json"), v.pretty()).unwrap();
    let args = |dev: &str| {
        vec![
            t.p("/l.json").to_string_lossy().into_owned(),
            t.p(dev).to_string_lossy().into_owned(),
        ]
    };
    assert_eq!(crate::load::zimaos::main(&args("/dev/vdc")), 0);
    // The boot stage: zimaos-check bare (no `|| true`, not a warning
    // step), before the old entries' removal and the new NVRAM entry, so
    // its exit 1 below stops the stage before them (exec fails a stage on
    // any step's non-zero exit).
    let b = plan_of(&v, &[]);
    let boot = b.stage(Stage::Boot);
    let at = |w: &str| {
        boot.iter()
            .position(|c| c.argv.iter().any(|a| a == w))
            .unwrap_or_else(|| panic!("{w}"))
    };
    let k = at("zimaos-check");
    assert_eq!(
        boot[k].argv[1..],
        ["zimaos-check", "/run/x/l.json", "/dev/vdc", "--nvram"]
    );
    assert!(!boot[k].warns);
    assert!(k < at("efi-dedupe") && k < at("efibootmgr"));
    // Another MACHINE_ID: a first boot; the check fails, so the stage does.
    let other = good_env().replace(MACHINE_ID, "00000000000000000000000000000000");
    t.file("/dev/vdd", disk(&other, false));
    let c = check(&v, &FileSource::open(&t.p("/dev/vdd")).unwrap(), 512);
    let all = c.errors.join("\n");
    assert!(
        all.contains("the restored grubenv's MACHINE_ID is \"000"),
        "{all}"
    );
    assert!(
        all.contains("casaos-boot (p1) isn't the dump's byte for byte"),
        "{all}"
    );
    assert_eq!(c.errors.len(), 2, "{all}");
    assert!(
        c.remedy
            .as_deref()
            .is_some_and(|r| r.starts_with("the restored casaos-boot (p1) isn't the dump's")),
        "{:?}",
        c.remedy
    );
    assert_eq!(crate::load::zimaos::main(&args("/dev/vdd")), 1);
    // A raw write that broke off: slot A's system half written, p1 and
    // the GPT whole.  The restore's marker (upper_etc, written by the
    // archiver before the raw writes) says nothing of it; this does.
    let mut torn = img.clone();
    let (a, n) = EXTENTS[2];
    let half = ((a + n / 2) * 512) as usize;
    torn[half..((a + n) * 512) as usize].fill(0);
    t.file("/dev/vdt", &torn);
    let c = check(&v, &FileSource::open(&t.p("/dev/vdt")).unwrap(), 512);
    assert_eq!(c.errors.len(), 1, "{:?}", c.errors);
    assert!(
        c.errors[0].starts_with("the restored casaos-system0 (p3) isn't the dump's byte for byte"),
        "{:?}",
        c.errors
    );
    assert!(
        c.remedy.as_deref().is_some_and(|r| r
            .starts_with("the restored casaos-system0 (p3) isn't the dump's (said above)")
            && r.contains("run the restore stage again")),
        "{:?}",
        c.remedy
    );
    assert_eq!(crate::load::zimaos::main(&args("/dev/vdt")), 1);
    // Offline, p7 is raw too, and checked so.
    let o = offline_dump(&good_env());
    let c = check(&o, &FileSource::open(&t.p("/dev/vdc")).unwrap(), 512);
    assert!(c.errors.is_empty(), "{:?}", c.errors);
    assert!(c.summary.contains("p1-p7 are"), "{}", c.summary);
    let mut torn = img.clone();
    torn[(EXTENTS[6].0 * 512 + 2048) as usize] ^= 0xff;
    t.file("/dev/vdu", &torn);
    let c = check(&o, &FileSource::open(&t.p("/dev/vdu")).unwrap(), 512);
    assert_eq!(c.errors.len(), 1, "{:?}", c.errors);
    assert!(
        c.errors[0].contains("casaos-overlay (p7) isn't the dump's"),
        "{:?}",
        c.errors
    );
    // GRUB.CFG's slot A elsewhere.
    let mut bad = img.clone();
    let cfg = GRUB_CFG_TEXT.as_bytes();
    let at = bad.windows(cfg.len()).position(|w| w == cfg).unwrap();
    let edited = GRUB_CFG_TEXT.replacen("8d3d53e3", "0d3d53e3", 1);
    bad[at..at + cfg.len()].copy_from_slice(edited.as_bytes());
    t.file("/dev/vde", &bad);
    let c = check(&v, &FileSource::open(&t.p("/dev/vde")).unwrap(), 512);
    let all = c.errors.join("\n");
    assert!(all.contains("GRUB.CFG's SHA-256 is"), "{all}");
    assert!(
        all.contains("which no partition of the restored GPT has"),
        "{all}"
    );
    // A partition name and a raw partition's size off the installer's.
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
    parts[3].5 = "kernel1";
    parts[2].3 -= 1;
    let mut bad = img.clone();
    write_gpt(
        &mut bad,
        512,
        &GptSpec {
            disk_guid: "2a2a0000-0000-4000-8000-00000000d15c",
            parts,
        },
    );
    t.file("/dev/vdf", &bad);
    let c = check(&v, &FileSource::open(&t.p("/dev/vdf")).unwrap(), 512);
    let all = c.errors.join("\n");
    assert!(all.contains("partition 4 is named \"kernel1\""), "{all}");
    assert!(
        all.contains("the restored casaos-system0 is 130560 bytes, the dump's 131072"),
        "{all}"
    );
    assert_eq!(c.errors.len(), 2, "{all}");
    // The GPT's faults alone: no raw partition differs, so no remedy (the
    // restore stage doesn't write the table).
    assert_eq!(c.remedy, None);
    // Only slot A's PARTUUID off in the GPT, p1 the dump's byte for byte:
    // GRUB.CFG's root=PARTUUID then names no partition of the restored
    // GPT, which is the GPT's fault, not p1's: no p1 remedy (review M-b).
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
    parts[2].1 = "0d3d53e3-6d49-4c38-8349-aff6859e82fd";
    let mut bad = img.clone();
    write_gpt(
        &mut bad,
        512,
        &GptSpec {
            disk_guid: "2a2a0000-0000-4000-8000-00000000d15c",
            parts,
        },
    );
    t.file("/dev/vdi", &bad);
    let c = check(&v, &FileSource::open(&t.p("/dev/vdi")).unwrap(), 512);
    let all = c.errors.join("\n");
    assert!(
        all.contains("partition 3 is named \"casaos-system0\"")
            && all.contains("PARTUUID 0d3d53e3-6d49-4c38-8349-aff6859e82fd"),
        "{all}"
    );
    assert!(
        all.contains(&format!(
            "boots root=PARTUUID={}, which no partition of the restored GPT has",
            GUIDS[2]
        )),
        "{all}"
    );
    assert!(!all.contains("isn't the dump's byte for byte"), "{all}");
    assert_eq!(c.errors.len(), 2, "{all}");
    assert_eq!(c.remedy, None);
    zimaos_check_after_a_boot(&t, &v, &torn_p3(&img));
    // Usage and an unreadable layout.
    assert_eq!(crate::load::zimaos::main(&[]), 2);
    assert_eq!(
        crate::load::zimaos::main(&["/nonexistent".into(), "/dev/null".into()]),
        3
    );
}

/// `zimaos-check` where the disk's page cache is older than what raw-write
/// wrote through the partitions' nodes (`BackShot1` on g3, 2026-12-14): a
/// right restore passes, and a p1 changed since the disk was cached fails.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "root only: a loop device with partitions"]
fn zimaos_check_past_the_disks_cache() {
    use std::os::unix::fs::FileExt;
    let t = Tree::new("scn-zimaos-cache");
    t.file("/l.json", live_dump().pretty());
    let img = disk(&good_env(), false);
    let range = |i: usize| {
        let (a, n) = EXTENTS[i];
        (a * 512) as usize..((a + n) * 512) as usize
    };
    // As the partition stage leaves it: p1-p6 zeros.
    let mut blank = img.clone();
    (0..6).for_each(|i| blank[range(i)].fill(0));
    t.file("/disk.img", &blank);
    let l = crate::testutil::Loop::new(&t.p("/disk.img"));
    let part = |i: usize| {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!("{}p{i}", l.0))
            .unwrap()
    };
    // p8 held open, as when mounted: the disk's cache is kept.
    let _p8 = part(8);
    let cached = || std::fs::read(&l.0).unwrap();
    assert!(cached() == blank);
    for i in 0..6 {
        let src = &img[range(i)];
        crate::load::rawvol::write_diff(&mut &src[..], &part(i + 1), Some(src.len() as u64), 65536)
            .unwrap();
    }
    assert!(cached() == blank, "the cache isn't stale: nothing tested");
    let args = [t.p("/l.json").to_string_lossy().into_owned(), l.0.clone()];
    assert_eq!(crate::load::zimaos::main(&args), 0);
    // The other way: the cache has the right bytes, p1 no longer does.
    let flushed = std::process::Command::new("blockdev")
        .args(["--flushbufs", &l.0])
        .status();
    assert!(flushed.is_ok_and(|s| s.success()));
    assert!(cached() == img);
    let p1 = part(1);
    p1.write_all_at(&[b'x'; 4096], 8 << 20).unwrap();
    p1.sync_all().unwrap();
    assert!(cached() == img, "the cache isn't stale: nothing tested");
    assert_eq!(crate::load::zimaos::main(&args), 1);
}

/// IMG with slot A's system half zeroed (a raw write that broke off, or,
/// once booted, an update's).
fn torn_p3(img: &[u8]) -> Vec<u8> {
    let mut torn = img.to_vec();
    let (a, n) = EXTENTS[2];
    torn[((a + n / 2) * 512) as usize..((a + n) * 512) as usize].fill(0);
    torn
}

/// `zimaos-check` where the restored system may have booted since (review
/// items C1, M3): it can't tell that from a restore that broke off (an
/// in-place restore onto the machine's old `ZimaOS` disk leaves the same
/// grubenv), so a raw partition that isn't the dump's always fails it,
/// exit 1, with one remedy naming the partitions and giving both ways:
/// the restore stage again, or (booted since) nothing restored again and,
/// only where the plan makes it (`--nvram`), the NVRAM entry's command.
#[allow(clippy::many_single_char_names)]
fn zimaos_check_after_a_boot(t: &Tree, v: &Value, torn: &[u8]) {
    use crate::bytes::FileSource;
    use crate::load::zimaos::{Context, check_in, main_with};
    let fresh = "If this restore broke off or the restored ZimaOS was never booted: run the restore stage again (load --only restore), then this one.";
    let booted = "If you have booted the restored ZimaOS since (GRUB and RAUC's mark-good rewrite grubenv on p1, and p7 changes on every boot), the differences are its own: don't restore again";
    let nvram = "efibootmgr --create --disk /dev/vdg --part 1 --label ZimaOS --loader '\\EFI\\BOOT\\BOOTX64.EFI'";
    let cx = |nvram: bool| Context {
        disk: "/dev/vdg".into(),
        nvram,
        progress: false,
    };
    // GRUB counted a try that mark-good hasn't reset (or a restore broke
    // off onto the old disk): only A_TRY differs.  No excuse either way.
    let env = good_env().replace("A_TRY=0", "A_TRY=1");
    t.file("/dev/vdg", disk(&env, false));
    let dev = FileSource::open(&t.p("/dev/vdg")).unwrap();
    let c = check_in(v, &dev, 512, &cx(true));
    let all = c.errors.join("\n");
    assert!(
        all.contains("the restored grubenv's A_TRY is \"1\"")
            && all.contains("casaos-boot (p1) isn't the dump's byte for byte"),
        "{all}"
    );
    assert_eq!(c.errors.len(), 2, "{all}");
    let r = c.remedy.clone().unwrap();
    assert!(
        r.starts_with("the restored casaos-boot (p1) isn't the dump's (said above). ")
            && r.contains(fresh)
            && r.contains(booted)
            && r.contains(nvram)
            && r.contains("first delete the old \"ZimaOS\" entries"),
        "{r}"
    );
    assert!(r.find(fresh) < r.find(booted) && r.find(booted) < r.find(nvram));
    // No NVRAM entry in the plan: both ways, no efibootmgr.
    let c = check_in(v, &dev, 512, &cx(false));
    let r = c.remedy.unwrap();
    assert!(
        r.contains(fresh) && r.contains(booted) && !r.contains("efibootmgr"),
        "{r}"
    );
    // Slot A's system changed, grubenv the dump's: p3 named alone.
    t.file("/dev/vdg", torn);
    let dev = FileSource::open(&t.p("/dev/vdg")).unwrap();
    let c = check_in(v, &dev, 512, &cx(true));
    assert_eq!(c.errors.len(), 1, "{:?}", c.errors);
    let r = c.remedy.unwrap();
    assert!(
        r.starts_with("the restored casaos-system0 (p3) isn't the dump's (said above)")
            && r.contains(fresh)
            && r.contains(booted)
            && r.contains("roll p1-p6 back")
            && r.contains(nvram),
        "{r}"
    );
    // p1 and p3 both: one remedy names both.
    let mut both = torn.to_vec();
    let env = good_env().replace("A_TRY=0", "A_TRY=1");
    let fresh_env = disk(&env, false);
    let (a, n) = EXTENTS[0];
    let p1 = usize::try_from(a * 512).unwrap()..usize::try_from((a + n) * 512).unwrap();
    both[p1.clone()].copy_from_slice(&fresh_env[p1]);
    t.file("/dev/vdh", &both);
    let c = check_in(
        v,
        &FileSource::open(&t.p("/dev/vdh")).unwrap(),
        512,
        &cx(false),
    );
    let r = c.remedy.unwrap();
    assert!(
        r.starts_with(
            "the restored casaos-boot (p1) and casaos-system0 (p3) aren't the dump's (said above)"
        ),
        "{r}"
    );
    // A disk that agrees: no remedy.
    let c = check_in(
        v,
        &FileSource::open(&t.p("/dev/vdc")).unwrap(),
        512,
        &cx(true),
    );
    assert!(c.errors.is_empty() && c.remedy.is_none(), "{c:?}");
    // Through the command: exit 1 with or without --nvram; 0 on the good
    // disk; anything else after DEVICE is bad usage.
    let a = |p: &str| t.p(p).to_string_lossy().into_owned();
    let nv = "--nvram".to_string();
    assert_eq!(main_with(&[a("/l.json"), a("/dev/vdg")], t.root()), 1);
    assert_eq!(
        main_with(&[a("/l.json"), a("/dev/vdg"), nv.clone()], t.root()),
        1
    );
    assert_eq!(
        main_with(&[a("/l.json"), a("/dev/vdc"), nv.clone()], t.root()),
        0
    );
    for bad in [
        vec![
            a("/l.json"),
            a("/dev/vdc"),
            a("/mnt/t/var/lib/casaos_data/.bko-holt"),
        ],
        vec![a("/l.json"), a("/dev/vdc"), nv.clone(), nv.clone()],
    ] {
        assert_eq!(main_with(&bad, t.root()), 2, "{bad:?}");
    }
}

/// The target's own logical sector size, never the dump's: the same disk
/// in 4096-byte sectors (a 4Kn target of a 512-byte source) checks out in
/// its sectors and not in the dump's; the command finds it, from an image
/// by its GPT header, from a block device by sysfs.
#[test]
fn zimaos_check_in_the_targets_sectors() {
    use crate::bytes::FileSource;
    use crate::load::zimaos::{check, image_sector_size, main, sysfs_sector_size};
    let v = live_dump();
    let t = Tree::new("scn-zimaos-check-4k");
    t.file(
        "/dev/vdk",
        disk_on(&good_env(), false, 4096, 40960 * 512, EXTENTS[7].1),
    );
    let src = FileSource::open(&t.p("/dev/vdk")).unwrap();
    assert_eq!(image_sector_size(&src), 4096);
    let c = check(&v, &src, 4096);
    assert!(c.errors.is_empty(), "{:?}", c.errors);
    let c = check(&v, &src, 512);
    assert_eq!(
        c.errors,
        ["the target has no GPT that could be read (512-byte sectors)"]
    );
    std::fs::write(t.p("/l.json"), v.pretty()).unwrap();
    let a = |p: &str| t.p(p).to_string_lossy().into_owned();
    assert_eq!(main(&[a("/l.json"), a("/dev/vdk")]), 0);
    t.disk("nvme1n1", "259:4", &[0u8; 4096], 4096);
    assert_eq!(sysfs_sector_size(t.root(), "nvme1n1"), Some(4096));
    assert_eq!(sysfs_sector_size(t.root(), "nvme9n1"), None);
    let img = disk(&good_env(), false);
    assert_eq!(image_sector_size(&crate::bytes::MemSource(img)), 512);
}

/// Offline, a disk whose partition is only named casaos-* (a PARTUUID of
/// its own) is just another disk: a Puppy disk beside it still goes the
/// Puppy way, with no boot.zimaos.
#[test]
fn zimaos_offline_name_alone_is_not_zimaos() {
    let t = super::puppy::offline_tree();
    let mut stray = vec![0u8; 4096 * 512];
    write_gpt(
        &mut stray,
        512,
        &GptSpec {
            disk_guid: "11111111-0000-4000-8000-0000000000aa",
            parts: vec![(
                LINUX,
                "11111111-0000-4000-8000-000000000001",
                2048,
                4000,
                0,
                "casaos-data",
            )],
        },
    );
    t.file("/dev/vdc", &stray);
    let sys = Sys::new(t.root(), Box::new(super::puppy::offline_runner()), true);
    let v = crate::other::offline::report(
        &sys,
        &["/dev/vdb".to_string(), "/dev/vdc".to_string()],
        "2026-12-12T00:00:00Z",
    )
    .unwrap();
    assert_eq!(s(&v, &["os", "id"]), "puppy");
    assert!(v.at(&["boot", "zimaos"]).is_none());
    // The stray disk alone: nothing dump --disk reads, ZimaOS named.
    let t = Tree::new("scn-zimaos-stray");
    t.file("/dev/vdc", &stray);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let e = crate::other::offline::report(&sys, &["/dev/vdc".to_string()], "2026-12-12T00:00:00Z")
        .unwrap_err();
    assert!(
        e.contains("ZimaOS's installer layout (its fixed PARTUUIDs)"),
        "{e}"
    );
}

/// The fit through `target::prepare` (`fit::fit_each`), as load runs it:
/// only p8 (casaos-data) changes, never a raw partition, whether p8 is the
/// largest or (on this small disk) p1 is; p1-p7 keep their starts and
/// sizes, and the plan built from the fitted layout holds the installer's
/// table.
#[test]
fn zimaos_fit_changes_p8_only() {
    use crate::load::{Parsed, commands, layout::Layout, parse_args, target};
    let extents = |l: &Layout| -> Vec<(u32, u64, u64)> {
        let d = l.disks.iter().find(|d| d.name == "vda").unwrap();
        let mut v: Vec<(u32, u64, u64)> = d
            .parts
            .iter()
            .map(|p| (p.number, p.start_lba, p.sectors))
            .collect();
        v.sort_unstable();
        v
    };
    let mib = 1u64 << 20;
    // p8 the largest (20 MB), then p1 (16 MiB, raw) the largest, p8 12 MiB.
    for (bytes, p8) in [(80000 * 512, 40000u64), (64000 * 512, 24576)] {
        let (v, r) = live_run(&live_tree_on(false, bytes, p8));
        assert_eq!(r, None);
        let l = Layout::from_json(v.clone()).unwrap();
        let before = extents(&l);
        for (flags, grow) in [
            (vec!["--fit", "vda=fill"], 64 * mib),
            (vec!["--fit-largest", "10"], 2 * mib),
        ] {
            let t = Tree::new("scn-zimaos-fit");
            t.file("/proc/self/mountinfo", "")
                .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
            t.disk("vdc", "254:32", &vec![0u8; bytes + grow as usize], 512);
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let mut a: Vec<String> = ["/run/x/l.json", "--map", "vda=vdc"]
                .iter()
                .map(ToString::to_string)
                .collect();
            a.extend(flags.iter().map(ToString::to_string));
            let Ok(Parsed::Run(o)) = parse_args(&a) else {
                unreachable!()
            };
            let pr = target::prepare(&l, &o, &sys);
            let fitp: Vec<&str> = pr
                .mapping
                .problems
                .iter()
                .map(|p| p.text.as_str())
                .filter(|t| t.contains("fit"))
                .collect();
            assert!(fitp.is_empty(), "{flags:?}: {fitp:?}");
            let after = extents(&pr.layout);
            assert_eq!(after[..7], before[..7], "{flags:?}: p1-p7 as they were");
            assert_eq!(after[7].1, before[7].1, "p8's start");
            assert!(after[7].2 > before[7].2, "{flags:?}: p8 grew: {after:?}");
            assert_eq!(
                crate::load::fit::largest(&v, "vda").map(|x| x.0),
                Some("vda8".to_string())
            );
            let b = commands::build(&pr.layout, &o, &pr.mapping);
            assert!(
                !b.problems
                    .iter()
                    .any(|p| p.contains("isn't the installer's")),
                "{:?}",
                b.problems
            );
        }
    }
    // Another system's layout: fit::largest as it was (the largest).
    let (mut v, _) = live_run(&live_tree_on(false, 64000 * 512, 24576));
    set(&mut v, &["boot", "zimaos"], Value::Null);
    assert_eq!(
        crate::load::fit::largest(&v, "vda").map(|x| x.0),
        Some("vda1".to_string())
    );
}

/// `ZimaOS` with a directory rpm left when it was used as a tool.
#[test]
fn zimaos_with_a_stray_rpm_database() {
    super::stray_rpm_database(&live_tree(false), |t| live_run(t).0);
}
