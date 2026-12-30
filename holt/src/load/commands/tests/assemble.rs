//! Tests of commands/assemble.rs.

use super::{
    built_from, corpus_json, every_command, fakes, run_script, swapped, text, zfs_corpus_json,
};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::{Built, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage, shell_quote};

/// An md or LUKS name the layout gives is one word under /dev/md or
/// /dev/mapper and never an option: anything else is a problem, and no
/// step names its node (ext-audit 002, 005).
#[test]
fn md_and_luks_names_are_device_names() {
    let all = |b: &Built| {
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
        .collect::<String>()
    };
    let raid = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/ubuntu26-raid/src.json"
    ))
    .unwrap();
    let refused = |b: &Built, what: &str| {
        b.problems
            .iter()
            .any(|p| p.contains(what) && p.contains("can't be its name"))
    };
    assert!(!refused(&built_from(&raid, &[]), "md array"));
    assert_eq!(raid.matches(r#""devname": null"#).count(), 1);
    for bad in ["../sda", "-x", "a/b", "."] {
        let j = raid.replace(r#""devname": null"#, &format!(r#""devname": "{bad}""#));
        let b = built_from(&j, &[]);
        assert!(refused(&b, "md array md0"), "{bad}: {:?}", b.problems);
        assert!(!all(&b).contains(&format!("/dev/md/{bad}")), "{bad}");
    }
    // Its homehost:name's tail when udev gave no MD_DEVNAME.
    let j = raid.replace("ubuntu-server:0", "ubuntu-server:-x");
    assert!(refused(&built_from(&j, &[]), "md array md0"));

    let luks = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/elementary8-luks/src.json"
    ))
    .unwrap();
    let b = built_from(&luks, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(all(&b).contains("cryptsetup open "), "the corpus changed");
    assert_eq!(luks.matches(r#""name": "cryptdata""#).count(), 1);
    // The last is 64 bytes, and 256 as device-mapper writes it.
    let long = "\u{e9}".repeat(32);
    for bad in ["-x", "a/b", "..", "--type=plain", long.as_str()] {
        let j = luks.replace(r#""name": "cryptdata""#, &format!(r#""name": "{bad}""#));
        let b = built_from(&j, &[]);
        assert!(refused(&b, "LUKS device dm-0"), "{bad}: {:?}", b.problems);
        let t = all(&b);
        assert!(
            !t.contains(&format!("/dev/mapper/{bad}"))
                && !t.contains(&format!(" {bad}\n"))
                && !t.contains("cryptsetup open "),
            "{bad}: {t}"
        );
    }
    // The dm name when crypttab has no entry for it.
    let j = luks
        .replace(r#""name": "cryptdata""#, r#""name": "other""#)
        .replace(
            r#""device": "UUID=bc000000-0000-4000-8000-000000000007""#,
            r#""device": "UUID=00000000-0000-4000-8000-000000000000""#,
        )
        .replace(r#""dm_name": "cryptdata""#, r#""dm_name": "-x""#);
    assert!(refused(&built_from(&j, &[]), "LUKS device dm-0"));
}

/// A crypttab name cryptsetup doesn't open a container under is a problem of
/// the plan (the source had it open by hand, or under another): its `open`
/// would fail after the wipe.  One as long that it takes isn't.
#[test]
fn a_luks_name_cryptsetup_refuses_is_a_problem() {
    let luks = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/elementary8-luks/src.json"
    ))
    .unwrap();
    let named = |name: &str| {
        let json = name.replace('\\', r"\\");
        built_from(
            &swapped(
                &luks,
                r#""name": "cryptdata""#,
                &format!(r#""name": "{json}""#),
            ),
            &[],
        )
    };
    // The first is 26 bytes, and 104 once escaped.
    for bad in ["\u{437}".repeat(13).as_str(), r"a\x20b(c)"] {
        let b = named(bad);
        assert!(
            matches!(b.problems.as_slice(), [p] if p.starts_with(&format!(
                "LUKS device dm-0: {bad:?} can't be its name under /dev/mapper: cryptsetup refuses "
            ))),
            "{bad}: {:?}",
            b.problems
        );
        let t = text(b.stage(Stage::Assemble));
        assert!(!t.contains("cryptsetup "), "{bad}: {t}");
    }
    for good in ["d".repeat(127), format!("{}(1)", "d".repeat(83))] {
        let b = named(&good);
        assert!(b.problems.is_empty(), "{good}: {:?}", b.problems);
        let opens = |c: &Cmd| c.argv[..2] == ["cryptsetup", "open"] && c.argv.last() == Some(&good);
        assert!(b.stage(Stage::Assemble).iter().any(opens), "{good}");
    }
}

/// A crypttab name with a byte device-mapper writes as `\xNN` (a letter
/// beyond ASCII, a parenthesis): cryptsetup is given crypttab's name, and
/// what is made, mounted and looked for under /dev/mapper is the node it
/// makes of it.  The dump has that name for the mapping, and crypttab's
/// line is found by it.
#[test]
fn a_crypttab_name_device_mapper_escapes_is_its_mappings_node() {
    for (name, dm) in [
        ("donn\u{e9}es", r"donn\xc3\xa9es"),
        ("data(1)", r"data\x281\x29"),
    ] {
        let node = format!("/dev/mapper/{dm}");
        let named = |j: &str| {
            let json = dm.replace('\\', r"\\");
            let j = swapped(
                j,
                r#""dm_name": "cryptroot", "mapper_path": "/dev/mapper/cryptroot""#,
                &format!(r#""dm_name": "{json}", "mapper_path": "/dev/mapper/{json}""#),
            );
            swapped(
                &j,
                r#""name": "cryptroot""#,
                &format!(r#""name": "{name}""#),
            )
        };
        let runs = |b: &Built, st: Stage| -> Vec<String> {
            b.stage(st).iter().map(|c| c.argv.join(" ")).collect()
        };
        let opened = format!("cryptsetup open --key-file={RUN_DIR}/keys/{name} /dev/vdb3 {name}");

        // A file system on it, its key file in crypttab.
        let j = named(&sample::luks_keyfile());
        let b = built_from(&j, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            b.made.contains(&("dm-1".into(), node.clone())),
            "{:?}",
            b.made
        );
        let asm = runs(&b, Stage::Assemble);
        assert!(asm.contains(&opened), "{asm:#?}");
        let fmt = runs(&b, Stage::Format);
        assert!(
            fmt.iter()
                .any(|c| c.starts_with("mkfs.btrfs ") && c.ends_with(&format!(" {node}"))),
            "{fmt:#?}"
        );
        let mnt = runs(&b, Stage::Mount);
        assert!(
            mnt.iter()
                .any(|c| c.starts_with("mount ") && c.contains(&format!(" {node} "))),
            "{mnt:#?}"
        );
        let boot = runs(&b, Stage::Boot);
        assert!(
            boot.iter().any(|c| c.contains("cryptsetup luksAddKey ")
                && c.contains(" key-path /mnt/bko-target /etc/keys/root.key)")),
            "{boot:#?}"
        );
        // Opened again, unless its node is there; closed by crypttab's name.
        let open = runs(&b, Stage::Open);
        assert!(
            open.iter().any(|c| c.starts_with(&format!(
                "sh -c [ -e '{node}' ] || cryptsetup open {} /dev/vdb3 {} || exit; n=$(basename \"$(readlink -f '{node}')\")",
                shell_quote(&format!("--key-file={RUN_DIR}/keys/{name}")),
                shell_quote(name)
            ))),
            "{open:#?}"
        );
        let close = runs(&b, Stage::Close);
        assert!(
            close
                .iter()
                .any(|c| c.contains(&format!("cryptsetup close {}", shell_quote(name)))),
            "{close:#?}"
        );

        // A volume group on it.
        let b = built_from(&named(&sample::fittable_lvm(true)), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm = runs(&b, Stage::Assemble);
        assert!(asm.contains(&opened), "{asm:#?}");
        assert!(
            asm.iter()
                .any(|c| c.starts_with("pvcreate ") && c.ends_with(&format!(" {node}"))),
            "{asm:#?}"
        );
        let all = every_command(&b) + &text(b.stage(Stage::Open));
        assert!(!all.contains(&format!("/dev/mapper/{name}")), "{all}");

        // Its header kept: the question it is has what's mounted from it.
        let kept = swapped(
            &j,
            r#""crypttab": ["#,
            r#""luks_headers": [{"device": "vda3", "luks_uuid": "a3a3a3a3-0000-4000-8000-000000000003", "label": null, "file": "x.img", "written_to": "/run/x.img", "bytes": 1, "sha256": "00"}], "crypttab": ["#,
        );
        let b = built_from(&kept, &[]);
        assert_eq!(b.keys.len(), 1, "{:?}", b.keys);
        assert_eq!(b.keys[0].kind, "luks_kept_header");
        assert_eq!(b.keys[0].provides, ["dm-1"], "{name}");
    }
}

/// What assemble made comes down again for its next attempt (`Undo`), each
/// by its own command, and a group's physical volumes lose their labels:
/// arrays, a container in one, a group in that; a pool; `FreeBSD`'s GELI
/// provider under one.
#[test]
fn what_assemble_makes_comes_down_again() {
    let undo = |guest: &str, pairs: &[(&str, &str)]| -> Vec<String> {
        let l = Layout::from_json(crate::json::parse(&corpus_json(guest)).unwrap()).unwrap();
        let o = match crate::load::parse_args(&["l.json".into()]).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let pairs = pairs.iter().map(|(a, b)| ((*a).into(), (*b).into()));
        let m = Mapping {
            pairs: pairs.collect(),
            ..Mapping::default()
        };
        let all = build(&l, &o, &m).undo;
        // (In a script that asks first whether it's there, and tries again.)
        let runs = |c: &Cmd| {
            let all = c.argv.join(" ");
            let script = all.strip_prefix("sh -c ").unwrap_or(&all);
            let first = script.split("; do ").next().unwrap();
            first.rsplit("; ").next().unwrap().to_string()
        };
        all.iter()
            .map(|u| {
                let wipe: String = u.wipe.iter().map(|c| format!(", {}", runs(c))).collect();
                format!("{}: {}{wipe}", u.nodes.join(" "), runs(&u.close))
            })
            .collect()
    };
    assert_eq!(
        undo("debian13-stack", &[("vda", "vdc"), ("vdb", "vdd")]),
        [
            "/dev/md/0: mdadm --stop /dev/md/0",
            "/dev/md/1: mdadm --stop /dev/md/1",
            "/dev/mapper/md1_crypt: cryptsetup close md1_crypt",
            "/dev/mapper/host--1--vg-root /dev/mapper/host--1--vg-srv /dev/mapper/host--1--vg-swap_1: vgchange --devicesfile '' --devices /dev/mapper/md1_crypt --activate n host-1-vg, wipefs --all --types LVM2_member /dev/mapper/md1_crypt",
        ]
    );
    assert_eq!(
        undo("debian13-zfs", &[("vda", "vdb")]),
        ["rpool: zpool export rpool"]
    );
    assert_eq!(
        undo("freebsd15-geli", &[("vtbd0", "vtbd1")]),
        [
            "/dev/vtbd1p3.eli: geli detach /dev/vtbd1p3.eli",
            "zroot: zpool export zroot"
        ]
    );
}

/// Audit b4, zfs-pool-name-order: a data pool whose name sorts before the
/// root pool's (`dpool` beside Debian's `rpool`) was made first; its
/// `zpool create -R` mounted it at the target, the unmount after left its
/// directory there, and rpool's create (mountpoint=/, canmount=off) failed
/// with "mountpoint '/mnt/bko-target/' exists and is not empty", after the
/// partition stage had wiped every disk.  Ubuntu's dump with bpool mounted
/// by `zpool create` (canmount=on) is that shape: the assemble stage run by
/// sh over a fake zpool with OpenZFS's check, as `zpool create` does it.
/// Ubuntu's own bpool (canmount=off) keeps its place first.
#[test]
fn audit_b4_a_pool_sorting_before_the_root_pool_is_made_after_it() {
    let t = crate::testutil::TempDir::new("audit-b4-zfsorder");
    let d = t.path().display().to_string();
    let bin = fakes(
        t.path(),
        &[
            (
                "zpool",
                r#"[ "$1" = create ] || exit 0
mp= cm=on R= name=
while [ $# -gt 0 ]; do
    case $1 in
    -O) case $2 in mountpoint=*) mp=${2#mountpoint=} ;; canmount=*) cm=${2#canmount=} ;; esac; shift 2 ;;
    -R) R=$2 name=$3; shift 3 ;;
    -o | -t) shift 2 ;;
    *) shift ;;
    esac
done
[ -n "$mp" ] || mp=/$name
case $mp in none | legacy) exit 0 ;; esac
if [ -d "$R$mp" ] && [ -n "$(ls -A "$R$mp")" ]; then
    echo "mountpoint '$R$mp' exists and is not empty" >&2
    exit 1
fi
[ "$cm" = off ] || mkdir -p "$R$mp"
echo "$name" >>"$R.made""#
                    .to_string(),
            ),
            ("zfs", "[ \"$1\" != get ] || echo no".to_string()),
            ("udevadm", String::new()),
        ],
    );
    // bpool's dataset with canmount CANMOUNT and mountpoint BP, rpool's
    // with RP; the order assemble made the pools in, or its error.
    let run = |n: usize, canmount: &str, bp: &str, rp: &str| -> Result<Vec<String>, String> {
        let mut v = zfs_corpus_json("ubuntu26-zfs");
        for ds in v
            .at_mut(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array_mut)
            .unwrap()
        {
            let mp = match ds.get_str("name") {
                Some("bpool") => {
                    ds.put("canmount", canmount);
                    ds.at_mut(&["properties", "canmount"])
                        .unwrap()
                        .put("value", canmount);
                    bp
                }
                Some("rpool") => rp,
                _ => continue,
            };
            ds.put("mountpoint", mp);
            ds.at_mut(&["properties", "mountpoint"])
                .unwrap()
                .put("value", mp);
        }
        let target = format!("{d}/target{n}");
        std::fs::create_dir_all(&target).unwrap();
        let b = built_from(&v.compact(), &["--target", &target]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let script = format!("set -e\n{}", text(b.stage(Stage::Assemble)));
        let out = run_script(&script, &bin, t.path(), &t.path().join("tmp"), None);
        if !out.status.success() {
            return Err(format!(
                "{}\n{script}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(std::fs::read_to_string(format!("{target}.made"))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect())
    };
    // Controls: Ubuntu's own bpool, at /boot and canmount=off, first as
    // before; so too one that mounts nowhere under rpool's.
    assert_eq!(run(0, "off", "/boot", "/").unwrap(), ["bpool", "rpool"]);
    assert_eq!(run(1, "on", "/boot", "/srv").unwrap(), ["bpool", "rpool"]);
    // A pool zpool create mounts (Debian's dpool at /dpool), under rpool's
    // mountpoint, whether that is / or another directory.
    for (n, bp, rp) in [(2, "/dpool", "/"), (3, "/boot", "/"), (4, "/srv/b", "/srv")] {
        match run(n, "on", bp, rp) {
            Ok(order) => assert_eq!(order, ["rpool", "bpool"], "bpool at {bp}, rpool at {rp}"),
            Err(e) => panic!("bpool at {bp}, rpool at {rp}: {e}"),
        }
    }
}
