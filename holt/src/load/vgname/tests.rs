use super::*;
use crate::load::commands::tests::fakes;
use crate::load::shtools;
use crate::testutil::TempDir;

const HEX: &str = "7b40aec268a7440f8f89a54fd4e78c25";
const UUID: &str = "7b40aec2-68a7-440f-8f89-a54fd4e78c25";
const LV: &str = "LVM-GI1a3evCGLjCRqZ3TLdlm24hMB09zjnerzGZRXs18Jz2qb7Cn6nj20Q2dny8ce5p";

/// VG's step with the mappings NAMES open (each of the container UUID).
fn step(vg: &str, names: &[&str]) -> Cmd {
    let opened: Vec<Opened> = names
        .iter()
        .map(|n| Opened { name: (*n).to_string(), uuid: Some(UUID.into()) })
        .collect();
    restore_step(&opened, vg, plain(vg))
}

fn plain(vg: &str) -> Cmd {
    Cmd::new(&["vgcfgrestore", "--devices", "/dev/mapper/x", "--file", "/run/x.vg", vg])
}

/// The group in a name, as libdevmapper's `_unquote` reads it: hyphens
/// doubled in VG and LV names, one alone between the two.
#[test]
fn the_group_lvm_reads_in_a_name() {
    // autoreviewed: original kept
    for (dm, vg) in [
        ("lvmlmde", "lvmlmde"),
        ("lvmlmde-root", "lvmlmde"),
        ("vg0-crypt", "vg0"),
        ("vg0-home--crypt", "vg0"),
        ("my--vg-crypt", "my-vg"),
        ("my--vg", "my-vg"),
        ("my-vg", "my"),
        ("my-vg-crypt", "my"),
        ("a---x", "a-"),
        ("a----x", "a--x"),
        ("a-", "a-"),
        ("a--", "a-"),
        ("a---", "a--"),
        ("-x", ""),
        ("luks-7b40aec2-68a7", "luks"),
        ("vg0_crypt", "vg0_crypt"),
        ("", ""),
    ] {
        assert_eq!(lvm_reads(dm), vg, "{dm}");
    }
}

/// Only a name that LVM reads as the group's changes the step, and then
/// vgcfgrestore's own words are in it as they were.
#[test]
fn only_a_like_name_changes_the_step() {
    // autoreviewed: original kept
    for (vg, name) in [
        ("vg0", "cryptroot"),
        ("vg0", "vg0_crypt"),
        ("vg0", "vg0--crypt"),
        ("vg0", "vg01-crypt"),
        ("my-vg", "my-vg-crypt"),
        ("my-vg", "my-vg"),
        ("vg0", "luks-7b40aec2-68a7-440f-8f89-a54fd4e78c25"),
    ] {
        assert_eq!(step(vg, &[name]), plain(vg), "{vg} {name}");
    }
    for (vg, name) in [
        ("lvmlmde", "lvmlmde"),
        ("vg0", "vg0-crypt"),
        ("my-vg", "my--vg"),
        ("my-vg", "my--vg-crypt"),
        ("luks", "luks-7b40aec2-68a7-440f-8f89-a54fd4e78c25"),
        ("a-", "a-"),
    ] {
        let c = step(vg, &["cryptswap", name]);
        assert_eq!(vgcfgrestore_of(&c), Some(&plain(vg).argv[..]), "{vg} {name}");
        assert_eq!(c.argv.last().unwrap(), vg);
        assert_eq!(crate::load::jsonout::program_of(&c).as_deref(), Some("vgcfgrestore"));
        assert_eq!(shtools::needed(&c), ["dmsetup", "vgcfgrestore"]);
        shtools::assert_declared(&c, "rustic-bko");
        assert!(!c.argv.iter().any(|a| a.contains("cryptswap")), "{:?}", c.argv);
        // The plan says why, and shows vgcfgrestore as it is run.
        let shown = c.shell();
        assert!(shown.contains(&format!("takes the LUKS mapping {name}, opened above")), "{shown}");
        assert!(shown.contains(&format!(" --run vgcfgrestore --devices /dev/mapper/x --file /run/x.vg {vg}\n")), "{shown}");
    }
}

/// The step run by sh, with DEVICES (`NAME/UUID` lines; None: dmsetup
/// fails) there: vgcfgrestore's arguments, or what refused it.
fn run(c: &Cmd, devices: Option<&[String]>) -> Result<String, String> {
    run_dmsetup(c, devices.unwrap_or_default(), i32::from(devices.is_none()))
}

/// The same with a dmsetup that lists DEVICES and exits STATUS.
fn run_dmsetup(c: &Cmd, devices: &[String], status: i32) -> Result<String, String> {
    // autoreviewed: original kept
    let dir = TempDir::new("vgname");
    let root = dir.path().to_str().unwrap();
    let args = "[ \"$*\" = '--manglename none info -c --noheadings --separator / -o name,uuid' ] || exit 99";
    let list: String = devices.iter().map(|x| format!("{x}\n")).collect();
    std::fs::write(format!("{root}/list"), list).unwrap();
    let bin = fakes(
        dir.path(),
        &[
            ("dmsetup", format!("{args}; cat {root}/list; exit {status}")),
            ("vgcfgrestore", format!("echo \"$*\" > {root}/ran; exit 5")),
        ],
    );
    let out = std::process::Command::new(&c.argv[0])
        .args(&c.argv[1..])
        .env("PATH", format!("{bin}:/usr/bin:/bin"))
        .output()
        .unwrap();
    match std::fs::read_to_string(format!("{root}/ran")) {
        // Its status is the step's.
        Ok(ran) => {
            assert_eq!(out.status.code(), Some(5));
            Ok(ran.trim_end().into())
        }
        Err(_) => {
            assert_eq!(out.status.code(), Some(1));
            Err(String::from_utf8(out.stderr).unwrap())
        }
    }
}

/// --yes only when load's own mapping is all that LVM can take for a volume
/// of the group; anything else by such a name ends it, whatever else is
/// there, and with no list of the devices LVM asks by itself.
#[test]
fn yes_only_over_loads_own_mapping() {
    // autoreviewed: original kept
    const BARE: &str = "--devices /dev/mapper/x --file /run/x.vg";
    let luks = |name: &str| format!("{name}/CRYPT-LUKS2-{HEX}-{name}");
    let lv = |name: &str| format!("{name}/{LV}");
    let all = |x: &[String]| x.to_vec();
    for (vg, name) in [("lvmlmde", "lvmlmde"), ("my-vg", "my--vg-crypt"), ("a-", "a-"), ("vg0", r"vg0-gro\xc3\x9f")] {
        let q = dm_vg(vg);
        let c = step(vg, &[name]);
        // Others' names: another group whose name begins so, one with this
        // group's hyphens single, and this step's own words.
        let far = [lv(&format!("{q}2-root")), lv(&format!("{q}--x-root")), lv("other-root"), luks("cryptroot"), "nothing/".into()];
        for there in [all(&[luks(name)]), [all(&far), all(&[luks(name)])].concat(), [all(&[luks(name)]), all(&far)].concat()] {
            assert_eq!(run(&c, Some(&there)).as_deref(), Ok(&*format!("{BARE} {vg} --yes")), "{there:?}");
        }
        for there in [None, Some(&[][..]), Some(&far[..]), Some(&["No devices found".to_string()][..])] {
            assert_eq!(run(&c, there).as_deref(), Ok(&*format!("{BARE} {vg}")), "{there:?}");
        }
        let real = format!("{q}-root");
        for bad in [
            // A real LV, of this group or of another with its name; the
            // mapping's own name on an LV; a pool's inner device.
            lv(&real),
            lv(name),
            format!("{q}-pool-tpool/{LV}-tpool"),
            // Something else by such a name: another container's mapping,
            // one with no UUID, one with a space in its name.
            luks(&real),
            format!("{name}/CRYPT-LUKS2-{}-{name}", HEX.replace('7', "8")),
            format!("{name}/CRYPT-PLAIN-{name}"),
            format!("{name}/"),
            format!("{q}-a b/{LV}"),
            // LVM counts these too.
            lv(&q),
        ] {
            for there in [vec![bad.clone()], vec![luks(name), bad.clone()], vec![bad.clone(), luks(name)]] {
                let e = run(&c, Some(&there)).expect_err(&bad);
                assert!(e.starts_with(&format!("volume group {vg}: the device-mapper device ")) && e.contains("its metadata is not written"), "{there:?}: {e}");
            }
        }
    }
}

/// A dmsetup that fails after a part of its list (one device's info call
/// did) may have left a real LV out: load's own mapping there is no reason
/// for --yes, and LVM asks.  A real LV that it did list ends the step, as
/// with the whole list.
#[test]
fn no_yes_from_a_failed_dmsetup() {
    // autoreviewed: original kept
    let c = step("lvmlmde", &["lvmlmde"]);
    let own = format!("lvmlmde/CRYPT-LUKS2-{HEX}-lvmlmde");
    let real = format!("lvmlmde-root/{LV}");
    let bare = "--devices /dev/mapper/x --file /run/x.vg lvmlmde";
    assert_eq!(run_dmsetup(&c, &[own.clone()], 0), Ok(format!("{bare} --yes")));
    for there in [vec![own.clone()], vec![format!("other-root/{LV}"), own.clone()], vec![]] {
        assert_eq!(run_dmsetup(&c, &there, 1).as_deref(), Ok(bare), "{there:?}");
    }
    for there in [vec![real.clone()], vec![own.clone(), real.clone()], vec![real, own]] {
        let e = run_dmsetup(&c, &there, 1).unwrap_err();
        assert!(e.starts_with("volume group lvmlmde: the device-mapper device lvmlmde-root is there"), "{there:?}: {e}");
    }
}

/// Two containers under one group, both by such names; and a container whose
/// UUID the dump couldn't read.
#[test]
fn more_mappings_and_an_unread_uuid() {
    // autoreviewed: original kept
    let c = step("vg0", &["vg0-a", "vg0-b"]);
    let line = |n: &str| format!("{n}/CRYPT-LUKS1-{HEX}-{n}");
    let yes = "--devices /dev/mapper/x --file /run/x.vg vg0 --yes";
    assert_eq!(run(&c, Some(&[line("vg0-a"), line("vg0-b")])).as_deref(), Ok(yes));
    assert!(run(&c, Some(&[line("vg0-a"), line("vg0-c")])).is_err());
    let unread = Opened { name: "vg0".into(), uuid: None };
    assert_eq!(unread.lines(), ["vg0/CRYPT-LUKS"]);
    let upper = Opened { name: "x".into(), uuid: Some(UUID.to_uppercase()) };
    assert_eq!(upper.lines().len(), 4);
}
