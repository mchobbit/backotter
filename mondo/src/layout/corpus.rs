//! The refusals against bko-holt's dumps of real systems, which say what is
//! on the disks: a plain system is never taken for an encrypted one, nor for
//! one on ZFS, btrfs or RAID, and one of those never for a plain one.

use super::facts::Facts;
use super::fdisk::{Part, PartKind, TableKind};
use super::refuse::{Family, check, family};
use super::tables::Swap;
use super::testing::*;
use super::{Found, signs};
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const MATRIX: &str = include_str!("../../tests/matrix.tsv");

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../holt/tests/corpus")
}

/// The dump of GUEST.  The one of `mint22-ext4`, if it has none, is that of
/// `mint22` with its root on ext4.
fn dump(guest: &str) -> Option<Value> {
    let read = |g: &str| std::fs::read_to_string(corpus().join(g).join("src.json")).ok();
    let text = read(guest).or_else(|| {
        let other = read(guest.strip_suffix("-ext4")?)?;
        let odd = ["\"f2fs\"", "\"nilfs2\""].iter();
        Some(odd.fold(other, |t, kind| t.replace(kind, "\"ext4\"")))
    });
    text.map(|t| json::parse(&t).unwrap())
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get_str(key).unwrap_or_default()
}

/// What Mondo's log and the system's files would say of the machine in D.
/// What a dump has no place for is `deb`'s, or `rlvm`'s.
fn facts(d: &Value, family: Family) -> Facts {
    let (mut f, cfg) = match family {
        Family::Debian => (deb(), "/boot/grub/grub.cfg"),
        Family::RedHat => (rlvm(), "/boot/grub2/grub.cfg"),
    };
    let os = |k: &str| d.str_at(&["os", k]).unwrap_or_default();
    f.os_release = shell(&[
        ("ID", os("id")),
        ("VERSION_ID", os("version_id")),
        ("VERSION_CODENAME", os("version_codename")),
        ("PRETTY_NAME", os("pretty_name")),
    ]);
    disks(&mut f, d);
    mounted(&mut f, d);

    let names = |path: &[&str], key: &str| -> Vec<String> {
        let all = d.arr_at(path).iter();
        all.map(|v| text(v, key).to_string()).collect()
    };
    f.crypttab = match d.at(&["storage", "crypttab"]) {
        Some(Value::Arr(_)) => Found::Here(names(&["storage", "crypttab"], "name")),
        _ => Found::Absent,
    };
    f.mdadm = match d.at(&["storage", "mdadm_conf"]) {
        Some(Value::Obj(_)) => Found::Here(names(&["storage", "mdadm_conf", "arrays"], "device")),
        _ => Found::Absent,
    };
    f.mdstat = Found::Here(names(&["storage", "md_arrays"], "name"));
    f.lvm_backups = BTreeMap::new();
    for g in d.arr_at(&["storage", "lvm", "volume_groups"]) {
        let text = super::lvm::VgText {
            group: g.clone(),
            odd: Vec::new(),
        };
        let name = g.get_str("name").unwrap().to_string();
        f.lvm_backups.insert(name, Found::Here(text));
    }
    let boot = |path: &[&str]| d.at(&["boot"]).and_then(|b| b.at(path));
    let map = boot(&["grub", "default_grub"]).and_then(Value::as_object);
    let map = map.into_iter().flatten();
    let map = map.filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())));
    f.default_grub = Found::Here(map.collect());
    let resume = boot(&["initramfs", "resume"]).and_then(Value::as_str);
    f.resume = resume.map_or(Found::Absent, |r| shell(&[("RESUME", r)]));
    let words = d.arr_at(&["boot", "cmdline", "words"]).iter();
    let words: Vec<&str> = words.filter_map(Value::as_str).collect();
    f.cmdline = Found::Here(cmdline(&words.join(" ")));
    let line = boot(&["grub", "grub_cfg", "default_linux"]).and_then(Value::as_str);
    let modules = d.arr_at(&["boot", "grub", "grub_cfg", "modules"]).iter();
    if let Some(Found::Here(g)) = f.grub_cfg.get_mut(cfg) {
        g.modules = modules.filter_map(Value::as_str).map(Into::into).collect();
        g.cmdline = cmdline(line.unwrap_or_default());
    }
    f
}

fn disks(f: &mut Facts, d: &Value) {
    let (mut listed, mut kernel) = (Vec::new(), Vec::new());
    let kib = |v: &Value| v.get_u64("size_bytes").unwrap_or_default() / 1024;
    for x in d.arr_at(&["storage", "disks"]) {
        let bytes = x.get_u64("size_bytes").unwrap();
        kernel.push((text(x, "name").to_string(), kib(x)));
        let kind = x.str_at(&["partition_table", "type"]);
        let Some(kind) = kind else {
            listed.push(no_table(text(x, "path"), bytes));
            continue;
        };
        let gpt = kind == "gpt";
        let table = if gpt { TableKind::Gpt } else { TableKind::Dos };
        let mut one = disk(text(x, "path"), bytes, table, "", &[]);
        for p in x.arr_at(&["partitions"]) {
            let number = |k| p.get_u64(k).unwrap();
            let row = format!("{} {} {} 0", number("number"), 1, number("sectors"));
            let row = disk("", 0, TableKind::Dos, "", &[&row]).parts.remove(0);
            let hex = text(p, "type").trim_start_matches("0x");
            one.parts.push(Part {
                device: text(p, "path").into(),
                kind: if gpt {
                    // fdisk calls what it doesn't know `unknown`.
                    let name = p.get_str("type_name").unwrap_or("unknown");
                    PartKind::Gpt(name.into())
                } else {
                    PartKind::Mbr(u8::from_str_radix(hex, 16).unwrap())
                },
                ..row
            });
            kernel.push((text(p, "name").to_string(), kib(p)));
        }
        listed.push(one);
    }
    for x in d.arr_at(&["storage", "md_arrays"]) {
        listed.push(no_table(text(x, "path"), kib(x) * 1024));
        kernel.push((text(x, "name").to_string(), kib(x)));
    }
    for x in d.arr_at(&["storage", "dm_devices"]) {
        let path = x.str_at(&["dm", "mapper_path"]).unwrap();
        listed.push(no_table(path, kib(x) * 1024));
        kernel.push((text(x, "name").to_string(), kib(x)));
    }
    f.fdisk = Found::Here(listed);
    f.partitions = Found::Here(kernel);
}

/// The device of the dump's NAME, as `mount` has it.
fn path<'a>(d: &'a Value, name: &str) -> Option<&'a Value> {
    let disks = d.arr_at(&["storage", "disks"]);
    let parts = disks.iter().flat_map(|x| x.arr_at(&["partitions"]));
    let more = ["dm_devices", "md_arrays"];
    let more = more.iter().flat_map(|k| d.arr_at(&["storage", k]));
    let mut all = disks.iter().chain(parts).chain(more);
    all.find(|x| x.get_str("name") == Some(name))
}

fn mounted(f: &mut Facts, d: &Value) {
    f.fstab = Found::Here(Vec::new());
    f.mounts = Found::Here(Vec::new());
    f.mountlist = Found::Here(Vec::new());
    f.df = Found::Here(Vec::new());
    f.df_inodes = Found::Here(Vec::new());
    f.swaps = Found::Here(Vec::new());
    f.lvm_commands = Found::Absent;
    f.lvm_devices = Found::Absent;
    f.kernel_cmdline = Found::Absent;
    f.loader_entries.clear();
    let own = |t: &str| t.split_whitespace().collect::<Vec<_>>().join("\\040");
    for l in d.arr_at(&["storage", "fstab"]) {
        let [spec, file, kind, options] =
            ["spec", "file", "type", "options"].map(|k| own(text(l, k)));
        line(f, &format!("{spec} {file} {kind} {options}"));
    }
    let mut rows = BTreeMap::new();
    for m in d.arr_at(&["storage", "mounts"]) {
        let [source, target, kind, options] =
            ["source", "target", "fstype", "options"].map(|k| own(text(m, k)));
        mount(f, &format!("{source} {target} {kind} {options}"));
        let mib = |k| m.get_u64(k).unwrap_or_default() / 1024;
        let (total, used) = (mib("size_bytes"), mib("used_bytes"));
        free(f, &source, &target, total, used, mib("available_bytes"));
        if target == "/" && kind == "zfs" {
            rows.insert(source.clone(), format!("{source} / zfs 0"));
        } else if let Some(x) = m.get_str("device").and_then(|n| path(d, n)) {
            let size = if source.starts_with("/dev/mapper/") {
                "lvm".to_string()
            } else {
                (x.get_u64("size_bytes").unwrap() / 1024).to_string()
            };
            let first = rows.entry(source.clone());
            first.or_insert(format!("{source} {target} {kind} {size}"));
        }
    }
    for s in d.arr_at(&["storage", "swaps"]) {
        let kib = s.get_u64("size_bytes").unwrap_or_default() / 1024;
        let swap = Swap {
            path: text(s, "file").into(),
            kind: text(s, "type").into(),
            kib,
        };
        here(&mut f.swaps).push(swap);
        if let Some(x) = s.get_str("device").and_then(|n| path(d, n)) {
            let device = x.str_at(&["dm", "mapper_path"]);
            let device = device.unwrap_or(text(x, "path"));
            rows.insert(device.into(), format!("{device} swap swap {kib}"));
        }
    }
    for r in rows.values() {
        row(f, r);
    }
}

/// The codes that the disks in D themselves allow a refusal to have.
fn true_of(d: &Value) -> BTreeSet<&'static str> {
    let mut all = BTreeSet::new();
    let mut add = |code, is: bool| {
        if is {
            all.insert(code);
        }
    };
    let storage = |k: &str| d.arr_at(&["storage", k]);
    let parts = storage("disks").iter();
    let parts = parts.flat_map(|x| x.arr_at(&["partitions"]));
    let more = storage("dm_devices").iter().chain(storage("md_arrays"));
    let more = more.chain(storage("disks"));
    for x in parts.chain(more) {
        let content = x.str_at(&["content", "type"]);
        add("luks", content == Some("crypto_LUKS"));
        add("zfs", content == Some("zfs_member"));
        // Encrypted, or with checksums: a mapped device, but no volume.
        let target = x.str_at(&["dm", "target"]);
        add("luks", matches!(target, Some("crypt" | "verity")));
    }
    add("md", !storage("md_arrays").is_empty());
    for m in storage("mounts") {
        add("btrfs", m.get_str("fstype") == Some("btrfs"));
        add("zfs", m.get_str("fstype") == Some("zfs"));
    }
    all
}

/// Each row of the matrix is answered as it says, by the dump of its guest;
/// one that is `made` also without the log, and without crypttab.
#[test]
fn the_dumps_are_refused_for_what_the_matrix_says_and_nothing_else() {
    let (mut wrong, mut made, mut refused) = (Vec::new(), 0, 0);
    let lines = MATRIX.lines().filter(|l| !l.starts_with('#')).skip(1);
    for l in lines {
        let r: Vec<&str> = l.split('\t').collect();
        let (guest, expect) = (r[3], r[7]);
        let Some(d) = dump(guest) else {
            continue;
        };
        let os = |k: &str| d.str_at(&["os", k]);
        let of = family(os("id").unwrap(), os("version_id"), os("version_codename"));
        let Some(of) = of else {
            assert_eq!(expect, "os_unsupported", "{guest}");
            continue;
        };
        let f = facts(&d, of);
        let mut ways = vec![("", f.clone())];
        if expect == "made" {
            made += 1;
            ways.push(("without the log", no_log(f.clone())));
            let mut g = f;
            g.crypttab = Found::Absent;
            ways.push(("without crypttab", g));
        } else {
            refused += 1;
        }
        for (how, f) in ways {
            let got = check(&f).map_err(|e| (e.code, e.text));
            let code = got.as_ref().map_or_else(|e| e.0, |_| "made");
            if code != expect && expect != "os_unsupported" {
                wrong.push(format!("{guest} {how}: {got:?}, not {expect}"));
            }
        }
    }
    assert_eq!(wrong, [""; 0]);
    assert!(made >= 13 && refused >= 15, "{made} {refused}");
}

/// Of every Linux system that bko-holt has a dump of, supported here or not.
#[test]
fn no_dump_is_taken_for_what_it_is_not() {
    let (mut wrong, mut plain, mut others) = (Vec::new(), 0, 0);
    for guest in std::fs::read_dir(corpus()).unwrap() {
        let guest = guest.unwrap().file_name().into_string().unwrap();
        let Some(d) = dump(&guest) else {
            continue;
        };
        let id = d.str_at(&["os", "id"]).unwrap_or_default();
        if super::refuse::OTHERS.contains(&id) {
            continue;
        }
        let may = true_of(&d);
        let f = facts(&d, Family::Debian);
        let got = signs::check(&f).map_err(|e| (e.code, e.text));
        let right = match &got {
            Ok(()) => may.is_empty(),
            Err((code, _)) => may.contains(code),
        };
        if !right {
            wrong.push(format!("{guest}: {got:?}, not of {may:?}"));
        }
        if may.is_empty() {
            plain += 1;
        } else {
            others += 1;
        }
    }
    assert_eq!(wrong, [""; 0]);
    assert!(plain >= 30 && others >= 30, "{plain} {others}");
}
