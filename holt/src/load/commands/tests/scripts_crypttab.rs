//! Tests of commands/scripts.rs: the crypttab lines that the restored image had
//! (docs/design/centos.md, "The swap's crypttab line"): dracut run again for
//! those it left out.

use super::scripts::{DRACUT, Ran, SH, System, listing, ran, under_r};
use super::shells;
use crate::load::commands::scripts::{
    DRACUT_EACH_KERNEL_TAB, DRACUT_ONE_IMAGE_KEEP_MODE_TAB, DRACUT_ONE_IMAGE_TAB,
};
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::symlink;

const TAB_ROOT: &str = "luks-aaaa /dev/disk/by-uuid/aaaa none discard,x-initrd.attach\n";

const TAB_SWAP: &str = "luks-bbbb /dev/disk/by-uuid/bbbb none discard\n";

/// `CentOS` 10's /etc/crypttab: /'s line, the swap's and /home's.
const TAB_EL10: &str = "luks-aaaa UUID=aaaa none discard,x-initrd.attach\n\
                        luks-bbbb UUID=bbbb none discard\n\
                        luks-cccc UUID=cccc none discard\n";

/// The kernel of most of these tests, dracut's first run for it, and the
/// second with the swap's devices.
const EL10: &str = "6.12.0-1";
const FIRST: &str = "[--force][--kver][6.12.0-1]\n";
const SECOND: &str = "[--force][--kver][6.12.0-1][--add-device][259:0][--add-device][259:4]\n";

/// `System` for these scripts, and its fake programs.
struct TabSystem {
    s: System,
    bin: String,
}

/// $R/img/KEY's crypttab, by the kernel or the image's path; $R/listing and
/// $R/resume (its 95resume.conf) are every image's.  With $R/broken it fails.
const TAB_LSINITRD: &str = r#"f=; while [ $# -gt 0 ]; do case $1 in -k) k=$2; shift ;; -f) f=$2; shift ;; *) k=${1##*/} ;; esac; shift; done
[ ! -e "$R/broken" ] || exit 1
case $f in
'') [ -e "$R/img/$k" ] && cat "$R/listing" && { [ ! -s "$R/img/$k" ] || echo "-rw-r--r-- 1 root root 99 Dec 12 18:02 etc/crypttab"; } ;;
etc/crypttab) [ -s "$R/img/$k" ] && cat "$R/img/$k" ;;
etc/cmdline.d/95resume.conf) [ -e "$R/resume" ] && cat "$R/resume" ;;
*) exit 1 ;;
esac"#;

/// After `DRACUT`: dracut's 90crypt writing $R/img/KEY's crypttab.  It takes a
/// line of /etc/crypttab with force or x-initrd.attach, or whose device is in
/// $R/counted or given with --add-device; none with $R/generic, as an image
/// that isn't host-only.  With $R/old there is no --add-device, and with
/// $R/fail it fails.
const TAB_DRACUT: &str = r#"w=" $(cat "$R/counted" 2>/dev/null) "; i=
while [ $# -gt 0 ]; do case $1 in
--add-device) [ ! -e "$R/old" ] || { echo "unrecognized option" >&2; exit 1; }; w="$w$2 "; shift ;;
--kver) i=$2; shift ;; --add-drivers | --add) shift ;; --include) shift 2 ;; --force) ;;
*) [ -n "$i" ] || i=${1##*/} ;; esac; shift; done
[ ! -e "$R/fail" ] || exit 3
{ [ -e "$R/generic" ] || while read -r n d k o || [ -n "$n" ]; do case $n in ''|\#*) continue ;; esac
p=$d; case $d in UUID=*) p=/dev/disk/by-uuid/${d#*=} ;; PARTUUID=*) p=/dev/disk/by-partuuid/${d#*=} ;; ID=*) p=/dev/disk/by-id/${d#*=} ;; PARTLABEL=*) p=/dev/disk/by-partlabel/${d#*=} ;; esac
y=; case ,$o, in *,force,* | *,x-initrd.attach,*) y=1 ;; esac
m=$(sed -n "s|^$p \([0-9:]*\) .*|\1|p" "$R/devs"); case $w in *" ${m:-none} "*) y=1 ;; esac
[ -z "$y" ] || echo "$n $p $k $o"; done < "$R/etc/crypttab"; } > "$R/img/$i""#;

/// $R/devs' devices: "DEVICE MAJ:MIN MODE MAJ MIN", from MODE on in hex.
const TAB_STAT: &str = r#"[ "$1 $2 $3" = "-L -c %f %t %T" ] || exit 2; sed -n "s|^$4 [0-9:]* ||p" "$R/devs" | grep . "#;

/// / on 259:3, the swap's LUKS partition 259:4 by all its names and /home's
/// 259:5, on the disk 259:0; and a file.
const TAB_DEVICES: &str = "/dev/disk/by-uuid/aaaa 259:3 61b0 103 3\n\
    /dev/disk/by-uuid/bbbb 259:4 61b0 103 4\n\
    /dev/disk/by-partuuid/bbbb-04 259:4 61b0 103 4\n\
    /dev/disk/by-partlabel/swap 259:4 61b0 103 4\n\
    /dev/nvme0n1p4 259:4 61b0 103 4\n\
    /dev/disk/by-id/nvme-x-part4 259:4 61b0 103 4\n\
    /dev/md127 259:4 61b0 103 4\n\
    /dev/disk/by-label/swap 259:4 61b0 103 4\n\
    /dev/disk/by-uuid/cccc 259:5 61b0 103 5\n\
    /dev/shm/file 0:0 81a4 0 0\n";

impl TabSystem {
    /// One with these images' crypttabs, by KEY (the kernel, or the image's
    /// name; None: no image), and /etc/crypttab TAB.
    fn new(images: &[(&str, Option<&str>)], tab: &str) -> Self {
        // autorewritten
        let s = System::new("dracut-tab", &["img/.keep", "sys/dev/block/.keep"]);
        for (key, crypttab) in images {
            s.write(&format!("lib/modules/{key}/kernel/x.ko"), "");
            if let Some(text) = crypttab {
                s.write(&format!("img/{key}"), text);
            }
        }
        s.write("etc/crypttab", tab);
        s.write("listing", &listing(&["crypt"], &[]));
        s.write("devs", TAB_DEVICES);
        let bin = s.fakes(&[
            ("lsinitrd", TAB_LSINITRD),
            (
                "dracut",
                &format!("(set -- \"$@\"; {DRACUT})\n{TAB_DRACUT}"),
            ),
            ("stat", TAB_STAT),
        ]);
        let system = Self { s, bin };
        system.make_nvme_disk();
        system
    }

    /// The disk in sysfs: in its controller's directory, whose `dev` is a
    /// character device's (236:0), and its partitions in its own.
    fn make_nvme_disk(&self) {
        let nvme0 = "sys/devices/pci0000:00/nvme/nvme0";
        self.add_device(nvme0, "236:0", "nvme");
        let disk = format!("{nvme0}/nvme0n1");
        self.add_block_device(&disk, "259:0");
        for (partition, number) in [("p3", "259:3"), ("p4", "259:4"), ("p5", "259:5")] {
            self.add_block_device(&format!("{disk}/nvme0n1{partition}"), number);
        }
    }

    fn add_block_device(&self, dir: &str, number: &str) {
        self.add_device(dir, number, "block");
        let link = self.s.at(&format!("sys/dev/block/{number}"));
        symlink(self.s.at(dir), link).unwrap();
    }

    fn add_device(&self, dir: &str, number: &str, class: &str) {
        self.s.write(&format!("{dir}/dev"), &format!("{number}\n"));
        let class = self.s.at(&format!("sys/class/{class}"));
        std::fs::create_dir_all(&class).unwrap();
        symlink(class, self.s.at(&format!("{dir}/subsystem"))).unwrap();
    }

    fn run(&self, sh: &[&str]) -> Ran {
        self.s
            .run(sh, &tab_script(DRACUT_EACH_KERNEL_TAB, 7), &self.bin)
    }

    /// `script`, a one-image one, for the kernel 6.12.0-1 and boot/NAME.
    fn run_one_image(&self, sh: &[&str], script: &str, name: &str) -> Ran {
        let script = tab_script(script, 6);
        let args = format!("set -- {EL10} /boot/{name}; ");
        self.s.run(sh, &(args + &script), &self.bin)
    }

    fn crypttab_in(&self, key: &str) -> String {
        self.s.read(&format!("img/{key}"))
    }
}

/// SCRIPT, with the COUNT paths that it reads under $R.
fn tab_script(script: &str, count: usize) -> String {
    let places = [
        "/lib/modules/*",
        "\"/$p\"",
        "</etc/crypttab",
        "\"/sys/dev/block/",
        " /sys/class/block ",
    ];
    under_r(script, &places, count).replace("<$R/etc/crypttab", "<\"$R/etc/crypttab\"")
}

/// The warning that the remade IMAGE still lacks LINES, and WHY.
fn tab_warning(image: &str, lines: &str, why: &str) -> String {
    format!(
        "warning: the remade initramfs {image} lacks crypttab lines the restored one had: {lines}; {why}\n"
    )
}

const MAY_ASK: &str = "the boot may ask for their passphrases";

/// Which the rescue system's dracut leaves out, as its swap isn't on.  Not
/// /home's, which no restored image had; and each kernel by its own image.
#[test]
fn a_luks_swaps_line_is_in_the_remade_image_again() {
    // autorewritten
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    for sh in shells() {
        let images = [
            ("6.12.0-1", Some(&*both)),
            ("6.12.0-2", Some(TAB_ROOT)),
            ("6.12.0-3", None),
        ];
        let system = TabSystem::new(&images, TAB_EL10);
        let runs =
            format!("{FIRST}{SECOND}[--force][--kver][6.12.0-2]\n[--force][--kver][6.12.0-3]\n");
        assert_eq!(system.run(&sh), ran(0, &runs, ""), "{sh:?}");
        for (kernel, crypttab) in [
            ("6.12.0-1", &*both),
            ("6.12.0-2", TAB_ROOT),
            ("6.12.0-3", TAB_ROOT),
        ] {
            assert_eq!(system.crypttab_in(kernel), crypttab, "{sh:?} {kernel}");
        }
    }
}

/// dracut runs once, with the arguments it always had.
#[test]
fn a_remade_image_with_the_lines_already_is_made_once() {
    // autorewritten
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    let forced = "luks-bbbb UUID=bbbb none discard,force\n";
    let plain = "luks-bbbb UUID=bbbb none discard\n";
    let comments = "# a\n\n \t\n#luks-bbbb UUID=bbbb none\n";
    let no_file = ("", "");
    for (what, image, tab, (file, text)) in [
        // LUKS on / alone, or LVM in LUKS: dracut counts /'s device itself.
        ("counted", TAB_SWAP, plain, ("counted", "259:4")),
        ("x-initrd.attach", TAB_ROOT, TAB_EL10, no_file),
        ("force", TAB_SWAP, forced, no_file),
        ("no crypttab in the image", "", TAB_EL10, no_file),
        ("not host-only", "", TAB_EL10, ("generic", "")),
        ("lsinitrd fails", &both, TAB_EL10, ("broken", "")),
        ("gone from /etc/crypttab", &both, TAB_ROOT, no_file),
        ("only comments", comments, plain, no_file),
    ] {
        for sh in shells() {
            let system = TabSystem::new(&[(EL10, Some(image))], tab);
            if !file.is_empty() {
                system.s.write(file, text);
            }
            assert_eq!(system.run(&sh), ran(0, FIRST, ""), "{sh:?}: {what}");
        }
    }
}

#[test]
fn without_an_etc_crypttab_no_line_is_missed() {
    for sh in shells() {
        let system = TabSystem::new(&[(EL10, Some(TAB_SWAP))], "");
        system.s.write("generic", "");
        system.s.remove("etc/crypttab");
        let r = system.run(&sh);
        assert_eq!((r.status, &*r.out), (Some(0), FIRST), "{sh:?}: {r:?}");
        assert_lacks!(r.err, "warning");
    }
}

/// The step still succeeds.
#[test]
fn a_line_whose_device_dracut_cant_be_given_is_named() {
    // autorewritten
    let kernels_names =
        "a /dev/nvme0n1p4 none\nluks-aaaa UUID=aaaa none x-initrd.attach\nb /dev/sdz9 none\n";
    for (tab, may_ask, not_found) in [
        ("x UUID=dddd none\n", "", "x (/dev/disk/by-uuid/dddd)"),
        ("x /dev/shm/file none\n", "x (/dev/shm/file)", ""),
        ("x FOO=bbbb none\n", "", "x (FOO=bbbb)"),
        // A kernel's name may be another disk's here.
        (kernels_names, "a (/dev/nvme0n1p4)", "b (/dev/sdz9)"),
        (
            "x UUID=dddd none\ny UUID=eeee none\n",
            "",
            "x (/dev/disk/by-uuid/dddd), y (/dev/disk/by-uuid/eeee)",
        ),
        (
            "x /dev/shm/file none\ny /dev/nvme0n1p4 none\n",
            "x (/dev/shm/file), y (/dev/nvme0n1p4)",
            "",
        ),
    ] {
        let mut said = String::new();
        for (lines, why) in [(may_ask, MAY_ASK), (not_found, "device not found")] {
            if !lines.is_empty() {
                said += &tab_warning("of kernel 6.12.0-1", lines, why);
            }
        }
        for sh in shells() {
            let system = TabSystem::new(&[(EL10, Some(tab))], tab);
            assert_eq!(system.run(&sh), ran(0, FIRST, &said), "{sh:?}: {tab}");
        }
    }
}

/// With tabs, a comment, blank lines and no newline at the end.
#[test]
fn a_crypttab_line_names_its_device_in_any_form() {
    // autorewritten
    let label_is_lost = tab_warning(
        "of kernel 6.12.0-1",
        "luks-bbbb (/dev/disk/by-label/swap)",
        MAY_ASK,
    );
    for (device, said) in [
        ("UUID=bbbb", ""),
        ("/dev/disk/by-uuid/bbbb", ""),
        ("PARTUUID=bbbb-04", ""),
        ("PARTLABEL=swap", ""),
        ("ID=nvme-x-part4", ""),
        ("/dev/disk/by-label/swap", ""),
        ("/dev/md127", ""),
        // 90crypt doesn't follow LABEL=: the line stays lost.
        ("LABEL=swap", &*label_is_lost),
    ] {
        let tab = format!("# swap\n\n \t# x\nluks-bbbb\t{device}\tnone\tdiscard");
        for sh in shells() {
            let system = TabSystem::new(&[(EL10, Some(&tab))], &tab);
            let runs = format!("{FIRST}{SECOND}");
            assert_eq!(system.run(&sh), ran(0, &runs, said), "{sh:?}: {device}");
        }
    }
}

/// The swap's LUKS container on an LV, 253:1, whose PV is 259:5: dracut is
/// given both, and the PV's disk.  But the kernel's name for the LV may be
/// another device's here: that line is only named.
#[test]
fn a_logical_volume_is_given_with_what_is_under_it() {
    // autorewritten
    let with_devices = format!(
        "{FIRST}[--force][--kver][6.12.0-1][--add-device][253:1][--add-device][259:0][--add-device][259:5]\n"
    );
    let dm_1_is_lost = tab_warning("of kernel 6.12.0-1", "luks-bbbb (/dev/dm-1)", MAY_ASK);
    for (device, runs, said) in [
        ("/dev/mapper/vg-swap", &*with_devices, ""),
        ("/dev/vg/swap", &with_devices, ""),
        ("/dev/dm-1", FIRST, &dm_1_is_lost),
    ] {
        let tab = format!("luks-bbbb {device} none discard\n");
        for sh in shells() {
            let system = TabSystem::new(&[(EL10, Some(&tab))], &tab);
            let s = &system.s;
            s.write("devs", &format!("{device} 253:1 61b0 fd 1\n"));
            let lv = "sys/devices/virtual/block/dm-1";
            s.write(&format!("{lv}/dm/name"), "vg-swap\n");
            std::fs::create_dir_all(s.at(&format!("{lv}/slaves"))).unwrap();
            let pv = std::fs::canonicalize(s.at("sys/dev/block/259:5")).unwrap();
            symlink(pv, s.at(&format!("{lv}/slaves/nvme0n1p5"))).unwrap();
            symlink(s.at(lv), s.at("sys/dev/block/253:1")).unwrap();
            assert_eq!(system.run(&sh), ran(0, runs, said), "{sh:?}: {device}");
        }
    }
}

fn swaps_line_is_lost() -> String {
    let line = "luks-bbbb (/dev/disk/by-uuid/bbbb)";
    tab_warning("of kernel 6.12.0-1", line, MAY_ASK)
}

#[test]
fn a_dracut_without_add_device_makes_the_first_image_again() {
    for sh in shells() {
        let system = TabSystem::new(&[(EL10, Some(TAB_SWAP))], TAB_EL10);
        system.s.write("old", "");
        let runs = format!("{FIRST}{SECOND}{FIRST}");
        let said = format!("unrecognized option\n{}", swaps_line_is_lost());
        assert_eq!(system.run(&sh), ran(0, &runs, &said), "{sh:?}");
        assert_eq!(system.crypttab_in(EL10), TAB_ROOT, "{sh:?}");
    }
}

/// The remade image isn't host-only any more, say.  One warning, for that
/// kernel alone.
#[test]
fn a_line_still_lost_after_the_second_run_is_named() {
    // autorewritten
    for sh in shells() {
        let images = [(EL10, Some(TAB_SWAP)), ("6.12.0-2", Some(""))];
        let system = TabSystem::new(&images, TAB_EL10);
        system.s.write("generic", "");
        let runs = format!("{FIRST}{SECOND}[--force][--kver][6.12.0-2]\n");
        assert_eq!(
            system.run(&sh),
            ran(0, &runs, &swaps_line_is_lost()),
            "{sh:?}"
        );
    }
}

#[test]
fn dracuts_failure_at_the_first_run_is_the_steps() {
    for sh in shells() {
        let system = TabSystem::new(&[(EL10, Some(TAB_SWAP))], TAB_EL10);
        system.s.write("fail", "");
        assert_eq!(system.run(&sh), ran(3, FIRST, ""), "{sh:?}");
    }
}

/// The second and the fallback too, in all three scripts.
#[test]
fn every_run_for_a_crypttab_keeps_the_modules_and_the_resume() {
    // autorewritten
    let keep = "[--add-drivers][ x][--add][resume][--include][ resume=/dev/mapper/luks-bbbb ][/etc/cmdline.d/95resume.conf]";
    let devices = "[--add-device][259:0][--add-device][259:4]";
    let runs = |start: &str, end: &str| {
        let line = |devices: &str| format!("{start}{keep}{devices}{end}\n");
        [line(""), line(devices), line("")].concat()
    };
    let name = "initramfs-6.12.0-1.img";
    let system = |key: &str| {
        let system = TabSystem::new(&[(EL10, None)], TAB_EL10);
        let s = &system.s;
        s.write(&format!("img/{key}"), TAB_SWAP);
        let module = format!("lib/modules/{EL10}/kernel/x.ko");
        s.write("listing", &listing(&["crypt", "resume"], &[&module]));
        s.write("resume", " resume=/dev/mapper/luks-bbbb ");
        s.write("old", "");
        system
    };
    for sh in shells() {
        let r = system(EL10).run(&sh);
        assert_eq!(r.out, runs("[--force][--kver][6.12.0-1]", ""), "{sh:?}");
        for script in [DRACUT_ONE_IMAGE_TAB, DRACUT_ONE_IMAGE_KEEP_MODE_TAB] {
            let r = system(name).run_one_image(&sh, script, name);
            let end = format!("[/boot/{name}][{EL10}]");
            assert_eq!(r.out, runs("[--force]", &end), "{sh:?}");
        }
    }
}

/// Gentoo's, read by its path.
#[test]
fn one_image_keeps_its_crypttab_lines() {
    // autorewritten
    let name = "initramfs-6.12.0-1.img";
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    let first = format!("[--force][/boot/{name}][{EL10}]\n");
    let second =
        format!("[--force][--add-device][259:0][--add-device][259:4][/boot/{name}][{EL10}]\n");
    for (crypttab, runs) in [(&*both, format!("{first}{second}")), (TAB_ROOT, first)] {
        for sh in shells() {
            let system = TabSystem::new(&[(name, Some(crypttab))], TAB_EL10);
            let r = system.run_one_image(&sh, DRACUT_ONE_IMAGE_TAB, name);
            assert_eq!(r, ran(0, &runs, ""), "{sh:?}");
            assert_eq!(system.crypttab_in(name), crypttab, "{sh:?}");
        }
    }
}

/// `TabSystem` whose dracut also writes the image itself, the argument before
/// the last, under its umask 077, and fails from its second run on with
/// $R/fail-later; and whose chown prints the owner it is given.
fn tab_system_of_a_real_image(name: &str, crypttab: Option<&str>) -> TabSystem {
    // autorewritten
    let mut system = TabSystem::new(&[(name, crypttab)], TAB_EL10);
    let tab = &system.bin;
    let bin = system.s.fakes(&[
        ("lsinitrd", &format!("exec {tab}/lsinitrd \"$@\"")),
        (
            "dracut",
            &format!(
                "(umask 077; for a; do i=$z; z=$a; done; rm -f \"$i\"; echo new > \"$i\")\n\
                 if [ -e \"$R/fail-later\" ]; then [ ! -e \"$R/ran\" ] || : > \"$R/fail\"; : > \"$R/ran\"; fi\n\
                 exec {tab}/dracut \"$@\""
            ),
        ),
        (
            "stat",
            &format!("[ \"$1 $2\" != '-c %a %u:%g' ] || exec /usr/bin/stat \"$@\"; exec {tab}/stat \"$@\""),
        ),
        ("chown", "echo \"chown $1\"; exec /usr/bin/chown \"$@\""),
    ]);
    system.bin = bin;
    system
}

/// `DRACUT_ONE_IMAGE_KEEP_MODE_TAB` for the image $R/NAME.
fn keep_mode_tab(name: &str) -> String {
    let script = tab_script(DRACUT_ONE_IMAGE_KEEP_MODE_TAB, 6);
    format!("set -- {EL10} \"$R/{name}\"; {script}")
}

/// After dracut's last run, whichever that is; nothing after a failure.
#[test]
fn an_image_remade_for_its_crypttab_gets_back_its_mode_and_owner() {
    // autorewritten
    let name = "initramfs-6.12.0-1.img";
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    let devices = "[--add-device][259:0][--add-device][259:4]";
    let of_line = "luks-bbbb (/dev/disk/by-uuid/bbbb)";
    for (what, crypttab, file, runs, status, says_lost) in [
        ("one run", TAB_ROOT, "", &[""][..], 0, false),
        ("no crypttab", "", "", &[""], 0, false),
        ("two runs", &both, "", &["", devices], 0, false),
        ("no --add-device", &both, "old", &["", devices, ""], 0, true),
        ("it fails", &both, "fail", &[""], 3, false),
        (
            "only the first works",
            &both,
            "fail-later",
            &["", devices, ""],
            3,
            false,
        ),
    ] {
        for sh in shells() {
            for mode in [0o644, 0o640] {
                let case = format!("{sh:?}: {what}, {mode:o}");
                let TabSystem { s, bin } = tab_system_of_a_real_image(name, Some(crypttab));
                if !file.is_empty() {
                    s.write(file, "");
                }
                s.write(name, "old");
                s.set_mode(name, mode);
                let owner = |m: std::fs::Metadata| format!("{}:{}", m.uid(), m.gid());
                let owned_by = owner(std::fs::metadata(s.at(name)).unwrap());

                let r = s.run(&sh, &keep_mode_tab(name), &bin);
                let image = s.at(name).display().to_string();
                let run = |devices: &&str| format!("[--force]{devices}[{image}][{EL10}]\n");
                let mut out: String = runs.iter().map(run).collect();
                if status == 0 {
                    out += &format!("chown {owned_by}\n");
                }
                assert_eq!((r.status, &r.out), (Some(status), &out), "{case}: {r:?}");
                let lost = tab_warning(&image, of_line, MAY_ASK);
                assert_eq!(r.err.contains(&lost), says_lost, "{case}: {r:?}");
                assert_eq!(r.err.contains("warning"), says_lost, "{case}: {r:?}");

                assert_eq!(s.read(name), "new\n", "{case}");
                let left = if status == 0 { mode } else { 0o600 };
                assert_eq!(s.mode(name), left, "{case}");
                assert_eq!(
                    owner(std::fs::metadata(s.at(name)).unwrap()),
                    owned_by,
                    "{case}"
                );
                if what == "two runs" {
                    assert_eq!(s.read(&format!("img/{name}")), both, "{case}");
                }
            }
        }
    }
}

/// None was there before, or a link was, which could lead to another file.
#[test]
fn an_image_that_was_no_file_keeps_dracuts_mode_and_isnt_chowned() {
    // autorewritten
    let name = "initramfs-6.12.0-1.img";
    for is_link in [false, true] {
        let TabSystem { s, bin } = tab_system_of_a_real_image(name, None);
        if is_link {
            s.write("elsewhere.img", "old");
            symlink("elsewhere.img", s.at(name)).unwrap();
        }
        let r = s.run(SH, &keep_mode_tab(name), &bin);
        assert_eq!(r.status, Some(0), "{r:?}");
        assert_lacks!(r.out, "chown");
        assert_eq!(s.mode(name), 0o600);
    }
}
