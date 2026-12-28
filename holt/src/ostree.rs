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

    // Each of these may warn of a file too large to read: their order is
    // the warnings'.
    let deployments = deployments(sys, phys, booted.as_deref());
    let entries = loader_entries(sys, phys);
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
        .set("boot_links", boot_links(sys, phys))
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
        .find_map(|p| sys.read(p))
        .is_some_and(|t| t.contains("/boot/ostree"))
}

/// The booted image as `bootc status --json` names it, when bootc is there.
fn bootc_image(sys: &Sys) -> Value {
    let Some(out) = sys.run("bootc", &["status", "--json"]) else {
        return Value::Null;
    };
    let Ok(v) = crate::json::parse(&out) else {
        return Value::Null;
    };
    let img = v.at(&["status", "booted", "image"]);
    let s = |p: &[&str]| {
        img.and_then(|i| i.at(p))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    if img.is_none() {
        return Value::Null;
    }
    Obj::new()
        .set("image", s(&["image", "image"]))
        .set("transport", s(&["image", "transport"]))
        .set("digest", s(&["imageDigest"]))
        .set("version", s(&["version"]))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    #[test]
    fn kargs_and_ini() {
        assert_eq!(
            karg("BOOT_IMAGE=(hd0,gpt2)/ostree/x/vmlinuz ostree=/ostree/boot.1/default/abc/0 rw\n")
                .as_deref(),
            Some("/ostree/boot.1/default/abc/0")
        );
        assert_eq!(karg("root=UUID=x ro"), None);
        assert_eq!(
            karg("root=UUID=x rw ostree=/ostree/boot.1/default/abc/0\n").as_deref(),
            Some("/ostree/boot.1/default/abc/0")
        );
        let i = parse_ini(
            "[core]\nrepo_version=1\nmode=bare\n\n# c\n[sysroot]\nreadonly=true\nbootloader=none\n[remote \"default\"]\nurl=quay.io/x@sha256:1\n",
        );
        assert_eq!(ini_get(&i, "core", "mode"), Some("bare"));
        assert_eq!(ini_get(&i, "sysroot", "bootloader"), Some("none"));
        assert_eq!(
            ini_get(&i, "remote \"default\"", "url"),
            Some("quay.io/x@sha256:1")
        );
        assert_eq!(ini_get(&i, "core", "nope"), None);
        let p = parse_ini("[composefs]\nenabled = yes\n[sysroot]\nreadonly = true\n");
        assert_eq!(ini_get(&p, "composefs", "enabled"), Some("yes"));
        let c = "10e6a37fe91449ab0256dc707f50023505f76d29b6d34844b63843d0950f7de6";
        assert_eq!(
            parse_deployment(&format!("{c}.1")),
            Some((c.to_string(), 1))
        );
        assert_eq!(parse_deployment(&format!("{c}.1.origin")), None);
        assert_eq!(parse_deployment("short.1"), None);
        assert_eq!(
            deployment_of(&format!("/ostree/deploy/default/deploy/{c}.0")),
            Some(("default".into(), format!("{c}.0")))
        );
        assert_eq!(
            deployment_of(&format!("/ostree/deploy/default/deploy/{c}.0/etc")),
            None
        );
    }

    #[test]
    fn resolves_the_boot_chain() {
        let t = Tree::new("ostree-resolve");
        let c = "10e6a37fe91449ab0256dc707f50023505f76d29b6d34844b63843d0950f7de6";
        t.dir(&format!("/sysroot/ostree/deploy/default/deploy/{c}.1/etc"))
            .dir(&format!("/sysroot/ostree/deploy/default/deploy/{c}.0"))
            .symlink("/sysroot/ostree/boot.1", "boot.1.1")
            .symlink(
                "/sysroot/ostree/boot.1.1/default/bb/0",
                &format!("../../../deploy/default/deploy/{c}.1"),
            )
            .symlink(
                "/sysroot/ostree/boot.1.1/default/bb/1",
                &format!("../../../deploy/default/deploy/{c}.0"),
            )
            .symlink("/sysroot/abs", "/ostree/boot.1")
            .symlink("/sysroot/loop", "loop");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(
            resolve(&s, "/sysroot", "/ostree/boot.1/default/bb/0").as_deref(),
            Some(format!("/ostree/deploy/default/deploy/{c}.1").as_str())
        );
        assert_eq!(
            resolve(&s, "/sysroot/", "/ostree/boot.1/default/bb/1/etc/..").as_deref(),
            Some(format!("/ostree/deploy/default/deploy/{c}.0").as_str())
        );
        // An absolute link is taken from the physical root's top, not the host's.
        assert_eq!(
            resolve(&s, "/sysroot", "/abs/default/bb/0/etc").as_deref(),
            Some(format!("/ostree/deploy/default/deploy/{c}.1/etc").as_str())
        );
        assert_eq!(resolve(&s, "/sysroot", "/ostree/boot.1/default/bb/2"), None);
        assert_eq!(resolve(&s, "/sysroot", "/loop/x"), None);
        assert_eq!(resolve(&s, "/sysroot", "/").as_deref(), Some("/"));
    }

    /// /etc's prepare-root.conf replaces /usr/lib's whole, as ostree's
    /// `GKeyFile` loading does: no key falls back to /usr/lib's.
    #[test]
    fn prepare_root_last_file_wins() {
        let pr = |usr: Option<&str>, etc: Option<&str>| {
            let t = Tree::new("ostree-prepare-root");
            t.dir("/sysroot/ostree");
            if let Some(u) = usr {
                t.file("/usr/lib/ostree/prepare-root.conf", u);
            }
            if let Some(e) = etc {
                t.file("/etc/ostree/prepare-root.conf", e);
            }
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
            let v = json(&s, "/sysroot");
            let g = |k: &str| {
                v.at(&["prepare_root", k])
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            (
                g("composefs"),
                g("readonly"),
                v.at(&["prepare_root", "files"])
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len),
            )
        };
        let o = |s: &str| Some(s.to_string());
        assert_eq!(
            pr(
                Some("[composefs]\nenabled=yes\n[sysroot]\nreadonly=true\n"),
                None
            ),
            (o("yes"), o("true"), 1)
        );
        assert_eq!(
            pr(
                Some("[composefs]\nenabled=yes\n[sysroot]\nreadonly=true\n"),
                Some("[composefs]\nenabled=verity\n")
            ),
            (o("verity"), None, 2)
        );
        assert_eq!(
            pr(
                Some("[composefs]\nenabled=verity\n"),
                Some("[sysroot]\nreadonly=true\n")
            ),
            (None, o("true"), 2)
        );
        assert_eq!(
            pr(Some("[composefs]\nenabled=signed\n"), Some("")),
            (None, None, 2)
        );
        assert_eq!(pr(None, None), (None, None, 0));
    }

    /// A config that is there and can't be read (a directory in its place)
    /// isn't one that doesn't ask for fs-verity: said, and recorded for
    /// load.  /usr/lib's is no matter where /etc's, which replaces it, reads.
    #[test]
    fn unread_configs_are_said() {
        const USR: &str = "/usr/lib/ostree/prepare-root.conf";
        const ETC: &str = "/etc/ostree/prepare-root.conf";
        const REPO: &str = "/sysroot/ostree/repo/config";
        let look = |files: &[(&str, &str)], dirs: &[&str]| {
            let t = Tree::new("ostree-unread");
            t.dir("/sysroot/ostree");
            for (p, c) in files {
                t.file(p, c);
            }
            for d in dirs {
                t.dir(d);
            }
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let v = json(&s, "/sysroot");
            let unread: Vec<String> = v
                .get("unread")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
            let w = s.warnings();
            assert_eq!(w.len(), unread.len(), "{w:?}");
            for (w, f) in w.iter().zip(&unread) {
                assert!(
                    w.starts_with(&format!("ostree: {f} can't be read (")),
                    "{w}"
                );
            }
            (v, unread)
        };
        let yes = "[composefs]\nenabled=yes\n";
        let (v, unread) = look(&[(USR, yes)], &[ETC, REPO]);
        assert_eq!(unread, [ETC, REPO]);
        // /usr/lib's isn't what counts.
        assert_eq!(v.at(&["prepare_root", "composefs"]), Some(&Value::Null));
        // But one that asks for fs-verity still does, for load to refuse.
        for m in ["verity", "signed"] {
            let usr = format!("[composefs]\nenabled={m}\n");
            let (v, unread) = look(&[(USR, usr.as_str())], &[ETC]);
            assert_eq!(unread, [ETC]);
            let got = v.at(&["prepare_root", "composefs"]);
            assert_eq!(got.and_then(Value::as_str), Some(m));
        }
        assert_eq!(look(&[(ETC, yes)], &[USR]).1, Vec::<String>::new());
        assert_eq!(look(&[], &[USR]).1, [USR]);
        let (v, unread) = look(&[], &[]);
        assert_eq!((v.get("unread"), unread.len()), (None, 0));
    }

    /// openKylin's update-initramfs writes under /boot/ostree (bs1-luks's
    /// `lk_ostree_ith`); Debian's stock one, dracut alone (Fedora's atomic
    /// desktops) or none isn't that.
    #[test]
    fn update_initramfs_ostree_by_its_text() {
        let has = |files: &[(&str, &str)]| {
            let t = Tree::new("ostree-update-initramfs");
            for (p, x) in files {
                t.file(p, x);
            }
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
            (
                update_initramfs_ostree(&s),
                json(&s, "/sysroot").get("update_initramfs_ostree").cloned(),
            )
        };
        let kylin = "#!/bin/sh\nif [ -e /etc/ostree-release ] && [ -d /boot/ostree ]; then\n\tBOOTDIR=\"/boot/ostree/${osname}-${bootcsum}\"\nfi\n";
        let debian = "#!/bin/sh\nBOOTDIR=/boot\n";
        assert_eq!(
            has(&[("/usr/sbin/update-initramfs", kylin)]),
            (true, Some(Value::Bool(true)))
        );
        assert!(has(&[("/sbin/update-initramfs", kylin)]).0);
        assert_eq!(
            has(&[("/usr/sbin/update-initramfs", debian)]),
            (false, Some(Value::Bool(false)))
        );
        assert!(!has(&[("/usr/bin/dracut", "x")]).0);
        assert!(!has(&[]).0);
    }

    /// bootc's composefs backend is refused by either of its signs and
    /// whatever the os-release; no ostree system is, nor an ordinary one.
    /// The mounts and command lines are those P1 read on 2026-12-26
    /// (docs/design/bazzite45-aurora.md), the digests cut short.
    #[test]
    fn composefs_backend_by_its_signs() {
        const BACKEND: &str = "52 1 0:41 / / ro,relatime shared:1 - overlay composefs:eb3dbd8fa996 ro,seclabel,lowerdir=/proc/self/fd/5::/proc/self/fd/6,redirect_dir=on,metacopy=on,verity=require\n48 52 0:37 / /sysroot ro,relatime shared:2 - btrfs /dev/vda3 rw,seclabel,subvolid=5,subvol=/\n";
        const BACKEND_ARGS: &str = "BOOT_IMAGE=(hd0,gpt3)/boot/bootc_composefs-eb3dbd8fa996/vmlinuz root=UUID=c29830c6 rw composefs.digest=v1-sha512-12:eb3dbd8fa996 quiet rhgb\n";
        const OSTREE: &str = "51 1 0:42 / / ro,relatime shared:1 - overlay composefs ro,seclabel,lowerdir+=/run/ostree/.private/cfsroot-lower,datadir+=/sysroot/ostree/repo/objects,redirect_dir=on,metacopy=on\n52 51 0:37 /root /sysroot ro,relatime shared:3 - btrfs /dev/vda3 rw,seclabel,subvolid=258,subvol=/root\n";
        const OSTREE_ARGS: &str = "BOOT_IMAGE=(hd0,gpt2)/boot/ostree/default-ff150f8c/vmlinuz-7.3.9-300.fc45.x86_64 ostree=/ostree/boot.0/default/ff150f8c/0 root=UUID=d1d4fb06 rootflags=subvol=root rw quiet rhgb\n";
        const EXT4: &str = "26 1 253:1 / / rw,relatime shared:1 - ext4 /dev/vda1 rw\n";
        const EXT4_ARGS: &str = "BOOT_IMAGE=/boot/vmlinuz-6.12 root=UUID=x ro quiet\n";
        let refused = |mounts: &str, args: &str, booted: bool, os: &str| {
            let t = Tree::new("ostree-composefs-backend");
            t.file("/proc/cmdline", args);
            if booted {
                t.file("/run/ostree-booted", "");
            }
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
            composefs_backend(
                &s,
                &crate::mounts::parse_mountinfo(mounts),
                Some(&crate::osrel::parse(os)),
            )
        };
        let aurora = crate::osrel::tests::AURORA45;
        assert_eq!(
            refused(BACKEND, BACKEND_ARGS, false, aurora).as_deref(),
            Some(
                "this is Aurora (Version: 45.20261222.1) (ID=aurora, VERSION_ID=45), installed with bootc's own composefs backend and not with ostree (its / is mounted from a composefs image by digest), and bko-holt dump doesn't support that backend: it can require fs-verity on the system's files, which a backup doesn't keep, so the restored system may not start"
            )
        );
        // Whatever the ID, one that isn't supported or none at all too.
        for os in [
            "ID=bazzite\nVERSION_ID=44\n",
            "ID=bluefin\nVERSION_ID=45\n",
            "",
        ] {
            assert!(refused(BACKEND, BACKEND_ARGS, false, os).is_some(), "{os}");
        }
        // Each sign alone: `/` (its transient form as well), and the
        // command line's two words.
        assert!(refused(BACKEND, EXT4_ARGS, false, aurora).is_some());
        let transient = BACKEND.replace("composefs:", "transient:composefs=");
        assert!(
            refused(&transient, EXT4_ARGS, false, aurora)
                .is_some_and(|e| e.contains("(its / is mounted from a composefs image by digest)"))
        );
        for word in [
            "composefs.digest=v1-sha512-12:eb3d",
            "composefs=eb3d",
            "composefs=?eb3d",
        ] {
            let e = refused(EXT4, &format!("root=UUID=x rw {word}\n"), false, aurora);
            assert!(
                e.as_deref().is_some_and(|e| e.contains(
                    "(its kernel command line has composefs= or composefs.digest=, and no ostree=)"
                )),
                "{word}: {e:?}"
            );
        }
        // In an opened source the command line is the host's: it says
        // nothing, and `/` still does.
        let t = Tree::new("ostree-composefs-backend-source");
        t.file("/proc/cmdline", BACKEND_ARGS);
        let off = Sys::new(t.root(), Box::new(FakeRunner::default()), true).with_source(Some(
            crate::sys::SourceChroot {
                altroot: "/mnt/bko-src".into(),
                ..Default::default()
            },
        ));
        let opened = |mounts: &str| {
            let os = crate::osrel::parse(aurora);
            composefs_backend(&off, &crate::mounts::parse_mountinfo(mounts), Some(&os))
        };
        assert_eq!(opened(EXT4), None);
        assert!(opened(BACKEND).is_some());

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
            assert_eq!(refused(mounts, args, booted, aurora), None, "{args}");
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
                "root=UUID=x ostree.prepare-root.composefs=0 x.composefs=1 composefs\n",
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
