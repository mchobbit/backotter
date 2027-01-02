//! What both tests of `bko-backup stick update` have: an image, an older stick's
//! rescue system and settings, a computer's backups, and a shell script for
//! rustic-bko.

use bko_backup::stick::fixture::{STICK_B, marker, small_fat};
use bko_backup::stick::gpt::sample::{part, put, table};
use bko_backup::stick::gpt::{Entry, protective};
use bko_backup::stick::iso;
use bko_holt::fatfs::testimg::{Node, dir, file};
use bko_holt::json::parse;

/// The image's partitions 1 to 3, and its size.
pub(crate) const NEW: [(u64, u64); 3] = [(64, 1999), (2000, 2999), (3000, 3599)];
pub(crate) const IMAGE: u64 = 4200;
pub(crate) const PASSWORD: &str = "correct horse";
pub(crate) const ADA: &str = "backotter/machines/aaaa";

pub(crate) fn noise(seed: u64, sectors: u64) -> Vec<u8> {
    (0..sectors * 64)
        .flat_map(|i| (i + seed).wrapping_mul(0x9e37_79b9_7f4a_7c15).to_le_bytes())
        .collect()
}

pub(crate) fn at(sector: u64) -> usize {
    usize::try_from(sector * 512).unwrap()
}

pub(crate) fn lay(disk: &mut [u8], sector: u64, b: &[u8]) {
    disk[at(sector)..at(sector) + b.len()].copy_from_slice(b);
}

/// DISK's first sector says that it has a GPT, as Linux wants; its boot code stays.
pub(crate) fn protected(disk: &mut [u8]) {
    let sectors = u64::try_from(disk.len() / 512).unwrap();
    disk[446..512].copy_from_slice(&protective(sectors)[446..]);
}

pub(crate) fn stick_json(id: Option<&str>) -> String {
    let id = id.map_or("null".into(), |id| format!("\"{id}\""));
    format!(
        r#"{{"format": "backotter-stick", "schema": 1, "image_id": "{}", "stick_id": {id}}}"#,
        bko_backup::stick::fixture::IMAGE_ID
    )
}

/// A partition 1 built on the day BUILT: its marker for PLATFORM, and its info.
pub(crate) fn system(built: &str, platform: &str, processor: &str, sectors: u64) -> Vec<u8> {
    let mut doc = parse(&marker()).unwrap();
    doc.put("built", format!("{built}T10:00:00Z"));
    doc.put("platform", platform);
    let mut config = doc.get("config_partition").unwrap().clone();
    config.put("sectors", sectors);
    doc.put("config_partition", config);
    let info = format!("Ubuntu-Server 26.10 \"X\" - Official {processor} (20261010)");
    iso::sample(&[("info", &info), ("backotter.json", &doc.pretty())])
}

/// A partition 3 of SECTORS, with OWN in the folder backotter and ROOT beside.
pub(crate) fn config(
    sectors: u64,
    mut own: Vec<Node>,
    root: Vec<Node>,
    id: Option<&str>,
) -> Vec<u8> {
    own.push(file("stick.json", stick_json(id)));
    let mut all = vec![dir("backotter", own)];
    all.extend(root);
    small_fat(
        u32::try_from(sectors).unwrap(),
        bko_backup::stick::fixture::SERIAL,
        bko_backup::stick::fixture::LABEL,
        &all,
    )
}

pub(crate) fn image_for(built: &str, platform: &str, processor: &str) -> Vec<u8> {
    let mut b = noise(9000, IMAGE);
    let parts = [(0x11, "ISO"), (0x12, "EFI"), (0x13, "config")];
    let parts: Vec<Entry> = parts
        .iter()
        .zip(NEW)
        .map(|(&(n, name), (first, last))| part(n, name, first, last))
        .collect();
    put(&mut b, &table(0x77, IMAGE, &parts));
    protected(&mut b);
    lay(&mut b, 64, &system(built, platform, processor, 600));
    let own = vec![
        file("settings.json", "{}"),
        dir("bin", vec![file("bko-holt", "new holt")]),
        dir("machines", vec![]),
    ];
    let p3 = config(600, own, vec![file("README.txt", "new")], None);
    lay(&mut b, NEW[2].0, &p3);
    b
}

pub(crate) fn old_config(id: Option<&str>) -> Vec<u8> {
    let machine = dir(
        "0b54c3de-1111-4222-8333-444455556666",
        vec![file("system.json", "{}")],
    );
    let own = vec![
        file("settings.json", "{\"name\": \"drawer\"}"),
        file("ssh_host_ed25519_key", "a key"),
        file("empty", ""),
        dir(
            "reports",
            vec![dir("2027", vec![file("Long name (1).txt", "r")])],
        ),
        dir("machines", vec![machine]),
        dir("bin", vec![file("bko-holt", "old holt")]),
        dir("stick-backup", vec![file("gpt.bin", "old table")]),
    ];
    let root = vec![file("README.txt", "old"), file("photo.jpg", "p")];
    config(500, own, root, id)
}

pub(crate) const RUSTIC: &str = r#"#!/bin/sh
PATH=/usr/bin:/bin
here=$(dirname "$0")
echo "$*" >> "$here/rustic.log"
while [ $# -gt 0 ]; do
    case $1 in
        --password-file) password=$(cat "$2"); shift;;
        config) what=config;;
        snapshots) what=snapshots;;
    esac
    shift
done
repo=${RUSTIC_REPOSITORY#local:}
[ -e "$repo/config" ] || { echo "No repository config file found" >&2; exit 1; }
[ -e "$repo/broken" ] && { echo "pack is damaged" >&2; exit 1; }
if [ "$password" != "$(cat "$repo/pw")" ]; then
    echo "The password that has been entered, seems to be incorrect" >&2
    exit 1
fi
cat "$repo/$what.out"
"#;

/// The backups' marker: they are the stick's.
pub(crate) fn whose_backups() -> String {
    format!(r#"{{"format": "backotter-stick-backup", "schema": 1, "stick_id": "{STICK_B}"}}"#)
}

/// The files of the computer NAME, with so many BACKUPS, as `RUSTIC` reads them.
pub(crate) fn computer(name: &str, password: &str, backups: usize) -> [(&'static str, String); 5] {
    let id = |n: usize| format!("{n:064x}");
    let list: Vec<String> = (1..=backups)
        .map(|n| {
            format!(
                r#"{{"id":"{}","time":"2027-01-0{n}T10:00:00Z","tree":"e1","paths":["/"],"hostname":"{name}","username":"","uid":0,"gid":0}}"#,
                id(n)
            )
        })
        .collect();
    let rows: Vec<String> = (1..=backups)
        .map(|n| format!("bko27010{n}1000  checked  {name}  0000"))
        .collect();
    [
        ("repo/config", "x".into()),
        ("repo/pw", password.into()),
        (
            "repo/config.out",
            format!(r#"{{"id":"{}","version":2}}"#, id(77)),
        ),
        ("repo/snapshots.out", format!("[{}]", list.join(","))),
        ("backups.txt", rows.join("\n")),
    ]
}

/// What `stick update` never asks of its `Host`.
macro_rules! not_asked {
    () => {
        fn mount_target(
            &mut self,
            _: &str,
            _: bool,
            _: &mut dyn FnMut(&str),
        ) -> Result<Option<std::path::PathBuf>, bko_backup::exit::Stop> {
            unreachable!()
        }
        fn pin(&mut self, _: &bko_backup::store::Machine) -> Result<std::path::PathBuf, String> {
            unreachable!()
        }
        fn busy(&mut self) -> Vec<String> {
            unreachable!()
        }
        fn dump(&mut self, _: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
            unreachable!()
        }
        fn special(&self) -> bko_backup::special::Live {
            unreachable!()
        }
        fn others(
            &mut self,
            _: &bko_holt::json::Value,
            _: &bko_backup::tree::Setup<'_>,
        ) -> Result<Vec<String>, bko_backup::exit::Stop> {
            unreachable!()
        }
        fn root_meta(&self) -> Result<bko_holt::json::Value, String> {
            unreachable!()
        }
        fn build_tree(
            &mut self,
            _: &bko_backup::tree::Plan,
            _: &mut dyn FnMut(&str),
        ) -> Result<std::path::PathBuf, bko_backup::exit::Stop> {
            unreachable!()
        }
        fn release_tree(&mut self) -> Vec<String> {
            unreachable!()
        }
    };
}
