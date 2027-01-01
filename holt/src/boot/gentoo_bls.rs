//! Gentoo's systemd-boot layouts in the dump (docs/design/gentoo-finish.md
//! GF5 and GF8; load's side is load/gentoo_bls.rs).
//!
//! installkernel's `bls` layout: kernel-install puts each kernel and its
//! initramfs on the ESP, as ENTRY-TOKEN/KVER/linux and initrd, and a loader
//! entry names them; or on an XBOOTLDR at /boot, in the same directories.
//! /boot itself has none of them, so boot.kernels doesn't list
//! them; boot.gentoo.bls does.
//!
//! installkernel's `uki` layout with the distribution kernel's prebuilt
//! generic UKI (`generic-uki`), copied to the ESP's EFI/Linux as it is:
//! boot.gentoo.generic_uki says that such a kernel is installed.
//!
//! Both only on Gentoo, and only where there is something to say, so no
//! other dump changes.

use super::split_pf;
use crate::json::{Obj, Value};
use crate::sys::Sys;

/// Where kernel-install and bootctl read the entry token, which names the
/// ESP's kernel directories: the first of these that isn't empty (systemd's
/// boot-entry.c), else the machine ID is the token.
pub(crate) const ENTRY_TOKEN: [&str; 2] =
    ["/etc/kernel/entry-token", "/usr/lib/kernel/entry-token"];

/// boot.gentoo.bls: the kernels that installkernel's bls layout put on the
/// ESP, or the XBOOTLDR (/boot), mounted at `mount`, from the loader entries
/// read there, in `sd` (boot.systemd_boot): each whose path has kernel-install's shape,
/// /TOKEN/KVER/linux.  (A hand-written /EFI/gentoo/vmlinuz is one too: load
/// tells them apart by the token.)  None when no entry names such a kernel.
///
/// - `esp`: `mount`;
/// - `machine_id`: /etc/machine-id;
/// - `entry_token`: the first of `ENTRY_TOKEN`, null without one;
/// - `kernels`: `kernel_json` of each entry.
pub(crate) fn bls_json(sys: &Sys, mount: &str, sd: &Value) -> Option<Value> {
    // autorewritten
    let kernels: Vec<Value> = sd
        .get_arr("entries")?
        .iter()
        .filter_map(|entry| kernel_json(sys, mount, entry))
        .collect();
    if kernels.is_empty() {
        return None;
    }
    let machine_id = sys.read_trim("/etc/machine-id");
    let entry_token = ENTRY_TOKEN.iter().find_map(|path| sys.read_trim(path));
    Some(
        Obj::new()
            .set("esp", mount)
            .set("machine_id", machine_id)
            .set("entry_token", entry_token)
            .set("kernels", kernels)
            .build(),
    )
}

/// The kernel that a loader entry names.  None unless its `linux` is a path
/// of kernel-install's shape, /TOKEN/KVER/linux.  Paths are as the entry has
/// them, from the root of the ESP, which is mounted at `mount`.
///
/// - `entry`: the entry's file;
/// - `version`: KVER, by which kernel-install made the directory and
///   /lib/modules has the kernel; but in a directory made by hand
///   (/TOKEN/stable/linux) the entry's own `version`, where only that has
///   modules (bko-holt before 2026-12-30 had the entry's in every case,
///   though it is only text for the menu);
/// - `token`, `linux`: from the entry's `linux`;
/// - `initrd`: `own_initrd`, null without one, and `initrd_bytes`, its size;
/// - `modules_installed`: whether the version has its directory in
///   /lib/modules or /usr/lib/modules;
/// - `version_by_entry`: true where the version is the entry's own; no such
///   key otherwise.
fn kernel_json(sys: &Sys, mount: &str, entry: &Value) -> Option<Value> {
    // autorewritten
    let linux = entry.get_str("linux")?;
    let [token, kver, _] = components(linux)?[..] else {
        return None;
    };
    let initrd = own_initrd(entry, &format!("/{token}/{kver}/"));
    let initrd_bytes =
        initrd.and_then(|path| sys.file_size(&format!("{}{path}", mount.trim_end_matches('/'))));
    let has_modules = |version: &str| {
        ["/lib/modules", "/usr/lib/modules"]
            .iter()
            .any(|modules| sys.is_dir(&format!("{modules}/{version}")))
    };
    let own_modules = has_modules(kver);
    let by_entry = entry
        .get_str("version")
        .filter(|version| !own_modules && is_name(version) && has_modules(version));
    let mut kernel = Obj::new()
        .set("entry", entry.get_str("file"))
        .set("version", by_entry.unwrap_or(kver))
        .set("token", token)
        .set("linux", linux)
        .set("initrd", initrd)
        .set("initrd_bytes", initrd_bytes)
        .set("modules_installed", own_modules || by_entry.is_some());
    if by_entry.is_some() {
        kernel = kernel.set("version_by_entry", true);
    }
    Some(kernel.build())
}

/// The initramfs of the kernel in the ESP's directory `dir` (/TOKEN/KVER/)
/// among its loader entry's initrds: `dir`'s `initrd`, else the last one
/// below `dir`, which is dracut's, not a microcode image before it.
fn own_initrd<'a>(entry: &'a Value, dir: &str) -> Option<&'a str> {
    // autorewritten
    // Only an entry with several initrd lines has `initrds`.
    let initrds: Vec<&str> = match entry.get_arr("initrds") {
        Some(all) => all.iter().filter_map(Value::as_str).collect(),
        None => entry.get_str("initrd").into_iter().collect(),
    };
    let named = format!("{dir}initrd");
    initrds
        .iter()
        .find(|path| **path == named)
        .or_else(|| {
            initrds
                .iter()
                .rfind(|path| path.starts_with(dir) && components(path).is_some())
        })
        .copied()
}

/// The components of a path from the ESP's root.  None unless it is
/// absolute, with no empty, `.` or `..` component.
fn components(path: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = path.strip_prefix('/')?.split('/').collect();
    let plain = parts.iter().all(|part| !matches!(*part, "" | "." | ".."));
    plain.then_some(parts)
}

/// Whether `text` is a single name, one that can stand in a path: not empty,
/// `.` or `..`, and without a slash.
fn is_name(text: &str) -> bool {
    !matches!(text, "" | "." | "..") && !text.contains('/')
}

/// Whether an installed distribution kernel (gentoo-kernel-bin or
/// gentoo-kernel) is built with USE=generic-uki: installkernel's uki layout
/// installs its prebuilt generic UKI, and nothing is made on the machine.
pub(crate) fn generic_uki(sys: &Sys) -> bool {
    // autorewritten
    const INSTALLED: &str = "/var/db/pkg/sys-kernel";
    sys.list(INSTALLED)
        .iter()
        .filter(|pf| {
            split_pf(pf)
                .is_some_and(|(name, _)| matches!(name, "gentoo-kernel-bin" | "gentoo-kernel"))
        })
        .filter_map(|pf| sys.read(&format!("{INSTALLED}/{pf}/USE")))
        .any(|flags| flags.split_whitespace().any(|flag| flag == "generic-uki"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::READ_MAX;
    use crate::testutil::Tree;

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    fn sys(t: &Tree) -> Sys {
        Sys::sysroot(t.root(), true)
    }

    /// A file too big for `Sys::read`, which warns of each look at it.
    fn big(t: &Tree, path: &str) {
        t.file(path, "");
        let file = std::fs::File::options().write(true).open(t.p(path));
        file.unwrap().set_len(READ_MAX + 1).unwrap();
    }

    /// The kernels of `bls_json` for these loader entries, the ESP at
    /// `mount`; none when it is None.
    fn kernels(t: &Tree, mount: &str, entries: &str) -> Vec<Value> {
        let sd = json(&format!(r#"{{"entries": [{entries}]}}"#));
        let Some(bls) = bls_json(&sys(t), mount, &sd) else {
            return Vec::new();
        };
        let kernels = bls.get_arr("kernels").unwrap().clone();
        assert!(!kernels.is_empty());
        kernels
    }

    /// The whole value: each entry of a /TOKEN/KVER/linux in its order, the
    /// others skipped.
    #[test]
    fn bls_of_the_entries() {
        // autorewritten
        let t = Tree::new("boot-gentoo-bls");
        t.file("/efi/mid/6.2/initrd", "12345")
            .dir("/lib/modules/6.2")
            .file("/etc/machine-id", "mid\n")
            .file("/etc/kernel/entry-token", " tok \n");
        let sd = json(
            r#"{"conf": {}, "entries": [
                {"file": "z.conf", "title": "Z", "version": "6.2", "linux": "/mid/6.2/linux", "initrd": "/mid/6.2/initrd"},
                {"file": "manual.conf", "linux": "/vmlinuz"},
                {"file": "a.conf", "linux": "/EFI/gentoo/vmlinuz"},
                {"linux": "/x/6.0/linux", "initrd": "/x/6.0/initrd"}
            ]}"#,
        );
        let want = json(
            r#"{"esp": "/efi", "machine_id": "mid", "entry_token": "tok", "kernels": [
                {"entry": "z.conf", "version": "6.2", "token": "mid", "linux": "/mid/6.2/linux",
                 "initrd": "/mid/6.2/initrd", "initrd_bytes": 5, "modules_installed": true},
                {"entry": "a.conf", "version": "gentoo", "token": "EFI", "linux": "/EFI/gentoo/vmlinuz",
                 "initrd": null, "initrd_bytes": null, "modules_installed": false},
                {"entry": null, "version": "6.0", "token": "x", "linux": "/x/6.0/linux",
                 "initrd": "/x/6.0/initrd", "initrd_bytes": null, "modules_installed": false}
            ]}"#,
        );
        // As text, which has the keys' order too.
        let got = bls_json(&sys(&t), "/efi", &sd).unwrap();
        assert_eq!(got.compact(), want.compact());
    }

    /// Without such a kernel there is nothing, and no file is read.
    #[test]
    fn bls_without_a_kernel() {
        // autorewritten
        let t = Tree::new("boot-gentoo-none");
        for path in ["/etc/machine-id", "/etc/kernel/entry-token"] {
            big(&t, path);
        }
        let sys = sys(&t);
        for sd in ["{}", "null", r#"{"entries": null}"#, r#"{"entries": []}"#] {
            assert_eq!(bls_json(&sys, "/efi", &json(sd)), None, "{sd}");
        }
        for linux in [
            "",
            "/",
            "/linux",
            "/t/linux",
            "/t/k/x/linux",
            "t/k/linux",
            "x/t/k/linux",
            "//k/linux",
            "/t//linux",
            "/t/k/",
            "/./k/linux",
            "/t/./linux",
            "/t/k/.",
            "/../k/linux",
            "/t/../linux",
            "/t/k/..",
        ] {
            let sd = format!(r#"{{"entries": [{{"file": "f", "linux": "{linux}"}}]}}"#);
            assert_eq!(bls_json(&sys, "/efi", &json(&sd)), None, "{linux}");
        }
        for entry in [
            "{}",
            r#"{"linux": null}"#,
            r#"{"linux": 1}"#,
            r#""/t/k/linux""#,
        ] {
            let sd = format!(r#"{{"entries": [{entry}]}}"#);
            assert_eq!(bls_json(&sys, "/efi", &json(&sd)), None, "{entry}");
        }
        assert_eq!(sys.warnings(), [""; 0]);
        // Dots in a name are no reason.
        let dots = kernels(&t, "/efi", r#"{"linux": "/.tok/..6/..."}"#);
        assert_eq!(dots.len(), 1);
    }

    /// The version is the directory's, or the entry's own where only that has
    /// its modules, a directory in /lib/modules or /usr/lib/modules; then, and
    /// only then, the dump says so.
    #[test]
    fn versions_and_modules() {
        // autorewritten
        let t = Tree::new("boot-gentoo-version");
        t.dir("/lib/modules/lib")
            .dir("/usr/lib/modules/usr")
            .file("/lib/modules/file", "")
            .file("/usr/lib/modules/file", "");
        for (kver, version, want, modules) in [
            ("lib", "null", "lib", true),
            ("usr", r#""""#, "usr", true),
            ("lib", r#""lib""#, "lib", true),
            ("lib", r#""usr""#, "lib", true),
            ("lib", r#""none""#, "lib", true),
            ("none", r#""gone""#, "none", false),
            ("none", r#""file""#, "none", false),
            // Directories all, but no version's.
            ("none", r#""""#, "none", false),
            ("none", r#"".""#, "none", false),
            ("none", r#""..""#, "none", false),
            ("none", r#""../modules/lib""#, "none", false),
            ("none", r#""/lib""#, "none", false),
            ("file", "7", "file", false),
            // By the entry.
            ("none", r#""lib""#, "lib", true),
            ("none", r#""usr""#, "usr", true),
        ] {
            let entry = format!(r#"{{"version": {version}, "linux": "/t/{kver}/linux"}}"#);
            let [k] = &kernels(&t, "/efi", &entry)[..] else {
                panic!("{entry}");
            };
            let got = (k.get_str("version"), k.get_bool("modules_installed"));
            assert_eq!(got, (Some(want), Some(modules)), "{entry}");
            let by_entry = (want != kver).then_some(&Value::Bool(true));
            assert_eq!(k.get("version_by_entry"), by_entry, "{entry}");
        }
    }

    /// The initramfs: the directory's `initrd`, else the last one there.
    #[test]
    fn the_kernels_own_initrd() {
        // autorewritten
        let t = Tree::new("boot-gentoo-initrd");
        for (n, name) in ["ucode", "initrd", "dracut.img", "sub/x"]
            .iter()
            .enumerate()
        {
            t.file(&format!("/efi/t/k/{name}"), vec![0; n + 1]);
        }
        t.dir("/efi/t/k/dir").file("/efi/t/k2/initrd", "");
        for (initrds, want, bytes) in [
            // One initrd line, or none.
            (r#""initrd": "/t/k/initrd""#, Some("/t/k/initrd"), Some(2)),
            (r#""initrd": "/t/k/ucode""#, Some("/t/k/ucode"), Some(1)),
            (
                r#""initrds": null, "initrd": "/t/k/ucode""#,
                Some("/t/k/ucode"),
                Some(1),
            ),
            (r#""initrd": "/t/k/gone""#, Some("/t/k/gone"), None),
            (r#""initrd": "/t/k/dir""#, Some("/t/k/dir"), None),
            (r#""initrd": "/t/k/sub/x""#, Some("/t/k/sub/x"), Some(4)),
            (r#""initrd": "/t/k2/initrd""#, None, None),
            (r#""initrd": "t/k/initrd""#, None, None),
            (r#""initrd": "/x/t/k/initrd""#, None, None),
            (r#""initrd": "/t/k/../k/initrd""#, None, None),
            (r#""initrd": "/t/k/""#, None, None),
            (r#""initrd": "/t/k""#, None, None),
            (r#""initrd": null"#, None, None),
            // Several, which count before `initrd`.
            (r#""initrd": "/t/k/initrd", "initrds": []"#, None, None),
            (
                r#""initrds": ["/t/k/ucode", "/t/k/initrd", "/t/k/dracut.img"]"#,
                Some("/t/k/initrd"),
                Some(2),
            ),
            (
                r#""initrds": ["/t/k/ucode", "/t/k/dracut.img"]"#,
                Some("/t/k/dracut.img"),
                Some(3),
            ),
            (
                r#""initrds": ["/t/k/dracut.img", "/t/k/ucode", "/t/k/./x", "/t/k2/initrd", "/amd.img", 5]"#,
                Some("/t/k/ucode"),
                Some(1),
            ),
        ] {
            for mount in ["/efi", "/efi//"] {
                let entry = format!(r#"{{"linux": "/t/k/linux", {initrds}}}"#);
                let [k] = &kernels(&t, mount, &entry)[..] else {
                    panic!("{entry}");
                };
                let got = (k.get_str("initrd"), k.get_u64("initrd_bytes"));
                assert_eq!(got, (want, bytes), "{initrds}");
            }
        }
        t.file("/t/k/initrd", "1234567");
        let k = kernels(
            &t,
            "/",
            r#"{"linux": "/t/k/linux", "initrd": "/t/k/initrd"}"#,
        );
        assert_eq!(k[0].get_u64("initrd_bytes"), Some(7));
    }

    /// The machine ID, then the entry token: /etc/kernel's, and
    /// /usr/lib/kernel's only where that says nothing.
    #[test]
    fn machine_id_and_entry_token() {
        // autorewritten
        const ID: &str = "/etc/machine-id";
        const ETC: &str = "/etc/kernel/entry-token";
        const USR: &str = "/usr/lib/kernel/entry-token";
        const KERNEL: &str = r#"{"entries": [{"linux": "/t/k/linux"}]}"#;
        assert_eq!(ENTRY_TOKEN, [ETC, USR]);
        for (files, id, token) in [
            (
                &[(ID, "i\n"), (ETC, "e\n"), (USR, "u\n")][..],
                Some("i"),
                Some("e"),
            ),
            (&[(ID, " \n"), (ETC, "\n"), (USR, "u")], None, Some("u")),
            (&[(USR, "u")], None, Some("u")),
            (&[(ETC, "")], None, None),
        ] {
            let t = Tree::new("boot-gentoo-token");
            for (path, text) in files {
                t.file(path, text);
            }
            let bls = bls_json(&sys(&t), "/boot/", &json(KERNEL)).unwrap();
            let want =
                ["esp", "machine_id", "entry_token"].map(|key| bls.get(key).unwrap().clone());
            assert_eq!(
                want,
                [Value::from("/boot/"), id.into(), token.into()],
                "{files:?}"
            );
        }
        let looks = |token: Option<&str>| {
            let t = Tree::new("boot-gentoo-looks");
            for path in [ID, ETC, USR] {
                big(&t, path);
            }
            if let Some(token) = token {
                t.file(ETC, token);
            }
            let sys = sys(&t);
            bls_json(&sys, "/efi", &json(KERNEL)).unwrap();
            sys.warnings()
        };
        let too_big = |path: &str| format!("{path}: larger than {READ_MAX} bytes, so not read");
        assert_eq!(looks(None), [ID, ETC, USR].map(too_big));
        assert_eq!(looks(Some("e")), [too_big(ID)]);
    }

    /// Only a distribution kernel's own USE flag counts, and no package after
    /// the first with it is looked at.
    #[test]
    fn generic_uki_by_use() {
        // autorewritten
        for (packages, want) in [
            (&[][..], false),
            (
                &[("gentoo-kernel-bin-6.2", "amd64 generic-uki initramfs\n")][..],
                true,
            ),
            (&[("gentoo-kernel-6.2-r1", "generic-uki")], true),
            (
                &[
                    ("gentoo-kernel-6.1", "initramfs"),
                    ("gentoo-kernel-bin-6.2", "x\ngeneric-uki"),
                ],
                true,
            ),
            (&[("gentoo-kernel-bin-6.2", "")], false),
            (
                &[(
                    "gentoo-kernel-bin-6.2",
                    "generic-ukis -generic-uki generic uki",
                )],
                false,
            ),
            (
                &[
                    ("gentoo-sources-6.2", "generic-uki"),
                    ("installkernel-70", "generic-uki"),
                ],
                false,
            ),
            (
                &[
                    ("my-gentoo-kernel-6.2", "generic-uki"),
                    ("gentoo-kernel-bins-6.2", "generic-uki"),
                ],
                false,
            ),
            (
                &[
                    ("gentoo-kernel", "generic-uki"),
                    ("-MERGING-gentoo-kernel-6.2", "generic-uki"),
                ],
                false,
            ),
        ] {
            let t = Tree::new("boot-gentoo-uki");
            for (pf, flags) in packages {
                t.file(&format!("/var/db/pkg/sys-kernel/{pf}/USE"), flags);
            }
            assert_eq!(generic_uki(&sys(&t)), want, "{packages:?}");
        }
        let t = Tree::new("boot-gentoo-uki");
        t.dir("/var/db/pkg/sys-kernel/gentoo-kernel-6.0").file(
            "/var/db/pkg/sys-kernel/gentoo-kernel-6.1/USE",
            "generic-uki",
        );
        for pf in ["dracut-1", "gentoo-kernel-bin-6.2"] {
            big(&t, &format!("/var/db/pkg/sys-kernel/{pf}/USE"));
        }
        let sys = sys(&t);
        assert!(generic_uki(&sys));
        assert_eq!(sys.warnings(), [""; 0]);
    }
}
