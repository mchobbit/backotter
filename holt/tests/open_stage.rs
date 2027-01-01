//! The open stage (holt-json.md, J14; RT10o) over every dump of the corpus
//! (holt/tests/corpus/GUEST/src.json): what assemble makes, `--only open`
//! opens again and never makes.
//!
//! - nothing in it makes, formats or wipes: no `luksFormat`, `mdadm
//!   --create`, `pvcreate`, `vgcfgrestore`, `lvcreate`, `zpool create`,
//!   `reguid`, `zfs create`, `geli init`, `bioctl -C force`, mkfs, a table
//!   or a random key;
//! - every container assemble opens or makes is opened: each `cryptsetup
//!   open` as /dev/mapper/NAME, each md array's node by `mdadm --assemble`,
//!   each volume group by `vgchange --activate y`, each pool by `zpool
//!   import`, each GELI provider by `geli attach`;
//! - every opening of a member the layout records a container on comes
//!   after its read-back (the member, by type and identifier);
//! - a layout whose assemble makes nothing has nothing to open.

use bko_holt::json::{self, Value};
use bko_holt::load::commands::{Cmd, build};
use bko_holt::load::layout::Layout;
use bko_holt::load::target::Mapping;
use bko_holt::load::{Parsed, Stage, parse_args};

fn corpus() -> Vec<(String, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path().join("src.json");
        if let Ok(t) = std::fs::read_to_string(&p) {
            out.push((e.file_name().to_string_lossy().into_owned(), t));
        }
    }
    out.sort();
    out
}

/// The dump's disks load maps, each to sdq, sdr, ..., with the key files
/// HoltTest1 gives (every LUKS container and ZFS passphrase root), so no
/// container is left out for want of a key.
fn built(text: &str) -> Option<bko_holt::load::commands::Built> {
    let v = json::parse(text).ok()?;
    let l = Layout::from_json(v.clone()).ok()?;
    let mut args = vec!["layout.json".to_string(), "--repo".into(), "/srv/r".into()];
    let mut pairs = Vec::new();
    for (i, d) in l.disks.iter().enumerate().take(10) {
        let t = format!("sd{}", (b'q' + i as u8) as char);
        args.extend(["--map".into(), format!("{}={t}", d.name)]);
        pairs.push((d.name.clone(), t));
    }
    for dm in v.at(&["storage", "dm_devices"]).and_then(Value::as_array).into_iter().flatten() {
        if dm.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt") {
            if let Some(n) = dm.at(&["dm", "dm_name"]).and_then(Value::as_str) {
                args.extend(["--key-file".into(), format!("{n}=/srv/keys/{n}")]);
            }
        }
    }
    for e in v.at(&["storage", "crypttab"]).and_then(Value::as_array).into_iter().flatten() {
        if let Some(n) = e.get("name").and_then(Value::as_str) {
            args.extend(["--key-file".into(), format!("{n}=/srv/keys/{n}")]);
        }
    }
    for h in v.at(&["storage", "luks_headers"]).and_then(Value::as_array).into_iter().flatten() {
        if let Some(n) = h.get("label").and_then(Value::as_str) {
            args.extend(["--key-file".into(), format!("{n}=/srv/keys/{n}")]);
        }
    }
    for ds in v
        .at(&["storage", "zfs", "tools", "datasets"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(n), Some(r)) = (
            ds.get("name").and_then(Value::as_str),
            ds.get("encryptionroot").and_then(Value::as_str),
        ) else {
            continue;
        };
        if n == r && ds.get("keyformat").and_then(Value::as_str) == Some("passphrase") {
            args.extend(["--key-file".into(), format!("{n}=/srv/keys/{}", n.replace('/', "_"))]);
        }
    }
    args.extend(["--only".into(), "open".into()]);
    let Ok(Parsed::Run(o)) = parse_args(&args) else {
        return None;
    };
    let m = Mapping {
        pairs,
        ..Mapping::default()
    };
    Some(build(&l, &o, &m))
}

/// Each step's words: its argv, and an `sh -c` script's text as one.
fn words(c: &Cmd) -> String {
    c.argv.join(" ")
}

const MAKES: [&str; 16] = [
    "luksFormat",
    "mdadm --create",
    "pvcreate",
    "vgcfgrestore",
    "lvcreate",
    "zpool create",
    "zpool reguid",
    "zfs create",
    "geli init",
    "-C force",
    "mkfs",
    "sfdisk",
    "/dev/urandom",
    "luksHeaderRestore",
    "wipefs",
    "/dev/zero",
];

#[test]
fn open_makes_nothing_and_opens_what_assemble_makes() {
    let mut seen = 0;
    let mut kinds = std::collections::BTreeSet::new();
    for (guest, text) in corpus() {
        let Some(b) = built(&text) else { continue };
        let open = b.stage(Stage::Open);
        let assemble = b.stage(Stage::Assemble);
        let all: Vec<String> = open.iter().map(words).collect();
        for w in &all {
            // zvol_wait's message names the zfs create it waits after.
            let w = &w.replace("after zfs create", "");
            for m in MAKES {
                assert!(!w.contains(m), "{guest}: open makes something ({m}): {w}");
            }
        }
        let has = |needle: &str| all.iter().any(|w| w.contains(needle));
        for c in assemble {
            let a = &c.argv;
            let w = words(c);
            if a.first().map(String::as_str) == Some("cryptsetup") && a.get(1).map(String::as_str) == Some("open") {
                let name = a.last().unwrap();
                assert!(has(&format!("/dev/mapper/{name}")) && has("cryptsetup open"), "{guest}: {name} isn't opened: {all:?}");
                kinds.insert("luks");
            }
            if w.starts_with("mdadm --create ") {
                let node = &a[2];
                assert!(has(&format!("mdadm --assemble {node} --run")), "{guest}: {node} isn't assembled: {all:?}");
                kinds.insert("md");
            }
            if a.first().map(String::as_str) == Some("vgchange") && w.contains("--activate y") {
                let vg = a.last().unwrap();
                assert!(
                    open.iter().any(|o| o.argv.first().map(String::as_str) == Some("vgchange")
                        && o.argv.last() == Some(vg)
                        && o.argv.iter().any(|x| x == "--ignoreactivationskip")),
                    "{guest}: volume group {vg} isn't activated: {all:?}"
                );
                kinds.insert("lvm");
            }
            if w.contains("zpool create") {
                kinds.insert("zfs");
            }
            if w.starts_with("geli attach") {
                let dev = a.last().unwrap();
                assert!(has("geli attach") && has(dev), "{guest}: {dev} isn't attached: {all:?}");
                kinds.insert("geli");
            }
        }
        for p in &b.pools {
            assert!(has("zpool import") && has(p), "{guest}: pool {p} isn't imported: {all:?}");
        }
        // Every read-back comes before the opening that follows it, and
        // the first step of a non-empty open is one, but where a family's
        // own command checks (md's --uuid, an unprobed member).
        for (i, c) in open.iter().enumerate() {
            if c.check.is_some() {
                assert!(
                    open[i + 1..].iter().any(|o| o.check.is_none()),
                    "{guest}: a read-back with nothing after it to open"
                );
            }
        }
        // But for a UFS that a power cut may have left dirty (FreeBSD).
        if assemble.iter().all(Cmd::is_note) {
            assert!(
                all.iter().all(|w| w.contains("fsck_ffs -fp")),
                "{guest}: assemble makes nothing, open has {all:?}"
            );
        }
        seen += 1;
    }
    assert!(seen > 50, "only {seen} corpus dumps planned");
    for k in ["luks", "md", "lvm", "zfs", "geli"] {
        assert!(kinds.contains(k), "no corpus dump has {k} to open");
    }
}

/// The open stage isn't in the text plan or its hash: a layout's plan
/// prints no open section, and `--only open` alone runs it.
#[test]
fn open_is_its_own_stage() {
    let text = corpus()
        .into_iter()
        .find(|(g, _)| g == "debian13-stack")
        .expect("debian13-stack in the corpus")
        .1;
    let b = built(&text).unwrap();
    assert!(!b.stages.iter().any(|(s, _)| *s == Stage::Open));
    assert!(!b.stage(Stage::Open).is_empty());
    assert!(!Stage::WRITING.contains(&Stage::Open));
    // Each member is read back before its opening: the md members, then
    // the LUKS container, then the volume group's physical volumes.
    let order: Vec<String> = b
        .stage(Stage::Open)
        .iter()
        .map(|c| match &c.check {
            Some((dev, want)) => format!("check {dev} {}", want.get("type").and_then(Value::as_str).unwrap_or("?")),
            None => words(c),
        })
        .collect();
    let pos = |p: &str| order.iter().position(|x| x.contains(p)).unwrap_or_else(|| panic!("no {p} in {order:#?}"));
    assert!(pos("linux_raid_member") < pos("mdadm --assemble"), "{order:#?}");
    assert!(pos("mdadm --assemble") < pos("cryptsetup open"), "{order:#?}");
    assert!(pos("crypto_LUKS") < pos("cryptsetup open"), "{order:#?}");
}

/// A restore run again after a reboot (Go on) finds the target's root
/// already filled, not fresh: only `--target-metadata` gives it the
/// snapshot's root's metadata then (HoltTest1's HT_RESUME found its times
/// left as the second session's writes and listings made them).  So the
/// main restore always asks for it.
#[test]
fn the_main_restore_always_sets_the_roots_metadata() {
    let mut seen = 0;
    for (guest, text) in corpus() {
        let Some(b) = built(&text) else { continue };
        let main: Vec<&Cmd> = b
            .stage(Stage::Restore)
            .iter()
            .filter(|c| c.archiver && c.argv.iter().any(|a| a == "restore") && c.argv.last().map(String::as_str) == Some("/mnt/bko-target"))
            .collect();
        for c in &main {
            assert!(c.argv.iter().any(|a| a == "--target-metadata"), "{guest}: {}", words(c));
        }
        seen += usize::from(!main.is_empty());
    }
    assert!(seen > 50, "only {seen} corpus dumps with a main restore");
}
