//! Tests of commands/grub.rs.

use super::{
    at_mut, built, built_from, built_pairs, corpus_dump, corpus_json, esp_of, every_command, fakes,
    id_written, run_steps, started_from, stopped_anywhere_and_run_again, swapped, text, told,
    with_esp_files, zfsmirror_built, zfsmirror_json,
};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::names::Names;
use crate::load::commands::scripts::{DRACUT_EACH_KERNEL, GRUB_BIOS_NILFS2, GRUB_KEEP_FALLBACK};
use crate::load::commands::{Builder, Built};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage, shell_quote};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn bios_grub_device_from_the_mbr() {
    // Mint leaves grub-pc/install_devices empty: the disk whose MBR holds
    // GRUB's boot code is the one.
    let j = sample::bios_mbr().replace(
        r#""grub-pc/install_devices": "/dev/disk/by-id/virtio-x""#,
        r#""grub-pc/install_devices": """#,
    );
    let b = built_from(&j, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// The disks a build's boot stage runs BIOS grub-install on.
fn bios_grub_targets(b: &Built) -> Vec<String> {
    b.stage(Stage::Boot)
        .iter()
        .filter(|c| {
            c.argv.iter().any(|a| a == "grub-install")
                && c.argv.iter().any(|a| a == "--target=i386-pc")
        })
        .map(|c| c.argv.last().unwrap().clone())
        .collect()
}

#[test]
fn bios_grub_on_both_disks_of_a_whole_zfsmirror() {
    let j = zfsmirror_json();
    assert!(j.contains(r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#));
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdq", "/dev/sdr"]);
}

/// stick-stacks Q41 drop1: the stick dumped ubuntu26-zfsmirror with disk 1
/// missing; its disk 0, the guest's vda, is nvme0n1 on the stick's QEMU,
/// and the heal adds a copy of it named after the missing ZFS leaf's
/// /dev/vdb3, with no links or serial.  debconf's "/dev/vda, /dev/vdb"
/// then names only the added disk: GRUB went on it alone, and the disk
/// that was in the backup got zeros for boot code.  /dev/vda names nothing
/// of the layout, so the answer is stale, and every disk whose MBR held
/// GRUB 2 gets it, as a whole restore of the guest's own dump does.
#[test]
fn bios_grub_on_the_backup_disk_and_the_one_the_heal_added() {
    let debconf = r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#;
    let mut j = zfsmirror_json().replace(debconf, "@DEBCONF@");
    for n in 1..=3 {
        j = j.replace(&format!("vda{n}"), &format!("nvme0n1p{n}"));
    }
    j = j.replace("vda", "nvme0n1").replace("@DEBCONF@", debconf);
    let mut v = crate::json::parse(&j).unwrap();
    // The added disk as the heal makes it: no links, no serial.
    let disks = v
        .get_mut("storage")
        .and_then(|s| s.get_mut("disks"))
        .and_then(Value::as_array_mut)
        .unwrap();
    let added = disks
        .iter_mut()
        .find(|k| k.get("name").and_then(Value::as_str) == Some("vdb"))
        .unwrap();
    assert_eq!(
        added.at(&["boot_code", "kind"]).and_then(Value::as_str),
        Some("grub2"),
        "the heal's copy keeps the template's boot_code"
    );
    added.put("links", Value::Arr(vec![]));
    added.put("serial", Value::Null);
    let j = v.compact();
    let b = zfsmirror_built(&j, &[("nvme0n1", "nvme0n1"), ("vdb", "nvme1n1")]);
    let mut got = bios_grub_targets(&b);
    got.sort();
    assert_eq!(got, ["/dev/nvme0n1", "/dev/nvme1n1"]);
    let bt = text(b.stage(Stage::Boot));
    assert!(
        !bt.contains("grub-install --target=i386-pc /dev/vda"),
        "{bt}"
    );
}

/// A debconf answer that names every disk of the layout is the list: a
/// disk whose MBR held GRUB but that debconf leaves out stays as it was.
#[test]
fn bios_grub_debconf_whole_answer_is_the_list() {
    let j = zfsmirror_json().replace(
        r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#,
        r#""grub-pc/install_devices": "/dev/vdb""#,
    );
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdr"]);
}

/// zfsmirror with debconf answering ANSWER, /boot's md0 left with only
/// vdb1 when `md_on_vdb_only`, and vda's recorded core set to CORE.
fn zfsmirror_variant(answer: &str, md_on_vdb_only: bool, core: bool) -> String {
    let j = zfsmirror_json().replace(
        r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#,
        &format!(r#""grub-pc/install_devices": "{answer}""#),
    );
    let mut v = crate::json::parse(&j).unwrap();
    if md_on_vdb_only {
        let md = v
            .at_mut(&["storage", "md_arrays"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .iter_mut()
            .find(|m| m.get("name").and_then(Value::as_str) == Some("md0"))
            .unwrap();
        md.put("slaves", Value::Arr(vec![Value::from("vdb1")]));
        md.at_mut(&["md", "members"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .retain(|m| m.get("device").and_then(Value::as_str) == Some("vdb1"));
    }
    let vda = v
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .find(|k| k.get("name").and_then(Value::as_str) == Some("vda"))
        .unwrap();
    vda.get_mut("boot_code")
        .unwrap()
        .put("grub_core_present", Value::Bool(core));
    v.compact()
}

/// A stale debconf answer (it names /dev/vdz, gone) adds the disks GRUB
/// reads /boot from whose MBR held GRUB 2 with its core: vda carries
/// /boot's md0 with vdb.
#[test]
fn bios_grub_stale_answer_adds_the_boot_set() {
    let j = zfsmirror_variant("/dev/vdb, /dev/vdz", false, true);
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdr", "/dev/sdq"]);
}

/// A stale debconf answer adds no disk outside the boot set, though its
/// MBR held GRUB 2 (zfsmirror review): vda carries none of /boot's md0
/// here, and debconf left it out, so it stays as it was.
#[test]
fn bios_grub_stale_answer_leaves_a_disk_outside_the_boot_set() {
    let j = zfsmirror_variant("/dev/vdb, /dev/vdz", true, true);
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdr"]);
}

/// A stale debconf answer adds no disk whose MBR held GRUB's boot.img
/// without its core (leftover bytes, zfsmirror review).
#[test]
fn bios_grub_stale_answer_needs_the_core() {
    let j = zfsmirror_variant("/dev/vdb, /dev/vdz", false, false);
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdr"]);
}

/// zorin18's / is NILFS2, the MBR disk's last partition, to the disk's
/// end: BIOS grub-install runs through `GRUB_BIOS_NILFS2`
/// (t2h-20261119T1959-f82c).  A layout without NILFS2 runs it plain.
#[test]
fn bios_grub_install_with_nilfs2_at_the_disk_end() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/zorin18/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &[]);
    let c = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.iter().any(|a| a == "grub-install"))
        .expect("no grub-install")
        .clone();
    assert_eq!(c.argv[..2], ["sh", "-c"]);
    assert_eq!(c.argv[2], GRUB_BIOS_NILFS2);
    assert_eq!(
        c.argv[3..],
        [
            "sh",
            "/dev/vdb",
            "chroot",
            "/mnt/bko-target",
            "grub-install",
            "--target=i386-pc",
            "/dev/vdb"
        ]
    );
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(bt.matches(" grub-install --target=").count(), 1, "{bt}");
    assert!(
        bt.contains("# /dev/vdb: GRUB would take a NILFS2 partition's secondary superblock"),
        "{bt}"
    );
    assert!(!text(built(&[]).stage(Stage::Boot)).contains("GRUB would take a NILFS2"));
}

/// `GRUB_BIOS_NILFS2` run on a file for the disk, with a blockdev that
/// knows files: the command sees the last 4 KiB's magic cleared (the
/// cache flushed before each read and each write of it), the disk is as
/// it was after, and the command's exit status is the script's.  Without
/// the magic, the disk isn't written.
#[test]
fn grub_bios_nilfs2_hides_the_superblock_while_grub_runs() {
    let t = crate::testutil::Tree::new("grub-nilfs2");
    t.file("/bin/blockdev", "#!/bin/sh\ncase $1 in --flushbufs) echo \"flush $2\" >> \"${2%/*}/log\" ;; --getsize64) wc -c < \"$2\" | tr -d ' ' ;; *) exit 1 ;; esac\n");
    crate::testutil::executable(t.p("/bin/blockdev"));
    let path = format!(
        "{}:{}",
        t.p("/bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // 64 KiB and 1 KiB more: the superblock is at the last whole 4 KiB.
    let size = 65 * 1024;
    let at = (size / 4096 - 1) * 4096;
    let mut sb = vec![0u8; 4096];
    sb[..8].copy_from_slice(&[2, 0, 0, 0, 0, 0, 0x34, 0x34]);
    sb[8..16].copy_from_slice(b"rest of ");
    let disk = t.p("/d/disk");
    let log = t.p("/d/log");
    // What GRUB sees: bytes 6 and 7 of the last 4 KiB, then exit RC.
    let grub = format!(
        "dd if={} bs=1 skip={} count=2 status=none | od -An -tx1 | tr -d ' \\n' >> {}; echo >> {}; exit \"$1\"",
        disk.display(),
        at + 6,
        log.display(),
        log.display()
    );
    for (magic, rc) in [(true, 0), (true, 1), (false, 0), (false, 3)] {
        let mut img = vec![0u8; size];
        img[size - 1] = 0xaa;
        if magic {
            img[at..at + 4096].copy_from_slice(&sb);
        } else {
            img[at + 6..at + 8].copy_from_slice(&[0x12, 0x34]);
        }
        t.file("/d/disk", &img);
        let _ = std::fs::remove_file(&log);
        let o = std::process::Command::new("sh")
            .args([
                "-c",
                GRUB_BIOS_NILFS2,
                "sh",
                disk.to_str().unwrap(),
                "sh",
                "-c",
                &grub,
                "grub",
                &rc.to_string(),
            ])
            .env("PATH", &path)
            .output()
            .unwrap();
        assert_eq!(
            o.status.code(),
            Some(rc),
            "{magic} {rc}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let seen = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            seen,
            format!(
                "flush {d}\n{}\n",
                if magic {
                    format!("flush {d}\n0000\nflush {d}\nflush {d}", d = disk.display())
                } else {
                    "1234".to_string()
                },
                d = disk.display()
            ),
            "{magic} {rc}"
        );
        assert_eq!(
            std::fs::read(&disk).unwrap(),
            img,
            "{magic} {rc}: the disk changed"
        );
        assert_eq!(
            String::from_utf8_lossy(&o.stdout).contains("NILFS2 superblock"),
            magic,
            "{magic} {rc}"
        );
    }
}

/// `GRUB_BIOS_NILFS2` when the mounted NILFS2 writes its secondary
/// superblock back while the command runs (a superblock commit that
/// flips onto it: its in-memory copy has the magic; holt:zorin18 on
/// clementi, t2h-20261209T0427-7ba7): a failed command runs again, the
/// magic cleared again after a sync, three runs at most; a command that
/// succeeded isn't run again; a failure with the magic still cleared isn't
/// retried.  The cache is flushed before each write of the magic too, not
/// only before each read: the `sync` after the last read commits a
/// superblock through the partition, which dd's read-modify-write through
/// the whole disk's stale cache would undo.  The disk ends as it was each
/// time.
#[test]
fn grub_bios_nilfs2_clears_again_when_nilfs2_writes_it_back() {
    let t = crate::testutil::Tree::new("grub-nilfs2-back");
    let d = t.p("/d");
    t.file("/bin/blockdev", "#!/bin/sh\ncase $1 in --flushbufs) echo flush >> \"${2%/*}/log\" ;; --getsize64) wc -c < \"$2\" | tr -d ' ' ;; *) exit 1 ;; esac\n");
    t.file(
        "/bin/sync",
        &format!("#!/bin/sh\necho sync >> {}/log\n", d.display()),
    );
    for b in ["/bin/blockdev", "/bin/sync"] {
        crate::testutil::executable(t.p(b));
    }
    let path = format!(
        "{}:{}",
        t.p("/bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let size = 65 * 1024;
    let at = (size / 4096 - 1) * 4096;
    let mut img = vec![0u8; size];
    img[size - 1] = 0xaa;
    img[at..at + 8].copy_from_slice(&[2, 0, 0, 0, 0, 0, 0x34, 0x34]);
    img[at + 8..at + 16].copy_from_slice(b"rest of ");
    let disk = t.p("/d/disk");
    let log = t.p("/d/log");
    let cnt = t.p("/d/cnt");
    // GRUB: logs the magic it sees; while cnt > 0, NILFS2 writes the
    // magic back during the run, which then exits $1; else it exits $2.
    let grub = format!(
        "m=$(dd if={disk} bs=1 skip={o} count=2 status=none | od -An -tx1 | tr -d ' \\n'); echo \"grub $m\" >> {log}; n=$(cat {cnt}); \
         if [ \"$n\" -gt 0 ]; then echo $((n - 1)) > {cnt}; printf 44 | dd of={disk} bs=1 seek={o} count=2 conv=notrunc status=none; exit \"$1\"; fi; exit \"$2\"",
        disk = disk.display(),
        log = log.display(),
        cnt = cnt.display(),
        o = at + 6
    );
    // (rewrites, exit when rewritten, exit otherwise) -> (status, runs)
    for (n, rc_back, rc, want, runs) in [
        (1, 1, 0, 0, 2),
        (9, 1, 0, 1, 3),
        (1, 0, 0, 0, 1),
        (0, 1, 1, 1, 1),
    ] {
        t.file("/d/disk", &img);
        t.file("/d/cnt", format!("{n}\n").as_bytes());
        let _ = std::fs::remove_file(&log);
        let o = std::process::Command::new("sh")
            .args([
                "-c",
                GRUB_BIOS_NILFS2,
                "sh",
                disk.to_str().unwrap(),
                "sh",
                "-c",
                &grub,
                "grub",
                &rc_back.to_string(),
                &rc.to_string(),
            ])
            .env("PATH", &path)
            .output()
            .unwrap();
        let what = format!("{n} {rc_back} {rc}: {}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(o.status.code(), Some(want), "{what}");
        let seen = std::fs::read_to_string(&log).unwrap();
        // The last run's magic still cleared (fewer rewrites than runs): put back.
        let run = "sync\nflush\ngrub 0000\nflush\n";
        let back = if n < runs { "flush\n" } else { "" };
        assert_eq!(seen, format!("flush\n{}{back}", run.repeat(runs)), "{what}");
        assert_eq!(
            std::fs::read(&disk).unwrap(),
            img,
            "{what}: the disk changed"
        );
        assert_eq!(
            String::from_utf8_lossy(&o.stdout).contains("its magic cleared again"),
            runs > 1,
            "{what}"
        );
    }
}

#[test]
fn update_grub_lang() {
    let j = sample::bios_mbr().replace(
        r#""grub": {"debconf""#,
        r#""grub": {"grub_cfg": {"lang": "en_US"}, "debconf""#,
    );
    let bt = text(built_from(&j, &[]).stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=en_US.UTF-8 update-grub\n"),
        "{bt}"
    );
}

/// KDE neon: Ubuntu's update-grub, and its GRUB through shim in EFI/neon.
#[test]
fn kde_neon_boot_tools() {
    let neon = sample::bios_mbr().replace(
        r#""id": "debian", "version_id": "13""#,
        r#""id": "neon", "version_id": "24.04""#,
    );
    let bt = text(built_from(&neon, &[]).stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C update-grub\n")
            && !bt.contains("grub-mkconfig"),
        "{bt}"
    );
    let entry = r#"{"number": "0001", "description": "neon", "file": "\\EFI\\neon\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    let uefi = neon
        .replace(
            r#""firmware": {"mode": "bios"}"#,
            r#""firmware": {"mode": "uefi"}"#,
        )
        .replace(r#""firmware": "bios""#, r#""firmware": "uefi""#)
        .replace(
            r#""efi": null,"#,
            &format!(r#""efi": {{"entries": [{entry}], "boot_order": ["0001"]}}, "esps": [],"#),
        );
    let bt = text(built_from(&uefi, &[]).stage(Stage::Boot));
    let at = bt.find("--bootloader-id=").expect(&bt) + "--bootloader-id=".len();
    assert_eq!(bt[at..].split_whitespace().next(), Some("neon"), "{bt}");
    assert!(
        bt.contains("update-grub\n") && !bt.contains("grub-mkconfig"),
        "{bt}"
    );
}

/// openSUSE Leap 16 on UEFI (docs/design/leap16.md, L2): GRUB 2
/// through shim in EFI/opensuse, as Fedora's and Tumbleweed's: no
/// grub2-install or shim-install over the signed files the ESP brings
/// back, grub2-mkconfig, dracut, and the source's boot entry made again.
#[test]
fn leap16_uefi_grub_through_shim() {
    let entry = r#"{"number": "0001", "description": "opensuse-secureboot", "file": "\\EFI\\opensuse\\shim.efi", "partition": {"device": "vda1"}}"#;
    let j = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "opensuse-leap", "version_id": "16.1""#)
        // This bko-holt's dump: its package list is the source's own
        // (`foreign_package_list`).
        .replace(r#""boot": {"#, r#""boot": {"package_db": "rpm", "#)
        .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
        .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, r#""loader": {"name": "grub", "firmware": "uefi", "via_shim": true}"#)
        .replace(r#""efi": null,"#, &format!(r#""efi": {{"entries": [{entry}], "boot_current": "0001", "boot_order": ["0001"]}}, "esps": [],"#))
        .replace(r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#, r#""grub": {"dir": "/boot/grub2"}, "initramfs": {"generator": "dracut"}"#);
    assert!(
        j.contains("opensuse-leap")
            && j.contains("/boot/grub2")
            && j.contains("shim.efi")
            && j.contains(r#""via_shim": true"#)
    );
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    for no in [
        "grub2-install",
        "grub-install",
        "shim-install",
        "update-grub",
        "grub-mkconfig",
    ] {
        assert!(!bt.contains(no), "{no}: {bt}");
    }
    let cfg = "chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n";
    let nvram = "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label opensuse-secureboot --loader '\\EFI\\opensuse\\shim.efi'\n";
    let (d, c, e) = (
        bt.find("dracut --force").expect(&bt),
        bt.find(cfg).expect(&bt),
        bt.find(nvram).expect(&bt),
    );
    assert!(d < c && c < e, "{bt}");
    assert!(
        bt.contains("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE)")),
        "{:?}",
        b.notes
    );
    // The loader's directory is the entry's, EFI/opensuse.
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdb".into())],
        ..Mapping::default()
    };
    let b = Builder {
        layout: &l,
        dumped: &l,
        opts: &o,
        names: Names {
            layout: &l,
            mapping: &m,
            made: BTreeMap::new(),
            nowhere: RefCell::default(),
        },
        problems: vec![],
        notes: vec![],
        codes: vec![],
        note_codes: vec![],
        closers: vec![],
        openers: vec![],
        undo: vec![],
        opened: vec![],
        kept: vec![],
        pools: vec![],
        filesystems: vec![],
        datasets: vec![],
        mount_points: vec![],
        mounted_later: vec![],
        fam: None,
        btrfs: BTreeMap::new(),
        not_made: BTreeMap::new(),
        readonly_later: vec![],
        rules_later: vec![],
        zfs_mounted: std::cell::OnceCell::new(),
        be_mounts: vec![],
        be_restored: vec![],
        key_asks: vec![],
        luks_anew: vec![],
        key_files_added: BTreeMap::new(),
        under: BTreeMap::new(),
        accepted: BTreeSet::new(),
        luks_unread: Vec::new(),
        unmade: BTreeSet::new(),
        lost_said: BTreeSet::new(),
        own_first: None,
        unlisted_btrfs_ways: vec![],
        unlisted_globs: vec![],
        grub_efi_written: None,
        zfs_set_aside: vec![],
        zfs_stale: vec![],
        md_left_out: vec![],
        unbacked: vec![],
        closed: vec![],
        unmounted: vec![],
        left_empty_paths: vec![],
        restore_options: vec![],
        hidden: crate::covered::Hidden::default(),
        moved: vec![],
        moved_globs: vec![],
        moved_dirs: vec![],
        last: crate::load::landing::Last::default(),
    };
    assert_eq!(b.bootloader_id(), "opensuse");
    assert_eq!(
        (b.grub_tool("install"), b.grub_tool("mkconfig")),
        ("grub2-install", "grub2-mkconfig")
    );
}

/// openSUSE Leap 16 on BIOS (no guest: docs/design/leap16.md):
/// Tumbleweed's arm, grub2-install --target=i386-pc and grub2-mkconfig.
/// The tumbleweed guest's dump, named Leap 16.1, plans the same boot
/// stage.
#[test]
fn leap16_bios_is_tumbleweeds() {
    let tw = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/tumbleweed/src.json"
    ))
    .unwrap();
    let leap = tw
        .replace(
            "\"id\": \"opensuse-tumbleweed\",\n    \"version_id\": \"20261103\"",
            "\"id\": \"opensuse-leap\",\n    \"version_id\": \"16.1\"",
        )
        .replace(
            r#""pretty_name": "openSUSE Tumbleweed""#,
            r#""pretty_name": "openSUSE Leap 16.1""#,
        );
    assert!(
        leap.contains(r#""id": "opensuse-leap""#)
            && !leap.contains(r#""id": "opensuse-tumbleweed""#)
    );
    let (a, b) = (built_from(&tw, &[]), built_from(&leap, &[]));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(bt, text(a.stage(Stage::Boot)));
    assert!(
        bt.contains("grub2-install --target=i386-pc /dev/vdb\n")
            && bt.contains("grub2-mkconfig -o /boot/grub2/grub.cfg\n"),
        "{bt}"
    );
    assert!(
        bt.contains("dracut --force")
            && !bt.contains("grub-install")
            && !bt.contains("update-grub"),
        "{bt}"
    );
}

/// AlmaLinux 10 on UEFI (docs/design/alma.md): Rocky's and Fedora's arm,
/// GRUB 2 through shim in EFI/almalinux.  No grub2-install over the
/// signed files the ESP brings back; dracut, grub2-mkconfig, and the
/// source's boot entry (\EFI\almalinux\shimx64.efi) made again.
#[test]
fn almalinux10_uefi_grub_through_shim() {
    let entry = r#"{"number": "0002", "description": "AlmaLinux", "file": "\\EFI\\almalinux\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    let j = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "almalinux", "version_id": "10.3""#)
        // This bko-holt's dump: its package list is the source's own
        // (`foreign_package_list`).
        .replace(r#""boot": {"#, r#""boot": {"package_db": "rpm", "#)
        .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
        .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, r#""loader": {"name": "grub", "firmware": "uefi", "via_shim": true}"#)
        .replace(r#""efi": null,"#, &format!(r#""efi": {{"entries": [{entry}], "boot_current": "0002", "boot_order": ["0002"]}}, "esps": [],"#))
        .replace(r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#, r#""grub": {"dir": "/boot/grub2"}, "initramfs": {"generator": "dracut"}"#);
    assert!(
        j.contains(r#""id": "almalinux""#)
            && j.contains("/boot/grub2")
            && j.contains("shimx64.efi")
            && j.contains(r#""via_shim": true"#)
    );
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    for no in [
        "grub2-install",
        "grub-install",
        "shim-install",
        "update-grub",
        "grub-mkconfig",
    ] {
        assert!(!bt.contains(no), "{no}: {bt}");
    }
    let cfg = "chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n";
    let nvram = "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label AlmaLinux --loader '\\EFI\\almalinux\\shimx64.efi'\n";
    let (d, c, e) = (
        bt.find("dracut --force").expect(&bt),
        bt.find(cfg).expect(&bt),
        bt.find(nvram).expect(&bt),
    );
    assert!(d < c && c < e, "{bt}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE)")),
        "{:?}",
        b.notes
    );
    // Load takes it by its osrel row, and only by its ID.
    let other = j.replace(r#""id": "almalinux""#, r#""id": "alma""#);
    let e = Layout::from_json(crate::json::parse(&other).unwrap())
        .err()
        .expect("refused");
    assert!(
        e.contains("the source system is alma 10.3") && e.contains("AlmaLinux 10,"),
        "{e}"
    );
}

/// AlmaLinux 10 on BIOS (no guest): the rocky10-lvm guest's dump, named
/// AlmaLinux 10.3, plans Rocky's boot stage: grub2-install
/// --target=i386-pc, grub2-mkconfig and dracut.
#[test]
fn almalinux10_bios_is_rockys() {
    let rocky = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/rocky10-lvm/src.json"
    ))
    .unwrap();
    let alma = rocky
        .replace(
            "\"id\": \"rocky\",\n    \"version_id\": \"10.2\"",
            "\"id\": \"almalinux\",\n    \"version_id\": \"10.3\"",
        )
        .replace(
            r#""pretty_name": "Rocky Linux 10.2 (Red Quartz)""#,
            r#""pretty_name": "AlmaLinux 10.3 (Mauve Lion)""#,
        );
    assert!(alma.contains(r#""id": "almalinux""#) && !alma.contains(r#""id": "rocky""#));
    let (a, b) = (built_from(&rocky, &[]), built_from(&alma, &[]));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(bt, text(a.stage(Stage::Boot)));
    assert!(
        bt.contains("grub2-install --target=i386-pc /dev/vdb\n")
            && bt.contains("grub2-mkconfig -o /boot/grub2/grub.cfg\n")
            && bt.contains("dracut --force"),
        "{bt}"
    );
}

/// elementary OS (docs/design/elementary.md, decision 5): Ubuntu's
/// update-grub by its ID, not grub-mkconfig.
#[test]
fn elementary_boot_tools() {
    let e = sample::bios_mbr().replace(
        r#""id": "debian", "version_id": "13""#,
        r#""id": "elementary", "version_id": "8""#,
    );
    let bt = text(built_from(&e, &[]).stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C update-grub\n")
            && !bt.contains("grub-mkconfig"),
        "{bt}"
    );
}

/// --removable on elementary 8 (elementary8-luks's dump, the corpus's):
/// its grub-install is Ubuntu's 2.12, which has no
/// --force-extra-removable (`BackShot2`, the slim builder's seed 2: load
/// boot failed on "unrecognized option") but --no-extra-removable, and
/// writes the fallback path by default.  The option is chosen by the
/// restored grub-install's --help: Debian's when it lists it, nothing
/// when it lists Ubuntu's, upstream's copy when neither; then the
/// fallback must be EFI/ubuntu's shim or GRUB, or load fails.
#[test]
fn elementary_removable_by_its_grub_installs_help() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/elementary8-luks/src.json"
    ))
    .unwrap();
    let install = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram";
    let b = built_from(&j, &["--removable"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(
        bt.matches("sh -c 'h=$(chroot /mnt/bko-target grub-install --help 2>&1); case \"$h\" in ")
            .count(),
        1,
        "{bt}"
    );
    assert!(
        bt.contains(&format!(
            "*--force-extra-removable*) {install} --force-extra-removable ;; "
        )),
        "{bt}"
    );
    assert!(
        bt.contains(&format!("*--no-extra-removable*) {install} ;; ")),
        "{bt}"
    );
    let copy = "mkdir -p /mnt/bko-target/boot/efi/EFI/BOOT && cp /mnt/bko-target/boot/efi/EFI/ubuntu/shimx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI && cp /mnt/bko-target/boot/efi/EFI/ubuntu/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/grubx64.efi";
    assert!(
        bt.contains(&format!("*) {install} && {copy} ;; esac && ")),
        "{bt}"
    );
    assert!(bt.contains("{ cmp -s /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI /mnt/bko-target/boot/efi/EFI/ubuntu/shimx64.efi || cmp -s /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI /mnt/bko-target/boot/efi/EFI/ubuntu/grubx64.efi || { echo \"--removable: EFI/BOOT/BOOTX64.EFI is not a copy of EFI/ubuntu/shimx64.efi or grubx64.efi after grub-install\" >&2; exit 1; }; }'\n"), "{bt}");
    // grub-install runs once, in the script: no other step of its own.
    assert!(!bt.contains(&format!("\n{install}")), "{bt}");
    // Without --removable: grub-install as ever, no probe.
    let bt = text(built_from(&j, &[]).stage(Stage::Boot));
    assert!(
        bt.contains(&format!("\n{install}\n"))
            && !bt.contains("grub-install --help")
            && !bt.contains("extra-removable"),
        "{bt}"
    );
}

/// `debian_grub_removable()`'s script, run by sh on fake grub-installs: each
/// --help picks its arm, and a fallback that isn't the loader fails.
#[test]
fn debian_grub_removable_script_runs() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/elementary8-luks/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &["--removable"]);
    let cmd = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.len() == 3 && c.argv[2].starts_with("h=$(chroot"))
        .expect("the script")
        .argv[2]
        .clone();
    let dir = crate::testutil::TempDir::new("debrm");
    let root = dir.path().to_str().unwrap().to_string();
    // chroot T grub-install ARGS: a fake chroot that runs T's fake
    // grub-install, which logs its arguments and writes what HELP says.
    let bin = format!("{root}/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake_chroot = format!("#!/bin/sh\nshift\nexec \"{root}/$@\"\n");
    std::fs::write(format!("{bin}/chroot"), fake_chroot).unwrap();
    let run = |help: &str, writes_fallback: bool| -> (bool, String) {
        let t = format!("{root}/t");
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(format!("{t}/boot/efi/EFI/ubuntu")).unwrap();
        let fb = if writes_fallback {
            "mkdir -p \"$T/boot/efi/EFI/BOOT\"; cp \"$T/boot/efi/EFI/ubuntu/shimx64.efi\" \"$T/boot/efi/EFI/BOOT/BOOTX64.EFI\""
        } else {
            ":"
        };
        let gi = format!(
            "#!/bin/sh\nT={t}\nif [ \"$1\" = --help ]; then echo '{help}'; exit 0; fi\necho \"$@\" > {root}/args\necho shim > $T/boot/efi/EFI/ubuntu/shimx64.efi\necho grub > $T/boot/efi/EFI/ubuntu/grubx64.efi\ncase \"$*\" in *--force-extra-removable*) mkdir -p $T/boot/efi/EFI/BOOT; cp $T/boot/efi/EFI/ubuntu/shimx64.efi $T/boot/efi/EFI/BOOT/BOOTX64.EFI;; *) {fb};; esac\n"
        );
        let p = format!("{root}/grub-install");
        std::fs::write(&p, gi).unwrap();
        for f in [&p, &format!("{bin}/chroot")] {
            crate::testutil::executable(f);
        }
        let script = cmd.replace("/mnt/bko-target", &t);
        let ok = std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .status()
            .unwrap()
            .success();
        (
            ok,
            std::fs::read_to_string(format!("{root}/args")).unwrap_or_default(),
        )
    };
    // Debian's: its option given, it writes the fallback.
    let (ok, args) = run(
        "      --force-extra-removable  force installation to the removable media path also",
        false,
    );
    assert!(
        ok && args
            .trim_end()
            .ends_with("--no-nvram --force-extra-removable"),
        "{args}"
    );
    // Ubuntu's 2.12: no option, its default writes it.
    let (ok, args) = run(
        "      --no-extra-removable   Do not install bootloader code to the removable",
        true,
    );
    assert!(ok && args.trim_end().ends_with("--no-nvram"), "{args}");
    // Ubuntu's, had its default not written it: load fails, not silently.
    let (ok, _) = run(
        "      --no-extra-removable   Do not install bootloader code to the removable",
        false,
    );
    assert!(!ok);
    // Neither option: upstream's copy (shim and GRUB), then checked.
    let (ok, args) = run(
        "      --removable            the installation device is removable.",
        false,
    );
    assert!(ok && args.trim_end().ends_with("--no-nvram"), "{args}");
    let t = format!("{root}/t/boot/efi/EFI/BOOT");
    assert_eq!(
        std::fs::read_to_string(format!("{t}/BOOTX64.EFI")).unwrap(),
        "shim\n"
    );
    assert_eq!(
        std::fs::read_to_string(format!("{t}/grubx64.efi")).unwrap(),
        "grub\n"
    );
}

/// Ubuntu's grub-install writes the fallback path by default, so a
/// fallback that is another system's, by the dump's ESP inventory, is kept
/// with --no-extra-removable, with a boot entry (the usual dual boot) and
/// without one; its own, one that is a copy of nothing found, none at all,
/// and --removable get the command as ever (user, 2026-12-14;
/// docs/design/sparky.md).
#[test]
fn ubuntu_grub_keeps_another_systems_fallback() {
    let install = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram";
    let own = r#"{"path": "EFI/ubuntu/grubx64.efi"}, {"path": "EFI/ubuntu/shimx64.efi"}"#;
    let esp = |rest: &str| format!("[{own}, {rest}]");
    let boot = |name: &str, files: &str, entries: bool, extra: &[&str]| {
        let b = built_from(&with_esp_files(name, files, entries), extra);
        let bt = text(b.stage(Stage::Boot));
        (b, bt)
    };
    // The step that keeps it: in the chroot, grub-install and its
    // arguments in the argv, named grub-install in a `failed` event.
    let keeps = |files: &str, entries: bool, other: &str| {
        let (b, bt) = boot("ubuntu24-uefi", files, entries, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let c = b
            .stage(Stage::Boot)
            .iter()
            .find(|c| c.argv.iter().any(|a| a == "grub-install"))
            .expect(&bt)
            .clone();
        let mut want = vec![
            "chroot",
            "/mnt/bko-target",
            "sh",
            "-c",
            GRUB_KEEP_FALLBACK,
            "sh",
        ];
        want.extend(install.split(' ').skip(2));
        assert_eq!(c.argv, want);
        assert_eq!(
            crate::load::jsonout::program_of(&c).as_deref(),
            Some("grub-install")
        );
        assert!(
            bt.contains(&format!(
                "EFI/BOOT/BOOTX64.EFI is a copy of {other}, not of EFI/ubuntu's loader"
            )),
            "{bt}"
        );
        // Once, and nothing else writes EFI/BOOT.
        assert!(!bt.contains(&format!("\n{install}")), "{bt}");
        assert!(!bt.contains("/EFI/BOOT"), "{bt}");
        assert_eq!(bt.contains("efibootmgr --quiet --create"), entries, "{bt}");
        b.notes.join("\n")
    };
    let of = |file: &str| {
        esp(&format!(
            r#"{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "{file}"}}, {{"path": "{file}", "same_as": "EFI/BOOT/BOOTX64.EFI"}}"#
        ))
    };
    for file in [
        "EFI/debian/shimx64.efi",
        "EFI/fedora/shim.efi",
        "EFI/arch/grubx64.efi",
        "EFI/systemd/systemd-bootx64.efi",
        "EFI/Microsoft/Boot/bootmgfw.efi",
    ] {
        for entries in [true, false] {
            let n = keeps(&of(file), entries, file);
            // With no entry, Debian's note (of a shim or GRUB by its own
            // name); with one, none: the firmware doesn't boot the fallback.
            let named =
                !entries && (file.ends_with("/shimx64.efi") || file.ends_with("/grubx64.efi"));
            assert_eq!(n.contains("not renewed"), named, "{file}: {n}");
            assert!(!n.contains("overwritten"), "{file}: {n}");
        }
    }
    // Named by the other's entry alone, or both naming a third; FAT's case.
    keeps(
        &esp(
            r#"{"path": "EFI/Boot/bootx64.efi"}, {"path": "EFI/Debian/SHIMX64.EFI", "same_as": "EFI/Boot/bootx64.efi"}"#,
        ),
        true,
        "EFI/Debian/SHIMX64.EFI",
    );
    keeps(
        &esp(
            r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/BOOT/a.efi"}, {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/a.efi"}"#,
        ),
        true,
        "EFI/debian/shimx64.efi",
    );

    // As ever: its own (here also a copy of another directory's shim, the
    // same signed one), one that is a copy of nothing found (nor of the
    // file beside it in EFI/BOOT), and none.
    let shared = r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/tuxedo/shimx64.efi"},
        {"path": "EFI/tuxedo/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/ubuntu/grubx64.efi"},
        {"path": "EFI/ubuntu/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}]"#;
    let lone = esp(r#"{"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/debian/shimx64.efi"}"#);
    let beside = esp(
        r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/BOOT/x.efi"}, {"path": "EFI/BOOT/x.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/debian/shimx64.efi"}"#,
    );
    let none = esp(r#"{"path": "EFI/debian/shimx64.efi"}"#);
    for files in [shared, &lone, &beside, &none] {
        for entries in [true, false] {
            let (b, bt) = boot("ubuntu24-uefi", files, entries, &[]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert!(
                bt.contains(&format!("\n{install}\n")) && !bt.contains("extra-removable"),
                "{files}: {bt}"
            );
            assert!(
                !b.notes.iter().any(|n| n.contains("booting fallback")),
                "{files}: {:?}",
                b.notes
            );
        }
    }

    // --removable asks for it: the same boot stage whoever's it is.
    let debs = of("EFI/debian/shimx64.efi");
    let (b, bt) = boot("ubuntu24-uefi", &debs, true, &["--removable"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(bt, boot("ubuntu24-uefi", shared, true, &["--removable"]).1);
    assert!(
        bt.contains(&format!("*--no-extra-removable*) {install} ;; ")),
        "{bt}"
    );

    // --reformat: refused with no entry, over a GRUB copy, as on Debian;
    // a fallback no shim or GRUB is, left, said (not Windows's).
    let reformat: &[&str] = &["--reformat", "/=xfs"];
    let grub = of("EFI/arch/grubx64.efi");
    let (b, bt) = boot("ubuntu24-uefi", &grub, false, reformat);
    let p = b.problems.join("\n");
    assert!(
        p.contains("--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/arch's GRUB, not renewed; ")
            && !p.contains("overwrite"),
        "{p}"
    );
    assert!(bt.contains("--no-extra-removable"), "{bt}");
    let (b, bt) = boot("ubuntu24-uefi", &grub, true, reformat);
    assert!(
        !b.problems.iter().any(|p| p.contains("fallback")) && bt.contains("--no-extra-removable"),
        "{:?}\n{bt}",
        b.problems
    );
    for (file, said) in [
        ("EFI/systemd/systemd-bootx64.efi", true),
        ("EFI/Microsoft/Boot/bootmgfw.efi", false),
    ] {
        let (b, _) = boot("ubuntu24-uefi", &of(file), false, reformat);
        let n = b.notes.join("\n");
        assert_eq!(
            n.contains("is no copy of EFI/ubuntu's loader and is left as restored"),
            said,
            "{n}"
        );
    }

    // ARM64: BOOTAA64.EFI, shimaa64.efi; an x86 fallback beside is nothing
    // to it.
    let arm = r#"[{"path": "EFI/BOOT/BOOTAA64.EFI", "same_as": "EFI/debian/shimaa64.efi"},
        {"path": "EFI/debian/shimaa64.efi", "same_as": "EFI/BOOT/BOOTAA64.EFI"},
        {"path": "EFI/ubuntu/grubaa64.efi"}, {"path": "EFI/ubuntu/shimaa64.efi"}]"#;
    let arm_install = install.replace("x86_64-efi", "arm64-efi");
    let (b, bt) = boot("ubuntu26-arm64", arm, true, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        bt.contains("--no-extra-removable")
            && bt.contains(" grub-install --target=arm64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n")
            && bt.contains("EFI/BOOT/BOOTAA64.EFI is a copy of EFI/debian/shimaa64.efi")
            && !bt.contains(&format!("\n{arm_install}")),
        "{bt}"
    );
    let (_, bt) = boot("ubuntu26-arm64", &debs, true, &[]);
    assert!(bt.contains(&format!("\n{arm_install}\n")), "{bt}");

    // Debian's grub-install doesn't write it: a real Debian's command as it
    // was, beside Ubuntu's fallback too, with an entry or not.
    let deb = r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/ubuntu/shimx64.efi"},
        {"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/debian/shimx64.efi"},
        {"path": "EFI/ubuntu/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}]"#;
    for entries in [true, false] {
        let (_, bt) = boot("debian13-4kn", deb, entries, &[]);
        assert!(
            bt.contains(&format!("\n{}\n", install.replace("=ubuntu", "=debian")))
                && !bt.contains("extra-removable"),
            "{bt}"
        );
    }
}

/// Under --no-nvram no boot entry is made, and a kept fallback is another
/// system's: where the source started by its entry, the plan says that the
/// firmware won't start this system by itself.
#[test]
fn ubuntu_grub_kept_fallback_without_nvram() {
    let files = |fb: &str| {
        format!(
            r#"[{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "{fb}"}},
            {{"path": "EFI/Microsoft/Boot/bootmgfw.efi"}}, {{"path": "EFI/arch/grubx64.efi"}},
            {{"path": "EFI/debian/shimx64.efi"}}, {{"path": "EFI/ubuntu/shimx64.efi"}}]"#
        )
    };
    let said = |name: &str, fb: &str, entries: bool, extra: &[&str]| {
        let b = built_from(&with_esp_files(name, &files(fb), entries), extra);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let n = b.notes.join("\n");
        assert_eq!(
            n.contains("--no-nvram: no boot entry is made, and the fallback"),
            n.contains(&format!("the fallback EFI/BOOT/BOOTX64.EFI is a copy of {fb}, another system's, left as restored: firmware without the source's entries starts that loader, not this system's; make an entry for EFI/ubuntu's loader")),
            "{n}"
        );
        n.contains("--no-nvram: no boot entry is made")
    };
    let no: &[&str] = &["--no-nvram"];
    for fb in [
        "EFI/debian/shimx64.efi",
        "EFI/arch/grubx64.efi",
        "EFI/Microsoft/Boot/bootmgfw.efi",
    ] {
        assert!(said("ubuntu24-uefi", fb, true, no), "{fb}");
        // Its entry is made; or the source had none, and started (or not)
        // by this same fallback.
        assert!(!said("ubuntu24-uefi", fb, true, &[]), "{fb}");
        assert!(!said("ubuntu24-uefi", fb, false, no), "{fb}");
        // Asked for: this system's loader is at the fallback path.
        assert!(
            !said("ubuntu24-uefi", fb, true, &["--no-nvram", "--removable"]),
            "{fb}"
        );
    }
    // --reformat of this system's / doesn't break the other's fallback: the
    // note, no problem.
    assert!(said(
        "ubuntu24-uefi",
        "EFI/arch/grubx64.efi",
        true,
        &["--no-nvram", "--reformat", "/=xfs"]
    ));
    // Its own fallback, renewed, starts it.
    assert!(!said("ubuntu24-uefi", "EFI/ubuntu/shimx64.efi", true, no));
}

/// --removable where grub-install isn't Debian's copies EFI/ID's own
/// loader to the fallback path: this system's, so whether a shim goes with
/// it is whether EFI/ID has one, not whether the source was started through
/// the passed-over system's.
#[test]
fn removable_copies_what_the_own_directory_has() {
    let efi = "/mnt/bko-target/boot/efi/EFI";
    for (shim, want) in [
        (
            false,
            format!("cp {efi}/arch/grubx64.efi {efi}/BOOT/BOOTX64.EFI'"),
        ),
        (
            true,
            format!(
                "cp {efi}/arch/shimx64.efi {efi}/BOOT/BOOTX64.EFI && cp {efi}/arch/grubx64.efi {efi}/BOOT/grubx64.efi'"
            ),
        ),
    ] {
        let files = esp_of(&["arch", "debian"], "");
        let files = if shim {
            files
        } else {
            files.replace(r#", {"path": "EFI/arch/shimx64.efi"}"#, "")
        };
        assert_eq!(files.contains("EFI/arch/shimx64.efi"), shim);
        let mut v = started_from("ubuntu24-uefi", &files, "debian");
        *at_mut(&mut v, &["os", "id"]) = Value::Str("arch".into());
        *at_mut(&mut v, &["os", "version_id"]) = Value::Null;
        *at_mut(&mut v, &["boot", "loader", "via_shim"]) = true.into();
        let j = v
            .compact()
            .replace(r#""grub2-common":"#, r#""x-grub2-common":"#)
            .replace(r#""grub-common":"#, r#""x-grub-common":"#)
            .replace(r#""package":"grub-efi-"#, r#""package":"x-grub-efi-"#);
        let b = built_from(&j, &["--removable"]);
        assert_eq!(id_written(&b), "arch");
        let bt = text(b.stage(Stage::Boot));
        assert!(bt.contains(&want), "{bt}");
    }
}

/// A system can have two directories, the installer's and the one
/// grub-install makes of GRUB_DISTRIBUTOR (elementary's EFI/ubuntu and
/// EFI/elementary, Linux Lite's EFI/Linux_Lite and EFI/linux): a fallback
/// that is a copy of either's loader isn't positively another system's, so
/// grub-install is run as ever, and renews it.  With no boot entry the note
/// and the --reformat problem say "overwritten", as before 61892bc6.  A
/// third directory's is still kept.
#[test]
fn ubuntu_grub_fallback_of_the_systems_second_directory() {
    let files = |dirs: [&str; 2], fb: &str| {
        let d = |d: &str| {
            format!(r#"{{"path": "EFI/{d}/grubx64.efi"}}, {{"path": "EFI/{d}/shimx64.efi"}}"#)
        };
        format!(
            r#"[{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/{fb}"}}, {}, {}, {}]"#,
            d("debian"),
            d(dirs[0]),
            d(dirs[1])
        )
    };
    // The plan of J, GRUB written to EFI/ID: whether the fallback is kept;
    // the notes; the problems.
    let plan = |j: &str, id: &str, extra: &[&str]| {
        let b = built_from(j, extra);
        let bt = text(b.stage(Stage::Boot));
        let kept = bt.contains("--no-extra-removable");
        let install = format!(
            "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={id} --no-nvram\n"
        );
        assert_eq!(bt.contains(&format!("\n{install}")), !kept, "{bt}");
        assert!(bt.contains(&format!("--bootloader-id={id} ")), "{bt}");
        (kept, b.notes.join("\n"), b.problems.join("\n"))
    };
    let elementary = ["elementary", "ubuntu"];
    let lite = ["Linux_Lite", "linux"];
    // Linux Lite's GRUB_DISTRIBUTOR; its os-release ID is ubuntu.
    let lites = |j: String| {
        let mut v = crate::json::parse(&j).unwrap();
        *at_mut(
            &mut v,
            &["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"],
        ) = Value::Str("Linux Lite".into());
        v.compact()
    };
    let reformat: &[&str] = &["--reformat", "/=xfs"];
    // With a boot entry (EFI/ubuntu's): nothing to say.
    for fb in ["elementary/shimx64.efi", "elementary/grubx64.efi"] {
        let j = with_esp_files("elementary8", &files(elementary, fb), true);
        for extra in [&[][..], &["--no-nvram"], reformat] {
            let (kept, n, p) = plan(&j, "ubuntu", extra);
            assert!(!kept, "{fb}");
            assert!(
                !n.contains("booting fallback") && !n.contains("another system's, left"),
                "{n}"
            );
            assert!(!p.contains("fallback"), "{p}");
        }
    }
    // With none: GRUB to the one its name says.
    for (j, id, other) in [
        (
            with_esp_files(
                "elementary8",
                &files(elementary, "ubuntu/grubx64.efi"),
                false,
            ),
            "elementary",
            "ubuntu",
        ),
        (
            lites(with_esp_files(
                "ubuntu24-uefi",
                &files(lite, "linux/grubx64.efi"),
                false,
            )),
            "Linux_Lite",
            "linux",
        ),
    ] {
        let said = format!(
            "is a copy of EFI/{other}'s loader, and is overwritten: GRUB is written to EFI/{id}, "
        );
        let (kept, n, p) = plan(&j, id, &[]);
        assert!(!kept && n.contains(&said) && p.is_empty(), "{n}\n{p}");
        assert!(!n.contains("not renewed"), "{n}");
        let (kept, n, p) = plan(&j, id, reformat);
        assert!(!kept && n.contains(&said), "{n}");
        assert!(
            p.contains(&format!("--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/{other}'s GRUB, which this system's grub-install (Ubuntu's) overwrites")),
            "{p}"
        );
    }
    // Debian's, beside both: kept.
    for (j, id) in [
        (
            with_esp_files(
                "elementary8",
                &files(elementary, "debian/shimx64.efi"),
                true,
            ),
            "ubuntu",
        ),
        (
            lites(with_esp_files(
                "ubuntu24-uefi",
                &files(lite, "debian/shimx64.efi"),
                false,
            )),
            "Linux_Lite",
        ),
    ] {
        assert!(plan(&j, id, &[]).0, "{id}");
    }
}

/// With no version of GRUB's package in the dump, the os-release ID says
/// whose grub-install it is.
#[test]
fn ubuntu_grub_by_os_id() {
    let files = r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/ubuntu/shimx64.efi"}]"#;
    let j = with_esp_files("ubuntu24-uefi", files, true)
        .replace(r#""grub2-common":"#, r#""x-grub2-common":"#)
        .replace(r#""grub-common":"#, r#""x-grub-common":"#);
    let bt = |j: &str| text(built_from(j, &[]).stage(Stage::Boot));
    assert!(bt(&j).contains("--no-extra-removable"));
    // A version goes before the ID.
    let debians =
        with_esp_files("ubuntu24-uefi", files, true).replace("2.12-1ubuntu7.3", "2.12-9+deb13u2");
    assert!(!bt(&debians).contains("extra-removable"));
    // Mint's Debian edition has Mint's ID and Debian's GRUB, with a version
    // and without: a real Ubuntu's fallback beside its EFI/debian needs no
    // --no-extra-removable.  The Ubuntu-based Mint's grub-install does,
    // beside a Debian's.
    let mint = |j: &str, ver: &str| {
        let mut v = crate::json::parse(j).unwrap();
        *at_mut(&mut v, &["os", "id"]) = Value::Str("linuxmint".into());
        *at_mut(&mut v, &["os", "version_id"]) = Value::Str(ver.into());
        bt(&v.compact())
    };
    assert!(mint(&j, "22").contains("--no-extra-removable"));
    let ubuntus_fallback = r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/ubuntu/shimx64.efi"},
        {"path": "EFI/debian/shimx64.efi"},
        {"path": "EFI/ubuntu/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}]"#;
    for j in [debians, j] {
        let mut v = crate::json::parse(&j).unwrap();
        *at_mut(&mut v, &["boot", "esps", "0", "contents", "files"]) =
            crate::json::parse(ubuntus_fallback).unwrap();
        let bt = mint(&v.compact(), "7");
        assert!(
            bt.contains("--bootloader-id=debian") && !bt.contains("extra-removable"),
            "{bt}"
        );
    }
}

/// `GRUB_KEEP_FALLBACK` run by sh as the plan has it, on fake
/// grub-installs: --no-extra-removable is given when its --help lists it
/// (on standard output or error), else the command is as planned; its exit
/// status is the step's.  The fake writes EFI/BOOT unless told not to, as
/// Ubuntu's does.
#[test]
fn grub_keep_fallback_runs() {
    let files = r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/ubuntu/shimx64.efi"}]"#;
    let b = built_from(&with_esp_files("ubuntu24-uefi", files, true), &[]);
    let argv = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.iter().any(|a| a == GRUB_KEEP_FALLBACK))
        .expect("the step")
        .argv
        .clone();
    let dir = crate::testutil::TempDir::new("keepfb");
    let root = dir.path().to_str().unwrap().to_string();
    let run = |help: &str, exit: i32| -> (Option<i32>, Vec<String>, String) {
        std::fs::write(format!("{root}/fallback"), "debian's\n").unwrap();
        let _ = std::fs::remove_file(format!("{root}/args"));
        let bin = fakes(
            dir.path(),
            &[
                (
                    "chroot",
                    "[ \"$1\" = /mnt/bko-target ] || exit 99; shift; exec \"$@\"".into(),
                ),
                (
                    "grub-install",
                    format!(
                        "if [ \"$1\" = --help ]; then {help}; exit 0; fi\nprintf '%s\\n' \"$@\" >> {root}/args\ncase \" $* \" in *' --no-extra-removable '*) ;; *) echo ubuntu > {root}/fallback ;; esac\nexit {exit}"
                    ),
                ),
            ],
        );
        let st = std::process::Command::new(format!("{bin}/{}", argv[0]))
            .args(&argv[1..])
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .status()
            .unwrap();
        (
            st.code(),
            std::fs::read_to_string(format!("{root}/args"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect(),
            std::fs::read_to_string(format!("{root}/fallback")).unwrap(),
        )
    };
    let plain = [
        "--target=x86_64-efi",
        "--efi-directory=/boot/efi",
        "--bootloader-id=ubuntu",
        "--no-nvram",
    ];
    let mut kept = plain.to_vec();
    kept.push("--no-extra-removable");
    let ubuntus = "echo '      --no-extra-removable   Do not install bootloader code to the removable'; echo '                             media path.'";
    for help in [ubuntus.to_string(), format!("{{ {ubuntus}; }} >&2")] {
        let (st, args, fb) = run(&help, 0);
        assert_eq!((st, fb.as_str()), (Some(0), "debian's\n"));
        assert_eq!(args, kept);
    }
    // Debian's, and upstream's: no such option, so it isn't given.
    for help in [
        "echo '      --force-extra-removable  force installation to the removable media path also'",
        "echo '      --removable            the installation device is removable.'",
        "echo 'Usage: grub-install [OPTION...]'",
    ] {
        let (st, args, _) = run(help, 0);
        assert_eq!(st, Some(0));
        assert_eq!(args, plain, "{help}");
    }
    // Its failure is the step's.
    let (st, args, _) = run(ubuntus, 3);
    assert_eq!(st, Some(3));
    assert_eq!(args, kept);
}

/// Kali (docs/design/kali.md): Debian's arms as they are, named EFI/kali.
/// UEFI without shim (Kali has no shim-signed): grub-install into
/// EFI/kali with no NVRAM write, update-grub with os-prober off, the
/// update-initramfs step, and the source's boot entry made again.  The
/// guest's ESP has the removable copy too (force-efi-extra-removable),
/// which comes back with the ESP; grub-install writes it again only
/// with --removable.  Through shim (a Kali that had one) the same arm,
/// as on Debian; BIOS, Debian's i386-pc arm.
#[test]
fn kali_boot_tools() {
    let kali = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "kali", "version_id": "2026.3""#,
        )
        .replace(r#""hostname": "deb13""#, r#""hostname": "kali""#);
    let id_of = |bt: &str| {
        let at = bt.find("--bootloader-id=").expect(bt) + "--bootloader-id=".len();
        bt[at..].split_whitespace().next().unwrap().to_string()
    };
    let esp = r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/BOOT/grubx64.efi"}, {"path": "EFI/kali/grubx64.efi"}, {"path": "EFI/kali/grub.cfg"}]}}]"#;
    let uefi = |loader: &str, efi: &str| {
        kali.replace(
            r#""firmware": {"mode": "bios"}"#,
            r#""firmware": {"mode": "uefi"}"#,
        )
        .replace(
            r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#,
            &format!(r#""loader": {loader}"#),
        )
        .replace(
            r#""efi": null,"#,
            &format!(r#""efi": {efi}, "esps": {esp},"#),
        )
    };
    let plain =
        r#"{"name": "grub", "firmware": "uefi", "via_shim": false, "package": "grub-efi-amd64"}"#;
    let install = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=kali --no-nvram\n";
    let cfg = "chroot /mnt/bko-target env LANG=C update-grub\n";
    let initramfs = "chroot /mnt/bko-target update-initramfs -u -k all\n";

    // The vm-run guest: booted at the fallback path from blank variables,
    // so no entry at all; the ESP's EFI/kali names it.
    let b = built_from(&uefi(plain, r#"{"entries": [], "boot_order": []}"#), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(id_of(&bt), "kali");
    let (i, g, c) = (
        bt.find(initramfs).expect(&bt),
        bt.find(install).expect(&bt),
        bt.find(cfg).expect(&bt),
    );
    let off = bt
        .find("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober")
        .expect(&bt);
    assert!(i < g && g < off && off < c, "{bt}");
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig")
            && !bt.contains("--removable")
            && !bt.contains("efibootmgr")
            && !bt.contains("--target=i386-pc"),
        "{bt}"
    );

    // A real PC's install: NVRAM's entry for EFI/kali, made again after
    // update-grub.
    let entry = r#"{"number": "0001", "description": "kali", "file": "\\EFI\\kali\\grubx64.efi", "partition": {"device": "vda1"}}"#;
    let efi =
        format!(r#"{{"entries": [{entry}], "boot_current": "0001", "boot_order": ["0001"]}}"#);
    let bt = text(built_from(&uefi(plain, &efi), &[]).stage(Stage::Boot));
    assert_eq!(id_of(&bt), "kali");
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label kali --loader '\\EFI\\kali\\grubx64.efi'\n").expect(&bt);
    assert!(
        bt.find(install).expect(&bt) < bt.find(cfg).unwrap() && bt.find(cfg).unwrap() < nvram,
        "{bt}"
    );
    // --removable: the fallback copy too; --no-nvram: no entry.
    let bt = text(built_from(&uefi(plain, &efi), &["--removable"]).stage(Stage::Boot));
    assert!(bt.contains("*--force-extra-removable*) chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=kali --no-nvram --force-extra-removable ;; "), "{bt}");
    let bt = text(built_from(&uefi(plain, &efi), &["--no-nvram"]).stage(Stage::Boot));
    assert!(bt.contains(install) && !bt.contains("efibootmgr"), "{bt}");

    // Through shim: Debian's arm still, shim's entry made again.
    let shim = r#"{"name": "grub", "firmware": "uefi", "via_shim": true, "package": "grub-efi-amd64-signed", "shim_package": "shim-signed"}"#;
    let entry = r#"{"number": "0001", "description": "kali", "file": "\\EFI\\kali\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    let b = built_from(
        &uefi(
            shim,
            &format!(r#"{{"entries": [{entry}], "boot_current": "0001", "boot_order": ["0001"]}}"#),
        ),
        &[],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert!(
        bt.contains(install)
            && bt.contains(cfg)
            && bt.contains("--loader '\\EFI\\kali\\shimx64.efi'\n")
            && !bt.contains("grub-mkconfig"),
        "{bt}"
    );

    // BIOS: Debian's i386-pc arm, with debconf's note.
    let b = built_from(&kali, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    let g = bt
        .find("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    assert!(
        bt.find(initramfs).expect(&bt) < g && g < bt.find(cfg).expect(&bt),
        "{bt}"
    );
    assert!(
        !bt.contains("x86_64-efi") && !bt.contains("grub-mkconfig") && !bt.contains("efibootmgr"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n
                .starts_with("debconf's grub-pc/install_devices still names the source's disks")),
        "{:?}",
        b.notes
    );
}

/// Upstream GRUB on UEFI, as Alpine's setup-disk installs it: EFI/alpine
/// and a copy of its image at the fallback path (EFI/boot/bootx64.efi).
/// `BackShot2`'s fail-002 (testvm/backshot2/cases): grub-install renews
/// EFI/alpine only, and the fallback the firmware boots kept the old
/// /boot partition's number, so the copy is renewed too.  fail-003:
/// --removable gave grub-install Debian's --force-extra-removable,
/// which upstream GRUB refuses; the image is copied there instead.
#[test]
fn upstream_uefi_grub_fallback_copy_and_removable() {
    let alpine = sample::bios_mbr().replace(
        r#""id": "debian", "version_id": "13""#,
        r#""id": "alpine", "version_id": "3.24.3""#,
    );
    let esp = |same: &str| {
        format!(
            r#"[{{"device": "vda1", "mounted_at": "/boot/efi", "contents": {{"files": [{{"path": "EFI/alpine/grubx64.efi"}}, {{"path": "EFI/boot/bootx64.efi"{same}}}]}}}}]"#
        )
    };
    let uefi = |loader: &str, esp: &str| {
        alpine
            .replace(
                r#""firmware": {"mode": "bios"}"#,
                r#""firmware": {"mode": "uefi"}"#,
            )
            .replace(
                r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#,
                &format!(r#""loader": {loader}"#),
            )
            .replace(
                r#""efi": null,"#,
                &format!(r#""efi": {{"entries": [], "boot_order": []}}, "esps": {esp},"#),
            )
    };
    let plain = r#"{"name": "grub", "firmware": "uefi", "via_shim": false, "package": "grub-efi"}"#;
    let copy = esp(r#", "same_as": "EFI/alpine/grubx64.efi""#);
    let install = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=alpine --no-nvram\n";
    let renew = "cp /mnt/bko-target/boot/efi/EFI/alpine/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n";

    // fail-002: the copy renewed after grub-install, before grub.cfg.
    let bt = text(built_from(&uefi(plain, &copy), &[]).stage(Stage::Boot));
    let (i, r, c) = (
        bt.find(install).expect(&bt),
        bt.find(renew).expect(&bt),
        bt.find("grub-mkconfig -o /boot/grub/grub.cfg").expect(&bt),
    );
    assert!(i < r && r < c, "{bt}");
    assert!(!bt.contains("fallback-is-grub"), "{bt}");
    // Named either way round by same_as, or both naming a third.
    let twin = r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/alpine/grubx64.efi", "same_as": "EFI/boot/bootx64.efi"}, {"path": "EFI/boot/bootx64.efi", "same_as": "EFI/alpine/grubx64.efi"}]}}]"#;
    assert!(text(built_from(&uefi(plain, twin), &[]).stage(Stage::Boot)).contains(renew));
    let third = r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/BOOT/grubx64.efi", "same_as": "EFI/alpine/grubx64.efi"}, {"path": "EFI/alpine/grubx64.efi", "same_as": "EFI/BOOT/grubx64.efi"}, {"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/BOOT/grubx64.efi"}]}}]"#;
    assert!(text(built_from(&uefi(plain, third), &[]).stage(Stage::Boot)).contains(renew));
    // A fallback that isn't GRUB's copy (another loader) is left.
    let bt = text(built_from(&uefi(plain, &esp("")), &[]).stage(Stage::Boot));
    assert!(
        bt.contains(install) && !bt.contains(renew) && !bt.contains("BOOTX64"),
        "{bt}"
    );
    // With --reformat, the dump's word for it is enough.
    let bt = text(built_from(&uefi(plain, &copy), &["--reformat", "/=xfs"]).stage(Stage::Boot));
    assert!(
        bt.contains(renew) && !bt.contains("fallback-is-grub"),
        "{bt}"
    );

    // fail-003: --removable copies the image; no Debian option.
    for files in [copy.as_str(), &esp("")] {
        let bt = text(built_from(&uefi(plain, files), &["--removable"]).stage(Stage::Boot));
        assert!(
            !bt.contains("--no-nvram --force-extra-removable") && bt.contains(install),
            "{bt}"
        );
        let cp = bt.find("mkdir -p /mnt/bko-target/boot/efi/EFI/BOOT && cp /mnt/bko-target/boot/efi/EFI/alpine/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI").expect(&bt);
        assert!(
            bt.find(install).unwrap() < cp && !bt.contains(renew),
            "{bt}"
        );
    }
    // Through shim: shim at the fallback path, GRUB beside it.
    let shim = r#"{"name": "grub", "firmware": "uefi", "via_shim": true, "package": "grub-efi"}"#;
    let bt = text(built_from(&uefi(shim, &esp("")), &["--removable"]).stage(Stage::Boot));
    assert!(bt.contains("cp /mnt/bko-target/boot/efi/EFI/alpine/shimx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI && cp /mnt/bko-target/boot/efi/EFI/alpine/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/grubx64.efi"), "{bt}");
    // Debian's GRUB (grub-common, or its family's ids) keeps its option.
    let deb = uefi(plain, &esp(""))
        .replace(
            r#""id": "alpine", "version_id": "3.24.3""#,
            r#""id": "devuan", "version_id": "6""#,
        )
        .replace(
            r#""kernels":"#,
            r#""packages": {"grub-common": "2.12-9"}, "kernels":"#,
        );
    let bt = text(built_from(&deb, &["--removable"]).stage(Stage::Boot));
    // (Chosen by its --help at load time: elementary_removable_by_its_grub_installs_help.)
    assert!(
        bt.contains("--bootloader-id=alpine --no-nvram --force-extra-removable ;; ")
            && !bt.contains("\nsh -c 'mkdir -p"),
        "{bt}"
    );
}

/// `AnduinOS` (docs/design/anduinos.md): Ubuntu's update-grub and the
/// generic dracut loop; through shim (or with the MOK in the dump) no
/// grub-install, only grub.cfg and the boot entry, and a note naming the
/// MOK; without shim, Ubuntu's arms, with the ESP directory's case kept.
#[test]
fn anduinos_boot_tools() {
    const FP: &str = "5d41402abc4b2a76b9719d911017c592aaaabbbbccccddddeeeeffff00001111";
    let base = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "anduinos", "version_id": "2.0.5""#,
        )
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "dracut"}, "packages": {PKGS},"#,
        );
    let uefi = |loader: &str, pkgs: &str| {
        let entry = r#"{"number": "0001", "description": "AnduinOS", "file": "\\EFI\\AnduinOS\\shimx64.efi", "partition": {"device": "vda1"}}"#;
        base.replace("{PKGS}", pkgs)
            .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
            .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, &format!(r#""loader": {loader}"#))
            .replace(r#""efi": null,"#, &format!(r#""efi": {{"entries": [{entry}], "boot_current": "0001", "boot_order": ["0001"]}}, "esps": [{{"device": "vda1", "mounted_at": "/boot/efi", "contents": {{"files": [{{"path": "EFI/AnduinOS/shimx64.efi"}}, {{"path": "EFI/AnduinOS/grubx64.efi"}}]}}}}],"#))
    };
    let ours = r#"{"anduinos-grub": "2.0.5+repack1-2", "anduinos-shim-signed": "15.8-1", "anduinos-btrfs-snapshots-manager": "2.0.5-3", "dracut": "110-11ubuntu0.1"}"#;
    let mok = format!(r#""mok": {{"cert": "/var/lib/shim-signed/mok/MOK.der", "sha256": "{FP}"}}"#);
    let shim = format!(
        r#"{{"name": "grub", "firmware": "uefi", "via_shim": true, "package": "anduinos-grub", {mok}}}"#
    );
    let dracut = &format!(
        "chroot /mnt/bko-target sh -c {}\n",
        shell_quote(DRACUT_EACH_KERNEL)
    );
    let snap_note = |n: &[String]| {
        n.iter().any(|n| n.starts_with("AnduinOS: the Disk Snapshots Manager's records name each snapshot by its Btrfs subvolume UUID"))
    };
    let mok_note = |n: &[String]| {
        n.iter()
            .find(|n| n.starts_with("AnduinOS: shim, MokManager and AnduinOS's GRUB"))
            .cloned()
    };

    // Through shim, its MOK in the dump.
    let b = built_from(&uefi(&shim, ours), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert!(
        !bt.contains("grub-install")
            && !bt.contains("grub-mkconfig")
            && !bt.contains("update-initramfs"),
        "{bt}"
    );
    let d = bt.find(dracut).expect(&bt);
    let off = bt
        .find("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober")
        .expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C update-grub\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label AnduinOS --loader '\\EFI\\AnduinOS\\shimx64.efi'\n").expect(&bt);
    assert!(d < off && off < cfg && cfg < nvram, "{bt}");
    let n = mok_note(&b.notes).expect(&b.notes.join("\n"));
    assert!(
        n.contains(&format!(
            "signed with the MOK /var/lib/shim-signed/mok/MOK.der (SHA-256 {FP})"
        )),
        "{n}"
    );
    assert!(
        n.contains("grub-install --target=x86_64-efi isn't run")
            && n.contains(
                "`mokutil --import /var/lib/shim-signed/mok/MOK.der`, then confirm it at MokManager"
            )
            && n.contains("or turn Secure Boot off"),
        "{n}"
    );
    assert!(snap_note(&b.notes), "{:?}", b.notes);
    // --no-nvram: still no grub-install, and no entry.
    let bt = text(built_from(&uefi(&shim, ours), &["--no-nvram"]).stage(Stage::Boot));
    assert!(
        !bt.contains("grub-install") && !bt.contains("efibootmgr") && bt.contains("update-grub\n"),
        "{bt}"
    );
    // The MOK alone (booted at the fallback path, shim not told), or
    // shim with anduinos-grub but no MOK in the dump: kept too.
    for loader in [
        format!(r#"{{"name": "grub", "firmware": "uefi", "via_shim": false, {mok}}}"#),
        r#"{"name": "grub", "firmware": "uefi", "via_shim": true, "mok": null}"#.to_string(),
    ] {
        let b = built_from(&uefi(&loader, ours), &[]);
        let bt = text(b.stage(Stage::Boot));
        assert!(
            !bt.contains("grub-install") && bt.contains("update-grub\n"),
            "{loader}: {bt}"
        );
        assert!(mok_note(&b.notes).is_some(), "{loader}: {:?}", b.notes);
    }
    let b = built_from(
        &uefi(
            r#"{"name": "grub", "firmware": "uefi", "via_shim": true}"#,
            ours,
        ),
        &[],
    );
    assert!(
        mok_note(&b.notes).unwrap().contains(
            "signed with the MOK /var/lib/shim-signed/mok/MOK.der (its fingerprint not in the dump)"
        ),
        "{:?}",
        b.notes
    );

    // UEFI GRUB without shim or a MOK: Ubuntu's arm, as EFI/AnduinOS.
    let b = built_from(
        &uefi(
            r#"{"name": "grub", "firmware": "uefi", "via_shim": false}"#,
            ours,
        ),
        &[],
    );
    let bt = text(b.stage(Stage::Boot));
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=AnduinOS --no-nvram\n").expect(&bt);
    assert!(
        bt.find(dracut).unwrap() < install
            && install < bt.find("env LANG=C update-grub\n").unwrap(),
        "{bt}"
    );
    assert!(mok_note(&b.notes).is_none(), "{:?}", b.notes);
    // Before 2.0.5: Ubuntu's signed GRUB through shim, no anduinos-grub.
    let ubuntu = r#"{"grub-efi-amd64-signed": "1.218+2.14-2ubuntu1", "shim-signed": "1.61+15.8-0ubuntu1", "dracut": "110-11ubuntu0.1"}"#;
    let b = built_from(
        &uefi(
            r#"{"name": "grub", "firmware": "uefi", "via_shim": true, "package": "grub-efi-amd64-signed"}"#,
            ubuntu,
        ),
        &[],
    );
    let bt = text(b.stage(Stage::Boot));
    assert!(bt.contains("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=AnduinOS --no-nvram\n") && bt.contains("update-grub\n"), "{bt}");
    assert!(
        mok_note(&b.notes).is_none() && !snap_note(&b.notes),
        "{:?}",
        b.notes
    );

    // BIOS: Ubuntu's arm, with dracut's loop; the snapshot note on btrfs.
    let b = built_from(&base.replace("{PKGS}", ours), &[]);
    let bt = text(b.stage(Stage::Boot));
    let d = bt.find(dracut).expect(&bt);
    let install = bt
        .find("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    assert!(
        d < install && install < bt.find("env LANG=C update-grub\n").unwrap(),
        "{bt}"
    );
    assert!(
        !bt.contains("update-initramfs")
            && !bt.contains("grub-mkconfig")
            && !bt.contains("efibootmgr"),
        "{bt}"
    );
    assert!(
        mok_note(&b.notes).is_none() && snap_note(&b.notes),
        "{:?}",
        b.notes
    );
    // Not AnduinOS: a MOK in the dump changes nothing on Ubuntu.
    let u = uefi(&shim, ours).replace(
        r#""id": "anduinos", "version_id": "2.0.5""#,
        r#""id": "ubuntu", "version_id": "26.04""#,
    );
    let b = built_from(&u, &[]);
    assert!(
        text(b.stage(Stage::Boot)).contains("grub-install --target=x86_64-efi"),
        "{:?}",
        b.notes
    );
    assert!(
        mok_note(&b.notes).is_none() && !snap_note(&b.notes),
        "{:?}",
        b.notes
    );
}

/// `AnduinOS`'s erase-disk UEFI install is a BIOS install too (its
/// golden dump): the i386-pc grub-install comes back, before
/// update-grub, and still no x86_64-efi one.  A BIOS boot partition
/// without GRUB's core recorded: neither, and a note.
#[test]
fn anduinos_bios_install_too() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/anduinos2/src.json"
    ))
    .unwrap();
    let note = |n: &[String]| {
        n.iter().any(|n| {
            n.starts_with("vda has a BIOS boot partition, but the dump records no GRUB core in it")
        })
    };
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    let bios = bt
        .find("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    assert!(
        bios < bt
            .find("chroot /mnt/bko-target env LANG=C update-grub\n")
            .expect(&bt),
        "{bt}"
    );
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("--target=x86_64-efi") && !note(&b.notes),
        "{bt}\n{:?}",
        b.notes
    );
    let none = j.replace(
        r#""grub_core_present": true"#,
        r#""grub_core_present": false"#,
    );
    assert_ne!(none, j);
    let b = built_from(&none, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(
        !bt.contains("grub-install") && bt.contains("update-grub\n"),
        "{bt}"
    );
    assert!(note(&b.notes), "{:?}", b.notes);
}

/// cmds2-3: a GPT disk that boots both ways (an ESP, and GRUB's core in a
/// BIOS boot partition), dumped under UEFI: the partition stage blanks the
/// disk's start, so the boot stage must write the i386-pc boot code again,
/// as it does for `AnduinOS` (`anduinos_bios_install_too`).  The generic UEFI
/// GRUB arm (Debian) and the /boot/grub2 through-shim one (Fedora).
#[test]
#[ignore = "cmds2-3: a UEFI+BIOS disk gets no BIOS boot code back"]
fn a_disk_that_boots_by_bios_too_gets_its_bios_boot_code_back() {
    let mut lost = Vec::new();
    for (name, at, sectors, install) in [
        ("debian13-hostile", 16_517_120u64, 2048u64, "grub-install"),
        ("fedora44-uefi", 33_552_384, 2015, "grub2-install"),
    ] {
        let mut v = crate::json::parse(&corpus_json(name)).unwrap();
        let disk = v.at_mut(&["storage", "disks", "0"]).unwrap();
        let parts = disk
            .get_mut("partitions")
            .and_then(Value::as_array_mut)
            .unwrap();
        let n = parts.len() + 1;
        parts.push(
            crate::json::parse(&format!(
                r#"{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "start_lba": {at}, "end_lba": {}, "sectors": {sectors}, "start_bytes": {}, "size_bytes": {}, "type": "21686148-6449-6e6f-744e-656564454649", "type_name": "BIOS boot", "uuid": "bc000000-0000-4000-8000-0000000000bb", "partlabel": "bios", "attributes": "0x0000000000000000", "attribute_flags": [], "links": [], "holders": [], "mounted_at": [], "content": null}}"#,
                at + sectors - 1,
                at * 512,
                sectors * 512
            ))
            .unwrap(),
        );
        disk.put(
            "boot_code",
            crate::json::parse(&format!(
                r#"{{"kind": "grub2", "first_bytes": "eb639000000000000000000000000000", "grub_core_lba": {at}, "grub_boot_drive": "0xff", "grub_core_present": true, "grub_core_in": "partition"}}"#
            ))
            .unwrap(),
        );
        v.at_mut(&["boot", "grub"]).unwrap().put(
            "installed_platforms",
            Value::Arr(vec![Value::from("i386-pc"), Value::from("x86_64-efi")]),
        );
        let b = built_from(&v.compact(), &[]);
        let bt = text(b.stage(Stage::Boot));
        // The premise: the partition table has the BIOS boot partition.
        let pt = text(b.stage(Stage::Partition));
        assert!(
            pt.to_ascii_uppercase()
                .contains("21686148-6449-6E6F-744E-656564454649"),
            "{name}: {pt}"
        );
        let bios = bt.lines().any(|l| {
            l.contains(install) && l.contains("--target=i386-pc") && l.ends_with(" /dev/vdb")
        });
        if !bios && b.problems.is_empty() {
            lost.push(format!(
                "{name}: no {install} --target=i386-pc and no problem\nboot stage:\n{bt}notes: {:?}",
                b.notes
            ));
        }
    }
    assert!(lost.is_empty(), "{}", lost.join("\n"));
}

/// `corpus_json(name)` with a BIOS boot partition added to its first disk
/// at AT (SECTORS long), and the disk's boot code GRUB's with its core
/// there (CORE) or not found there.
fn with_bios_boot(name: &str, at: u64, sectors: u64, core: bool) -> String {
    let mut v = crate::json::parse(&corpus_json(name)).unwrap();
    let disk = v.at_mut(&["storage", "disks", "0"]).unwrap();
    let parts = disk
        .get_mut("partitions")
        .and_then(Value::as_array_mut)
        .unwrap();
    let n = parts.len() + 1;
    parts.push(
        crate::json::parse(&format!(
            r#"{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "start_lba": {at}, "end_lba": {}, "sectors": {sectors}, "start_bytes": {}, "size_bytes": {}, "type": "21686148-6449-6e6f-744e-656564454649", "type_name": "BIOS boot", "uuid": "bc000000-0000-4000-8000-0000000000bb", "partlabel": "bios", "attributes": "0x0000000000000000", "attribute_flags": [], "links": [], "holders": [], "mounted_at": [], "content": null}}"#,
            at + sectors - 1,
            at * 512,
            sectors * 512
        ))
        .unwrap(),
    );
    disk.put(
        "boot_code",
        crate::json::parse(&format!(
            r#"{{"kind": "grub2", "first_bytes": "eb639000000000000000000000000000", "grub_core_lba": {at}, "grub_boot_drive": "0xff", "grub_core_present": {core}, "grub_core_in": "partition"}}"#
        ))
        .unwrap(),
    );
    v.compact()
}

/// Every stage's commands, as the plan shows them.
fn all_stages(b: &Built) -> String {
    [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Restore,
        Stage::Boot,
        Stage::Close,
    ]
    .iter()
    .map(|st| text(b.stage(*st)))
    .collect()
}

/// cmds2-3, B5 (option 3): a UEFI disk that boots by BIOS too (GRUB's core
/// in its BIOS boot partition), restored by an arm that writes no BIOS
/// GRUB (Debian's generic UEFI GRUB, Fedora's through shim), gets a
/// WARNING that it boots by UEFI only and how to install GRUB for BIOS by
/// hand; nothing a stage runs changes.  A BIOS boot partition with no core
/// in the dump, an arm that writes the BIOS GRUB (`AnduinOS`, the
/// transactional one, `TrueNAS`) and a BIOS source get none.
#[test]
fn a_disk_that_boots_by_bios_too_is_warned_of_when_its_bios_code_isnt_written() {
    for (name, at, sectors, tool) in [
        ("debian13-hostile", 16_517_120u64, 2048u64, "grub-install"),
        ("fedora44-uefi", 33_552_384, 2015, "grub2-install"),
    ] {
        let b = built_from(&with_bios_boot(name, at, sectors, true), &[]);
        let warned: Vec<&String> = b
            .notes
            .iter()
            .filter(|n| n.contains("boots by BIOS too"))
            .collect();
        assert_eq!(warned.len(), 1, "{name}: {:#?}", b.notes);
        let n = warned[0];
        assert!(
            n.starts_with(
                "WARNING: vda boots by BIOS too (GRUB's core is in its BIOS boot partition, vda"
            ) && n
                .contains("this restore writes no BIOS boot code, so /dev/vdb boots by UEFI only")
                && n.contains(&format!(
                    "`{tool} --target=i386-pc /dev/vdb` in a chroot of the restored system"
                )),
            "{name}: {n}"
        );
        let none = built_from(&with_bios_boot(name, at, sectors, false), &[]);
        assert!(
            !none.notes.iter().any(|n| n.contains("boots by BIOS too")),
            "{name}: {:#?}",
            none.notes
        );
        assert_eq!(all_stages(&b), all_stages(&none), "{name}");
        assert_eq!(b.problems, none.problems, "{name}");
    }
    for name in ["anduinos2", "microos", "truenas25", "rocky10-lvm"] {
        let b = built_from(&corpus_json(name), &[]);
        assert!(
            !b.notes.iter().any(|n| n.contains("boots by BIOS too")),
            "{name}: {:#?}",
            b.notes
        );
    }
}

/// --reformat's fallback loader: whether it was a copy of GRUB is told
/// before the first grub-install, so a stage stopped anywhere and run again
/// renews it as one run does, and never one that was no copy.  Where the ESP
/// wasn't mounted in the first run, the compare is made in the next.
#[test]
fn a_reformats_fallback_is_renewed_after_a_stop_anywhere() {
    if std::process::Command::new("bash")
        .args(["-c", "true"])
        .output()
        .is_err()
    {
        eprintln!("skipped: no bash");
        return;
    }
    let t = crate::testutil::TempDir::new("fallback-again");
    let (root, run) = (t.path().join("target"), t.path().join("run"));
    let b = built_from(
        &corpus_json("mageia10"),
        &["--target", root.to_str().unwrap(), "--reformat", "/=xfs"],
    );
    let boot = b.stage(Stage::Boot);
    let is = |c: &Cmd| c.argv.iter().any(|a| a.contains("/fallback-is-grub"));
    let at: Vec<usize> = (0..boot.len()).filter(|i| is(&boot[*i])).collect();
    let [keep, renew] = at[..] else {
        panic!("{at:?}: {}", text(boot))
    };
    let steps: Vec<String> = boot[keep..=renew]
        .iter()
        .map(|c| match &c.argv[..] {
            [sh, _, script] if sh == "sh" => script.clone(),
            argv => argv.join(" "),
        })
        .map(|s| s.replace(RUN_DIR, run.to_str().unwrap()))
        .collect();
    assert!(
        steps.len() == 3 && steps[1].contains(" grub2-install "),
        "{steps:?}"
    );
    let efi = root.join("boot/EFI/EFI");
    let (own, fallback) = (efi.join("mageia/grubx64.efi"), efi.join("BOOT/BOOTX64.EFI"));
    let install = format!("echo new > {}", own.display());
    let bin = fakes(t.path(), &[("chroot", install)]);
    for (name, grub, fb, then) in [
        ("a copy", Some("old"), Some("old"), Some("new\n")),
        ("another loader", Some("old"), Some("other"), Some("other")),
        ("none", Some("old"), None, None),
        ("no GRUB there", None, Some("other"), Some("other")),
    ] {
        let fresh = || {
            let _ = std::fs::remove_dir_all(&root);
            for (p, what) in [(&own, grub), (&fallback, fb)] {
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                if let Some(what) = what {
                    std::fs::write(p, what).unwrap();
                }
            }
        };
        let state = || format!("{:?}", std::fs::read_to_string(&fallback).ok());
        stopped_anywhere_and_run_again(name, &steps, &bin, &run, &fresh, &state);
        let then = format!("{:?}", then.map(str::to_string));
        assert_eq!(state(), then, "{name}");
        let _ = std::fs::remove_dir_all(&root);
        assert!(run_steps(&steps, &bin, Some((1, 0))));
        fresh();
        assert!(!run_steps(&steps, &bin, None));
        assert_eq!(state(), then, "{name}: the ESP mounted late");
    }
}

/// cmds2-6: debconf names only disk 1, and grub-install was run on disk 2 of
/// the md RAID1 by hand (ubuntu26-zfsmirror: /boot is md0 over both disks,
/// GRUB's boot.img and core in both MBRs).  The partition stage blanks disk
/// 2's MBR: it must get boot code again, or a note must say it gets none.
#[test]
fn a_mirror_disk_that_held_grub_but_debconf_omits_is_not_left_blank_unsaid() {
    let j = zfsmirror_json();
    let both = r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#;
    assert!(j.contains(both));
    let j = j.replace(both, r#""grub-pc/install_devices": "/dev/vda""#);
    let v = crate::json::parse(&j).unwrap();
    assert_eq!(
        v.at(&["storage", "disks", "1", "boot_code", "grub_core_present"]),
        Some(&Value::Bool(true))
    );
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let got = bios_grub_targets(&b);
    let said = b.notes.iter().any(|n| {
        (n.contains("vdb") || n.contains("/dev/sdr"))
            && (n.contains("GRUB") || n.contains("boot code"))
    });
    assert!(
        got.iter().any(|d| d == "/dev/sdr") || said,
        "disk 2 gets no BIOS boot code and no note says so: grub-install on {got:?}\nnotes: {:?}",
        b.notes
    );
}

/// r2fields-8: Debian on BIOS with GRUB in the root partition (debconf's
/// install_devices /dev/vda1) and a generic MBR that chainloads it: that
/// grub-install needs --force (blocklists), and the MBR's code is written
/// again, or load says it isn't.
#[test]
#[ignore = "r2fields-8: GRUB in a partition with a generic MBR gets no boot code"]
fn audit_r2fields8_grub_in_a_partition_boots_again() {
    let mut v = corpus_dump("debian13");
    v.at_mut(&["boot", "grub", "debconf"])
        .unwrap()
        .put("grub-pc/install_devices", "/dev/vda1");
    let disk = v.at_mut(&["storage", "disks", "0"]).unwrap();
    // 440 bytes of another loader's MBR, under the key write-table reads.
    let code = "M8CO0LwA".repeat(55) + "M8CO0Lw=";
    let mbr =
        format!(r#"{{"kind": "unknown", "first_bytes": "33c08ed0bc00", "code_b64": "{code}"}}"#);
    disk.put("boot_code", crate::json::parse(&mbr).unwrap());
    disk.at_mut(&["partitions", "0"]).unwrap().put(
        "boot_code",
        crate::json::parse(r#"{"kind": "grub2"}"#).unwrap(),
    );
    let b = built_pairs(&v.compact(), &[("vda", "sdq")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let steps = every_command(&b);
    let install = steps
        .lines()
        .find(|l| l.contains("grub-install ") && l.split_whitespace().any(|w| w == "/dev/sdq1"))
        .unwrap_or_else(|| panic!("no grub-install on sdq1: {steps}"));
    let mut wrong = Vec::new();
    if !install.split_whitespace().any(|w| w == "--force") {
        wrong.push(format!(
            "grub-install on a partition without --force: {install}"
        ));
    }
    // A step that writes boot code onto the whole disk (not the zeroing).
    let written = steps.lines().any(|l| {
        !l.contains("if=/dev/zero")
            && l.split(|c: char| c.is_whitespace() || c == '=' || c == '\'')
                .any(|w| w == "/dev/sdq")
            && ["bs=440", "count=440", "mbr", "boot-code", "bootcode"]
                .iter()
                .any(|x| l.contains(x))
    });
    if !written && !told(&b, |m| m.contains("MBR") || m.contains("boot code")) {
        wrong.push("the MBR's code is neither written nor spoken of".to_string());
    }
    assert!(wrong.is_empty(), "{wrong:#?}\nnotes {:?}\n{steps}", b.notes);
}

/// A BIOS boot partition whose GRUB core the dump couldn't read
/// (`grub_core_present` null): no BIOS boot code is written over it, and the
/// plan says so.
#[test]
fn boot_stage_writes_no_bios_grub_over_an_unread_core() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/anduinos2/src.json"
    ))
    .unwrap();
    let unread = swapped(
        &j,
        r#""grub_core_present": true"#,
        r#""grub_core_present": null"#,
    );
    let b = built_from(&unread, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(!bt.contains("grub-install"), "{bt}");
    assert!(
        b.notes.iter().any(|n| n
            .starts_with("vda has a BIOS boot partition, but the dump records no GRUB core in it")),
        "{:?}",
        b.notes
    );
}
