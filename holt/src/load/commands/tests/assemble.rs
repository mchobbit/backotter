//! Tests of commands/assemble.rs.

use super::{
    Dump, at_mut, built_from, corpus, corpus_json, err_of, every_command, every_step, fakes,
    mapping, options, run_script, set, steps, swapped, swapped_all, text,
};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::{Built, build};
use crate::load::layout::sample;
use crate::load::{RUN_DIR, Stage, shell_quote};
use crate::testutil::TempDir;

// An md or LUKS name the layout gives is one word under /dev/md or
// /dev/mapper and never an option: anything else is a problem, and no step
// names its node (ext-audit 002, 005).

/// Whether a problem of B says that WHAT can't have the name it has.
fn refused(b: &Built, what: &str) -> bool {
    let mut problems = b.problems.iter();
    problems.any(|p| p.contains(what) && p.contains("can't be its name"))
}

#[test]
fn an_array_named_by_an_option_or_a_path_is_a_problem() {
    // autorewritten
    let raid = corpus_json("ubuntu26-raid");
    assert!(!refused(&built_from(&raid, &[]), "md array"));

    for bad in ["../sda", "-x", "a/b", "."] {
        let named = format!(r#""devname": "{bad}""#);
        let b = built_from(&swapped(&raid, r#""devname": null"#, &named), &[]);
        assert!(refused(&b, "md array md0"), "{bad}: {:?}", b.problems);
        assert_lacks!(every_step(&b), format!("/dev/md/{bad}"), "{bad}");
    }
}

/// An array's name is the tail of its homehost:name when udev gave no
/// `MD_DEVNAME`.
#[test]
fn an_array_whose_own_name_is_an_option_is_a_problem() {
    let raid = corpus_json("ubuntu26-raid").replace("ubuntu-server:0", "ubuntu-server:-x");
    assert!(refused(&built_from(&raid, &[]), "md array md0"));
}

#[test]
fn a_container_named_by_an_option_or_a_path_is_a_problem() {
    // autorewritten
    let luks = corpus_json("elementary8-luks");
    let b = built_from(&luks, &[]);
    assert_empty!(b.problems);
    assert_has!(every_step(&b), "cryptsetup open ", "the corpus changed");

    // 64 bytes, and 256 as device-mapper writes it.
    let long = "\u{e9}".repeat(32);
    for bad in ["-x", "a/b", "..", "--type=plain", &long] {
        let named = format!(r#""name": "{bad}""#);
        let b = built_from(&swapped(&luks, r#""name": "cryptdata""#, &named), &[]);
        assert!(refused(&b, "LUKS device dm-0"), "{bad}: {:?}", b.problems);
        let all = every_step(&b);
        assert_lacks!(all, format!("/dev/mapper/{bad}"), "{bad}");
        assert_lacks!(all, format!(" {bad}\n"), "{bad}");
        assert_lacks!(all, "cryptsetup open ", "{bad}");
    }
}

/// A container's name is the source's mapping's when crypttab has no entry
/// for it.
#[test]
fn a_container_whose_mapping_is_named_by_an_option_is_a_problem() {
    // autorewritten
    let luks = swapped_all(
        &corpus_json("elementary8-luks"),
        &[
            (r#""name": "cryptdata""#, r#""name": "other""#),
            (
                r#""device": "UUID=bc000000-0000-4000-8000-000000000007""#,
                r#""device": "UUID=00000000-0000-4000-8000-000000000000""#,
            ),
            (r#""dm_name": "cryptdata""#, r#""dm_name": "-x""#),
        ],
    );
    assert!(refused(&built_from(&luks, &[]), "LUKS device dm-0"));
}

/// elementary8-luks's plan, its container named NAME by crypttab.
fn crypttab_names(name: &str) -> Built {
    let named = format!(r#""name": "{}""#, name.replace('\\', r"\\"));
    let luks = corpus_json("elementary8-luks");
    built_from(&swapped(&luks, r#""name": "cryptdata""#, &named), &[])
}

/// A crypttab name cryptsetup doesn't open a container under is a problem of
/// the plan (the source had it open by hand, or under another): its `open`
/// would fail after the wipe.
#[test]
fn a_luks_name_cryptsetup_refuses_is_a_problem() {
    // autorewritten
    // The first is 26 bytes, and 104 once escaped.
    for bad in [&"\u{437}".repeat(13), r"a\x20b(c)"] {
        let b = crypttab_names(bad);
        assert_eq!(b.problems.len(), 1, "{bad}: {:?}", b.problems);
        assert_starts!(
            b.problems,
            format!(
                "LUKS device dm-0: {bad:?} can't be its name under /dev/mapper: cryptsetup refuses "
            )
        );
        assert_lacks!(text(b.stage(Stage::Assemble)), "cryptsetup ", "{bad}");
    }
}

#[test]
fn a_luks_name_as_long_as_cryptsetup_takes_is_opened() {
    for good in ["d".repeat(127), format!("{}(1)", "d".repeat(83))] {
        let b = crypttab_names(&good);
        assert_empty!(b.problems, "{good}");
        let opens = |c: &Cmd| c.argv[..2] == ["cryptsetup", "open"] && c.argv.last() == Some(&good);
        assert!(b.stage(Stage::Assemble).iter().any(opens), "{good}");
    }
}

// A crypttab name with a byte device-mapper writes as `\xNN` (a letter beyond
// ASCII, a parenthesis): cryptsetup is given crypttab's name, and what is
// made, mounted and looked for under /dev/mapper is the node it makes of it.
// The dump has that name for the mapping, and crypttab's line is found by it.

/// Crypttab's names, and device-mapper's for them.
const ESCAPED: [(&str, &str); 2] = [
    ("donn\u{e9}es", r"donn\xc3\xa9es"),
    ("data(1)", r"data\x281\x29"),
];

/// The dump J with its cryptroot called NAME by crypttab and DM by
/// device-mapper.
fn cryptroot_called(j: &str, name: &str, dm: &str) -> String {
    // autorewritten
    let dm = dm.replace('\\', r"\\");
    swapped_all(
        j,
        &[
            (
                r#""dm_name": "cryptroot", "mapper_path": "/dev/mapper/cryptroot""#,
                &format!(r#""dm_name": "{dm}", "mapper_path": "/dev/mapper/{dm}""#),
            ),
            (r#""name": "cryptroot""#, &format!(r#""name": "{name}""#)),
        ],
    )
}

/// The step that opens the container for `ESCAPED`'s NAME first.
fn opens(name: &str) -> String {
    format!("cryptsetup open --key-file={RUN_DIR}/keys/{name} /dev/vdb3 {name}")
}

/// Asserts that a step of STAGE starts with START and has REST after it.
#[track_caller]
fn assert_step(b: &Built, stage: Stage, start: &str, rest: &str) {
    let steps = steps(b, stage);
    assert!(
        steps
            .iter()
            .any(|c| c.strip_prefix(start).is_some_and(|c| c.contains(rest))),
        "no {start} ... {rest} in {steps:#?}"
    );
}

/// With a file system on it, and its key file in crypttab.
#[test]
fn a_file_system_on_an_escaped_name_is_made_on_its_node() {
    // autorewritten
    for (name, dm) in ESCAPED {
        let node = format!("/dev/mapper/{dm}");
        let j = cryptroot_called(&sample::luks_keyfile(), name, dm);
        let b = built_from(&j, &[]);
        assert_empty!(b.problems, "{name}");
        assert_eq!(
            b.made.iter().find(|(dev, _)| dev == "dm-1"),
            Some(&("dm-1".to_string(), node.clone())),
            "{:?}",
            b.made
        );

        assert_one_is!(steps(&b, Stage::Assemble), opens(name));
        let mkfs = steps(&b, Stage::Format);
        let mkfs = mkfs.iter().find(|c| c.starts_with("mkfs.btrfs ")).unwrap();
        assert!(mkfs.ends_with(&format!(" {node}")), "{mkfs}");
        assert_step(&b, Stage::Mount, "mount ", &format!(" {node} "));
        let boot = steps(&b, Stage::Boot);
        let adds_key = boot.iter().find(|c| c.contains("cryptsetup luksAddKey "));
        assert_has!(
            adds_key.expect("no key added"),
            " key-path /mnt/bko-target /etc/keys/root.key)"
        );
        // Opened again, unless its node is there; closed by crypttab's name.
        let (key, quoted) = (
            format!("--key-file={RUN_DIR}/keys/{name}"),
            shell_quote(name),
        );
        assert_starts!(
            steps(&b, Stage::Open),
            format!(
                "sh -c [ -e '{node}' ] || cryptsetup open {} /dev/vdb3 {quoted} || exit; n=$(basename \"$(readlink -f '{node}')\")",
                shell_quote(&key)
            )
        );
        assert_has!(
            steps(&b, Stage::Close),
            format!("cryptsetup close {quoted}")
        );
    }
}

#[test]
fn a_volume_group_on_an_escaped_name_is_made_on_its_node() {
    // autorewritten
    for (name, dm) in ESCAPED {
        let j = cryptroot_called(&sample::fittable_lvm(true), name, dm);
        let b = built_from(&j, &[]);
        assert_empty!(b.problems, "{name}");
        let assemble = steps(&b, Stage::Assemble);
        assert_one_is!(assemble, opens(name));
        let pvcreate = assemble.iter().find(|c| c.starts_with("pvcreate "));
        let pvcreate = pvcreate.expect("no pvcreate");
        assert!(
            pvcreate.ends_with(&format!(" /dev/mapper/{dm}")),
            "{pvcreate}"
        );
        let all = every_command(&b) + &text(b.stage(Stage::Open));
        assert_lacks!(all, format!("/dev/mapper/{name}"));
    }
}

/// Its header kept: the question it is has what's mounted from it.
#[test]
fn an_escaped_names_kept_header_provides_its_mapping() {
    // autorewritten
    for (name, dm) in ESCAPED {
        let j = swapped(
            &cryptroot_called(&sample::luks_keyfile(), name, dm),
            r#""crypttab": ["#,
            r#""luks_headers": [{"device": "vda3", "luks_uuid": "a3a3a3a3-0000-4000-8000-000000000003", "label": null, "file": "x.img", "written_to": "/run/x.img", "bytes": 1, "sha256": "00"}], "crypttab": ["#,
        );
        let b = built_from(&j, &[]);
        assert_eq!(b.keys.len(), 1, "{:?}", b.keys);
        assert_eq!(b.keys[0].kind, "luks_kept_header");
        assert_eq!(b.keys[0].provides, ["dm-1"], "{name}");
    }
}

// What assemble made comes down again for its next attempt (`Undo`), each by
// its own command, and a group's physical volumes lose their labels.

/// How what assemble made of GUEST, on PAIRS, comes down: "NODES: COMMAND",
/// with ", COMMAND" for each command that takes a label off.
fn undone(guest: &str, pairs: &[(&str, &str)]) -> Vec<String> {
    // autorewritten
    // The command's script asks first whether what it takes down is there,
    // and tries again.
    let command = |c: &Cmd| {
        let all = c.argv.join(" ");
        let script = all.strip_prefix("sh -c ").unwrap_or(&all);
        let tried = script.split("; do ").next().unwrap();
        tried.rsplit("; ").next().unwrap().to_string()
    };
    let b = build(&corpus(guest).layout(), &options(&[]), &mapping(pairs));
    let undo = b.undo.iter().map(|u| {
        let wipes: String = u.wipe.iter().map(|c| format!(", {}", command(c))).collect();
        format!("{}: {}{wipes}", u.nodes.join(" "), command(&u.close))
    });
    undo.collect()
}

#[test]
fn arrays_a_container_and_the_group_in_it_come_down_again() {
    // autorewritten
    assert_eq!(
        undone("debian13-stack", &[("vda", "vdc"), ("vdb", "vdd")]),
        [
            "/dev/md/0: mdadm --stop /dev/md/0",
            "/dev/md/1: mdadm --stop /dev/md/1",
            "/dev/mapper/md1_crypt: cryptsetup close md1_crypt",
            "/dev/mapper/host--1--vg-root /dev/mapper/host--1--vg-srv /dev/mapper/host--1--vg-swap_1: vgchange --devicesfile '' --devices /dev/mapper/md1_crypt --activate n host-1-vg, wipefs --all --types LVM2_member /dev/mapper/md1_crypt",
        ]
    );
}

#[test]
fn a_pool_comes_down_again() {
    assert_eq!(
        undone("debian13-zfs", &[("vda", "vdb")]),
        ["rpool: zpool export rpool"]
    );
}

#[test]
fn a_geli_provider_and_the_pool_on_it_come_down_again() {
    assert_eq!(
        undone("freebsd15-geli", &[("vtbd0", "vtbd1")]),
        [
            "/dev/vtbd1p3.eli: geli detach /dev/vtbd1p3.eli",
            "zroot: zpool export zroot"
        ]
    );
}

// Audit b4, zfs-pool-name-order: a data pool whose name sorts before the root
// pool's (`dpool` beside Debian's `rpool`) was made first; its `zpool create
// -R` mounted it at the target, the unmount after left its directory there,
// and rpool's create (mountpoint=/, canmount=off) failed with "mountpoint
// '/mnt/bko-target/' exists and is not empty", after the partition stage had
// wiped every disk.  Ubuntu's dump with bpool mounted by `zpool create`
// (canmount=on) is that shape.

/// A zpool with `OpenZFS`'s check of `zpool create`'s mountpoint: it makes the
/// directory of a pool it mounts, and writes the pool's name to $R.made.
const ZPOOL_CREATE: &str = r#"[ "$1" = create ] || exit 0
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
echo "$name" >>"$R.made""#;

/// Ubuntu's dump with bpool's dataset at BPOOL with the canmount CANMOUNT, and
/// rpool's at RPOOL.
fn two_pools(canmount: &str, bpool: &str, rpool: &str) -> Value {
    // autorewritten
    let mut v = corpus("ubuntu26-zfs");
    let datasets = at_mut(&mut v, "storage.zfs.tools.datasets");
    for ds in datasets.as_array_mut().unwrap() {
        let mountpoint = match ds.get_str("name") {
            Some("bpool") => {
                set(ds, "canmount", canmount);
                set(ds, "properties.canmount.value", canmount);
                bpool
            }
            Some("rpool") => rpool,
            _ => continue,
        };
        set(ds, "mountpoint", mountpoint);
        set(ds, "properties.mountpoint.value", mountpoint);
    }
    v
}

/// The assemble stage of V run by sh over `ZPOOL_CREATE`: the pools in the
/// order they were made.
#[track_caller]
fn pools_made(v: &Value, case: &str) -> Vec<String> {
    // autorewritten
    let t = TempDir::new("audit-b4-zfsorder");
    let programs = [
        ("zpool", ZPOOL_CREATE.to_string()),
        ("zfs", "[ \"$1\" != get ] || echo no".to_string()),
        ("udevadm", String::new()),
    ];
    let bin = fakes(t.path(), &programs);
    let target = format!("{}/target", t.path().display());
    std::fs::create_dir_all(&target).unwrap();

    let b = built_from(v, &["--target", &target]);
    assert_empty!(b.problems, "{case}");
    let script = format!("set -e\n{}", text(b.stage(Stage::Assemble)));
    let o = run_script(&script, &bin, t.path(), &t.path().join("tmp"), None);
    assert!(o.status.success(), "{case}: {}\n{script}", err_of(&o));
    let made = std::fs::read_to_string(format!("{target}.made")).unwrap();
    made.lines().map(str::to_string).collect()
}

/// Whether rpool's mountpoint is / or another directory.
#[test]
fn audit_b4_a_pool_mounted_under_the_root_pools_mountpoint_is_made_after_it() {
    for (bpool, rpool) in [("/dpool", "/"), ("/boot", "/"), ("/srv/b", "/srv")] {
        let case = format!("bpool at {bpool}, rpool at {rpool}");
        let made = pools_made(&two_pools("on", bpool, rpool), &case);
        assert_eq!(made, ["rpool", "bpool"], "{case}");
    }
}

/// Ubuntu's own bpool, at /boot and canmount=off; and one that mounts nowhere
/// under rpool's.
#[test]
fn audit_b4_a_pool_not_mounted_under_the_root_pools_keeps_its_place() {
    for (canmount, bpool, rpool) in [("off", "/boot", "/"), ("on", "/boot", "/srv")] {
        let case = format!("canmount={canmount}, bpool at {bpool}, rpool at {rpool}");
        let made = pools_made(&two_pools(canmount, bpool, rpool), &case);
        assert_eq!(made, ["bpool", "rpool"], "{case}");
    }
}

/// The disk isn't restored: `--map` leaves it out.
#[test]
fn an_array_on_a_disk_that_isnt_restored_is_a_problem() {
    let b = built_from(&corpus("ubuntu26-raid"), &[]);
    let refused =
        "md0 sits on vdb2, vdc2, vdd2, which nothing in this layout makes (an unmapped disk?)";
    assert_one_is!(b.problems, refused);
}
