//! Tests of commands/scripts.rs: `KaOS` (docs/design/kaos.md), both of Limine's
//! images, by linux's pacman hook or by dracut.

use super::scripts::{Ran, SH, System, listing, ran, under_r};
use super::{age, built_from, changed, one_entry, set, set_os, shells, signals, text, uefi_sample};
use crate::load::commands::scripts::{DRACUT_EACH_KERNEL, KAOS_DRACUT};
use crate::load::{Stage, shell_quote};
use crate::testutil::executable;
use std::os::unix::fs::symlink;

const KAOS_KERNEL: &str = "6.18.9-1-bkotest";
const KAOS_IMAGE: &str = "boot/initramfs-linux.img";
const KAOS_FALLBACK: &str = "boot/initramfs-linux-fallback.img";
const KAOS_VMLINUZ: &str = "boot/vmlinuz-linux";
const KAOS_HOOK: &str = "usr/share/libalpm/scripts/dracut-install";
const CONF_D: &str = "etc/dracut.conf.d";
const KEEP: &str = "etc/dracut.conf.d/zz-bko-holt-keep.conf";

/// The drop-in, as the hook or dracut finds it.
const KEPT: &str = "add_drivers+=\" xfs \"\nadd_dracutmodules+=\" resume \"\n";

/// Prints the drop-in and writes both images.
const HOOK: &str = r#"echo hook; cat "$R/etc/dracut.conf.d/zz-bko-holt-keep.conf" 2>/dev/null
echo new > "$R/boot/initramfs-linux.img"; echo new > "$R/boot/initramfs-linux-fallback.img""#;

/// Prints its arguments and the drop-in, and writes the image.
const KAOS_FAKE_DRACUT: &str = r#"echo "dracut $*"; cat "$R/etc/dracut.conf.d/zz-bko-holt-keep.conf" 2>/dev/null
for a; do case $a in -*) ;; *) echo new > "$a"; exit 0 ;; esac; done"#;

struct KaosSystem {
    s: System,
    /// What lsinitrd lists of the restored image; it fails without.
    listing: Option<String>,
}

impl KaosSystem {
    /// One kernel, with its images as old as the source, and no hook.  The
    /// image had the module xfs, one that isn't in the tree any more and
    /// dracut's resume module.
    fn new() -> Self {
        // autorewritten
        let xfs = format!("lib/modules/{KAOS_KERNEL}/kernel/fs/xfs/xfs.ko.zst");
        let gone = format!("lib/modules/{KAOS_KERNEL}/kernel/drivers/gone.ko.zst");
        // A directory with no kernel/ is no kernel's.
        let extra = "lib/modules/extramodules-6.18/x.ko";
        let s = System::new("kaos", &[&xfs, extra]);
        std::fs::create_dir_all(s.at(CONF_D)).unwrap();
        for f in [KAOS_IMAGE, KAOS_FALLBACK, KAOS_VMLINUZ] {
            s.write(f, "old");
            age(&s.at(f));
        }
        let files = [&*xfs, &gone, "usr/lib/dracut/hooks/resume"];
        let listing = Some(listing(&["crypt", "resume"], &files));
        Self { s, listing }
    }

    fn with_hook(hook: &str) -> Self {
        let system = Self::new();
        system.s.write(KAOS_HOOK, &format!("#!/bin/sh\n{hook}\n"));
        executable(system.s.at(KAOS_HOOK));
        system
    }

    /// `KAOS_DRACUT` run by SH, with PROGRAMS too.  However it ends, the times
    /// of /etc and dracut.conf.d stay, as does whether there is one; and the
    /// image's 95resume.conf isn't asked for, as dracut is
    /// --no-hostonly-cmdline here.
    #[track_caller]
    fn run_with(&self, sh: &[&str], programs: &[(&str, &str)]) -> Ran {
        // autorewritten
        let s = &self.s;
        let lsinitrd = match &self.listing {
            Some(text) => {
                format!("[ \"$1\" != -f ] || : > \"$R/asked-f\"\ncat <<'EOF'\n{text}EOF")
            }
            None => "exit 1".into(),
        };
        let fakes = [("dracut", KAOS_FAKE_DRACUT), ("lsinitrd", &*lsinitrd)];
        let bin = s.fakes(&[&fakes, programs].concat());
        let dirs = || [CONF_D, "etc"].map(|d| s.has(d).then(|| s.mtime(d)));
        for dir in [CONF_D, "etc"].iter().filter(|d| s.at(d).is_dir()) {
            age(&s.at(dir));
        }
        let was = dirs();
        let r = s.run(sh, &kaos_script(), &bin);
        assert_eq!(dirs(), was, "{r:?}");
        assert!(!s.has("asked-f"), "{r:?}");
        r
    }

    #[track_caller]
    fn run(&self) -> Ran {
        self.run_with(SH, &[])
    }
}

fn kaos_script() -> String {
    // autorewritten
    let places = [
        "/usr/share/",
        "/boot/",
        "/lib/modules",
        "=/etc/",
        " /etc",
        "\"/$p\"",
    ];
    under_r(KAOS_DRACUT, &places, 10)
}

#[test]
fn kaoss_images_are_made_by_dracut_without_the_hook() {
    // autorewritten
    let system = KaosSystem::new();
    let s = &system.s;
    let (image, fallback) = (s.at(KAOS_IMAGE), s.at(KAOS_FALLBACK));
    let runs = format!(
        "dracut -f --no-hostonly-cmdline {} --kver {KAOS_KERNEL}\n{KEPT}dracut -f --no-hostonly --no-hostonly-cmdline {} --kver {KAOS_KERNEL}\n{KEPT}",
        image.display(),
        fallback.display()
    );
    for sh in shells() {
        assert_eq!(system.run_with(&sh, &[]), ran(0, &runs, ""), "{sh:?}");
        assert_eq!([s.read(KAOS_IMAGE), s.read(KAOS_FALLBACK)], ["new\n"; 2]);
        assert!(!s.has(KEEP), "{sh:?}");
    }
}

/// These aren't the system's names for them, then: nothing is made.
#[test]
fn without_the_hook_each_of_linuxs_files_must_be_there() {
    // autorewritten
    for gone in [KAOS_VMLINUZ, KAOS_FALLBACK, KAOS_IMAGE] {
        let system = KaosSystem::new();
        system.s.remove(gone);
        let said = format!(
            "KaOS: no {}, and no {}: not linux's images to remake\n",
            system.s.at(KAOS_HOOK).display(),
            system.s.at(gone).display()
        );
        assert_eq!(system.run(), ran(1, "", &said), "{gone}");
        assert!(!system.s.has(gone), "{gone}");
        for other in [KAOS_IMAGE, KAOS_FALLBACK].iter().filter(|f| **f != gone) {
            assert_eq!(system.s.read(other), "old", "{gone}");
        }
    }
}

/// Which of them vmlinuz-linux is can't be told.
#[test]
fn without_the_hook_two_kernels_are_refused() {
    let system = KaosSystem::new();
    system.s.write("lib/modules/6.17.1-1/kernel/x.ko", "");
    let r = system.run();
    assert_eq!((r.status, &*r.out), (Some(1), ""), "{r:?}");
    assert_has!(r.err, "and 2 kernels with modules in ");
    assert_eq!(system.s.read(KAOS_IMAGE), "old");
}

#[test]
fn kaoss_hook_makes_both_images_and_finds_the_drop_in() {
    let system = KaosSystem::with_hook(HOOK);
    let kept = format!("hook\n{KEPT}");
    for sh in shells() {
        assert_eq!(system.run_with(&sh, &[]), ran(0, &kept, ""), "{sh:?}");
        assert!(!system.s.has(KEEP), "{sh:?}");
    }
}

#[test]
fn a_dracut_conf_d_made_for_the_drop_in_goes_with_it() {
    let system = KaosSystem::with_hook(HOOK);
    system.s.remove(CONF_D);
    assert_eq!(system.run(), ran(0, &format!("hook\n{KEPT}"), ""));
}

/// lsinitrd can't read a mkinitcpio image, or there is no dracut.
#[test]
fn an_unreadable_image_gives_no_drop_in() {
    let mut system = KaosSystem::with_hook(HOOK);
    system.listing = None;
    assert_eq!(system.run(), ran(0, "hook\n", ""));
}

#[test]
fn an_administrators_drop_in_of_that_name_stays() {
    // autorewritten
    let system = KaosSystem::with_hook(HOOK);
    system.s.write(KEEP, "# theirs\n");
    assert_eq!(system.run(), ran(0, "hook\n# theirs\n", ""));
    assert_eq!(system.s.read(KEEP), "# theirs\n");
    // A link that leads nowhere is someone's too.
    system.s.remove(KEEP);
    symlink("nowhere.conf", system.s.at(KEEP)).unwrap();
    assert_eq!(system.run(), ran(0, "hook\n", ""));
    assert!(system.s.at(KEEP).is_symlink());
}

#[test]
fn a_dracut_conf_d_that_isnt_a_directory_stays() {
    let system = KaosSystem::with_hook(HOOK);
    system.s.remove(CONF_D);
    system.s.write(CONF_D, "not a dir\n");
    assert_eq!(system.run(), ran(0, "hook\n", ""));
    assert_eq!(system.s.read(CONF_D), "not a dir\n");
}

/// dracut sources the drop-in as bash.  Every name is looked at, not the first
/// alone.
#[test]
fn a_module_name_that_bash_could_run_fails_the_step_first() {
    // autorewritten
    let mut system = KaosSystem::with_hook(HOOK);
    let module = format!("lib/modules/{KAOS_KERNEL}/kernel/fs/x\"y.ko.zst");
    system.s.write(&module, "");
    let xfs = format!("lib/modules/{KAOS_KERNEL}/kernel/fs/xfs/xfs.ko.zst");
    system.listing = Some(listing(&["crypt", "resume"], &[&xfs, &module]));
    let said = format!(
        "KaOS: a kernel module in {} has a name outside [A-Za-z0-9_-], not for {}\n",
        system.s.at(KAOS_IMAGE).display(),
        system.s.at(KEEP).display()
    );
    assert_eq!(system.run(), ran(1, "", &said));
    assert_eq!(system.s.read(KAOS_IMAGE), "old");
}

/// By an EXIT trap, which dash runs on no fatal signal, so the signals exit.
#[test]
fn a_signal_while_kaoss_hook_runs_leaves_no_drop_in() {
    // autorewritten
    let kept = format!("hook\n{KEPT}");
    for (signal, status) in signals() {
        for has_conf_d in [true, false] {
            for sh in shells() {
                let system = KaosSystem::with_hook(&format!("{HOOK}; kill -{signal} $PPID"));
                if !has_conf_d {
                    system.s.remove(CONF_D);
                }
                let r = system.run_with(&sh, &[]);
                let case = format!("{sh:?}: {signal}, {has_conf_d}");
                assert_eq!((r.status, &*r.out), (Some(status), &*kept), "{case}");
                assert!(!system.s.has(KEEP), "{case}");
            }
        }
    }
}

/// Before the cleanup would know to remove it, or after it has marked itself
/// done.
#[test]
fn a_signal_while_dracut_conf_d_is_made_or_removed_is_ignored() {
    // autorewritten
    let kept = format!("hook\n{KEPT}");
    for tool in ["mkdir", "rmdir"] {
        let stopped = format!("kill -TERM $PPID; exec /bin/{tool} \"$@\"");
        for sh in shells() {
            let system = KaosSystem::with_hook(HOOK);
            system.s.remove(CONF_D);
            let r = system.run_with(&sh, &[(tool, &stopped)]);
            assert_eq!((r.status, &*r.out), (Some(0), &*kept), "{sh:?}: {tool}");
        }
    }
}

/// Its status is its last command's: the image's own age tells.
#[test]
fn an_image_that_kaoss_hook_didnt_make_fails_the_step() {
    for (made, not_made) in [(KAOS_FALLBACK, KAOS_IMAGE), (KAOS_IMAGE, KAOS_FALLBACK)] {
        let system = KaosSystem::with_hook(&format!("false; echo new > \"$R/{made}\""));
        let said = format!("KaOS: {} wasn't remade\n", system.s.at(not_made).display());
        assert_eq!(system.run(), ran(1, "", &said));
    }
}

#[test]
fn kaoss_hooks_failure_is_the_steps() {
    let system = KaosSystem::with_hook("exit 5");
    assert_eq!(system.run(), ran(5, "", ""));
    assert!(!system.s.has(KEEP));
}

/// `KAOS_DRACUT` whichever generator the dump found, not dracut's own choice
/// of path; and Limine as restored, its NVRAM entry made again.
#[test]
fn a_plan_for_kaos_remakes_its_images_and_keeps_limine() {
    // autorewritten
    for generator in ["dracut", "mkinitcpio"] {
        let efi = one_entry("KaOS with Limine Bootloader", "\\limine\\BOOTX64.EFI");
        let mut dump = uefi_sample(&[], &efi);
        set_os(&mut dump, "kaos", "");
        set(&mut dump, "boot.esps.0.device", "vda1");
        set(&mut dump, "boot.esps.0.mounted_at", "/boot");
        let dump = changed(
            &dump,
            &[
                (
                    "boot.loader",
                    r#"{"name": "limine", "firmware": "uefi", "via_shim": false, "package": "limine"}"#,
                ),
                (
                    "boot.initramfs",
                    &format!(r#"{{"generator": "{generator}"}}"#),
                ),
                (
                    "boot.packages",
                    r#"{"dracut": "110-1", "limine": "10.6.3-1"}"#,
                ),
            ],
        );
        let b = built_from(&dump, &[]);
        assert_empty!(b.problems, "{generator}");
        let boot = text(b.stage(Stage::Boot));
        let kaos = shell_quote(KAOS_DRACUT);
        assert_has!(
            boot,
            format!("chroot /mnt/bko-target sh -c {kaos}\n"),
            "{generator}"
        );
        let each_kernel = shell_quote(DRACUT_EACH_KERNEL);
        for no in [&*each_kernel, "mkinitcpio -P", "--regenerate-all", "grub"] {
            assert_lacks!(boot, no, "{generator}");
        }
        assert_has!(
            boot,
            "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'KaOS with Limine Bootloader' --loader '\\limine\\BOOTX64.EFI'\n"
        );
        assert_has!(
            b.notes.join("\n"),
            "Limine: its EFI binary and limine.conf came back with the ESP; nothing to install"
        );
    }
}
