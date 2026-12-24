//! QA 22's rule as a table: whatever no backup has, load's plan asks about
//! before a restore erases it, each kind of thing setup leaves out in each
//! place it can be.  `BitLocker` and a closed LUKS container may be only
//! noted, on purpose.  The dump, setup's questions, the kept layout and the
//! plan are the real ones; the disks are made up.

use super::stored::stored;
use super::{Setup, blank, plan, plan_restorable, uncovered};
use crate::config::LeftOut;
use crate::special;
use bko_holt::fatfs::testimg::{dir, fat16, file};
use bko_holt::json::{Value, parse};
use bko_holt::load::layout::Layout;
use bko_holt::load::{self, Parsed, parse_args};
use bko_holt::probe::{geli, lvm, md, misc, zfs};
use bko_holt::sys::{FakeRunner, Sys};
use bko_holt::testutil::Tree;
use std::fs::File;
use std::os::unix::fs::FileExt;

/// Each place, a row, by each of `things`, a letter:
///
/// - `A`: the plan asks about it, and goes on once `--accept-empty` names it;
/// - `n`: it only notes that the thing comes back empty;
/// - `.`: nothing is lost with it, and the plan doesn't ask;
/// - `b`: the run backs it up;
/// - `-`: the plan leaves the disk alone, so nothing is erased;
/// - `s`: setup stops, so there is no backup to restore.
///
/// Anything else fails.
const TABLE: &str = "\
AAAAAAAAAAAAAAAAAAnn.. partition
AAAA---ssA-AAAs-- n-.- disk
AAAAAssssAAAAAsAAAnA.. md
AAAAAAAsbAAAAAAAAAnA.. md partition
AAsssssssAAAssssssns.s LV
AAAAAssssAAAAAsAAAnA.. open LUKS
AAAAAAAssAAAAAsAAAnA.. ZFS volume
AAAAAAAAbAAAAAAAAAnA.. ZFS volume's partition
ssss----bs-AsssssAsns- multipath disk
AAAAAAAAbAAAAAsAAAnAs. multipath partition
ssss----bs-AsssssAsns- dmraid disk
AAAAAAAAbAAAAAsAAAnAs. dmraid partition
--AAsssss--s--s--s-sss firmware RAID
AAAAAAAAAAAsAAAAAAAAss firmware RAID's partition
";

const MIB: usize = 1 << 20;
/// How much a thing has where it is.
const ROOM: usize = 8 * MIB;

/// X at AT in IMG.
fn put(img: &mut [u8], at: usize, x: &[u8]) {
    img[at..at + x.len()].copy_from_slice(x);
}

/// THING with zeros after it.
fn alone(thing: &[u8]) -> Vec<u8> {
    let mut img = vec![0u8; ROOM];
    put(&mut img, 0, thing);
    img
}

/// A disk with THING on its one partition, at 1 MiB.
fn parted(signature: u8, thing: &[u8]) -> Vec<u8> {
    let mut img = vec![0u8; ROOM + 2 * MIB];
    img[440] = signature;
    img[450] = 0x83;
    put(&mut img, 454, &2048u32.to_le_bytes());
    put(&mut img, 458, &16384u32.to_le_bytes());
    put(&mut img, 510, &[0x55, 0xaa]);
    put(&mut img, MIB, thing);
    img
}

fn ext4(id: u8) -> Vec<u8> {
    let mut img = vec![0u8; 4096];
    for (at, x) in [
        (0, 512u32),
        (4, 1536),
        (24, 2),
        (32, 32768),
        (40, 512),
        (76, 1),
    ] {
        put(&mut img, 1024 + at, &x.to_le_bytes());
    }
    put(&mut img, 1024 + 56, &0xef53u16.to_le_bytes());
    put(&mut img, 1024 + 88, &256u16.to_le_bytes());
    put(&mut img, 1024 + 96, &[0x42]);
    put(&mut img, 1024 + 104, &[id; 16]);
    img
}

fn hfsplus() -> Vec<u8> {
    let mut img = vec![0u8; 1536];
    put(&mut img, 1024, b"H+\x00\x04");
    img
}

/// A boot sector that says NAME.
fn boot_sector(name: [u8; 8]) -> Vec<u8> {
    let mut img = vec![0u8; 512];
    put(&mut img, 0, &[0xeb, 0x52, 0x90]);
    put(&mut img, 3, &name);
    put(&mut img, 510, &[0x55, 0xaa]);
    img
}

fn ntfs() -> Vec<u8> {
    let mut img = boot_sector(*b"NTFS    ");
    put(&mut img, 11, &512u16.to_le_bytes());
    img[13] = 8;
    put(&mut img, 0x28, &12287u64.to_le_bytes());
    put(&mut img, 0x48, &0x0123_4567_89ab_cdef_u64.to_le_bytes());
    img
}

/// A LUKS1 header, its payload at 2 MiB.
fn luks(uuid: &str) -> Vec<u8> {
    let mut img = vec![0u8; 1024];
    put(&mut img, 0, b"LUKS\xba\xbe\x00\x01aes");
    put(&mut img, 40, b"xts-plain64");
    put(&mut img, 72, b"sha256");
    put(&mut img, 104, &4096u32.to_be_bytes());
    put(&mut img, 108, &64u32.to_be_bytes());
    put(&mut img, 168, uuid.as_bytes());
    put(&mut img, 208, &0x00ac_71f3u32.to_be_bytes());
    img
}

fn bcache() -> Vec<u8> {
    const MAGIC: u128 = 0xc685_73f6_4e1a_45ca_8265_f57f_48ba_6d81;
    let mut img = vec![0u8; 8192];
    put(&mut img, 4096 + 8, &8u64.to_le_bytes());
    put(&mut img, 4096 + 16, &1u64.to_le_bytes());
    put(&mut img, 4096 + 24, &MAGIC.to_be_bytes());
    put(&mut img, 4096 + 40, &[0xcc; 16]);
    img
}

/// The member in the place ROLE of the mirror ID.
fn member(id: u8, role: u16) -> Vec<u8> {
    let mut img = md::sample::v1(ROOM, 4096, "deb13:0", 1, u32::from(role), role);
    put(&mut img, 4096 + 16, &[id; 16]);
    img
}

/// The one device of the ZFS pool NAME, in STATE.
fn pool(name: &str, guid: u64, state: u8) -> Vec<u8> {
    let label = format!(
        r#"{{"version": 5000, "name": "{name}", "state": {state}, "txg": 9, "pool_guid": {guid}, "top_guid": {guid}5, "guid": {guid}5,
            "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": {guid}5, "path": "/dev/sdb1", "ashift": 12}}}}"#
    );
    zfs::pack::vdev(ROOM, &parse(&label).unwrap())
}

const LINEAR: &str = "type = \"striped\"\nstripe_count = 1\nstripes = [ \"pv0\", 0 ]";
const MIRROR: &str = "type = \"raid1\"\ndevice_count = 1\nraids = [ \"m0\", \"i0\" ]";

/// The one physical volume of the volume group NAME, whose one volume, root,
/// is SEGMENT; its UUIDs begin with ID.
fn group(name: &str, id: &str, segment: &str) -> Vec<u8> {
    let text = format!(
        r#"{name} {{
id = "{id}-aaaa-bbbb-cccc-dddd-eeee-group0"
seqno = 1
format = "lvm2"
status = ["RESIZEABLE", "READ", "WRITE"]
extent_size = 2048
physical_volumes {{
pv0 {{
id = "{id}-aaaa-bbbb-cccc-dddd-eeee-ffffff"
device = "/dev/sdb1"
status = ["ALLOCATABLE"]
dev_size = 16384
pe_start = 2048
pe_count = 7
}}
}}
logical_volumes {{
root {{
id = "{id}-aaaa-bbbb-cccc-dddd-eeee-volume"
status = ["READ", "WRITE", "VISIBLE"]
segment_count = 1
segment1 {{
start_extent = 0
extent_count = 6
{segment}
}}
}}
}}
}}
"#
    );
    let mut img = lvm::sample::pv_with(512, 1 << 20, &text);
    put(&mut img, 512 + 32, id.as_bytes());
    put(&mut img, 512 + 64, &(ROOM as u64).to_le_bytes());
    img
}

/// What the plan may do about a thing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Is {
    /// Ask.
    Lost,
    /// Note it, or ask.
    Closed,
    /// Say nothing: it holds nothing.
    Empty,
}

/// What the system does with a thing.
#[derive(Clone, Copy)]
enum Used {
    Not,
    /// fstab mounts it: the type and the options.
    Fstab(&'static str, &'static str),
    /// It is mounted: the type.
    Mounted(&'static str),
}

struct Thing {
    name: &'static str,
    img: Vec<u8>,
    is: Is,
    used: Used,
    /// What the questions call it, where that isn't its device.
    called: &'static str,
}

fn things() -> Vec<Thing> {
    let thing = |name, img, is| Thing {
        name,
        img,
        is,
        used: Used::Not,
        called: "",
    };
    let lost = |name, img| thing(name, img, Is::Lost);
    let used = |name, img, used| Thing {
        used,
        ..lost(name, img)
    };
    let docs = dir("DOCS", vec![file("a.txt", "a")]);
    vec![
        lost("ext4", ext4(0x33)),
        used("ext4, nofail", ext4(0x33), Used::Fstab("ext4", "nofail")),
        lost("vfat", fat16(12288, 7, "STICK", &[docs])),
        lost("ntfs", ntfs()),
        lost("hfsplus", hfsplus()),
        used(
            "hfsplus, nofail",
            hfsplus(),
            Used::Fstab("hfsplus", "nofail"),
        ),
        used(
            "hfsplus, noauto",
            hfsplus(),
            Used::Fstab("hfsplus", "noauto"),
        ),
        used(
            "hfsplus, defaults",
            hfsplus(),
            Used::Fstab("hfsplus", "defaults"),
        ),
        used("hfsplus, mounted", hfsplus(), Used::Mounted("hfsplus")),
        lost("md member", member(0x77, 0)),
        lost("pool", pool("old", 901, 1)),
        lost("destroyed pool", pool("old", 901, 2)),
        Thing {
            called: "vg9/root",
            ..lost("group", group("vg9", "Hc7n2n", LINEAR))
        },
        lost("mirrored group", group("vg9", "Hc7n2n", MIRROR)),
        lost("GELI", geli::sample::guest(ROOM)),
        lost("verity", misc::sample::verity_hash()),
        lost("bcache", bcache()),
        lost("a disk's image", parted(9, &[])[..MIB].to_vec()),
        thing(
            "LUKS",
            luks("77777777-7777-4777-8777-777777777777"),
            Is::Closed,
        ),
        thing("BitLocker", boot_sector(*b"-FVE-FS-"), Is::Closed),
        thing("swap", misc::sample::swap(256, "swp"), Is::Empty),
        thing("zeros", Vec::new(), Is::Empty),
    ]
}

/// The name of NAME's one partition.
fn part(name: &str) -> String {
    let p = if name.ends_with(|c: char| c.is_ascii_digit()) {
        "p"
    } else {
        ""
    };
    format!("{name}{p}1")
}

/// A major:minor for NAME.
fn devno(name: &str) -> String {
    let minor = name
        .bytes()
        .fold(0u32, |n, b| (n * 31 + u32::from(b)) % 99991);
    format!("8:{minor}")
}

/// IMG as block device NAME, its zeros a hole: the table makes thousands.
fn node(t: &Tree, name: &str, img: &[u8]) {
    let f = File::create(t.p(&format!("/dev/{name}"))).unwrap();
    f.set_len(img.len() as u64).unwrap();
    for (n, block) in img.chunks(4096).enumerate() {
        if *block != [0u8; 4096][..block.len()] {
            f.write_all_at(block, n as u64 * 4096).unwrap();
        }
    }
}

/// Block device NAME on ON, holding IMG; its table's partition too, when
/// the kernel shows it.
fn device(t: &Tree, name: &str, on: &[&str], img: &[u8], shown: bool) {
    let size = format!("{}\n", img.len() / 512);
    t.disk(name, &devno(name), &[], 512)
        .file(&format!("/sys/block/{name}/size"), size);
    node(t, name, img);
    if shown {
        let p = part(name);
        t.partition(name, &p, &devno(&p), 1, 2048, 16384, &[]);
        node(t, &p, &img[MIB..MIB + ROOM]);
    }
    for x in on {
        let at = x
            .strip_suffix('1')
            .map_or(String::new(), |disk| format!("{disk}/"));
        t.file(&format!("/sys/block/{name}/slaves/{x}"), "");
        t.file(&format!("/sys/block/{at}{x}/holders/{name}"), "");
    }
}

/// Mapping NAME, CALLED, of UUID, over ON.
fn mapping(t: &Tree, name: &str, called: &str, uuid: &str, on: &[&str], img: &[u8]) {
    device(t, name, on, img, false);
    t.file(&format!("/sys/block/{name}/dm/name"), format!("{called}\n"))
        .file(&format!("/sys/block/{name}/dm/uuid"), format!("{uuid}\n"))
        .symlink(&format!("/dev/mapper/{called}"), &format!("../{name}"));
}

/// The mapping of UUID that both disks are paths of, or a mirror's halves.
fn both(t: &Tree, uuid: &str, thing: &[u8]) {
    mapping(t, "dm-0", "both", uuid, &["sdb", "sdc"], &alone(thing));
}

/// `both`, with a partition, which the kernel shows on the mapping alone.
fn both_parted(t: &Tree, uuid: &str, thing: &[u8]) {
    mapping(t, "dm-0", "both", uuid, &["sdb", "sdc"], &parted(2, thing));
    mapping(
        t,
        "dm-1",
        "both1",
        &format!("part1-{uuid}"),
        &["dm-0"],
        &alone(thing),
    );
}

/// Mirror NAME over ON.
fn mirror(t: &Tree, name: &str, on: [&str; 2], metadata: &str, img: &[u8], shown: bool) {
    device(t, name, &on, img, shown);
    let md = format!("/sys/block/{name}/md");
    t.file(&format!("{md}/level"), "raid1\n")
        .file(&format!("{md}/raid_disks"), "2\n")
        .file(&format!("{md}/metadata_version"), format!("{metadata}\n"))
        .file(&format!("{md}/array_state"), "clean\n")
        .file(&format!("{md}/dev-{}/slot", on[0]), "0\n")
        .file(&format!("{md}/dev-{}/slot", on[1]), "1\n");
}

/// A mirror the machine's firmware set up over both disks.
fn firmware(t: &Tree, img: &[u8], shown: bool) {
    device(t, "md127", &["sdb", "sdc"], &[], false);
    t.file("/sys/block/md127/md/metadata_version", "external:imsm\n")
        .file("/sys/block/md127/md/array_state", "inactive\n");
    mirror(t, "md126", ["sdb", "sdc"], "external:/md127/0", img, shown);
}

/// The ZFS volume tank/vm.
fn volume(t: &Tree, img: &[u8], shown: bool) {
    device(t, "zd0", &[], img, shown);
    t.symlink("/dev/zvol/tank/vm", "../../zd0").file(
        &format!("/run/udev/data/b{}", devno("zd0")),
        "S:zvol/tank/vm\n",
    );
}

/// What the kernel shows of the partition of the disks a thing is on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shows {
    /// They have none.
    None,
    Hidden,
    Shown,
}

struct Place {
    name: &'static str,
    /// The device a thing is on, then what else the plan may call it.
    devs: &'static [&'static str],
    shows: Shows,
    /// What the disks hold, sdb and sdc.
    disks: fn(&[u8]) -> Vec<Vec<u8>>,
    /// What the system has open on them.
    open: fn(&Tree, &[u8]),
}

#[allow(clippy::too_many_lines, reason = "place after place")]
fn places() -> Vec<Place> {
    const VAULT: &str = "55555555-5555-4555-8555-555555555555";
    let array = |_: &[u8]| vec![parted(2, &member(5, 0)), parted(3, &member(5, 1))];
    let tank = |_: &[u8]| vec![parted(2, &pool("tank", 900, 0))];
    let twice = |x: &[u8]| vec![alone(x), alone(x)];
    let twice_parted = |x: &[u8]| vec![parted(2, x), parted(2, x)];
    vec![
        Place {
            name: "partition",
            devs: &["sdb1"],
            shows: Shows::Shown,
            disks: |x| vec![parted(2, x)],
            open: |_, _| {},
        },
        Place {
            name: "disk",
            devs: &["sdb"],
            shows: Shows::None,
            disks: |x| vec![alone(x)],
            open: |_, _| {},
        },
        Place {
            name: "md",
            devs: &["md0"],
            shows: Shows::Shown,
            disks: array,
            open: |t, x| mirror(t, "md0", ["sdb1", "sdc1"], "1.2", &alone(x), false),
        },
        Place {
            name: "md partition",
            devs: &["md0p1"],
            shows: Shows::Shown,
            disks: array,
            open: |t, x| mirror(t, "md0", ["sdb1", "sdc1"], "1.2", &parted(4, x), true),
        },
        Place {
            name: "LV",
            devs: &["dm-0", "vg0/root"],
            shows: Shows::Shown,
            disks: |_| vec![parted(2, &group("vg0", "Hc7n2m", LINEAR))],
            open: |t, x| {
                let uuid = "LVM-Hc7n2maaaabbbbccccddddeeeegroup0Hc7n2maaaabbbbccccddddeeeevolume";
                mapping(t, "dm-0", "vg0-root", uuid, &["sdb1"], &alone(x));
            },
        },
        Place {
            name: "open LUKS",
            devs: &["dm-0"],
            shows: Shows::Shown,
            disks: |_| vec![parted(2, &luks(VAULT))],
            open: |t, x| {
                let uuid = format!("CRYPT-LUKS1-{}-vault", VAULT.replace('-', ""));
                mapping(t, "dm-0", "vault", &uuid, &["sdb1"], &alone(x));
            },
        },
        Place {
            name: "ZFS volume",
            devs: &["zd0", "tank/vm"],
            shows: Shows::Shown,
            disks: tank,
            open: |t, x| volume(t, &alone(x), false),
        },
        Place {
            name: "ZFS volume's partition",
            devs: &["zd0p1", "tank/vm"],
            shows: Shows::Shown,
            disks: tank,
            open: |t, x| volume(t, &parted(4, x), true),
        },
        Place {
            name: "multipath disk",
            devs: &["dm-0", "sdb", "sdc"],
            shows: Shows::None,
            disks: twice,
            open: |t, x| both(t, "mpath-3600", x),
        },
        Place {
            name: "multipath partition",
            devs: &["dm-1"],
            shows: Shows::Hidden,
            disks: twice_parted,
            open: |t, x| both_parted(t, "mpath-3600", x),
        },
        Place {
            name: "dmraid disk",
            devs: &["dm-0", "sdb", "sdc"],
            shows: Shows::None,
            disks: twice,
            open: |t, x| both(t, "DMRAID-nvidia_a", x),
        },
        Place {
            name: "dmraid partition",
            devs: &["dm-1"],
            shows: Shows::Hidden,
            disks: twice_parted,
            open: |t, x| both_parted(t, "DMRAID-nvidia_a", x),
        },
        Place {
            name: "firmware RAID",
            devs: &["md126", "sdb", "sdc"],
            shows: Shows::None,
            disks: twice,
            open: |t, x| firmware(t, &alone(x), false),
        },
        Place {
            name: "firmware RAID's partition",
            devs: &["md126p1", "sdb", "sdc"],
            shows: Shows::Hidden,
            disks: twice_parted,
            open: |t, x| firmware(t, &parted(2, x), true),
        },
    ]
}

/// The machine's own disk: / on its one partition.
fn system() -> Vec<u8> {
    parted(1, &ext4(0x11))
}

/// What ZFS says of the pool tank.
fn tank() -> FakeRunner {
    const LIST: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies,com.sun:auto-snapshot";
    FakeRunner::default()
        .with("zpool list -H -o name", "tank\n")
        .with(
            "zpool get -H -p -o property,value,source all tank",
            "size\t8388608\t-\nguid\t900\t-\nashift\t12\tlocal\n",
        )
        .with(
            "zpool status -j --json-int -P tank",
            r#"{"pools": {"tank": {"name": "tank", "state": "ONLINE", "vdevs": {"tank": {"name": "tank", "vdev_type": "root",
                "vdevs": {"/dev/sdb1": {"name": "/dev/sdb1", "vdev_type": "disk", "path": "/dev/sdb1"}}}}}}}"#,
        )
        .with(
            LIST,
            "tank\tfilesystem\t9\t9\t96\t/tank\ton\tyes\toff\t-\tnone\tnone\t-\t-\toff\t131072\t-\t-\toff\ton\tlegacy\tnone\toff\tsensitive\ton\ton\t1\t-\n\
             tank/vm\tvolume\t9\t9\t9\t-\t-\t-\toff\t-\tnone\tnone\t-\t-\toff\t-\t8388608\t16384\t-\t-\t-\t-\t-\t-\t-\t-\t1\t-\n",
        )
        .with(
            "zfs get -H -p -t filesystem,volume -s local,received -o name,property,value,source all",
            "tank\tmountpoint\t/tank\tlocal\ntank/vm\tvolsize\t8388608\tlocal\n",
        )
}

/// The dump of the machine, with DISKS too, a thing in its place.
fn dump(disks: &[Vec<u8>], what: Option<(&Place, &Thing)>) -> Value {
    let t = Tree::new("left-out-table");
    t.debian13();
    device(&t, "sda", &[], &system(), true);
    let mut mounts = format!("22 1 {} / / rw - ext4 /dev/sda1 rw\n", devno("sda1"));
    let mut fstab = "/dev/sda1 / ext4 defaults 0 1\n".to_string();
    let mut runner = FakeRunner::default();
    if let Some((place, thing)) = what {
        for (name, img) in ["sdb", "sdc"].iter().zip(disks) {
            device(&t, name, &[], img, place.shows == Shows::Shown);
        }
        (place.open)(&t, &thing.img);
        let dev = place.devs[0];
        match thing.used {
            Used::Not => {}
            Used::Fstab(ty, options) => {
                fstab = format!("{fstab}/dev/{dev} /old {ty} {options} 0 0\n");
            }
            Used::Mounted(ty) => {
                let n = devno(dev);
                mounts = format!("{mounts}23 22 {n} / /old rw - {ty} /dev/{dev} rw\n");
            }
        }
        if dev.starts_with("zd0") {
            mounts += "24 22 0:60 / /tank rw - zfs tank rw,xattr\n";
            runner = tank();
        }
    }
    t.file("/proc/self/mountinfo", mounts)
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
        .file("/etc/fstab", fstab);
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let os = bko_holt::osrel::read(&sys);
    let l = bko_holt::report::build(&sys, os.as_ref(), "2026-12-24T00:00:00Z");
    blank::marked(l, &mut |dev| blank::zeros(&t.p(dev)))
}

/// What load's plan says.
struct Said {
    /// The devices it asks about.
    asks: Vec<String>,
    problems: Vec<String>,
    notes: Vec<String>,
}

/// The plan of KEPT onto the machine's own disk and DISKS, all erased, their
/// partitions SHOWN on the rescue system.
fn restore(kept: &Value, disks: &[Vec<u8>], shown: bool, accept: &[String]) -> Said {
    let questions = "only_copy fs_unrecognised lv_unread zfs_not_imported zfs_stale_pool";
    let t = Tree::new("left-out-table-here");
    t.debian13()
        .file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    device(&t, "vda", &[], &system(), true);
    for (name, img) in ["vdb", "vdc"].iter().zip(disks) {
        device(&t, name, &[], img, shown);
    }
    let mut args = vec!["layout.json".to_string()];
    for n in &["a", "b", "c"][..=disks.len()] {
        args.extend(["--map".into(), format!("sd{n}=vd{n}")]);
        args.extend(["--erase".into(), format!("/dev/vd{n}")]);
    }
    for dev in accept {
        args.extend(["--accept-empty".into(), dev.clone()]);
    }
    let Ok(Parsed::Run(o)) = parse_args(&args) else {
        panic!("{args:?}");
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = load::plan::check(&Layout::from_json(kept.clone()).unwrap(), &o, &sys);
    let mut said = Said {
        asks: Vec::new(),
        problems: Vec::new(),
        notes: p.notes.iter().map(|n| n.text.clone()).collect(),
    };
    for x in &p.problems {
        let code = x.code.as_str();
        match x.str_field("dev").or_else(|| x.str_field("lv")) {
            Some(dev) if questions.split(' ').any(|q| q == code) => said.asks.push(dev.into()),
            _ if code == "tool_missing" => {}
            _ => said.problems.push(x.text.clone()),
        }
    }
    said
}

/// What setup and the plan say of the made-up machine alone.
struct Known {
    setup: Vec<String>,
    plan: Vec<String>,
}

fn known() -> Known {
    let l = dump(&[], None);
    let setup = Setup {
        left_out: &[],
        target_uuid: None,
    };
    Known {
        setup: stops(&l, &setup),
        plan: restore(&stored(&l, &setup), &[], true, &[]).problems,
    }
}

/// Why setup stops, a line each.
fn stops(l: &Value, setup: &Setup<'_>) -> Vec<String> {
    let stop = plan_restorable(l, setup).err();
    stop.map_or(Vec::new(), |s| s.text.lines().map(str::to_string).collect())
}

/// SAID without what is KNOWN.
fn new<'a>(said: &'a [String], known: &[String]) -> Vec<&'a String> {
    said.iter().filter(|x| !known.contains(x)).collect()
}

/// THING's letter in PLACE, or what is wrong.
fn cell(place: &Place, thing: &Thing, known: &Known) -> Result<char, String> {
    let disks = (place.disks)(&thing.img);
    let l = dump(&disks, Some((place, thing)));
    if special::refused(&l, &special::Live::default()).is_some() {
        return Ok('s');
    }
    // Every question of setup answered with "leave it out".
    let mut left_out: Vec<LeftOut> = Vec::new();
    loop {
        let setup = Setup {
            left_out: &left_out,
            target_uuid: None,
        };
        let Some(i) = uncovered(&l, &setup).unwrap().into_iter().next() else {
            break;
        };
        if left_out.iter().any(|x| x.id == i.id) {
            return Err(format!("setup asks about {:?} again", i.id));
        }
        left_out.push(LeftOut {
            id: i.id,
            path: i.path,
        });
    }
    let setup = Setup {
        left_out: &left_out,
        target_uuid: None,
    };
    if !new(&stops(&l, &setup), &known.setup).is_empty() {
        return Ok('s');
    }
    let run = plan(&l, &setup).map_err(|stop| format!("no run: {}", stop.text))?;
    if run.entries.iter().any(|e| e.path == "/old") {
        return Ok('b');
    }
    let kept = stored(&l, &setup);
    let first = letter(place, thing, &disks, &kept, false, known)?;
    // (Something open on the rescue system may hide the disks' partitions.)
    if place.shows != Shows::None {
        let other = letter(place, thing, &disks, &kept, true, known)?;
        if other != first {
            return Err(format!("{first}, but {other} with the partitions shown"));
        }
    }
    Ok(first)
}

/// `cell`'s letter for the plan of KEPT.
fn letter(
    place: &Place,
    thing: &Thing,
    disks: &[Vec<u8>],
    kept: &Value,
    shown: bool,
    known: &Known,
) -> Result<char, String> {
    let said = restore(kept, disks, shown, &[]);
    let problems = new(&said.problems, &known.plan);
    if !said.asks.is_empty() {
        let its = |dev: &String| place.devs.contains(&dev.as_str()) || dev == thing.called;
        if thing.is == Is::Empty || !said.asks.iter().all(its) {
            return Err(format!("it asks about {:?}", said.asks));
        }
        let after = restore(kept, disks, shown, &said.asks);
        let problems = new(&after.problems, &known.plan);
        if !after.asks.is_empty() || !problems.is_empty() {
            return Err(format!("after a yes: {:?} {problems:?}", after.asks));
        }
        return Ok('A');
    }
    let idle = |x: &&String| x.starts_with("--erase /dev/vd");
    if problems.len() == disks.len() && problems.iter().all(idle) {
        return Ok('-');
    }
    // (Each disk's target has a note too.)
    let noted = |n: &String| !n.contains(" -> /dev/") && place.devs.iter().any(|d| n.contains(d));
    match thing.is {
        Is::Empty if problems.is_empty() => Ok('.'),
        Is::Closed if problems.is_empty() && said.notes.iter().any(noted) => Ok('n'),
        _ => Err(format!(
            "no question; problems {problems:?}, notes {:?}",
            said.notes
        )),
    }
}

/// PLACE's row of the table, and what is wrong in it.
fn row(place: &Place, things: &[Thing], known: &Known) -> (String, Vec<String>) {
    let (mut row, mut wrong) = (String::new(), Vec::new());
    for thing in things {
        // (That is just a disk with a partition.)
        if thing.name == "a disk's image" && place.name == "disk" {
            row.push(' ');
            continue;
        }
        row.push(cell(place, thing, known).unwrap_or_else(|why| {
            wrong.push(format!("{}, {}: {why}", place.name, thing.name));
            '?'
        }));
    }
    (format!("{row} {}\n", place.name), wrong)
}

#[test]
fn whatever_a_restore_erases_is_asked_about() {
    let (places, things, known) = (places(), things(), known());
    let (things, known) = (&things, &known);
    let rows: Vec<(String, Vec<String>)> = std::thread::scope(|s| {
        let run = |p| s.spawn(move || row(p, things, known));
        let running: Vec<_> = places.iter().map(run).collect();
        running.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let table: String = rows.iter().map(|(row, _)| row.as_str()).collect();
    let wrong: Vec<&String> = rows.iter().flat_map(|(_, wrong)| wrong).collect();
    assert!(wrong.is_empty(), "{wrong:#?}\n{table}");
    assert_eq!(table, TABLE, "\n{table}");
}
