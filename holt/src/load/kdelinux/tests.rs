use super::*;
use crate::load::commands::Built;
use crate::load::{Stage, layout::Layout, target::Mapping};
use crate::testutil::Tree;

const V1: &str = "202611240254";
const V2: &str = "202611270255";

// ---- the tree check, run by sh

/// Whether the script passes, what it says, and its errors and warnings.
fn run(script: &str) -> (bool, String, String) {
    let o = std::process::Command::new("sh")
        .args(["-c", script])
        .output()
        .unwrap();
    let text = |said: Vec<u8>| String::from_utf8(said).unwrap();
    (o.status.success(), text(o.stdout), text(o.stderr))
}

fn want() -> Want {
    // autorewritten
    Want {
        images: vec![
            (V1.into(), format!("kde-linux_{V1}.erofs"), Some(4)),
            (V2.into(), format!("kde-linux_{V2}.erofs"), Some(8)),
        ],
        booted: V2.into(),
        halves: vec![],
        mstacks: vec![
            (format!("etc_{V1}.mstack"), true),
            (format!("etc_{V2}.mstack"), true),
        ],
        etc_snapshots: vec![".etc.1763990000".into()],
        layer0: Some(LAYER0.into()),
    }
}

/// A restored tree: two versions, V1's UKI still `+3`, V2 blessed.  Its path
/// needs quoting.
fn tree() -> Tree {
    // autorewritten
    let t = Tree::new("kdelinux check's");
    t.file(&format!("/kde-linux_{V1}.erofs"), "1111")
        .file(&format!("/kde-linux_{V2}.erofs"), "22222222")
        .dir(&format!("/etc.mstack.v/etc_{V1}.mstack/rw/data"))
        .dir(&format!("/etc.mstack.v/etc_{V2}.mstack/rw/data"))
        .symlink(&format!("/etc.mstack.v/etc_{V2}.mstack/layer@0"), LAYER0)
        .dir("/@system/.etc.1763990000")
        .file(
            &format!("/@system/boot/EFI/Linux/kde-linux_{V1}+3.efi"),
            "u",
        )
        .file(&format!("/@system/boot/EFI/Linux/kde-linux_{V2}.efi"), "u")
        .file("/@system/boot/EFI/BOOT/BOOTX64.EFI", "b")
        .file("/@system/boot/EFI/systemd/systemd-bootx64.efi", "b");
    t
}

fn remove(t: &Tree, path: &str) {
    let p = t.p(path);
    if p.is_dir() && !p.is_symlink() {
        std::fs::remove_dir_all(p).unwrap();
    } else {
        std::fs::remove_file(p).unwrap();
    }
}

/// The script, with the `.etc.<epoch>` directory's own inode standing in
/// for a subvolume root's 256 (a test can't make a subvolume).
fn script(t: &Tree, w: &Want) -> String {
    use std::os::unix::fs::MetadataExt;
    let real = check_script(&t.p("/").to_string_lossy(), w);
    assert!(real.contains("\nsv=256\n"));
    match std::fs::metadata(t.p("/@system/.etc.1763990000")) {
        Ok(snapshot) => real.replace("\nsv=256\n", &format!("\nsv={}\n", snapshot.ino())),
        Err(_) => real,
    }
}

#[test]
fn check_passes_on_a_whole_tree() {
    // autorewritten
    let (ok, out, err) = run(&script(&tree(), &want()));
    assert!(ok, "{out}{err}");
    assert_eq!(err, "");
    assert_eq!(
        out,
        format!(
            "kdelinux: 2 UKIs, each with its image file; the booted version {V2}'s UKI, image and /etc layers are there\n"
        )
    );
}

/// What the dump didn't have or couldn't read isn't asked for.
#[test]
fn check_passes_without_what_the_dump_had_not() {
    // autorewritten
    let t = tree();
    remove(&t, &format!("/etc.mstack.v/etc_{V1}.mstack/rw"));
    remove(&t, &format!("/etc.mstack.v/etc_{V2}.mstack/layer@0"));
    let mut w = want();
    w.images[0].2 = None;
    w.mstacks[0].1 = false;
    w.layer0 = None;
    let (ok, out, err) = run(&script(&t, &w));
    assert!(ok, "{out}{err}");
}

/// Each mismatch: what it says, how the restored tree is made so, and how
/// the dump was.
#[test]
#[allow(clippy::too_many_lines)]
fn check_fails_on_each_mismatch() {
    // autorewritten
    type Case = (&'static str, fn(&Tree), fn(&mut Want));
    let cases: &[Case] = &[
        (
            "kde-linux_202611240254.erofs is 3 bytes, the dump's 4",
            |t| {
                t.file(&format!("/kde-linux_{V1}.erofs"), "111");
            },
            |_| {},
        ),
        (
            "kde-linux_202611240254.erofs (version 202611240254) isn't at the restored top level",
            |t| remove(t, &format!("/kde-linux_{V1}.erofs")),
            |_| {},
        ),
        (
            "kde-linux_202611240254+3.efi: kde-linux_202611240254.erofs isn't at the restored top level",
            |t| remove(t, &format!("/kde-linux_{V1}.erofs")),
            |w| {
                w.images.remove(0);
            },
        ),
        (
            "version 202611240254's image is here, but the dump hadn't it",
            |_| {},
            |w| {
                w.images.remove(0);
            },
        ),
        (
            "no EFI/Linux/kde-linux_*.efi on the restored ESP",
            |t| remove(t, "/@system/boot/EFI/Linux"),
            |_| {},
        ),
        (
            "the booted version 202611270255 has no UKI on the restored ESP",
            |t| remove(t, &format!("/@system/boot/EFI/Linux/kde-linux_{V2}.efi")),
            |_| {},
        ),
        (
            // No half version, whatever the dump said.
            "the booted version's kde-linux_202611270255.erofs isn't at the restored top level",
            |t| remove(t, &format!("/kde-linux_{V2}.erofs")),
            |w| {
                w.images.remove(1);
                w.halves = vec![V2.into()];
            },
        ),
        (
            "etc.mstack.v/etc_202611240254.mstack isn't restored",
            |t| remove(t, &format!("/etc.mstack.v/etc_{V1}.mstack")),
            |_| {},
        ),
        (
            "etc.mstack.v/etc_202611270255.mstack has no rw/data",
            |t| remove(t, &format!("/etc.mstack.v/etc_{V2}.mstack/rw")),
            |_| {},
        ),
        (
            "@system/.etc.1763990000 isn't restored",
            |t| {
                remove(t, "/@system/.etc.1763990000");
                // One with another name doesn't stand in for it.
                t.dir("/@system/.etc.other");
            },
            |_| {},
        ),
        (
            "layer@0 is /elsewhere, not /sysusr/usr/share/factory/etc",
            |t| {
                let layer0 = format!("/etc.mstack.v/etc_{V2}.mstack/layer@0");
                remove(t, &layer0);
                t.symlink(&layer0, "/elsewhere");
            },
            |_| {},
        ),
        (
            "layer@0 is not a symlink, not /sysusr/usr/share/factory/etc",
            |t| remove(t, &format!("/etc.mstack.v/etc_{V2}.mstack/layer@0")),
            |_| {},
        ),
        (
            "EFI/BOOT/BOOTX64.EFI isn't on the restored ESP",
            |t| remove(t, "/@system/boot/EFI/BOOT/BOOTX64.EFI"),
            |_| {},
        ),
        (
            "EFI/systemd/systemd-bootx64.efi isn't on the restored ESP",
            |t| remove(t, "/@system/boot/EFI/systemd/systemd-bootx64.efi"),
            |_| {},
        ),
        (
            "etc.mstack.v isn't at the restored btrfs top level",
            |t| remove(t, "/etc.mstack.v"),
            |_| {},
        ),
        (
            "the restored ESP (@system/boot) has no EFI directory",
            |t| remove(t, "/@system/boot/EFI"),
            |_| {},
        ),
    ];
    for (msg, change_tree, change_want) in cases {
        let (t, mut w) = (tree(), want());
        change_tree(&t);
        change_want(&mut w);
        let (ok, out, err) = run(&script(&t, &w));
        assert!(!ok, "{msg}: passed: {out}");
        assert!(err.contains(msg), "{msg}: {err}");
    }
}

/// All mismatches are said, and counted.
#[test]
fn check_says_every_mismatch() {
    // autorewritten
    let t = tree();
    remove(&t, "/@system/boot/EFI/BOOT/BOOTX64.EFI");
    remove(&t, "/@system/boot/EFI/systemd/systemd-bootx64.efi");
    let (ok, _, err) = run(&script(&t, &want()));
    assert!(!ok);
    assert_eq!(
        err,
        "kdelinux: EFI/BOOT/BOOTX64.EFI isn't on the restored ESP
kdelinux: EFI/systemd/systemd-bootx64.efi isn't on the restored ESP
kdelinux: 2 mismatches between the UKIs, the image files and the /etc layers in the restored tree
"
    );
}

/// A directory where a subvolume should be fails: its inode isn't 256.
#[test]
fn check_fails_on_a_plain_directory_for_a_subvolume() {
    let (ok, _, err) = run(&check_script(&tree().p("/").to_string_lossy(), &want()));
    assert!(!ok);
    assert!(
        err.contains("@system/.etc.1763990000 isn't a subvolume"),
        "{err}"
    );
}

/// A half version the dump had (not the booted one): a warning, kept.
#[test]
fn check_warns_on_a_known_half_version() {
    // autorewritten
    let t = tree();
    remove(&t, &format!("/kde-linux_{V1}.erofs"));
    let mut w = want();
    w.images.remove(0);
    w.halves = vec!["202611010000".into(), V1.into()];
    let (ok, out, err) = run(&script(&t, &w));
    assert!(ok, "{out}{err}");
    assert!(
        err.contains(&format!(
            "kdelinux: warning: kde-linux_{V1}+3.efi: version {V1} has no kde-linux_{V1}.erofs"
        )),
        "{err}"
    );
}

/// Whatever the dump names is a word of the script, no part of it.
#[test]
fn check_quotes_what_the_dump_names() {
    // autorewritten
    let w = Want {
        images: vec![
            ("$v".into(), "a b".into(), None),
            (String::new(), "f".into(), Some(0)),
        ],
        booted: "it's".into(),
        halves: vec!["1".into(), "`2`".into()],
        mstacks: vec![("m n".into(), true), ("m;n".into(), false)],
        etc_snapshots: vec![".etc.$x".into()],
        layer0: None,
    };
    let script = check_script("/t t", &w);
    let first = r"t=$(readlink -f '/t t') || exit 1; booted='it'\''s'; halves='1 `2`'; layer0=''; errs=; nbad=0; known=";
    assert_eq!(script.lines().next(), Some(first));
    for calls in [
        "\n}\nimg '$v' 'a b' -\nimg '' f 0\n#",
        "\n}\nms 'm n' 1\nms 'm;n' 0\nsnap()",
        "\n}\nsnap '.etc.$x'\nif ",
    ] {
        assert!(script.contains(calls), "{calls}: {script}");
    }
}

#[test]
fn uki_versions() {
    // autorewritten
    for (name, version) in [
        ("EFI/Linux/kde-linux_202611240254+3.efi", Some(V1)),
        ("kde-linux_202611270255+2-0.efi", Some(V2)),
        ("kde-linux_202611270255+0-3.efi", Some(V2)),
        ("kde-linux_202611270255.efi", Some(V2)),
        // No counter: part of the version.
        ("kde-linux_202611270255+x.efi", Some("202611270255+x")),
        ("kde-linux_.efi", None),
        ("kde-linux_+3.efi", None),
        ("other_1.efi", None),
        ("kde-linux_202611270255.efi/other_1.efi", None),
        ("kde-linux_202611270255.EFI", None),
        ("kde-linux_202611270255.conf", None),
        ("kde-linux_202611270255", None),
    ] {
        assert_eq!(uki_version(name).as_deref(), version, "{name}");
    }
}

// ---- the plan, from the `kdelinux` guest's dump

const KDE: &str = "boot.sysupdate.kdelinux";

/// The guest's dump with each PATH (its steps joined by dots) set to a JSON
/// text.
fn dump(changes: &[(&str, &str)]) -> Value {
    // autorewritten
    let guest = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/kdelinux/src.json"
    );
    let mut v = crate::json::parse(&std::fs::read_to_string(guest).unwrap()).unwrap();
    // The guest's loader variables give notes of their own.
    let no_vars = ("boot.efi.loader_interface", "{}");
    for (path, json) in [&[no_vars], changes].concat() {
        let (parent, key) = path.rsplit_once('.').unwrap();
        let steps: Vec<&str> = parent.split('.').collect();
        v.at_mut(&steps)
            .unwrap_or_else(|| panic!("{path}"))
            .put(key, crate::json::parse(json).unwrap());
    }
    v
}

fn plan_with(args: &[&str], changes: &[(&str, &str)]) -> Built {
    // autorewritten
    let args: Vec<String> = [&["l.json", "--target", "/mnt/t"], args]
        .concat()
        .into_iter()
        .map(String::from)
        .collect();
    let Ok(crate::load::Parsed::Run(opts)) = crate::load::parse_args(&args) else {
        panic!("{args:?}");
    };
    let mapping = Mapping {
        pairs: vec![("vda".into(), "vdb".into())],
        ..Mapping::default()
    };
    let layout = Layout::from_json(dump(changes)).unwrap();
    crate::load::commands::build(&layout, &opts, &mapping)
}

fn plan(changes: &[(&str, &str)]) -> Built {
    plan_with(&[], changes)
}

/// SAID's lines about KDE Linux are these, by a part of each, in this order.
#[track_caller]
fn assert_said(said: &[String], parts: &[&str]) {
    let kde: Vec<&String> = said
        .iter()
        .filter(|x| x.starts_with("KDE Linux") || x.starts_with("the dump refused"))
        .collect();
    let same = kde.len() == parts.len() && kde.iter().zip(parts).all(|(x, p)| x.contains(p));
    assert!(same, "{kde:#?}\nwanted {parts:#?}");
}

/// The mount stage's mounts, each as its words after `mount`.
fn mounts(b: &Built) -> Vec<String> {
    b.stage(Stage::Mount)
        .iter()
        .filter(|c| c.argv.first().is_some_and(|a| a == "mount"))
        .map(|c| c.argv[1..].join(" "))
        .collect()
}

/// The one note every plan has.
const AS_THEY_WERE: &str = "are restored as they were; no initramfs, no bootctl install, no chroot";

#[test]
fn only_an_object_is_kde_linux() {
    for (json, is_kde) in [
        ("{}", true),
        ("null", false),
        ("[]", false),
        ("\"x\"", false),
    ] {
        assert_eq!(of(&dump(&[(KDE, json)])).is_some(), is_kde, "{json}");
    }
}

#[test]
fn mounts_the_top_level_then_the_esp() {
    // autorewritten
    let b = plan(&[]);
    assert_eq!(b.problems, [""; 0]);
    let esp = "-t vfat -o tz=UTC /dev/vdb1 /mnt/t/@system/boot";
    let top = "-t btrfs -o subvol=/,compress=zstd:-4 /dev/vdb2 /mnt/t";
    assert_eq!(mounts(&b), [top, esp]);
    // The device by another of its names, and no `top`: the same.
    let device = format!("{KDE}.top_device");
    let other = plan(&[(&device, r#""/dev/vda2""#), (&format!("{KDE}.top"), "null")]);
    assert_eq!((other.stages, other.notes), (b.stages, b.notes));
}

/// The restore stage makes a snapshot of a listed subvolume, and snapper's
/// even without its origin; format makes the rest.
#[test]
fn leaves_the_snapshots_to_the_restore_stage() {
    // autorewritten
    let snapper = "@system/home/tester/.snapshots/1/snapshot";
    let layer = "etc.mstack.v/etc_202611270255.mstack";
    let etc = "@system/.etc.1795820164";
    let no_origin = |subvolume| format!("storage.btrfs.0.subvolumes.{subvolume}.parent_uuid");
    for (changes, snapshots) in [
        (&[][..], vec![etc, layer, snapper]),
        (&[(&*no_origin(10), "null")], vec![etc, layer, snapper]),
        (&[(&*no_origin(11), "null")], vec![etc, snapper]),
    ] {
        let b = plan(changes);
        let made = format!(
            "the snapshots {} are made by the restore stage",
            snapshots.join(", ")
        );
        assert!(
            b.notes.iter().any(|n| n.contains(&made)),
            "{made}: {:?}",
            b.notes
        );
    }
}

/// The first compress option of the last btrfs mount of the top level.
#[test]
fn mounts_compressed_as_the_source_was() {
    // autorewritten
    let mount = |target: &str, fstype: &str, options: &str, super_options: &str| {
        format!(
            r#"{{"target": "{target}", "source": "/dev/vda2", "fstype": "{fstype}", "device": "vda2", "root": "/", "options": "{options}", "super_options": "{super_options}"}}"#
        )
    };
    let lzo = mount("/system", "btrfs", "rw", "compress=lzo");
    for (last, opts) in [
        (mount("/system", "btrfs", "rw", "ssd"), "subvol=/"),
        (mount("/system", "btrfs", "rw", "compress"), "subvol=/"),
        (
            mount(
                "/system",
                "btrfs",
                "rw,compress-force=zstd:3",
                "compress=no",
            ),
            "subvol=/,compress-force=zstd:3",
        ),
        (
            mount("/system", "btrfs", "rw", "ssd,compress=no,compress=zlib"),
            "subvol=/,compress=no",
        ),
        (
            mount("/elsewhere", "btrfs", "rw", "compress=no"),
            "subvol=/,compress=lzo",
        ),
        (
            mount("/system", "autofs", "rw", "compress=no"),
            "subvol=/,compress=lzo",
        ),
    ] {
        let b = plan(&[("storage.mounts", &format!("[{lzo}, {last}]"))]);
        assert_eq!(
            mounts(&b)[0],
            format!("-t btrfs -o {opts} /dev/vdb2 /mnt/t"),
            "{last}"
        );
    }
}

/// Without one of the two, the other is still mounted.
#[test]
fn a_mount_without_its_device_is_a_problem() {
    // autorewritten
    let top_device = format!("{KDE}.top_device");
    for (device, named) in [
        (
            r#""/dev/vdz9""#,
            "the btrfs top level is on /dev/vdz9, which isn't restored",
        ),
        (
            "null",
            "is on a device the dump doesn't name, which isn't restored",
        ),
    ] {
        let b = plan(&[(&top_device, device)]);
        assert_said(&b.problems, &[named]);
        assert_eq!(
            mounts(&b),
            ["-t vfat -o tz=UTC /dev/vdb1 /mnt/t/@system/boot"]
        );
    }
    for device in [r#""vdz1""#, "null"] {
        let b = plan(&[(&format!("{KDE}.esp.device"), device)]);
        assert_said(&b.problems, &["the dump names no ESP that's restored"]);
        assert_eq!(
            mounts(&b),
            ["-t btrfs -o subvol=/,compress=zstd:-4 /dev/vdb2 /mnt/t"]
        );
    }
}

/// The ESP's FAT options are those of the source's mount, at `mounted_at`.
#[test]
fn the_esp_is_looked_up_where_the_source_had_it() {
    // autorewritten
    let tz = ("storage.mounts.2.super_options", r#""rw,tz=UTC""#);
    let as_mounted = |b: &Built| {
        let why = |c: &Cmd| c.why.clone().unwrap_or_default();
        b.stage(Stage::Mount)
            .iter()
            .any(|c| why(c).contains("tz=UTC: as the source's /@system/boot was mounted"))
    };
    assert!(as_mounted(&plan(&[tz])));
    let moved = format!("{KDE}.esp.mounted_at");
    assert!(!as_mounted(&plan(&[tz, (&moved, r#""/efi""#)])));
}

/// Every problem at once, in the order they are said.
#[test]
fn says_every_problem() {
    // autorewritten
    let homes = r#"[
        {"target": "/home/a", "source": "/dev/mapper/home-a", "fstype": "btrfs"},
        {"source": "/dev/mapper/home-nowhere", "fstype": "btrfs"},
        {"target": "/home/b", "source": "/dev/mapper/home-b", "fstype": "ext4"},
        {"target": "/home/c", "source": "/dev/mapper/homes-c", "fstype": "ext4"}
    ]"#;
    let halves = r#"[
        {"version": "1", "missing": "a.erofs", "booted": true},
        {"version": "2", "missing": "b.efi", "booted": false},
        {"version": "3", "missing": "c.efi", "booted": "true"}
    ]"#;
    let b = plan_with(
        &["--new-uuids", "--fit-largest", "50"],
        &[
            (&format!("{KDE}.refusals"), r#"["one", 2, "three"]"#),
            (&format!("{KDE}.restored_marker_present"), "false"),
            (&format!("{KDE}.layout"), r#""rootfsv2""#),
            (&format!("{KDE}.variant_id"), r#""sta\"ble""#),
            (&format!("{KDE}.half_versions"), halves),
            (&format!("{KDE}.images.0.size"), "18446744073709551615"),
            ("firmware.mode", r#""bios""#),
            ("boot.loader.firmware", r#""bios""#),
            ("storage.mounts", homes),
        ],
    );
    assert_said(
        &b.problems,
        &[
            "the dump refused this system: one",
            "the dump refused this system: three",
            "the source has no @system/etc/machine-id",
            "the dump's layout is rootfsv2",
            r#"the testing edition only; this is "sta\"ble" (VARIANT_ID)"#,
            "the booted version 1 was half there on the source (no a.erofs)",
            "KDE Linux with BIOS boot isn't restored",
            "KDE Linux with --new-uuids isn't restored",
            "KDE Linux with --fit-largest isn't restored in version 1",
            "/home/a, /home/b are an active systemd-homed home",
            "the image files take 16 EiB (18446744073709551615 bytes), more than the btrfs's partition vda2",
        ],
    );
    assert_said(
        &b.notes,
        &[
            "version 2 was half there on the source (no b.efi: an interrupted update)",
            "version 3 was half there on the source (no c.efi: an interrupted update)",
            AS_THEY_WERE,
        ],
    );
}

/// What the dump doesn't say: the layout and the edition must be known, the
/// marker needn't be.
#[test]
fn says_what_the_dump_leaves_out() {
    // autorewritten
    let left_out =
        ["layout", "variant_id", "restored_marker_present"].map(|k| format!("{KDE}.{k}"));
    let one_home = r#"[{"target": "/home/a", "source": "/dev/mapper/home-a"}]"#;
    let b = plan(&[
        (&left_out[0], "null"),
        (&left_out[1], "null"),
        (&left_out[2], "null"),
        ("storage.mounts", one_home),
    ]);
    assert_said(
        &b.problems,
        &[
            "the dump's layout is not one it recognised",
            r#"this is "" (VARIANT_ID)"#,
            "/home/a is an active systemd-homed home",
        ],
    );
}

/// The images may fill the partition, not a byte more; it is found up to
/// four devices under the top level's.
#[test]
fn weighs_the_images_against_the_partition() {
    // autorewritten
    let bytes = dump(&[])
        .u64_at(&["storage", "disks", "0", "partitions", "1", "size_bytes"])
        .unwrap();
    let says_too_big = |total: u64, top: &str, lowest: &str| {
        // m4 on m3 on ... m0 on LOWEST.
        let mut under = lowest.to_string();
        let stack: Vec<String> = (0..5)
            .map(|i| {
                let on = std::mem::replace(&mut under, format!("dm-{i}"));
                format!(r#"{{"name": "dm-{i}", "kind": "dm", "slaves": ["{on}", "vda1"], "dm": {{"dm_name": "m{i}", "target": "linear"}}}}"#)
            })
            .collect();
        let b = plan(&[
            (
                &format!("{KDE}.images"),
                &format!(r#"[{{"size": {total}}}, {{"size": "9"}}, {{"size": 1}}]"#),
            ),
            (&format!("{KDE}.top_device"), &format!("\"{top}\"")),
            ("storage.dm_devices", &format!("[{}]", stack.join(","))),
        ]);
        let too_big = format!(
            "({} bytes), more than the btrfs's partition vda2 holds here (60 GiB)",
            total + 1
        );
        b.problems.iter().any(|p| p.contains(&too_big))
    };
    assert!(!says_too_big(bytes - 1, "vda2", "vda2"));
    for (top, found) in [
        ("vda2", true),
        ("dm-0", true),
        ("/dev/mapper/m3", true),
        ("mapper/m4", false),
    ] {
        assert_eq!(says_too_big(bytes, top, "vda2"), found, "{top}");
    }
    // Round and round: no partition.
    assert!(!says_too_big(bytes, "dm-0", "dm-1"));
}

#[test]
fn notes_full_qgroups() {
    // autorewritten
    for (quota, features, said) in [
        ("true", "[]", true),
        ("null", "[]", false),
        ("true", r#"["simple_quota"]"#, false),
    ] {
        let b = plan(&[
            ("storage.btrfs.0.quota_enabled", quota),
            ("storage.btrfs.0.features", features),
            ("storage.disks.0.partitions.1.content.features", "[]"),
        ]);
        let full = "the source's btrfs has full qgroups, not simple quotas";
        let notes: &[&str] = if said {
            &[full, AS_THEY_WERE]
        } else {
            &[AS_THEY_WERE]
        };
        assert_said(&b.notes, notes);
    }
}

#[test]
fn notes_the_name_gpt_auto_gives_a_luks_volume() {
    // autorewritten
    let volumes = r#"[
        {"name": "dm-0", "slaves": ["vda2"], "dm": {"dm_name": "root", "target": "crypt"}},
        {"name": "dm-1", "slaves": ["vda2"], "dm": {"dm_name": "lv", "target": "linear"}},
        {"name": "dm-2", "slaves": ["vda2"], "dm": {"dm_name": "luks-1", "target": "crypt"}}
    ]"#;
    let b = plan(&[("storage.dm_devices", volumes)]);
    assert_said(
        &b.notes,
        &[
            "the LUKS volume (gpt-auto's root, no crypttab) gets a new header",
            "the LUKS volume was open as luks-1, not gpt-auto's root: the restore opens it as luks-1",
            AS_THEY_WERE,
        ],
    );
    // With any crypttab line, here only root's, no volume is looked at:
    // luks-1's note goes too.
    let b = plan(&[
        ("storage.dm_devices", volumes),
        (
            "storage.crypttab",
            r#"[{"name": "root", "device": "/dev/vda2"}]"#,
        ),
    ]);
    assert_said(&b.notes, &[AS_THEY_WERE]);
}

#[test]
fn notes_the_loaders_variables() {
    // autorewritten
    let all = r#"{"loader_system_token": true, "loader_config_timeout": "", "loader_entry_default": "a.efi"}"#;
    assert_said(
        &plan(&[("boot.efi.loader_interface", all)]).notes,
        &[
            "systemd-boot default was set to a.efi (LoaderEntryDefault",
            "LoaderConfigTimeout (the hidden boot menu) isn't restored",
            "LoaderSystemToken isn't restored",
            AS_THEY_WERE,
        ],
    );
    let none = r#"{"loader_system_token": false, "loader_config_timeout": null, "loader_entry_default": ""}"#;
    assert_said(
        &plan(&[("boot.efi.loader_interface", none)]).notes,
        &[AS_THEY_WERE],
    );
}

/// The booted version's UKI with tries left, none of them too; no other
/// version's.
#[test]
fn notes_a_boot_counter() {
    // autorewritten
    let ukis = r#"[
        {"name": "old+3.efi", "version": "202611240254", "tries_left": 3},
        {"name": "blessed.efi", "version": "202611270255", "tries_left": null},
        {"name": "last+0.efi", "version": "202611270255", "tries_left": 0}
    ]"#;
    assert_said(
        &plan(&[("boot.sysupdate.ukis", ukis)]).notes,
        &[
            AS_THEY_WERE,
            "the booted version's UKI is still last+0.efi, with a boot counter",
        ],
    );
}

#[test]
fn the_boot_stages_steps() {
    // autorewritten
    let steps = |b: &Built| -> Vec<String> {
        let what = |c: &Cmd| c.why.clone().unwrap_or_else(|| c.argv.join(" "));
        b.stage(Stage::Boot).iter().map(what).collect()
    };
    let b = plan(&[]);
    let said = steps(&b);
    let mut rest = said.iter();
    for step in [
        "refuses to start unless /mnt/t/@system/etc/machine-id is there",
        "the restored atimes (the restore stage lists them)",
        AS_THEY_WERE,
        "each UKI has its image file with the dump's size",
        "efibootmgr --quiet --create",
        "this restore's log, on the restored system",
        "the atimes this stage's reads changed, put back",
    ] {
        assert!(rest.any(|x| x.contains(step)), "{step}: {said:#?}");
    }
    let log = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.iter().any(|a| a == "log-copy"));
    assert_eq!(
        log.unwrap().argv[2..],
        ["/mnt/t/@system", "/mnt/t/@system/var/log/bko-holt"]
    );

    let bios = [
        ("firmware.mode", r#""bios""#),
        ("boot.loader.firmware", r#""bios""#),
    ];
    for b in [plan_with(&["--no-nvram"], &[]), plan(&bios)] {
        let said = steps(&b);
        assert!(!said.iter().any(|x| x.contains("efibootmgr")), "{said:#?}");
    }
}

/// The boot stage's check asks for what the dump had.
#[test]
fn the_check_wants_what_the_dump_had() {
    // autorewritten
    let images = r#"[
        {"version": "1", "file": "1.erofs", "size": 4, "etc_mstack_rw_data": true},
        {"version": "2", "file": "2.erofs", "size": "4", "etc_mstack_rw_data": false},
        {"file": "3.erofs", "size": 0, "etc_mstack_rw_data": true}
    ]"#;
    let halves = r#"[{"version": "4", "booted": false}, {"version": "5", "booted": true}, {}, {"version": "6"}]"#;
    let b = plan(&[
        (&format!("{KDE}.images"), images),
        (&format!("{KDE}.half_versions"), halves),
        (&format!("{KDE}.booted_version"), r#""1""#),
        (
            &format!("{KDE}.mstacks"),
            r#"["etc_2.mstack", "etc_1.mstack", 3, "etc_1.mstack.old", "etc_.mstack"]"#,
        ),
        (&format!("{KDE}.etc_snapshots"), r#"[".etc.1", ".etc.2"]"#),
        (&format!("{KDE}.layer0"), r#""/l""#),
    ]);
    let want = Want {
        images: vec![
            ("1".into(), "1.erofs".into(), Some(4)),
            ("2".into(), "2.erofs".into(), None),
            (String::new(), "3.erofs".into(), Some(0)),
        ],
        booted: "1".into(),
        halves: vec!["4".into(), "6".into()],
        mstacks: vec![
            ("etc_2.mstack".into(), false),
            ("etc_1.mstack".into(), true),
            ("etc_1.mstack.old".into(), false),
            ("etc_.mstack".into(), false),
        ],
        etc_snapshots: vec![".etc.1".into(), ".etc.2".into()],
        layer0: Some("/l".into()),
    };
    let check = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.first().is_some_and(|a| a == "sh"));
    let check = check.unwrap();
    assert_eq!(check.argv, ["sh", "-c", &check_script("/mnt/t", &want)]);
    assert!(check.warns);
}
