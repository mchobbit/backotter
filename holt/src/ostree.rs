//! ostree systems (Fedora's atomic desktops, Bazzite): how to tell one is
//! running, and what the dump records of its deployments and boot setup
//! (boot.ostree).  docs/design/bazzite.md has the layout: `/` is a composefs
//! overlay rebuilt at each boot, the physical root (fstab's `/`, mounted at
//! /sysroot) holds the repository and the deployments, each with its own
//! etc, and /boot holds the Boot Loader Specification entries that name them.
//!
//! Paths into the physical root are recorded as fstab has them: from its
//! top (`/ostree/deploy/default/deploy/CSUM.1`), not through /sysroot, so
//! `load` can check them against the restored tree.

use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::osrel::OsRelease;
use crate::sys::Sys;

/// The physical root of a running ostree system when fstab and mountinfo
/// don't say otherwise.
pub(crate) const SYSROOT: &str = "/sysroot";

/// Whether this is a running ostree system, by ostree's own markers (not
/// by os-release: Silverblue and Kinoite say `fedora`): the file
/// ostree-prepare-root leaves, `/` as a composefs overlay, or an `ostree=`
/// on the kernel command line.
pub(crate) fn detect(sys: &Sys, mounts: &[Mount]) -> bool {
    sys.exists("/run/ostree-booted")
        || root_overlays(mounts).any(|source| source == "composefs")
        || sys
            .read("/proc/cmdline")
            .is_some_and(|c| karg(&c).is_some())
}

/// Why a system installed with bootc's own composefs backend isn't dumped;
/// None on every other one.  That backend is not ostree: there is no
/// repository and no /run/ostree-booted, `/` is an overlay whose source
/// carries the image's digest (`composefs:DIGEST`; ostree's is `composefs`,
/// without one), and the kernel command line names it by
/// `composefs.digest=` or `composefs=` in place of `ostree=`.  Its
/// os-release is the same image's on ostree, so OS says only which system
/// to name.  Unrefused, its dump would have no `/` in `backup_sources`, and
/// `/` can be mounted with `verity=require` (it is unless the digest has a
/// `?` before it), which a restored copy can't meet
/// (docs/design/bazzite45-aurora.md, "bootc's composefs backend").
/// In a source that `bko-holt source open` opened, /proc/cmdline is the
/// host's, so only `/` counts there.
pub(crate) fn composefs_backend(
    sys: &Sys,
    mounts: &[Mount],
    os: Option<&OsRelease>,
) -> Option<String> {
    // autorewritten
    let mounted_by_digest = root_overlays(mounts).any(|source| {
        // `transient:` where / takes writes until the next boot (from
        // bootc's source; not seen on a running system).
        let image = source.strip_prefix("transient:").unwrap_or(source);
        image.starts_with("composefs:") || image.starts_with("composefs=")
    });
    let sign = if mounted_by_digest {
        "its / is mounted from a composefs image by digest"
    } else if !sys.offline_source()
        && !detect(sys, mounts)
        && sys
            .read("/proc/cmdline")
            .is_some_and(|c| composefs_karg(&c))
    {
        "its kernel command line has composefs= or composefs.digest=, and no ostree="
    } else {
        return None;
    };

    let field = |key: &str| os.and_then(|os| os.get(key)).unwrap_or("");
    let name = match field("PRETTY_NAME").trim() {
        "" => "a system",
        name => name,
    };
    Some(format!(
        "this is {name} (ID={}, VERSION_ID={}), installed with bootc's own composefs backend and not with ostree ({sign}), and bko-holt dump doesn't support that backend: it can require fs-verity on the system's files, which a backup doesn't keep, so the restored system may not start",
        field("ID"),
        field("VERSION_ID")
    ))
}

/// The sources of the overlays mounted at `/`.
fn root_overlays(mounts: &[Mount]) -> impl Iterator<Item = &str> {
    mounts
        .iter()
        .filter(|m| m.target == "/" && m.fstype == "overlay")
        .map(|m| m.source.as_str())
}

/// Whether a kernel command line has a word that names the image of bootc's
/// composefs backend.
fn composefs_karg(cmdline: &str) -> bool {
    cmdline_words(cmdline)
        .iter()
        .any(|w| w.starts_with("composefs=") || w.starts_with("composefs.digest="))
}

/// The value of a kernel command line's first `ostree=` word.
pub(crate) fn karg(cmdline: &str) -> Option<String> {
    cmdline_words(cmdline)
        .iter()
        .find_map(|w| w.strip_prefix("ostree="))
        .map(str::to_string)
}

/// The words of a kernel command line, /proc/cmdline's trailing newline
/// trimmed: the last word would keep it.
fn cmdline_words(cmdline: &str) -> Vec<String> {
    crate::boot::shell_words(cmdline.trim())
}

/// A `GLib` key file (ostree's repository config, prepare-root.conf, an
/// .origin): (section, key, value), comments and blank lines left out.
pub(crate) fn parse_ini(text: &str) -> Vec<(String, String, String)> {
    // autorewritten
    let mut out = Vec::new();
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim();
        } else if let Some((key, value)) = line.split_once('=') {
            out.push((
                section.to_string(),
                key.trim().to_string(),
                value.trim().to_string(),
            ));
        }
    }
    out
}

/// KEY's value in SECTION: the last one, as `GLib` takes a repeated key.
fn ini_get<'a>(ini: &'a [(String, String, String)], section: &str, key: &str) -> Option<&'a str> {
    ini.iter()
        .rev()
        .find(|(s, k, _)| s == section && k == key)
        .map(|(_, _, value)| value.as_str())
}

/// A Boot Loader Specification entry: KEY VALUE lines, a key alone with the
/// value "".
fn bls_kv(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (key, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            (key.to_string(), value.trim().to_string())
        })
        .collect()
}

/// PATH (absolute, from the top of BASE) with every symlink in it followed,
/// an absolute link target taken from BASE's top as well: where an
/// `ostree=` path or a `boot.N` link leads in the physical root.  None when
/// it leads nowhere that exists, or loops (more than 40 links, the kernel's
/// own limit).
pub(crate) fn resolve(sys: &Sys, base: &str, path: &str) -> Option<String> {
    // autorewritten
    /// PATH's parts, the last one first: a stack to pop the next one from.
    fn stacked(path: &str) -> impl Iterator<Item = String> {
        path.rsplit('/')
            .filter(|part| !matches!(*part, "" | "."))
            .map(str::to_string)
    }

    let base = base.trim_end_matches('/');
    let mut todo: Vec<String> = stacked(path).collect();
    // As far as the path is followed, "" at BASE's top.
    let mut at = String::new();
    let mut links = 0;
    while let Some(part) = todo.pop() {
        if part == ".." {
            at.truncate(at.rfind('/').unwrap_or(0));
            continue;
        }
        let next = format!("{at}/{part}");
        match sys.readlink(&format!("{base}{next}")) {
            None => at = next,
            Some(target) => {
                links += 1;
                if links > 40 {
                    return None;
                }
                if target.starts_with('/') {
                    at.clear();
                }
                todo.extend(stacked(&target));
            }
        }
    }
    if !sys.exists(&format!("{base}{at}")) {
        return None;
    }
    Some(if at.is_empty() { "/".to_string() } else { at })
}

/// A deployment directory's name, CSUM.SERIAL.
pub(crate) fn parse_deployment(name: &str) -> Option<(String, u32)> {
    let (checksum, serial) = name.rsplit_once('.')?;
    if checksum.len() < 32 || !checksum.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((checksum.to_string(), serial.parse().ok()?))
}

/// `/ostree/deploy/STATEROOT/deploy/CSUM.SERIAL` -> (stateroot, CSUM.SERIAL).
fn deployment_of(path: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = path.split('/').collect();
    let ["", "ostree", "deploy", stateroot, "deploy", name] = parts[..] else {
        return None;
    };
    parse_deployment(name)?;
    Some((stateroot.to_string(), name.to_string()))
}

/// A config that is there and can't be read, and why: what it asks for
/// isn't known, which isn't that it asks for nothing.
type Unread = (String, String);

/// boot.ostree, for the running system whose physical root is mounted at
/// PHYS (/sysroot).
pub(crate) fn json(sys: &Sys, phys: &str) -> Value {
    // autorewritten
    let phys = phys.trim_end_matches('/');
    let cmdline_karg = sys.read("/proc/cmdline").and_then(|c| karg(&c));
    let booted = cmdline_karg
        .as_deref()
        .and_then(|k| deployment_behind(sys, phys, k));
    let stateroot = booted.as_deref().and_then(deployment_of).map(|(s, _)| s);

    // The order in which the dump looks at the system is fixed.  It is the
    // warnings' too: `deployments`, `loader_entries` and `grubenv` may warn of
    // a file too large to read; what `prepare_root` and `repo_config` can't
    // read is in `unread`, warned of after them.
    let deployments = deployments(sys, phys, booted.as_deref());
    let entries = loader_entries(sys, phys);
    let boot_links = boot_links(sys, phys);
    let mut unread = Vec::new();
    let prepare_root = prepare_root(sys, &mut unread);
    let repo = repo_config(sys, phys, &mut unread);
    let grubenv = grubenv(sys);
    for (f, why) in &unread {
        sys.warn(format!("ostree: {f} can't be read ({why}), so whether it asks for fs-verity, which the archiver doesn't keep, can't be told: if it does, the restored system won't boot, or ostree won't take its restored objects"));
    }
    let unread: Vec<String> = unread.into_iter().map(|(f, _)| f).collect();

    Obj::new()
        .set("booted", sys.exists("/run/ostree-booted"))
        .set("karg", cmdline_karg)
        .set("physical_root", phys)
        .set("stateroot", stateroot)
        .set("booted_deployment", booted)
        .set("deployments", deployments)
        .set("boot_loader", sys.readlink("/boot/loader"))
        .set("boot_links", boot_links)
        .set("entries", entries)
        .set("prepare_root", prepare_root)
        .set("repo", repo)
        .set("bootupd_state", sys.is_file("/boot/bootupd-state.json"))
        .set("update_initramfs_ostree", update_initramfs_ostree(sys))
        .set("grubenv", grubenv)
        .set("image", bootc_image(sys))
        .set_some("unread", (!unread.is_empty()).then_some(unread))
        .build()
}

/// The path, from the physical root's top, of the deployment that an
/// `ostree=` word leads to.
fn deployment_behind(sys: &Sys, phys: &str, karg: &str) -> Option<String> {
    resolve(sys, phys, karg).filter(|path| deployment_of(path).is_some())
}

/// Every deployment of every stateroot, with its origin.  BOOTED: the
/// booted one's path.
fn deployments(sys: &Sys, phys: &str, booted: Option<&str>) -> Vec<Value> {
    // autorewritten
    let mut found = Vec::new();
    for stateroot in sys.list(&format!("{phys}/ostree/deploy")) {
        let dir = format!("/ostree/deploy/{stateroot}/deploy");
        for name in sys.list(&format!("{phys}{dir}")) {
            let Some((checksum, serial)) = parse_deployment(&name) else {
                continue;
            };
            let path = format!("{dir}/{name}");
            let mounted = format!("{phys}{path}");
            // `is_dir` follows a link, and a link to a deployment isn't one.
            if !sys.is_dir(&mounted) || sys.readlink(&mounted).is_some() {
                continue;
            }
            found.push(
                Obj::new()
                    .set("stateroot", stateroot.as_str())
                    .set("checksum", checksum)
                    .set("serial", serial)
                    .set("path", path.as_str())
                    .set("booted", booted == Some(path.as_str()))
                    .set("origin", origin(sys, &mounted))
                    .set("has_etc", sys.is_dir(&format!("{mounted}/etc")))
                    .build(),
            );
        }
    }
    found
}

/// The image or the branch that the deployment at PATH was made from, by
/// the .origin file beside it.
fn origin(sys: &Sys, path: &str) -> Option<String> {
    let ini = parse_ini(&sys.read(&format!("{path}.origin"))?);
    ini_get(&ini, "origin", "container-image-reference")
        .or_else(|| ini_get(&ini, "origin", "refspec"))
        .map(str::to_string)
}

/// The loader entries, each with the deployment its `ostree=` leads to.
fn loader_entries(sys: &Sys, phys: &str) -> Vec<Value> {
    // autorewritten
    let dir = "/boot/loader/entries";
    let mut entries = Vec::new();
    for file in sys.list(dir) {
        if !file.ends_with(".conf") {
            continue;
        }
        let Some(text) = sys.read(&format!("{dir}/{file}")) else {
            continue;
        };
        let kv = bls_kv(&text);
        let get = |key: &str| first_of(&kv, key);
        let target = get("options").and_then(karg);
        let deployment = target
            .as_deref()
            .and_then(|k| deployment_behind(sys, phys, k));
        entries.push(
            Obj::new()
                .set("file", file)
                .set("title", get("title"))
                .set("version", get("version"))
                .set("linux", get("linux"))
                .set("initrd", get("initrd"))
                .set("options", get("options"))
                .set("ostree", target)
                .set("deployment", deployment)
                .build(),
        );
    }
    entries
}

/// ostree/boot.N -> boot.N.M, which the `ostree=` paths go through.
fn boot_links(sys: &Sys, phys: &str) -> Obj {
    let mut links = Obj::new();
    for name in sys.list(&format!("{phys}/ostree")) {
        if name.starts_with("boot.") {
            links.put_some(&name, sys.readlink(&format!("{phys}/ostree/{name}")));
        }
    }
    links
}

/// composefs and the read-only sysroot.  ostree (`otcore_load_config`)
/// loads each file into one `GKeyFile`, and loading clears it first, so
/// /etc's file, when there is one, replaces /usr/lib's whole: no key falls
/// back to /usr/lib's.  A key the effective file leaves out is null
/// (ostree's built-in default).
fn prepare_root(sys: &Sys, unread: &mut Vec<Unread>) -> Obj {
    // autorewritten
    let mut effective = Vec::new();
    let mut files = Vec::new();
    let mut failed = None;
    for f in [
        "/usr/lib/ostree/prepare-root.conf",
        "/etc/ostree/prepare-root.conf",
    ] {
        match sys.read_or_why(f) {
            Ok(None) => {}
            Ok(Some(bytes)) => {
                effective = parse_ini(&String::from_utf8_lossy(&bytes));
                files.push(f);
                failed = None;
            }
            Err(why) => {
                // /usr/lib's values may not count, but one that asks for
                // fs-verity stays: load refuses that.
                let asked = ini_get(&effective, "composefs", "enabled");
                if !matches!(asked, Some("verity" | "signed")) {
                    effective.clear();
                }
                failed = Some((f.to_string(), why));
            }
        }
    }
    unread.extend(failed);
    Obj::new()
        .set("composefs", ini_get(&effective, "composefs", "enabled"))
        .set("readonly", ini_get(&effective, "sysroot", "readonly"))
        .set("files", files)
}

/// What the repository's config says of its mode, the sysroot and
/// fs-verity; None without one that can be read.
fn repo_config(sys: &Sys, phys: &str, unread: &mut Vec<Unread>) -> Option<Obj> {
    // autorewritten
    let config = format!("{phys}/ostree/repo/config");
    let bytes = sys.read_or_why(&config).unwrap_or_else(|why| {
        unread.push((config, why));
        None
    })?;
    let ini = parse_ini(&String::from_utf8_lossy(&bytes));
    let mut fsverity = Obj::new();
    for (section, key, value) in &ini {
        if section == "ex-fsverity" {
            fsverity.put(key, value.as_str());
        }
    }
    Some(
        Obj::new()
            .set("mode", ini_get(&ini, "core", "mode"))
            .set("sysroot_readonly", ini_get(&ini, "sysroot", "readonly"))
            .set("sysroot_bootloader", ini_get(&ini, "sysroot", "bootloader"))
            .set("ex_fsverity", (!fsverity.is_empty()).then_some(fsverity)),
    )
}

/// GRUB's boot counting, from the first environment block that reads
/// (Fedora's GRUB lives in /boot/grub2).
fn grubenv(sys: &Sys) -> Option<Obj> {
    // autorewritten
    let text = ["/boot/grub2/grubenv", "/boot/grub/grubenv"]
        .iter()
        .find_map(|f| sys.read(f))?;
    let env = crate::boot::parse_grubenv(&text);
    let get = |key: &str| first_of(&env, key);
    Some(
        Obj::new()
            .set("boot_success", get("boot_success"))
            .set("boot_counter", get("boot_counter"))
            .set("next_entry", get("next_entry")),
    )
}

/// KEY's value, the first one where it is repeated.
fn first_of<'a>(kv: &'a [(String, String)], key: &str) -> Option<&'a str> {
    kv.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Whether the system makes its own initramfs where ostree's loader entries
/// boot it: an initramfs-tools `update-initramfs` that writes under
/// /boot/ostree (openKylin's: the bootcsum directory of the booted
/// deployment, docs/design/openkylin.md, "Family D on openKylin's ostree").
/// The same test as bs1-luks's `lk_ostree_ith`.  Elsewhere (Fedora's atomic
/// desktops, Bazzite) the initramfs comes with the image: false.  A fact of
/// the system only: load lifts its LUKS and LVM refusal where this is true
/// and os-release's ID is `openkylin` (load/ostree.rs), the one system
/// it was tested on.
pub(crate) fn update_initramfs_ostree(sys: &Sys) -> bool {
    ["/usr/sbin/update-initramfs", "/sbin/update-initramfs"]
        .iter()
        .find_map(|file| sys.read(file))
        .is_some_and(|script| script.contains("/boot/ostree"))
}

/// The booted image as `bootc status --json` names it, when bootc is there.
fn bootc_image(sys: &Sys) -> Value {
    // autorewritten
    let status = sys
        .run("bootc", &["status", "--json"])
        .and_then(|out| crate::json::parse(&out).ok());
    let Some(image) = status
        .as_ref()
        .and_then(|s| s.at(&["status", "booted", "image"]))
    else {
        return Value::Null;
    };
    Obj::new()
        .set("image", image.str_at(&["image", "image"]))
        .set("transport", image.str_at(&["image", "transport"]))
        .set("digest", image.get_str("imageDigest"))
        .set("version", image.get_str("version"))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osrel::tests::AURORA45;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const CSUM: &str = "10e6a37fe91449ab0256dc707f50023505f76d29b6d34844b63843d0950f7de6";
    const USR_CONF: &str = "/usr/lib/ostree/prepare-root.conf";
    const ETC_CONF: &str = "/etc/ostree/prepare-root.conf";
    const REPO_CONF: &str = "/sysroot/ostree/repo/config";

    /// TEXT with every CSUM in it replaced by a real checksum.
    fn csum(text: &str) -> String {
        text.replace("CSUM", CSUM)
    }

    /// The system in T, where no command runs.
    fn sys(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), false)
    }

    /// `json` of a system of FILES and nothing else.
    fn json_of(files: &[(&str, &str)]) -> Value {
        let t = Tree::new("ostree-json");
        for (path, text) in files {
            t.file(path, text);
        }
        json(&sys(&t), "/sysroot")
    }

    /// The part of V at PATH, as JSON.
    fn part(v: &Value, path: &[&str]) -> String {
        v.at(path).expect("no such key").compact()
    }

    /// KEY of every deployment in V, as a JSON array.
    fn of_deployments(v: &Value, key: &str) -> String {
        let all: Vec<_> = v
            .arr_at(&["deployments"])
            .iter()
            .map(|d| d.get(key).cloned())
            .collect();
        Value::from(all).compact()
    }

    #[test]
    fn kargs() {
        // autorewritten
        for (cmdline, want) in [
            (
                "BOOT_IMAGE=(hd0,gpt2)/ostree/x/vmlinuz ostree=/ostree/boot.1/default/abc/0 rw\n",
                Some("/ostree/boot.1/default/abc/0"),
            ),
            // The last word, without the line's newline.
            (
                "root=UUID=x rw ostree=/ostree/boot.1/default/abc/0\n",
                Some("/ostree/boot.1/default/abc/0"),
            ),
            ("root=UUID=x ro", None),
            // The first one counts, an empty one too.
            ("ostree=/a ostree=/b", Some("/a")),
            ("ostree= ostree=/b", Some("")),
            // Words are parted and quoted as a shell does it.
            ("ro\tostree=/a", Some("/a")),
            ("ro 'ostree=/a b'", Some("/a b")),
            ("ro # ostree=/a", None),
            ("OSTREE=/a x.ostree=/a ostree", None),
        ] {
            assert_eq!(karg(cmdline).as_deref(), want, "{cmdline:?}");
        }
    }

    #[test]
    fn key_files() {
        // autorewritten
        let has = |text: &str, want: &[(&str, &str, &str)]| {
            let want: Vec<_> = want
                .iter()
                .map(|&(s, k, v)| (s.to_string(), k.to_string(), v.to_string()))
                .collect();
            assert_eq!(parse_ini(text), want, "{text:?}");
        };
        has(
            "[core]\nrepo_version=1\nmode=bare\n\n# c=1\n ; c=2\n[ sysroot ]\r\n readonly = true \r\n[remote \"default\"]\nurl=quay.io/x@sha256:1\n",
            &[
                ("core", "repo_version", "1"),
                ("core", "mode", "bare"),
                ("sysroot", "readonly", "true"),
                ("remote \"default\"", "url", "quay.io/x@sha256:1"),
            ],
        );
        // Keys before any section, without a name or a value, with a `=` or
        // a `#` in the value, and twice; a line without `=` is none.
        has(
            "a=1\n[s]\n=\nb=\nc=d=e # f\nc=2\nword\n[]\ng=3\n",
            &[
                ("", "a", "1"),
                ("s", "", ""),
                ("s", "b", ""),
                ("s", "c", "d=e # f"),
                ("s", "c", "2"),
                ("", "g", "3"),
            ],
        );
        // A section's line ends with its bracket.
        has(
            "[a]\n[b] # c\nk=1\n[d=2\n[e]f=3\n[g]h=4]\nk=5\n",
            &[
                ("a", "k", "1"),
                ("a", "[d", "2"),
                ("a", "[e]f", "3"),
                ("g]h=4", "k", "5"),
            ],
        );
        has("", &[]);
    }

    #[test]
    fn the_last_value_of_a_key_counts() {
        let ini = parse_ini("[a]\nk=1\nk=2\n[b]\nk=3\nnone=\n[a]\nk=4\n");
        assert_eq!(ini_get(&ini, "a", "k"), Some("4"));
        assert_eq!(ini_get(&ini, "b", "k"), Some("3"));
        assert_eq!(ini_get(&ini, "b", "none"), Some(""));
        assert_eq!(ini_get(&ini, "a", "none"), None);
        assert_eq!(ini_get(&ini, "c", "k"), None);
    }

    #[test]
    fn deployment_names() {
        // autorewritten
        for (serial, want) in [("0", 0), ("12", 12), ("007", 7), ("4294967295", u32::MAX)] {
            assert_eq!(
                parse_deployment(&format!("{CSUM}.{serial}")),
                Some((CSUM.to_string(), want))
            );
        }
        // 32 digits do, in either case, and stay as written.
        let short = "ABCDEF0123456789abcdef0123456789";
        assert_eq!(
            parse_deployment(&format!("{short}.1")),
            Some((short.to_string(), 1))
        );
        for not in [
            "short.1",
            "BCDEF0123456789abcdef0123456789.1",
            "gBCDEF0123456789abcdef0123456789.1",
            "CSUM",
            "CSUM.",
            "CSUM.x",
            "CSUM.-1",
            "CSUM.4294967296",
            "CSUM.1.origin",
            "CSUM.1.2",
        ] {
            assert_eq!(parse_deployment(&csum(not)), None, "{not}");
        }

        assert_eq!(
            deployment_of(&csum("/ostree/deploy/default/deploy/CSUM.007")),
            Some(("default".to_string(), csum("CSUM.007")))
        );
        for not in [
            "/ostree/deploy/default/deploy/CSUM.0/etc",
            "/ostree/deploy/default/deploy/CSUM.0/",
            "/ostree/deploy/default/deploy/CSUM",
            "/ostree/deploy/default/CSUM.0",
            "/ostree/deploy/a/b/deploy/CSUM.0",
            "/ostree/deploy/default/x/CSUM.0",
            "/sysroot/ostree/deploy/default/deploy/CSUM.0",
            "ostree/deploy/default/deploy/CSUM.0",
            "/",
        ] {
            assert_eq!(deployment_of(&csum(not)), None, "{not}");
        }
    }

    #[test]
    fn resolves_the_boot_chain() {
        // autorewritten
        let t = Tree::new("ostree-resolve");
        t.dir(&csum("/sysroot/ostree/deploy/default/deploy/CSUM.1/etc"))
            .dir(&csum("/sysroot/ostree/deploy/default/deploy/CSUM.0"))
            .symlink("/sysroot/ostree/boot.1", "boot.1.1")
            .symlink(
                "/sysroot/ostree/boot.1.1/default/bb/0",
                &csum("../../../deploy/default/deploy/CSUM.1"),
            )
            .symlink(
                "/sysroot/ostree/boot.1.1/default/bb/1",
                &csum("../../../deploy/default/deploy/CSUM.0"),
            )
            .symlink("/sysroot/ostree/abs", "/ostree/boot.1")
            .symlink("/sysroot/loop", "loop")
            .symlink("/sysroot/dangling", "nowhere")
            .file("/sysroot/file", "");
        let s = sys(&t);
        for (path, want) in [
            (
                "/ostree/boot.1/default/bb/0",
                Some("/ostree/deploy/default/deploy/CSUM.1"),
            ),
            (
                "/ostree/boot.1/default/bb/1/etc/..",
                Some("/ostree/deploy/default/deploy/CSUM.0"),
            ),
            // An absolute link is taken from the physical root's top, not
            // the host's.
            (
                "/ostree/abs/default/bb/0/etc",
                Some("/ostree/deploy/default/deploy/CSUM.1/etc"),
            ),
            ("/ostree/boot.1/default/bb/2", None),
            ("/loop/x", None),
            ("/dangling", None),
            ("/", Some("/")),
            ("", Some("/")),
            // `..` goes no higher than the top, and what it takes back
            // needn't be there.
            ("/../../ostree", Some("/ostree")),
            ("/nope/../ostree", Some("/ostree")),
            ("ostree//./deploy/", Some("/ostree/deploy")),
            ("/file/", Some("/file")),
            ("/file/x", None),
        ] {
            let want = want.map(csum);
            for base in ["/sysroot", "/sysroot/"] {
                assert_eq!(resolve(&s, base, path), want, "{base} {path:?}");
            }
        }
        // The top of the tree as BASE; one that isn't there.
        for base in ["", "/"] {
            for path in ["/sysroot/file", "/"] {
                assert_eq!(resolve(&s, base, path).as_deref(), Some(path));
            }
        }
        assert_eq!(resolve(&s, "/nope", "/"), None);
    }

    #[test]
    fn follows_40_links_and_no_more() {
        let t = Tree::new("ostree-links");
        t.file("/link0", "");
        for n in 1..=41 {
            t.symlink(&format!("/link{n}"), &format!("link{}", n - 1));
        }
        let s = sys(&t);
        assert_eq!(resolve(&s, "", "/link40").as_deref(), Some("/link0"));
        assert_eq!(resolve(&s, "", "/link41"), None);
    }

    /// The whole of boot.ostree for a booted system: every key, in its
    /// order.
    #[test]
    fn a_booted_system() {
        // autorewritten
        let t = Tree::new("ostree-booted");
        t.file(
            "/proc/cmdline",
            "root=UUID=x ostree=/ostree/boot.1/default/bb/0 rw\n",
        )
        .file("/run/ostree-booted", "")
        .dir(&csum("/sysroot/ostree/deploy/default/deploy/CSUM.1/etc"))
        .file(
            &csum("/sysroot/ostree/deploy/default/deploy/CSUM.1.origin"),
            "[origin]\ncontainer-image-reference=ostree-image-signed:docker://ghcr.io/x\n",
        )
        .symlink("/sysroot/ostree/boot.1", "boot.1.1")
        .symlink(
            "/sysroot/ostree/boot.1.1/default/bb/0",
            &csum("../../../deploy/default/deploy/CSUM.1"),
        )
        .file(REPO_CONF, "[core]\nmode=bare\n[sysroot]\nreadonly=true\nbootloader=none\n[ex-fsverity]\nrequired=no\n")
        .symlink("/boot/loader", "loader.1")
        .file(
            "/boot/loader.1/entries/ostree-1.conf",
            "title Bazzite\nversion 1\noptions rw ostree=/ostree/boot.1/default/bb/0\nlinux /vmlinuz\ninitrd /initramfs.img\n",
        )
        .file("/boot/bootupd-state.json", "{}")
        .file("/boot/grub2/grubenv", "# GRUB Environment Block\nboot_success=1\nboot_counter=2\nnext_entry=0\n###")
        .file("/usr/sbin/update-initramfs", "/boot/ostree")
        .file(USR_CONF, "[composefs]\nenabled=yes\n[sysroot]\nreadonly=true\n");
        let runner = FakeRunner::default().with(
            "bootc status --json",
            r#"{"status": {"booted": {"image": {
                "image": {"image": "ghcr.io/x", "transport": "registry"},
                "imageDigest": "sha256:1", "version": "44.1"}}}}"#,
        );
        let calls = runner.calls.clone();
        let s = Sys::new(t.root(), Box::new(runner), false);

        let want = r#"{
  "booted": true,
  "karg": "/ostree/boot.1/default/bb/0",
  "physical_root": "/sysroot",
  "stateroot": "default",
  "booted_deployment": "/ostree/deploy/default/deploy/CSUM.1",
  "deployments": [
    {
      "stateroot": "default",
      "checksum": "CSUM",
      "serial": 1,
      "path": "/ostree/deploy/default/deploy/CSUM.1",
      "booted": true,
      "origin": "ostree-image-signed:docker://ghcr.io/x",
      "has_etc": true
    }
  ],
  "boot_loader": "loader.1",
  "boot_links": {
    "boot.1": "boot.1.1"
  },
  "entries": [
    {
      "file": "ostree-1.conf",
      "title": "Bazzite",
      "version": "1",
      "linux": "/vmlinuz",
      "initrd": "/initramfs.img",
      "options": "rw ostree=/ostree/boot.1/default/bb/0",
      "ostree": "/ostree/boot.1/default/bb/0",
      "deployment": "/ostree/deploy/default/deploy/CSUM.1"
    }
  ],
  "prepare_root": {
    "composefs": "yes",
    "readonly": "true",
    "files": ["/usr/lib/ostree/prepare-root.conf"]
  },
  "repo": {
    "mode": "bare",
    "sysroot_readonly": "true",
    "sysroot_bootloader": "none",
    "ex_fsverity": {
      "required": "no"
    }
  },
  "bootupd_state": true,
  "update_initramfs_ostree": true,
  "grubenv": {
    "boot_success": "1",
    "boot_counter": "2",
    "next_entry": "0"
  },
  "image": {
    "image": "ghcr.io/x",
    "transport": "registry",
    "digest": "sha256:1",
    "version": "44.1"
  }
}
"#;
        assert_eq!(json(&s, "/sysroot/").pretty(), csum(want));
        assert_eq!(*calls.borrow(), ["bootc status --json"]);
        assert_eq!(s.warnings(), Vec::<String>::new());
    }

    /// Every key but `unread` is there on a system that has none of it.
    #[test]
    fn a_system_without_any_of_it() {
        assert_eq!(
            json_of(&[]).compact(),
            r#"{"booted":false,"karg":null,"physical_root":"/sysroot","stateroot":null,"booted_deployment":null,"deployments":[],"boot_loader":null,"boot_links":{},"entries":[],"prepare_root":{"composefs":null,"readonly":null,"files":[]},"repo":null,"bootupd_state":false,"update_initramfs_ostree":false,"grubenv":null,"image":null}"#
        );
    }

    /// A physical root that is `/` itself: the paths have no `//`.
    #[test]
    fn the_physical_root_at_the_top() {
        // autorewritten
        let t = Tree::new("ostree-top");
        t.dir(&csum("/ostree/deploy/default/deploy/CSUM.0"))
            .dir("/ostree/repo/config");
        let v = json(&sys(&t), "/");
        assert_eq!(part(&v, &["physical_root"]), "\"\"");
        assert_eq!(part(&v, &["unread"]), r#"["/ostree/repo/config"]"#);
        assert_eq!(
            of_deployments(&v, "path"),
            csum(r#"["/ostree/deploy/default/deploy/CSUM.0"]"#)
        );
    }

    #[test]
    fn deployments_are_real_directories() {
        // autorewritten
        let dir = csum("/sysroot/ostree/deploy/default/deploy/CSUM");
        let t = Tree::new("ostree-deployments");
        t.file(
            "/proc/cmdline",
            csum("ostree=/ostree/deploy/default/deploy/CSUM.007"),
        )
        .dir(&format!("{dir}.10"))
        .dir(&format!("{dir}.007/etc"))
        .dir(&format!("{dir}.2"))
        .file(&format!("{dir}.3"), "")
        .symlink(&format!("{dir}.4"), &csum("CSUM.2"))
        .dir("/sysroot/ostree/deploy/default/deploy/short.1")
        .symlink("/sysroot/ostree/deploy/link", "default");
        let v = json(&sys(&t), "/sysroot");
        // By number, not by letter, and a stateroot that is a link as well.
        assert_eq!(of_deployments(&v, "serial"), "[2,7,10,2,7,10]");
        // The path has the name as it is written.
        assert_eq!(
            of_deployments(&v, "path"),
            csum(
                r#"["/ostree/deploy/default/deploy/CSUM.2","/ostree/deploy/default/deploy/CSUM.007","/ostree/deploy/default/deploy/CSUM.10","/ostree/deploy/link/deploy/CSUM.2","/ostree/deploy/link/deploy/CSUM.007","/ostree/deploy/link/deploy/CSUM.10"]"#
            )
        );
        // Only the one of the stateroot that the command line names.
        assert_eq!(
            of_deployments(&v, "booted"),
            "[false,true,false,false,false,false]"
        );
        assert_eq!(
            of_deployments(&v, "has_etc"),
            "[false,true,false,false,true,false]"
        );
    }

    /// What the command line leads to is said by its name alone, also where
    /// `deployments` leaves it out (a file here); a path to anything else is
    /// no deployment.
    #[test]
    fn the_booted_deployment_is_the_command_lines() {
        // autorewritten
        let booted = |target: &str| {
            let t = Tree::new("ostree-booted-by");
            t.file("/proc/cmdline", format!("ostree={target}\n"))
                .file(&csum("/sysroot/ostree/deploy/default/deploy/CSUM.1"), "")
                .dir("/sysroot/ostree/repo");
            let v = json(&sys(&t), "/sysroot");
            assert_eq!(part(&v, &["karg"]), format!("\"{target}\""));
            assert_eq!(part(&v, &["deployments"]), "[]");
            part(&v, &["stateroot"]) + " " + &part(&v, &["booted_deployment"])
        };
        let there = csum("/ostree/deploy/default/deploy/CSUM.1");
        assert_eq!(booted(&there), format!("\"default\" \"{there}\""));
        assert_eq!(booted("/ostree/repo"), "null null");
        assert_eq!(booted("/nope"), "null null");
        assert_eq!(booted(""), "null null");
    }

    #[test]
    fn origins() {
        // autorewritten
        let origin = |text: &str| {
            let deployment = csum("/sysroot/ostree/deploy/default/deploy/CSUM.0");
            let v = json_of(&[
                (&format!("{deployment}/usr/x"), ""),
                (&format!("{deployment}.origin"), text),
            ]);
            of_deployments(&v, "origin")
        };
        assert_eq!(origin("[origin]\nrefspec=fedora:x\n"), r#"["fedora:x"]"#);
        assert_eq!(
            origin("[origin]\nrefspec=fedora:x\ncontainer-image-reference=docker://x\n"),
            r#"["docker://x"]"#
        );
        // An empty image is still the one that counts.
        assert_eq!(
            origin("[origin]\nrefspec=fedora:x\ncontainer-image-reference=\n"),
            r#"[""]"#
        );
        assert_eq!(origin("[other]\nrefspec=fedora:x\n"), "[null]");
        assert_eq!(origin(""), "[null]");
    }

    #[test]
    fn loader_entries_by_name() {
        // autorewritten
        let t = Tree::new("ostree-entries");
        t.dir("/sysroot/ostree/deploy")
            .file("/boot/loader/entries/b10.conf", "")
            // The first line of a key counts, parted by any white space; a
            // key alone is there, an unknown or commented one isn't.
            .file(
                "/boot/loader/entries/b2.conf",
                "# title no\n\n title\t Two  words \ntitle x\nversion\nTITLE x\noptions ostree=/ostree/deploy\noptions ostree=/x\n",
            )
            .file("/boot/loader/entries/b3.conf", "options ro ostree=\n")
            .file("/boot/loader/entries/c.CONF", "")
            .file("/boot/loader/entries/c.conf.bak", "")
            // One that can't be read.
            .dir("/boot/loader/entries/c.conf")
            // The physical root's /boot isn't looked at.
            .file("/sysroot/boot/loader/entries/d.conf", "");
        let v = json(&sys(&t), "/sysroot");
        assert_eq!(
            v.arr_at(&["entries"])
                .iter()
                .map(Value::compact)
                .collect::<Vec<_>>(),
            [
                r#"{"file":"b2.conf","title":"Two  words","version":"","linux":null,"initrd":null,"options":"ostree=/ostree/deploy","ostree":"/ostree/deploy","deployment":null}"#,
                r#"{"file":"b3.conf","title":null,"version":null,"linux":null,"initrd":null,"options":"ro ostree=","ostree":"","deployment":null}"#,
                r#"{"file":"b10.conf","title":null,"version":null,"linux":null,"initrd":null,"options":null,"ostree":null,"deployment":null}"#,
            ]
        );
        // A real directory in the loader link's place.
        assert_eq!(part(&v, &["boot_loader"]), "null");
    }

    #[test]
    fn boot_links_are_links() {
        // autorewritten
        let t = Tree::new("ostree-boot-links");
        t.symlink("/sysroot/ostree/boot.1", "boot.1.0")
            .symlink("/sysroot/ostree/boot.0", "/dangling/")
            .symlink("/sysroot/ostree/bootx", "boot.1")
            .dir("/sysroot/ostree/boot.1.0")
            .symlink("/boot/bootupd-state.json", "nowhere");
        let v = json(&sys(&t), "/sysroot");
        assert_eq!(
            part(&v, &["boot_links"]),
            r#"{"boot.0":"/dangling/","boot.1":"boot.1.0"}"#
        );
        assert_eq!(part(&v, &["bootupd_state"]), "false");
    }

    /// /etc's prepare-root.conf replaces /usr/lib's whole, as ostree's
    /// `GKeyFile` loading does: no key falls back to /usr/lib's.
    #[test]
    fn prepare_root_last_file_wins() {
        // autorewritten
        let yes = "[composefs]\nenabled=yes\n[sysroot]\nreadonly=true\n";
        let verity = "[composefs]\nenabled=verity\n";
        let signed = "[composefs]\nenabled=signed\n";
        let readonly = "[sysroot]\nreadonly=true\n";
        let (usr, etc) = ([USR_CONF].as_slice(), [ETC_CONF].as_slice());
        let both = [USR_CONF, ETC_CONF];
        for (files, want, read) in [
            (vec![(USR_CONF, yes)], [Some("yes"), Some("true")], usr),
            (vec![(ETC_CONF, yes)], [Some("yes"), Some("true")], etc),
            (
                vec![(USR_CONF, yes), (ETC_CONF, verity)],
                [Some("verity"), None],
                &both,
            ),
            (
                vec![(USR_CONF, verity), (ETC_CONF, readonly)],
                [None, Some("true")],
                &both,
            ),
            (
                vec![(USR_CONF, signed), (ETC_CONF, "")],
                [None, None],
                &both,
            ),
            (vec![], [None, None], &[]),
        ] {
            let want = Obj::new()
                .set("composefs", want[0])
                .set("readonly", want[1])
                .set("files", read.to_vec())
                .build();
            let got = part(&json_of(&files), &["prepare_root"]);
            assert_eq!(got, want.compact(), "{files:?}");
        }
    }

    /// A config that is there and can't be read (a directory in its place)
    /// isn't one that doesn't ask for fs-verity: said, and recorded for
    /// load.  /usr/lib's is no matter where /etc's, which replaces it, reads.
    #[test]
    fn unread_configs_are_said() {
        // autorewritten
        // The `unread` and `prepare_root` of a system of FILES, with a
        // directory in the place of each of DIRS.
        let look = |files: &[(&str, &str)], dirs: &[&str]| {
            let t = Tree::new("ostree-unread");
            t.dir("/sysroot/ostree");
            for (path, text) in files {
                t.file(path, text);
            }
            for path in dirs {
                t.dir(path);
            }
            let s = sys(&t);
            let v = json(&s, "/sysroot");
            let unread: Vec<String> = v
                .arr_at(&["unread"])
                .iter()
                .filter_map(|f| f.as_str().map(str::to_string))
                .collect();
            assert_eq!(v.get("unread").is_none(), unread.is_empty());
            let said = unread.iter().map(|f| {
                let why = s.read_or_why(f).expect_err("it can be read");
                format!("ostree: {f} can't be read ({why}), so whether it asks for fs-verity, which the archiver doesn't keep, can't be told: if it does, the restored system won't boot, or ostree won't take its restored objects")
            });
            assert_eq!(s.warnings(), said.collect::<Vec<_>>());
            assert_eq!(part(&v, &["repo"]), "null");
            (unread, part(&v, &["prepare_root"]))
        };
        let none = r#"{"composefs":null,"readonly":null,"files":[]}"#;
        let yes = "[composefs]\nenabled=yes\n[sysroot]\nreadonly=true\n";
        assert_eq!(look(&[], &[]), (vec![], none.to_string()));
        assert_eq!(look(&[], &[USR_CONF]).0, [USR_CONF]);
        assert_eq!(look(&[], &[REPO_CONF]).0, [REPO_CONF]);
        // Of the two only /etc's, which would have counted.
        assert_eq!(look(&[], &[USR_CONF, ETC_CONF]).0, [ETC_CONF]);
        assert_eq!(look(&[(ETC_CONF, yes)], &[USR_CONF]).0, [""; 0]);

        // /usr/lib's isn't what counts.
        let (unread, prepare) = look(&[(USR_CONF, yes)], &[ETC_CONF, REPO_CONF]);
        assert_eq!(unread, [ETC_CONF, REPO_CONF]);
        assert_eq!(prepare, none.replace("[]", &format!("[\"{USR_CONF}\"]")));
        // But one that asks for fs-verity still does, for load to refuse.
        for mode in ["verity", "signed"] {
            let (unread, prepare) = look(&[(USR_CONF, &yes.replace("yes", mode))], &[ETC_CONF]);
            assert_eq!(unread, [ETC_CONF]);
            assert_eq!(
                prepare,
                format!(r#"{{"composefs":"{mode}","readonly":"true","files":["{USR_CONF}"]}}"#)
            );
        }
    }

    #[test]
    fn the_repositorys_fs_verity() {
        // autorewritten
        let fsverity = |text: &str| part(&json_of(&[(REPO_CONF, text)]), &["repo", "ex_fsverity"]);
        // Every key, each at its first place with its last value.
        assert_eq!(
            fsverity(
                "[ex-fsverity]\nrequired=yes\nopportunistic=1\n[core]\nmode=bare\n[ex-fsverity]\nrequired=no\n"
            ),
            r#"{"required":"no","opportunistic":"1"}"#
        );
        // A section with nothing in it is none.
        assert_eq!(
            fsverity("[ex-fsverity]\n[ex-integrity]\nfsverity=yes\n"),
            "null"
        );
        assert_eq!(fsverity(""), "null");
    }

    #[test]
    fn the_first_grubenv_that_reads() {
        // autorewritten
        const FEDORA: &str = "/boot/grub2/grubenv";
        const OTHERS: &str = "/boot/grub/grubenv";
        let grubenv = |t: &Tree| part(&json(&sys(t), "/sysroot"), &["grubenv"]);
        // The first line of a variable counts, its value as it stands.
        let t = Tree::new("ostree-grubenv");
        t.file(OTHERS, "boot_success= 1 \nboot_success=0\nnext_entry=a=b\n");
        let others = r#"{"boot_success":" 1 ","boot_counter":null,"next_entry":"a=b"}"#;
        assert_eq!(grubenv(&t), others);
        t.dir(FEDORA);
        assert_eq!(grubenv(&t), others);
        // An empty one reads too.
        let t = Tree::new("ostree-grubenv-empty");
        t.file(FEDORA, "").file(OTHERS, "boot_success=1\n");
        assert_eq!(
            grubenv(&t),
            r#"{"boot_success":null,"boot_counter":null,"next_entry":null}"#
        );
    }

    /// openKylin's update-initramfs writes under /boot/ostree (bs1-luks's
    /// `lk_ostree_ith`); Debian's stock one, dracut alone (Fedora's atomic
    /// desktops) or none isn't that.
    #[test]
    fn update_initramfs_ostree_by_its_text() {
        // autorewritten
        const USR: &str = "/usr/sbin/update-initramfs";
        const SBIN: &str = "/sbin/update-initramfs";
        let kylin = "#!/bin/sh\nif [ -e /etc/ostree-release ] && [ -d /boot/ostree ]; then\n\tBOOTDIR=\"/boot/ostree/${osname}-${bootcsum}\"\nfi\n";
        let debian = "#!/bin/sh\nBOOTDIR=/boot\n";
        for (files, want) in [
            (vec![(USR, kylin)], true),
            (vec![(SBIN, kylin)], true),
            (vec![(USR, debian)], false),
            // The first that reads decides.
            (vec![(USR, debian), (SBIN, kylin)], false),
            (vec![("/usr/bin/dracut", "x")], false),
            (vec![], false),
        ] {
            let t = Tree::new("ostree-update-initramfs");
            for (path, text) in &files {
                t.file(path, text);
            }
            let s = sys(&t);
            assert_eq!(update_initramfs_ostree(&s), want, "{files:?}");
            assert_eq!(
                json(&s, "/sysroot").get_bool("update_initramfs_ostree"),
                Some(want)
            );
        }
    }

    #[test]
    fn the_image_as_bootc_has_it() {
        // autorewritten
        let image = |answer: &str| {
            let t = Tree::new("ostree-bootc");
            let runner = FakeRunner::default().with("bootc status --json", answer);
            let s = Sys::new(t.root(), Box::new(runner), false);
            part(&json(&s, "/sysroot"), &["image"])
        };
        let nulls = r#"{"image":null,"transport":null,"digest":null,"version":null}"#;
        // No image: not booted from one, or an answer that isn't JSON.
        for answer in ["", "bootc: no", "{}", r#"{"status": {"booted": null}}"#] {
            assert_eq!(image(answer), "null", "{answer}");
        }
        // One that bootc says nothing of, or not in text.
        for said in ["null", "[]", r#"{"image": "x", "version": 45}"#] {
            let answer = format!(r#"{{"status": {{"booted": {{"image": {said}}}}}}}"#);
            assert_eq!(image(&answer), nulls, "{said}");
        }
    }

    #[test]
    fn ostree_by_its_own_signs() {
        // autorewritten
        const OTHER: &str = "26 1 253:1 / / rw - ext4 /dev/vda1 rw\n";
        let detected = |mounts: &str, cmdline: &str| {
            let t = Tree::new("ostree-detect");
            t.file("/proc/cmdline", cmdline);
            detect(&sys(&t), &crate::mounts::parse_mountinfo(mounts))
        };
        assert!(detected(OTHER, "ro ostree=/x\n"));
        assert!(detected(OTHER, "ostree=\n"));
        assert!(!detected(OTHER, "ro\n"));
        // `/` itself, an overlay, and named `composefs` alone; one that
        // another mount covers still counts.
        let mount =
            |at: &str, fs: &str, source: &str| format!("51 1 0:42 / {at} ro - {fs} {source} ro\n");
        assert!(detected(&mount("/", "overlay", "composefs"), ""));
        assert!(detected(&(mount("/", "overlay", "composefs") + OTHER), ""));
        assert!(!detected(&mount("/mnt", "overlay", "composefs"), ""));
        assert!(!detected(&mount("/", "ext4", "composefs"), ""));
        assert!(!detected(&mount("/", "overlay", "composefs:eb3d"), ""));

        // ostree-prepare-root's file, whatever it is.
        let t = Tree::new("ostree-detect-file");
        assert!(!detect(&sys(&t), &[]));
        t.symlink("/run/ostree-booted", "nowhere");
        assert!(detect(&sys(&t), &[]));
    }

    // The mounts and command lines are those P1 read on 2026-12-26
    // (docs/design/bazzite45-aurora.md), the digests cut short: Aurora on
    // bootc's composefs backend and on ostree, and an ordinary system.
    const BACKEND: &str = "52 1 0:41 / / ro,relatime shared:1 - overlay composefs:eb3dbd8fa996 ro,seclabel,lowerdir=/proc/self/fd/5::/proc/self/fd/6,redirect_dir=on,metacopy=on,verity=require\n48 52 0:37 / /sysroot ro,relatime shared:2 - btrfs /dev/vda3 rw,seclabel,subvolid=5,subvol=/\n";
    const BACKEND_ARGS: &str = "BOOT_IMAGE=(hd0,gpt3)/boot/bootc_composefs-eb3dbd8fa996/vmlinuz root=UUID=c29830c6 rw composefs.digest=v1-sha512-12:eb3dbd8fa996 quiet rhgb\n";
    const OSTREE: &str = "51 1 0:42 / / ro,relatime shared:1 - overlay composefs ro,seclabel,lowerdir+=/run/ostree/.private/cfsroot-lower,datadir+=/sysroot/ostree/repo/objects,redirect_dir=on,metacopy=on\n52 51 0:37 /root /sysroot ro,relatime shared:3 - btrfs /dev/vda3 rw,seclabel,subvolid=258,subvol=/root\n";
    const OSTREE_ARGS: &str = "BOOT_IMAGE=(hd0,gpt2)/boot/ostree/default-ff150f8c/vmlinuz-7.3.9-300.fc45.x86_64 ostree=/ostree/boot.0/default/ff150f8c/0 root=UUID=d1d4fb06 rootflags=subvol=root rw quiet rhgb\n";
    const EXT4: &str = "26 1 253:1 / / rw,relatime shared:1 - ext4 /dev/vda1 rw\n";
    const EXT4_ARGS: &str = "BOOT_IMAGE=/boot/vmlinuz-6.12 root=UUID=x ro quiet\n";

    const BY_MOUNT: &str = "its / is mounted from a composefs image by digest";
    const BY_CMDLINE: &str =
        "its kernel command line has composefs= or composefs.digest=, and no ostree=";

    const AURORA: &str = "Aurora (Version: 45.20261222.1) (ID=aurora, VERSION_ID=45)";

    /// The whole refusal, by the system's NAME and the SIGN.
    fn refusal(name: &str, sign: &str) -> String {
        format!(
            "this is {name}, installed with bootc's own composefs backend and not with ostree ({sign}), and bko-holt dump doesn't support that backend: it can require fs-verity on the system's files, which a backup doesn't keep, so the restored system may not start"
        )
    }

    /// `composefs_backend` in S, with these MOUNTS and this os-release.
    fn asked(s: &Sys, mounts: &str, os: &str) -> Option<String> {
        let mounts = crate::mounts::parse_mountinfo(mounts);
        composefs_backend(s, &mounts, Some(&crate::osrel::parse(os)))
    }

    /// `asked` of a running system: its kernel command line is ARGS, and
    /// BOOTED says whether it has /run/ostree-booted.
    fn refused(mounts: &str, args: &str, booted: bool, os: &str) -> Option<String> {
        let t = Tree::new("ostree-composefs-backend");
        t.file("/proc/cmdline", args);
        if booted {
            t.file("/run/ostree-booted", "");
        }
        asked(&sys(&t), mounts, os)
    }

    /// bootc's composefs backend is refused by either of its signs and
    /// whatever the os-release.
    #[test]
    fn composefs_backend_by_its_signs() {
        // autorewritten
        // Each sign alone: `/` (its transient form as well, and one that
        // another mount covers), whatever else says ostree, and the command
        // line's two words.
        let covered = format!("{BACKEND}{EXT4}");
        let transient = BACKEND.replace("composefs:", "transient:composefs=");
        for (mounts, args, booted) in [
            (BACKEND, BACKEND_ARGS, false),
            (BACKEND, EXT4_ARGS, false),
            (BACKEND, OSTREE_ARGS, true),
            (covered.as_str(), EXT4_ARGS, false),
            (transient.as_str(), EXT4_ARGS, false),
        ] {
            assert_eq!(
                refused(mounts, args, booted, AURORA45),
                Some(refusal(AURORA, BY_MOUNT)),
                "{mounts} {args}"
            );
        }
        for word in [
            "composefs.digest=v1-sha512-12:eb3d",
            "composefs=eb3d",
            "composefs=?eb3d",
            "composefs=",
        ] {
            assert_eq!(
                refused(EXT4, &format!("root=UUID=x rw {word}\n"), false, AURORA45),
                Some(refusal(AURORA, BY_CMDLINE)),
                "{word}"
            );
        }

        // Whatever the os-release, one that isn't supported or none at all
        // too; a system without a name is still told.
        for (os, name) in [
            (
                "PRETTY_NAME=\" Bazzite \"\nID=bazzite\nVERSION_ID=44\n",
                "Bazzite (ID=bazzite, VERSION_ID=44)",
            ),
            (
                "PRETTY_NAME=\" \"\nID=bluefin\n",
                "a system (ID=bluefin, VERSION_ID=)",
            ),
            ("", "a system (ID=, VERSION_ID=)"),
        ] {
            assert_eq!(
                refused(BACKEND, BACKEND_ARGS, false, os),
                Some(refusal(name, BY_MOUNT))
            );
        }
        let t = Tree::new("ostree-composefs-backend-no-os");
        assert_eq!(
            composefs_backend(&sys(&t), &crate::mounts::parse_mountinfo(BACKEND), None),
            Some(refusal("a system (ID=, VERSION_ID=)", BY_MOUNT))
        );

        // In an opened source the command line is the host's: it says
        // nothing, and `/` still does.
        t.file("/proc/cmdline", BACKEND_ARGS);
        let opened = sys(&t).with_source(Some(crate::sys::SourceChroot {
            altroot: "/mnt/bko-src".into(),
            ..Default::default()
        }));
        assert_eq!(asked(&opened, EXT4, AURORA45), None);
        assert_eq!(
            asked(&opened, BACKEND, AURORA45),
            Some(refusal(AURORA, BY_MOUNT))
        );
    }

    /// No ostree system is refused, nor an ordinary one.
    #[test]
    fn composefs_backend_is_neither_ostree_nor_ordinary() {
        // autorewritten
        // ostree, whichever of its own signs is there; a composefs word
        // beside one of them says nothing.
        for (mounts, args, booted) in [
            (OSTREE, OSTREE_ARGS, true),
            (OSTREE, OSTREE_ARGS, false),
            (OSTREE, EXT4_ARGS, false),
            (EXT4, OSTREE_ARGS, false),
            (OSTREE, BACKEND_ARGS, false),
            (EXT4, "root=UUID=x ostree=auto composefs=x\n", false),
            (EXT4, BACKEND_ARGS, true),
        ] {
            assert_eq!(refused(mounts, args, booted, AURORA45), None, "{args}");
        }
        // Ordinary systems, one with an overlay for `/`; words that only
        // look like the backend's; and a composefs mounted elsewhere.
        let live = "26 1 0:27 / / rw,relatime - overlay overlayroot rw,lowerdir=/l,upperdir=/u\n";
        let elsewhere = format!("{EXT4}{}", BACKEND.replace(" / / ro", " / /mnt/x ro"));
        for (mounts, args) in [
            (EXT4, EXT4_ARGS),
            (live, EXT4_ARGS),
            (elsewhere.as_str(), EXT4_ARGS),
            (
                EXT4,
                "root=UUID=x ostree.prepare-root.composefs=0 x.composefs=1 composefs composefs.digest\n",
            ),
        ] {
            assert_eq!(
                refused(mounts, args, false, "ID=debian\nVERSION_ID=13\n"),
                None,
                "{args}"
            );
        }
    }
}
