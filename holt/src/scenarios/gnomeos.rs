// ---- GNOME OS 51 (docs/design/gnome-os.md, GN4) ----------------------------

use super::{MIB, arr, efi_load_option, put, run, s};
use crate::json::Value;
use crate::load::commands::Built;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, fat, luks, misc};
use crate::sys::{FakeRunner, Sys};
use crate::sysupdate::tests::{GN_A_USR, GN_A_VER, GN_B_HASH, GN_B_USR, GN_B_VER, GN_VERITY_UUID};
use crate::testutil::Tree;

const USR_TY: &str = "8484680c-9521-48c6-9c11-b0720656f69e";
const VER_TY: &str = "77ff5f63-e7b6-4633-acf4-1565b864c0e6";
const ROOT_TY: &str = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709";
/// gnomeos51's ESP and root PARTUUIDs, its root's LUKS2 UUID on -tpm
/// (GN4's re-dumps, 2026-12-09).
const ESP_UUID: &str = "cd819ea6-ce39-4ced-b200-2f235c68287f";
const ROOT_UUID: &str = "6491ceb9-f61f-4c4f-9222-90ada1fcbbc2";
const LUKS_UUID: &str = "f3bae2cd-47a1-4aec-a4e3-557a017727f0";
/// The slots' sizes, shrunk (the guests' are 4 GiB and 275 MiB).
const USR_SECTORS: u64 = 8192;
const VER_SECTORS: u64 = 2048;

/// gnomeos51 (LUKS: gnomeos51-tpm) as GN1 built it and GN4 dumped it,
/// shrunk: p1 the ESP at /boot behind gpt-auto's automount (shim, systemd-
/// boot, the two UKIs), p2/p3 slot A (51.1: its usr-verity, then its usr),
/// p4/p5 slot B (51.1-66, booted), p6 `root`, the btrfs top level at /
/// (in a LUKS2 container opened as `root`, with LUKS); /usr the erofs on
/// dm-verity over B, /etc the confext overlay whose upper is the root's
/// own etc, 51.1-66's swap file on loop0.  The real PARTUUIDs, types, GPT
/// names and attributes.
pub(super) fn gnomeos_tree(luks_root: bool) -> Tree {
    use crate::efi::{GLOBAL, LOADER};
    let t = Tree::new(if luks_root {
        "scn-gnomeos51-tpm"
    } else {
        "scn-gnomeos51"
    });
    let a_ver: u64 = 73728;
    let a_usr = a_ver + VER_SECTORS;
    let b_ver = a_usr + USR_SECTORS;
    let b_usr = b_ver + VER_SECTORS;
    let root = b_usr + USR_SECTORS;
    let root_sectors: u64 = 65536;
    let mut img = vec![0u8; 80 * MIB];
    let g60 = 1u64 << 60;
    let g59 = 1u64 << 59;
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "a82070fc-79ea-455f-8c86-b72bae974574",
            parts: vec![
                (ESP, ESP_UUID, 2048, 73727, 0, "esp"),
                (
                    VER_TY,
                    GN_A_VER,
                    a_ver,
                    a_ver + VER_SECTORS - 1,
                    g60,
                    "gnomeos_usr_v_51.1",
                ),
                (
                    USR_TY,
                    GN_A_USR,
                    a_usr,
                    a_usr + USR_SECTORS - 1,
                    g59,
                    "gnomeos_usr_51.1",
                ),
                (
                    VER_TY,
                    GN_B_VER,
                    b_ver,
                    b_ver + VER_SECTORS - 1,
                    0,
                    "gnomeos_usr_v_51.1-66",
                ),
                (
                    USR_TY,
                    GN_B_USR,
                    b_usr,
                    b_usr + USR_SECTORS - 1,
                    0,
                    "gnomeos_usr_51.1-66",
                ),
                (
                    ROOT_TY,
                    ROOT_UUID,
                    root,
                    root + root_sectors - 1,
                    g59,
                    "root",
                ),
            ],
        },
    );
    put(
        &mut img,
        2048,
        &fat::sample::fat32(71680, 0x45a0_de4e, "ESP"),
    );
    let sec = |x: u64| usize::try_from(x).unwrap();
    let erofs = misc::sample::erofs(1024, 12, "693ad15f0675");
    for (at, b) in [
        (a_ver, misc::sample::verity_hash()),
        (a_usr, erofs.clone()),
        (b_ver, misc::sample::verity_hash()),
        (b_usr, erofs.clone()),
    ] {
        put(&mut img, sec(at), &b);
    }
    // A's bytes differ from B's past the superblock.
    put(&mut img, sec(a_usr) + 16, &[0x51u8; 4096]);
    let fs = btrfs::sample::image("root", 0x1 | 0x40 | 0x100 | 0x200);
    if luks_root {
        put(
            &mut img,
            sec(root),
            &luks::sample::luks2(LUKS_UUID, "luks-root"),
        );
    } else {
        put(&mut img, sec(root), &fs);
    }
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, a_ver, VER_SECTORS, &img)
        .partition("vda", "vda3", "254:3", 3, a_usr, USR_SECTORS, &img)
        .partition("vda", "vda4", "254:4", 4, b_ver, VER_SECTORS, &img)
        .partition("vda", "vda5", "254:5", 5, b_usr, USR_SECTORS, &img)
        .partition("vda", "vda6", "254:6", 6, root, root_sectors, &img)
        .file("/sys/block/vda/device/model", "")
        // /usr: dm-verity over B's two partitions.
        .disk("dm-0", "252:0", &erofs, 512)
        .file("/sys/block/dm-0/dm/name", "usr\n")
        .file("/sys/block/dm-0/dm/uuid", format!("{GN_VERITY_UUID}\n"))
        .file("/sys/block/dm-0/slaves/vda4", "")
        .file("/sys/block/dm-0/slaves/vda5", "")
        .file("/sys/block/vda/vda4/holders/dm-0", "")
        .file("/sys/block/vda/vda5/holders/dm-0", "")
        .symlink("/dev/mapper/usr", "../dm-0")
        // 51.1-66's swap file.
        .disk("loop0", "7:0", &[0u8; 4096], 512)
        .file("/sys/block/loop0/loop/backing_file", "/swap/default-swap\n");
    let root_src = if luks_root {
        t.disk("dm-1", "253:1", &fs, 512)
            .file("/sys/block/dm-1/dm/name", "root\n")
            .file(
                "/sys/block/dm-1/dm/uuid",
                format!("CRYPT-LUKS2-{}-root\n", LUKS_UUID.replace('-', "")),
            )
            .file("/sys/block/dm-1/slaves/vda6", "")
            .file("/sys/block/vda/vda6/holders/dm-1", "")
            .symlink("/dev/mapper/root", "../dm-1");
        "/dev/mapper/root"
    } else {
        "/dev/vda6"
    };
    crate::sysupdate::tests::gnome_files(&t);
    let utf16 = |s: &str| {
        let mut b = vec![6u8, 0, 0, 0];
        for u in s.encode_utf16().chain([0]) {
            b.extend(u.to_le_bytes());
        }
        b
    };
    let lv = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{LOADER}");
    let gv = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.file(
        "/proc/self/mountinfo",
        format!(
            "48 1 0:38 / / rw,nodev,relatime shared:1 - btrfs {root_src} rw,space_cache=v2,subvolid=5,subvol=/\n\
             50 48 252:0 / /usr ro,relatime shared:2 - erofs /dev/mapper/usr ro,user_xattr,acl,cache_strategy=readaround\n\
             99 48 0:41 / /etc rw,nosuid,nodev,noexec,noatime shared:3 - overlay confext rw,lowerdir=/run/systemd/sysext/meta/etc:/run/systemd/sysext/confexts/gnomeos-base-config/etc,upperdir=/sysroot/etc,workdir=/sysroot/.systemd-etc-workdir,redirect_dir=on\n\
             46 48 0:59 / /boot rw,relatime shared:206 - autofs systemd-1 rw,fd=113,pgrp=1,timeout=120,minproto=5,maxproto=5,direct,pipe_ino=5831\n\
             78 46 254:1 / /boot rw,nosuid,nodev,noexec,relatime,nosymfollow shared:269 - vfat /dev/vda1 rw,fmask=0177,dmask=0077\n"
        ),
    )
    .file("/sys/firmware/efi/fw_platform_size", "64\n")
    .file(&lv("LoaderInfo"), utf16("systemd-boot 262.2"))
    .file(&lv("LoaderEntrySelected"), utf16("gnomeos_51.1-66.efi"))
    .file(&lv("LoaderImageIdentifier"), utf16("\\EFI\\systemd\\systemd-bootx64.efi"))
    .file(&lv("StubInfo"), utf16("systemd-stub 262.2"))
    .symlink(&format!("/dev/disk/by-partuuid/{ESP_UUID}"), "../../vda1")
    .file(
        &gv("Boot0007"),
        efi_load_option("org.gnome.os", 1, 2048, 71680, ESP_UUID, "\\EFI\\org.gnome.os\\shimx64.efi"),
    )
    .file(&gv("BootOrder"), [7u8, 0, 0, 0, 7, 0])
    .file(&gv("BootCurrent"), [6u8, 0, 0, 0, 7, 0])
    .file(&gv("SecureBoot"), [6u8, 0, 0, 0, u8::from(luks_root)]);
    t
}

/// What a dump of gnomeos51-tpm runs: `cryptsetup luksHeaderBackup`
/// (writing the device's first bytes, as far as the sample's header goes).
struct GnomeRunner {
    inner: FakeRunner,
    root: std::path::PathBuf,
}

impl crate::sys::Runner for GnomeRunner {
    fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        if prog == "cryptsetup" && args.first() == Some(&"luksHeaderBackup") {
            let dev = std::fs::read(crate::lukscopy::given(&self.root, args[1])).ok()?;
            std::fs::write(
                self.root.join(args[3].trim_start_matches('/')),
                &dev[..dev.len().min(16 << 20)],
            )
            .ok()?;
            return Some(String::new());
        }
        self.inner.run(prog, args)
    }
    fn installed(&self, prog: &str) -> bool {
        self.inner.installed(prog)
    }
}

fn dump(t: &Tree, luks_root: bool) -> Value {
    if !luks_root {
        return run(t, true, FakeRunner::default());
    }
    let sys = Sys::new(
        t.root(),
        Box::new(GnomeRunner {
            inner: FakeRunner::default(),
            root: t.root().to_path_buf(),
        }),
        true,
    );
    let os = crate::osrel::read(&sys);
    crate::osrel::check_supported(os.as_ref()).unwrap();
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-09T00:00:00Z");
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
    v
}

fn plan(v: &Value, extra: &[&str]) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec![
        "/run/x/l.json".to_string(),
        "--repo".into(),
        "/srv/bko-repo".into(),
    ];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

fn stage(b: &Built, st: crate::load::Stage) -> String {
    b.stage(st).iter().map(|c| c.shell() + "\n").collect()
}

fn set(v: &mut Value, path: &[&str], x: Value) {
    *v.at_mut(path).unwrap_or_else(|| panic!("no {path:?}")) = x;
}

/// gnomeos51: the dump (layout gnomeos-usr-ab, no refusal), and its plan:
/// the GPT exact (PARTUUIDs, names, attributes), format leaving the four
/// slot partitions and the dm-verity /usr alone, the btrfs top level at
/// the target and the ESP at /boot, the slots written back byte for byte,
/// and a boot stage of its own: the check, the org.gnome.os entry, the
/// log; no fstab gate, no chroot, no bootctl, no initramfs.
#[test]
fn gnomeos_guest() {
    use crate::load::Stage;
    let t = gnomeos_tree(false);
    let v = dump(&t, false);
    assert_eq!(s(&v, &["os", "id"]), "org.gnome.os");
    let g = v
        .at(&["boot", "sysupdate", "gnomeos"])
        .expect("boot.sysupdate.gnomeos");
    assert_eq!(s(g, &["layout"]), crate::load::gnomeos::LAYOUT_V1);
    assert!(arr(g, &["refusals"]).is_empty(), "{:?}", g.get("refusals"));
    assert_eq!(s(g, &["usrhash"]), GN_B_HASH);
    assert_eq!(
        s(&v, &["storage", "dm_devices", "0", "dm", "target"]),
        "verity"
    );
    assert_eq!(
        crate::other::restored_marker(&v),
        crate::load::gnomeos::MARKER
    );
    assert_eq!(crate::load::gnomeos::esp_at(&v).as_deref(), Some("/boot"));

    // A raw partition never comes back empty, whoever asks.
    let b = plan(&v, &["--accept-empty", "vda2"]);
    assert!(
        b.problems.len() == 1 && b.problems[0].starts_with("--accept-empty vda2: "),
        "{:?}",
        b.problems
    );

    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let part = stage(&b, Stage::Partition);
    for want in [
        format!(
            "uuid={}, name=\"gnomeos_usr_v_51.1\", attrs=\"GUID:60\"",
            GN_A_VER.to_uppercase()
        ),
        format!(
            "uuid={}, name=\"gnomeos_usr_51.1-66\"\n",
            GN_B_USR.to_uppercase()
        ),
        format!(
            "uuid={}, name=\"root\", attrs=\"GUID:59\"",
            ROOT_UUID.to_uppercase()
        ),
    ] {
        assert!(part.contains(&want), "{want}\n{part}");
    }
    let fmt = stage(&b, Stage::Format);
    assert!(
        fmt.contains("mkfs.btrfs") && fmt.contains("/dev/vdb6") && fmt.contains("mkfs.fat"),
        "{fmt}"
    );
    for p in ["vdb2", "vdb3", "vdb4", "vdb5"] {
        assert!(!fmt.contains(&format!("/dev/{p}")), "{p}: {fmt}");
    }
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "dm-0 (erofs) is a dm-verity device on vda4 and vda5: nothing is made on it"
        )),
        "{:?}",
        b.notes
    );
    let mount = stage(&b, Stage::Mount);
    assert!(
        mount.contains("mount -t btrfs -o subvol=/ /dev/vdb6 /mnt/bko-target\n"),
        "{mount}"
    );
    assert!(mount.contains("/dev/vdb1 /mnt/bko-target/boot"), "{mount}");
    assert!(!mount.contains("/usr"), "{mount}");
    let rest = stage(&b, Stage::Restore);
    for p in [GN_A_USR, GN_A_VER, GN_B_USR, GN_B_VER] {
        assert!(
            rest.contains(&format!("latest:/.bko-holt/rawpart/{p}.img")),
            "{p}: {rest}"
        );
    }
    let boot = stage(&b, Stage::Boot);
    assert!(
        boot.contains(" gnomeos-check /run/x/l.json /mnt/bko-target/boot /dev/vdb"),
        "{boot}"
    );
    assert!(boot.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label org.gnome.os --loader '\\EFI\\org.gnome.os\\shimx64.efi'"), "{boot}");
    assert!(
        boot.contains("log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt"),
        "{boot}"
    );
    let run: String = boot
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for not in [
        "chroot",
        "bootctl",
        "dracut",
        "update-initramfs",
        "etc/fstab",
        "/usr",
    ] {
        assert!(!run.contains(not), "{not}: {boot}");
    }
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("GNOME OS (unencrypted)")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("Secure Boot:")),
        "{:?}",
        b.notes
    );

    // The restored ESP and table pass the boot stage's check.
    let l = crate::load::layout::Layout::from_json(v.clone()).unwrap();
    let gpt = crate::parttable::read_gpt(
        &crate::bytes::FileSource::open(&t.p("/dev/vda")).unwrap(),
        512,
    )
    .unwrap();
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let c = crate::load::gnomeos::check(&sys, &l, "/boot", &crate::load::gnomeos::entries_of(&gpt));
    assert!(c.errors.is_empty() && c.warnings.is_empty(), "{c:?}");
}

/// gnomeos51-tpm: the root's LUKS2 header kept by default and written back,
/// opened as `root` with the recovery key as text; the TPM note and 51's
/// re-seal; Secure Boot's keys; without the key, the GNOME OS wording.
#[test]
fn gnomeos_tpm_guest() {
    use crate::load::Stage;
    let t = gnomeos_tree(true);
    let v = dump(&t, true);
    let g = v.at(&["boot", "sysupdate", "gnomeos"]).unwrap();
    assert!(arr(g, &["refusals"]).is_empty(), "{:?}", g.get("refusals"));
    assert_eq!(g.at(&["root", "encrypted"]), Some(&Value::Bool(true)));
    let hdir = t
        .p("/run/bko-holt/luks-headers")
        .to_string_lossy()
        .into_owned();
    let b = plan(
        &v,
        &[
            "--luks-header-dir",
            &hdir,
            "--key-file",
            "luks-root=/run/key",
        ],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = stage(&b, Stage::Assemble);
    assert!(
        asm.contains("cryptsetup luksHeaderRestore --batch-mode /dev/vdb6"),
        "{asm}"
    );
    assert!(
        asm.contains("cryptsetup open --key-file=/run/key /dev/vdb6 root"),
        "{asm}"
    );
    assert!(
        !asm.lines()
            .any(|l| !l.starts_with('#') && l.contains("luksFormat")),
        "{asm}"
    );
    let mount = stage(&b, Stage::Mount);
    assert!(
        mount.contains("mount -t btrfs -o subvol=/ /dev/mapper/root /mnt/bko-target\n"),
        "{mount}"
    );
    let tpm = b
        .notes
        .iter()
        .find(|n| n.starts_with("GNOME OS, TPM2:"))
        .unwrap_or_else(|| panic!("{:?}", b.notes));
    for c in crate::load::gnomeos::RESEAL {
        assert!(tpm.contains(c), "{c}: {tpm}");
    }
    assert!(!tpm.contains("policyref"), "{tpm}");
    assert!(b.notes.iter().any(|n| n.contains("--key-file luks-root=FILE: the dashed groups exactly, no newline")), "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("GNOME OS, Secure Boot:")),
        "{:?}",
        b.notes
    );
    // --fit-largest: the root alone grows, with the PCR 5 note.
    let b = plan(
        &v,
        &[
            "--luks-header-dir",
            &hdir,
            "--key-file",
            "luks-root=/run/key",
            "--fit-largest",
            "10",
        ],
    );
    assert!(
        b.notes.iter().any(|n| n
            .starts_with("GNOME OS, --fit-largest: only the root changes size")
            && n.contains("PCR 5")),
        "{:?}",
        b.notes
    );
    // No key: refused, saying how to give the recovery key.
    let b = plan(&v, &["--luks-header-dir", &hdir]);
    let p = b.coded_problems();
    assert!(
        p.iter().any(|x| x.code == crate::load::codes::ProblemCode::KeptHeaderKeyNeeded
            && x.text.contains("give --key-file luks-root=FILE (GNOME OS: its recovery key as text, the dashed groups exactly with no newline")),
        "{p:?}"
    );
}

/// A root --sysroot dump (`Sys::sysroot`, privileged) of gnomeos51-tpm
/// runs no `cryptsetup luksHeaderBackup`, so it makes nothing in the tree
/// for the LUKS2 root's header (no /run/bko-holt/luks-headers, no
/// /run/bko-holt); it says the header isn't kept, in the words of the
/// command's failure.  The whole dump leaves the tree as it was.
#[test]
fn gnomeos_sysroot_untouched() {
    let t = gnomeos_tree(true);
    assert!(!t.p("/run/bko-holt").exists());
    let none = t.p("/nonexistent");
    let before = super::tree_state(t.root(), &none);
    let sys = Sys::sysroot(t.root(), true);
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-09T00:00:00Z");
    assert!(v.at(&["boot", "sysupdate", "gnomeos"]).is_some());
    assert!(!t.p("/run/bko-holt").exists());
    let after = super::tree_state(t.root(), &none);
    let changed: Vec<_> = before
        .iter()
        .filter(|l| !after.contains(l))
        .chain(after.iter().filter(|l| !before.contains(l)))
        .collect();
    assert!(changed.is_empty(), "{changed:#?}");
    let w = v.get("warnings").map(Value::compact).unwrap_or_default();
    assert!(w.contains("`cryptsetup luksHeaderBackup "), "{w}");
}

/// What version 1 refuses at plan time: --new-uuids; a source without the
/// restore marker; a slot partition that isn't raw in the dump; BIOS; a
/// dump's own refusal; a layout it doesn't know; a dropped root header.
#[test]
fn gnomeos_load_problems() {
    let t = gnomeos_tree(false);
    let base = dump(&t, false);
    let has = |b: &Built, what: &str| {
        assert!(
            b.problems.iter().any(|p| p.contains(what)),
            "{what}: {:?}",
            b.problems
        );
    };
    has(
        &plan(&base, &["--new-uuids"]),
        "GNOME OS with --new-uuids isn't restored: each /usr slot's root hash is its PARTUUIDs",
    );
    let gk = ["boot", "sysupdate", "gnomeos"];
    let mut v = base.clone();
    set(
        &mut v,
        &[gk[0], gk[1], gk[2], "root", "restored_marker_present"],
        Value::Bool(false),
    );
    has(&plan(&v, &[]), "GNOME OS: the source has no etc/machine-id");
    let mut v = base.clone();
    set(&mut v, &[gk[0], gk[1], gk[2], "layout"], Value::Null);
    has(
        &plan(&v, &[]),
        "GNOME OS: version 1 restores the A/B verity /usr layout (gnomeos-usr-ab) only",
    );
    let mut v = base.clone();
    set(
        &mut v,
        &[gk[0], gk[1], gk[2], "refusals"],
        Value::Arr(vec![Value::from("x")]),
    );
    has(&plan(&v, &[]), "the dump refused this system: x");
    let mut v = base.clone();
    set(
        &mut v,
        &[
            "storage",
            "disks",
            "0",
            "partitions",
            "2",
            "raw_partition",
            "image",
        ],
        Value::Null,
    );
    has(
        &plan(&v, &[]),
        "GNOME OS: the 51.1 slot's usr partition vda3 has no image in the dump",
    );
    let mut v = base.clone();
    set(
        &mut v,
        &["storage", "disks", "0", "partitions", "4", "raw_partition"],
        Value::Null,
    );
    let b = plan(&v, &[]);
    has(
        &b,
        "GNOME OS: the 51.1-66 slot's usr partition vda5 isn't a raw partition in the dump",
    );
    has(
        &b,
        "dm-0 is a dm-verity device on vda5, which this layout doesn't restore byte for byte",
    );
    // A filesystem of its own besides the root and the ESP; a root that
    // isn't the top level.
    let mut v = base.clone();
    v.at_mut(&["storage", "backup_sources"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .push(crate::json::parse(r#"{"path":"/home","source":"/dev/vda7","device":"vda7","fstype":"ext4","from":"/"}"#).unwrap());
    has(
        &plan(&v, &[]),
        "GNOME OS: /home (vda7) is a filesystem of its own in the backup",
    );
    let mut v = base.clone();
    v.at_mut(&["storage", "btrfs", "0"]).unwrap().put(
        "default_subvolume",
        crate::json::parse(r#"{"id":256}"#).unwrap(),
    );
    has(
        &plan(&v, &[]),
        "GNOME OS: the root's btrfs default subvolume is 256, not the top level",
    );
    // Not GNOME OS: a dm-verity device is format's problem again.
    let mut v = base.clone();
    set(&mut v, &["boot", "sysupdate", "gnomeos"], Value::Null);
    let b = plan(&v, &[]);
    assert!(
        !b.notes.iter().any(|n| n.contains("is a dm-verity device")),
        "{:?}",
        b.notes
    );
    has(&b, "nothing in this layout makes dm-0");
    let mut v = base.clone();
    set(&mut v, &["firmware", "mode"], Value::from("bios"));
    set(&mut v, &["boot", "loader", "firmware"], Value::from("bios"));
    has(&plan(&v, &[]), "GNOME OS with BIOS boot isn't restored");
    // --reformat: GNOME OS's own tools.
    let r = crate::load::reformat::work_out(&base, &[("/".into(), "ext4".into())]);
    assert!(
        r.problems
            .iter()
            .any(|p| p.text.contains("--reformat isn't built for GNOME OS")),
        "{:?}",
        r.problems
    );
    // -tpm with its root's header gone from the dump.
    let t = gnomeos_tree(true);
    let mut v = dump(&t, true);
    set(&mut v, &["storage", "luks_headers"], Value::Arr(Vec::new()));
    has(
        &plan(&v, &["--key-file", "luks-root=/run/key"]),
        "GNOME OS: the dump kept no LUKS2 header of the root (vda6)",
    );
}

/// GNOME OS with a directory rpm left when it was used as a tool.
#[test]
fn gnomeos_with_a_stray_rpm_database() {
    super::stray_rpm_database(&gnomeos_tree(false), |t| dump(t, false));
}
