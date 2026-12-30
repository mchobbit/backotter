//! Red Hat's mkinitrd 6 (`PCLinuxOS`): the initramfs generator whose images
//! have nash as their init; part of `crate::boot`, which re-exports it.

use super::{Package, has_package, parse_shell_assignments};
use crate::json::{Obj, Value};
use crate::sys::{Sys, natural_cmp};

/// The generator's name in `boot.initramfs`.  Never plain `mkinitrd`:
/// that is Slackware's, another program with the same name.
pub(crate) const MKINITRD_RH: &str = "mkinitrd-rh";
/// mkinitrd's own configuration, a shell file it sources.
const SYSCONFIG_MKINITRD: &str = "/etc/sysconfig/mkinitrd";
/// installkernel's, whose INITRDOPTS a kernel update's mkinitrd gets.
pub(crate) const SYSCONFIG_INSTALLKERNEL: &str = "/etc/sysconfig/installkernel";

/// How a nash init begins (options may come after it).
const NASH_INIT: &str = "#!/bin/nash";

/// Prints the first line of the init in an image (`$1`): mkinitrd 6 packs
/// `cpio -H newc | gzip -9` (`--nocompress` leaves out the gzip; with -f gzip
/// passes such an image through).  It prints nothing where it finds no init,
/// or there is no gzip or cpio: the status is head's.
pub(crate) const FIRST_LINE_OF_INIT: &str =
    "gzip -dcf -- \"$1\" | cpio -i --quiet --to-stdout init | head -n 1";

/// The installed mkinitrd, when it is Red Hat's: the `mkinitrd` package's
/// shell script that writes a nash init.  Other distributions' `mkinitrd`
/// is a link to dracut, or Slackware's.
fn script(sys: &Sys, packages: &[Package]) -> Option<&'static str> {
    if !has_package(packages, "mkinitrd") {
        return None;
    }
    let is_red_hats = |text: String| text.starts_with("#!") && text.contains(NASH_INIT);
    ["/sbin/mkinitrd", "/usr/sbin/mkinitrd"]
        .into_iter()
        .find(|path| sys.read(path).is_some_and(is_red_hats))
}

/// What made the image at PATH: `nash` (mkinitrd), `dracut`, `other`
/// (neither), or None when no init could be read from it.  Dracut's own
/// lsinitrd tells its images, those too in which cpio found no init.
fn made_by(sys: &Sys, packages: &[Package], path: &str) -> Option<&'static str> {
    // autorewritten
    let init = sys.run("sh", &["-c", FIRST_LINE_OF_INIT, "sh", path])?;
    let is_dracuts = || {
        has_package(packages, "dracut")
            && sys
                .run("lsinitrd", &[path])
                .is_some_and(|said| said.lines().any(|l| l.starts_with("dracut modules:")))
    };
    if init.starts_with(NASH_INIT) {
        Some("nash")
    } else if is_dracuts() {
        Some("dracut")
    } else if init.trim().is_empty() {
        None
    } else {
        Some("other")
    }
}

/// Red Hat's mkinitrd's generator, then the `boot.initramfs` fields only it
/// has: `mkinitrd_rh` (the script; `initrdopts`, installkernel's
/// INITRDOPTS; `images`, each /boot/initrd-K.img that has a
/// /boot/vmlinuz-K, with what made it), and `evidence`.  None when it isn't
/// installed.
///
/// With dracut installed beside it (it's in `PCLinuxOS`'s repo), the images
/// say which of the two makes them: the running kernel's, else the newest one
/// that could be read.  When none could, it's mkinitrd, which bootloader-config
/// calls by name.
pub(super) fn mkinitrd_rh(
    sys: &Sys,
    packages: &[Package],
) -> Option<(&'static str, Vec<(&'static str, Value)>)> {
    // autorewritten
    let script = script(sys, packages)?;
    let mut evidence = vec![format!(
        "{script} is Red Hat's mkinitrd, whose images have nash as their init"
    )];

    if let Some(text) = sys.read(SYSCONFIG_MKINITRD) {
        let set = parse_shell_assignments(&text);
        let names: Vec<&str> = set.iter().map(|(name, _)| name.as_str()).collect();
        evidence.push(if names.is_empty() {
            format!("{SYSCONFIG_MKINITRD} sets nothing")
        } else {
            format!("{SYSCONFIG_MKINITRD} sets {}", names.join(", "))
        });
    }

    let initrdopts = sys.read(SYSCONFIG_INSTALLKERNEL).and_then(|text| {
        parse_shell_assignments(&text)
            .into_iter()
            .find_map(|(name, value)| (name == "INITRDOPTS").then_some(value))
    });
    evidence.push(match &initrdopts {
        Some(opts) => format!("{SYSCONFIG_INSTALLKERNEL} has INITRDOPTS={opts:?}"),
        None => format!("{SYSCONFIG_INSTALLKERNEL} has no INITRDOPTS"),
    });

    let images = images(sys, packages);
    evidence.extend(images.iter().map(|(kernel, made_by)| {
        let verdict = match made_by {
            Some("nash") => "has a nash init: mkinitrd made it",
            Some("dracut") => "is dracut's",
            Some(_) => "has no nash init: mkinitrd didn't make it",
            None => "couldn't be read",
        };
        format!("/boot/initrd-{kernel}.img {verdict}")
    }));

    let running = sys.read_trim("/proc/sys/kernel/osrelease");
    let of_running = images
        .iter()
        .find(|(kernel, _)| running.as_ref() == Some(kernel))
        .and_then(|(_, made_by)| *made_by);
    let newest = || images.iter().rev().find_map(|(_, made_by)| *made_by);
    let (generator, why) = match of_running.or_else(newest) {
        Some("dracut") => ("dracut", "the images it made are the ones that boot"),
        Some("nash") => (MKINITRD_RH, "the images that boot are mkinitrd's"),
        _ => (
            MKINITRD_RH,
            "no image says which tool made it, and bootloader-config runs mkinitrd",
        ),
    };
    if has_package(packages, "dracut") {
        evidence.push(format!("dracut is installed too; {why}"));
    }

    let images: Vec<Value> = images
        .into_iter()
        .map(|(kernel, made_by)| {
            Obj::new()
                .set("kernel", kernel)
                .set("made_by", made_by)
                .build()
        })
        .collect();
    let found = Obj::new()
        .set("script", script)
        .set("initrdopts", initrdopts)
        .set("images", images)
        .build();
    Some((
        generator,
        vec![("mkinitrd_rh", found), ("evidence", evidence.into())],
    ))
}

/// The kernels that have both /boot/initrd-K.img and /boot/vmlinuz-K, each with
/// what made its image (`made_by`).  They are in the natural order of their
/// versions, whose last counts as the newest.
fn images(sys: &Sys, packages: &[Package]) -> Vec<(String, Option<&'static str>)> {
    // autorewritten
    let names = sys.list("/boot");
    let mut kernels: Vec<&str> = names
        .iter()
        .filter_map(|name| name.strip_prefix("initrd-")?.strip_suffix(".img"))
        .filter(|kernel| sys.is_file(&format!("/boot/vmlinuz-{kernel}")))
        .collect();
    // The list's own order is that of the whole names: 6.1.img is after
    // 6.1-rc1.img there.
    kernels.sort_by(|a, b| natural_cmp(a, b));
    kernels
        .into_iter()
        .map(|kernel| {
            let by = made_by(sys, packages, &format!("/boot/initrd-{kernel}.img"));
            (kernel.to_string(), by)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// The command that asks for the first line of an image's init, but for the
    /// image's name at its end.
    const ASK_INIT: &str =
        "sh -c gzip -dcf -- \"$1\" | cpio -i --quiet --to-stdout init | head -n 1 sh";
    const NASH: &str = "#!/bin/nash\n";
    const DRACUTS: &str = "Image: /boot/initrd: 30M\n========\n\ndracut modules:\nbase\n";

    /// `PCLinuxOS` as a dump of it finds it.
    struct System {
        tree: Tree,
        runner: FakeRunner,
        packages: Vec<Package>,
    }

    impl System {
        fn new(packages: &[&str]) -> Self {
            // autorewritten
            let tree = Tree::new("mkinitrd-rh");
            tree.file(
                "/sbin/mkinitrd",
                "#!/bin/bash\necho \"#!/bin/nash\" > $RCFILE\n",
            );
            let packages = packages.iter().map(|name| Package::new(*name, "1", ""));
            Self {
                tree,
                runner: FakeRunner::default(),
                packages: packages.collect(),
            }
        }

        /// A kernel with its image, whose init begins with INIT (None: it can't
        /// be asked), and of which lsinitrd says SAYS.
        fn kernel(mut self, kernel: &str, init: Option<&str>, says: Option<&str>) -> Self {
            // autorewritten
            let image = format!("/boot/initrd-{kernel}.img");
            self.tree.file(&image, "");
            self.tree.file(&format!("/boot/vmlinuz-{kernel}"), "");
            for (ask, answer) in [(ASK_INIT, init), ("lsinitrd", says)] {
                if let Some(answer) = answer {
                    self.runner = self.runner.with(&format!("{ask} {image}"), answer);
                }
            }
            self
        }

        fn running(self, kernel: &str) -> Self {
            let file = "/proc/sys/kernel/osrelease";
            self.tree.file(file, format!("{kernel}\n"));
            self
        }

        fn dump(self) -> Option<Dump> {
            // autorewritten
            let calls = self.runner.calls.clone();
            let sys = Sys::new(self.tree.root(), Box::new(self.runner), true);
            let (generator, fields) = mkinitrd_rh(&sys, &self.packages)?;
            let [("mkinitrd_rh", fields), ("evidence", evidence)] = &fields[..] else {
                panic!("{fields:?}");
            };
            let evidence = evidence.as_array().unwrap().iter();
            Some(Dump {
                generator,
                fields: fields.compact(),
                evidence: evidence.map(|e| e.as_str().unwrap().to_string()).collect(),
                calls: calls.take(),
            })
        }
    }

    struct Dump {
        generator: &'static str,
        fields: String,
        evidence: Vec<String>,
        calls: Vec<String>,
    }

    #[test]
    fn pclinuxos_as_installed() {
        // autorewritten
        let s = System::new(&["mkinitrd", "nash"])
            .kernel("6.18.65-pclos1", Some(NASH), None)
            .kernel("6.18.9-pclos1", Some(NASH), None)
            .running("6.18.65-pclos1");
        s.tree.file("/etc/sysconfig/mkinitrd", "# MODULES=\n").file(
            "/etc/sysconfig/installkernel",
            "# For mkinitrd\nINITRDOPTS=\"--with nvmet --with 'x'\"\n",
        );
        let d = s.dump().unwrap();
        assert_eq!(d.generator, "mkinitrd-rh");
        assert_eq!(
            d.fields,
            r#"{"script":"/sbin/mkinitrd","initrdopts":"--with nvmet --with 'x'","images":[{"kernel":"6.18.9-pclos1","made_by":"nash"},{"kernel":"6.18.65-pclos1","made_by":"nash"}]}"#
        );
        assert_eq!(
            d.evidence,
            [
                "/sbin/mkinitrd is Red Hat's mkinitrd, whose images have nash as their init",
                "/etc/sysconfig/mkinitrd sets nothing",
                "/etc/sysconfig/installkernel has INITRDOPTS=\"--with nvmet --with 'x'\"",
                "/boot/initrd-6.18.9-pclos1.img has a nash init: mkinitrd made it",
                "/boot/initrd-6.18.65-pclos1.img has a nash init: mkinitrd made it",
            ]
        );
        assert_eq!(
            d.calls,
            ["6.18.9", "6.18.65"].map(|k| format!("{ASK_INIT} /boot/initrd-{k}-pclos1.img"))
        );
    }

    /// The `mkinitrd` of other distributions is another program, or a link.
    #[test]
    fn only_red_hats_mkinitrd() {
        // autorewritten
        let red_hats = "#!/bin/sh\necho '#!/bin/nash'\n";
        let (sbin, usr_sbin) = ("/sbin/mkinitrd", "/usr/sbin/mkinitrd");
        for (packages, in_sbin, in_usr_sbin, script) in [
            ("mkinitrd", red_hats, "", Some(sbin)),
            ("mkinitrd", "", red_hats, Some(usr_sbin)),
            ("mkinitrd", red_hats, red_hats, Some(sbin)),
            ("mkinitrd", "#!/bin/sh\n", red_hats, Some(usr_sbin)),
            ("mkinitrd", "\x7fELF #!/bin/nash", "", None),
            ("mkinitrd", "#!/bin/sh\n# No /bin/nash.\n", "", None),
            ("mkinitrd", "", "", None),
            ("mkinitrd-tools", red_hats, "", None),
            ("dracut nash", red_hats, "", None),
            ("", red_hats, "", None),
        ] {
            let names: Vec<&str> = packages.split_whitespace().collect();
            let s = System::new(&names).kernel("6.6", Some(NASH), None);
            let calls = s.runner.calls.clone();
            std::fs::remove_file(s.tree.p(sbin)).unwrap();
            for (path, text) in [(sbin, in_sbin), (usr_sbin, in_usr_sbin)] {
                if !text.is_empty() {
                    s.tree.file(path, text);
                }
            }
            let d = s.dump();
            let case = format!("{packages} {in_sbin} {in_usr_sbin}");
            assert_eq!(d.is_some(), script.is_some(), "{case}");
            if let (Some(d), Some(script)) = (d, script) {
                let fields = format!(r#"{{"script":"{script}","initrdopts":null,"#);
                assert!(d.fields.starts_with(&fields), "{case}: {}", d.fields);
                assert!(d.evidence[0].starts_with(script), "{:?}", d.evidence);
            } else {
                assert!(calls.take().is_empty(), "{case}: another's images");
            }
        }
    }

    #[test]
    fn what_its_configuration_sets() {
        // autorewritten
        let (own, kernels) = ("/etc/sysconfig/mkinitrd", "/etc/sysconfig/installkernel");
        for (file, text, evidence, initrdopts) in [
            (own, "", "/etc/sysconfig/mkinitrd sets nothing", "null"),
            (own, "A=1\n", "/etc/sysconfig/mkinitrd sets A", "null"),
            (
                own,
                "B=1\n# C=2\nexport A=\"x y\"\nINITRDOPTS=z\n",
                "/etc/sysconfig/mkinitrd sets B, A, INITRDOPTS",
                "null",
            ),
            (
                kernels,
                "XINITRDOPTS=a\nINITRDOPTS=b\nINITRDOPTS=\n",
                "/etc/sysconfig/installkernel has INITRDOPTS=\"\"",
                "\"\"",
            ),
            (
                kernels,
                "#INITRDOPTS=a\nINITRDOPTS_OLD=b\n",
                "/etc/sysconfig/installkernel has no INITRDOPTS",
                "null",
            ),
        ] {
            let s = System::new(&["mkinitrd"]);
            s.tree.file(file, text);
            let d = s.dump().unwrap();
            assert!(
                d.evidence[1..].iter().any(|e| e == evidence),
                "{text}: {:?}",
                d.evidence
            );
            // (Without its own file nothing is said of that.)
            assert_eq!(d.evidence.len(), if file == own { 3 } else { 2 });
            let initrdopts = format!(r#""initrdopts":{initrdopts},"images":[]"#);
            assert!(d.fields.contains(&initrdopts), "{text}: {}", d.fields);
        }
    }

    /// Images of kernels that are gone, copies (rebuild-initrds leaves `.old`
    /// ones), and what dracut names by its own rule are none; the kernels go by
    /// their numbers.
    #[test]
    fn the_images_of_the_kernels_that_are_there() {
        // autorewritten
        let mut s = System::new(&["mkinitrd"]);
        for kernel in ["6.6-2", "6.18.1", "6.6", "6.6.1"] {
            s = s.kernel(kernel, Some(NASH), None);
        }
        for file in [
            "initrd-6.6.img.old",
            "vmlinuz-6.6.img.old",
            "initrd-5.1.img",
            "initramfs-6.6.img",
            "initrd-6.7",
            "xinitrd-6.7.img",
            "vmlinuz-6.7",
            "vmlinuz-6.8",
            "initrd-6.9.img",
            "vmlinuz-6.9/x",
        ] {
            s.tree.file(&format!("/boot/{file}"), "");
        }
        let images = ["6.6", "6.6-2", "6.6.1", "6.18.1"];
        assert_eq!(
            s.dump().unwrap().calls,
            images.map(|k| format!("{ASK_INIT} /boot/initrd-{k}.img"))
        );
    }

    /// What made an image: its init says, and where that isn't nash lsinitrd,
    /// which only dracut has.
    #[test]
    fn what_made_an_image() {
        // autorewritten
        let sh = "#!/bin/sh\n";
        let says = Some(DRACUTS);
        let no_word = Some("dracut: none\nno dracut modules:\n");
        let nash = ("\"nash\"", "has a nash init: mkinitrd made it");
        let dracuts = ("\"dracut\"", "is dracut's");
        let other = ("\"other\"", "has no nash init: mkinitrd didn't make it");
        let unread = ("null", "couldn't be read");
        for (init, says, dracut, (made_by, evidence), asks_dracut) in [
            (Some(NASH), says, true, nash, false),
            (Some("#!/bin/nash --force\n"), says, true, nash, false),
            (Some(sh), says, true, dracuts, true),
            (Some(""), says, true, dracuts, true),
            (Some(sh), says, false, other, false),
            (Some(sh), no_word, true, other, true),
            (Some(sh), None, true, other, true),
            (Some(" #!/bin/nash\n"), None, false, other, false),
            (Some(" \n"), None, true, unread, true),
            (None, says, true, unread, false),
        ] {
            let packages = ["mkinitrd", "dracut"];
            let s = System::new(&packages[..if dracut { 2 } else { 1 }]);
            let d = s.kernel("6.6", init, says).dump().unwrap();
            let case = format!("{init:?} {says:?} {dracut}");
            let image = format!(r#"[{{"kernel":"6.6","made_by":{made_by}}}]"#);
            assert!(d.fields.contains(&image), "{case}: {}", d.fields);
            assert_eq!(
                d.evidence[2],
                format!("/boot/initrd-6.6.img {evidence}"),
                "{case}"
            );
            let mut calls = vec![format!("{ASK_INIT} /boot/initrd-6.6.img")];
            if asks_dracut {
                calls.push("lsinitrd /boot/initrd-6.6.img".into());
            }
            assert_eq!(d.calls, calls, "{case}");
        }
    }

    /// With dracut beside mkinitrd the running kernel's image tells which of
    /// them it is, else the newest that could be read.
    #[test]
    fn the_images_that_boot_tell_the_generator() {
        // autorewritten
        let nash = (Some(NASH), None);
        let dracut = (Some(""), Some(DRACUTS));
        let other = (Some("#!/bin/sh\n"), None);
        let unread = (None, None);
        let ours = ("mkinitrd-rh", "the images that boot are mkinitrd's");
        let dracuts = ("dracut", "the images it made are the ones that boot");
        let neither = (
            "mkinitrd-rh",
            "no image says which tool made it, and bootloader-config runs mkinitrd",
        );
        for (old, new, running, (generator, why)) in [
            (nash, dracut, "6.6.10", ours),
            (nash, dracut, "6.18", dracuts),
            (dracut, nash, "6.6.10", dracuts),
            (dracut, nash, "6.6.1", ours),
            (nash, dracut, "6.6.1", dracuts),
            (dracut, unread, "6.18", dracuts),
            (nash, unread, "6.6.1", ours),
            (unread, nash, "6.6.10", ours),
            (other, dracut, "6.6.10", neither),
            (dracut, other, "", neither),
            (unread, unread, "6.6.10", neither),
        ] {
            let s = System::new(&["mkinitrd", "dracut"])
                .kernel("6.6.10", old.0, old.1)
                .kernel("6.18", new.0, new.1)
                .running(running);
            let d = s.dump().unwrap();
            let case = format!("{old:?} {new:?} {running}");
            assert_eq!(d.generator, generator, "{case}");
            let why = format!("dracut is installed too; {why}");
            assert_eq!(d.evidence.last(), Some(&why), "{case}");
        }
        // The running kernel's by its whole name, neither the first nor the last.
        let s = System::new(&["mkinitrd", "dracut"])
            .kernel("6.6", Some(NASH), None)
            .kernel("6.6-2", Some(""), Some(DRACUTS))
            .kernel("6.18", Some(NASH), None)
            .running("6.6-2");
        assert_eq!(s.dump().unwrap().generator, "dracut");
        // No image at all, and no word of the running kernel.
        let d = System::new(&["dracut", "mkinitrd"]).dump().unwrap();
        assert_eq!(d.generator, neither.0);
        assert!(d.evidence[2].ends_with(neither.1), "{:?}", d.evidence);
    }

    /// The command itself, on an image as mkinitrd packs it, gzipped and not.
    #[test]
    fn the_first_line_of_a_real_init() {
        // autorewritten
        use std::io::Write;
        use std::process::Command;
        let version = |tool: &str| {
            let out = Command::new(tool).arg("--version").output();
            out.map_or_else(
                |_| String::new(),
                |out| String::from_utf8_lossy(&out.stdout).into_owned(),
            )
        };
        if !version("cpio").contains("GNU cpio") || version("gzip").is_empty() {
            // (Not eprintln!, whose text a test that passes doesn't show.)
            let said = "FIRST_LINE_OF_INIT is not tested: no GNU cpio, or no gzip";
            writeln!(std::io::stderr(), "{said}").unwrap();
            return;
        }
        // An entry of a newc archive.
        let entry = |name: &str, mode: usize, data: &str| {
            let (size, name_size) = (data.len(), name.len() + 1);
            let fields = [1, mode, 0, 0, 1, 0, size, 0, 0, 0, 0, name_size, 0];
            let mut entry = b"070701".to_vec();
            entry.extend(fields.map(|field| format!("{field:08x}")).concat().bytes());
            for part in [format!("{name}\0"), data.to_string()] {
                entry.extend(part.bytes());
                entry.resize(entry.len().next_multiple_of(4), 0);
            }
            entry
        };
        let init = "#!/bin/nash\nmount -t proc /proc /proc\n";
        let image = [
            entry("bin/nash", 0o100_755, "not this\n"),
            entry("init", 0o100_755, init),
            entry("TRAILER!!!", 0, ""),
        ]
        .concat();
        let tree = Tree::new("mkinitrd-rh");
        tree.file("/plain image", image);
        let sh = |script: &str, path: &str| {
            let out = Command::new("sh")
                .args(["-c", script, "sh", path])
                .current_dir(tree.root())
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        sh("gzip -9 -c -- \"$1\" > packed", "plain image");
        for path in ["plain image", "packed"] {
            assert_eq!(sh(FIRST_LINE_OF_INIT, path), NASH, "{path}");
        }
    }
}
