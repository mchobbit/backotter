//! Audit B5 (option 3): BIOS boot code a Linux restore doesn't write back
//! is warned of, at dump (report.rs `warn_boot_code`) and in the plan
//! (load/biosboot.rs), and nothing a stage runs changes; a hybrid MBR's
//! entries are written back (audit fit-1, cmds-4).

use super::slackware::slackware15;
use super::{bios_btrfs, bios_btrfs_runner, luks_lvm_tree, refusals, run, uefi_shim};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
use crate::parttable::build::mbr_entry;
use crate::probe::ext;
use crate::sys::FakeRunner;
use crate::testutil::Tree;

fn warnings(v: &Value) -> Vec<String> {
    v.get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn plan(v: &Value, src: &str) -> commands::Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![(src.into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

/// Every stage's commands, as the plan shows them.
fn all_commands(b: &commands::Built) -> String {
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
    .flat_map(|st| b.stage(*st).iter().map(commands::Cmd::shell))
    .collect()
}

/// Rewrites bytes of a file in the tree (a disk's or a partition's node).
fn patch(t: &Tree, abs: &str, at: usize, bytes: &[u8]) {
    let p = t.p(abs);
    let mut b = std::fs::read(&p).unwrap();
    b[at..at + bytes.len()].copy_from_slice(bytes);
    std::fs::write(&p, b).unwrap();
}

/// r2fields-8: a BIOS Debian whose MBR holds syslinux's generic code and
/// whose GRUB went to /boot's partition (debconf names /dev/vda1).  dump
/// warns that the MBR's code isn't kept; the plan's WARNING says so and
/// what to do, and the boot stage's grub-install to the partition is the
/// same as without the WARNING.
#[test]
fn b5_grub_in_a_partition_with_a_generic_mbr_is_warned_of() {
    let t = bios_btrfs();
    let mut mbr = vec![0u8; 440];
    mbr[..3].copy_from_slice(&[0x33, 0xc0, 0xfa]);
    let msg =
        b"Invalid partition table\0Error loading operating system\0Missing operating system.\0";
    mbr[0x100..0x100 + msg.len()].copy_from_slice(msg);
    patch(&t, "/dev/vda", 0, &mbr);
    let vbr = grub::grub2_boot_img(2050);
    patch(&t, "/dev/vda", 2048 * 512, &vbr[..440]);
    patch(&t, "/dev/vda1", 0, &vbr[..440]);
    t.file("/var/cache/debconf/config.dat", "Name: grub-pc/install_devices\nTemplate: grub-pc/install_devices\nValue: /dev/vda1\nOwners: grub-pc\nFlags: seen\n\n");
    let v = run(&t, true, bios_btrfs_runner());
    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(
        disk.at(&["boot_code", "kind"]).and_then(Value::as_str),
        Some("syslinux")
    );
    assert_eq!(
        disk.at(&["partitions", "0", "boot_code"])
            .and_then(Value::as_str),
        Some("grub2")
    );
    let at_dump = warnings(&v);
    assert!(
        at_dump.iter().any(|x| x.starts_with("vda's MBR holds generic boot code (syslinux's MBR or the like), not GRUB's, which starts the GRUB installed in its partition vda1: the dump doesn't record the MBR's code")),
        "{at_dump:#?}"
    );
    let b = plan(&v, "vda");
    let warned: Vec<&String> = b.notes.iter().filter(|n| n.contains("MBR holds")).collect();
    assert_eq!(warned.len(), 1, "{:#?}", b.notes);
    let note = warned[0];
    assert!(note.starts_with("WARNING: vda's MBR holds generic boot code (syslinux's MBR or the like), not GRUB's, which starts the GRUB installed in its partition vda1; Linux dumps don't record the MBR's code, so /dev/vdb's MBR gets none"), "{note}");
    assert!(
        note.contains("the boot stage's grub-install to /dev/vdb1 has no --force"),
        "{note}"
    );
    assert!(note.contains("`install-mbr /dev/vdb`"), "{note}");
    assert!(
        note.contains("`grub-install --target=i386-pc /dev/vdb` in a chroot"),
        "{note}"
    );
    // Notes only: the same dump with GRUB's code in the MBR plans the
    // same commands, with no such WARNING.
    let mut grub_mbr = v.clone();
    *grub_mbr
        .at_mut(&["storage", "disks", "0", "boot_code", "kind"])
        .unwrap() = Value::from("grub2");
    let bg = plan(&grub_mbr, "vda");
    assert!(
        !bg.notes.iter().any(|n| n.contains("MBR holds")),
        "{:#?}",
        bg.notes
    );
    assert_eq!(all_commands(&b), all_commands(&bg));
    assert_eq!(b.problems, bg.problems);
    // The stock guest (GRUB in the MBR): no warning at dump either.
    let v = run(&bios_btrfs(), true, bios_btrfs_runner());
    assert!(!warnings(&v).iter().any(|x| x.contains("MBR holds")));
}

/// fit-1, cmds-4: a GPT disk with a hybrid MBR (the ESP listed as a 0x0c
/// entry, active, beside the 0xEE one).  dump records the entries with
/// their CHS bytes and warns of nothing; the partition stage writes the
/// four entries back over sfdisk's protective MBR, each in its slot, and
/// is otherwise the same as without the hybrid.  Only an extended entry,
/// whose EBRs load doesn't write, is warned of.
#[test]
fn b5_hybrid_mbr_is_written_back() {
    let t = uefi_shim();
    let mut s0 = std::fs::read(t.p("/dev/nvme1n1")).unwrap()[..512].to_vec();
    mbr_entry(&mut s0, 1, 0x80, 0x0c, 2048, 71680);
    s0[463..466].copy_from_slice(&[0x20, 0x21, 0x00]);
    s0[467..470].copy_from_slice(&[0xfe, 0xff, 0xff]);
    patch(&t, "/dev/nvme1n1", 0, &s0);
    let v = run(&t, true, FakeRunner::default());
    let pm = v
        .at(&["storage", "disks", "0", "partition_table", "protective_mbr"])
        .unwrap();
    assert_eq!(
        pm.get("hybrid"),
        Some(&Value::Bool(true)),
        "{}",
        pm.compact()
    );
    let e = pm.at(&["entries", "1"]).unwrap();
    assert_eq!(e.get("number").and_then(Value::as_u64), Some(2), "{}", e.compact());
    assert_eq!(e.get("chs_start").and_then(Value::as_str), Some("202100"));
    assert_eq!(e.get("chs_end").and_then(Value::as_str), Some("feffff"));
    let at_dump = warnings(&v);
    assert!(
        !at_dump.iter().any(|x| x.contains("hybrid MBR")),
        "{at_dump:#?}"
    );
    let b = plan(&v, "nvme1n1");
    assert!(
        !b.notes.iter().any(|n| n.contains("hybrid MBR") || n.contains("MBR beside the GPT")),
        "{:#?}",
        b.notes
    );
    let part = b.stage(Stage::Partition);
    let written: Vec<&commands::Cmd> = part
        .iter()
        .filter(|c| c.argv.iter().any(|a| a.contains("seek=446 count=64")))
        .collect();
    assert_eq!(written.len(), 1, "{}", all_commands(&b));
    let w = written[0].shell();
    assert!(
        w.contains("slot 1 type 0xee") && w.contains("slot 2 type 0x0c partition 1, active"),
        "{w}"
    );
    // The entry's 16 bytes, CHS and all, in slot 2 (bytes 16..32 of the 64).
    let slot2: String = s0[462..478].iter().map(|b| format!("\\{b:03o}")).collect();
    assert!(w.contains(&slot2), "{w}");
    // On a bigger target, the 0xEE entry (which reached the source's end)
    // reaches the target's, CHS end and all; the hybrid entry stays.
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let bigger = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme1n1".into(), "vdb".into())],
            bigger: vec!["nvme1n1".into()],
            target_bytes: vec![("nvme1n1".into(), 128 << 20)],
            ..Mapping::default()
        },
    );
    let wb = bigger
        .stage(Stage::Partition)
        .iter()
        .find(|c| c.argv.iter().any(|a| a.contains("seek=446 count=64")))
        .map(commands::Cmd::shell)
        .unwrap_or_default();
    assert!(wb.contains("slot 1 type 0xee sectors 1+262143,") && wb.contains(&slot2), "{wb}");
    // Without the hybrid entry, the same commands but that one.
    let mut plain = v.clone();
    let pmbr = plain
        .at_mut(&["storage", "disks", "0", "partition_table", "protective_mbr"])
        .unwrap();
    pmbr.put("hybrid", Value::Bool(false));
    if let Some(Value::Arr(a)) = pmbr.get_mut("entries") {
        a.retain(|x| x.get("type").and_then(Value::as_str) == Some("0xee"));
    }
    let bp = plan(&plain, "nvme1n1");
    assert!(
        !bp.stage(Stage::Partition)
            .iter()
            .any(|c| c.argv.iter().any(|a| a.contains("seek=446 count=64"))),
        "{}",
        all_commands(&bp)
    );
    assert_eq!(all_commands(&b).replace(&w, ""), all_commands(&bp));
    assert_eq!(b.problems, bp.problems);
    // An extended entry beside the GPT: the others are written, it is
    // warned of, at dump and in the plan.
    let mut s1 = s0.clone();
    mbr_entry(&mut s1, 2, 0, 0x05, 73728, 2048);
    patch(&t, "/dev/nvme1n1", 0, &s1);
    let mut ebr = vec![0u8; 512];
    ebr[510] = 0x55;
    ebr[511] = 0xaa;
    patch(&t, "/dev/nvme1n1", 73728 * 512, &ebr);
    let v = run(&t, true, FakeRunner::default());
    assert!(
        warnings(&v).iter().any(|x| x.starts_with("nvme1n1 has a hybrid MBR with an extended partition (beside the GPT, its MBR lists partitions of type 0x05)")),
        "{:#?}",
        warnings(&v)
    );
    let b = plan(&v, "nvme1n1");
    let warned: Vec<&String> = b
        .notes
        .iter()
        .filter(|n| n.contains("MBR beside the GPT"))
        .collect();
    assert_eq!(warned.len(), 1, "{:#?}", b.notes);
    assert!(
        warned[0].starts_with("WARNING: nvme1n1's MBR beside the GPT holds entry 3 (type 0x05, an extended partition), which bko-holt load doesn't write back"),
        "{}",
        warned[0]
    );
    assert!(all_commands(&b).contains("seek=446 count=64"));
    // The stock disk: no warning at dump.
    let v = run(&uefi_shim(), true, FakeRunner::default());
    assert!(!warnings(&v).iter().any(|x| x.contains("hybrid MBR")));
}

/// The dump of T: its disks' boot code, its loader, and what it says of the
/// other disk's loader, (as a warning, as a refusal of load's).
fn loader_of(t: &Tree, runner: FakeRunner) -> (Vec<String>, String, [Vec<String>; 2]) {
    let v = run(t, true, runner);
    let disks = v.arr_at(&["storage", "disks"]);
    let kinds = disks
        .iter()
        .filter_map(|d| d.str_at(&["boot_code", "kind"]))
        .map(String::from)
        .collect();
    let of_mbrs = |said: Vec<String>| said.into_iter().filter(|w| w.contains("in its MBR, and"));
    let refused = refusals(&v).into_iter().map(|(text, _)| text).collect();
    let said = [warnings(&v), refused].map(|said| of_mbrs(said).collect());
    let name = v.str_at(&["boot", "loader", "name"]).unwrap();
    (kinds, name.to_string(), said)
}

/// A BIOS system with LILO on vda, where / (btrfs) and /boot are, and GRUB 2
/// in the MBR of a data disk: the dump's loader is LILO, and it says that
/// load refuses that on Debian.  With / and /boot on a disk that holds no
/// loader's code, it is the other disk's, and nothing is said.
#[test]
fn the_dumps_loader_is_the_system_disks() {
    let dumped = |mbr: &[u8]| {
        let t = bios_btrfs();
        patch(&t, "/dev/vda", 0, &mbr[..440]);
        t.disk("vdb", "254:16", &grub::grub2_boot_img(1), 512);
        loader_of(&t, bios_btrfs_runner())
    };
    let (kinds, name, [warned, refused]) = dumped(&grub::lilo_first_stage());
    assert_eq!(kinds, ["lilo", "grub2"]);
    assert_eq!(name, "lilo");
    assert_eq!(refused, ["vda, a disk under / or /boot, has LILO's boot code in its MBR, and vdb has GRUB 2's: this dump takes LILO for the loader that starts this system, and bko-holt load can't install LILO here (it does so only on Slackware, by /etc/lilo.conf), so it refuses this dump; if GRUB 2 starts it, install GRUB 2 on vda too, and dump again"]);
    assert_eq!(warned, refused);
    let (kinds, name, said) = dumped(&[0; 440]);
    assert_eq!(kinds, ["none", "grub2"]);
    assert_eq!((name.as_str(), said), ("grub", [vec![], vec![]]));
}

/// The same with / on LVM in LUKS on sda, and GRUB Legacy there: the disk is
/// found through both.
#[test]
fn the_dumps_loader_is_that_of_the_disk_under_lvm_and_luks() {
    let t = luks_lvm_tree();
    // Only / counts: /boot is a directory of it.
    t.file(
        "/proc/self/mountinfo",
        "26 1 253:1 / / rw,relatime - ext4 /dev/mapper/vg0-root rw\n",
    );
    patch(&t, "/dev/sda", 0, &grub::grub_legacy_stage1()[..440]);
    t.disk("sdb", "8:16", &grub::grub2_boot_img(1), 512);
    let (kinds, name, [warned, refused]) = loader_of(&t, FakeRunner::default());
    assert_eq!(kinds, ["grub-legacy", "grub2"]);
    assert_eq!(name, "grub-legacy");
    assert_eq!(refused, ["sda, a disk under / or /boot, has GRUB Legacy's boot code in its MBR, and sdb has GRUB 2's: this dump takes GRUB Legacy for the loader that starts this system, and bko-holt load can't install GRUB Legacy, so it refuses this dump; if GRUB 2 starts it, install GRUB 2 on sda too, and dump again"]);
    assert_eq!(warned, refused);
}

/// / on vda, which holds no loader's code, and /boot on vdc, which holds
/// LILO's: that counts before GRUB 2's on vdb, which holds neither.
#[test]
fn the_dumps_loader_is_that_of_boots_own_disk() {
    let t = bios_btrfs();
    patch(&t, "/dev/vda", 0, &[0; 440]);
    t.disk("vdb", "254:16", &grub::grub2_boot_img(1), 512);
    let mut img = vec![0u8; 16 << 20];
    img[..512].copy_from_slice(&grub::lilo_first_stage());
    mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, 16384);
    let fs = ext::sample::image(0x4, 0x2 | 0x40, 0x1, "boot");
    img[2048 * 512..][..fs.len()].copy_from_slice(&fs);
    t.disk("vdc", "254:32", &img, 512)
        .partition("vdc", "vdc1", "254:33", 1, 2048, 16384, &img)
        .file("/proc/self/mountinfo", "26 1 0:25 /@rootfs / rw,relatime shared:1 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=256,subvol=/@rootfs\n27 26 254:33 / /boot rw,relatime shared:2 - ext4 /dev/vdc1 rw\n");
    let (kinds, name, [_, refused]) = loader_of(&t, bios_btrfs_runner());
    assert_eq!(kinds, ["none", "grub2", "lilo"]);
    assert_eq!(name, "lilo");
    assert!(
        matches!(&refused[..], [r] if r.starts_with("vdc, a disk under / or /boot, has LILO's")),
        "{refused:#?}"
    );
}

/// Slackware by LILO, which load installs: a warning, and no refusal.
#[test]
fn slackwares_lilo_beside_another_disks_grub_is_only_warned_of() {
    let t = slackware15();
    let alone = loader_of(&t, FakeRunner::default());
    assert_eq!((alone.1.as_str(), alone.2), ("lilo", [vec![], vec![]]));
    t.disk("vdb", "254:16", &grub::grub2_boot_img(1), 512);
    let (_, name, [warned, refused]) = loader_of(&t, FakeRunner::default());
    assert_eq!(name, "lilo");
    assert_eq!(warned, ["vda, a disk under / or /boot, has LILO's boot code in its MBR, and vdb has GRUB 2's: this dump takes LILO for the loader that starts this system, and bko-holt load will install LILO, not GRUB 2; if GRUB 2 starts it, install GRUB 2 on vda too, and dump again"]);
    assert_eq!(refused, [""; 0]);
}
