use super::*;
use crate::load::commands::tests::fakes;
use crate::load::{jsonout, shtools};
use crate::testutil::TempDir;

const UUID: &str = "7b40aec2-68a7-440f-8f89-a54fd4e78c25";
const HEX: &str = "7b40aec268a7440f8f89a54fd4e78c25";
const LV: &str = "LVM-GI1a3evCGLjCRqZ3TLdlm24hMB09zjnerzGZRXs18Jz2qb7Cn6nj20Q2dny8ce5p";
/// vgcfgrestore's arguments before the group.
const ARGS: &str = "--devices /dev/mapper/x --file /run/x.vg";

fn opened(name: &str, uuid: Option<&str>) -> Opened {
    Opened {
        name: name.into(),
        uuid: uuid.map(Into::into),
    }
}

/// VG's vgcfgrestore as a step of its own.
fn plain(vg: &str) -> Cmd {
    let command = format!("vgcfgrestore {ARGS} {vg}");
    Cmd::new(&command.split(' ').collect::<Vec<_>>())
}

/// VG's step with the mappings NAMES open (each of the container UUID).
fn step(vg: &str, names: &[&str]) -> Cmd {
    let opened: Vec<Opened> = names.iter().map(|n| opened(n, Some(UUID))).collect();
    restore_step(&opened, vg, plain(vg))
}

/// The group in a name, as libdevmapper's `_unquote` reads it: hyphens
/// doubled in VG and LV names, one alone between the two.
#[test]
fn the_group_lvm_reads_in_a_name() {
    // autorewritten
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
        ("-", "-"),
        ("-x", ""),
        ("luks-7b40aec2-68a7", "luks"),
        ("vg0_crypt", "vg0_crypt"),
        (r"a\x20b-x", r"a\x20b"),
        ("", ""),
    ] {
        assert_eq!(lvm_reads(dm), vg, "{dm}");
    }
    for (vg, dm) in [("vg0", "vg0"), ("my-vg", "my--vg"), ("a--b-", "a----b--")] {
        assert_eq!(dm_vg(vg), dm);
        assert_eq!(lvm_reads(dm), vg);
        assert_eq!(lvm_reads(&format!("{dm}-root")), vg);
    }
}

/// The UUID as luksFormat writes it and as the source has it, each once.  One
/// that the dump couldn't read, or that isn't one, leaves the name to go by.
#[test]
fn how_a_mappings_line_begins() {
    // autorewritten
    let lines = |uuid| opened("x", uuid).lines();
    let of = |hex: &str| ["1", "2"].map(|v| format!("x/CRYPT-LUKS{v}-{hex}-"));
    assert_eq!(lines(Some(UUID)), of(HEX));

    let (mixed, mixed_hex) = (UUID.replace('b', "B"), HEX.replace('b', "B"));
    assert_eq!(lines(Some(&mixed)), [of(HEX), of(&mixed_hex)].concat());

    for unknown in [None, Some(""), Some(HEX), Some(&UUID[1..])] {
        assert_eq!(lines(unknown), ["x/CRYPT-LUKS"], "{unknown:?}");
    }
}

/// Only a name that LVM reads as the group's changes the step, and then
/// vgcfgrestore's own words are in it as they were.
#[test]
fn only_a_like_name_changes_the_step() {
    // autorewritten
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
        let restore = plain(vg).argv;
        assert_eq!(vgcfgrestore_of(&c), Some(&restore[..]), "{vg} {name}");
        assert_eq!(jsonout::program_of(&c).as_deref(), Some("vgcfgrestore"));
        assert_eq!(shtools::needed(&c), ["dmsetup", "vgcfgrestore"]);
        shtools::assert_declared(&c, "rustic-bko");
        // The plan says why, and shows vgcfgrestore as it is run.
        let shown = c.shell();
        assert!(!shown.contains("cryptswap"), "{shown}");
        let why = format!("takes the LUKS mapping {name}, opened above");
        assert!(shown.contains(&why), "{shown}");
        let run = format!(" --run {}\n", restore.join(" "));
        assert!(shown.contains(&run), "{shown}");
    }
}

/// The whole step, for two mappings by such names and one by another: of
/// vgcfgrestore's own step it has the command alone.
#[test]
fn the_step_with_like_names() {
    // autorewritten
    let mappings = [
        opened("my--vg-b", None),
        opened("cryptroot", None),
        opened("my--vg", Some(UUID)),
    ];
    let restore = Cmd {
        env: vec![("LC_ALL".into(), "C".into())],
        ..plain("my-vg").why("the metadata")
    };
    let args = format!(
        "my-vg my--vg my--vg-b/CRYPT-LUKS my--vg/CRYPT-LUKS1-{HEX}- my--vg/CRYPT-LUKS2-{HEX}- \
         --run vgcfgrestore {ARGS} my-vg"
    );
    let args: Vec<&str> = args.split(' ').collect();
    let expected = Cmd::script(SCRIPT, &args).why(
        "volume group my-vg: vgcfgrestore goes by the name and takes the LUKS mapping \
         my--vg-b, my--vg, opened above, for an active logical volume of my-vg; it is told to \
         go on (--yes) only when nothing else by such a name is there, so no real one",
    );
    assert_eq!(restore_step(&mappings, "my-vg", restore), expected);
}

/// The command is vgcfgrestore's by that very name, first in the step or
/// behind the first `--run` of this script, not of another.
#[test]
fn whose_command_is_vgcfgrestore() {
    // autorewritten
    let run = ["vg0", "vg0", "--run", "vgcfgrestore", "vg0"];
    for (c, command) in [
        (Cmd::new(&["vgcfgrestore", "vg0"]), Some("vgcfgrestore vg0")),
        (Cmd::new(&["vgcfgrestore"]), Some("vgcfgrestore")),
        (Cmd::new(&["/sbin/vgcfgrestore", "vg0"]), None),
        (Cmd::new(&["lvs", "vgcfgrestore"]), None),
        (Cmd::default(), None),
        (Cmd::script(SCRIPT, &run), Some("vgcfgrestore vg0")),
        (Cmd::script(SCRIPT, &run[2..]), Some("vgcfgrestore vg0")),
        (Cmd::script(SCRIPT, &run[..3]), None),
        (Cmd::script(SCRIPT, &run[3..]), None),
        (Cmd::script(SCRIPT, &["--run", "lvs", "vgcfgrestore"]), None),
        (Cmd::script("exec \"$@\"", &run), None),
        // A group called `--run`, which LVM refuses: the first one counts.
        (Cmd::script(SCRIPT, &[&["--run"], &run[1..]].concat()), None),
    ] {
        let found = vgcfgrestore_of(&c).map(|argv| argv.join(" "));
        assert_eq!(found.as_deref(), command, "{:?}", c.argv);
    }
}

/// dmsetup's line for the mapping NAME of the container UUID.
fn luks(name: &str) -> String {
    format!("{name}/CRYPT-LUKS2-{HEX}-{name}")
}

/// The same for an LV.
fn lv(name: &str) -> String {
    format!("{name}/{LV}")
}

/// The step run by sh, with a dmsetup that lists DEVICES (`NAME/UUID` lines)
/// and exits STATUS: vgcfgrestore's arguments, or what refused it.
fn run(c: &Cmd, devices: &[String], status: i32) -> Result<String, String> {
    // autorewritten
    let dir = TempDir::new("vgname");
    let root = dir.path().to_str().unwrap();
    std::fs::write(format!("{root}/list"), devices.join("\n")).unwrap();
    let args = "--manglename none info -c --noheadings --separator / -o name,uuid";
    let dmsetup = format!("[ \"$*\" = '{args}' ] || exit 99; cat {root}/list; exit {status}");
    let vgcfgrestore = format!("echo \"$PPID $*\" > {root}/ran; exit 5");
    let bin = fakes(
        dir.path(),
        &[("dmsetup", dmsetup), ("vgcfgrestore", vgcfgrestore)],
    );
    let out = std::process::Command::new(&c.argv[0])
        .args(&c.argv[1..])
        .env("PATH", format!("{bin}:/usr/bin:/bin"))
        .current_dir(root)
        .output()
        .unwrap();
    let Ok(ran) = std::fs::read_to_string(format!("{root}/ran")) else {
        assert_eq!(out.status.code(), Some(1));
        return Err(String::from_utf8(out.stderr).unwrap());
    };
    // It is the step's own process, its status the step's.
    assert_eq!(out.status.code(), Some(5));
    let (parent, args) = ran.trim_end().split_once(' ').unwrap();
    assert_eq!(parent, std::process::id().to_string());
    Ok(args.into())
}

/// VG's vgcfgrestore as it is, so that LVM asks.
fn asking(vg: &str) -> String {
    format!("{ARGS} {vg}")
}

/// The same with --yes.
fn with_yes(vg: &str) -> String {
    format!("{ARGS} {vg} --yes")
}

/// What the step for VG says when DEVICE stops it.
fn stopped_by(device: &str, vg: &str) -> String {
    format!(
        "volume group {vg}: the device-mapper device {device} is there, an active logical \
         volume of a group of this name or something else LVM takes for one, so its metadata \
         is not written: deactivate it (vgchange --activate n {vg}, or dmsetup remove), then \
         run assemble again\n"
    )
}

/// --yes only when load's own mapping is all that LVM can take for a volume
/// of the group; anything else by such a name ends it, whatever else is
/// there, and with no list of the devices LVM asks by itself.
#[test]
fn yes_only_over_loads_own_mapping() {
    // autorewritten
    for (vg, name) in [
        ("lvmlmde", "lvmlmde"),
        ("my-vg", "my--vg-crypt"),
        ("a-", "a-"),
        ("vg0", r"vg0-gro\xc3\x9f"),
    ] {
        let q = dm_vg(vg);
        let c = step(vg, &[name]);
        let own = [luks(name)];
        // Others' names: two groups whose names begin so, another group, a
        // LUKS mapping, and a device with no UUID.
        let far = [
            lv(&format!("{q}2-root")),
            lv(&format!("{q}--x-root")),
            lv("other-root"),
            luks("cryptroot"),
            "nothing/".into(),
        ];
        for there in [
            own.to_vec(),
            [&far[..], &own].concat(),
            [&own[..], &far].concat(),
        ] {
            assert_eq!(run(&c, &there, 0), Ok(with_yes(vg)), "{there:?}");
        }
        for there in [&[][..], &far, &["No devices found".into()]] {
            assert_eq!(run(&c, there, 0), Ok(asking(vg)), "{there:?}");
        }
        assert_eq!(run(&c, &[], 1), Ok(asking(vg)));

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
            luks(name).replace(HEX, &HEX.replace('7', "8")),
            format!("{name}/CRYPT-PLAIN-{name}"),
            format!("{name}/"),
            format!("{q}-a b/{LV}"),
            // LVM counts these too.
            lv(&q),
        ] {
            // (A space ends the name for the script.)
            let device = bad.split(['/', ' ']).next().unwrap();
            for there in [
                vec![bad.clone()],
                vec![luks(name), bad.clone()],
                vec![bad.clone(), luks(name)],
            ] {
                assert_eq!(run(&c, &there, 0), Err(stopped_by(device, vg)), "{there:?}");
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
    // autorewritten
    let vg = "lvmlmde";
    let c = step(vg, &[vg]);
    let (own, real) = (luks(vg), lv("lvmlmde-root"));
    assert_eq!(run(&c, &[own.clone()], 0), Ok(with_yes(vg)));
    for there in [
        vec![own.clone()],
        vec![lv("other-root"), own.clone()],
        vec![],
    ] {
        assert_eq!(run(&c, &there, 1), Ok(asking(vg)), "{there:?}");
    }
    for there in [
        vec![real.clone()],
        vec![own.clone(), real.clone()],
        vec![real, own],
    ] {
        assert_eq!(
            run(&c, &there, 1),
            Err(stopped_by("lvmlmde-root", vg)),
            "{there:?}"
        );
    }
}

/// Two containers under one group, both by such names (LUKS1 is as good as
/// LUKS2); and one whose UUID the dump couldn't read, where any LUKS mapping
/// by its name is load's.
#[test]
fn more_mappings_and_an_unread_uuid() {
    // autorewritten
    let c = step("vg0", &["vg0-a", "vg0-b"]);
    let luks1 = |name: &str| luks(name).replace("LUKS2", "LUKS1");
    assert_eq!(
        run(&c, &[luks1("vg0-a"), luks1("vg0-b")], 0),
        Ok(with_yes("vg0"))
    );
    assert_eq!(
        run(&c, &[luks1("vg0-a"), luks1("vg0-c")], 0),
        Err(stopped_by("vg0-c", "vg0"))
    );

    let c = restore_step(&[opened("vg0", None)], "vg0", plain("vg0"));
    assert_eq!(run(&c, &[luks("vg0")], 0), Ok(with_yes("vg0")));
    assert_eq!(run(&c, &[lv("vg0")], 0), Err(stopped_by("vg0", "vg0")));
}

/// A device's name is no pattern for the files where the step runs: `list`,
/// which `run` writes there, isn't taken for a device by the group's name.
#[test]
fn a_star_in_a_devices_name() {
    let c = step("list", &["list"]);
    assert_eq!(
        run(&c, &["li*".into(), luks("list")], 0),
        Ok(with_yes("list"))
    );
}
