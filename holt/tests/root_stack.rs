//! Root-only end-to-end tests that build real storage stacks with the
//! system's own tools and check the dump against those tools.  They change
//! the running system (loop devices, md arrays, dm devices, a ZFS pool), so
//! they're #[ignore]d: GateTest2's gate:holt-root runs them, as root in a
//! throwaway guest (testvm/test2/gate/holt-root.sh).  By hand: a
//! `vm-run --snapshot --memory 3072` of testvm's debian13-zfs (debian13 has
//! no ZFS).  Build on the host (`cargo test --release --no-run --test
//! root_stack`), copy both the test binary (`target/release/deps/root_stack`-*)
//! and target/release/bko-holt into the guest (`BKO_HOLT_BIN` points at the
//! copy; without it the tests look for the build host's path), and run:
//!
//!     BKO_HOLT_NEED_ROOT=1 BKO_HOLT_BIN=/root/bko-holt ./root_stack-* --ignored --test-threads 1
//!
//! (Without `BKO_HOLT_NEED_ROOT`, a run that isn't root's skips them.)
//! Needs mdadm, cryptsetup, lvm2, xfsprogs, dosfstools (the ESP) and, for
//! the ZFS test, zfsutils-linux.  Everything they create is torn down again,
//! also on failure.

use bko_holt::json::{self, Value};
use std::path::PathBuf;
use std::process::Command;

#[path = "common/skip.rs"]
mod skip;

const PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

fn sh(script: &str) -> String {
    let out = Command::new("/bin/sh")
        .arg("-ec")
        .arg(script)
        .env("PATH", PATH)
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "script failed:\n{script}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn sh_quiet(script: &str) {
    let _ = Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .env("PATH", PATH)
        .output();
}

fn exe() -> String {
    std::env::var("BKO_HOLT_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string())
}

fn dump() -> Value {
    let out = Command::new(exe()).arg("dump").output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    json::parse(&String::from_utf8(out.stdout).unwrap()).unwrap()
}

fn as_root() -> bool {
    if bko_holt::sys::euid() != 0 {
        skip::skip_unless(skip::NEED_ROOT, "not root");
        return false;
    }
    true
}

/// Every device in the dump, flattened, by kernel name.
fn device<'a>(v: &'a Value, name: &str) -> &'a Value {
    for sec in [
        "disks",
        "md_arrays",
        "dm_devices",
        "loop_devices",
        "other_devices",
    ] {
        for d in v
            .at(&["storage", sec])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if d.get("name").and_then(Value::as_str) == Some(name) {
                return d;
            }
            for p in d
                .get("partitions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if p.get("name").and_then(Value::as_str) == Some(name) {
                    return p;
                }
            }
        }
    }
    panic!("{name} not in the dump")
}

fn kname(path: &str) -> String {
    std::fs::canonicalize(path)
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn st<'a>(v: &'a Value, p: &[&str]) -> &'a str {
    v.at(p)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no string at {p:?} in {}", v.compact()))
}

struct Cleanup(String);
impl Drop for Cleanup {
    fn drop(&mut self) {
        sh_quiet(&self.0);
    }
}

#[test]
#[ignore = "root only: loop devices, md, LUKS, LVM, ext4 and XFS"]
fn md_luks_lvm_stack() {
    if !as_root() {
        return;
    }
    let dir = PathBuf::from(format!("/var/tmp/bko-holt-stack-{}", std::process::id()));
    let d = dir.display();
    let _cleanup = Cleanup(format!(
        "umount /mnt/bkold-ext4 /mnt/bkold-xfs; vgchange -an bkold-vg; cryptsetup close bkoldcrypt; \
         mdadm --stop /dev/md/bkold; for l in $(losetup -j {d}/a -O NAME -n) $(losetup -j {d}/b -O NAME -n); do losetup -d $l; done; \
         rm -rf {d} /mnt/bkold-ext4 /mnt/bkold-xfs"
    ));
    let (la, lb) = {
        let s = sh(&format!(
            "mkdir -p {d}; truncate -s 1G {d}/a {d}/b; \
             la=$(losetup --find --show --partscan {d}/a); lb=$(losetup --find --show --partscan {d}/b); \
             for l in $la $lb; do sfdisk -q $l >/dev/null <<EOF\nlabel: gpt\nsize=64M, type=uefi, name=esp\ntype=raid, name=bkoraid\nEOF\ndone; \
             udevadm settle; echo $la $lb"
        ));
        let mut w = s.split_whitespace().map(str::to_string);
        (w.next().unwrap(), w.next().unwrap())
    };
    sh(&format!(
        "mdadm --create /dev/md/bkold --run --quiet --level=1 --raid-devices=2 --metadata=1.2 --homehost=bkotest {la}p2 {lb}p2; \
         udevadm settle; printf testkey > {d}/key; \
         cryptsetup luksFormat -q --type luks2 --pbkdf pbkdf2 --pbkdf-force-iterations 1000 --label bkoldcrypt --sector-size 4096 --key-file {d}/key /dev/md/bkold; \
         cryptsetup open --key-file {d}/key /dev/md/bkold bkoldcrypt; \
         pvcreate -q /dev/mapper/bkoldcrypt; vgcreate -q -s 8M bkold-vg /dev/mapper/bkoldcrypt; \
         lvcreate -q -y -n ext-4 -L 200M bkold-vg; lvcreate -q -y -n xfs -L 400M -i 1 bkold-vg; \
         mkfs.fat -F 32 -n ESPA {la}p1 >/dev/null; \
         mkfs.ext4 -q -L bkoldext /dev/bkold-vg/ext-4; mkfs.xfs -q -L bkoldxfs /dev/bkold-vg/xfs; \
         mkdir -p /mnt/bkold-ext4 /mnt/bkold-xfs; mount /dev/bkold-vg/ext-4 /mnt/bkold-ext4; mount LABEL=bkoldxfs /mnt/bkold-xfs; udevadm settle"
    ));
    let v = dump();
    let md = kname("/dev/md/bkold");
    let crypt = kname("/dev/mapper/bkoldcrypt");
    let ext = kname("/dev/bkold-vg/ext-4");
    let xfs = kname("/dev/bkold-vg/xfs");
    let la_name = la.trim_start_matches("/dev/");
    // Partition table and the ESP on the loop device.
    let loopdev = device(&v, la_name);
    assert_eq!(st(loopdev, &["partition_table", "type"]), "gpt");
    let p1 = device(&v, &format!("{la_name}p1"));
    assert_eq!(st(p1, &["partlabel"]), "esp");
    assert_eq!(st(p1, &["content", "type"]), "vfat");
    assert_eq!(st(p1, &["content", "label"]), "ESPA");
    // md: superblock and sysfs agree with mdadm.
    let detail = sh("mdadm --detail --export /dev/md/bkold");
    let get = |k: &str| {
        detail
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .to_string()
    };
    let m = device(&v, &md);
    assert_eq!(st(m, &["md", "level"]), "raid1");
    assert_eq!(st(m, &["md", "uuid"]), get("MD_UUID"));
    let member = device(&v, &format!("{la_name}p2"));
    assert_eq!(st(member, &["content", "type"]), "linux_raid_member");
    assert_eq!(st(member, &["content", "mdadm_uuid"]), get("MD_UUID"));
    assert_eq!(st(member, &["content", "label"]), "bkotest:bkold");
    assert_eq!(st(member, &["content", "version"]), "1.2");
    // LUKS2 on md.
    assert_eq!(st(m, &["content", "type"]), "crypto_LUKS");
    assert_eq!(st(m, &["content", "label"]), "bkoldcrypt");
    assert_eq!(
        m.at(&["content", "segments", "0", "sector_size"])
            .and_then(Value::as_u64),
        Some(4096)
    );
    let luks_uuid = sh("cryptsetup luksUUID /dev/md/bkold");
    assert_eq!(st(m, &["content", "uuid"]), luks_uuid);
    let c = device(&v, &crypt);
    assert_eq!(st(c, &["dm", "target"]), "crypt");
    assert_eq!(st(c, &["dm", "luks_uuid"]), luks_uuid);
    // LVM, checked against lvs/vgs.
    assert_eq!(st(c, &["content", "type"]), "LVM2_member");
    let vg = v
        .at(&["storage", "lvm", "volume_groups"])
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|g| g.get("name").and_then(Value::as_str) == Some("bkold-vg"))
        .unwrap();
    assert_eq!(st(vg, &["id"]), sh("vgs --noheadings -o vg_uuid bkold-vg"));
    assert_eq!(
        vg.get("extent_size_bytes").and_then(Value::as_u64),
        Some(8 << 20)
    );
    assert_eq!(st(vg, &["physical_volumes", "0", "device"]), crypt);
    for lv in vg.get("logical_volumes").and_then(Value::as_array).unwrap() {
        let name = st(lv, &["name"]);
        let size: u64 = sh(&format!(
            "lvs --noheadings --units b --nosuffix -o lv_size bkold-vg/{name}"
        ))
        .parse()
        .unwrap();
        assert_eq!(
            lv.get("size_bytes").and_then(Value::as_u64),
            Some(size),
            "{name}"
        );
        assert_eq!(
            st(lv, &["id"]),
            sh(&format!("lvs --noheadings -o lv_uuid bkold-vg/{name}"))
        );
        let dev = st(lv, &["active_device"]);
        assert_eq!(
            dev,
            if name == "xfs" {
                xfs.as_str()
            } else {
                ext.as_str()
            }
        );
    }
    let e = device(&v, &ext);
    assert_eq!(st(e, &["dm", "vg"]), "bkold-vg");
    assert_eq!(st(e, &["dm", "lv"]), "ext-4");
    assert_eq!(st(e, &["content", "label"]), "bkoldext");
    assert_eq!(
        e.get("mounted_at"),
        Some(&Value::from(vec!["/mnt/bkold-ext4"]))
    );
    let x = device(&v, &xfs);
    assert_eq!(st(x, &["content", "type"]), "xfs");
    assert_eq!(
        x.get("mounted_at"),
        Some(&Value::from(vec!["/mnt/bkold-xfs"]))
    );
    let warnings = v.get("warnings").and_then(Value::as_array).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// `dump --disk` of a Sculpt disk while its GENODE partition is mounted, so
/// that the kernel keeps the whole disk's page cache: what is written to the
/// ESP never gets there.  Each dump has the ESP as it is, synced or not;
/// with no blockdev it has what was synced, and says so.  And a disk of
/// 16 KiB blocks, which takes no direct read of 4 KiB, is read all the same.
/// Mounts only in a namespace of its own.
#[test]
#[ignore = "root only: loop devices, one with partitions"]
fn offline_dump_past_the_disks_cache() {
    if !as_root() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("bko-holt-sculpt-{}", std::process::id()));
    let d = dir.display();
    let _cleanup = Cleanup(format!(
        "for l in $(losetup -j {d}/a -O NAME -n); do losetup -d $l; done; rm -rf {d}"
    ));
    let l = sh(&format!(
        "mkdir -p {d}/genode {d}/esp; truncate -s 64M {d}/a; l=$(losetup --find --show --partscan {d}/a); \
         sfdisk -q $l >/dev/null <<EOF\nlabel: gpt\nsize=16M, type=uefi, name=GRUB2\ntype=linux, name=\"GENODE*\"\nEOF\n\
         udevadm settle; mkfs.fat ${{l}}p1 >/dev/null; mkfs.ext2 -q ${{l}}p2; udevadm settle; echo $l"
    ));
    let dump = format!("{} dump --disk {l}", exe());
    sh(&format!(
        "unshare -m sh -ec 'mount {l}p2 {d}/genode; mount {l}p1 {d}/esp; cd {d}/esp; mkdir -p boot/grub EFI/BOOT; \
         echo first >boot/grub/grub.cfg; sync -f .; {dump} >{d}/1; \
         echo second >boot/grub/grub.cfg; echo MZ >EFI/BOOT/BOOTX64.EFI; {dump} >{d}/2; \
         mount --bind /dev/null $(command -v blockdev); \
         echo third >boot/grub/grub.cfg; sync -f .; {dump} >{d}/3'"
    ));
    let mut dumps = vec![
        ("1", "first", "[]", &l),
        ("2", "second", "[\"uefi\"]", &l),
        ("3", "third", "[\"uefi\"]", &l),
    ];
    let big = sh(&format!(
        "losetup --find --show --sector-size 16384 {d}/a || true"
    ));
    if big.is_empty() {
        eprintln!("SKIP: no loop device of 16 KiB blocks here");
    } else {
        sh(&format!("{} dump --disk {big} >{d}/4", exe()));
        dumps.push(("4", "third", "[\"uefi\"]", &big));
    }
    for (n, cfg, boots, disk) in dumps {
        let v = json::parse(&std::fs::read_to_string(dir.join(n)).unwrap()).unwrap();
        let esp = device(&v, &format!("{}p1", disk.trim_start_matches("/dev/")));
        let image: Vec<u8> = esp
            .get_arr("esp_image")
            .unwrap()
            .iter()
            .flat_map(|c| bko_holt::bytes::unbase64(st(c, &["b64"])).unwrap())
            .collect();
        let has = |t: &str| image.windows(t.len()).any(|w| w == t.as_bytes());
        for text in ["first", "second", "third"] {
            assert_eq!(has(&format!("{text}\n")), text == cfg, "dump {n}: {text}");
        }
        let found = v.at(&["firmware", "boots"]).unwrap().compact();
        assert_eq!(found, boots, "dump {n}");
        let said = v.get("warnings").unwrap().compact();
        if n == "3" {
            assert!(said.starts_with("[\"blockdev isn't installed, "), "{said}");
        } else {
            assert_eq!(said, "[]", "dump {n}");
        }
    }
}

#[test]
#[ignore = "root only: loop devices and a ZFS pool"]
fn zfs_mirror_pool() {
    if !as_root() {
        return;
    }
    if !std::path::Path::new("/usr/sbin/zpool").exists() {
        skip::skip_unless(skip::NEED_ROOT, "no /usr/sbin/zpool (zfsutils-linux)");
        return;
    }
    let dir = PathBuf::from(format!("/var/tmp/bko-holt-zfs-{}", std::process::id()));
    let d = dir.display();
    let pool = format!("bkold{}", std::process::id());
    let _cleanup = Cleanup(format!(
        "zpool destroy -f {pool}; for l in $(losetup -j {d}/a -O NAME -n) $(losetup -j {d}/b -O NAME -n); do losetup -d $l; done; rm -rf {d}"
    ));
    let s = sh(&format!(
        "mkdir -p {d}; truncate -s 512M {d}/a {d}/b; la=$(losetup --find --show --partscan {d}/a); lb=$(losetup --find --show --partscan {d}/b); \
         zpool create -f -o ashift=12 -o cachefile=none -o compatibility=openzfs-2.1-linux -O compression=zstd -O mountpoint=none {pool} mirror $la $lb; \
         zfs create -o mountpoint=none -o recordsize=1M {pool}/data; zfs create -V 32M {pool}/vol; udevadm settle; echo $la $lb"
    ));
    let la = s
        .split_whitespace()
        .next()
        .unwrap()
        .trim_start_matches("/dev/")
        .to_string();
    // zpool partitions a real whole disk (the vdev is then partition 1) but
    // labels a loop device as it is: ask zpool which device it used.
    let vpath = sh(&format!(
        "zpool list -v -H -P {pool} | awk '$1 ~ /^\\/dev\\// {{print $1; exit}}'"
    ));
    let vname = kname(&vpath);
    let v = dump();
    let vdev = device(&v, &vname);
    assert_eq!(st(vdev, &["content", "type"]), "zfs_member");
    assert_eq!(st(vdev, &["content", "label"]), pool);
    let guid = sh(&format!("zpool get -H -p -o value guid {pool}"));
    assert_eq!(st(vdev, &["content", "uuid"]), guid);
    assert_eq!(
        vdev.at(&["content", "labels_valid"])
            .and_then(Value::as_u64),
        Some(4)
    );
    if vname != la {
        // The whole disk isn't a vdev itself, whatever blkid says.
        assert!(device(&v, &la).get("content").unwrap().is_null());
    }
    let p = v
        .at(&["storage", "zfs", "pools_from_labels"])
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(pool.as_str()))
        .unwrap();
    assert_eq!(st(p, &["pool_guid"]), guid);
    assert_eq!(st(p, &["top_level_vdevs", "0", "type"]), "mirror");
    assert_eq!(
        p.at(&["top_level_vdevs", "0", "children"])
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );
    assert_eq!(
        p.get("member_devices")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );
    let ip = v
        .at(&["storage", "zfs", "tools", "imported_pools"])
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|x| x.get("name").and_then(Value::as_str) == Some(pool.as_str()))
        .unwrap();
    assert_eq!(
        st(ip, &["properties", "compatibility"]),
        "openzfs-2.1-linux"
    );
    assert_eq!(st(ip, &["properties", "ashift"]), "12");
    let features = ip.get("features").and_then(Value::as_object).unwrap();
    let want = sh(&format!(
        "zpool get -H -o property all {pool} | grep -c '^feature@'"
    ));
    assert_eq!(features.len().to_string(), want);
    let ds = v
        .at(&["storage", "zfs", "tools", "datasets"])
        .and_then(Value::as_array)
        .unwrap();
    let data = ds
        .iter()
        .find(|x| x.get("name").and_then(Value::as_str) == Some(format!("{pool}/data").as_str()))
        .unwrap();
    assert_eq!(
        data.get("recordsize").and_then(Value::as_u64),
        Some(1 << 20)
    );
    assert_eq!(st(data, &["compression"]), "zstd");
    let vol = ds
        .iter()
        .find(|x| x.get("name").and_then(Value::as_str) == Some(format!("{pool}/vol").as_str()))
        .unwrap();
    assert_eq!(st(vol, &["type"]), "volume");
    assert_eq!(vol.get("volsize").and_then(Value::as_u64), Some(32 << 20));
    // The zvol shows up as a block device too.
    let zd = kname(&format!("/dev/zvol/{pool}/vol"));
    assert_eq!(
        device(&v, &zd).get("size_bytes").and_then(Value::as_u64),
        Some(32 << 20)
    );
}
