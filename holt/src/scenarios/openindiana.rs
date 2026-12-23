// ---- illumos: OpenIndiana -------------------------------------------------

use super::{MIB, arr, corpus_dump, member, plan_text, put, s};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{fat, zfs};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

/// `OpenIndiana` Hipster 2026.10 as its text installer leaves it (the oi2610
/// guest, docs/design/openindiana.md), a `pkg update` later: the whole disk
/// from `zpool create -B` (slice 0 the ESP, unmounted; slice 1 rpool; slice
/// 8 reserved), two boot environments (openindiana, the installer's, and
/// openindiana-1, the booted bootfs, each with a /var child at
/// canmount=noauto), the swap and dump zvols, rpool/export/home/tester;
/// no os-release, only /etc/release.  `uefi` says whether prtconf shows
/// efi-systab.  illumos' own report reads it (`crate::other::illumos`), not
/// Linux's: a `FakeRunner` answers diskinfo, prtconf, zpool, zfs, beadm and
/// bootadm.
pub(super) fn openindiana(uefi: bool) -> (Tree, FakeRunner) {
    const SOLARIS_ZFS: &str = "6a898cc3-1dd2-11b2-99a6-080020736631";
    const SOLARIS_RESERVED: &str = "6a945a3b-1dd2-11b2-99a6-080020736631";
    const NONE: &str = "00000000-0000-0000-0000-000000000000";
    let t = Tree::new("scn-openindiana");
    let mut img = vec![0u8; 64 * MIB];
    let (esp, pool, resv) = (
        (256u64, 16639u64),
        (16640u64, 114_654_u64),
        (114_655_u64, 131_038_u64),
    );
    let mut parts = vec![
        (
            ESP,
            "01d1a000-0000-4000-8000-000000000002",
            esp.0,
            esp.1,
            0,
            "loader",
        ),
        (
            SOLARIS_ZFS,
            "01d1a000-0000-4000-8000-000000000003",
            pool.0,
            pool.1,
            0,
            "zfs",
        ),
    ];
    parts.extend((3..9).map(|_| (NONE, NONE, 0, 0, 0, "")));
    parts.push((
        SOLARIS_RESERVED,
        "01d1a000-0000-4000-8000-000000000004",
        resv.0,
        resv.1,
        0,
        "",
    ));
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "01d1a000-0000-4000-8000-000000000001",
            parts,
        },
    );
    put(
        &mut img,
        esp.0 as usize,
        &fat::sample::fat32((esp.1 - esp.0 + 1) as u32, 0, ""),
    );
    let cfg = crate::json::parse(
        r#"{"version": 5000, "name": "rpool", "state": 0, "txg": 4, "pool_guid": 4242, "hostname": "", "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/dsk/c3t0d0s1", "whole_disk": 1, "ashift": 12},
            "features_for_read": {"com.delphix:hole_birth": true, "com.delphix:embedded_data": true}}"#,
    )
    .unwrap();
    put(
        &mut img,
        pool.0 as usize,
        &zfs::pack::vdev(((pool.1 - pool.0 + 1) * 512) as usize, &cfg),
    );
    t.file("/dev/rdsk/c3t0d0p0", &img)
        .file("/etc/release", "             OpenIndiana Hipster 2026.10 (powered by illumos)\n        OpenIndiana Project, part of The Illumos Foundation (C) 2010-2026\n                        Use is subject to license terms.\n                           Assembled 30 October 2026\n")
        .file("/etc/vfstab", "#device\t\tdevice\t\tmount\t\tFS\tfsck\tmount\tmount\n/devices\t-\t\t/devices\tdevfs\t-\tno\t-\n/proc\t\t-\t\t/proc\t\tproc\t-\tno\t-\n/dev/zvol/dsk/rpool/swap\t-\t-\tswap\t-\tno\t-\n")
        .file(
            "/etc/mnttab",
            "rpool/ROOT/openindiana-1\t/\tzfs\tdev=4010002\t0\n/devices\t/devices\tdevfs\tdev=8900000\t0\n\
             rpool/ROOT/openindiana-1/var\t/var\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010003\t0\n\
             swap\t/tmp\ttmpfs\txattr,dev=8b40002\t0\n\
             swap\t/var/run\ttmpfs\txattr,dev=8b40003\t0\n\
             rpool/export\t/export\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010004\t0\n\
             rpool/export/home\t/export/home\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010005\t0\n\
             rpool/export/home/tester\t/export/home/tester\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010006\t0\n\
             rpool\t/rpool\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4010007\t0\n",
        );
    // zfs list's columns (report.rs): name, type, used, available,
    // referenced, mountpoint, canmount, mounted, the encryption five,
    // origin, compression, recordsize, volsize, volblocksize, and ten more.
    let row = |name: &str,
               ty: &str,
               mp: &str,
               canmount: &str,
               mounted: &str,
               origin: &str,
               volsize: &str,
               vbs: &str| {
        let rs = if ty == "volume" { "-" } else { "131072" };
        format!(
            "{name}\t{ty}\t1000\t2000\t96\t{mp}\t{canmount}\t{mounted}\toff\t-\tnone\tnone\t-\t{origin}\ton\t{rs}\t{volsize}\t{vbs}\t-\ton\t-\tnone\toff\tsensitive\ton\t-\t1\t-\n"
        )
    };
    let fs = |name: &str, mp: &str, canmount: &str, mounted: &str| {
        row(name, "filesystem", mp, canmount, mounted, "-", "-", "-")
    };
    let list = [
        fs("rpool", "/rpool", "on", "yes"),
        fs("rpool/ROOT", "legacy", "off", "no"),
        fs("rpool/ROOT/openindiana", "/", "noauto", "no"),
        fs("rpool/ROOT/openindiana/var", "/var", "noauto", "no"),
        row(
            "rpool/ROOT/openindiana-1",
            "filesystem",
            "/",
            "noauto",
            "yes",
            "rpool/ROOT/openindiana@2026-11-14-10:00:00",
            "-",
            "-",
        ),
        row(
            "rpool/ROOT/openindiana-1/var",
            "filesystem",
            "/var",
            "noauto",
            "yes",
            "rpool/ROOT/openindiana/var@2026-11-14-10:00:00",
            "-",
            "-",
        ),
        row(
            "rpool/dump",
            "volume",
            "-",
            "-",
            "-",
            "-",
            "1610612736",
            "131072",
        ),
        fs("rpool/export", "/export", "on", "yes"),
        fs("rpool/export/home", "/export/home", "on", "yes"),
        fs(
            "rpool/export/home/tester",
            "/export/home/tester",
            "on",
            "yes",
        ),
        row(
            "rpool/swap",
            "volume",
            "-",
            "-",
            "-",
            "-",
            "1073741824",
            "4096",
        ),
    ]
    .concat();
    let local = "rpool/ROOT\tmountpoint\tlegacy\tlocal\nrpool/ROOT\tcanmount\toff\tlocal\n\
                 rpool/ROOT/openindiana\tmountpoint\t/\tlocal\nrpool/ROOT/openindiana\tcanmount\tnoauto\tlocal\nrpool/ROOT/openindiana\torg.opensolaris.libbe:uuid\t01d1a000-0000-4000-8000-000000000005\tlocal\n\
                 rpool/ROOT/openindiana/var\tcanmount\tnoauto\tlocal\n\
                 rpool/ROOT/openindiana-1\tmountpoint\t/\tlocal\nrpool/ROOT/openindiana-1\tcanmount\tnoauto\tlocal\nrpool/ROOT/openindiana-1\torg.opensolaris.libbe:uuid\t01d1a000-0000-4000-8000-000000000006\tlocal\n\
                 rpool/ROOT/openindiana-1/var\tcanmount\tnoauto\tlocal\n\
                 rpool/dump\tvolsize\t1610612736\tlocal\nrpool/dump\tchecksum\toff\tlocal\nrpool/dump\tcompression\toff\tlocal\nrpool/dump\trefreservation\t1610612736\tlocal\n\
                 rpool/export\tmountpoint\t/export\tlocal\n\
                 rpool/swap\tvolsize\t1073741824\tlocal\nrpool/swap\trefreservation\t1107427328\tlocal\n";
    let prtconf = if uefi {
        "System Configuration:  illumos  i86pc\n    name='efi-systab' type=int64 items=1\n        value=000000007f9ee018\n"
    } else {
        "System Configuration:  illumos  i86pc\n    name='bios-boot-device' type=string items=1\n        value='80'\n"
    };
    let runner = FakeRunner::default()
        .with("hostname", "oi2610\n")
        .with("prtconf -v", prtconf)
        .with("uname -s", "SunOS\n")
        .with("uname -r", "5.11\n")
        .with("uname -v", "illumos-2b8e1b2a1c\n")
        .with("diskinfo -Hp", &format!("-\tc3t0d0\tVirtio\tBlock Device\t{}\tno\tno\n", 64 * MIB))
        .with("zpool list -H -o name", "rpool\n")
        .with(
            "zpool get -H -p -o property,value,source all rpool",
            "size\t47781511168\t-\nbootfs\trpool/ROOT/openindiana-1\tlocal\nbootsize\t8388608\tlocal\nashift\t12\tlocal\nfeature@async_destroy\tenabled\tlocal\nfeature@lz4_compress\tactive\tlocal\nfeature@multi_vdev_crash_dump\tactive\tlocal\n",
        )
        .with(
            "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot",
            &list,
        )
        .with("zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all", local)
        .with("zpool status -P rpool", "  pool: rpool\n state: ONLINE\n  scan: none requested\nconfig:\n\n\tNAME                 STATE     READ WRITE CKSUM\n\trpool                ONLINE       0     0     0\n\t  c3t0d0s1           ONLINE       0     0     0\n\nerrors: No known data errors\n")
        .with("beadm list -H", "openindiana;01d1a000-0000-4000-8000-000000000005;;;8910848;static;1793001600\nopenindiana-1;01d1a000-0000-4000-8000-000000000006;NR;/;2147483648;static;1794650400\n")
        .with("bootadm list-menu", "the location for the active menu is: /rpool/boot/menu.lst\nIndex\tDefault\tDataset\tMenu\n0\t-\trpool/ROOT/openindiana\topenindiana\n1\t*\trpool/ROOT/openindiana-1\topenindiana-1\n");
    (t, runner)
}

/// `OpenIndiana`'s dump (illumos' report on the fake tree), and its plan onto
/// c4t0d0.
fn openindiana_plan(uefi: bool) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (t, runner) = openindiana(uefi);
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let os = crate::other::os_release(&sys);
    crate::osrel::check_supported(os.as_ref()).unwrap();
    let v = crate::other::illumos::report(
        &sys,
        crate::other::Family::Illumos,
        os.as_ref(),
        "2026-11-14T00:00:00Z",
    );
    assert_eq!(
        crate::json::parse(&v.pretty()).unwrap().compact(),
        v.compact()
    );
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("c3t0d0".into(), "c4t0d0".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// `OpenIndiana` read back and planned (docs/design/openindiana.md, O2):
/// supported by its /etc/release; UEFI from prtconf's efi-systab; the
/// unmounted ESP kept byte for byte.  load makes the dump zvol as a volume
/// of its size and writes nothing into it, mounts the booted BE and its
/// /var (after /), then the inactive BE and its /var at their backup
/// sources' paths (docs/design/openindiana.md, FO3), and on UEFI
/// runs `bootadm update-archive` and no installboot (the firmware boots
/// EFI/BOOT/BOOTX64.EFI off the restored ESP, with no NVRAM entry).
#[test]
fn openindiana_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = openindiana_plan(true);
    assert_eq!(s(&v, &["os", "family"]), "illumos");
    assert_eq!(s(&v, &["os", "id"]), "openindiana");
    assert_eq!(s(&v, &["os", "version_id"]), "2026.10");
    assert_eq!(s(&v, &["os", "pretty_name"]), "OpenIndiana Hipster 2026.10");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["host", "hostname"]), "oi2610");
    let p0 = v.at(&["storage", "disks", "0", "partitions", "0"]).unwrap();
    assert_eq!(s(p0, &["name"]), "c3t0d0s0");
    assert_eq!(s(p0, &["content", "type"]), "vfat");
    assert!(!arr(p0, &["esp_image"]).is_empty());
    let p1 = v.at(&["storage", "disks", "0", "partitions", "1"]).unwrap();
    assert_eq!(
        (s(p1, &["name"]), s(p1, &["content", "type"])),
        ("c3t0d0s1", "zfs_member")
    );
    assert_eq!(
        s(
            v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap(),
            &["name"]
        ),
        "c3t0d0s8"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all = plan_text(&b);
    let st = |x: Stage| b.stage(x).iter().map(Cmd::shell).collect::<String>();
    // The ESP comes back with the table.
    assert!(
        b.notes.contains(
            &"c3t0d0s0: the ESP, written as the source's with the partition table".to_string()
        ),
        "{:?}",
        b.notes
    );
    // The dump zvol: a volume of its size, its properties, and nothing in it.
    let f = st(Stage::Format);
    assert!(f.contains("zfs create -V 1610612736 -o checksum=off -o compression=off -o refreservation=1610612736 -o volblocksize=131072 rpool/dump\n"), "{f}");
    assert!(
        b.notes.contains(
            &"ZFS volume rpool/dump: made empty; archivers back up files, not zvols".to_string()
        ),
        "{:?}",
        b.notes
    );
    assert_eq!(all.matches("rpool/dump").count(), 1, "{all}");
    assert!(
        !all.contains("dumpadm") && !all.contains("/dev/zvol"),
        "{all}"
    );
    // Both BEs are made; the booted one and its /var are mounted where they
    // belong, the other at /var/run/bko-be, by zfs-mount, after them.
    for ds in [
        "rpool/ROOT/openindiana",
        "rpool/ROOT/openindiana/var",
        "rpool/ROOT/openindiana-1",
        "rpool/ROOT/openindiana-1/var",
    ] {
        assert!(f.contains(&format!(" {ds}\n")), "{ds} in {f}");
    }
    let m = stage_text(&b, Stage::Mount);
    let root = m.find("zfs mount -O rpool/ROOT/openindiana-1\n").expect(&m);
    let var = m
        .find("zfs mount -O rpool/ROOT/openindiana-1/var\n")
        .expect(&m);
    let bes: Vec<usize> = ["", "/var"]
        .iter()
        .map(|c| {
            let at = format!("/mnt/bko-target/var/run/bko-be/openindiana{c}");
            m.find(&format!(
                "mkdir -p {at}\n{} zfs-mount rpool/ROOT/openindiana{c} {at}\n",
                this_program()
            ))
            .expect(&m)
        })
        .collect();
    assert!(root < var && var < bes[0] && bes[0] < bes[1], "{m}");
    assert!(
        !m.contains("rpool/ROOT/openindiana\n")
            && !m.contains("rpool/ROOT/openindiana/var\n")
            && !m.contains("mount -F"),
        "{m}"
    );
    for ds in [
        "rpool/export",
        "rpool/export/home",
        "rpool/export/home/tester",
        "rpool",
    ] {
        assert!(m.contains(&format!("zfs mount -O {ds}\n")), "{ds} in {m}");
    }
    // No empty BE; the booted one, a clone, is a full copy.
    assert_eq!(
        be_notes(&b),
        [
            "ZFS: openindiana-1's datasets its root, var were clones of openindiana's snapshots; they come back as full copies (no snapshot is remade)"
        ]
    );
    assert!(st(Stage::Format).contains("zpool set bootfs=rpool/ROOT/openindiana-1 rpool\n"));
    // Unmounted first in the boot stage, deepest first, each with the
    // warning if it's empty; the mount points gone, /var/run's times kept;
    // then the boot archive.
    let bt = st(Stage::Boot);
    let scripts = scripts_of(&b, Stage::Boot);
    let left = |p: &str| {
        format!(
            "'warning: /mnt/bko-target/var/run/bko-be{p} isn'\\''t empty, so it stays: files of a boot environment that wasn'\\''t mounted there are in the booted one'\\''s own /var/run'"
        )
    };
    // (What they say reaches the terminal.)
    assert!(
        b.stage(Stage::Boot)
            .iter()
            .filter(|c| c.argv.get(2).is_some_and(|s| s.contains("bko-be")))
            .all(|c| c.warns)
    );
    assert_eq!(
        scripts[..4],
        [
            "! [ \"$(zfs get -H -o value mounted rpool/ROOT/openindiana/var)\" = yes ] || { [ \"$(/usr/gnu/bin/stat -c %s /mnt/bko-target/var/run/bko-be/openindiana/var)\" -gt 2 ] || echo 'warning: boot environment openindiana'\\''s var came back empty: the backup holds nothing at /var/run/bko-be/openindiana/var' >&2; umount /mnt/bko-target/var/run/bko-be/openindiana/var; }".to_string(),
            "! [ \"$(zfs get -H -o value mounted rpool/ROOT/openindiana)\" = yes ] || { [ -e /mnt/bko-target/var/run/bko-be/openindiana/etc ] || echo 'warning: boot environment openindiana came back empty: the backup holds nothing at /var/run/bko-be/openindiana' >&2; umount /mnt/bko-target/var/run/bko-be/openindiana; }".to_string(),
            format!("[ ! -d /mnt/bko-target/var/run/bko-be/openindiana ] || rmdir /mnt/bko-target/var/run/bko-be/openindiana || echo {} >&2", left("/openindiana")),
            format!("[ ! -d /mnt/bko-target/var/run/bko-be ] || {{ touch -r /mnt/bko-target/var/run {RUN_DIR}/runref && {{ rmdir /mnt/bko-target/var/run/bko-be || echo {} >&2; }} && touch -r {RUN_DIR}/runref /mnt/bko-target/var/run && rm -f {RUN_DIR}/runref; }}", left("")),
        ],
        "{bt}"
    );
    assert!(
        bt.find("rmdir /mnt/bko-target/var/run/bko-be ||").unwrap()
            < bt.find("cp -p /mnt/bko-target/etc/versions/build").unwrap(),
        "{bt}"
    );
    // (Nothing was pending: the bootfs is format's.)
    assert!(!bt.contains("zpool set bootfs"), "{bt}");
    // UEFI: the boot archive, and no installboot.
    assert!(
        bt.contains("bootadm update-archive -R /mnt/bko-target\n"),
        "{bt}"
    );
    assert!(
        !all.contains("installboot") && !all.contains("efibootmgr"),
        "{all}"
    );
    // OmniOS' bootadm remakes etc/versions/build from its build.* fragments
    // and deletes it with none: a fragment for the run, gone after.
    // A build whose mtime has 0 ns (which assemble_files wouldn't put
    // back) gets 1 ns for the run, after the fragment took the exact one,
    // and the fragment's back before it goes.
    let frag = bt.find("cp -p /mnt/bko-target/etc/versions/build /mnt/bko-target/etc/versions/build.bko-holt && ").expect(&bt);
    let ns = bt.find("case $s in *.000000000) /usr/gnu/bin/touch -m -d @${s%.*}.000000001 /mnt/bko-target/etc/versions/build;; esac'\n").expect(&bt);
    let archive = bt
        .find("bootadm update-archive -R /mnt/bko-target\n")
        .expect(&bt);
    let back = bt.find("/usr/gnu/bin/touch -m -r /mnt/bko-target/etc/versions/build.bko-holt /mnt/bko-target/etc/versions/build && ").expect(&bt);
    let gone = bt
        .find("rm -f /mnt/bko-target/etc/versions/build.bko-holt")
        .expect(&bt);
    let log = bt
        .find(" log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n")
        .expect(&bt);
    assert!(
        frag < ns && ns < archive && archive < back && back < gone && gone < log,
        "{bt}"
    );
    assert!(bt.contains("for f in /mnt/bko-target/etc/versions/build.*; do if [ -e \"$f\" ] || [ -h \"$f\" ]; then exit 0; fi; done;"), "{bt}");
}

/// What load runs itself as (`bko-holt`; here the test).
fn this_program() -> String {
    crate::load::shell_quote(&std::env::current_exe().unwrap().to_string_lossy())
}

/// The plan's notes about boot environments, clones and activations.
fn be_notes(b: &crate::load::commands::Built) -> Vec<&str> {
    b.notes
        .iter()
        .map(String::as_str)
        .filter(|n| {
            n.contains("boot environment")
                || n.contains("clone of")
                || n.contains("clones of")
                || n.contains("bootfs")
        })
        .collect()
}

/// The sh -c scripts of a stage, in order.
fn scripts_of(b: &crate::load::commands::Built, st: crate::load::Stage) -> Vec<String> {
    b.stage(st)
        .iter()
        .filter(|c| c.argv.len() == 3 && c.argv[0] == "sh")
        .map(|c| c.argv[2].clone())
        .collect()
}

/// A stage's commands as text, without what they are for.
fn stage_text(b: &crate::load::commands::Built, st: crate::load::Stage) -> String {
    b.stage(st)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect::<String>()
        .split_inclusive('\n')
        .filter(|l| !l.starts_with("# "))
        .collect()
}

/// The plan of `openindiana`'s dump V, with ARGS.
fn openindiana_load(v: &Value, args: &[&str]) -> crate::load::commands::Built {
    illumos_load(v, args, &[])
}

/// The plan of an illumos dump V of one or more disks, each onto the disk
/// of its name, with ARGS and the pools named here as POOLS says.
fn illumos_load(v: &Value, args: &[&str], pools: &[(&str, &str)]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(|x| x.to_string()));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let pairs = l
        .disks
        .iter()
        .map(|d| (d.name.clone(), d.name.clone()))
        .collect();
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs,
            pool_names: pools
                .iter()
                .map(|(s, h)| (s.to_string(), h.to_string()))
                .collect(),
            ..Mapping::default()
        },
    )
}

/// V without its backup sources, as an older bko-holt dumped it.
fn older_dump(v: &Value) -> Value {
    let mut v = v.clone();
    let Value::Obj(st) = member(&mut v, "storage") else {
        unreachable!()
    };
    st.retain(|(k, _)| k != "backup_sources");
    v
}

/// V with the pool NAME's bootfs DS.
fn with_bootfs(v: &Value, name: &str, ds: &str) -> Value {
    let mut v = v.clone();
    let Some(Value::Arr(pools)) = v.at_mut(&["storage", "zfs", "tools", "imported_pools"]) else {
        unreachable!()
    };
    let p = pools
        .iter_mut()
        .find(|p| p.get_str("name") == Some(name))
        .unwrap();
    member(p, "properties").put("bootfs", ds);
    v
}

/// V with KEY of the dataset DS as X.
fn with_dataset(v: &Value, ds: &str, key: &str, x: impl Into<Value>) -> Value {
    let mut v = v.clone();
    let Some(Value::Arr(list)) = v.at_mut(&["storage", "zfs", "tools", "datasets"]) else {
        unreachable!()
    };
    list.iter_mut()
        .find(|d| d.get_str("name") == Some(ds))
        .unwrap()
        .put(key, x);
    v
}

/// V with OLD for NEW in every dataset's name, wherever it stands.
fn renamed(v: &Value, old: &str, new: &str) -> Value {
    crate::json::parse(&v.pretty().replace(old, new)).unwrap()
}

const OI_EMPTY: &str = "boot environment openindiana (rpool/ROOT/openindiana) isn't the booted one: it comes back as an empty plain dataset (only the booted BE is restored)";

/// Whether MOUNTS (a mount stage's text) mounts the dataset DS anywhere.
fn mounts_dataset(mounts: &str, ds: &str) -> bool {
    mounts
        .lines()
        .any(|l| l.split(' ').any(|w| w == ds) && !l.starts_with("mkdir"))
}

/// An older dump, with no backup sources: the inactive BE is made and comes
/// back empty, with its note, as before.
#[test]
fn openindiana_older_dump() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let b = openindiana_load(&older_dump(&v), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (f, m) = (stage_text(&b, Stage::Format), stage_text(&b, Stage::Mount));
    for ds in ["rpool/ROOT/openindiana", "rpool/ROOT/openindiana/var"] {
        assert!(f.contains(&format!(" {ds}\n")), "{f}");
        assert!(!mounts_dataset(&m, ds), "{m}");
    }
    assert!(m.contains("zfs mount -O rpool/ROOT/openindiana-1\n"), "{m}");
    assert_eq!(be_notes(&b), [OI_EMPTY]);
    assert!(
        !plan_text(&openindiana_load(&older_dump(&v), &["--repo", "/srv/r"]))
            .replace("'!/var/run/bko-be", "")
            .contains("bko-be")
    );
}

/// An inactive BE and its /var recorded as mounted, with no sources (an
/// older dump under `beadm mount`, or a busy BE in a dump of now): neither
/// is mounted, over the booted one's `/` and /var or anywhere.
#[test]
fn openindiana_inactive_be_never_at_the_booted_ones_mount_points() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let mut v = older_dump(&v);
    for ds in ["rpool/ROOT/openindiana", "rpool/ROOT/openindiana/var"] {
        v = with_dataset(&v, ds, "mounted", "yes");
    }
    // As beadm mount has it, too.
    let mut moved = with_dataset(&v, "rpool/ROOT/openindiana", "mountpoint", "/mnt/old");
    moved = with_dataset(
        &moved,
        "rpool/ROOT/openindiana/var",
        "mountpoint",
        "/mnt/old/var",
    );
    for v in [v, moved] {
        let b = openindiana_load(&v, &[]);
        let m = stage_text(&b, Stage::Mount);
        assert!(
            m.contains("zfs mount -O rpool/ROOT/openindiana-1\n")
                && m.contains("zfs mount -O rpool/ROOT/openindiana-1/var\n")
                && !mounts_dataset(&m, "rpool/ROOT/openindiana")
                && !mounts_dataset(&m, "rpool/ROOT/openindiana/var"),
            "{m}"
        );
        assert_eq!(be_notes(&b), [OI_EMPTY]);
    }
}

/// An activation awaiting its reboot, the bootfs's BE restored from its
/// sources: format makes the booted one the bootfs; the boot stage the
/// activated one, before its unmounts, if its files are there.
#[test]
fn openindiana_pending_activation() {
    use crate::load::Stage;
    for uefi in [true, false] {
        let (v, _) = openindiana_plan(uefi);
        let v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
        let b = openindiana_load(&v, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let f = stage_text(&b, Stage::Format);
        assert!(
            f.contains("zpool set bootfs=rpool/ROOT/openindiana-1 rpool\n")
                && f.matches("bootfs=").count() == 1,
            "{f}"
        );
        let m = stage_text(&b, Stage::Mount);
        assert!(
            m.contains("zfs mount -O rpool/ROOT/openindiana-1\n")
                && !m.contains("zfs mount -O rpool/ROOT/openindiana\n")
                && m.contains(" zfs-mount rpool/ROOT/openindiana "),
            "{m}"
        );
        let boot = scripts_of(&b, Stage::Boot);
        let be = "/mnt/bko-target/var/run/bko-be/openindiana";
        assert_eq!(
            boot[0],
            format!(
                "[ \"$(zfs get -H -o value mounted rpool/ROOT/openindiana)\" = yes ] || exit 0; [ \"$(zpool get -H -o value bootfs rpool)\" != rpool/ROOT/openindiana ] || exit 0; if [ -e {be}/etc ] && [ -e {be}/platform/i86pc ] && [ \"$(zfs get -H -o value mounted rpool/ROOT/openindiana/var)\" = yes ] && [ \"$(/usr/gnu/bin/stat -c %s {be}/var)\" -gt 2 ]; then zpool set bootfs=rpool/ROOT/openindiana rpool; else echo 'warning: boot environment openindiana (rpool/ROOT/openindiana), activated on the source, didn'\\''t come back whole: the bootfs of pool rpool stays rpool/ROOT/openindiana-1' >&2; fi"
            )
        );
        assert!(boot[1].contains("umount"), "{boot:?}");
        let bios = if uefi {
            ""
        } else {
            ", and installboot's boot blocks are the booted one's"
        };
        assert!(
            be_notes(&b).contains(
                &format!("ZFS pool rpool: its bootfs was rpool/ROOT/openindiana, activated on the source and not rebooted into (rpool/ROOT/openindiana-1 was booted): the boot stage makes it the bootfs again once its files are seen to be there, so the restored machine boots it next, as the source would have{bios}; else the bootfs stays rpool/ROOT/openindiana-1").as_str()
            ),
            "{:?}",
            be_notes(&b)
        );
        assert!(!be_notes(&b).contains(&OI_EMPTY));
    }
}

/// A pending activation whose BE isn't restored (an older dump, a key not
/// loaded, --no-inactive-bes): the bootfs is the booted one, and stays it.
#[test]
fn openindiana_pending_activation_without_its_be() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
    let old = older_dump(&v);
    let mut locked = with_dataset(&old, "rpool/ROOT/openindiana", "keystatus", "unavailable");
    let (_, src, w) = crate::zfs_be::dump_sources_illumos(locked.get("storage").unwrap());
    assert!(src.is_empty(), "{src:?}");
    assert!(
        w[0].contains("is encrypted and its key isn't loaded")
            && w[1].contains("a backup has no source for rpool/ROOT/openindiana"),
        "{w:?}"
    );
    member(&mut locked, "storage").put("backup_sources", Vec::<Value>::new());
    for (v, args, why) in [
        (&old, &[][..], "isn't in the backup"),
        (&locked, &[][..], "isn't in the backup"),
        (
            &v,
            &["--no-inactive-bes"][..],
            "isn't restored (--no-inactive-bes)",
        ),
    ] {
        let b = openindiana_load(v, args);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let all: String = Stage::ALL.iter().map(|x| stage_text(&b, *x)).collect();
        assert!(
            all.contains("zpool set bootfs=rpool/ROOT/openindiana-1 rpool\n")
                && all.matches("bootfs=").count() == 1
                && !mounts_dataset(&stage_text(&b, Stage::Mount), "rpool/ROOT/openindiana")
                && !all.contains("bko-be"),
            "{all}"
        );
        assert_eq!(
            be_notes(&b),
            [
                format!("ZFS pool rpool: its bootfs rpool/ROOT/openindiana {why}: the bootfs is set to the booted rpool/ROOT/openindiana-1").as_str(),
                OI_EMPTY,
            ]
        );
    }
}

/// The boot stage's pending and unmount scripts, run by sh on stand-ins for
/// the pool: a whole BE becomes the bootfs, once; one that came back without
/// a file it boots by, or with an empty /var, doesn't, with a warning; a
/// second run (all unmounted) says and changes nothing.
#[test]
fn openindiana_pending_activation_scripts() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
    let t = Tree::new("scn-oi-pending");
    // Each dataset is mounted while its file under mnt/ is there; `stat`
    // gives a directory's entries as ZFS does.
    let root = t.root().to_string_lossy().into_owned();
    let tool = |name: &str, body: &str| {
        use std::os::unix::fs::PermissionsExt;
        t.file(&format!("/bin/{name}"), format!("#!/bin/sh\n{body}\n"));
        std::fs::set_permissions(
            t.p(&format!("/bin/{name}")),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    };
    tool(
        "zfs",
        &format!("[ -e '{root}/mnt/'$(echo $6 | tr / _) ] && echo yes || echo no"),
    );
    tool(
        "zpool",
        &format!(
            "case $1 in get) cat '{root}/bootfs';; set) echo ${{2#bootfs=}} > '{root}/bootfs';; esac"
        ),
    );
    tool("stat", "echo $(($(ls -A \"$3\" | wc -l) + 2))");
    tool(
        "umount",
        &format!(
            "case $1 in */var) rm '{root}/mnt/rpool_ROOT_openindiana_var';; *) rm '{root}/mnt/rpool_ROOT_openindiana';; esac"
        ),
    );
    let target = format!("{root}/target");
    let b = openindiana_load(&v, &["--target", &target]);
    let scripts: Vec<String> = scripts_of(&b, Stage::Boot)[..3]
        .iter()
        .map(|s| s.replace("/usr/gnu/bin/stat", "stat"))
        .collect();
    // One run of the three: the bootfs after it, and what it said.
    let run = || -> (String, String) {
        let mut said = String::new();
        for s in &scripts {
            let o = std::process::Command::new("sh")
                .args(["-c", s])
                .env("PATH", format!("{root}/bin:/usr/bin:/bin"))
                .output()
                .unwrap();
            assert!(o.status.success(), "{s}: {o:?}");
            said.push_str(&String::from_utf8_lossy(&o.stderr));
        }
        let bootfs = std::fs::read_to_string(t.p("/bootfs")).unwrap();
        (bootfs.trim().to_string(), said)
    };
    let (booted, old) = ("rpool/ROOT/openindiana-1", "rpool/ROOT/openindiana");
    let be = "/target/var/run/bko-be/openindiana";
    for (files, bootfs, says) in [
        (
            &["etc/release", "platform/i86pc/kernel", "var/adm/x"][..],
            old,
            &[][..],
        ),
        (
            &["etc/release", "var/adm/x"],
            booted,
            &["didn't come back whole: the bootfs of pool rpool stays rpool/ROOT/openindiana-1"],
        ),
        (
            &["etc/release", "platform/i86pc/kernel"],
            booted,
            &[
                "didn't come back whole",
                "openindiana's var came back empty",
            ],
        ),
        (
            &[],
            booted,
            &[
                "didn't come back whole",
                "openindiana's var came back empty",
                "boot environment openindiana came back empty",
            ],
        ),
    ] {
        let _ = std::fs::remove_dir_all(t.p("/target"));
        t.dir(&format!("{be}/var"));
        for f in files {
            t.file(&format!("{be}/{f}"), "x");
        }
        t.file("/bootfs", booted)
            .file("/mnt/rpool_ROOT_openindiana", "")
            .file("/mnt/rpool_ROOT_openindiana_var", "");
        let (now, said) = run();
        assert_eq!(now, bootfs, "{files:?}: {said}");
        assert_eq!(said.lines().count(), says.len(), "{files:?}: {said}");
        for w in says {
            assert!(said.contains(w), "{files:?}: {said}");
        }
        assert!(!t.p("/mnt/rpool_ROOT_openindiana").exists());
        // Again, with nothing mounted: the same bootfs, and nothing said.
        assert_eq!(run(), (bootfs.to_string(), String::new()), "{files:?}");
    }
    // Stopped after its first unmount: the bootfs is set, /var is gone.
    for f in ["etc/release", "platform/i86pc/kernel"] {
        t.file(&format!("{be}/{f}"), "x");
    }
    t.file("/bootfs", old)
        .file("/mnt/rpool_ROOT_openindiana", "");
    assert_eq!(run(), (old.to_string(), String::new()));
}

/// A BE's dataset below another (BE/var/log, of BE/var): the mount point
/// the mount stage made for it isn't a file of BE/var's, so one that came
/// back with nothing else is empty, and no bootfs.
#[test]
fn openindiana_nested_be_datasets() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let mut v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
    let nested = |list: &Value, from: &str, names: &[&str]| -> Vec<Value> {
        let mut all = list.as_array().unwrap().to_vec();
        let of = |k: &str| {
            list.as_array()
                .unwrap()
                .iter()
                .find(|d| d.get_str(k) == Some(from))
                .unwrap()
                .clone()
        };
        for n in names {
            let k = if from.starts_with("/") {
                "path"
            } else {
                "name"
            };
            let mut d = of(k);
            let ds = format!("rpool/ROOT/openindiana/var{n}");
            if k == "path" {
                d.put("path", format!("{from}{n}"));
                d.put("source", ds.as_str());
                member(&mut d, "mount").put("device", ds);
            } else {
                d.put("name", ds);
                d.put("mountpoint", format!("/var{n}"));
            }
            all.push(d);
        }
        all
    };
    // (/var/share has no dataset of its own: one directory, made for two.)
    let more = ["/log", "/share/a", "/share/b"];
    let sets = nested(
        v.at(&["storage", "zfs", "tools", "datasets"]).unwrap(),
        "rpool/ROOT/openindiana/var",
        &more,
    );
    let srcs = nested(
        v.at(&["storage", "backup_sources"]).unwrap(),
        "/var/run/bko-be/openindiana/var",
        &more,
    );
    v.at_mut(&["storage", "zfs", "tools"])
        .unwrap()
        .put("datasets", sets);
    member(&mut v, "storage").put("backup_sources", srcs);
    let boot = scripts_of(&openindiana_load(&v, &[]), Stage::Boot);
    let be = "/mnt/bko-target/var/run/bko-be/openindiana/var";
    let test = |p: &str, n: usize| format!("[ \"$(/usr/gnu/bin/stat -c %s {be}{p})\" -gt {n} ]");
    assert!(
        boot[0].contains(&test("", 4)) && boot[0].contains(&test("/log", 2)),
        "{boot:?}"
    );
    let var = boot
        .iter()
        .find(|s| s.ends_with(&format!("umount {be}; }}")))
        .unwrap();
    assert!(var.contains(&test("", 4)), "{var}");
    let log = boot
        .iter()
        .find(|s| s.ends_with(&format!("umount {be}/log; }}")))
        .unwrap();
    assert!(log.contains(&test("/log", 2)), "{log}");
    // Run, with only the mount points there, and with a file more.
    let t = Tree::new("scn-oi-nested");
    let root = t.root().to_string_lossy().into_owned();
    t.dir("/d/log").dir("/d/share");
    let run = || {
        let s = test("", 4).replace(be, &format!("{root}/d")).replace(
            "/usr/gnu/bin/stat -c %s",
            "n() { echo $(($(ls -A \"$1\" | wc -l) + 2)); }; n",
        );
        std::process::Command::new("sh")
            .args(["-c", &s])
            .status()
            .unwrap()
            .success()
    };
    assert!(!run());
    t.dir("/d/adm");
    assert!(run());
}

/// `OmniOS`' inactive BEs: omnios58's, legacy, by the system's mount; its
/// own names kept where they have colons, and one whose clone direction is
/// the other way (omnios60's, after a promote).
#[test]
fn omnios_inactive_bes() {
    use crate::load::Stage;
    let with_sources = |v: &Value| {
        let mut v = v.clone();
        let (_, src, _) = crate::zfs_be::dump_sources_illumos(v.get("storage").unwrap());
        assert!(!src.is_empty());
        let list: Vec<Value> = src
            .iter()
            .map(crate::report::BackupSource::to_json)
            .collect();
        member(&mut v, "storage").put("backup_sources", list);
        v
    };
    // The inactive BE's a clone of the booted one's snapshot, and legacy.
    let v = with_sources(&corpus_dump("omnios58"));
    let b = illumos_load(&v, &[], &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = stage_text(&b, Stage::Mount);
    let at = "/mnt/bko-target/var/run/bko-be/omnios-r151058";
    assert!(
        m.ends_with(&format!(
            "mkdir -p {at}\nmount -F zfs rpool/ROOT/omnios-r151058 {at}\n"
        )),
        "{m}"
    );
    assert!(
        m.contains("zfs mount -O rpool/ROOT/omnios-r151058y\n")
            && m.matches("rpool/ROOT/").count() == 2,
        "{m}"
    );
    assert_eq!(
        be_notes(&b),
        [
            "ZFS: omnios-r151058 (rpool/ROOT/omnios-r151058) was a clone of omnios-r151058y's snapshots; it comes back as a full copy (no snapshot is remade)",
            "ZFS pool rpool: the inactive boot environments come back as full copies: about 398 MiB more than on the source",
        ]
    );
    // The same, its name with colons and the pool under another name here.
    let v = renamed(
        &corpus_dump("omnios58"),
        "omnios-r151058\"",
        "omnios-2026:11:03\"",
    );
    let b = illumos_load(&with_sources(&v), &[], &[("rpool", "rpool-bko")]);
    let m = stage_text(&b, Stage::Mount);
    let at = "/mnt/bko-target/var/run/bko-be/omnios-2026:11:03";
    assert!(
        m.contains(&format!(
            "mount -F zfs rpool-bko/ROOT/omnios-2026:11:03 {at}\n"
        )) && m.contains("zfs mount -O rpool-bko/ROOT/omnios-r151058y\n"),
        "{m}"
    );
    let boot = scripts_of(&b, Stage::Boot);
    assert!(
        boot[0].starts_with(
            "! [ \"$(zfs get -H -o value mounted rpool-bko/ROOT/omnios-2026:11:03)\" = yes ] || "
        ) && boot[0].ends_with(&format!("umount {at}; }}")),
        "{boot:?}"
    );
    // Booted the legacy one, the bootfs the one at `/`: `/` is the booted one's.
    let v = with_bootfs(&v, "rpool", "rpool/ROOT/omnios-2026:11:03");
    let v = with_sources(&v);
    let b = illumos_load(&v, &[], &[("rpool", "rpool-bko")]);
    let f = stage_text(&b, Stage::Format);
    assert!(
        f.contains("zpool set bootfs=rpool-bko/ROOT/omnios-r151058y rpool-bko\n"),
        "{f}"
    );
    assert!(
        scripts_of(&b, Stage::Boot)[0]
            .contains("then zpool set bootfs=rpool-bko/ROOT/omnios-2026:11:03 rpool-bko; else"),
    );
    // omnios60: the inactive one mounts by zfs-mount, the booted, legacy
    // one at the target.
    let v = corpus_dump("omnios60");
    let b = illumos_load(&v, &[], &[]);
    let m = stage_text(&b, Stage::Mount);
    let at = "/mnt/bko-target/var/run/bko-be/omnios-r151060-backup-1";
    assert!(
        m.contains("mount -F zfs rpool/ROOT/omnios-r151060 /mnt/bko-target\n")
            && m.ends_with(&format!(
                "mkdir -p {at}\n{} zfs-mount rpool/ROOT/omnios-r151060-backup-1 {at}\n",
                this_program()
            )),
        "{m}"
    );
    // Its activation pending: still the booted legacy one at `/`.
    let v = with_bootfs(&v, "rpool", "rpool/ROOT/omnios-r151060-backup-1");
    for v in [older_dump(&v), v] {
        let m = stage_text(&illumos_load(&v, &[], &[]), Stage::Mount);
        assert!(
            m.contains("mount -F zfs rpool/ROOT/omnios-r151060 /mnt/bko-target\n")
                && !m.contains("zfs mount -O rpool/ROOT/"),
            "{m}"
        );
    }
    // And a legacy bootfs of a machine booted from another legacy one.
    let mut v = with_dataset(
        &corpus_dump("omnios60"),
        "rpool/ROOT/omnios-r151060-backup-1",
        "mountpoint",
        "legacy",
    );
    v = with_bootfs(&v, "rpool", "rpool/ROOT/omnios-r151060-backup-1");
    // (with its sources, the other one's mounted too, the system's way)
    let other = format!("mount -F zfs rpool/ROOT/omnios-r151060-backup-1 {at}\n");
    for (v, bes) in [(older_dump(&v), 1), (with_sources(&v), 2)] {
        let m = stage_text(&illumos_load(&v, &[], &[]), Stage::Mount);
        assert!(
            m.contains("mount -F zfs rpool/ROOT/omnios-r151060 /mnt/bko-target\n")
                && m.matches("rpool/ROOT/").count() == bes
                && m.ends_with(&other) == (bes == 2),
            "{m}"
        );
    }
}

/// A second pool: its own bootfs is set as recorded, whatever is booted
/// (its datasets are the only ones `zpool set bootfs` takes), and the
/// restored boot environments' zpool.cache is said of it.
#[test]
fn openindiana_two_pools() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let mut v = with_bootfs(&v, "rpool", "rpool/ROOT/openindiana");
    let Some(Value::Arr(pools)) = v.at_mut(&["storage", "zfs", "tools", "imported_pools"]) else {
        unreachable!()
    };
    let mut other = pools[0].clone();
    other.put("name", "oldpool");
    member(&mut other, "properties").put("bootfs", "oldpool/ROOT/was");
    pools.push(other);
    let says = "the restored boot environments keep the source's zpool.cache: after booting one, data pools (oldpool) may need `zpool import`";
    for (v, noted) in [(older_dump(&v), false), (v.clone(), true)] {
        let b = openindiana_load(&v, &[]);
        let f = stage_text(&b, Stage::Format);
        assert!(
            f.contains("zpool set bootfs=rpool/ROOT/openindiana-1 rpool\n")
                && f.contains("zpool set bootfs=oldpool/ROOT/was oldpool\n"),
            "{f}"
        );
        assert_eq!(b.notes.iter().any(|n| n == says), noted);
    }
    // --pools rpool: nothing of oldpool's BE, its directory neither, is
    // restored; rpool's is, into its mount.
    let hinted = crate::json::parse(
        r#"{"path":"/var/run/bko-be/was","from":null,"device":null,"fstype":"zfs","source":"oldpool/ROOT/was","subvol":null,"mount":{"device":"oldpool/ROOT/was","fstype":"zfs","options":"ro"}}"#,
    )
    .unwrap();
    for alone in [false, true] {
        let mut v = v.clone();
        let mut list = arr(&v, &["storage", "backup_sources"]).to_vec();
        list.retain(|b| !(alone && b.get("mount").is_some()));
        list.push(hinted.clone());
        member(&mut v, "storage").put("backup_sources", list);
        let l = crate::load::layout::Layout::from_json(v).unwrap();
        let v = l.only_pools(&["rpool".to_string()]).layout.v;
        let b = openindiana_load(&v, &["--pools", "rpool", "--repo", "/srv/r"]);
        assert!(!stage_text(&b, Stage::Mount).contains("oldpool"));
        let globs = restore_globs(&b);
        assert!(globs.contains(&"!/var/run/bko-be/was/**".to_string()));
        if alone {
            assert_eq!(globs[..2], ["!/var/run/bko-be/**", "!/var/run/bko-be"]);
        } else {
            assert_eq!(globs[..4], OI_BE_GLOBS);
        }
        assert!(
            !globs[1..]
                .iter()
                .any(|g| !g.starts_with('!') && !g.starts_with("/var/run/bko-be/openindiana")),
            "{globs:?}"
        );
    }
}

/// The restore's globs for `openindiana`'s inactive BE, mounted.
const OI_BE_GLOBS: [&str; 4] = [
    "**",
    "!/var/run/bko-be/**",
    "/var/run/bko-be/openindiana",
    "/var/run/bko-be/openindiana/**",
];

/// The globs the restore runs with, in order: its `--glob`s or its glob
/// file's lines.
fn restore_globs(b: &crate::load::commands::Built) -> Vec<String> {
    let st = b.stage(crate::load::Stage::Restore);
    if let Some(c) = st
        .iter()
        .find(|c| c.write.as_deref().is_some_and(|w| w.ends_with(".globs")))
    {
        return c
            .stdin
            .as_deref()
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect();
    }
    st.iter()
        .flat_map(|c| c.argv.windows(2))
        .filter(|w| w[0] == "--glob")
        .map(|w| w[1].clone())
        .collect()
}

/// The restore on illumos: the BEs mounted first (again, if the boot stage
/// has unmounted them since), by zfs-mount, which takes a mounted one as it
/// is; then the archiver, kept to the BEs mounted, whatever the snapshot has.
#[test]
fn openindiana_restore_keeps_to_the_mounted_bes() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let lines = |b: &crate::load::commands::Built| {
        stage_text(b, Stage::Restore)
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let b = openindiana_load(&v, &["--repo", "/srv/r"]);
    let got = lines(&b);
    let at = "/mnt/bko-target/var/run/bko-be/openindiana";
    let me = this_program();
    assert_eq!(
        got[..4],
        [
            format!("mkdir -p {at}"),
            format!("{me} zfs-mount rpool/ROOT/openindiana {at}"),
            format!("mkdir -p {at}/var"),
            format!("{me} zfs-mount rpool/ROOT/openindiana/var {at}/var"),
        ]
    );
    // Then rustic-bko's empty profile (load/archprofile.rs) and the
    // archiver.
    let profile = crate::load::archprofile::path();
    assert_eq!(
        got[4..8],
        [
            format!("mkdir -p -m 700 {}", crate::load::RUN_DIR),
            format!("cat > {profile} <<'EOF'"),
            String::new(),
            "EOF".to_string(),
        ]
    );
    assert!(got.len() == 9 && got[8].contains("rustic-bko -P "), "{got:?}");
    assert_eq!(restore_globs(&b)[..4], OI_BE_GLOBS);
    // A legacy one too, by the pool's name here: `mount -F zfs` refuses a
    // dataset that's mounted already.
    let mut l = corpus_dump("omnios58");
    let (_, src, _) = crate::zfs_be::dump_sources_illumos(l.get("storage").unwrap());
    let list: Vec<Value> = src
        .iter()
        .map(crate::report::BackupSource::to_json)
        .collect();
    member(&mut l, "storage").put("backup_sources", list);
    let b = illumos_load(&l, &["--repo", "/srv/r"], &[("rpool", "rpool-bko")]);
    let at = "/mnt/bko-target/var/run/bko-be/omnios-r151058";
    assert_eq!(
        lines(&b)[..2],
        [
            format!("mkdir -p {at}"),
            format!("{me} zfs-mount rpool-bko/ROOT/omnios-r151058 {at}"),
        ]
    );
    // An older layout, and a newer backup's BEs: none of their files.
    let b = openindiana_load(&older_dump(&v), &["--repo", "/srv/r"]);
    assert_eq!(lines(&b).len(), 5);
    assert_eq!(
        restore_globs(&b)[..2],
        ["!/var/run/bko-be/**", "!/var/run/bko-be"]
    );
    // Elsewhere nothing of this.
    let b = illumos_load(&corpus_dump("freebsd14"), &["--repo", "/srv/r"], &[]);
    let globs = restore_globs(&b);
    assert!(
        !globs.is_empty() && !globs.iter().any(|g| g.contains("bko-be") || g == "**"),
        "{globs:?}"
    );
    // By hand it's said.
    let by_hand = |v: &Value, args: &[&str]| -> Vec<String> {
        openindiana_load(v, args)
            .stage(Stage::Restore)
            .iter()
            .filter_map(|c| c.why.clone())
            .filter(|w| w.contains("bko-be"))
            .collect()
    };
    let none = "no --repo: leave out /var/run/bko-be too (boot environments that aren't booted: none is mounted for the restore)";
    assert_eq!(by_hand(&v, &["--no-inactive-bes"]), [none]);
    assert_eq!(by_hand(&older_dump(&v), &[]), [none]);
    assert_eq!(
        by_hand(&v, &[]),
        [
            "no --repo: of /var/run/bko-be, restore only /var/run/bko-be/openindiana (mounted by the mount stage, unmounted by the boot stage), and only while mounted"
        ]
    );
}

/// Files the boot stage finds in a mount point it has unmounted (a restore
/// by hand, not mounted) are a warning each, and it goes on; /var/run keeps
/// its time.
#[test]
fn openindiana_leftover_be_files_are_a_warning() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let t = Tree::new("scn-oi-left");
    let root = t.root().to_string_lossy().into_owned();
    let target = format!("{root}/target");
    let b = openindiana_load(&v, &["--target", &target]);
    let scripts: Vec<String> = scripts_of(&b, Stage::Boot)[2..4]
        .iter()
        .map(|s| s.replace(RUN_DIR, &root))
        .collect();
    for left in [true, false] {
        t.dir("/target/var/run/bko-be/openindiana");
        if left {
            t.file("/target/var/run/bko-be/openindiana/etc", "x");
        } else {
            std::fs::remove_file(t.p("/target/var/run/bko-be/openindiana/etc")).unwrap();
        }
        let was = std::fs::metadata(t.p("/target/var/run"))
            .unwrap()
            .modified()
            .unwrap();
        for (s, at) in scripts.iter().zip(["bko-be/openindiana", "bko-be"]) {
            let o = std::process::Command::new("sh")
                .args(["-c", s])
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&o.stderr).into_owned();
            assert!(o.status.success(), "{s}: {said}");
            let warned = said.contains(&format!(
                "warning: {target}/var/run/{at} isn't empty, so it stays"
            ));
            assert_eq!(warned, left, "{said}");
        }
        assert_eq!(t.p("/target/var/run/bko-be").exists(), left);
        assert!(!t.p("/runref").exists());
        assert_eq!(
            std::fs::metadata(t.p("/target/var/run"))
                .unwrap()
                .modified()
                .unwrap(),
            was
        );
    }
}

/// A boot stage that stopped after its unmounts (bootadm failed): the tree
/// is still mounted and restored, so `--through boot` runs boot again and
/// no mount stage, whose `zfs mount` would refuse what's mounted.
#[test]
fn openindiana_boot_stage_stopped_after_its_unmounts() {
    use crate::load::{Parsed, Stage, layout::Layout, status};
    let (v, _) = openindiana_plan(true);
    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) =
        crate::load::parse_args(&["l.json", "--map", "c3t0d0=c3t0d0"].map(String::from))
    else {
        unreachable!()
    };
    let (t, runner) = openindiana(true);
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let state = |sys: &Sys, st: Stage| {
        let (rows, _) = status::rows(&l, &o, sys);
        let r = rows.into_iter().find(|r| r.0 == st).unwrap();
        (r.1, r.2)
    };
    // (What status reads mounts from is the system's it was built for; only
    // the mount points matter here.)
    let mount_list = |points: &[&str]| {
        let mut mnttab = String::from("x\t/\tufs\trw\t0\n");
        let mut mountinfo = String::new();
        for (i, at) in points.iter().enumerate() {
            let n = 40 + i;
            mnttab.push_str(&format!("ds{i}\t{at}\tzfs\trw\t0\n"));
            mountinfo.push_str(&format!("{n} 1 0:{n} / {at} rw - zfs ds{i} rw\n"));
        }
        t.file("/etc/mnttab", mnttab)
            .file("/proc/self/mountinfo", mountinfo)
            .file("/proc/swaps", "");
    };
    // Nothing mounted yet: not partly.
    mount_list(&[]);
    let (st, why) = state(&sys, Stage::Mount);
    assert_eq!(st, status::State::NotDone, "{why}");
    let live: Vec<String> = OI_LIVE
        .iter()
        .map(|(at, _)| format!("/mnt/bko-target{}", at.trim_end_matches('/')))
        .collect();
    mount_list(&live.iter().map(String::as_str).collect::<Vec<_>>());
    t.file("/mnt/bko-target/etc/vfstab", "#device\n");
    assert!(!sys.exists(&status::boot_marker()));
    for (st, want) in [
        (Stage::Mount, status::State::Done),
        (Stage::Restore, status::State::Done),
        (Stage::Boot, status::State::NotDone),
        (Stage::Close, status::State::NotDone),
    ] {
        let (got, why) = state(&sys, st);
        assert_eq!(got, want, "{st:?}: {why}");
    }
    // A BE mounted alone is no part of the tree.
    mount_list(&["/mnt/bko-target/var/run/bko-be/openindiana"]);
    let (got, why) = state(&sys, Stage::Mount);
    assert_eq!(got, status::State::NotDone, "{why}");
}

/// --no-inactive-bes: the BE is made and comes back empty, its backup's
/// files aren't restored, and nothing of it is mounted; only illumos has it.
#[test]
fn openindiana_no_inactive_bes() {
    use crate::load::Stage;
    let (v, _) = openindiana_plan(true);
    let b = openindiana_load(&v, &["--repo", "/srv/r", "--no-inactive-bes"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(be_notes(&b), [OI_EMPTY]);
    assert!(
        !stage_text(&b, Stage::Mount).contains("bko-be")
            && !stage_text(&b, Stage::Boot).contains("bko-be")
    );
    assert_eq!(
        restore_globs(&b)[..2],
        ["!/var/run/bko-be/**", "!/var/run/bko-be"]
    );
    assert!(!stage_text(&b, Stage::Restore).contains("zfs-mount"));
    // Elsewhere it's refused.
    let b = illumos_load(&corpus_dump("freebsd14"), &["--no-inactive-bes"], &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p == "--no-inactive-bes is for an illumos layout's boot environments; this layout isn't illumos'"),
        "{:?}",
        b.problems
    );
}

/// The full copies' room: none said when they take little more, a note above
/// 64 MiB, a problem where they don't fit, which --no-inactive-bes lifts.
#[test]
fn openindiana_full_copies_room() {
    const GIB: u64 = 1 << 30;
    let (v, _) = openindiana_plan(true);
    // rpool: 4 GiB used (2 of them ROOT's), FREE left.  Each BE's root is
    // 1.5 GiB, and the booted one is a clone: it shares all but a little.
    let plan = |referenced: u64, free: u64, args: &[&str]| {
        let mut v = v.clone();
        for (ds, k, x) in [
            ("rpool", "used", 4 * GIB),
            ("rpool", "available", free),
            ("rpool/ROOT", "used", 2 * GIB),
            ("rpool/ROOT/openindiana", "referenced", referenced),
            ("rpool/ROOT/openindiana-1", "referenced", referenced),
        ] {
            v = with_dataset(&v, ds, k, x);
        }
        let b = openindiana_load(&v, args);
        let notes: Vec<String> = be_notes(&b)
            .into_iter()
            .filter(|n| n.contains("full copies: about"))
            .map(str::to_string)
            .collect();
        (notes, b.problems.clone())
    };
    assert_eq!(plan(GIB, GIB, &[]), (vec![], vec![]));
    assert_eq!(plan(GIB + (20 << 20), GIB, &[]), (vec![], vec![]));
    assert_eq!(
        plan(GIB + GIB / 2, 10 * GIB, &[]),
        (
            vec!["ZFS pool rpool: the inactive boot environments come back as full copies: about 1 GiB more than on the source".to_string()],
            vec![]
        )
    );
    // (The swap zvol keeps its own 1.0 GiB; the dump zvol's 1000 bytes.)
    let (notes, problems) = plan(4 * GIB, GIB, &[]);
    assert_eq!(notes, Vec::<String>::new());
    assert_eq!(
        problems,
        [
            "ZFS pool rpool: the boot environments that aren't booted come back as full copies, and with them the pool needs about 8 GiB, of the 5 GiB it has; give --no-inactive-bes to restore without them (they come back empty), or destroy those not needed (beadm destroy), dump and back up again"
        ]
    );
    assert_eq!(plan(4 * GIB, GIB, &["--no-inactive-bes"]), (vec![], vec![]));
}

/// A zone's boot environment, which no source reaches: noted.
#[test]
fn openindiana_zone_bes_noted() {
    let (v, _) = openindiana_plan(true);
    let mut v = v.clone();
    let Some(Value::Arr(list)) = v.at_mut(&["storage", "zfs", "tools", "datasets"]) else {
        unreachable!()
    };
    let mut z = list
        .iter()
        .find(|d| d.get_str("name") == Some("rpool/ROOT/openindiana"))
        .unwrap()
        .clone();
    z.put("name", "rpool/zones/web/ROOT/zbe-1");
    z.put("mountpoint", "legacy");
    member(&mut z, "properties").put(
        "org.opensolaris.libbe:parentbe",
        crate::json::Obj::new()
            .set("value", "01d1a000-0000-4000-8000-000000000005")
            .set("source", "local"),
    );
    list.push(z);
    assert!(
        be_notes(&openindiana_load(&v, &[])).contains(
            &"zone boot environment rpool/zones/web/ROOT/zbe-1 of boot environment openindiana isn't in the backup: it comes back empty"
        )
    );
}

/// `storage.backup_sources` of V: each path, its `from`, dataset and the
/// mount's command.
fn illumos_sources(v: &Value) -> Vec<(String, Option<String>, String, Option<String>)> {
    arr(v, &["storage", "backup_sources"])
        .iter()
        .map(|b| {
            let str_of = |k: &str| b.get(k).and_then(Value::as_str).map(str::to_string);
            let cmd = b
                .at(&["mount", "command"])
                .and_then(Value::as_array)
                .map(|c| {
                    c.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                });
            (
                str_of("path").unwrap(),
                str_of("from"),
                str_of("source").unwrap(),
                cmd,
            )
        })
        .collect()
}

/// The live mounts of `openindiana`'s machine as backup sources.
const OI_LIVE: [(&str, &str); 6] = [
    ("/", "rpool/ROOT/openindiana-1"),
    ("/export", "rpool/export"),
    ("/export/home", "rpool/export/home"),
    ("/export/home/tester", "rpool/export/home/tester"),
    ("/rpool", "rpool"),
    ("/var", "rpool/ROOT/openindiana-1/var"),
];

fn oi_live_sources() -> Vec<(String, Option<String>, String, Option<String>)> {
    OI_LIVE
        .iter()
        .map(|(p, ds)| (p.to_string(), Some(p.to_string()), ds.to_string(), None))
        .collect()
}

/// The inactive BE's two datasets as backup sources.
fn oi_be_sources() -> Vec<(String, Option<String>, String, Option<String>)> {
    ["", "/var"]
        .iter()
        .map(|c| {
            let (at, ds) = (
                format!("/var/run/bko-be/openindiana{c}"),
                format!("rpool/ROOT/openindiana{c}"),
            );
            let cmd = format!("bko-holt zfs-mount -r {ds} {at}");
            (at, None, ds, Some(cmd))
        })
        .collect()
}

/// `openindiana` with ROWS more in mnttab (source, mount point), their
/// datasets mounted=yes.
fn openindiana_mounting(rows: &[(&str, &str)]) -> (Tree, FakeRunner) {
    let (t, mut runner) = openindiana(true);
    let mut mnttab = std::fs::read_to_string(t.p("/etc/mnttab")).unwrap();
    let key = runner
        .answers
        .keys()
        .find(|k| k.starts_with("zfs list -H -p"))
        .unwrap()
        .clone();
    let mut list = runner.answers[&key].clone();
    for (ds, at) in rows {
        mnttab.push_str(&format!(
            "{ds}\t{at}\tzfs\tro,nodevices,nosetuid,nonbmand,noexec,xattr,atime,dev=4010009\t0\n"
        ));
        list = list
            .lines()
            .map(|l| {
                if l.starts_with(&format!("{ds}\t")) {
                    l.replacen("\tnoauto\tno\t", "\tnoauto\tyes\t", 1) + "\n"
                } else {
                    format!("{l}\n")
                }
            })
            .collect();
    }
    t.file("/etc/mnttab", &mnttab);
    runner.answers.insert(key, list);
    (t, runner)
}

/// What the dump says of each of rpool/ROOT's datasets' `mounted`.
fn oi_be_mounted(v: &Value) -> Vec<(&str, &str)> {
    arr(v, &["storage", "zfs", "tools", "datasets"])
        .iter()
        .filter(|d| s(d, &["name"]).starts_with("rpool/ROOT/"))
        .map(|d| (s(d, &["name"]), s(d, &["mounted"])))
        .collect()
}

/// The dump's backup sources on illumos: the live ZFS mounts, and the
/// inactive BE's root and /var at /var/run/bko-be, with the command that
/// mounts them.
#[test]
fn openindiana_backup_sources() {
    let (v, _) = openindiana_plan(true);
    let want = [oi_live_sources(), oi_be_sources()].concat();
    assert_eq!(illumos_sources(&v), want);
    let be = &arr(&v, &["storage", "backup_sources"])[6];
    assert_eq!(
        be.compact(),
        r#"{"path":"/var/run/bko-be/openindiana","from":null,"device":null,"fstype":"zfs","source":"rpool/ROOT/openindiana","subvol":null,"mount":{"device":"rpool/ROOT/openindiana","fstype":"zfs","options":"ro,nodevices,nosetuid,noexec","command":["bko-holt","zfs-mount","-r","rpool/ROOT/openindiana","/var/run/bko-be/openindiana"]},"note":"ZFS boot environment openindiana (not booted): a backup mounts it read-only here"}"#
    );
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// Dumped while a backup's mounts are up: the same sources, and the BE's
/// datasets recorded as not mounted, so that no load mounts them over the
/// booted BE's at `/` and /var.
#[test]
fn openindiana_dumped_with_the_be_mounted() {
    use crate::load::{Stage, commands::Cmd};
    let (t, runner) = openindiana_mounting(&[
        ("rpool/ROOT/openindiana", "/var/run/bko-be/openindiana"),
        (
            "rpool/ROOT/openindiana/var",
            "/var/run/bko-be/openindiana/var",
        ),
    ]);
    let (v, b) = openindiana_with(&t, runner);
    assert_eq!(
        illumos_sources(&v),
        [oi_live_sources(), oi_be_sources()].concat()
    );
    assert_eq!(
        oi_be_mounted(&v),
        [
            ("rpool/ROOT/openindiana", "no"),
            ("rpool/ROOT/openindiana/var", "no"),
            ("rpool/ROOT/openindiana-1", "yes"),
            ("rpool/ROOT/openindiana-1/var", "yes"),
        ]
    );
    // storage.mounts has them as they were.
    assert!(
        arr(&v, &["storage", "mounts"])
            .iter()
            .any(|m| s(m, &["target"]) == "/var/run/bko-be/openindiana/var")
    );
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        m.contains("zfs mount -O rpool/ROOT/openindiana-1\n")
            && !m.contains("zfs mount -O rpool/ROOT/openindiana\n")
            && !m.contains("zfs mount -O rpool/ROOT/openindiana/var\n"),
        "{m}"
    );
}

/// The inactive BE mounted by someone else: busy, no source and a warning;
/// its mount is no live source either.
#[test]
fn openindiana_dumped_with_the_be_busy() {
    let (t, runner) = openindiana_mounting(&[("rpool/ROOT/openindiana/var", "/mnt/x")]);
    let (v, _) = openindiana_with(&t, runner);
    assert_eq!(illumos_sources(&v), oi_live_sources());
    assert!(oi_be_mounted(&v)[..2].iter().all(|(_, m)| *m == "no"));
    let w = arr(&v, &["warnings"]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].as_str().unwrap().starts_with(
            "ZFS boot environment openindiana is mounted (rpool/ROOT/openindiana/var at /mnt/x), so a backup can't mount it under /var/run/bko-be"
        ),
        "{w:?}"
    );
}

/// The other BE activated and not rebooted into: still an inactive one with
/// its sources, the booted one's being live, and a warning.
#[test]
fn openindiana_dumped_with_an_activation_pending() {
    let (t, mut runner) = openindiana(true);
    let key = "zpool get -H -p -o property,value,source all rpool";
    let pool = runner.answers[key].replace("openindiana-1\t", "openindiana\t");
    runner.answers.insert(key.to_string(), pool);
    let (v, _) = openindiana_with(&t, runner);
    assert_eq!(
        illumos_sources(&v),
        [oi_live_sources(), oi_be_sources()].concat()
    );
    let w = arr(&v, &["warnings"]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].as_str().unwrap().starts_with(
            "ZFS pool rpool: its bootfs is rpool/ROOT/openindiana, but the booted boot environment is rpool/ROOT/openindiana-1 (activated, not rebooted yet): a backup reads rpool/ROOT/openindiana from its own source"
        ),
        "{w:?}"
    );
}

/// The corpus' illumos dumps: one BE booted in each, and the inactive ones,
/// as each clone direction and mountpoint (legacy, `/`) has them.  Those
/// dumps have none of their BEs busy, and no zones.  The ones dumped since
/// `dump` lists BEs (`omnios60`, its mirror and `oi2610`, whose BEs have a
/// /var each and colons in two of their names) carry just these sources.
#[test]
fn illumos_corpus_boot_environments() {
    use crate::zfs_be;
    let mount = "ro,nodevices,nosetuid,noexec";
    let (oi, oi_nov) = ("openindiana", "openindiana-2026:11:16");
    let (oi_var, oi_nov_var) = (format!("{oi}/var"), format!("{oi_nov}/var"));
    // (guest, the booted one, the others' datasets under rpool/ROOT by path
    // with whether bko-holt's helper mounts them, dumped with its sources)
    for (guest, booted, inactive, listed) in [
        (
            "omnios58",
            "rpool/ROOT/omnios-r151058y",
            vec![("omnios-r151058", false)],
            false,
        ),
        (
            "omnios58-mirror",
            "rpool/ROOT/omnios-r151058",
            vec![],
            false,
        ),
        (
            "omnios60",
            "rpool/ROOT/omnios-r151060",
            vec![("omnios-r151060-backup-1", true)],
            true,
        ),
        (
            "omnios60-mirror",
            "rpool/ROOT/omnios-r151060",
            vec![("omnios-r151060-backup-1", true)],
            true,
        ),
        (
            "oi2610",
            "rpool/ROOT/openindiana-2026:12:02",
            vec![
                (oi, true),
                (oi_nov, true),
                (&oi_nov_var, true),
                (&oi_var, true),
            ],
            true,
        ),
        ("oi2610-bios", "rpool/ROOT/b5afac2a", vec![], false),
    ] {
        let v = corpus_dump(guest);
        let st = v.get("storage").unwrap();
        let (bes, src, warnings) = zfs_be::dump_sources_illumos(st);
        assert!(warnings.is_empty(), "{guest}: {warnings:?}");
        assert_eq!(
            bes.iter()
                .filter(|b| !b.inactive())
                .map(|b| b.dataset.as_str())
                .collect::<Vec<_>>(),
            [booted],
            "{guest}"
        );
        let mut src = src;
        src.sort_by(|a, b| a.path.cmp(&b.path));
        let got: Vec<_> = src
            .iter()
            .map(|b| {
                let m = b.mount.as_ref().unwrap();
                assert_eq!(m.options, mount, "{guest}");
                (b.path.clone(), b.source.clone(), m.command.is_some())
            })
            .collect();
        let want: Vec<_> = inactive
            .iter()
            .map(|(n, helper)| {
                (
                    format!("/var/run/bko-be/{n}"),
                    format!("rpool/ROOT/{n}"),
                    *helper,
                )
            })
            .collect();
        assert_eq!(got, want, "{guest}");
        // What the dump has of them is what the rule says now; before the
        // rule, a dump had no sources.
        let dumped: Vec<_> = st
            .get("backup_sources")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|b| b.get("mount").is_some())
            .cloned()
            .collect();
        assert_eq!(
            dumped,
            src.iter()
                .filter(|_| listed)
                .map(crate::report::BackupSource::to_json)
                .collect::<Vec<_>>(),
            "{guest}"
        );
        assert_eq!(st.get("backup_sources").is_some(), listed, "{guest}");
    }
}

/// No tmpfs at /var/run: no BE sources, one warning; the live ones stay.
/// A snapshot's mount (.zfs) is no source.
#[test]
fn openindiana_var_run_not_a_tmpfs() {
    let (t, runner) = openindiana_mounting(&[(
        "rpool/export/home@daily",
        "/export/home/.zfs/snapshot/daily",
    )]);
    let mnttab = std::fs::read_to_string(t.p("/etc/mnttab")).unwrap();
    t.file(
        "/etc/mnttab",
        mnttab.replace("swap\t/var/run\ttmpfs\txattr,dev=8b40003\t0\n", ""),
    );
    let (v, _) = openindiana_with(&t, runner);
    assert_eq!(illumos_sources(&v), oi_live_sources());
    let w = arr(&v, &["warnings"]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].as_str()
            .unwrap()
            .starts_with("/var/run isn't a tmpfs, so a backup has no place to mount the boot environments that aren't booted (openindiana): "),
        "{w:?}"
    );
}

/// The same machine booted by BIOS (as oi2610-bios is): installboot puts
/// the restored system's gptzfsboot in rpool's slice, after the archive.
#[test]
fn openindiana_bios() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = openindiana_plan(false);
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let frag = bt.find("/etc/versions/build.bko-holt && ").expect(&bt);
    let archive = bt
        .find("bootadm update-archive -R /mnt/bko-target\n")
        .expect(&bt);
    let gone = bt
        .find("rm -f /mnt/bko-target/etc/versions/build.bko-holt")
        .expect(&bt);
    let ib = bt
        .find("installboot -f -b /mnt/bko-target/boot /dev/rdsk/c4t0d0s1\n")
        .expect(&bt);
    assert!(frag < archive && archive < gone && archive < ib, "{bt}");
    assert_eq!(bt.matches("installboot").count(), 1, "{bt}");
}

/// `OpenIndiana`'s report with RUNNER's answers, and its plan onto c4t0d0.
fn openindiana_with(t: &Tree, runner: FakeRunner) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let os = crate::other::os_release(&sys);
    let v = crate::other::illumos::report(
        &sys,
        crate::other::Family::Illumos,
        os.as_ref(),
        "2026-11-14T00:00:00Z",
    );
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("c3t0d0".into(), "c4t0d0".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// No prtconf to tell UEFI from BIOS: the firmware is unknown, not bios,
/// with a warning saying why, and load refuses the dump rather than put
/// BIOS boot blocks on a UEFI machine.  The same for a prtconf that fails.
#[test]
fn openindiana_without_prtconf_is_refused() {
    let (t, runner) = openindiana(true);
    let (v, b) = openindiana_with(&t, runner.without("prtconf"));
    assert_eq!(s(&v, &["firmware", "mode"]), "unknown");
    assert_eq!(s(&v, &["boot", "loader", "firmware"]), "unknown");
    let w = arr(&v, &["warnings"]);
    assert!(w.contains(&Value::from("the firmware mode (UEFI or BIOS) can't be told: prtconf isn't installed; the dump says unknown, and bko-holt load refuses it")), "{w:?}");
    let refused = "the dump couldn't tell UEFI from BIOS (its firmware mode is unknown; its warnings say why), so load can't choose the boot code to install: dump again once that tool works";
    assert!(b.problems.iter().any(|p| p == refused), "{:?}", b.problems);

    let (t, mut runner) = openindiana(true);
    runner.answers.remove("prtconf -v");
    let (v, b) = openindiana_with(&t, runner);
    assert_eq!(s(&v, &["firmware", "mode"]), "unknown");
    assert!(arr(&v, &["warnings"]).contains(&Value::from("the firmware mode (UEFI or BIOS) can't be told: `prtconf -v` failed; the dump says unknown, and bko-holt load refuses it")));
    assert!(b.problems.iter().any(|p| p == refused), "{:?}", b.problems);
}

/// illumos with its root pool mounted (mnttab) and no zpool: the dump
/// says so and has no backup sources, and load refuses it.
#[test]
fn openindiana_without_zpool_is_refused() {
    let (t, runner) = openindiana(true);
    let (v, b) = openindiana_with(&t, runner.without("zpool"));
    assert_eq!(v.at(&["storage", "backup_sources"]), None);
    let e = s(&v, &["storage", "zfs", "tools", "error"]);
    assert!(
        e.starts_with("ZFS file systems are mounted, but zpool isn't installed, "),
        "{e}"
    );
    assert!(
        b.problems.contains(&format!("ZFS: {e}")),
        "{:?}",
        b.problems
    );
}
