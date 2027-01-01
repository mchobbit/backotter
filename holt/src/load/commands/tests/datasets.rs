//! Tests of commands/datasets.rs.

use super::{
    Dump, add_dataset, at_mut, builder, built_from, built_on, changed, corpus, corpus_json,
    dataset_mut, freebsd_plan, freebsd_zfs_with, json, mapping, options, set, steps, swapped, text,
    unset, words,
};
use crate::json::{Obj, Value};
use crate::load::codes::ProblemCode;
use crate::load::commands::Built;
use crate::load::commands::cmd::Cmd;
use crate::load::layout::sample;
use crate::load::{RUN_DIR, Stage, zfslost};

/// How many of LINES are WHOLE.
fn count(lines: &[String], whole: &str) -> usize {
    lines.iter().filter(|l| *l == whole).count()
}

/// The one command of B that makes the dataset DS (`zfs create` or `zfs
/// clone`), in whatever stage.
#[track_caller]
fn making<'a>(b: &'a Built, ds: &str) -> &'a [String] {
    // autorewritten
    let mut commands: Vec<&[String]> = Vec::new();
    for (_, cmds) in &b.stages {
        commands.extend(cmds.iter().map(|c| &c.argv[..]));
    }
    commands.retain(|argv| {
        matches!(argv, [zfs, make, .., last]
            if zfs == "zfs" && ["create", "clone"].contains(&&**make) && last == ds)
    });
    assert_eq!(
        commands.len(),
        1,
        "commands that make {ds}: {:?}",
        b.problems
    );
    commands[0]
}

/// Whether ARGV has `-o PROPERTY`.
fn has_o(argv: &[String], property: &str) -> bool {
    argv.windows(2).any(|w| w[0] == "-o" && w[1] == property)
}

// A pool or dataset has a name ZFS gives, a dataset's mount point and a ZFS
// backup source stay under the target, and a zvol's node under /dev/zvol:
// anything else is a problem, so nothing is wiped.  Blanks, quotes and other
// letters in a mount point are the source's and stay.

/// The problems with a name or a place in the plan of DUMP.
fn misplaced(dump: &(impl Dump + ?Sized)) -> Vec<String> {
    const KINDS: [&str; 3] = [
        "not a name ZFS",
        "isn't a safe",
        "not a device under /dev/zvol",
    ];
    let mut problems = built_from(dump, &[]).problems;
    problems.retain(|p| KINDS.iter().any(|kind| p.contains(kind)));
    problems
}

/// Dumps that the tests below change.
#[test]
fn the_corpuss_zfs_names_and_places_are_no_problem() {
    for guest in ["ubuntu26-zfs", "bs1-ubuntu2610-zfsenc", "truenas25"] {
        assert_empty!(misplaced(&corpus(guest)), "{guest}");
    }
}

#[test]
fn a_pools_name_is_one_zfs_gives() {
    let ubuntu = corpus_json("ubuntu26-zfs");
    for bad in ["-x", "1pool", "a@b", "a\\nb", "..", "\u{e9}"] {
        let named = format!(r#""name": "{bad}""#);
        let problems = misplaced(&ubuntu.replace(r#""name": "rpool""#, &named));
        assert_starts!(problems, "ZFS pool ", "{bad}");
        assert_starts!(problems, "ZFS dataset ", "{bad}");
    }
}

/// A dataset of ubuntu26-zfs.
const VAR: &str = "rpool/ROOT/ubuntu_atq8qv/var";

#[test]
fn a_datasets_name_is_one_zfs_gives() {
    // autorewritten
    for (name, problems) in [
        ("rpool/my data", 0),
        ("rpool/-x", 0),
        ("rpool/../x", 1),
        ("rpool//x", 1),
        ("rpool/a'b", 1),
    ] {
        let mut v = corpus("ubuntu26-zfs");
        dataset_mut(&mut v, VAR).put("name", name);
        let said = misplaced(&v);
        assert_eq!(said.len(), problems, "{name}: {said:?}");
    }
}

#[test]
fn a_bootfs_is_a_name_zfs_gives_or_none() {
    let ubuntu = corpus_json("ubuntu26-zfs");
    for (bootfs, problems) in [("rpool/ROOT/a b", 0), ("", 0), ("rpool/../x", 1)] {
        let to = format!(r#""bootfs": "{bootfs}""#);
        let said = misplaced(&swapped(&ubuntu, r#""bootfs": "-""#, &to));
        assert_eq!(said.len(), problems, "{bootfs}: {said:?}");
    }
}

/// The problems of `VAR` with the mount point COLUMN and PROPERTIES (JSON).
fn var_mounted(column: &str, properties: &str) -> Vec<String> {
    let mut v = corpus("ubuntu26-zfs");
    let var = dataset_mut(&mut v, VAR);
    var.put("mountpoint", column);
    var.put("properties", json(&format!("{{{properties}}}")));
    misplaced(&v)
}

fn mountpoint_property(at: &str) -> String {
    let at = Value::from(at).compact();
    format!(r#""mountpoint": {{"value": {at}, "source": "local"}}"#)
}

#[test]
fn an_odd_mount_point_under_the_root_is_the_sources_own() {
    // autorewritten
    for good in [
        "none",
        "legacy",
        "-",
        "/srv/my data",
        "/srv/it's",
        "/srv/M\u{fc}sik",
        "/srv/a..b/...",
    ] {
        let said = var_mounted(good, &mountpoint_property(good));
        assert_empty!(said, "{good}");
    }
}

/// The column, and the property the new dataset gets, whichever way that
/// comes into `zfs create`'s words.
#[test]
fn a_mount_point_that_leads_out_of_the_target_is_a_problem() {
    // autorewritten
    let bad = "/srv/../../x";
    let (good_one, bad_one) = (mountpoint_property("/srv"), mountpoint_property(bad));
    for (column, properties) in [
        (bad, good_one.clone()),
        ("/srv", bad_one.clone()),
        (bad, bad_one.clone()),
        ("/srv", format!("{good_one}, {bad_one}")),
        ("/srv", format!(r#""mountpoint={bad}": {{"value": ""}}"#)),
    ] {
        let said = var_mounted(column, &properties);
        assert_eq!(said.len(), 1, "{column}, {properties}: {said:?}");
        assert_has!(said, "ubuntu_atq8qv/var: its mount point", "{properties}");
    }
}

/// It would be the node mkfs and cryptsetup write to; udev has `+` for a
/// blank there.
#[test]
fn a_zvols_link_is_under_dev_zvol() {
    // autorewritten
    let link = "/dev/zvol/rpool/keystore";
    let with_link = |to: &str| {
        let dump = corpus_json("bs1-ubuntu2610-zfsenc");
        assert_has!(dump, link);
        misplaced(&dump.replace(link, to))
    };
    assert_empty!(with_link("/dev/zvol/rpool/my+keystore"));
    let said = with_link("/dev/zvol/rpool/../../sda");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_has!(said, "not a device under /dev/zvol");
}

/// A boot environment's (its dataset's name too) and a legacy dataset's.
#[test]
fn a_backup_source_stays_in_its_place() {
    // autorewritten
    for (from, to, problem) in [
        (
            r#""device": "boot-pool/ROOT/25.10.6/usr""#,
            r#""device": "-x""#,
            "ZFS dataset \"-x\": ",
        ),
        (
            r#""path": "/run/bko-be/25.10.6/usr""#,
            r#""path": "/run/bko-be/../../x""#,
            "the backup source ",
        ),
        (
            r#""path": "/boot/grub""#,
            r#""path": "/../boot/grub""#,
            "the backup source ",
        ),
    ] {
        let truenas = corpus_json("truenas25");
        assert_eq!(truenas.matches(from).count(), 1, "{from}");
        let said = misplaced(&truenas.replace(from, to));
        assert_eq!(said.len(), 1, "{to}: {said:?}");
        assert_starts!(said, problem, "{to}");
    }
}

// The properties a dataset is made with.

/// `ds_props` of DATASET (JSON), the pool's own or not, in an rpool that is
/// encrypted.
fn properties(dataset: &str, is_pool: bool) -> Vec<(String, String)> {
    let zfs =
        r#"{"datasets": [{"name": "rpool", "type": "filesystem", "encryption": "aes-256-gcm"}]}"#;
    let v = changed(&sample::bios_mbr(), &[("storage.zfs.tools", zfs)]);
    let (layout, options, mapping) = (v.layout(), options(&[]), mapping(&[]));
    let mut b = builder(&layout, &options, &mapping);
    let properties = b.ds_props(&json(dataset), is_pool);
    assert_empty!(b.problems);
    properties
}

fn holds(properties: &[(String, String)], key: &str, value: &str) -> bool {
    properties.iter().any(|(k, v)| k == key && v == value)
}

#[test]
fn a_property_set_at_creation_is_said_unless_it_is_the_default() {
    let p = properties(
        r#"{"name": "rpool/home", "type": "filesystem", "normalization": "formD", "utf8only": "on", "casesensitivity": "sensitive",
            "properties": {"mountpoint": {"value": "/home", "source": "local"}}}"#,
        false,
    );
    assert!(holds(&p, "normalization", "formD"), "{p:?}");
    assert!(holds(&p, "utf8only", "on"), "{p:?}");
    assert!(!p.iter().any(|(k, _)| k == "casesensitivity"), "{p:?}");
}

#[test]
fn an_encryption_root_gets_its_key_from_the_run_dir() {
    // autorewritten
    let p = properties(
        r#"{"name": "rpool", "type": "filesystem", "encryption": "aes-256-gcm", "encryptionroot": "rpool", "keyformat": "raw",
            "keylocation": "file:///run/keystore/rpool/system.key", "properties": {}}"#,
        true,
    );
    let key = format!("file://{RUN_DIR}/keys/rpool");
    assert!(holds(&p, "encryption", "aes-256-gcm"), "{p:?}");
    assert!(holds(&p, "keyformat", "raw"), "{p:?}");
    assert!(holds(&p, "keylocation", &key), "{p:?}");
}

#[test]
fn an_unencrypted_dataset_of_an_encrypted_pool_says_so() {
    let p = properties(
        r#"{"name": "rpool/keystore", "type": "volume", "encryption": "off", "volsize": 20971520, "properties": {}}"#,
        false,
    );
    assert!(holds(&p, "encryption", "off"), "{p:?}");
}

/// Adds to V, debian13-zfs (whose rpool has formD and utf8only), the dataset
/// NAME with FIELDS (JSON), mounted where its name says.
fn add_child(v: &mut Value, name: &str, fields: &str) {
    let at = name.strip_prefix("rpool").unwrap();
    let fields = format!(r#"{{"name": "{name}", "mountpoint": "{at}", {fields}}}"#);
    let properties = format!("{{{}}}", mountpoint_property(at));
    add_dataset(v, "rpool/srv", &fields, &properties);
}

const LEGACY_NAMES: &str = r#""normalization": "none", "utf8only": "off""#;

/// Those of the properties that DS is made with (`-o`) which it would inherit.
fn inheritable<'a>(b: &'a Built, ds: &str) -> Vec<&'a str> {
    const PROPERTIES: [&str; 3] = ["normalization=", "utf8only=", "casesensitivity="];
    let options = making(b, ds).windows(2).filter(|w| w[0] == "-o");
    let mut said: Vec<&str> = options.map(|w| &*w[1]).collect();
    said.retain(|w| PROPERTIES.iter().any(|p| w.starts_with(p)));
    said
}

/// normalization, utf8only and casesensitivity are inherited from the
/// parent by a new dataset, so a child set back to the default needs them
/// said: `zfs create -o normalization=none -o utf8only=off rpool/legacy`
/// under formD (non-UTF-8 names), and a casesensitive child of a
/// case-insensitive parent.
#[test]
fn audit_zfs7_a_default_under_a_parent_that_differs() {
    // autorewritten
    let mut v = corpus("debian13-zfs");
    add_child(&mut v, "rpool/legacy", LEGACY_NAMES);
    let insensitive = r#""casesensitivity": "insensitive""#;
    add_child(&mut v, "rpool/share", insensitive);
    let sensitive = r#""casesensitivity": "sensitive""#;
    add_child(&mut v, "rpool/share/exact", sensitive);
    let b = built_from(&v, &[]);
    let (form_d, utf8) = ("normalization=formD", "utf8only=on");
    for (ds, said) in [
        ("rpool/legacy", &["normalization=none", "utf8only=off"][..]),
        (
            "rpool/share",
            &[form_d, utf8, "casesensitivity=insensitive"],
        ),
        (
            "rpool/share/exact",
            &[form_d, utf8, "casesensitivity=sensitive"],
        ),
    ] {
        assert_eq!(inheritable(&b, ds), said, "{ds}");
    }
}

/// zfs-7's controls: a child with its parent's values is made as before
/// (formD said, as it isn't the default; the default unsaid under a parent
/// that has it too), and a field the dump has as `-` stays unsaid.
#[test]
fn zfs7_a_child_like_its_parent_is_made_as_before() {
    // autorewritten
    let mut v = corpus("debian13-zfs");
    add_child(&mut v, "rpool/legacy", LEGACY_NAMES);
    add_child(&mut v, "rpool/legacy/old", LEGACY_NAMES);
    let unknown = r#""normalization": "-", "utf8only": "-", "casesensitivity": "-""#;
    add_child(&mut v, "rpool/unknown", unknown);
    let b = built_from(&v, &[]);
    assert_eq!(
        inheritable(&b, "rpool/srv"),
        ["normalization=formD", "utf8only=on"]
    );
    assert_eq!(
        inheritable(&b, "rpool/legacy"),
        ["normalization=none", "utf8only=off"]
    );
    assert_empty!(inheritable(&b, "rpool/legacy/old"));
    assert_empty!(inheritable(&b, "rpool/unknown"));
}

/// `zfs clone tank/secure@s tank/work` under an unencrypted pool: the clone
/// keeps its origin's key, so its encryptionroot is tank/secure, which is
/// no ancestor of it.  Made as a plain dataset, its files would be restored
/// in clear: the plan is refused.
#[test]
fn audit_zfs2_a_clone_of_an_encrypted_dataset() {
    // autorewritten
    let mut v = corpus("debian13-zfs");
    let encrypted = r#""encryption": "aes-256-gcm", "encryptionroot": "rpool/secure", "keyformat": "passphrase", "keystatus": "available""#;
    let prompt = format!(r#"{encrypted}, "keylocation": "prompt""#);
    add_child(&mut v, "rpool/secure", &prompt);
    let clone = format!(r#"{encrypted}, "keylocation": "none", "origin": "rpool/secure@s""#);
    add_child(&mut v, "rpool/work", &clone);
    let b = built_from(&v, &["--key-file", "rpool/secure=/root/secure.key"]);
    let secure = making(&b, "rpool/secure");
    assert!(has_o(secure, "encryption=aes-256-gcm"), "{secure:?}");
    assert_starts!(
        b.problems,
        "ZFS dataset rpool/work (a clone of rpool/secure@s) is encrypted with the key of rpool/secure, which is neither it nor one of its parents: load can't make it so"
    );
}

// Keys.

/// 32 bytes, as they are or as 64 hex digits and no line end.
#[test]
fn a_datasets_new_key_is_as_long_as_its_format_wants() {
    // autorewritten
    let (keys, key) = (
        format!("mkdir -p -m 700 {RUN_DIR}/keys"),
        format!("{RUN_DIR}/keys/zroot_lock"),
    );
    for (format, make) in [
        ("raw", "head -c 32 /dev/urandom"),
        ("hex", "od -An -tx1 -N32 /dev/urandom | tr -d ' \\n'"),
    ] {
        let b = freebsd_plan(&with_locked(format, "file:///root/key"));
        let made = steps(&b, Stage::Format);
        let at = made.iter().position(|c| *c == keys).unwrap();
        assert_eq!(made[at + 1], format!("sh -c umask 077; {make} > {key}"));
    }
}

/// `keystores()` writes a random raw key only into a mount the dump left
/// out of the backup (report.rs `not_backed_up()`: not in fstab, at /run
/// or under it): Ubuntu's /run/keystore/rpool gets rpool's new key.
#[test]
fn a_keystore_the_backup_leaves_out_gets_the_new_key() {
    // autorewritten
    let b = built_on(&corpus("bs1-ubuntu2610-zfsenc"), &[("nvme0n1", "sdq")], &[]);
    let mut format = steps(&b, Stage::Format);
    let first = format.iter().position(|c| c.starts_with("mount ")).unwrap() - 1;
    let store = format!("{RUN_DIR}/keystore");
    assert_eq!(
        format.drain(first..first + 5).collect::<Vec<_>>(),
        [
            format!("mkdir -p {store}"),
            format!("mount /dev/mapper/keystore-rpool {store}"),
            format!("mkdir -p {store}"),
            format!("install -m 400 {RUN_DIR}/keys/rpool {store}/system.key"),
            format!("umount {store}"),
        ]
    );
    assert_lacks!(b.problems, "--key-file");
}

/// The same keystore mounted at /keys (a .mount unit) is backed up, so the
/// restore would write the old key over the new one: load asks for
/// --key-file, and given one writes nothing there.
#[test]
fn a_keystore_in_the_backup_needs_a_key_file() {
    // autorewritten
    let on = [("nvme0n1", "sdq")];
    let left_out = corpus_json("bs1-ubuntu2610-zfsenc");
    let backed_up = left_out.replace("/run/keystore/rpool", "/keys");
    let asked = built_on(&backed_up, &on, &[]);
    let problems = asked.coded_problems();
    let need = "ZFS encryption root rpool: give its new key with --key-file rpool=FILE";
    let p = problems.iter().find(|p| p.text == need).expect(need);
    assert_eq!(p.code, ProblemCode::KeyNeeded);
    assert_eq!(p.str_field("name"), Some("rpool"));
    assert_eq!(p.str_field("group"), Some("rpool"));
    assert_eq!(p.str_field("kind"), Some("zfs"));

    let given = built_on(&backed_up, &on, &["--key-file", "rpool=/root/rpool.key"]);
    assert_eq!(given.problems, built_on(&left_out, &on, &[]).problems);
    for b in [asked, given] {
        assert_lacks!(text(b.stage(Stage::Format)), "/run/bko-holt/keystore");
    }
}

/// FreeBSD's zroot with zroot/lock, an encryption root whose key is in FORMAT
/// at LOCATION.
fn with_locked(format: &str, location: &str) -> Value {
    let lock = [
        ("mountpoint", "/lock"),
        ("encryption", "aes-256-gcm"),
        ("encryptionroot", "zroot/lock"),
        ("keyformat", format),
        ("keylocation", location),
    ];
    freebsd_zfs_with(&[], &[("zroot/lock", &lock, &[])])
}

/// BSD night Z: a key file on a dataset that isn't encrypted was said to be
/// "inside the encrypted datasets".
#[test]
fn where_the_source_keeps_a_zfs_key_is_said_as_it_is() {
    assert_has!(
        freebsd_plan(&with_locked("hex", "file:///root/hex")).problems,
        "(the source keeps its hex key in /root/hex, which is restored after the datasets are made: give that key)"
    );
}

/// BSD night Z: a dataset made with --key-file's key kept that file as its
/// keylocation on FreeBSD and illumos, where the source asked for its
/// passphrase or had the key in a file of its own.
#[test]
fn a_freebsd_zfs_key_is_looked_for_where_the_source_had_it() {
    // autorewritten
    let args = [
        "--repo",
        "/r",
        "--password-file",
        "/p",
        "--key-file",
        "zroot/lock=/tmp/k",
    ];
    for location in ["prompt", "file:///root/pp"] {
        let dump = with_locked("passphrase", location);
        let b = built_on(&dump, &[("vtbd0", "vtbd4")], &args);
        assert_empty!(b.problems);
        let (format, boot) = (words(&b, Stage::Format), words(&b, Stage::Boot));
        assert_has!(format, "keylocation=file:///tmp/k");
        assert_has!(boot, format!("zfs set keylocation={location} zroot/lock"));
    }
}

// Where `zfs create` has no -u (illumos): the mount stage mounts them.

#[test]
fn a_dataset_that_zfs_mounts_at_once_is_unmounted_again() {
    // autorewritten
    let b = built_on(&corpus("omnios58"), &[("c3t0d0", "sdq")], &[]);
    let (assemble, format) = (steps(&b, Stage::Assemble), steps(&b, Stage::Format));
    for (steps, dataset) in [(assemble, "rpool"), (format, "rpool/home")] {
        let unmount = format!(
            "sh -c [ \"$(zfs get -H -o value mounted {dataset})\" != yes ] || zfs unmount {dataset}"
        );
        assert_one_is!(steps, unmount);
    }
}

// Volumes.

/// ZFS allows spaces in a volume's name; udev's link to it has `+` for
/// each.  The volume is made in assemble, before the LUKS on it, and both
/// that and the open stage wait for that link.
#[test]
fn a_zvol_with_a_space_in_its_name_is_found_by_its_link() {
    // autorewritten
    let node = "/dev/zvol/rpool/my+keys";
    let j = corpus_json("ubuntu26-zfsmirror")
        .replace("/dev/zvol/rpool/keystore", node)
        .replace("rpool/keystore", "rpool/my keys");
    let b = built_on(&j, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
    assert_empty!(b.problems);
    assert!(
        b.made.contains(&("zd0".into(), node.into())),
        "{:?}",
        b.made
    );
    let wait = "[ -b /dev/zvol/rpool/my+keys ]";
    let assemble = text(b.stage(Stage::Assemble));
    assert_order!(
        assemble,
        [
            "-o encryption=off 'rpool/my keys'\n",
            wait,
            "cryptsetup open /dev/zvol/rpool/my+keys ",
        ]
    );
    // None before the volume is made, which would wait in vain.
    assert_eq!(assemble.matches(wait).count(), 1, "{assemble}");
    assert_has!(text(b.stage(Stage::Open)), wait);
}

/// A volume of proxmox9.
const VM_DISK: &str = "rpool/data/vm-100-disk-0";

/// `zfs create -V` without -s reserves the whole volume, and the dump has
/// that reservation.
#[test]
fn a_thick_zvol_is_made_with_its_reservation() {
    let b = built_from(&corpus("proxmox9"), &[]);
    assert_eq!(
        making(&b, VM_DISK).join(" "),
        "zfs create -V 67108864 -o refreservation=70254592 -o volblocksize=16384 rpool/data/vm-100-disk-0"
    );
}

/// A sparse volume (`zfs create -s -V`, Proxmox VE's local-zfs) has
/// refreservation at its default, none, so `zfs get -s local,received`
/// doesn't list it.
#[test]
fn audit_zfs4_a_sparse_zvol_stays_sparse() {
    // autorewritten
    let mut v = corpus("proxmox9");
    unset(dataset_mut(&mut v, VM_DISK), "properties.refreservation");
    let mut bigger = v.clone();
    let disk = dataset_mut(&mut bigger, VM_DISK);
    let size = json(r#"{"volsize": {"value": "214748364800", "source": "local"}}"#);
    disk.put("properties", size);
    disk.put("volsize", 214_748_364_800_u64);
    for (v, size) in [(v, 67_108_864_u64), (bigger, 214_748_364_800)] {
        assert_eq!(
            making(&built_from(&v, &[]), VM_DISK).join(" "),
            format!("zfs create -s -V {size} -o volblocksize=16384 rpool/data/vm-100-disk-0")
        );
    }
}

// Which boot environment is mounted at the target's /: only the booted one.

/// What a plan does with a pool's boot environments.
struct Roots {
    /// The datasets under zroot/ROOT that the mount stage mounts by `zfs
    /// mount`, in order.
    mounted: Vec<String>,
    /// The format stage's `zpool set bootfs=`.
    bootfs: Vec<String>,
    plan: Built,
}

fn roots(v: &Value, pairs: &[(&str, &str)]) -> Roots {
    // autorewritten
    let plan = built_on(v, pairs, &[]);
    let mounts = steps(&plan, Stage::Mount);
    let mounted = mounts.iter().filter_map(|c| c.strip_prefix("zfs mount "));
    let mounted = mounted.map(|c| c.split(' ').next_back().unwrap().to_string());
    let mut bootfs = steps(&plan, Stage::Format);
    bootfs.retain(|c| c.starts_with("zpool set bootfs="));
    Roots {
        mounted: mounted.filter(|d| d.starts_with("zroot/ROOT/")).collect(),
        bootfs,
        plan,
    }
}

/// The pool property that names the boot environment to start.
const BOOTFS: &str = "storage.zfs.tools.imported_pools.0.properties.bootfs";

/// `bectl activate` of a new BE and a dump before the reboot: the pool's
/// bootfs is the new BE (canmount=noauto, mountpoint=/, not mounted), the
/// booted one is default.  The backup holds default's files, so default
/// alone is mounted at the target's /.  The new BE has no backup source
/// (FreeBSD's have none), so it comes back empty: the bootfs must be the
/// booted one, or the machine doesn't boot.
#[test]
fn audit_zfs1_only_the_booted_be_is_mounted_at_the_root() {
    // autorewritten
    let before = corpus("freebsd14");
    let mut activated = before.clone();
    let new = "zroot/ROOT/14.5-RELEASE_2026-11-06_085140";
    set(&mut activated, BOOTFS, new);
    for (case, v) in [("before", before), ("activated", activated)] {
        let r = roots(&v, &[("vtbd0", "vtbd1")]);
        assert_empty!(r.plan.problems, "{case}");
        assert_eq!(r.mounted, ["zroot/ROOT/default"], "{case}");
        let bootfs = ["zpool set bootfs=zroot/ROOT/default zroot"];
        assert_eq!(r.bootfs, bootfs, "{case}");
    }
}

/// void-zbm's boot environment that `ZFSBootMenu` didn't boot; it booted
/// zroot/ROOT/void.
const OTHER_BE: &str = "zroot/ROOT/void-6.18";

fn void_roots(v: &Value) -> Roots {
    roots(v, &[("vda", "vdb")])
}

/// Leaves out V's backup source of the dataset DS, as if it had none.
fn no_source_for(v: &mut Value, ds: &str) {
    let sources = at_mut(v, "storage.backup_sources").as_array_mut();
    sources.unwrap().retain(|b| b.get_str("source") != Some(ds));
}

#[test]
fn the_booted_be_alone_is_mounted_and_stays_the_bootfs() {
    let r = void_roots(&corpus("void-zbm"));
    assert_eq!(r.mounted, ["zroot/ROOT/void"]);
    assert_eq!(r.bootfs, ["zpool set bootfs=zroot/ROOT/void zroot"]);
    assert_lacks!(r.plan.notes, "isn't the booted root");
}

/// By `zpool set bootfs` or the menu's default: it stays the bootfs, restored
/// where the backup mounted it (not at `/`), with no note.
#[test]
fn a_backed_up_bootfs_be_stays_the_bootfs() {
    // autorewritten
    let mut v = corpus("void-zbm");
    set(&mut v, BOOTFS, OTHER_BE);
    let r = void_roots(&v);
    assert_eq!(r.mounted, ["zroot/ROOT/void"]);
    assert_eq!(r.bootfs, ["zpool set bootfs=zroot/ROOT/void-6.18 zroot"]);
    assert_has!(
        text(r.plan.stage(Stage::Mount)),
        "mount -t zfs -o zfsutil zroot/ROOT/void-6.18 /mnt/bko-target/run/bko-be/void-6.18\n"
    );
    assert_lacks!(r.plan.notes, "isn't the booted root");
    assert_empty!(r.plan.problems);
}

/// Linux (zfs-1): a bootfs BE that the backup has no files for (no backup
/// source: an older dump, or as below) is neither mounted over the booted
/// root nor left the bootfs, which would be an empty dataset; the booted root
/// is the bootfs, and a note says so.
#[test]
fn an_unbacked_bootfs_be_is_not_mounted_at_the_root() {
    // autorewritten
    let no_source = corpus("void-zbm");
    // Locked: an encryption root of its own whose key wasn't loaded.
    let mut locked = corpus("void-zbm-enc");
    let be = dataset_mut(&mut locked, OTHER_BE);
    be.put("keystatus", "unavailable");
    be.put("encryptionroot", OTHER_BE);
    // Hidden from ZFSBootMenu: no BE.
    let mut inactive = corpus("void-zbm");
    let off = json(r#"{"value": "off", "source": "local"}"#);
    let properties = at_mut(dataset_mut(&mut inactive, OTHER_BE), "properties");
    properties.put("org.zfsbootmenu:active", off);

    for (why, mut v) in [
        ("no source", no_source),
        ("locked", locked),
        ("inactive", inactive),
    ] {
        set(&mut v, BOOTFS, OTHER_BE);
        no_source_for(&mut v, OTHER_BE);
        let r = void_roots(&v);
        assert_eq!(r.mounted, ["zroot/ROOT/void"], "{why}");
        assert_eq!(
            r.bootfs,
            ["zpool set bootfs=zroot/ROOT/void zroot"],
            "{why}"
        );
        assert_starts!(
            r.plan.notes,
            "ZFS pool zroot: its bootfs zroot/ROOT/void-6.18 isn't the booted root (zroot/ROOT/void)",
            "{why}"
        );
        if why == "no source" {
            assert_empty!(r.plan.problems);
        }
    }
}

/// Linux (zfs-1's second trigger): a BE mounted elsewhere when the dump was
/// made (`mount -t zfs -o zfsutil`) says mounted=yes, so the dump takes it
/// for a booted one and gives it no source.  Only the mount table's `/` is
/// mounted at the target's root, whichever is the bootfs.
#[test]
fn a_be_mounted_elsewhere_at_dump_is_not_mounted_at_the_root() {
    // autorewritten
    for bootfs in ["zroot/ROOT/void", OTHER_BE] {
        let mut v = corpus("void-zbm");
        set(&mut v, BOOTFS, bootfs);
        dataset_mut(&mut v, OTHER_BE).put("mounted", "yes");
        no_source_for(&mut v, OTHER_BE);
        let r = void_roots(&v);
        assert_eq!(r.mounted, ["zroot/ROOT/void"], "{bootfs}");
        assert_eq!(
            r.bootfs,
            ["zpool set bootfs=zroot/ROOT/void zroot"],
            "{bootfs}"
        );
        assert_starts!(
            r.plan.notes,
            "ZFS: zroot/ROOT/void-6.18 (mountpoint /) isn't mounted for the restore: zroot/ROOT/void-6.18 isn't the booted root (zroot/ROOT/void)",
            "{bootfs}"
        );
        assert_empty!(r.plan.problems, "{bootfs}");
    }
}

/// zfs-1's descendants: a child of a BE that isn't the booted root, here
/// one mounted elsewhere at dump time (no source), whose mountpoint (/var,
/// canmount=on) is the booted root's child's too, is made but not mounted
/// (mounted, it would cover the booted one's /var and take its files),
/// with a note; the booted root's own child is mounted.
#[test]
fn a_child_of_a_be_that_isnt_booted_is_not_mounted() {
    // autorewritten
    let mut v = corpus("void-zbm");
    dataset_mut(&mut v, OTHER_BE).put("mounted", "yes");
    no_source_for(&mut v, OTHER_BE);
    for (var, mounted) in [
        ("zroot/ROOT/void/var", "yes"),
        ("zroot/ROOT/void-6.18/var", "no"),
    ] {
        let fields = format!(
            r#"{{"name": "{var}", "mountpoint": "/var", "canmount": "on", "mounted": "{mounted}"}}"#
        );
        add_dataset(&mut v, "zroot/home", &fields, "{}");
    }
    let r = void_roots(&v);
    assert_eq!(r.mounted, ["zroot/ROOT/void", "zroot/ROOT/void/var"]);
    making(&r.plan, "zroot/ROOT/void-6.18/var");
    assert_starts!(
        r.plan.notes,
        "ZFS: zroot/ROOT/void-6.18/var (mountpoint /var) isn't mounted for the restore: zroot/ROOT/void-6.18 isn't the booted root (zroot/ROOT/void)"
    );
    assert_empty!(r.plan.problems);
}

// BSD night Z, 2026-12-28: datasets of FreeBSD's.

/// A `filesystem_limit` set anywhere has zfs keep `filesystem_count` and
/// `snapshot_count` on every dataset, listed as set there: `zfs create`
/// refused them, after the wipe ("`filesystem_count` is readonly").
#[test]
fn zfs_counts_of_a_limit_are_not_set() {
    // autorewritten
    let limits = [
        ("filesystem_limit", "5"),
        ("filesystem_count", "0"),
        ("snapshot_limit", "7"),
        ("snapshot_count", "2"),
    ];
    let at: &[_] = &[("mountpoint", "/zroot/lim")];
    let b = freebsd_plan(&freebsd_zfs_with(&[], &[("zroot/lim", at, &limits)]));
    assert_eq!(
        making(&b, "zroot/lim").join(" "),
        "zfs create -u -o filesystem_limit=5 -o snapshot_limit=7 zroot/lim"
    );
}

const LEGACY: &[(&str, &str)] = &[("mountpoint", "legacy")];

/// A line of fstab or a mount of a `FreeBSD` dump, which has both by the same
/// SOURCE and at the same place, AT.
fn freebsd_mount(source: &str, at: &str, ty: &str) -> Value {
    let line = Obj::new().set("spec", source).set("source", source);
    let line = line.set("file", at).set("target", at);
    let line = line.set("type", ty).set("fstype", ty);
    line.set("options", "rw").build()
}

/// Adds LINES to the list at PATH in V.
fn append(v: &mut Value, path: &str, lines: impl IntoIterator<Item = Value>) {
    at_mut(v, path).as_array_mut().unwrap().extend(lines);
}

/// A `FreeBSD` dump lists no backup sources, so a legacy dataset was never
/// mounted for the restore: its files went into the directory below it, and
/// the restored system mounted the empty dataset over them.
#[test]
fn a_freebsd_legacy_dataset_is_mounted_where_the_source_had_it() {
    // autorewritten
    let mut v = freebsd_zfs_with(
        &[
            ("/leg", "zroot/leg"),
            ("/jail/x/data", "zroot/byhand"),
            ("/old", "zroot/leg@old"),
        ],
        &[
            ("zroot/leg", LEGACY, LEGACY),
            ("zroot/byhand", LEGACY, LEGACY),
            (
                "zroot/idle",
                &[("mountpoint", "legacy"), ("mounted", "no")],
                LEGACY,
            ),
        ],
    );
    let leg = freebsd_mount("zroot/leg", "/leg", "zfs");
    let idle = freebsd_mount("zroot/idle", "/idle", "zfs");
    append(&mut v, "storage.fstab", [leg, idle]);
    let b = freebsd_plan(&v);
    let mount = steps(&b, Stage::Mount);
    for line in [
        "mount -t zfs zroot/leg /mnt/bko-target/leg",
        "mount -t zfs zroot/byhand /mnt/bko-target/jail/x/data",
    ] {
        assert_eq!(count(&mount, line), 1, "{line}: {mount:#?}");
    }
    assert_lacks!(mount, "leg@old");
    assert_lacks!(mount, "zroot/idle");
    let mut of_fstab = b.notes;
    of_fstab.retain(|n| n.starts_with("fstab's "));
    assert_eq!(
        of_fstab,
        [
            "fstab's /idle is the ZFS dataset zroot/idle, which wasn't mounted there when the dump was made; not mounted for the restore"
        ]
    );
}

/// A dataset the source had mounted by a jail, by `bectl mount` or by hand is
/// mounted for the restore where the backup has its files, and one it had
/// unmounted isn't mounted at all: `zfs mount` refuses a jailed one ("dataset
/// is exported to a local zone"), after the wipe, and what the backup has of
/// the directory under an unmounted one went into it.
#[test]
fn freebsd_datasets_are_mounted_where_the_source_had_them() {
    // autorewritten
    let jailed = |at| [("jailed", "on"), ("mountpoint", at)];
    let v = freebsd_zfs_with(
        &[
            ("/jails/web/data", "zroot/jdata"),
            ("/by/hand", "zroot/moved"),
            ("/tmp/be_mount.x", "zroot/ROOT/old"),
            ("/plain", "zroot/plain"),
            ("/same", "zroot/same"),
        ],
        &[
            ("zroot/jdata", &[("mountpoint", "/data")], &jailed("/data")),
            (
                "zroot/idle",
                &[("mountpoint", "/idle"), ("mounted", "no")],
                &jailed("/idle"),
            ),
            (
                "zroot/moved",
                &[("mountpoint", "/right")],
                &[("mountpoint", "/right")],
            ),
            (
                "zroot/ROOT/old",
                &[("mountpoint", "/"), ("canmount", "noauto")],
                &[("canmount", "noauto")],
            ),
            ("zroot/plain", &[("mountpoint", "/plain")], &[]),
            (
                "zroot/same",
                &[("mountpoint", "/same")],
                &[("jailed", "on")],
            ),
        ],
    );
    let mount = steps(&freebsd_plan(&v), Stage::Mount);
    for line in [
        "mount -t zfs zroot/jdata /mnt/bko-target/jails/web/data",
        "mount -t zfs zroot/moved /mnt/bko-target/by/hand",
        "mount -t zfs zroot/ROOT/old /mnt/bko-target/tmp/be_mount.x",
        "zfs mount zroot/plain",
        "mount -t zfs zroot/same /mnt/bko-target/same",
        "zfs mount zroot/ROOT/default",
    ] {
        assert_eq!(count(&mount, line), 1, "{line}: {mount:#?}");
    }
    for never in [
        "zroot/idle",
        "zfs mount zroot/moved",
        "zfs mount zroot/ROOT/old",
    ] {
        assert_lacks!(mount, never);
    }
}

/// No mount of the source leads out of the target.
#[test]
fn a_freebsd_mount_with_a_dotdot_is_refused() {
    // autorewritten
    let mounts = [("/../../etc", "zroot/x"), ("/a/../../b", "zroot/leg")];
    let v = freebsd_zfs_with(
        &mounts,
        &[
            ("zroot/x", &[("mountpoint", "/x")], &[]),
            ("zroot/leg", LEGACY, &[]),
        ],
    );
    let b = freebsd_plan(&v);
    for (at, ds) in mounts {
        let problem = format!("{ds:?} was mounted at {at:?}, which isn't a safe path");
        assert_starts!(b.problems, problem);
    }
    assert_lacks!(words(&b, Stage::Mount), "..");
}

/// The coordinator's review of BSD night Z: planning took time by the third
/// power of the mounted datasets, 48 s for 100 (a debug build).  With 1,000
/// it is some seconds now, and was hours.
#[test]
fn a_thousand_mounted_datasets_are_planned_in_time() {
    // autorewritten
    let mut v = freebsd_zfs_with(&[], &[]);
    let home = dataset_mut(&mut v, "zroot/home").clone();
    let (mut mounts, mut datasets) = (Vec::new(), Vec::new());
    for i in 0..1000 {
        let (name, at) = (format!("zroot/d{i}"), format!("/srv/d{i}"));
        mounts.push(freebsd_mount(&name, &at, "zfs"));
        let mut dataset = home.clone();
        dataset.put("name", name);
        dataset.put("mountpoint", at);
        dataset.put("properties", Value::Obj(vec![]));
        datasets.push(dataset);
    }
    append(&mut v, "storage.mounts", mounts);
    append(&mut v, "storage.zfs.tools.datasets", datasets);
    let start = std::time::Instant::now();
    let b = freebsd_plan(&v);
    let took = start.elapsed();
    assert_empty!(b.problems);
    let mut mounted = steps(&b, Stage::Mount);
    mounted.retain(|c| c.starts_with("zfs mount zroot/d"));
    // zroot/ROOT/default isn't one of them.
    assert_eq!(mounted.len(), 1000);
    assert!(took.as_secs() < 120, "{took:?}");
}

/// A dataset that a file system mounted after it hid (a UFS with `late` in
/// fstab, on a directory above it).  The backup has what hid it at its path;
/// mounted for the restore, the dataset would take those files.
#[test]
fn a_freebsd_mount_that_another_hid_is_said_and_not_filled() {
    // autorewritten
    let mut v = freebsd_zfs_with(
        &[
            ("/over", "zroot/over"),
            ("/over/ufs/in", "zroot/in"),
            ("/twice", "zroot/first"),
            ("/twice", "zroot/then"),
            ("/overt", "zroot/beside"),
        ],
        &[
            ("zroot/over", &[("mountpoint", "/over")], &[]),
            ("zroot/in", &[("mountpoint", "/over/ufs/in")], &[]),
            ("zroot/first", &[("mountpoint", "/twice")], &[]),
            ("zroot/then", &[("mountpoint", "/twice")], &[]),
            ("zroot/beside", &[("mountpoint", "/overt")], &[]),
        ],
    );
    let ufs = freebsd_mount("/dev/ufs/extra", "/over/ufs", "ufs");
    let nullfs = freebsd_mount("/usr", "/over", "nullfs");
    append(&mut v, "storage.mounts", [ufs, nullfs]);
    let b = freebsd_plan(&v);
    // (One note, of all: what a nullfs covered is in no backup either.)
    let mut hidden = b.notes.clone();
    hidden.retain(|n| n.contains(" hid ") || n.contains("was hidden when"));
    assert_eq!(hidden.len(), 1, "{hidden:?}");
    let start = "ZFS datasets that another mount hid when the dump was made";
    assert_starts!(hidden, start);
    let mount = steps(&b, Stage::Mount);
    for (ds, mounted, said) in [
        ("zroot/over", 1, true),
        ("zroot/in", 0, true),
        ("zroot/first", 0, true),
        ("zroot/then", 1, false),
        ("zroot/beside", 1, false),
    ] {
        let mounts = count(&mount, &format!("zfs mount {ds}"));
        assert_eq!(mounts, mounted, "{ds}: {mount:#?}");
        if said {
            assert_has!(hidden, format!("{ds} ("));
        } else {
            assert_lacks!(hidden, ds);
        }
    }
}

/// A dataset that only a disk left out hid isn't hidden here: no note says
/// that it comes back empty.
#[test]
fn what_a_disk_left_out_hid_is_not_said_to_be_empty() {
    let at: &[_] = &[("mountpoint", "/d")];
    let mut v = freebsd_zfs_with(&[("/d", "zroot/d")], &[("zroot/d", at, &[])]);
    let mut over = freebsd_mount("/dev/vtbd9p1", "/d", "ufs");
    over.put("device", "vtbd9p1");
    append(&mut v, "storage.mounts", [over]);
    let b = freebsd_plan(&v);
    assert_lacks!(b.notes, "was hidden when");
    assert_one_is!(steps(&b, Stage::Mount), "zfs mount zroot/d");
}

/// `.zfs` of a dataset with snapdir=visible is in a backup of the running
/// system, and stopped the restore after the wipe ("Failed to create the
/// directory `.zfs/snapshot/night`").  Its own, or its parent's; not where a
/// child hides it again.
#[test]
fn a_visible_snapdir_is_left_out_of_the_restore() {
    // autorewritten
    let v = freebsd_zfs_with(
        &[
            ("/zroot/vis", "zroot/vis"),
            ("/zroot/vis/k[id]", "zroot/vis/kid"),
            ("/hid", "zroot/vis/hid"),
        ],
        &[
            ("zroot/vis", &[], &[("snapdir", "visible")]),
            ("zroot/vis/kid", &[], &[]),
            ("zroot/vis/hid", &[], &[("snapdir", "hidden")]),
        ],
    );
    let restore = words(&freebsd_plan(&v), Stage::Restore);
    let globs = restore.split(" --glob ").skip(1);
    let words = globs.filter_map(|glob| glob.split_whitespace().next());
    assert_eq!(
        words
            .filter(|glob| glob.contains(".zfs"))
            .collect::<Vec<_>>(),
        [
            "!/zroot/vis/.zfs/**",
            "!/zroot/vis/.zfs",
            r"!/zroot/vis/k\[id\]/.zfs/**",
            r"!/zroot/vis/k\[id\]/.zfs",
        ]
    );
    assert_eq!(restore.matches("/.zfs").count(), 4, "{restore}");
}

#[test]
fn no_hidden_snapdir_is_left_out() {
    let b = freebsd_plan(&freebsd_zfs_with(&[], &[]));
    assert_lacks!(words(&b, Stage::Restore), ".zfs");
    let b = built_on(&freebsd_zfs_with(&[], &[]), &[("vtbd0", "vtbd4")], &[]);
    assert_lacks!(text(b.stage(Stage::Restore)), ".zfs");
}

/// Without --repo, the notes name each `.zfs` once, its path as it is, and say
/// that what is in it goes too (rustic's glob for a directory doesn't do that).
#[test]
fn by_hand_leaves_out_a_visible_snapdir() {
    let v = freebsd_zfs_with(
        &[
            ("/zroot/vis", "zroot/vis"),
            ("/zroot/vis/k[id]", "zroot/vis/kid"),
        ],
        &[
            ("zroot/vis", &[], &[("snapdir", "visible")]),
            ("zroot/vis/kid", &[], &[]),
        ],
    );
    let b = built_on(&v, &[("vtbd0", "vtbd4")], &[]);
    let said = text(b.stage(Stage::Restore));
    assert_order!(
        said,
        [
            "leave out /zroot/vis/.zfs too (with all that is in it, for which rustic needs a second --glob, '!PATH/**'",
            "leave out /zroot/vis/k[id]/.zfs too (with all that is in it",
        ]
    );
    assert_eq!(said.matches("/.zfs").count(), 2, "{said}");
}

// What a FreeBSD backup lacks (load/zfslost.rs): the datasets that weren't
// mounted, however little they hold; but not one that the dump knows to be
// empty.

/// The notes of V's plan that start with "ZFS ".
fn zfs_notes(v: &Value) -> Vec<String> {
    let mut notes = freebsd_plan(v).notes;
    notes.retain(|n| n.starts_with("ZFS "));
    notes
}

/// The one of NOTES that holds PART.
#[track_caller]
fn note_with<'a>(notes: &'a [String], part: &str) -> &'a str {
    let with: Vec<&String> = notes.iter().filter(|n| n.contains(part)).collect();
    assert_eq!(with.len(), 1, "notes with {part}: {notes:#?}");
    with[0]
}

/// Whether load asks to accept that DS is lost.
fn asks_about(v: &Value, ds: &str) -> bool {
    zfslost::accepts(&v.layout(), ds)
}

const CANT_BE_STARTED: &str =
    ": zroot/ROOT/old (1.5 GiB); they are made empty, so none of them can be started (";

/// zroot/conf and zroot/empty, small and unmounted, and a boot environment
/// zroot/ROOT/old.
fn with_unmounted() -> Value {
    // autorewritten
    freebsd_zfs_with(
        &[],
        &[
            (
                "zroot/conf",
                &[("mounted", "no"), ("referenced", "106496")],
                &[],
            ),
            (
                "zroot/empty",
                &[("mounted", "no"), ("referenced", "98304")],
                &[],
            ),
            (
                "zroot/ROOT/old",
                &[
                    ("mounted", "no"),
                    ("referenced", "1610612736"),
                    ("canmount", "noauto"),
                    ("mountpoint", "/"),
                ],
                &[],
            ),
        ],
    )
}

#[test]
fn a_freebsd_dataset_that_was_not_mounted_is_said() {
    let notes = zfs_notes(&with_unmounted());
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert_has!(notes[0], CANT_BE_STARTED);
    assert_has!(
        notes[1],
        "zroot/ROOT (96 KiB), zroot/usr (96 KiB), zroot/var (96 KiB), zroot/conf (104 KiB), zroot/empty (96 KiB); they are made empty"
    );
}

/// An empty file system has 2 objects.
#[test]
fn a_dataset_known_to_be_empty_is_not_said() {
    // autorewritten
    let mut v = with_unmounted();
    for ds in ["zroot/ROOT", "zroot/usr", "zroot/var", "zroot/empty"] {
        dataset_mut(&mut v, ds).put("objects", 2u64);
    }
    for ds in ["zroot/conf", "zroot/ROOT/old"] {
        dataset_mut(&mut v, ds).put("objects", 7u64);
    }
    let notes = zfs_notes(&v);
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert_has!(notes[0], CANT_BE_STARTED);
    assert_has!(notes[1], " zroot/conf (104 KiB); they are made empty");
    assert_lacks!(notes[1], "zroot/empty");
}

/// The fields of a dataset that wasn't mounted, with an empty one's count of
/// files, that refers to REFERS and takes USED bytes in all.
fn counted_empty<'a>(refers: &'a str, used: &'a str) -> [(&'a str, &'a str); 4] {
    [
        ("mounted", "no"),
        ("objects", "2"),
        ("referenced", refers),
        ("used", used),
    ]
}

/// The count of files alone doesn't make a dataset empty (the review of
/// 2026-12-29): one that refers to gigabytes, or to nobody knows how much, may be
/// the only copy, and the snapshots of one may hold what it doesn't any more.
fn with_counted_empty() -> Value {
    // autorewritten
    let empty = counted_empty("98304", "98304");
    let mut v = freebsd_zfs_with(
        &[],
        &[
            ("zroot/big", &counted_empty("5368709120", "5368709120"), &[]),
            ("zroot/limit", &counted_empty("1048576", "1048576"), &[]),
            ("zroot/snaps", &counted_empty("98304", "3221225472"), &[]),
            ("zroot/empty", &empty, &[]),
            // (What is below it isn't its own.)
            ("zroot/top", &counted_empty("98304", "3221323776"), &[]),
            (
                "zroot/top/below",
                &counted_empty("98304", "3221225472"),
                &[],
            ),
            ("zroot/unknown", &empty, &[]),
        ],
    );
    dataset_mut(&mut v, "zroot/unknown").put("referenced", Value::Null);
    v
}

#[test]
fn a_dataset_counted_empty_that_takes_room_is_said() {
    // autorewritten
    let v = with_counted_empty();
    let notes = zfs_notes(&v);
    let lost = notes
        .iter()
        .find(|n| n.starts_with("ZFS datasets that weren't mounted when the dump was made, so"));
    assert_has!(
        lost.unwrap(),
        ": zroot/big (5 GiB), zroot/unknown; they are made empty ("
    );
    for ds in ["zroot/limit", "zroot/empty", "zroot/top ("] {
        assert_lacks!(notes, ds);
    }
    for (ds, asks) in [
        ("zroot/big", true),
        ("zroot/unknown", true),
        ("zroot/snaps", false),
        ("zroot/empty", false),
    ] {
        assert_eq!(asks_about(&v, ds), asks, "{ds}");
    }
}

/// And a restore doesn't ask first.
#[test]
fn a_dataset_whose_snapshots_take_room_is_said() {
    // autorewritten
    let notes = zfs_notes(&with_counted_empty());
    assert_has!(
        note_with(&notes, "its snapshots hold"),
        "but with snapshots: zroot/snaps (its snapshots hold about 3 GiB, which no backup has), zroot/top/below (its snapshots hold about 3 GiB, which no backup has); they are made empty, without the snapshots, and a restore doesn't ask first"
    );
    let small = notes
        .iter()
        .find(|n| n.contains("take no more room than an empty one"))
        .unwrap();
    assert_lacks!(small, "zroot/snaps");
    assert_lacks!(small, "zroot/top");
}

#[test]
fn a_dump_warns_of_a_dataset_counted_empty_that_takes_room() {
    let v = with_counted_empty();
    let datasets = v.arr_at(&["storage", "zfs", "tools", "datasets"]);
    let warnings = crate::report::unmounted_data(datasets, Some("zroot/ROOT/default"));
    assert_has!(warnings, "zroot/big (5 GiB)");
    assert_lacks!(warnings, "zroot/empty");
    assert_lacks!(warnings, "zroot/limit");
}

/// What its snapshots hold is reckoned from `used`, which has other things too:
/// that of a dataset with a `reservation` below it, or its own
/// `refreservation`, has that room.  It makes a note at most, never a refusal
/// (the check of 2026-12-29).
#[test]
fn what_snapshots_hold_is_never_refused() {
    // autorewritten
    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    let of = |n: u64| n.to_string();
    let (kib96, kib300, gib2, gib5) = (of(96 * KIB), of(300 * KIB), of(2 * GIB), of(5 * GIB));
    let above_reserved = of(5 * GIB + 300 * KIB);
    let with_snapshots = of(40 * MIB + 300 * KIB);
    let v = freebsd_zfs_with(
        &[],
        &[
            ("zroot/up", &counted_empty(&kib300, &above_reserved), &[]),
            (
                "zroot/up/kept",
                &counted_empty(&kib96, &kib96),
                &[("reservation", &gib5)],
            ),
            (
                "zroot/room",
                &counted_empty(&kib96, &gib2),
                &[("refreservation", &gib2)],
            ),
            ("zroot/wide", &counted_empty(&kib300, &with_snapshots), &[]),
        ],
    );
    let mut notes = zfs_notes(&v);
    notes.retain(|n| n.starts_with("ZFS datasets"));
    assert_lacks!(notes, "zroot/up");
    assert_lacks!(notes, "zroot/room");
    assert_has!(
        notes,
        "snapshots: zroot/wide (its snapshots hold about 40 MiB, which no backup has);"
    );
    for ds in ["zroot/up", "zroot/up/kept", "zroot/room", "zroot/wide"] {
        assert!(!asks_about(&v, ds), "{ds}");
    }
}

/// The pool's own, empty, on a `GhostBSD`: 1.2 MiB of `used` are ZFS's data.  Its
/// snapshots are said by ZFS's own word for what they hold, not reckoned.
#[test]
fn a_pools_own_snapshots_are_said_by_zfss_word_for_them() {
    // autorewritten
    let mut v = corpus("ghostbsd26-zfs");
    dataset_mut(&mut v, "zroot").put("objects", 2u64);
    assert_lacks!(freebsd_plan(&v).notes, "zroot (");
    let note = "snapshots: zroot (its snapshots hold about 3 GiB, which no backup has);";
    for (held, said) in [(1u64 << 20, false), (3 << 30, true)] {
        dataset_mut(&mut v, "zroot").put("usedbysnapshots", held);
        let notes = freebsd_plan(&v).notes;
        let is_said = notes.iter().any(|n| n.contains(note));
        assert_eq!(is_said, said, "{held}: {notes:?}");
        assert!(!asks_about(&v, "zroot/ROOT"), "{held}");
    }
}

// What is set only once a dataset or its files are there.

/// A quota is set once the files are there (a dataset whose compression was
/// turned off after they were written needs more room than it had: "Disc
/// quota exceeded", half the files gone), and before `readonly=on`.  Audit
/// r2fields-3's load half: quotas for users, groups and projects, and what
/// `zfs allow` permits, too.
#[test]
fn zfs_quotas_and_delegations_are_set_after_the_restore() {
    // autorewritten
    let own = [("quota", "67108864"), ("refquota", "0"), ("readonly", "on")];
    let at: &[_] = &[("mountpoint", "/q")];
    let mut v = freebsd_zfs_with(&[("/q", "zroot/q")], &[("zroot/q", at, &own)]);
    let q = dataset_mut(&mut v, "zroot/q");
    q.put(
        "quotas",
        json(
            r#"[{"type": "user", "id": 1500, "bytes": 9, "objects": 5},
                {"type": "project", "id": 7, "bytes": null, "objects": 8},
                {"type": "group", "sid": "S-1-5-2", "bytes": 3}]"#,
        ),
    );
    q.put(
        "allow",
        json(
            r#"[{"scope": "both", "type": "user", "name": "alice", "id": 1500, "permissions": "@ops,mount"},
                {"scope": "local", "type": "group", "id": 7, "permissions": "send"},
                {"scope": "descendent", "type": "everyone", "permissions": "rename"},
                {"scope": "create", "permissions": "destroy"},
                {"scope": "both", "type": "user", "name": "ghost", "permissions": "hold"},
                {"scope": "set", "name": "@ops", "permissions": "hold,send"}]"#,
        ),
    );
    let b = freebsd_plan(&v);
    assert_eq!(
        making(&b, "zroot/q").join(" "),
        "zfs create -u -o refquota=0 zroot/q"
    );
    let boot = words(&b, Stage::Boot);
    let (_, after_quota) = boot.split_once("zroot/q quota 64 MiB").expect(&boot);
    assert_eq!(
        after_quota.lines().skip(1).collect::<Vec<_>>(),
        [
            "zfs set userquota@1500=9 userobjquota@1500=5 projectobjquota@7=8 groupquota@S-1-5-2=3 zroot/q",
            "zfs allow -s @ops hold,send zroot/q",
            "zfs allow -u 1500 @ops,mount zroot/q",
            "zfs allow -l -g 7 send zroot/q",
            "zfs allow -d -e rename zroot/q",
            "zfs allow -c destroy zroot/q",
            "zfs set readonly=on zroot/q",
        ]
    );
}

/// A pool's own dataset is made with its pool: its quotas for users and what
/// `zfs allow` permits on it were left out, unsaid.
#[test]
fn a_pools_own_dataset_gets_its_quotas_and_permissions() {
    // autorewritten
    let mut v = freebsd_zfs_with(&[], &[]);
    let pool = dataset_mut(&mut v, "zroot");
    for (key, list) in [
        ("quotas", r#"[{"type": "user", "id": 1500, "bytes": 9}]"#),
        (
            "allow",
            r#"[{"scope": "create", "permissions": "destroy"}]"#,
        ),
        (
            "default_quotas",
            r#"[{"property": "defaultuserquota", "value": 700}]"#,
        ),
    ] {
        pool.put(key, json(list));
    }
    let b = freebsd_plan(&v);
    let boot = steps(&b, Stage::Boot);
    assert_eq!(
        count(&boot, "zfs set userquota@1500=9 zroot"),
        1,
        "{boot:?}"
    );
    assert_eq!(count(&boot, "zfs allow -c destroy zroot"), 1, "{boot:?}");
    // By itself, and no more than a warning where ZFS doesn't know it.
    let sets_default = |c: &&Cmd| c.argv.contains(&"defaultuserquota=700".into());
    let set: Vec<&Cmd> = b.stage(Stage::Boot).iter().filter(sets_default).collect();
    assert_eq!(set.len(), 1, "{set:?}");
    assert!(set[0].warns, "{set:?}");
    assert_has!(set[0].argv, "|| printf");
}

/// BSD night Z's w65: `zpool create -o` takes no user property ("property
/// 'org.x:own' is not a valid pool or vdev property"), after the wipe: set once
/// the pool is there.
#[test]
fn a_pools_user_properties_are_set_once_it_is_made() {
    // autorewritten
    let mut v = freebsd_zfs_with(&[], &[]);
    let pool = "storage.zfs.tools.imported_pools.0.local_properties";
    let own = at_mut(&mut v, pool);
    own.put("org.x:own", "it's 'one'");
    own.put("comment", "a pool");
    let b = freebsd_plan(&v);
    let assemble = words(&b, Stage::Assemble);
    let create = assemble.lines().find(|l| l.contains("zpool create"));
    assert_has!(create.unwrap(), "comment=a pool");
    assert_lacks!(create.unwrap(), "org.x:own");
    assert_order!(assemble, ["zpool create", "sh org.x:own=it's 'one' zroot"]);
    let sets_own = |c: &&Cmd| c.argv.iter().any(|a| a.starts_with("org.x:own"));
    let set = b.stage(Stage::Assemble).iter().find(sets_own).unwrap();
    assert!(set.warns, "its warning isn't shown");
}

// BSD night Z's n68: MidnightBSD's OpenZFS 2.1 calls xattr=dir "on", and the
// rescue system's 2.4 takes "on" for `sa`: the dataset came back so.  But 2.3
// (Debian 13, TrueNAS 25) says "on" and means `sa`.  The source's ZFS is told
// by the newest features of its pool.

/// The features of `OpenZFS` 2.2, and those since.
const FEATURES_2_2: [&str; 6] = [
    "block_cloning",
    "vdev_zaps_v2",
    "head_errlog",
    "blake3",
    "zilsaxattr",
    "redaction_list_spill",
];
const FEATURES_SINCE: [&str; 6] = [
    "raidz_expansion",
    "fast_dedup",
    "longname",
    "large_microzap",
    "dynamic_gang_header",
    "physical_rewrite",
];

/// FreeBSD 15's pool with a dataset for each value of xattr, its features
/// those before 2.2 and MORE.
fn with_xattrs(more: &[&str]) -> Value {
    // autorewritten
    let mut v = freebsd_zfs_with(
        &[],
        &[
            ("zroot/on", &[], &[("xattr", "on")]),
            ("zroot/sa", &[], &[("xattr", "sa")]),
            ("zroot/off", &[], &[("xattr", "off")]),
            ("zroot/dir", &[], &[("xattr", "dir")]),
        ],
    );
    let features = at_mut(&mut v, "storage.zfs.tools.imported_pools.0.features");
    let Value::Obj(features) = features else {
        panic!("{features:?}");
    };
    let newer = [FEATURES_2_2, FEATURES_SINCE].concat();
    features.retain(|(name, _)| !newer.contains(&&**name));
    let more = more
        .iter()
        .map(|name| (name.to_string(), "disabled".into()));
    features.extend(more);
    v
}

/// The xattr that the plan of V makes DS with.
fn xattr_made(v: &Value, ds: &str) -> String {
    let b = freebsd_plan(v);
    let mut xattr = making(&b, ds).iter().filter(|a| a.starts_with("xattr="));
    xattr.next().unwrap().clone()
}

#[test]
fn xattr_on_is_what_the_sources_zfs_meant() {
    // autorewritten
    let since_2_2 = |more: &[&str]| with_xattrs(&[&FEATURES_2_2[..], more].concat());
    for (zfs, v, on) in [
        ("2.1", with_xattrs(&[]), "xattr=dir"),
        ("2.2", since_2_2(&[]), "xattr=dir"),
        (
            "TrueNAS 24.10's 2.2.99",
            since_2_2(&["raidz_expansion", "fast_dedup"]),
            "xattr=dir",
        ),
        (
            "2.3",
            since_2_2(&[
                "raidz_expansion",
                "fast_dedup",
                "longname",
                "large_microzap",
            ]),
            "xattr=on",
        ),
        (
            "2.4",
            since_2_2(&["fast_dedup", "longname", "dynamic_gang_header"]),
            "xattr=on",
        ),
    ] {
        assert_eq!(xattr_made(&v, "zroot/on"), on, "{zfs}");
        for (ds, said) in [
            ("zroot/sa", "xattr=sa"),
            ("zroot/off", "xattr=off"),
            ("zroot/dir", "xattr=dir"),
        ] {
            assert_eq!(xattr_made(&v, ds), said, "{zfs}");
        }
    }
}

/// Not known, so as it is.
#[test]
fn xattr_on_stays_when_no_features_are_listed() {
    for none in [Value::Obj(Vec::new()), Value::Null] {
        let mut v = with_xattrs(&[]);
        set(&mut v, "storage.zfs.tools.imported_pools.0.features", none);
        assert_eq!(xattr_made(&v, "zroot/on"), "xattr=on");
    }
}

/// BSD night Z's z15: five copies by `cp` share their blocks, the restore wrote
/// each in full, and the pool was full after the disks were erased.
#[test]
fn a_pool_too_small_for_its_shared_files_is_said() {
    // autorewritten
    type Pairs<'a> = &'a [(&'a str, &'a str)];
    let warnings = |size: u64, more: Pairs<'_>, properties: Pairs<'_>| {
        let fields = [("referenced", "30000000000"), ("mounted", "yes")];
        let fields = [&fields[..], more].concat();
        let datasets = [("zroot/c", &fields[..], properties)];
        let mut v = freebsd_zfs_with(&[("/c", "zroot/c")], &datasets);
        set(&mut v, "storage.zfs.tools.imported_pools.0.size", size);
        let b = freebsd_plan(&v);
        assert_empty!(b.problems);
        let start = "WARNING: ZFS pool zroot: its files may share room";
        b.notes.iter().filter(|n| n.starts_with(start)).count()
    };
    let (small, large) = (20_000_000_000, 90_000_000_000);
    assert_eq!(warnings(small, &[], &[]), 1, "too small");
    assert_eq!(warnings(large, &[], &[]), 0, "large enough");
    assert_eq!(warnings(small, &[("mounted", "no")], &[]), 0, "made empty");
    let shared = warnings(small, &[], &[("dedup", "on")]);
    assert_eq!(shared, 0, "shares its room again");
    // A start environment that `bectl mount` has mounted.
    let noauto = |at| [("canmount", "noauto"), ("mountpoint", at)];
    assert_eq!(warnings(small, &noauto("/"), &[]), 0, "a start environment");
    assert_eq!(warnings(small, &noauto("/c"), &[]), 1, "just noauto");
}

// BSD night Z: a UFS on a ZFS volume that fstab mounts.  The volume came back
// empty, and the restored system stopped at its start: "Automatic file system
// check failed", single-user mode.  It is made again, and mounted for the
// restore where the source had it.

/// A volume zroot/vol with a UFS mounted at /vol, zroot/idle whose UFS is in
/// fstab but wasn't mounted, and zroot/raw with nothing known on it.
fn with_ufs_volumes() -> Value {
    // autorewritten
    let volume: &[_] = &[
        ("type", "volume"),
        ("volsize", "536870912"),
        ("mounted", "-"),
        ("mountpoint", "-"),
    ];
    let mut v = freebsd_zfs_with(
        &[],
        &[
            ("zroot/vol", volume, &[]),
            ("zroot/idle", volume, &[]),
            ("zroot/raw", volume, &[]),
        ],
    );
    let ufs = json(
        r#"{"newfs": "newfs -L volufs -O 2 -U -j -s 1048576 DEVICE", "tunefs": {"-a": "disabled", "-L": "volufs"}}"#,
    );
    for ds in ["zroot/vol", "zroot/idle"] {
        dataset_mut(&mut v, ds).put("ufs", ufs.clone());
    }
    let vol = freebsd_mount("/dev/zvol/zroot/vol", "/vol", "ufs");
    let idle = freebsd_mount("/dev/zvol/zroot/idle", "/idle", "ufs");
    append(&mut v, "storage.mounts", [vol.clone()]);
    append(&mut v, "storage.fstab", [vol, idle]);
    v
}

#[test]
fn a_ufs_on_a_zfs_volume_is_made_again() {
    // autorewritten
    let b = freebsd_plan(&with_ufs_volumes());
    let mut newfs = steps(&b, Stage::Format);
    assert_lacks!(newfs, " DEVICE");
    assert_lacks!(newfs, "/dev/zvol/zroot/raw");
    newfs.retain(|c| c.starts_with("newfs "));
    for volume in ["vol", "idle"] {
        let end = format!("-s 1048576 /dev/zvol/zroot/{volume}");
        assert!(newfs.iter().any(|c| c.ends_with(&end)), "{end}: {newfs:?}");
    }
    let mut mounts = steps(&b, Stage::Mount);
    mounts.retain(|c| c.contains("mount -t ufs /dev/zvol/"));
    assert_eq!(mounts.len(), 1, "{mounts:?}");
    assert_has!(
        mounts,
        "mount -t ufs /dev/zvol/zroot/vol /mnt/bko-target/vol"
    );
}

#[test]
fn what_comes_back_of_a_zfs_volume_is_said() {
    // autorewritten
    let notes = freebsd_plan(&with_ufs_volumes()).notes;
    assert_lacks!(notes, "isn't on the layout's disks");
    for note in [
        "ZFS volume zroot/raw: made empty",
        "ZFS volume zroot/vol: its UFS is made again on it, and gets its files back",
        "ZFS volume zroot/idle: its UFS is made again on it, but comes back empty: it wasn't mounted",
    ] {
        assert_starts!(notes, note);
    }
}

/// After a cut: for the volume of the pool it has just imported, before it
/// looks at the UFS.
#[test]
fn the_open_stage_waits_for_a_ufs_volume() {
    // autorewritten
    let b = freebsd_plan(&with_ufs_volumes());
    let has = |c: &Cmd, part: &str| c.argv.iter().any(|a| a.contains(part));
    let import = b.open.iter().position(|c| has(c, "zpool import"));
    let on_volume = |part: &str| {
        let names_it = |c: &Cmd| c.argv.iter().any(|a| a == "/dev/zvol/zroot/vol");
        b.open.iter().position(|c| has(c, part) && names_it(c))
    };
    let steps = [import, on_volume("didn't appear"), on_volume("fsck_ffs")];
    assert!(!steps.contains(&None) && steps.is_sorted(), "{steps:?}");
}

/// Under a later mount: another file system's, a nullfs (whose files go into
/// it, as load mounts it all the same) or one of itself, which hides nothing.
#[test]
fn a_ufs_volume_that_a_later_mount_hid_is_said_to_come_back_empty() {
    // autorewritten
    for (source, ty, comes_back, mounts) in [
        (
            "/dev/ufs/other",
            "ufs",
            ", but without its files: another mount hid it when the dump was made, so the backup has none of them (",
            0,
        ),
        (
            "/usr",
            "nullfs",
            ", but without its files: another mount hid it when the dump was made, so the backup has none of them, and what the backup has at /vol, the other mount's files, goes into it instead (",
            1,
        ),
        ("/vol", "nullfs", ", and gets its files back", 1),
    ] {
        let mut v = with_ufs_volumes();
        let over = freebsd_mount(source, "/vol", ty);
        append(&mut v, "storage.mounts", [over]);
        let b = freebsd_plan(&v);
        let start = format!("ZFS volume zroot/vol: its UFS is made again on it{comes_back}");
        let note = note_with(&b.notes, "zroot/vol");
        assert!(note.starts_with(&start), "{source}: {note}");
        let mount = words(&b, Stage::Mount);
        let mounted = mount.matches("mount -t ufs /dev/zvol/zroot/vol ").count();
        assert_eq!(mounted, mounts, "{source}");
        let is_lost = !comes_back.contains("gets");
        assert_eq!(asks_about(&v, "zroot/vol"), is_lost, "{source}");
    }
}

/// As `newfs -L` gives it.
#[test]
fn a_ufs_volume_mounted_by_its_label_is_found() {
    // autorewritten
    let by_label = with_ufs_volumes().compact();
    let mut v = json(&by_label.replace("/dev/zvol/zroot/vol", "/dev/ufs/volufs"));
    let volume = dataset_mut(&mut v, "zroot/vol");
    set(volume, "ufs.names", vec!["/dev/ufs/volufs"]);
    let b = freebsd_plan(&v);
    assert_empty!(b.problems);
    assert_has!(
        words(&b, Stage::Mount),
        "mount -t ufs /dev/zvol/zroot/vol /mnt/bko-target/vol"
    );
    assert_lacks!(b.notes, "which the backup has on none of its disks");
    assert_lacks!(b.notes, "isn't on the layout's disks");
    assert_starts!(
        b.notes,
        "ZFS volume zroot/vol: its UFS is made again on it, and gets its files back"
    );
}

/// Its block size is set when it is made, and `zfs get -s local` doesn't list
/// it.
#[test]
fn a_zvol_is_made_with_its_block_size() {
    let mut v = corpus("proxmox9");
    let volume = dataset_mut(&mut v, VM_DISK);
    set(volume, "volblocksize", 65536u64);
    let b = built_from(&v, &[]);
    let argv = making(&b, VM_DISK);
    assert!(has_o(argv, "volblocksize=65536"), "{argv:?}");
}
