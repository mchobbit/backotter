//! `bko-holt rewrite LAYOUT TARGET [--check] --reformat MOUNT=TYPE...` (not
//! in the usage: run by load's boot stage for --reformat, as
//! docs/design/reformat.md says).
//!
//! Without --check: the restored system under TARGET has its files that
//! name the old filesystems rewritten, each a small, exact edit, logged as
//! the lines it removes and adds: fstab, the kernel command lines
//! (/etc/kernel/cmdline, /etc/cmdline.d, BLS entries, grubenv,
//! /etc/default/grub, limine.conf and /etc/default/limine, rEFInd's
//! `refind_linux.conf` and refind.conf), systemd mount units,
//! mkinitcpio's btrfs, and the ESPs' GRUB stubs (EFI/*/grub.cfg, whose
//! prefix named a path inside a btrfs subvolume).  A file that
//! isn't as expected stops it, rather than being edited by guesswork.
//!
//! With --check, after the boot stage made the initramfs and the loader:
//! each initramfs image is listed with its generator's tool and must hold
//! the new type's module (or its kernel has it built in); unified kernel
//! images, and those of a generator with no such tool, are only logged as not
//! checked.  A kernel command line still asking for a subvolume fails too
//! (grub-btrfs's old grub-btrfs.cfg only while a grub.cfg reads it).  What
//! else is left of the old type (its UUID next to its name, its tools'
//! configuration) is listed as warnings.
//!
//! A folder that either looks into and can't read is an error: the rest is
//! still done, and the exit is 1.  One that isn't there is empty.
//!
//! Both work the change out again from LAYOUT and the --reformats
//! (`reformat::work_out`), exactly as load did.

use super::layout::mounts_btrfs;
use super::reformat::{self, Change};
use crate::json::Value;
use crate::mounts;
use std::path::{Path, PathBuf};

fn rootflags_word(w: &str, c: &Change) -> Option<String> {
    if let Some(v) = w.strip_prefix("rootflags=") {
        let keep: Vec<&str> = v
            .split(',')
            .filter(|x| {
                !x.is_empty() && *x != "defaults" && reformat::generic_options(x).1.is_empty()
            })
            .collect();
        return if keep.is_empty() {
            None
        } else {
            Some(format!("rootflags={}", keep.join(",")))
        };
    }
    if w.strip_prefix("rootfstype=") == Some(c.from.as_str()) {
        return Some(format!("rootfstype={}", c.to));
    }
    if w.strip_prefix("root=")
        .is_some_and(|v| names_cut_label(v, c))
    {
        return Some(format!("root=UUID={}", c.uuid));
    }
    Some(w.to_string())
}

/// Whether SPEC (an fstab spec, fstab's octal escapes decoded, a `root=`
/// value or a mount unit's `What=`) names change C's filesystem by the
/// label --reformat cut short (`Change::label_was`): `LABEL=OLD`, quoted
/// or not, or `/dev/disk/by-label/OLD`, as udev escapes it or not.  That
/// label is gone at boot (audit rewrite-2).
fn names_cut_label(spec: &str, c: &Change) -> bool {
    let Some(old) = c.label_was.as_deref() else {
        return false;
    };
    if let Some(l) = spec.strip_prefix("LABEL=") {
        let l = l
            .strip_prefix('"')
            .and_then(|x| x.strip_suffix('"'))
            .unwrap_or(l);
        return l == old;
    }
    spec.strip_prefix("/dev/disk/by-label/")
        .is_some_and(|l| l == old || l == udev_escape(old))
}

/// A label as udev names its /dev/disk/by-label link (libblkid's
/// `blkid_encode_string`): ASCII letters, digits, `#+-.:=@_` and non-ASCII
/// characters as they are, any other byte `\xNN`.
fn udev_escape(label: &str) -> String {
    let mut out = String::new();
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() || "#+-.:=@_".contains(ch) || !ch.is_ascii() {
            out.push(ch);
        } else {
            out += &format!("\\x{:02x}", u32::from(ch));
        }
    }
    out
}

/// A kernel command line with the root's old-type options taken out:
/// rootflags= cut to its generic options (gone when none are left),
/// rootfstype= set to the new type.  Unchanged, it's returned as it was.
pub fn cmdline(line: &str, c: &Change) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    let new: Vec<String> = words.iter().filter_map(|w| rootflags_word(w, c)).collect();
    if new.iter().map(String::as_str).eq(words.iter().copied()) {
        return line.to_string();
    }
    // Keep the line's own leading and trailing space.
    let lead = &line[..line.len() - line.trim_start().len()];
    let trail = &line[line.trim_end().len()..];
    format!("{lead}{}{trail}", new.join(" "))
}

/// TEXT of fstab's as the dump has it, which reads what isn't UTF-8 as
/// U+FFFD: one for a byte, or for up to three that start a longer character.
fn as_dumped(text: &str) -> String {
    String::from_utf8_lossy(&Raw::bytes(text)).into_owned()
}

/// Whether fstab's line of the fields F names change C's filesystem: as the
/// dump's fstab does, or by its UUID, once rewritten.  None where the dump's
/// fstab doesn't tell: it hasn't that spec, or only one of this filesystem's
/// that a byte that isn't UTF-8 (U+FFFD there) makes look alike.
fn names_it(f: &[&str], c: &Change) -> Option<bool> {
    let spec = mounts::unescape(f[0]);
    if c.specs.contains(&spec) || spec == format!("UUID={}", c.uuid) {
        return Some(true);
    }
    let spec = mounts::unescape(&as_dumped(f[0]));
    (c.other_specs.contains(&spec) && !c.specs.contains(&spec)).then_some(false)
}

/// The type fstab's line of the fields F gets, where it is one of change C's
/// filesystem: of the old type, unless it names another, or, with AUTO, one
/// that names it and is of a type mount finds it by: the old one, `auto` or a
/// list (the new one's, once rewritten).
fn new_fstab_type(f: &[&str], c: &Change, auto: bool) -> Option<String> {
    let finds = reformat::finds(f[2], &c.from) || reformat::finds(f[2], &c.to);
    let ours = f[2] == c.from || auto && f[2] != c.to && finds;
    (ours && names_it(f, c).unwrap_or(!auto)).then(|| reformat::fstab_type(f[2], &c.from, &c.to))
}

/// Whether fstab's LINE is one of change C's `covering`: another
/// filesystem's, which goes with C's folded mounts.
fn covers(line: &str, c: &Change) -> bool {
    mounts::parse_fstab(&as_dumped(line))
        .into_iter()
        .any(|e| c.covering.contains(&[e.spec, e.file, e.vfstype, e.options]))
}

/// fstab with the reformatted filesystem's entries rewritten: its kept
/// mount gets the new type, options and pass; its folded mounts go, with
/// what would cover them.  Every other line stays byte for byte.
pub fn fstab(text: &str, c: &Change) -> Result<String, String> {
    // By `auto` and lists only where the old type's name doesn't find them
    // all: beside a line of that type, another for the same place stays.
    // Each is told by its spec then, one of the old type too.
    fstab_by(text, c, false).or_else(|e| fstab_by(text, c, true).map_err(|_| e))
}

/// `fstab`, its entries as `new_fstab_type` finds them.
fn fstab_by(text: &str, c: &Change, auto: bool) -> Result<String, String> {
    // The mount points as mounts::parse_fstab has them, and so the dump (an
    // older one has them as written).
    let mount = mounts::mount_point(&c.mount);
    let folded: Vec<String> = c.folded.iter().map(|f| mounts::mount_point(f)).collect();
    let mut out = String::new();
    let (mut kept, mut gone) = (false, Vec::new());
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches('\n');
        // Fields as mounts::parse_fstab splits them (ASCII white space).
        let f: Vec<&str> = body.split_ascii_whitespace().collect();
        let entry = f.len() >= 3 && !f[0].starts_with('#');
        if let Some(ty) = entry.then(|| new_fstab_type(&f, c, auto)).flatten() {
            // fstab(5)'s octal escapes (\040, \011, \012, \134, any \NNN)
            // decoded for the match; the line keeps its own spelling.
            let file = mounts::mount_point(&mounts::unescape(f[1]));
            if file == mount {
                let dump = f.get(4).copied().unwrap_or("0");
                // By its UUID, which stays, where it named the label that
                // is cut (not by the cut one: two can be cut alike).
                let uuid = format!("UUID={}", c.uuid);
                let spec = if names_cut_label(&mounts::unescape(f[0]), c) {
                    uuid.as_str()
                } else {
                    f[0]
                };
                let new = format!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    spec, f[1], ty, c.options, dump, c.passno
                );
                kept = true;
                // One that says all that already stays as it is.
                if f.join("\t") != new {
                    out += &new;
                    out += if line.ends_with('\n') { "\n" } else { "" };
                    continue;
                }
            }
            if folded.contains(&file) {
                gone.push(file);
                continue;
            }
        }
        if covers(line, c) {
            continue;
        }
        out += line;
    }
    if !kept {
        // The boot stage run again (--only boot, or --through close after
        // it stopped): this fstab was rewritten the first time, so its
        // mount has the new type's line and none of the old type's is left.
        let done = text.lines().any(|l| {
            let f: Vec<&str> = l.split_ascii_whitespace().collect();
            f.len() >= 3
                && !f[0].starts_with('#')
                && mounts::mount_point(&mounts::unescape(f[1])) == mount
                && f[2] == c.to
                && names_it(&f, c) != Some(false)
        });
        if done && gone.is_empty() {
            return Ok(text.to_string());
        }
        return Err(format!("no {} line for {} in it", c.from, c.mount));
    }
    if let Some(f) = folded.iter().find(|f| !gone.contains(f)) {
        // Run again too: a kept line that says `auto` is still one of its.
        if gone.is_empty() && out == text {
            return Ok(out);
        }
        return Err(format!("no {} line for {f} in it", c.from));
    }
    Ok(out)
}

/// A BLS entry: its `options` lines through `cmdline()`.
pub fn bls_entry(text: &str, c: &Change) -> String {
    text.split_inclusive('\n')
        .map(|l| {
            let t = l.trim_start();
            match t.strip_prefix("options") {
                Some(rest) if rest.starts_with([' ', '\t']) => {
                    format!("{}options{}", &l[..l.len() - t.len()], cmdline(rest, c))
                }
                _ => l.to_string(),
            }
        })
        .collect()
}

/// A BLS entry on change C's btrfs (Fedora's with /boot inside its root
/// subvolume: kernel-install's 20-grub.install gives `linux` and `initrd`
/// grub2-mkrelpath's `/root/boot/...`): each absolute path on its `linux`,
/// `initrd` and `devicetree` lines through MAP (`reformat::grub_path`), so
/// a path inside a subvolume names where the new filesystem has it; any
/// other word (`$tuned_initrd`) and the spacing stay (audit rewrite-4).
pub fn bls_paths(text: &str, map: impl Fn(&str) -> Option<String>) -> String {
    text.split_inclusive('\n')
        .map(|l| {
            let body = l.trim_end_matches(['\n', '\r']);
            let nl = &l[body.len()..];
            let lead = body.len() - body.trim_start().len();
            let t = &body[lead..];
            let Some(key) = ["linux", "initrd", "devicetree", "devicetree-overlay"]
                .into_iter()
                .find(|k| {
                    t.strip_prefix(k)
                        .is_some_and(|r| r.starts_with([' ', '\t']))
                })
            else {
                return l.to_string();
            };
            let mut out = format!("{}{key}", &body[..lead]);
            for piece in t[key.len()..].split_inclusive([' ', '\t']) {
                let w = piece.trim_end_matches([' ', '\t']);
                out += &map(w).unwrap_or_else(|| w.to_string());
                out += &piece[w.len()..];
            }
            out + nl
        })
        .collect()
}

/// GRUB's environment block: kernelopts= through `cmdline()`, padded with #
/// back to the block's size (1024 bytes) so grub-editenv still takes it.
pub fn grubenv(text: &str, c: &Change) -> Result<String, String> {
    let body = text.trim_end_matches('#');
    let mut out = String::new();
    for l in body.split_inclusive('\n') {
        match l.strip_prefix("kernelopts=") {
            Some(v) => out += &format!("kernelopts={}", cmdline(v, c)),
            None => out += l,
        }
    }
    if out.len() > text.len() {
        return Err("the rewritten block is longer than the old one".into());
    }
    out += &"#".repeat(text.len() - out.len());
    Ok(out)
}

/// grubenv on a filesystem that had GRUB's environment block in btrfs's
/// reserved area and doesn't now (--reformat from btrfs): its `env_block`=
/// line taken out, so GRUB no longer reads a sector the new type uses, and
/// the block's variables VARS (`reformat::grub_env_block`, as GRUB wrote
/// them) put in, each over the file's own (GRUB reads the block after the
/// file), padded with # back to the file's size.  A file with no
/// `env_block`= is left as it is.
pub fn grubenv_unblock(text: &str, vars: &Value) -> Result<String, String> {
    let body = text.trim_end_matches('#');
    if !body
        .split_inclusive('\n')
        .any(|l| l.starts_with("env_block="))
    {
        return Ok(text.to_string());
    }
    let vars: Vec<(&str, &str)> = vars
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v.as_str().unwrap_or_default()))
        .collect();
    let mut out = String::new();
    let mut done: Vec<&str> = Vec::new();
    for l in body.split_inclusive('\n') {
        let name = l.split_once('=').map(|(k, _)| k);
        if name == Some("env_block") {
            continue;
        }
        match vars.iter().find(|(k, _)| Some(*k) == name) {
            Some((k, v)) => {
                out += &format!("{k}={v}\n");
                done.push(k);
            }
            None => out += l,
        }
    }
    for (k, v) in vars.iter().filter(|(k, _)| !done.contains(k)) {
        out += &format!("{k}={v}\n");
    }
    if out.len() > text.len() {
        return Err(format!(
            "GRUB's environment block's variables don't fit in it ({} bytes, the file's {})",
            out.len(),
            text.len()
        ));
    }
    out += &"#".repeat(text.len() - out.len());
    Ok(out)
}

/// A shell assignment's value through `cmdline()`, inside its quotes: the
/// lines whose variable NAMED says, `NAME=` or `NAME+=`.
fn assignments(text: &str, c: &Change, named: impl Fn(&str) -> bool) -> String {
    text.split_inclusive('\n')
        .map(|l| {
            let Some(eq) = l.find('=') else {
                return l.to_string();
            };
            let (key, v) = (&l[..=eq], &l[eq + 1..]);
            if !named(key.trim_end_matches('=').trim_end_matches('+')) {
                return l.to_string();
            }
            let (v, nl) = v.strip_suffix('\n').map_or((v, ""), |x| (x, "\n"));
            let q = v.chars().next().filter(|q| *q == '"' || *q == '\'');
            match q {
                Some(q) if v.len() >= 2 && v.ends_with(q) => {
                    format!("{key}{q}{}{q}{nl}", cmdline(&v[1..v.len() - 1], c))
                }
                _ => format!("{key}{}{nl}", cmdline(v, c)),
            }
        })
        .collect()
}

/// /etc/default/grub: `GRUB_CMDLINE_LINUX` and `GRUB_CMDLINE_LINUX_DEFAULT`
/// through `cmdline()`, inside their quotes.
pub fn default_grub(text: &str, c: &Change) -> String {
    assignments(text, c, |k| {
        matches!(k, "GRUB_CMDLINE_LINUX" | "GRUB_CMDLINE_LINUX_DEFAULT")
    })
}

/// /etc/default/limine (limine-entry-tool, CachyOS): `KERNEL_CMDLINE`[...]=
/// and +=, from which limine-mkinitcpio-hook writes limine.conf again when
/// the boot stage runs mkinitcpio.
pub fn default_limine(text: &str, c: &Change) -> String {
    assignments(text, c, |k| {
        k == "KERNEL_CMDLINE" || (k.starts_with("KERNEL_CMDLINE[") && k.ends_with(']'))
    })
}

/// rEFInd's `refind_linux.conf` (`"TITLE" "OPTIONS"` a line) and refind.conf
/// (a stanza's `options "..."`): each line's last quoted string, or an
/// options line's value, through `cmdline()`.
pub fn refind(text: &str, c: &Change) -> String {
    text.split_inclusive('\n')
        .map(|l| {
            let t = l.trim_start();
            if t.starts_with('#') {
                return l.to_string();
            }
            let opts = t
                .strip_prefix("options")
                .is_some_and(|r| r.starts_with([' ', '\t']));
            let body = l.trim_end_matches('\n');
            let nl = &l[body.len()..];
            if let (Some(end), true) = (body.rfind('"'), body.matches('"').count() >= 2) {
                let start = body[..end].rfind('"').unwrap_or(end);
                return format!(
                    "{}{}{}{nl}",
                    &body[..=start],
                    cmdline(&body[start + 1..end], c),
                    &body[end..]
                );
            }
            if opts {
                let cut = l.len() - t.len() + "options".len();
                return format!("{}{}", &l[..cut], cmdline(&l[cut..], c));
            }
            l.to_string()
        })
        .collect()
}

/// limine.conf: each `cmdline:` / `kernel_cmdline:` through `cmdline()`.
pub fn limine(text: &str, c: &Change) -> String {
    text.split_inclusive('\n')
        .map(|l| {
            let t = l.trim_start();
            for key in ["cmdline:", "kernel_cmdline:", "CMDLINE=", "KERNEL_CMDLINE="] {
                // Bytes, not a str slice: a title like `/Ubuntu 中文版` has
                // no char boundary at every key's length.  A match is ASCII,
                // so `cut` is a boundary.
                if t.as_bytes()
                    .get(..key.len())
                    .is_some_and(|p| p.eq_ignore_ascii_case(key.as_bytes()))
                {
                    let cut = l.len() - t.len() + key.len();
                    return format!("{}{}", &l[..cut], cmdline(&l[cut..], c));
                }
            }
            l.to_string()
        })
        .collect()
}

/// mkinitcpio.conf: btrfs out of MODULES=(), BINARIES=() and HOOKS=().
pub fn mkinitcpio(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|l| {
            for key in ["MODULES=(", "BINARIES=(", "HOOKS=("] {
                if let Some(rest) = l.strip_prefix(key) {
                    if let Some((inside, after)) = rest.split_once(')') {
                        let words: Vec<&str> = inside
                            .split_whitespace()
                            .filter(|w| {
                                !matches!(
                                    w.trim_matches(['"', '\'']),
                                    "btrfs"
                                        | "/usr/bin/btrfs"
                                        | "/bin/btrfs"
                                        | "/sbin/btrfs"
                                        | "/usr/sbin/btrfs"
                                )
                            })
                            .collect();
                        if words.len() != inside.split_whitespace().count() {
                            return format!("{key}{}){after}", words.join(" "));
                        }
                    }
                }
            }
            l.to_string()
        })
        .collect()
}

/// An ESP's GRUB stub (EFI/ID/grub.cfg: grub-install --uefi-secure-boot's
/// `search.fs_uuid UUID root`, `set prefix=($root)'/@root/boot/grub'`,
/// `configfile $prefix/grub.cfg`; Fedora's `search ... --fs-uuid
/// --set=dev UUID`, `set prefix=($dev)/root/boot/grub2`) that finds the
/// reformatted filesystem by UUID: each path on a GRUB device,
/// `(DEV)/PATH` or `(DEV)'PATH'`, through MAP (`reformat::grub_path`,
/// whose bool says `btrfs_relative_path` is set), so a path inside a
/// subvolume names where the new filesystem has it.  The signed GRUB
/// behind shim reads the stub and isn't installed again (`AnduinOS`'s, the
/// grub2 distributions'), and Debian's grub-install remakes only its own
/// EFI/ID one, not the fallback EFI/BOOT copy.  A file not naming UUID
/// is left as it is.
pub fn grub_stub(text: &str, uuid: &str, map: impl Fn(&str, bool) -> Option<String>) -> String {
    if uuid.is_empty()
        || !text
            .to_ascii_lowercase()
            .contains(&uuid.to_ascii_lowercase())
    {
        return text.to_string();
    }
    let relative = text.lines().any(|l| {
        let t = l.trim();
        let t = t.strip_prefix("set ").map_or(t, str::trim_start);
        t.strip_prefix("btrfs_relative_path=")
            .is_some_and(|v| matches!(v.trim().trim_matches(['"', '\'']), "y" | "yes" | "1"))
    });
    text.split_inclusive('\n')
        .map(|l| {
            if l.trim_start().starts_with('#') {
                return l.to_string();
            }
            let mut out = String::new();
            let mut rest = l;
            while let Some(open) = rest.find('(') {
                let Some(close) = rest[open..].find(')').map(|c| open + c) else {
                    break;
                };
                if rest[open + 1..close].contains(char::is_whitespace) {
                    out += &rest[..=open];
                    rest = &rest[open + 1..];
                    continue;
                }
                out += &rest[..=close];
                rest = &rest[close + 1..];
                let quote = rest.chars().next().filter(|q| *q == '\'' || *q == '"');
                let body = &rest[quote.map_or(0, char::len_utf8)..];
                if !body.starts_with('/') {
                    continue;
                }
                let end = match quote {
                    Some(q) => body.find(q).unwrap_or(body.len()),
                    None => body
                        .find(|ch: char| {
                            ch.is_whitespace() || matches!(ch, ';' | '\'' | '"' | '}' | ')')
                        })
                        .unwrap_or(body.len()),
                };
                let path = &body[..end];
                if let Some(q) = quote {
                    out.push(q);
                }
                out += &map(path, relative).unwrap_or_else(|| path.to_string());
                rest = &body[end..];
            }
            out + rest
        })
        .collect()
}

/// The ESPs' GRUB stubs: each EFI/*/grub.cfg on a boot directory.
fn grub_stubs(run: &mut Run<'_>, layout: &Value) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = boot_dirs(layout)
        .iter()
        .flat_map(|d| run.read_dir(&run.at(&format!("{d}/EFI"))))
        .filter(|p| is_dir(p))
        .map(|p| p.join("grub.cfg"))
        .filter(|p| is_file(p))
        .collect();
    v.sort();
    v.dedup();
    v
}

/// A systemd mount unit for the kept mount: Type= and Options= as fstab's.
pub fn mount_unit(text: &str, c: &Change) -> String {
    let wher = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("Where="))
        .map(str::trim);
    let ty = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("Type="))
        .map(str::trim);
    if wher != Some(c.mount.as_str()) || ty != Some(c.from.as_str()) {
        return text.to_string();
    }
    text.split_inclusive('\n')
        .map(|l| {
            let nl = if l.ends_with('\n') { "\n" } else { "" };
            if l.trim().starts_with("Type=") {
                format!("Type={}{nl}", c.to)
            } else if l
                .trim()
                .strip_prefix("What=")
                .is_some_and(|w| names_cut_label(w.trim(), c))
            {
                format!("What=/dev/disk/by-uuid/{}{nl}", c.uuid)
            } else if let Some(o) = l.trim().strip_prefix("Options=") {
                format!("Options={}{nl}", reformat::generic_options(o.trim()).0)
            } else {
                l.to_string()
            }
        })
        .collect()
}

/// `sh -c SCRIPT sh IMAGE`: a dracut image's names, one a line, read with
/// bsdtar as `DRACUT_BSDTAR_READ` reads it (`OpenMandriva`, whose lsinitrd
/// exits non-zero under bsdcpio); non-zero, with a message, when bsdtar
/// fails (even after some names: `bko_ls` counts bsdtar's status, not
/// sed's), a tool is missing, or nothing comes out.
pub(crate) fn bsdtar_list_script() -> String {
    format!(
        "{}l=$(bko_ls \"$1\") && [ -n \"$l\" ] || {{ echo \"bsdtar can't list $1\" >&2; exit 1; }}; printf '%s\\n' \"$l\"",
        super::commands::DRACUT_BSDTAR_READ
    )
}

// ---- running it ------------------------------------------------------------

/// The paths in the folder P, sorted, of what `std::fs::read_dir` GOT, and
/// what to say where it couldn't read the folder or one of its entries.  A
/// folder that isn't there has none, and nothing is said.
fn listed(
    p: &Path,
    got: std::io::Result<impl Iterator<Item = std::io::Result<PathBuf>>>,
) -> (Vec<PathBuf>, Option<String>) {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let (mut v, mut unread) = (Vec::new(), None);
    match got {
        Ok(entries) => {
            for e in entries {
                match e {
                    Ok(x) => v.push(x),
                    Err(e) => unread = Some(e),
                }
            }
        }
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => {}
        Err(e) => unread = Some(e),
    }
    v.sort();
    let say = |e| {
        format!(
            "{}: can't read all of this folder, so files in it may not be ready for the new filesystem: {e}",
            p.display()
        )
    };
    (v, unread.map(say))
}

fn is_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
}

fn is_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// The largest file rewrite reads or edits: configuration files, GRUB's
/// grub.cfg and modules.builtin are far smaller.
const EDIT_MAX: u64 = 16 << 20;

/// The most symlinks `resolve_in_target` follows for one path (Linux's
/// own limit), so a loop ends.
const MAX_LINKS: u32 = 40;

/// PATH, which must lie under TARGET, with every symlink below TARGET
/// followed as a chroot at TARGET would: an absolute link from the target
/// root, a relative one from its directory (RHEL 8's /boot/grub2/grubenv
/// -> ../efi/EFI/redhat/grubenv), and a link's `..` at the target root
/// staying there, as `/..` is `/`.  Ok(None): it isn't there, or a
/// component on the way isn't a directory.  Refused: a `..` in PATH
/// itself, and a loop.  The rescue system's own files are never reached
/// through the restored tree.
pub(crate) fn resolve_in_target(target: &str, path: &Path) -> Result<Option<PathBuf>, String> {
    use std::ffi::OsString;
    use std::path::Component;
    let root = Path::new(target);
    let Ok(rel) = path.strip_prefix(root) else {
        return Err(format!("{}: outside target {target}", path.display()));
    };
    // Still to walk, last first; and the walked ones below the root.
    let mut todo: Vec<OsString> = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(n) => todo.push(n.to_os_string()),
            Component::CurDir => {}
            _ => return Err(format!("{}: unsafe path traversal refused", path.display())),
        }
    }
    todo.reverse();
    let mut cur: Vec<OsString> = Vec::new();
    let mut links = 0;
    while let Some(c) = todo.pop() {
        if c == ".." {
            // At the root already: it stays the root.
            cur.pop();
            continue;
        }
        let here: PathBuf = std::iter::once(root.as_os_str())
            .chain(cur.iter().map(OsString::as_os_str))
            .chain(std::iter::once(c.as_os_str()))
            .collect();
        match std::fs::symlink_metadata(&here) {
            Ok(m) if m.file_type().is_symlink() => {
                links += 1;
                if links > MAX_LINKS {
                    return Err(format!("{}: too many symlinks", path.display()));
                }
                let to =
                    std::fs::read_link(&here).map_err(|e| format!("{}: {e}", here.display()))?;
                if to.is_absolute() {
                    cur.clear();
                }
                for comp in to.components().rev() {
                    match comp {
                        Component::Normal(n) => todo.push(n.to_os_string()),
                        Component::ParentDir => todo.push("..".into()),
                        _ => {}
                    }
                }
            }
            Ok(m) if todo.is_empty() || m.is_dir() => cur.push(c),
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", here.display())),
        }
    }
    Ok(Some(
        std::iter::once(root.as_os_str())
            .chain(cur.iter().map(OsString::as_os_str))
            .collect(),
    ))
}

/// CONTENT written over the regular file at PATH, in place: the same
/// inode, so its owner, mode, ACLs, `SELinux` label and other xattrs (the
/// restore's) stay, whatever the umask.  The file opened must be the one
/// PATH named before (not a symlink swapped in since): nothing is written
/// otherwise.
fn write_in_place(path: &Path, content: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let before = std::fs::symlink_metadata(path)?;
    if !before.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    let opened = f.metadata()?;
    if (opened.dev(), opened.ino()) != (before.dev(), before.ino()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "changed while it was being edited",
        ));
    }
    f.write_all(content)?;
    f.set_len(content.len() as u64)?;
    f.sync_all()
}

/// A tool run for `remake_swapfile`: its argv, Err with what it said when it
/// fails.
type Tool<'a> = &'a mut dyn FnMut(&[String]) -> Result<(), String>;

/// ARGV run, its output kept; Err when it can't start or fails.
fn run_tool(argv: &[String]) -> Result<(), String> {
    let Some((cmd, args)) = argv.split_first() else {
        return Err("no command".into());
    };
    let out = std::process::Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{}: {}: {}",
            argv.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// What `remake_swapfile` makes a swap file again with: its size, its
/// header's page size, UUID and label, and the access and modification
/// times the restore gave it (seconds and nanoseconds, as stat has them).
/// Kept in `STATE/swapfile-DEV-INO.json` (on the rescue host, `RUN_DIR`) before
/// the file is emptied, so that a boot stage run again (`--only boot`) after a
/// step failed (fallocate out of space on the new btrfs) finds the file
/// emptied, or fallocated with no header, and still makes it as the
/// restore wrote it (ext-audit 008).  Nothing is kept in the restored system.
struct SwapKept {
    size: u64,
    page: u64,
    uuid: Option<String>,
    label: Option<String>,
    atime: (i64, i64),
    mtime: (i64, i64),
}

impl SwapKept {
    /// Where the swap file M's state is kept under STATE, named by its
    /// device and inode.
    fn path(state: &Path, m: &std::fs::Metadata) -> PathBuf {
        use std::os::unix::fs::MetadataExt;
        state.join(format!("swapfile-{}-{}.json", m.dev(), m.ino()))
    }

    /// What the swap file FILE, at REAL (M its metadata), is made again
    /// with: its swap header's, with its size and times; or, when it has
    /// none, what an earlier run kept at AT for it (`read`), true then.
    /// Err when it has neither.
    fn of(
        file: &str,
        real: &Path,
        m: &std::fs::Metadata,
        at: &Path,
    ) -> Result<(Self, bool), String> {
        use std::io::Read;
        use std::os::unix::fs::MetadataExt;
        let mut head = Vec::new();
        std::fs::File::open(real)
            .and_then(|f| f.take(1 << 16).read_to_end(&mut head))
            .map_err(|e| format!("{file}: {e}"))?;
        if let Some(sw) = crate::probe::misc::swap(&crate::bytes::MemSource(head)) {
            let page = sw.details.build().get("page_size").and_then(Value::as_u64);
            return Ok((
                Self {
                    size: m.len(),
                    page: page.unwrap_or(4096),
                    uuid: sw.uuid,
                    label: sw.label,
                    atime: (m.atime(), m.atime_nsec()),
                    mtime: (m.mtime(), m.mtime_nsec()),
                },
                false,
            ));
        }
        match Self::read(at, file, m) {
            Some(k) => Ok((k, true)),
            None => Err(format!(
                "{file}: the restore wrote {} bytes without a swap header, so it isn't made again, and btrfs won't swap on it",
                m.len()
            )),
        }
    }

    /// The state kept at AT, in STATE (made private), before the file FILE
    /// (M its metadata) is emptied.
    fn keep(
        &self,
        file: &str,
        m: &std::fs::Metadata,
        state: &Path,
        at: &Path,
    ) -> Result<(), String> {
        let why = |e: &dyn std::fmt::Display| {
            format!(
                "{file}: what it is made again with can't be kept in {}, so it isn't made again: {e}",
                at.display()
            )
        };
        let at_str = at.to_str().ok_or_else(|| why(&"not UTF-8"))?;
        super::exec::mkdir_private(state)
            .and_then(|()| super::exec::write_regular(at_str, &self.json(file, m), true))
            .map_err(|e| why(&e))
    }

    /// The state as JSON, with FILE and M's device and inode.
    fn json(&self, file: &str, m: &std::fs::Metadata) -> String {
        use std::os::unix::fs::MetadataExt;
        crate::json::Obj::new()
            .set("file", file)
            .set("dev", m.dev())
            .set("ino", m.ino())
            .set("size", self.size)
            .set("page_size", self.page)
            .set_some("uuid", self.uuid.as_deref())
            .set_some("label", self.label.as_deref())
            .set("atime", self.atime.0)
            .set("atime_nsec", self.atime.1)
            .set("mtime", self.mtime.0)
            .set("mtime_nsec", self.mtime.1)
            .build()
            .compact()
    }

    /// The state kept at PATH for FILE, when it is the file M's (its device
    /// and inode) and M is as a failed run left it: emptied (0 bytes) or
    /// fallocated (the kept size).  None otherwise, or when there's none.
    fn read(path: &Path, file: &str, m: &std::fs::Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        let v = crate::bytes::read_to_string_bounded(path, 4096)
            .ok()
            .and_then(|t| crate::json::parse(&t).ok())?;
        if v.get_str("file") != Some(file)
            || v.get_u64("dev") != Some(m.dev())
            || v.get_u64("ino") != Some(m.ino())
        {
            return None;
        }
        let size = v.get_u64("size")?;
        if m.len() != 0 && m.len() != size {
            return None;
        }
        let int = |k: &str| v.get(k).and_then(Value::as_i64);
        Some(Self {
            size,
            page: v.get_u64("page_size")?,
            uuid: v.get_str("uuid").map(str::to_string),
            label: v.get_str("label").map(str::to_string),
            atime: (int("atime")?, int("atime_nsec")?),
            mtime: (int("mtime")?, int("mtime_nsec")?),
        })
    }

    /// The kept access and modification times, None when one is out of
    /// range.
    fn times(&self) -> Option<std::fs::FileTimes> {
        Some(
            std::fs::FileTimes::new()
                .set_accessed(unix_time(self.atime)?)
                .set_modified(unix_time(self.mtime)?),
        )
    }
}

/// The time stat gives as seconds and nanoseconds since the epoch (the
/// seconds negative before it).
fn unix_time((s, ns): (i64, i64)) -> Option<std::time::SystemTime> {
    use std::time::{Duration, UNIX_EPOCH};
    let ns = u64::try_from(ns).ok().filter(|n| *n < 1_000_000_000)?;
    let whole = Duration::from_secs(s.unsigned_abs());
    let at = if s >= 0 {
        UNIX_EPOCH.checked_add(whole)?
    } else {
        UNIX_EPOCH.checked_sub(whole)?
    };
    at.checked_add(Duration::from_nanos(ns))
}

/// The swap file FILE of the restored system under TARGET, on a filesystem
/// --reformat made btrfs (`reformat::remakes_swapfiles`), made again in
/// place: btrfs swaps only on a file without copy-on-write (the kernel
/// says "swapfile must not be copy-on-write"), and a restore writes an
/// ordinary one, which can't be switched over once it has data.  The same
/// inode, so its owner, mode and xattrs (an `SELinux` label) stay: emptied,
/// `chattr -c +C` (no copy-on-write, so no compression either: btrfs
/// refuses both at once), fallocated to the size the restore gave it (the
/// source's), and mkswap'd with the UUID, label and page size of the swap
/// header the restore wrote; then its access and modification times are
/// set back to the restore's.  Before it is emptied, what that needs is
/// kept under STATE (`SwapKept`; `RUN_DIR/rewrite` on the rescue host,
/// never the restored system), and removed when the file is made: a file
/// a failed run left emptied or without its header is made again from it
/// when it is the same file (device and inode) and 0 bytes or the kept
/// size.  Ok with the log's lines; a file the restore didn't write is
/// logged, not an error.  Err: it isn't a regular file, or has no swap
/// header and nothing kept for it, or its state can't be kept (nothing is
/// changed then), or a step failed.
fn remake_swapfile(
    target: &str,
    file: &str,
    state: &Path,
    tool: Tool<'_>,
) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    let full = PathBuf::from(format!("{target}{file}"));
    let Some(real) = resolve_in_target(target, &full)? else {
        return Ok(format!(
            "bko-holt rewrite: the swap file {file} isn't in the restored system: not made again\n"
        ));
    };
    let Some(p) = real
        .to_str()
        .filter(|p| p.starts_with('/'))
        .map(str::to_string)
    else {
        return Err(format!(
            "{file}: its path {} can't be given to chattr",
            real.display()
        ));
    };
    let err = |e: std::io::Error| format!("{file}: {e}");
    let before = std::fs::symlink_metadata(&real).map_err(err)?;
    if !before.is_file() {
        return Err(format!(
            "{file}: not a regular file, so not made again as a swap file for btrfs"
        ));
    }
    let kept_at = SwapKept::path(state, &before);
    let (kept, resumed) = SwapKept::of(file, &real, &before, &kept_at)?;
    let size = kept.size;
    let times = kept
        .times()
        .ok_or_else(|| format!("{file}: its times can't be set back, so it isn't made again"))?;
    kept.keep(file, &before, state, &kept_at)?;
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(&real)
        .map_err(err)?;
    let opened = f.metadata().map_err(err)?;
    if (opened.dev(), opened.ino()) != (before.dev(), before.ino()) {
        return Err(format!("{file}: changed while it was being made again"));
    }
    f.set_len(0).map_err(err)?;
    drop(f);
    let mut mk = vec!["mkswap".to_string()];
    if let Some(u) = &kept.uuid {
        mk.extend(["-U".into(), u.clone()]);
    }
    if let Some(l) = &kept.label {
        mk.extend(["-L".into(), l.clone()]);
    }
    mk.extend(["--pagesize".into(), kept.page.to_string(), p.clone()]);
    let steps = [
        vec!["chattr".to_string(), "-c".into(), "+C".into(), p.clone()],
        vec![
            "fallocate".to_string(),
            "-l".into(),
            size.to_string(),
            p.clone(),
        ],
        mk,
    ];
    let resumed = if resumed {
        format!(
            "bko-holt rewrite: the swap file {file} has no swap header, as an earlier run left it: made again as {} kept it\n",
            kept_at.display()
        )
    } else {
        String::new()
    };
    let mut log = format!(
        "{resumed}bko-holt rewrite: the swap file {file} made again for btrfs (no copy-on-write), {size} bytes:\n"
    );
    for a in &steps {
        tool(a)?;
        log += &format!("    {}\n", a.join(" "));
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&real)
        .and_then(|f| f.set_times(times))
        .map_err(err)?;
    let _ = std::fs::remove_file(&kept_at);
    Ok(log)
}

/// A file's text as `Run::edit` gives it to an edit: its bytes, each byte
/// that isn't UTF-8 (fstab's or /etc/default/grub's Latin-1 comment, which
/// nothing that reads them minds) standing in as a character of plane 16's
/// private use area, U+10FF80 to U+10FFFF, none of them white space, so the
/// edits' splitting into words is as on the bytes.  A file that is UTF-8
/// is its own text, as before (audit r2names-3).
struct Raw {
    text: String,
    /// Whether any byte stands in.
    mapped: bool,
    /// Its size in bytes.
    len: usize,
}

impl Raw {
    /// Where the stand-ins start: byte B (0x80 to 0xFF) is U+10FF00 + B.
    const BASE: u32 = 0x10_FF00;

    fn is_stand_in(ch: char) -> bool {
        (Self::BASE + 0x80..=Self::BASE + 0xFF).contains(&u32::from(ch))
    }

    /// BYTES as text.  Err: they aren't UTF-8 and have one of those
    /// characters already, which couldn't be told from a stand-in.
    fn decode(bytes: Vec<u8>) -> Result<Self, String> {
        let len = bytes.len();
        let bytes = match String::from_utf8(bytes) {
            Ok(text) => {
                return Ok(Self {
                    text,
                    mapped: false,
                    len,
                });
            }
            Err(e) => e.into_bytes(),
        };
        let mut text = String::with_capacity(len + len / 2);
        for chunk in bytes.utf8_chunks() {
            if chunk.valid().chars().any(Self::is_stand_in) {
                return Err("it isn't UTF-8 and has characters U+10FF80 to U+10FFFF, so its other bytes can't be kept through the edit".into());
            }
            text += chunk.valid();
            // Never ASCII: that is always UTF-8.
            for b in chunk.invalid() {
                text.extend(char::from_u32(Self::BASE + u32::from(*b)));
            }
        }
        Ok(Self {
            text,
            mapped: true,
            len,
        })
    }

    /// TEXT (this file's, edited) as bytes, each stand-in its byte again.
    fn encode(&self, text: &str) -> Vec<u8> {
        if self.mapped {
            Self::bytes(text)
        } else {
            text.as_bytes().to_vec()
        }
    }

    /// TEXT as bytes, each stand-in in it its byte again.
    fn bytes(text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len());
        for ch in text.chars() {
            if Self::is_stand_in(ch) {
                out.extend(u8::try_from(u32::from(ch) - Self::BASE));
            } else {
                out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
        out
    }

    /// BYTES as `shown` gives `decode`'s text, for a reader that only reads
    /// it (`Run::read_confined`): each byte that isn't UTF-8 one U+FFFD,
    /// where `String::from_utf8_lossy` gives one for a run of up to three.
    fn lossy(bytes: &[u8]) -> String {
        let mut text = String::with_capacity(bytes.len());
        for chunk in bytes.utf8_chunks() {
            text += chunk.valid();
            text.extend(std::iter::repeat_n('\u{fffd}', chunk.invalid().len()));
        }
        text
    }

    /// TEXT for the log: each stand-in U+FFFD, so one for each byte that
    /// isn't UTF-8.
    fn shown(&self, text: &str) -> String {
        if self.mapped {
            text.chars()
                .map(|ch| {
                    if Self::is_stand_in(ch) {
                        '\u{fffd}'
                    } else {
                        ch
                    }
                })
                .collect()
        } else {
            text.to_string()
        }
    }
}

/// The lines OLD has that NEW doesn't, then the reverse, for the log.
fn changed_lines(old: &str, new: &str) -> String {
    let (o, n): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let mut out = String::new();
    for l in o.iter().filter(|l| !n.contains(l)) {
        out += &format!("    - {l}\n");
    }
    for l in n.iter().filter(|l| !o.contains(l)) {
        out += &format!("    + {l}\n");
    }
    out
}

/// The ESPs' mount points the layout records, and /boot.
fn boot_dirs(layout: &Value) -> Vec<String> {
    let mut v: Vec<String> = layout
        .at(&["boot", "esps"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            e.get("mounted_at")
                .and_then(Value::as_str)
                .filter(|m| crate::load::commands::safe_target_subpath(m))
                .map(str::to_string)
        })
        .collect();
    for d in ["/boot", "/boot/efi", "/efi"] {
        if !v.iter().any(|x| x == d) {
            v.push(d.to_string());
        }
    }
    v
}

/// Whether the initramfs mounts change C's filesystem, so that its images
/// need the new type's module: / and /usr (dracut, mkinitcpio,
/// initramfs-tools and systemd's initrd all mount a separate /usr), and an
/// fstab entry with x-initrd.mount (systemd's initrd; the option is generic,
/// so it's in C's options).  Any other mount (/boot, /home) is mounted by
/// the booted system, with the module from its /lib/modules.
fn initrd_mounts(c: &Change) -> bool {
    c.mount == "/" || c.mount == "/usr" || in_initrd(&c.options)
}

/// Whether an fstab entry's OPTIONS have the initrd mount it.
pub(crate) fn in_initrd(options: &str) -> bool {
    options.split(',').any(|o| o == "x-initrd.mount")
}

/// Whether an image's file NAME is kdump's crash kernel initramfs, Fedora's
/// and RHEL's kdumpctl's initramfs-KVERkdump.img.  It mounts only the dump
/// target (kdump.conf's path, /var/crash on /), and load doesn't remake
/// it: kdump.service's kdumpctl does, at its start, when /etc/fstab (which
/// the rewrite edits) is newer than the image (`check_files_modified`).
/// openSUSE's and Debian's kdump keep theirs in /var/lib/kdump, not listed.
fn is_kdump_image(name: &str) -> bool {
    name.starts_with("initramfs-") && name.ends_with("kdump.img")
}

/// What a Slackware initrd's /rootfs (ROOTFS, trimmed) says of change C's
/// /: its init mounts / as that type (`mount -t $ROOTFS`).
fn slackware_rootfs_verdict(rootfs: &str, c: &Change) -> Result<String, String> {
    if rootfs == c.to {
        Ok(format!("its init mounts / as {} (/rootfs)", c.to))
    } else if rootfs.is_empty() {
        Err(format!(
            "it has no /rootfs, so its init wouldn't know / is {}",
            c.to
        ))
    } else {
        Err(format!(
            "its /rootfs says {rootfs}, so its init would mount / as {rootfs}, not {}",
            c.to
        ))
    }
}

struct Run<'a> {
    t: &'a str,
    log: String,
    errors: Vec<String>,
}

impl Run<'_> {
    fn at(&self, p: &str) -> PathBuf {
        PathBuf::from(format!("{}{p}", self.t))
    }

    /// The paths in the folder P, sorted (`listed`).
    fn read_dir(&mut self, p: &Path) -> Vec<PathBuf> {
        let got = std::fs::read_dir(p).map(|d| d.map(|e| e.map(|e| e.path())));
        let (v, unread) = listed(p, got);
        // DECISION(unread-folder): a folder or an entry that can't be read is
        // an error: the rest goes on, and the exit is 1.  Alternative: a
        // warning only.  User, 2026-12-28.
        if let Some(e) = unread {
            // (Several edits and checks read the same folder.)
            if !self.errors.contains(&e) {
                self.errors.push(e);
            }
        }
        v
    }

    /// The text of the file at PATH in the target, its symlinks followed
    /// inside it (`resolve_in_target`); None if it isn't there or a link
    /// leads out.  Read for the checks only, so each byte that isn't UTF-8
    /// (a Latin-1 title) is U+FFFD, as the log shows it (`Raw::lossy`):
    /// such a file is checked, not skipped (audit r2names-3, nit 9).
    fn read_confined(&self, path: &Path) -> Option<String> {
        let p = resolve_in_target(self.t, path).ok()??;
        if !is_file(&p) {
            return None;
        }
        crate::bytes::read_bounded(&p, EDIT_MAX)
            .ok()
            .map(|b| Raw::lossy(&b))
    }

    /// PATH through F, written back in place and logged when F changed it;
    /// whether it did.  A file that isn't there is left alone; a symlink is
    /// followed inside the target, and one leading out of it is refused.
    /// Bytes that aren't UTF-8 (a Latin-1 comment) go through F as stand-ins
    /// and are written back as they were (`Raw`).
    fn edit(&mut self, path: &Path, f: impl Fn(&str) -> Result<String, String>) -> bool {
        self.edit_bytes(path, f, false)
    }

    /// `edit` for a file whose size in bytes must stay (GRUB's environment
    /// block, which F pads back to its size): a stand-in F dropped would
    /// change it, which stops the edit.
    fn edit_sized(&mut self, path: &Path, f: impl Fn(&str) -> Result<String, String>) -> bool {
        self.edit_bytes(path, f, true)
    }

    fn edit_bytes(
        &mut self,
        path: &Path,
        f: impl Fn(&str) -> Result<String, String>,
        sized: bool,
    ) -> bool {
        let real = match resolve_in_target(self.t, path) {
            Ok(Some(p)) if is_file(&p) => p,
            Ok(_) => return false,
            Err(e) => {
                self.errors.push(e);
                return false;
            }
        };
        let bytes = match crate::bytes::read_bounded(&real, EDIT_MAX) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
            Err(e) => {
                self.errors.push(format!("{}: {e}", path.display()));
                return false;
            }
        };
        let old = match Raw::decode(bytes) {
            Ok(r) => r,
            Err(e) => {
                self.errors.push(format!("{}: {e}", path.display()));
                return false;
            }
        };
        match f(&old.text) {
            Ok(new) if new != old.text => {
                let out = old.encode(&new);
                if sized && out.len() != old.len {
                    self.errors.push(format!(
                        "{}: its bytes that aren't UTF-8 don't come back whole from the edit ({} bytes, the file's {})",
                        path.display(),
                        out.len(),
                        old.len
                    ));
                    return false;
                }
                match write_in_place(&real, &out) {
                    Ok(()) => {
                        self.log += &format!(
                            "bko-holt rewrite: {}:\n{}",
                            path.display(),
                            changed_lines(&old.shown(&old.text), &old.shown(&new))
                        );
                        return true;
                    }
                    Err(e) => self.errors.push(format!("{}: {e}", path.display())),
                }
            }
            Ok(_) => {}
            Err(e) => self.errors.push(format!("{}: {e}", path.display())),
        }
        false
    }

    fn rewrite(&mut self, c: &Change, layout: &Value, btrfs_left: bool) {
        let fstab_path = self.at("/etc/fstab");
        match resolve_in_target(self.t, &fstab_path) {
            Ok(Some(p)) if is_file(&p) => {}
            Ok(_) => {
                self.errors
                    .push(format!("{}: not there", fstab_path.display()));
                return;
            }
            Err(e) => {
                self.errors.push(e);
                return;
            }
        }
        self.edit(&fstab_path, |t| fstab(t, c));
        if c.mount == "/" {
            let (k, g, lim) = (
                self.at("/etc/kernel/cmdline"),
                self.at("/etc/default/grub"),
                self.at("/etc/default/limine"),
            );
            self.edit(&k, |t| Ok(cmdline(t, c)));
            self.edit(&g, |t| Ok(default_grub(t, c)));
            self.edit(&lim, |t| Ok(default_limine(t, c)));
            // mkinitcpio's and kernel-install's command line drop-ins.
            for p in self
                .read_dir(&self.at("/etc/cmdline.d"))
                .into_iter()
                .filter(|p| p.extension().is_some_and(|x| x == "conf"))
            {
                self.edit(&p, |t| {
                    Ok(t.split_inclusive('\n')
                        .map(|l| {
                            if l.trim_start().starts_with('#') {
                                l.to_string()
                            } else {
                                cmdline(l, c)
                            }
                        })
                        .collect())
                });
            }
            for d in boot_dirs(layout) {
                for e in self
                    .read_dir(&self.at(&format!("{d}/loader/entries")))
                    .into_iter()
                    .filter(|p| p.extension().is_some_and(|x| x == "conf"))
                {
                    self.edit(&e, |t| Ok(bls_entry(t, c)));
                }
                let mut envs = vec![
                    self.at(&format!("{d}/grub2/grubenv")),
                    self.at(&format!("{d}/grub/grubenv")),
                ];
                envs.extend(
                    self.read_dir(&self.at(&format!("{d}/EFI")))
                        .into_iter()
                        .map(|p| p.join("grubenv")),
                );
                for l in [
                    "limine.conf",
                    "limine/limine.conf",
                    "EFI/BOOT/limine.conf",
                    "EFI/limine/limine.conf",
                ] {
                    let p = self.at(&format!("{d}/{l}"));
                    self.edit(&p, |t| Ok(limine(t, c)));
                }
                for e in envs {
                    self.edit_sized(&e, |t| grubenv(t, c));
                }
                // rEFInd (PikaOS): refind_linux.conf beside the kernels, and
                // refind.conf's manual stanzas on the ESP.
                let mut refind_files = vec![self.at(&format!("{d}/refind_linux.conf"))];
                refind_files.extend(
                    self.read_dir(&self.at(&format!("{d}/EFI")))
                        .into_iter()
                        .map(|p| p.join("refind.conf")),
                );
                for p in refind_files {
                    self.edit(&p, |t| Ok(refind(t, c)));
                }
            }
        }
        // BLS entries on the old btrfs: their kernel and initramfs paths
        // out of the subvolume.
        if c.from == "btrfs" {
            for e in self.bls_entries_on(c, layout) {
                self.edit(&e, |t| {
                    Ok(bls_paths(t, |x| reformat::grub_path(layout, c, x, false)))
                });
            }
        }
        // GRUB's environment block, on a btrfs only: the grubenv files on
        // this filesystem stop pointing at it, and keep its variables.  The
        // file decides, not the layout: a dump made before probe/btrfs.rs
        // read the block (79ff930) has no grub_env_block, and its grubenv's
        // env_block= still has to go (RustAudit1 XH1-01).
        if c.from == "btrfs" {
            let block = reformat::grub_env_block(layout, c);
            let vars = block.clone().unwrap_or_else(|| Value::Obj(Vec::new()));
            for d in boot_dirs(layout) {
                for g in ["grub2/grubenv", "grub/grubenv"] {
                    let p = format!("{d}/{g}");
                    if reformat::holds(layout, c, &p) {
                        let at = self.at(&p);
                        if self.edit_sized(&at, |t| grubenv_unblock(t, &vars)) && block.is_none() {
                            self.log += &format!(
                                "bko-holt rewrite: {p}: the dump doesn't have the variables of GRUB's environment block (a dump made before bko-holt read it); env_block= taken out without them\n"
                            );
                        }
                    }
                }
            }
        }
        // The ESPs' GRUB stubs: their prefix out of the subvolume.
        if c.from == "btrfs" {
            for p in grub_stubs(self, layout) {
                self.edit(&p, |t| {
                    Ok(grub_stub(t, &c.uuid, |x, rel| {
                        reformat::grub_path(layout, c, x, rel)
                    }))
                });
            }
        }
        for u in self
            .read_dir(&self.at("/etc/systemd/system"))
            .into_iter()
            .filter(|p| is_file(p) && p.extension().is_some_and(|x| x == "mount"))
        {
            self.edit(&u, |t| Ok(mount_unit(t, c)));
        }
        if reformat::remakes_swapfiles(c) {
            let state = PathBuf::from(format!("{}/rewrite", super::RUN_DIR));
            for f in reformat::swap_files(layout, c) {
                match remake_swapfile(self.t, &f, &state, &mut run_tool) {
                    Ok(l) => self.log += &l,
                    Err(e) => self.errors.push(e),
                }
            }
        }
        if c.from == "btrfs" && !btrfs_left {
            let mut confs = vec![self.at("/etc/mkinitcpio.conf")];
            confs.extend(
                self.read_dir(&self.at("/etc/mkinitcpio.conf.d"))
                    .into_iter()
                    .filter(|p| p.extension().is_some_and(|x| x == "conf")),
            );
            for p in confs {
                self.edit(&p, |t| Ok(mkinitcpio(t)));
            }
        }
    }

    /// The BLS entries (`loader/entries/*.conf` of a boot directory) on
    /// change C's filesystem (`reformat::holds`): not the ESP's.
    fn bls_entries_on(&mut self, c: &Change, layout: &Value) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = boot_dirs(layout)
            .iter()
            .map(|d| format!("{d}/loader/entries"))
            .filter(|d| reformat::holds(layout, c, d))
            .flat_map(|d| self.read_dir(&self.at(&d)))
            .filter(|p| p.extension().is_some_and(|x| x == "conf") && is_file(p))
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// A BLS entry on the old btrfs whose kernel or initramfs path is still
    /// inside one of its subvolumes: GRUB wouldn't find the file.
    fn check_bls_paths(&mut self, c: &Change, layout: &Value) {
        if c.from != "btrfs" {
            return;
        }
        for p in self.bls_entries_on(c, layout) {
            let Some(t) = self.read_confined(&p) else {
                continue;
            };
            let new = bls_paths(&t, |x| reformat::grub_path(layout, c, x, false));
            if new != t {
                let name = p.to_string_lossy().trim_start_matches(self.t).to_string();
                let lines: Vec<&str> = t
                    .lines()
                    .filter(|l| !new.lines().any(|n| n == *l))
                    .map(str::trim)
                    .collect();
                self.errors.push(format!(
                    "{name}: a boot entry still reads from inside the old btrfs's subvolumes: {}",
                    lines.join("; ")
                ));
            }
        }
    }

    /// An ESP's GRUB stub that still names a path inside the old btrfs's
    /// subvolumes (a form `grub_stub` doesn't know): its GRUB would stop at
    /// the grub> prompt.
    fn check_grub_stubs(&mut self, c: &Change, layout: &Value) {
        if c.from != "btrfs" {
            return;
        }
        for p in grub_stubs(self, layout) {
            let Some(t) = self.read_confined(&p) else {
                continue;
            };
            let new = grub_stub(&t, &c.uuid, |x, rel| reformat::grub_path(layout, c, x, rel));
            if new != t {
                let name = p.to_string_lossy().trim_start_matches(self.t).to_string();
                let lines: Vec<&str> = t
                    .lines()
                    .filter(|l| !new.lines().any(|n| n == *l))
                    .map(str::trim)
                    .collect();
                self.errors.push(format!(
                    "{name}: GRUB's stub still reads from inside the old btrfs's subvolumes: {}",
                    lines.join("; ")
                ));
            }
        }
    }

    /// Each initramfs image, by the generator's own lister, must have the
    /// new type's module or a kernel with it built in: for a filesystem
    /// the initramfs mounts (`initrd_mounts`) only.  kdump's images aren't
    /// checked (`is_kdump_image`), nor unified kernel images
    /// (`unified_images`), which can be all a system boots from.
    fn check_initramfs(&mut self, c: &Change, layout: &Value) {
        let generator = layout
            .at(&["boot", "initramfs", "generator"])
            .and_then(Value::as_str);
        if let Some(g @ ("mkinitrd" | "geninitrd")) = generator {
            return self.check_slackware_initrd(c, layout, g);
        }
        if generator == Some(crate::boot::MKINITRD_RH) {
            return self.check_mkinitrd_rh(c, layout);
        }
        if !initrd_mounts(c) {
            self.log += &format!(
                "bko-holt rewrite: the initramfs doesn't mount {} (only /, /usr and x-initrd.mount ones); its images not checked for {}\n",
                c.mount, c.to
            );
            return;
        }
        // OpenMandriva's lsinitrd lists an image but exits non-zero, its
        // cpio being bsdcpio (docs/design/openmandriva.md): its names are
        // read with bsdtar instead (`DRACUT_BSDTAR_READ`).
        let bsdtar = generator == Some("dracut")
            && layout.at(&["os", "id"]).and_then(Value::as_str) == Some("openmandriva");
        let lister = match generator {
            Some("dracut") if bsdtar => "bsdtar",
            Some("dracut") => "lsinitrd",
            Some("mkinitcpio") => "lsinitcpio",
            Some("initramfs-tools") => "lsinitramfs",
            Some("prebuilt") => {
                self.log += "bko-holt rewrite: the initramfs came with its kernel; not checked\n";
                return;
            }
            // mkinitfs (Alpine), booster (PikaOS), tiny-initramfs: no lister.
            g => {
                self.log += &format!(
                    "bko-holt rewrite: {}'s images aren't listed here; not checked\n",
                    g.unwrap_or("an unknown generator")
                );
                return;
            }
        };
        let images = self.initramfs_images(layout);
        let unified = self.unified_images(layout);
        for u in &unified {
            let inside = u.to_string_lossy().trim_start_matches(self.t).to_string();
            self.log +=
                &format!("bko-holt rewrite: {inside}: a unified kernel image; not checked\n");
        }
        if images.is_empty() && unified.is_empty() {
            self.errors
                .push("no initramfs image found under /boot or the ESP to check".into());
            return;
        }
        // Beside Red Hat's mkinitrd, the images that aren't dracut's stay as
        // they were (nash's, which lsinitrd doesn't list).
        let kept: Vec<String> = if generator == Some("dracut") {
            super::mkinitrd_rh::kernels(layout)
                .1
                .into_iter()
                .map(|(k, _)| format!("/boot/initrd-{k}.img"))
                .collect()
        } else {
            Vec::new()
        };
        for img in images {
            let inside = img.to_string_lossy().trim_start_matches(self.t).to_string();
            if kept.contains(&inside) {
                self.log += &format!(
                    "bko-holt rewrite: {inside}: not dracut's, or with no modules to make it again from: as restored; not checked\n"
                );
                continue;
            }
            let out = if bsdtar {
                std::process::Command::new("chroot")
                    .args([self.t, "sh", "-c", &bsdtar_list_script(), "sh", &inside])
                    .output()
            } else {
                std::process::Command::new("chroot")
                    .args([self.t, lister, &inside])
                    .output()
            };
            let text = match out {
                Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
                Ok(o) => {
                    self.errors.push(format!(
                        "{lister} {inside}: {}",
                        String::from_utf8_lossy(&o.stderr).trim()
                    ));
                    continue;
                }
                Err(e) => {
                    self.errors.push(format!("chroot {} {lister}: {e}", self.t));
                    continue;
                }
            };
            self.module_in(&inside, &text, c);
        }
    }

    /// The initramfs images under /boot and the ESPs, to check; kdump's, and
    /// the .old copies a generator's caller leaves (Gentoo's installkernel,
    /// `PCLinuxOS`'s bootloader-config), which load doesn't remake, are
    /// logged and left out.
    fn initramfs_images(&mut self, layout: &Value) -> Vec<PathBuf> {
        let mut images: Vec<PathBuf> = Vec::new();
        for d in boot_dirs(layout) {
            let dir = self.at(&d);
            for p in self.read_dir(&dir) {
                let n = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if is_file(&p)
                    && (n.starts_with("initramfs-")
                        || n.starts_with("initrd.img-")
                        || n.starts_with("initrd-"))
                {
                    images.push(p);
                } else if is_dir(&p) {
                    // kernel-install's ENTRY-TOKEN/KVER/initrd.
                    for k in self.read_dir(&p).into_iter().filter(|k| is_dir(k)) {
                        // limine-mkinitcpio-hook's MACHINE-ID/KERNEL/initramfs.
                        images.extend(self.read_dir(&k).into_iter().filter(|f| {
                            is_file(f)
                                && f.file_name().is_some_and(|n| {
                                    n.to_string_lossy().starts_with("initrd")
                                        || n.to_string_lossy() == "initramfs"
                                })
                        }));
                    }
                }
            }
        }
        images.sort();
        images.dedup();
        let (old, images): (Vec<PathBuf>, Vec<PathBuf>) = images
            .into_iter()
            .partition(|p| p.extension().is_some_and(|x| x == "old"));
        for o in old {
            let inside = o.to_string_lossy().trim_start_matches(self.t).to_string();
            self.log += &format!(
                "bko-holt rewrite: {inside}: the image a later one replaced, as restored; not checked\n"
            );
        }
        let (kdump, images): (Vec<PathBuf>, Vec<PathBuf>) = images.into_iter().partition(|p| {
            p.file_name()
                .is_some_and(|n| is_kdump_image(&n.to_string_lossy()))
        });
        for k in kdump {
            let inside = k.to_string_lossy().trim_start_matches(self.t).to_string();
            self.log += &format!(
                "bko-holt rewrite: {inside}: kdump's image, remade by the kdump service when /etc/fstab is newer than it (as the rewrite made it); not checked\n"
            );
        }
        images
    }

    /// The unified kernel images (an initramfs inside each) in the boot
    /// directories' EFI/Linux, which may hold another system's too.
    fn unified_images(&mut self, layout: &Value) -> Vec<PathBuf> {
        let mut images: Vec<PathBuf> = boot_dirs(layout)
            .iter()
            .flat_map(|d| self.read_dir(&self.at(&format!("{d}/EFI/Linux"))))
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("efi")) && is_file(p))
            .collect();
        images.sort();
        images.dedup();
        images
    }

    /// Whether the image INSIDE (its file list, TEXT) has the new type's
    /// module, or its kernel (the first lib/modules/K it lists) has it
    /// built in; logged, or an error.  An image whose kernel has no modules
    /// in the restored tree (`kernel_gone`) is logged as not checked.
    fn module_in(&mut self, inside: &str, text: &str, c: &Change) {
        let module = format!("/kernel/fs/{0}/{0}.ko", c.to);
        if text.lines().any(|l| l.contains(&module)) {
            self.log += &format!(
                "bko-holt rewrite: {inside} has {}\n",
                module.trim_start_matches('/')
            );
            return;
        }
        let kver = text.lines().find_map(|l| {
            l.split_once("lib/modules/")
                .and_then(|(_, r)| r.split('/').next())
                .filter(|k| !k.is_empty())
                .map(str::to_string)
        });
        let builtin = kver.as_ref().is_some_and(|k| {
            ["/usr/lib/modules", "/lib/modules"].iter().any(|m| {
                self.read_confined(&self.at(&format!("{m}/{k}/modules.builtin")))
                    .is_some_and(|b| b.lines().any(|l| format!("/{l}").starts_with(&module)))
            })
        });
        if builtin {
            self.log += &format!(
                "bko-holt rewrite: {inside}: {} is built into {}\n",
                c.to,
                kver.unwrap_or_default()
            );
        } else if let Some(k) = kver.as_deref().filter(|k| self.kernel_gone(k)) {
            // Load remade only the images of kernels with modules
            // (DRACUT_EACH_KERNEL's `[ -d "$k/kernel" ]`), and a kernel
            // without them boots from nothing but this image: Fedora's
            // install-time rescue image once that kernel is updated away, a
            // removed kernel's image left behind.  The default entries'
            // images are the ones checked (audit b6-reformat side finding).
            let what = if inside.contains("0-rescue") {
                "dracut's rescue image, for kernel"
            } else {
                "the image of kernel"
            };
            self.log += &format!(
                "bko-holt rewrite: {inside}: {what} {k}, which has no modules in the restored system: load doesn't remake it, and whether it mounts {0} can't be told here (no {0} module in it, no modules.builtin for its kernel); as restored, not checked\n",
                c.to
            );
        } else {
            self.errors.push(format!(
                "{inside} has no {} module, and its kernel{} doesn't have it built in",
                c.to,
                kver.map(|k| format!(" ({k})")).unwrap_or_default()
            ));
        }
    }

    /// Whether kernel K has no modules in the restored tree: neither
    /// /usr/lib/modules/K nor /lib/modules/K (looked up inside the target)
    /// is there, or is a directory with no `kernel` and no
    /// `modules.builtin` entry of any kind (depmod's indexes left behind).
    /// A K that isn't one plain path component, a K that isn't a
    /// directory, or a lookup that fails counts as having them.
    fn kernel_gone(&self, k: &str) -> bool {
        if k.is_empty() || k == "." || k == ".." || k.contains('/') {
            return false;
        }
        ["/usr/lib/modules", "/lib/modules"].iter().all(|m| {
            match resolve_in_target(self.t, &self.at(&format!("{m}/{k}"))) {
                Ok(None) => true,
                Ok(Some(d)) => {
                    is_dir(&d)
                        && ["kernel", "modules.builtin"].iter().all(|f| {
                            std::fs::symlink_metadata(d.join(f))
                                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                        })
                }
                Err(_) => false,
            }
        })
    }

    /// Red Hat's mkinitrd's images (`PCLinuxOS`, docs/design/pclinuxos.md),
    /// those load made again: each nash init must mount / as the new type,
    /// and the image hold that type's module and the drivers of the disk /
    /// is on here (or the kernel have them built in).  mkinitrd only warns
    /// about a root device it can't find, so an image without its driver is
    /// otherwise seen first at boot.  Read with the restored system's own
    /// gzip and cpio, as Slackware's are.
    fn check_mkinitrd_rh(&mut self, c: &Change, layout: &Value) {
        if c.mount != "/" {
            self.log += &format!(
                "bko-holt rewrite: mkinitrd's image mounts / only; not checked for {}\n",
                c.mount
            );
            return;
        }
        let images = self.initramfs_images(layout);
        let root = std::fs::read("/proc/self/mountinfo")
            .ok()
            .and_then(|t| {
                mounts::parse_mountinfo(&String::from_utf8_lossy(&t))
                    .into_iter()
                    .rfind(|m| m.target == self.t)
            })
            .and_then(|m| Path::new(&m.source).canonicalize().ok())
            .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
        let drivers = root
            .as_deref()
            .map(|r| super::mkinitrd_rh::disk_drivers(Path::new("/sys"), r))
            .unwrap_or_default();
        self.log += &format!(
            "bko-holt rewrite: / is on {} here, whose drivers are {}\n",
            root.as_deref().unwrap_or("a device that isn't known"),
            if drivers.is_empty() {
                "not known".to_string()
            } else {
                drivers.join(", ")
            }
        );
        for k in super::mkinitrd_rh::kernels(layout).0 {
            let inside = format!("/boot/initrd-{k}.img");
            if !images.contains(&self.at(&inside)) {
                self.errors
                    .push(format!("{inside}: not there, or not a file, to check"));
                continue;
            }
            let run = |what: &str| -> Result<String, String> {
                let o = std::process::Command::new("chroot")
                    .args([self.t, "/bin/sh", "-c", what, "sh", &inside])
                    .output()
                    .map_err(|e| format!("chroot {} /bin/sh: {e}", self.t))?;
                if o.status.success() {
                    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
                } else {
                    Err(format!(
                        "{inside}: {what}: {}",
                        String::from_utf8_lossy(&o.stderr).trim()
                    ))
                }
            };
            let read = run("gzip -dcf -- \"$1\" | cpio -it --quiet").and_then(|list| {
                Ok((
                    list,
                    run("gzip -dcf -- \"$1\" | cpio -i --quiet --to-stdout init")?,
                ))
            });
            match read {
                Ok((list, init)) => self.mkinitrd_rh_image(&k, &list, &init, c, &drivers),
                Err(e) => self.errors.push(e),
            }
        }
    }

    /// `check_mkinitrd_rh` for kernel K's image: its file LIST, its INIT, and
    /// the modules of this machine's drivers for the disk / is on.
    fn mkinitrd_rh_image(
        &mut self,
        k: &str,
        list: &str,
        init: &str,
        c: &Change,
        drivers: &[String],
    ) {
        use super::mkinitrd_rh::{module_verdict, root_type_verdict};
        let text = |f: &str| {
            self.read_confined(&self.at(&format!("/lib/modules/{k}/{f}")))
                .unwrap_or_default()
        };
        let (builtin, dep) = (text("modules.builtin"), text("modules.dep"));
        let mut verdicts = vec![
            root_type_verdict(init, &c.to),
            module_verdict(&c.to, list, &builtin, &dep, true),
        ];
        verdicts.extend(
            drivers
                .iter()
                .map(|d| module_verdict(d, list, &builtin, &dep, false)),
        );
        for v in verdicts {
            match v {
                Ok(l) => {
                    self.log += &format!("bko-holt rewrite: /boot/initrd-{k}.img: {l}\n");
                }
                Err(e) => self.errors.push(format!("/boot/initrd-{k}.img: {e}")),
            }
        }
    }

    /// Slackware's initrd images (docs/design/slackware.md): 15.0's
    /// mkinitrd's (its -o, /boot/initrd.gz) and the ESPs' copies of it
    /// (ELILO's), -current's geninitrd's /boot/initrd-VERSION.img.  Its
    /// init mounts / only, as the type in its /rootfs: for a reformatted /,
    /// each image's /rootfs must say the new type and the image hold the
    /// new type's module (or the kernel have it built in).  Read with the
    /// restored system's own gzip and cpio (mkinitrd packs `cpio -o -H
    /// newc | gzip`); one with a microcode archive in front (-P) isn't.
    fn check_slackware_initrd(&mut self, c: &Change, layout: &Value, generator: &str) {
        if c.mount != "/" {
            self.log += &format!(
                "bko-holt rewrite: {generator}'s initrd mounts / only; not checked for {}\n",
                c.mount
            );
            return;
        }
        let mk = |k: &str| {
            layout
                .at(&["boot", "initramfs", "mkinitrd", k])
                .and_then(Value::as_str)
        };
        if generator == "mkinitrd"
            && mk("command_line").is_some_and(|l| l.split_whitespace().any(|w| w == "-P"))
        {
            self.log += "bko-holt rewrite: mkinitrd's initrd has a microcode archive in front (-P); not checked\n";
            return;
        }
        let mut images: Vec<PathBuf> = Vec::new();
        if generator == "mkinitrd" {
            let out = mk("output").unwrap_or(crate::boot::MKINITRD_OUTPUT);
            if crate::load::commands::safe_target_subpath(out) {
                images.push(self.at(out));
            }
        }
        for d in boot_dirs(layout) {
            let dir = self.at(&d);
            for p in self.read_dir(&dir) {
                let n = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if is_file(&p)
                    && ((n.starts_with("initrd-") && n.ends_with(".img")) || n == "initrd.gz")
                {
                    images.push(p);
                }
            }
            // ELILO's copies, EFI/DIR/initrd.gz (eliloconfig's).
            for e in self
                .read_dir(&self.at(&format!("{d}/EFI")))
                .into_iter()
                .filter(|e| is_dir(e))
            {
                images.extend(
                    self.read_dir(&e)
                        .into_iter()
                        .filter(|f| is_file(f) && f.file_name().is_some_and(|n| n == "initrd.gz")),
                );
            }
        }
        images.sort();
        images.dedup();
        if images.is_empty() {
            self.errors.push(format!(
                "no {generator} initrd image found under /boot or the ESP to check"
            ));
            return;
        }
        for img in images {
            let inside = img.to_string_lossy().trim_start_matches(self.t).to_string();
            let run = |what: &str| {
                std::process::Command::new("chroot")
                    .args([self.t, "/bin/sh", "-c", what, "sh", &inside])
                    .output()
            };
            let list = match run("gzip -dc -- \"$1\" | cpio -it --quiet") {
                Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
                Ok(o) => {
                    self.errors.push(format!(
                        "{inside}: gzip -dc | cpio -it: {}",
                        String::from_utf8_lossy(&o.stderr).trim()
                    ));
                    continue;
                }
                Err(e) => {
                    self.errors.push(format!("chroot {} /bin/sh: {e}", self.t));
                    continue;
                }
            };
            let rootfs = match run("gzip -dc -- \"$1\" | cpio -i --quiet --to-stdout rootfs") {
                Ok(o) if o.status.success() => {
                    String::from_utf8_lossy(&o.stdout).trim().to_string()
                }
                Ok(o) => {
                    self.errors.push(format!(
                        "{inside}: its /rootfs: {}",
                        String::from_utf8_lossy(&o.stderr).trim()
                    ));
                    continue;
                }
                Err(e) => {
                    self.errors.push(format!("chroot {} /bin/sh: {e}", self.t));
                    continue;
                }
            };
            match slackware_rootfs_verdict(&rootfs, c) {
                Ok(l) => self.log += &format!("bko-holt rewrite: {inside}: {l}\n"),
                Err(e) => self.errors.push(format!("{inside}: {e}")),
            }
            self.module_in(&inside, &list, c);
        }
    }

    /// Whether a grub.cfg (beside FILE, or in a boot directory's grub or
    /// grub2) has an uncommented line naming NAME: GRUB would read FILE.
    fn grub_reads(&self, file: &Path, layout: &Value, name: &str) -> bool {
        let mut cfgs: Vec<PathBuf> = file
            .parent()
            .map(|d| d.join("grub.cfg"))
            .into_iter()
            .collect();
        for d in boot_dirs(layout) {
            cfgs.push(self.at(&format!("{d}/grub/grub.cfg")));
            cfgs.push(self.at(&format!("{d}/grub2/grub.cfg")));
        }
        cfgs.iter().any(|g| {
            self.read_confined(g).is_some_and(|t| {
                t.lines()
                    .any(|l| !l.trim_start().starts_with('#') && l.contains(name))
            })
        })
    }

    /// What's left of the old type: a command line still asking for a
    /// subvolume fails (the root wouldn't mount); the old UUID beside the
    /// old type's name, and the old type's tools, are warnings.
    fn leftovers(&mut self, c: &Change, layout: &Value) {
        let mut dirs = vec!["/etc".to_string()];
        dirs.extend(boot_dirs(layout));
        let mut seen = std::collections::BTreeSet::new();
        let uuid = c.uuid.to_ascii_lowercase();
        for d in dirs {
            let mut stack = vec![self.at(&d)];
            while let Some(p) = stack.pop() {
                if is_dir(&p) {
                    stack.extend(self.read_dir(&p));
                    continue;
                }
                if !is_file(&p)
                    || seen.contains(&p)
                    || std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) > 1 << 20
                {
                    continue;
                }
                seen.insert(p.clone());
                let Ok(bytes) = crate::bytes::read_bounded(&p, 1 << 20) else {
                    continue;
                };
                if bytes.iter().take(8192).any(|b| *b == 0) {
                    continue;
                }
                let text = String::from_utf8_lossy(&bytes);
                let name = p.to_string_lossy().trim_start_matches(self.t).to_string();
                // grub-btrfs's snapshot menu: its 41_snapshots-btrfs stops on
                // a root that isn't btrfs, so grub-mkconfig wrote no submenu
                // reading it and the old file stays (BigLinux, Garuda).  Its
                // entries boot snapshots that weren't brought over; while no
                // grub.cfg reads it, it's a leftover, not a boot that fails.
                if c.mount == "/"
                    && c.from == "btrfs"
                    && p.file_name().is_some_and(|n| n == "grub-btrfs.cfg")
                    && !self.grub_reads(&p, layout, "grub-btrfs.cfg")
                {
                    self.log += &format!(
                        "bko-holt rewrite: left over: {name}: grub-btrfs's snapshot menu for the old btrfs root, which no grub.cfg reads now\n"
                    );
                    continue;
                }
                for (i, l) in text.lines().enumerate() {
                    let t = l.trim_start();
                    if t.starts_with('#') {
                        continue;
                    }
                    let low = t.to_ascii_lowercase();
                    if c.mount == "/"
                        && c.from == "btrfs"
                        && low
                            .split_whitespace()
                            .any(|w| w.starts_with("rootflags=") && w.contains("subvol"))
                    {
                        self.errors.push(format!(
                            "{name}:{}: a kernel command line still asks for a subvolume: {}",
                            i + 1,
                            t.trim()
                        ));
                    } else if c.label_was.is_some()
                        && t.split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
                            .map(mounts::unescape)
                            .any(|w| {
                                names_cut_label(&w, c)
                                    || w.split_once('=')
                                        .is_some_and(|(_, v)| names_cut_label(v, c))
                            })
                    {
                        self.log += &format!(
                            "bko-holt rewrite: left over: {name}:{}: names the label {:?}, which --reformat cut to {:?}: {}\n",
                            i + 1,
                            c.label_was.as_deref().unwrap_or_default(),
                            c.label.as_deref().unwrap_or_default(),
                            t.trim()
                        );
                    } else if low.contains(&uuid)
                        && (low
                            .split(|ch: char| !ch.is_ascii_alphanumeric())
                            .any(|w| w == c.from)
                            || low.contains("subvol"))
                    {
                        self.log += &format!(
                            "bko-holt rewrite: left over: {name}:{}: {}\n",
                            i + 1,
                            t.trim()
                        );
                    }
                }
            }
        }
        if c.from == "btrfs" {
            let mut tools = Vec::new();
            if !self.read_dir(&self.at("/etc/snapper/configs")).is_empty() {
                tools.push("snapper's configs (/etc/snapper/configs)".to_string());
            }
            if is_file(&self.at("/etc/grub.d/41_snapshots-btrfs")) {
                tools.push("grub-btrfs (/etc/grub.d/41_snapshots-btrfs)".into());
            }
            for w in self
                .read_dir(&self.at("/etc/systemd/system"))
                .into_iter()
                .filter(|p| p.to_string_lossy().ends_with(".wants"))
            {
                for u in self.read_dir(&w) {
                    let n = u
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if n.starts_with("btrfs")
                        || n.starts_with("grub-btrfsd")
                        || n.starts_with("snapper")
                    {
                        tools.push(format!("{n}, enabled"));
                    }
                }
            }
            if self
                .read_confined(&self.at("/etc/timeshift/timeshift.json"))
                .is_some_and(|t| t.replace(' ', "").contains("\"btrfs_mode\":\"true\""))
            {
                tools.push("Timeshift in btrfs mode".into());
            }
            for x in tools {
                self.log += &format!("bko-holt rewrite: made for btrfs, still there: {x}\n");
            }
        }
    }
}

pub fn main(args: &[String]) -> u8 {
    let usage = "usage: bko-holt rewrite LAYOUT TARGET [--check] --reformat MOUNT=TYPE...";
    let (mut pos, mut check, mut reformats) = (Vec::new(), false, Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--check" => check = true,
            "--reformat" => match it.next().and_then(|v| v.split_once('=')) {
                Some((m, t)) => reformats.push((m.to_string(), t.to_string())),
                None => {
                    eprintln!("{usage}");
                    return 2;
                }
            },
            s => pos.push(s.to_string()),
        }
    }
    let [layout_path, target] = pos.as_slice() else {
        eprintln!("{usage}");
        return 2;
    };
    let layout =
        match crate::bytes::read_to_string_bounded(Path::new(layout_path), crate::LAYOUT_MAX)
            .map_err(|e| e.to_string())
            .and_then(|t| crate::json::parse(&t).map_err(|e| e.message.to_string()))
        {
            Ok(v) => v,
            Err(e) => {
                eprintln!("bko-holt rewrite: {layout_path}: {e}");
                return 2;
            }
        };
    let r = reformat::work_out(&layout, &reformats);
    if !r.problems.is_empty() {
        for p in &r.problems {
            eprintln!("bko-holt rewrite: {p}");
        }
        return 2;
    }
    let edited = reformat::apply(layout.clone(), &r);
    let btrfs_left = edited
        .at(&["storage", "fstab"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|e| mounts_btrfs(&edited, e));
    let mut run = Run {
        t: target.trim_end_matches('/'),
        log: String::new(),
        errors: Vec::new(),
    };
    for c in &r.changes {
        if check {
            run.check_initramfs(c, &layout);
            run.leftovers(c, &layout);
            run.check_grub_stubs(c, &layout);
            run.check_bls_paths(c, &layout);
        } else {
            run.rewrite(c, &layout, btrfs_left);
        }
    }
    print!("{}", run.log);
    for e in &run.errors {
        eprintln!("bko-holt rewrite: {e}");
    }
    u8::from(!run.errors.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change() -> Change {
        Change {
            mount: "/".into(),
            src: "nvme0n1p2".into(),
            uuid: "1b64a017-659b-4484-bf36-b97f639c3c35".into(),
            from: "btrfs".into(),
            to: "xfs".into(),
            label: None,
            label_was: None,
            folded: vec!["/home".into(), "/var/cache".into(), "/var/log".into()],
            unmounted: vec![],
            hidden: vec![],
            nested: vec![],
            snapshots: vec![],
            aliases: vec![],
            features: vec![],
            compat_ro: vec![],
            features_from: String::new(),
            fstab_type: "xfs".into(),
            options: "noatime".into(),
            dropped: vec![],
            passno: 0,
            specs: vec![],
            other_specs: vec![],
            covering: vec![],
        }
    }

    // EndeavourOS's, as its installer wrote it.
    const EOS_FSTAB: &str = "# <file system>             <mount point>  <type>  <options>  <dump>  <pass>\n\
UUID=B9BB-8C26                            /efi           vfat    fmask=0137,dmask=0027 0 2\n\
UUID=1b64a017-659b-4484-bf36-b97f639c3c35 /              btrfs   subvol=/@,noatime,compress=zstd 0 0\n\
UUID=1b64a017-659b-4484-bf36-b97f639c3c35 /home          btrfs   subvol=/@home,noatime,compress=zstd 0 0\n\
UUID=1b64a017-659b-4484-bf36-b97f639c3c35 /var/cache     btrfs   subvol=/@cache,noatime,compress=zstd 0 0\n\
UUID=1b64a017-659b-4484-bf36-b97f639c3c35 /var/log       btrfs   subvol=/@log,noatime,compress=zstd 0 0\n\
tmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0\n";

    #[test]
    fn fstab_of_endeavouros() {
        let out = fstab(EOS_FSTAB, &change()).unwrap();
        assert_eq!(
            out,
            "# <file system>             <mount point>  <type>  <options>  <dump>  <pass>\n\
UUID=B9BB-8C26                            /efi           vfat    fmask=0137,dmask=0027 0 2\n\
UUID=1b64a017-659b-4484-bf36-b97f639c3c35\t/\txfs\tnoatime\t0\t0\n\
tmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0\n"
        );
        // Already rewritten (the boot stage run again): left as it is.
        assert_eq!(fstab(&out, &change()).unwrap(), out);
        // Neither type's line for /: not the fstab the layout describes.
        let none = EOS_FSTAB
            .lines()
            .filter(|l| !l.contains(" /              "))
            .map(|l| format!("{l}\n"))
            .collect::<String>();
        assert!(
            fstab(&none, &change())
                .unwrap_err()
                .contains("no btrfs line for /")
        );
    }

    /// Specs `reformatted`'s dump finds no device for: a disk that isn't
    /// there, one by a label that isn't UTF-8, a bind mount.
    const NOWHERE: [&str; 3] = ["UUID=w", "LABEL=W\u{fffd}", "/srv/w"];

    /// `--reformat MOUNT=xfs` of a system whose fstab is TEXT, its lines of
    /// UUID=u or LABEL=longer-than-xfs on vda2 (a FROM, btrfs with a
    /// subvolume a line), UUID=v on vda3, NOWHERE's and those of labels that
    /// start with W on no device: the fstab the boot stage leaves, twice run,
    /// or the plan's refusal.  What isn't UTF-8 is U+FFFD in TEXT, as in the
    /// dump: there for one byte, and for two that start a longer character.
    fn reformatted(from: &str, mount: &str, text: &str) -> Result<String, String> {
        let [one, two] = [&b"\xf6"[..], b"\xe2\x80"].map(|bad| {
            let bytes = |text: &str| {
                let parts: Vec<&[u8]> = text.split('\u{fffd}').map(str::as_bytes).collect();
                parts.join(bad)
            };
            let out = reformatted_bytes(from, mount, &bytes(text))?;
            let shown = String::from_utf8_lossy(&out).into_owned();
            assert_eq!(out, bytes(&shown), "{shown}");
            Ok(shown)
        });
        assert_eq!(one, two, "{text}");
        one
    }

    /// `reformatted`, of fstab's bytes RAW.
    fn reformatted_bytes(from: &str, mount: &str, raw: &[u8]) -> Result<Vec<u8>, String> {
        let text = &*String::from_utf8_lossy(raw);
        let on = |e: &mounts::FstabEntry| match e.spec.as_str() {
            "UUID=v" => Some("vda3"),
            spec if spec.starts_with("LABEL=W") || NOWHERE.contains(&spec) => None,
            _ => Some("vda2"),
        };
        let lines = mounts::parse_fstab(text);
        let lines: Vec<String> = lines.iter().map(|e| e.to_json(on(e)).compact()).collect();
        let v = crate::json::parse(&format!(
            r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "arch"}},
                "storage": {{"disks": [{{"name": "vda", "partitions": [
                    {{"name": "vda2", "number": 2, "content": {{"type": "{from}", "uuid": "u", "label": "longer-than-xfs"}}}},
                    {{"name": "vda3", "number": 3, "content": {{"type": "ext4", "uuid": "v"}}}}]}}],
                  "btrfs": [], "fstab": [{}]}},
                "boot": {{"loader": {{"name": "systemd-boot"}}, "kernels": {{"installed": [{{"version": "6.18.60"}}]}},
                          "packages": {{"xfsprogs": "6.13.0"}}}}}}"#,
            lines.join(", ")
        ))
        .unwrap();
        let r = reformat::work_out(&v, &[(mount.to_string(), "xfs".to_string())]);
        if let Some(p) = r.problems.iter().next() {
            return Err(format!("plan: {p}"));
        }
        let raw = Raw::decode(raw.to_vec()).unwrap();
        let out = fstab(&raw.text, &r.changes[0]).map_err(|e| format!("boot: {e}"))?;
        assert_eq!(
            fstab(&out, &r.changes[0]).as_ref(),
            Ok(&out),
            "run again: {text}"
        );
        // The plan's note says what the line gets.
        let lines = mounts::parse_fstab(&out);
        let ty = &lines.iter().find(|e| e.file == mount).unwrap().vfstype;
        let note = format!("fstab's {mount}: {ty} with ");
        assert!(
            r.notes.iter().any(|n| n.starts_with(&note)),
            "{note}: {:?}",
            r.notes
        );
        let out = raw.encode(&out);
        // And names each line of another filesystem that goes, and no other.
        let left = mounts::parse_fstab(&String::from_utf8_lossy(&out));
        let gone: Vec<String> = mounts::parse_fstab(text)
            .iter()
            .filter(|e| on(e) != Some("vda2") && !left.contains(e))
            .map(|e| format!("{} ({}, {})", e.file, e.spec, e.vfstype))
            .collect();
        let named: Vec<&str> = r
            .notes
            .iter()
            .filter_map(|n| {
                n.strip_prefix("fstab's other line for ")?
                    .split_once(" goes too")
            })
            .map(|(line, _)| line)
            .collect();
        assert_eq!(named, gone, "{text}");
        Ok(out)
    }

    /// An fstab line's type may be `auto`, or a list mount tries in turn
    /// (QA 54): the boot stage finds the filesystem's line by either, and
    /// leaves what finds the new type.  Where it wouldn't, by any other
    /// type, the plan refuses, before anything is erased.
    #[test]
    fn fstab_lines_of_auto_and_of_several_types() {
        for (ty, want) in [
            ("ext4", "xfs"),
            ("auto", "auto"),
            ("ext4,auto", "xfs,auto"),
            ("auto,ext4", "auto,xfs"),
            ("ext3,ext4", "ext3,xfs"),
            ("ext4,xfs", "xfs"),
        ] {
            assert_eq!(
                reformatted(
                    "ext4",
                    "/home",
                    &format!("# a line\nUUID=u /home {ty} noatime,data=ordered 0 2\n")
                ),
                Ok(format!("# a line\nUUID=u\t/home\t{want}\tnoatime\t0\t0\n")),
                "{ty}"
            );
        }
        // However it writes its mount point, which the dump has as the
        // kernel does (QA 24): what is kept keeps its spelling.
        assert_eq!(
            reformatted("ext4", "/home", "UUID=u //home/ auto noatime 0 2\n").as_deref(),
            Ok("UUID=u\t//home/\tauto\tnoatime\t0\t0\n")
        );
        assert_eq!(
            reformatted(
                "btrfs",
                "/srv",
                "UUID=u /srv/ btrfs,auto noatime,subvol=/@ 0 0\nUUID=u /srv//a/ auto subvol=/@a 0 0\nUUID=v /./srv/a btrfs noauto 0 0\n"
            )
            .as_deref(),
            Ok("UUID=u\t/srv/\txfs,auto\tnoatime\t0\t0\nUUID=v /./srv/a btrfs noauto 0 0\n")
        );
        // The new type's already: as it is.
        let new = "UUID=u /home xfs defaults 0 2\n";
        assert_eq!(reformatted("ext4", "/home", new).as_deref(), Ok(new));
        // Nor by a label that isn't UTF-8, which the boot stage reads
        // otherwise than the dump.
        for (spec, ty) in [
            ("UUID=u", "ext3"),
            ("UUID=u", "ext2,ext3"),
            ("UUID=u", "xfs,ext3"),
            ("LABEL=D\u{fffd}", "auto"),
        ] {
            assert_eq!(
                reformatted(
                    "ext4",
                    "/home",
                    &format!("{spec} /home {ty} defaults 0 2\n")
                ),
                Err(format!(
                    "plan: --reformat /home=xfs: fstab mounts /home as {ty}, but vda2 holds ext4; make that ext4 on the source and back up again"
                ))
            );
        }
        // By the label that is cut, so by its UUID now; and another
        // filesystem's line for the same place stays.
        assert_eq!(
            reformatted(
                "ext4",
                "/mnt",
                "LABEL=longer-than-xfs /mnt auto noauto 0 2\nUUID=v /mnt auto noauto,user 0 0\n"
            ),
            Ok("UUID=u\t/mnt\tauto\tnoauto\t0\t0\nUUID=v /mnt auto noauto,user 0 0\n".to_string())
        );
        // Beside one of the old type, its own second line stays too.
        let two = "UUID=u /home ext4 defaults 0 2\nUUID=u /home auto noauto 0 0\n";
        assert_eq!(
            reformatted("ext4", "/home", two).as_deref(),
            Ok("UUID=u\t/home\txfs\tdefaults\t0\t0\nUUID=u /home auto noauto 0 0\n")
        );
        // A btrfs's other mounts, now directories.
        let btrfs = |a: &str, b: &str, c: &str| {
            format!(
                "UUID=u / {a} subvol=/@,noatime 0 0\nUUID=u /home {b} subvol=/@home 0 0\nUUID=u /var/log {c} subvol=/@log 0 0\n"
            )
        };
        for (a, b, c, want) in [
            ("btrfs", "btrfs", "btrfs", "xfs"),
            ("auto", "auto", "auto", "auto"),
            ("btrfs", "auto", "btrfs,auto", "xfs"),
            ("btrfs,auto", "btrfs", "auto", "xfs,auto"),
        ] {
            assert_eq!(
                reformatted("btrfs", "/", &btrfs(a, b, c)),
                Ok(format!("UUID=u\t/\t{want}\tnoatime\t0\t0\n")),
                "{a} {b} {c}"
            );
        }
        let two = btrfs("btrfs", "btrfs", "btrfs") + "UUID=u /home ext4 noauto 0 0\n";
        assert_eq!(
            reformatted("btrfs", "/", &two).as_deref(),
            Ok("UUID=u\t/\txfs\tnoatime\t0\t0\nUUID=u /home ext4 noauto 0 0\n")
        );
        for (a, b, c, file) in [
            ("auto", "xfs", "auto", "/home"),
            ("xfs", "auto", "auto", "/"),
            ("xfs", "btrfs", "btrfs", "/"),
        ] {
            assert_eq!(
                reformatted("btrfs", "/", &btrfs(a, b, c)),
                Err(format!(
                    "plan: --reformat /=xfs: fstab mounts {file} as xfs, but vda2 holds btrfs; make that btrfs on the source and back up again"
                )),
                "{a} {b} {c}"
            );
        }
    }

    /// Where a line is found by `auto` or a list, each must name the
    /// filesystem as the dump has it, one of the old type too (QA 54):
    /// another disk's btrfs for /home, not mounted at boot, stays.  A label
    /// that isn't UTF-8 can't be told then, so the plan refuses the `auto`
    /// line beside it.
    #[test]
    fn an_auto_fstab_line_leaves_another_filesystems_alone() {
        let other = "UUID=v /home btrfs noauto,user 0 0\n";
        let mine = |a: &str, spec: &str, b: &str| {
            format!("UUID=u / {a} subvol=/@,noatime 0 0\n{spec} /home {b} subvol=/@home 0 0\n")
        };
        for (a, b, want) in [
            ("auto", "auto", "auto"),
            ("auto", "btrfs", "auto"),
            ("btrfs,auto", "btrfs", "xfs,auto"),
        ] {
            let want = format!("UUID=u\t/\t{want}\tnoatime\t0\t0\n{other}");
            let text = mine(a, "UUID=u", b) + other;
            assert_eq!(reformatted("btrfs", "/", &text), Ok(want), "{a} {b}");
        }
        let label = "LABEL=D\u{fffd}";
        assert_eq!(
            reformatted("btrfs", "/", &mine("btrfs", label, "btrfs")).as_deref(),
            Ok("UUID=u\t/\txfs\tnoatime\t0\t0\n")
        );
        let no = "plan: --reformat /=xfs: fstab mounts / as auto, but vda2 holds btrfs; make that btrfs on the source and back up again";
        assert_eq!(
            reformatted("btrfs", "/", &mine("auto", label, "btrfs")),
            Err(no.to_string())
        );
    }

    /// A line of the old type for the same place that names another
    /// filesystem is that one's (QA 54), and stays: another disk's, there or
    /// not, or a bind mount's.  It was rewritten too, or in place of this
    /// one's `auto` line, or went from a mount that is a directory now.  And
    /// another's of the new type isn't this one's, rewritten before.
    #[test]
    fn a_line_of_the_old_type_may_be_another_filesystems() {
        for other in std::iter::once("UUID=v").chain(NOWHERE) {
            for (ty, want) in [("auto", "auto"), ("ext4", "xfs"), ("ext4,auto", "xfs,auto")] {
                for theirs in ["ext4", "xfs"] {
                    let other = format!("{other} /data {theirs} noauto,user 0 0\n");
                    let text = format!("UUID=u /data {ty} data=ordered 0 2\n{other}");
                    let want = format!("UUID=u\t/data\t{want}\tdefaults\t0\t0\n{other}");
                    assert_eq!(reformatted("ext4", "/data", &text), Ok(want), "{text}");
                }
            }
            for (a, b, want) in [
                ("btrfs", "btrfs", "xfs"),
                ("btrfs", "auto", "xfs"),
                ("auto", "btrfs", "auto"),
            ] {
                for at in ["/", "/home"] {
                    let other = format!("{other} {at} btrfs noauto,user 0 0\n");
                    let text = format!(
                        "UUID=u / {a} subvol=/@ 0 0\nUUID=u /home {b} subvol=/@home 0 0\n{other}"
                    );
                    let want = format!("UUID=u\t/\t{want}\tdefaults\t0\t0\n{other}");
                    assert_eq!(reformatted("btrfs", "/", &text), Ok(want), "{text}");
                }
            }
            // One with nothing to change stays as it is.
            let text =
                format!("UUID=u  /data  auto  noatime  0  0\n{other} /data xfs noauto 0 0\n");
            assert_eq!(reformatted("ext4", "/data", &text).as_ref(), Ok(&text));
        }
        // Its own label looks like another's where neither is UTF-8: by type.
        let c = Change {
            folded: vec![],
            specs: vec!["LABEL=\u{fffd}".into()],
            other_specs: vec!["LABEL=\u{fffd}".into()],
            ..change()
        };
        let out = fstab("LABEL=\u{10ffe4} / btrfs subvol=/@ 0 0\n", &c);
        let want = "LABEL=\u{10ffe4}\t/\txfs\tnoatime\t0\t0\n";
        assert_eq!(out.as_deref(), Ok(want));
    }

    /// Another filesystem's line for a mount that is a directory now goes
    /// too (QA 54) where it would be mounted by itself at boot: over the
    /// files restored there, or holding the boot up without its disk.  One
    /// with `noauto` alone stays, and so does one of another type, or for the
    /// mount that is still one.
    #[test]
    fn a_line_mounted_over_a_folded_mount_goes() {
        for other in std::iter::once("UUID=v").chain(NOWHERE) {
            for (options, goes) in [
                ("compress=zstd", true),
                ("nofail", true),
                ("noauto", false),
                ("noauto,x-systemd.automount", true),
            ] {
                for (a, b, want) in [
                    ("btrfs", "btrfs", "xfs"),
                    ("btrfs", "auto", "xfs"),
                    ("auto", "btrfs", "auto"),
                ] {
                    for theirs in ["btrfs", "ext4", "xfs", "auto", "btrfs,auto"] {
                        let home = format!("{other} /home {theirs} {options} 0 0\n");
                        let root = format!("{other} / {theirs} {options} 0 0\n");
                        let text = format!(
                            "{home}UUID=u / {a} subvol=/@ 0 0\nUUID=u /home {b} subvol=/@home 0 0\n{root}"
                        );
                        let home = if goes && theirs == "btrfs" { "" } else { &home };
                        let want = format!("{home}UUID=u\t/\t{want}\tdefaults\t0\t0\n{root}");
                        assert_eq!(reformatted("btrfs", "/", &text), Ok(want), "{text}");
                    }
                }
            }
        }
    }

    /// What isn't UTF-8 in another filesystem's line is told as the dump has
    /// it, up to three bytes one U+FFFD there: the line that the plan says
    /// goes does, and those beside it stay byte for byte.  It stayed, and one
    /// that says noauto went as this filesystem's own.
    #[test]
    fn a_line_with_bytes_that_arent_utf8_is_told_as_in_the_dump() {
        // One byte, two and three of a longer character, one that starts
        // none, and two that are each by themselves.
        for bad in [
            &b"\xe9"[..],
            b"\xe9\xbb",
            b"\xf0\x9f\x92",
            b"\x80",
            b"\xe9\xe9",
        ] {
            let label = [&b"LABEL=W"[..], bad, b"x"].concat();
            let dumped = String::from_utf8_lossy(&label).into_owned();
            let line = |rest: &str| [&label[..], rest.as_bytes()].concat();
            let own = "UUID=u / btrfs subvol=/@ 0 0\nUUID=u /home btrfs subvol=/@home 0 0\n";
            // The same filesystem's other lines, and a comment.
            let stay = [
                &b"# Datenpl\xe4tte \xe9\xbb\n"[..],
                &line(" /home btrfs noauto 0 0\n"),
                &line("  /home\text4 defaults 0 0\n"),
                &line(" /srv btrfs compress=zstd 0 0\n"),
                &line("y /home btrfs noauto,user 0 0 # \u{e9}\n"),
            ]
            .concat();
            let goes = line(" /home btrfs compress=zstd 0 0\n");
            let raw = [&goes, own.as_bytes(), &stay].concat();
            let want = [&b"UUID=u\t/\txfs\tdefaults\t0\t0\n"[..], &stay].concat();
            assert_eq!(reformatted_bytes("btrfs", "/", &raw), Ok(want), "{dumped}");
        }
    }

    // Mount points and a spec with fstab(5)'s octal escapes: a space, a tab,
    // a newline, a backslash, an escape at the field's end, and a literal
    // "\040" (its backslash escaped).
    const ESCAPED_FSTAB: &str = "LABEL=My\\040Data /mnt/my\\040data btrfs subvol=/@data,noatime 0 0\n\
LABEL=My\\040Data /mnt/tab\\011dir btrfs subvol=/@tab 0 0\n\
LABEL=My\\040Data /mnt/new\\012line btrfs subvol=/@nl 0 0\n\
LABEL=My\\040Data /mnt/back\\134slash btrfs subvol=/@bs 0 0\n\
LABEL=My\\040Data /mnt/trailing\\040 btrfs subvol=/@tr 0 0\n\
LABEL=My\\040Data /mnt/lit\\134040 btrfs subvol=/@lit 0 0\n\
LABEL=My\\040Data /mnt/my\\040dat btrfs subvol=/@other 0 0\n\
/dev/sdb1 /mnt/my\\040data\\040too ext4 defaults 0 2\n";

    fn escaped_change() -> Change {
        Change {
            mount: "/mnt/my data".into(),
            folded: vec![
                "/mnt/tab\tdir".into(),
                "/mnt/new\nline".into(),
                "/mnt/back\\slash".into(),
                "/mnt/trailing ".into(),
                "/mnt/lit\\040".into(),
            ],
            ..change()
        }
    }

    #[test]
    fn fstab_with_escapes() {
        let c = escaped_change();
        let out = fstab(ESCAPED_FSTAB, &c).unwrap();
        // The kept mount's line and the untouched ones keep their own
        // escaped spelling: written back, each field decodes as it did.
        assert_eq!(
            out,
            "LABEL=My\\040Data\t/mnt/my\\040data\txfs\tnoatime\t0\t0\n\
LABEL=My\\040Data /mnt/my\\040dat btrfs subvol=/@other 0 0\n\
/dev/sdb1 /mnt/my\\040data\\040too ext4 defaults 0 2\n"
        );
        let e = mounts::parse_fstab(&out);
        assert_eq!(
            e.iter()
                .map(|e| (e.spec.as_str(), e.file.as_str()))
                .collect::<Vec<_>>(),
            [
                ("LABEL=My Data", "/mnt/my data"),
                ("LABEL=My Data", "/mnt/my dat"),
                ("/dev/sdb1", "/mnt/my data too")
            ]
        );
        // Run again: the new type's line is found by its decoded mount point.
        assert_eq!(fstab(&out, &c).unwrap(), out);
        // A folded mount not in it, by its decoded name, is an error.
        let c2 = Change {
            folded: vec!["/mnt/lit 040".into()],
            ..escaped_change()
        };
        assert!(
            fstab(ESCAPED_FSTAB, &c2)
                .unwrap_err()
                .contains("no btrfs line for /mnt/lit 040")
        );
        // The kept mount's escape at the field's end.
        let c3 = Change {
            mount: "/mnt/trailing ".into(),
            folded: vec![],
            ..change()
        };
        let out3 = fstab("UUID=x /mnt/trailing\\040 btrfs subvol=@ 0 0\n", &c3).unwrap();
        assert_eq!(out3, "UUID=x\t/mnt/trailing\\040\txfs\tnoatime\t0\t0\n");
        assert_eq!(fstab(&out3, &c3).unwrap(), out3);
    }

    /// QA 24: a line whose mount point has slashes or dots too many is
    /// found by a dump's (clean, or an older one's as written), and what
    /// is kept of it keeps its spelling.
    #[test]
    fn fstab_with_slashes_and_dots() {
        let text = "UUID=x /srv/ btrfs subvol=/@ 0 0\nUUID=x /srv//a btrfs subvol=/@a 0 0\nUUID=x /./srv/b/ btrfs subvol=/@b 0 0\n";
        for folded in [["/srv/a", "/srv/b"], ["/srv//a", "/./srv/b/"]] {
            let c = Change {
                mount: "/srv".into(),
                folded: folded.map(String::from).to_vec(),
                ..change()
            };
            let out = fstab(text, &c).unwrap();
            assert_eq!(out, "UUID=x\t/srv/\txfs\tnoatime\t0\t0\n");
            // Run again: left as it is.
            assert_eq!(fstab(&out, &c).unwrap(), out);
        }
    }

    /// A Slackware initrd's /rootfs, read back by rewrite --check: the new
    /// type, or an error naming what its init would mount / as.
    #[test]
    fn slackware_rootfs() {
        let mut c = change();
        c.to = "ext4".into();
        assert_eq!(
            slackware_rootfs_verdict("ext4", &c),
            Ok("its init mounts / as ext4 (/rootfs)".into())
        );
        assert_eq!(
            slackware_rootfs_verdict("btrfs", &c),
            Err("its /rootfs says btrfs, so its init would mount / as btrfs, not ext4".into())
        );
        assert!(
            slackware_rootfs_verdict("", &c)
                .unwrap_err()
                .contains("no /rootfs")
        );
    }

    #[test]
    fn command_lines() {
        let c = change();
        assert_eq!(
            cmdline(
                "nvme_load=YES nowatchdog rw rootflags=subvol=/@ root=UUID=1b64",
                &c
            ),
            "nvme_load=YES nowatchdog rw root=UUID=1b64"
        );
        assert_eq!(
            cmdline(
                " root=UUID=x rootflags=subvol=@,noatime rootfstype=btrfs quiet\n",
                &c
            ),
            " root=UUID=x rootflags=noatime rootfstype=xfs quiet\n"
        );
        assert_eq!(
            cmdline("root=UUID=x ro  quiet", &c),
            "root=UUID=x ro  quiet"
        );
        let entry = "title   EndeavourOS\nlinux   /0bb6/6.18.60-1-lts/linux\noptions nvme_load=YES rw rootflags=subvol=/@ root=UUID=1b64 systemd.machine_id=0bb6\n";
        assert_eq!(
            bls_entry(entry, &c),
            "title   EndeavourOS\nlinux   /0bb6/6.18.60-1-lts/linux\noptions nvme_load=YES rw root=UUID=1b64 systemd.machine_id=0bb6\n"
        );
        let g = "GRUB_TIMEOUT=5\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_CMDLINE_LINUX=\"rootflags=subvol=root rhgb\"\n";
        assert_eq!(
            default_grub(g, &c),
            "GRUB_TIMEOUT=5\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_CMDLINE_LINUX=\"rhgb\"\n"
        );
        let lim = "TARGET_OS_NAME=\"CachyOS\"\nKERNEL_CMDLINE[default]+=\"quiet nowatchdog splash rw rootflags=subvol=/@ root=UUID=x\"\n";
        assert_eq!(
            default_limine(lim, &c),
            "TARGET_OS_NAME=\"CachyOS\"\nKERNEL_CMDLINE[default]+=\"quiet nowatchdog splash rw root=UUID=x\"\n"
        );
        let rl = "\"Boot with standard options\"  \"quiet splash rootflags=subvol=@ root=UUID=x\"\n# \"x\" \"rootflags=subvol=@\"\n";
        assert_eq!(
            refind(rl, &c),
            "\"Boot with standard options\"  \"quiet splash root=UUID=x\"\n# \"x\" \"rootflags=subvol=@\"\n"
        );
        assert_eq!(
            refind(
                "menuentry x {\n    options \"rw rootflags=subvol=@\"\n}\n",
                &c
            ),
            "menuentry x {\n    options \"rw\"\n}\n"
        );
        let l = "/Omarchy\n    protocol: linux\n    kernel_cmdline: cryptdevice=PARTUUID=x:root root=/dev/mapper/root zswap.enabled=0 rootflags=subvol=@ rw\n";
        assert_eq!(
            limine(l, &c),
            "/Omarchy\n    protocol: linux\n    kernel_cmdline: cryptdevice=PARTUUID=x:root root=/dev/mapper/root zswap.enabled=0 rw\n"
        );
        // RustAudit1 H8-01: multi-byte characters across the keys' lengths
        // (版 at bytes 14..17 of the title, 中 at 7..10 of the comment).
        let l = "/Ubuntu 中文版\n# 12345中文 kernel_cmdline: x\n    protocol: linux\n    kernel_cmdline: quiet rootflags=subvol=@ rw\n";
        assert_eq!(
            limine(l, &c),
            "/Ubuntu 中文版\n# 12345中文 kernel_cmdline: x\n    protocol: linux\n    kernel_cmdline: quiet rw\n"
        );
    }

    #[test]
    fn grubenv_keeps_its_size() {
        let mut env = "# GRUB Environment Block\nsaved_entry=x\nkernelopts=root=UUID=x ro rootflags=subvol=root rhgb quiet\n".to_string();
        env += &"#".repeat(1024 - env.len());
        let out = grubenv(&env, &change()).unwrap();
        assert_eq!(out.len(), 1024);
        assert!(out.starts_with(
            "# GRUB Environment Block\nsaved_entry=x\nkernelopts=root=UUID=x ro rhgb quiet\n#"
        ));
    }

    /// --reformat from a btrfs with GRUB's environment block (Leap 16's
    /// `env_block=512+1)`: grubenv loses `env_block`= and gets the block's
    /// variables, still 1024 bytes; without `env_block`= it's left alone.
    #[test]
    fn grubenv_unblock_moves_the_block_in() {
        let mut env =
            "# GRUB Environment Block\nsaved_entry=x\nnext_entry=0\nenv_block=512+1\n".to_string();
        env += &"#".repeat(1024 - env.len());
        let vars = crate::json::parse(r#"{"next_entry": "2", "health": "a=b"}"#).unwrap();
        let out = grubenv_unblock(&env, &vars).unwrap();
        assert_eq!(out.len(), 1024);
        assert!(
            out.starts_with("# GRUB Environment Block\nsaved_entry=x\nnext_entry=2\nhealth=a=b\n#"),
            "{out}"
        );
        assert_eq!(grubenv_unblock(&out, &vars).unwrap(), out);
        let empty = grubenv_unblock(&env, &crate::json::parse("{}").unwrap()).unwrap();
        assert!(
            empty.starts_with("# GRUB Environment Block\nsaved_entry=x\nnext_entry=0\n#"),
            "{empty}"
        );
        let big = crate::json::parse(&format!(r#"{{"x": "{}"}}"#, "y".repeat(1100))).unwrap();
        assert!(
            grubenv_unblock(&env, &big)
                .unwrap_err()
                .contains("don't fit")
        );
    }

    #[test]
    fn mkinitcpio_and_mount_units() {
        assert_eq!(
            mkinitcpio(
                "MODULES=(btrfs i915)\nBINARIES=(/usr/bin/btrfs)\nHOOKS=(base udev autodetect btrfs filesystems fsck)\nFILES=()\n"
            ),
            "MODULES=(i915)\nBINARIES=()\nHOOKS=(base udev autodetect filesystems fsck)\nFILES=()\n"
        );
        assert_eq!(mkinitcpio("MODULES=()\n"), "MODULES=()\n");
        let c = change();
        let unit =
            "[Mount]\nWhat=/dev/disk/by-uuid/1b64\nWhere=/\nType=btrfs\nOptions=subvol=@,noatime\n";
        assert_eq!(
            mount_unit(unit, &c),
            "[Mount]\nWhat=/dev/disk/by-uuid/1b64\nWhere=/\nType=xfs\nOptions=noatime\n"
        );
        assert_eq!(
            mount_unit("[Mount]\nWhere=/srv\nType=btrfs\n", &c),
            "[Mount]\nWhere=/srv\nType=btrfs\n"
        );
    }

    const ANDUINOS_UUID: &str = "6952b714-eb5b-4747-a32b-95b6fa1f800a";

    /// The GRUB stubs' forms: grub-install --uefi-secure-boot's (Debian,
    /// Ubuntu, `AnduinOS`), Fedora's grub2, openSUSE's relative one.
    #[test]
    fn grub_stubs_out_of_the_subvolume() {
        let map = |p: &str, rel: bool| match (p, rel) {
            ("/@root/boot/grub", false) => Some("/boot/grub".to_string()),
            ("/@root/boot/grub/grub.cfg", false) => Some("/boot/grub/grub.cfg".to_string()),
            ("/root/boot/grub2", false) => Some("/boot/grub2".to_string()),
            ("/boot/grub2", true) => Some("/relative".to_string()),
            _ => None,
        };
        let u = ANDUINOS_UUID;
        let anduinos = format!(
            "search.fs_uuid {u} root \nset prefix=($root)'/@root/boot/grub'\nconfigfile $prefix/grub.cfg\n"
        );
        assert_eq!(
            grub_stub(&anduinos, u, map),
            format!(
                "search.fs_uuid {u} root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"
            )
        );
        // The UUID in capitals, a hint, a direct configfile, a comment.
        let other = format!(
            "search.fs_uuid {} root hd0,gpt4\n# set prefix=($root)'/@root/boot/grub'\nconfigfile (${{root}})/@root/boot/grub/grub.cfg\n",
            u.to_uppercase()
        );
        assert_eq!(
            grub_stub(&other, u, map),
            format!(
                "search.fs_uuid {} root hd0,gpt4\n# set prefix=($root)'/@root/boot/grub'\nconfigfile (${{root}})/boot/grub/grub.cfg\n",
                u.to_uppercase()
            )
        );
        let fedora = format!(
            "search --no-floppy --root-dev-only --fs-uuid --set=dev {u}\nset prefix=($dev)/root/boot/grub2\nexport $prefix\nconfigfile $prefix/grub.cfg\n"
        );
        assert_eq!(
            grub_stub(&fedora, u, map),
            fedora.replace("($dev)/root/boot/grub2", "($dev)/boot/grub2")
        );
        let suse = format!(
            "set btrfs_relative_path=\"yes\"\nsearch --fs-uuid --set=root {u}\nset prefix=(${{root}})/boot/grub2\nsource \"${{prefix}}/grub.cfg\"\n"
        );
        assert_eq!(
            grub_stub(&suse, u, map),
            suse.replace("(${root})/boot/grub2", "(${root})/relative")
        );
        // Another filesystem's stub, or the ESP's own paths: as they were.
        assert_eq!(
            grub_stub(&anduinos.replace(u, "34CD-367E"), u, map),
            anduinos.replace(u, "34CD-367E")
        );
        let esp = format!("search.fs_uuid {u} root\nchainloader ($root)/EFI/x.efi (hd0) ( a b )\n");
        assert_eq!(grub_stub(&esp, u, map), esp);
        assert_eq!(grub_stub(&anduinos, "", map), anduinos);
    }

    /// `AnduinOS`'s / onto ext4 (`HoltTest1` `HT_REFORMAT=/=ext4)`: both ESP stubs
    /// read GRUB's directory from the old @root, then from the new root.
    #[test]
    fn anduinos_esp_stubs() {
        anduinos_stubs(None);
    }

    /// The same with the top level mounted too (subvolid=5 at /mnt/top,
    /// btrbk's; subvol=/ at /.btrfsroot, snapper-rollback's): a path not
    /// in a subvolume (/boot/grub after the rewrite, the ESP's own) isn't
    /// the old btrfs's, so the check passes and a second rewrite leaves it.
    #[test]
    fn anduinos_esp_stubs_top_level_mounted() {
        anduinos_stubs(Some(("/mnt/top", "subvolid=5,noatime")));
        anduinos_stubs(Some(("/.btrfsroot", "subvol=/,noatime")));
    }

    fn anduinos_stubs(top: Option<(&str, &str)>) {
        let t = crate::testutil::TempDir::new("rewrite-stub");
        let root = t.path().to_string_lossy().into_owned();
        let w = |p: &str, s: &str| {
            let f = format!("{root}{p}");
            std::fs::create_dir_all(Path::new(&f).parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        let u = ANDUINOS_UUID;
        let mut fstab = format!(
            "UUID={u} / btrfs defaults,subvol=@root,compress=zstd:3,noatime 0 0\nUUID={u} /home btrfs defaults,subvol=@home,compress=zstd:3,noatime 0 0\nUUID=34CD-367E /boot/efi vfat defaults,noatime 0 1\n"
        );
        let mut extra = String::new();
        if let Some((at, o)) = top {
            fstab += &format!("UUID={u} {at} btrfs {o} 0 0\n");
            extra = format!(
                r#", {{"file": "{at}", "type": "btrfs", "options": "{o}", "resolves_to": "vda4"}}"#
            );
        }
        let layout = crate::json::parse(&format!(
            r#"{{"os": {{"id": "anduinos"}},
  "boot": {{"esps": [{{"device": "vda2", "mounted_at": "/boot/efi"}}], "kernels": {{"installed": [{{"version": "7.0.0-43-generic"}}]}}, "packages": {{"e2fsprogs": "1.47.2-3"}}}},
  "storage": {{"disks": [{{"name": "vda", "partitions": [{{"name": "vda2", "content": {{"type": "vfat", "uuid": "34CD-367E"}}}}, {{"name": "vda4", "content": {{"type": "btrfs", "uuid": "{u}"}}}}]}}],
    "btrfs": [{{"uuid": "{u}", "devices": ["vda4"], "default_subvolume": {{"id": 5}}, "subvolumes": [{{"id": 256, "path": "<FS_TREE>/@root"}}, {{"id": 257, "path": "<FS_TREE>/@home"}}]}}],
    "fstab": [{{"file": "/", "type": "btrfs", "options": "defaults,subvol=@root,compress=zstd:3,noatime", "resolves_to": "vda4"}},
              {{"file": "/home", "type": "btrfs", "options": "defaults,subvol=@home,compress=zstd:3,noatime", "resolves_to": "vda4"}},
              {{"file": "/boot/efi", "type": "vfat", "options": "defaults,noatime", "resolves_to": "vda2"}}{extra}]}}}}"#
        ))
        .unwrap();
        let r = reformat::work_out(&layout, &[("/".to_string(), "ext4".to_string())]);
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let c = &r.changes[0];
        let stub = format!(
            "search.fs_uuid {u} root \nset prefix=($root)'/@root/boot/grub'\nconfigfile $prefix/grub.cfg\n"
        );
        w("/etc/fstab", &fstab);
        w("/boot/efi/EFI/AnduinOS/grub.cfg", &stub);
        w("/boot/efi/EFI/BOOT/grub.cfg", &stub);
        w("/boot/efi/EFI/BOOT/BOOTX64.CSV", "shimx64.efi,AnduinOS,,\n");
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        // Before the rewrite, the check stops on both.
        run.check_grub_stubs(c, &layout);
        assert_eq!(run.errors.len(), 2, "{:?}", run.errors);
        assert!(run.errors[0].starts_with("/boot/efi/EFI/AnduinOS/grub.cfg: GRUB's stub still reads from inside the old btrfs's subvolumes: set prefix=($root)'/@root/boot/grub'"), "{:?}", run.errors);
        run.errors.clear();
        run.rewrite(c, &layout, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        let want = stub.replace("'/@root/boot/grub'", "'/boot/grub'");
        for d in ["AnduinOS", "BOOT"] {
            assert_eq!(
                std::fs::read_to_string(format!("{root}/boot/efi/EFI/{d}/grub.cfg")).unwrap(),
                want
            );
        }
        assert!(run.log.contains("/boot/efi/EFI/BOOT/grub.cfg:\n    - set prefix=($root)'/@root/boot/grub'\n    + set prefix=($root)'/boot/grub'\n"), "{}", run.log);
        run.check_grub_stubs(c, &layout);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        // Run again: nothing left to change.
        run.log.clear();
        run.rewrite(c, &layout, false);
        assert!(
            run.errors.is_empty() && run.log.is_empty(),
            "{:?} {}",
            run.errors,
            run.log
        );
        for d in ["AnduinOS", "BOOT"] {
            assert_eq!(
                std::fs::read_to_string(format!("{root}/boot/efi/EFI/{d}/grub.cfg")).unwrap(),
                want
            );
        }
        // A stub grub-install wrote fresh (the new filesystem's paths), and
        // one with the ESP's own: the check passes, the rewrite leaves them.
        let fresh = format!(
            "search.fs_uuid {u} root hd0,gpt4\nset prefix=($root)'/boot/grub'\nconfigfile ($root)/boot/grub/grub.cfg\nchainloader ($esp)/EFI/BOOT/fbx64.efi\n"
        );
        w("/boot/efi/EFI/AnduinOS/grub.cfg", &fresh);
        run.check_grub_stubs(c, &layout);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        run.rewrite(c, &layout, false);
        assert!(
            run.errors.is_empty() && run.log.is_empty(),
            "{:?} {}",
            run.errors,
            run.log
        );
        assert_eq!(
            std::fs::read_to_string(format!("{root}/boot/efi/EFI/AnduinOS/grub.cfg")).unwrap(),
            fresh
        );
    }

    /// The btrfs / made an ext4: mkinitcpio.conf keeps btrfs for another that
    /// a line mounts by `btrfs` or by `auto`, and loses it where none is left.
    #[test]
    fn mkinitcpio_keeps_another_btrfs() {
        let conf = "MODULES=()\nBINARIES=()\nHOOKS=(base btrfs filesystems)\n";
        let uuid = "0b0e2c6e-1111-4222-8333-444455556666";
        for (ty, content, keeps) in [
            ("btrfs", "btrfs", true),
            ("auto", "btrfs", true),
            ("auto", "ext4", false),
        ] {
            let mut v = crate::json::parse(&crate::load::layout::sample::bios_mbr()).unwrap();
            let on = ["storage", "disks", "0", "partitions", "0", "content"];
            v.at_mut(&on).unwrap().put("type", content);
            let boot = v.at_mut(&["storage", "fstab", "1"]).unwrap();
            boot.put("type", ty);
            let t = crate::testutil::TempDir::new("rewrite-mkinitcpio");
            let target = t.path().to_string_lossy().into_owned();
            let w = |p: &str, s: &str| {
                let f = format!("{target}{p}");
                std::fs::create_dir_all(Path::new(&f).parent().unwrap()).unwrap();
                std::fs::write(&f, s).unwrap();
                f
            };
            let layout = w("/layout.json", &v.pretty());
            let fstab = format!(
                "UUID=b7b7b7b7-0000-4000-8000-000000000003 / btrfs defaults,subvol=@rootfs 0 0\nUUID={uuid} /boot {ty} defaults 0 2\n"
            );
            w("/etc/fstab", &fstab);
            let read = w("/etc/mkinitcpio.conf", conf);
            let args = [layout, target.clone(), "--reformat".into(), "/=ext4".into()];
            assert_eq!(main(&args), 0, "{ty} {content}");
            let is = std::fs::read_to_string(read).unwrap();
            assert_eq!(is == conf, keeps, "{ty} {content}: {is}");
            assert_eq!(is.contains("btrfs"), keeps, "{ty} {content}: {is}");
        }
    }

    #[test]
    fn a_target_tree() {
        let t = crate::testutil::TempDir::new("rewrite");
        let root = t.path().to_string_lossy().into_owned();
        let w = |p: &str, s: &str| {
            let f = format!("{root}{p}");
            std::fs::create_dir_all(Path::new(&f).parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w("/etc/fstab", EOS_FSTAB);
        w(
            "/etc/kernel/cmdline",
            "nvme_load=YES rw rootflags=subvol=/@ root=UUID=1b64a017-659b-4484-bf36-b97f639c3c35\n",
        );
        w(
            "/efi/loader/entries/0bb6-6.18.60-1-lts.conf",
            "title EndeavourOS\noptions rw rootflags=subvol=/@ root=UUID=1b64a017-659b-4484-bf36-b97f639c3c35\n",
        );
        w("/etc/grub.d/41_snapshots-btrfs", "#!/bin/sh\n");
        let layout = crate::json::parse(r#"{"boot": {"esps": [{"mounted_at": "/efi"}]}}"#).unwrap();
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        run.rewrite(&change(), &layout, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(
            std::fs::read_to_string(format!("{root}/etc/kernel/cmdline")).unwrap(),
            "nvme_load=YES rw root=UUID=1b64a017-659b-4484-bf36-b97f639c3c35\n"
        );
        assert!(
            std::fs::read_to_string(format!("{root}/efi/loader/entries/0bb6-6.18.60-1-lts.conf"))
                .unwrap()
                .contains("options rw root=UUID=")
        );
        assert!(
            run.log
                .contains("    - UUID=1b64a017-659b-4484-bf36-b97f639c3c35 /home"),
            "{}",
            run.log
        );
        // The boot stage run again: nothing left to change, and no error.
        run.log.clear();
        run.rewrite(&change(), &layout, false);
        assert!(
            run.errors.is_empty() && run.log.is_empty(),
            "{:?} {}",
            run.errors,
            run.log
        );
        run.log.clear();
        run.leftovers(&change(), &layout);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert!(
            run.log.contains("made for btrfs, still there: grub-btrfs"),
            "{}",
            run.log
        );
        // GRUB's environment block (a btrfs Leap-style GRUB used): the
        // grubenv on the reformatted / stops pointing at it.
        let mut env = "# GRUB Environment Block\nsaved_entry=x\nenv_block=512+1\n".to_string();
        env += &"#".repeat(1024 - env.len());
        w("/boot/grub2/grubenv", &env);
        let with_block = crate::json::parse(
            r#"{"boot": {"esps": [{"mounted_at": "/efi"}]},
  "storage": {"disks": [{"name": "nvme0n1", "partitions": [{"name": "nvme0n1p2", "content": {"type": "btrfs", "grub_env_block": {"next_entry": "1"}}}]}],
              "fstab": [{"file": "/efi"}, {"file": "/"}, {"file": "/home"}]}}"#,
        )
        .unwrap();
        run.log.clear();
        run.rewrite(&change(), &with_block, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        let g = std::fs::read_to_string(format!("{root}/boot/grub2/grubenv")).unwrap();
        assert!(
            g.len() == 1024
                && g.starts_with("# GRUB Environment Block\nsaved_entry=x\nnext_entry=1\n#"),
            "{g}"
        );
        assert!(
            run.log.contains("    - env_block=512+1\n") && run.log.contains("    + next_entry=1\n"),
            "{}",
            run.log
        );
        // RustAudit1 XH1-01: a dump from before the probe read the block
        // has no grub_env_block, and env_block= still goes, with a log line.
        let no_block = crate::json::parse(
            r#"{"boot": {"esps": [{"mounted_at": "/efi"}]},
  "storage": {"disks": [{"name": "nvme0n1", "partitions": [{"name": "nvme0n1p2", "content": {"type": "btrfs"}}]}],
              "fstab": [{"file": "/efi"}, {"file": "/"}, {"file": "/home"}]}}"#,
        )
        .unwrap();
        w("/boot/grub2/grubenv", &env);
        run.log.clear();
        run.rewrite(&change(), &no_block, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        let g = std::fs::read_to_string(format!("{root}/boot/grub2/grubenv")).unwrap();
        assert!(
            g.len() == 1024
                && g.starts_with("# GRUB Environment Block\nsaved_entry=x\n#")
                && !g.contains("env_block="),
            "{g}"
        );
        assert!(
            run.log.contains("    - env_block=512+1\n")
                && run
                    .log
                    .contains("/boot/grub2/grubenv: the dump doesn't have the variables"),
            "{}",
            run.log
        );
        run.log.clear();
        run.rewrite(&change(), &no_block, false);
        assert!(
            run.errors.is_empty() && run.log.is_empty(),
            "{:?} {}",
            run.errors,
            run.log
        );
        // grub-btrfs's old snapshot menu (BigLinux): no grub.cfg reads it
        // after grub-mkconfig on the new root, so it's a leftover; while a
        // grub.cfg still sources it, its subvolume lines fail the check.
        let snap = "submenu 'x' {\n  menuentry 'snap' {\n    linux \"/timeshift-btrfs/snapshots/1/@/boot/vmlinuz\" root=UUID=x rootflags=subvol=\"timeshift-btrfs/snapshots/1/@\"\n  }\n}\n";
        w("/boot/grub/grub-btrfs.cfg", snap);
        w(
            "/boot/grub/grub.cfg",
            "### BEGIN /etc/grub.d/41_snapshots-btrfs ###\n# configfile ${prefix}/grub-btrfs.cfg\n### END /etc/grub.d/41_snapshots-btrfs ###\n",
        );
        run.log.clear();
        run.leftovers(&change(), &layout);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert!(
            run.log
                .contains("left over: /boot/grub/grub-btrfs.cfg: grub-btrfs's snapshot menu"),
            "{}",
            run.log
        );
        w(
            "/boot/grub/grub.cfg",
            "submenu 'snapshots' {\n    configfile \"${prefix}/grub-btrfs.cfg\"\n}\n",
        );
        run.leftovers(&change(), &layout);
        assert!(
            run.errors.iter().any(|e| e
                .contains("grub-btrfs.cfg:3: a kernel command line still asks for a subvolume")),
            "{:?}",
            run.errors
        );
        std::fs::remove_file(format!("{root}/boot/grub/grub-btrfs.cfg")).unwrap();
        run.errors.clear();
        // An entry the rewrite missed fails the check.
        w(
            "/efi/loader/entries/other.conf",
            "options root=UUID=x rootflags=subvol=@\n",
        );
        run.leftovers(&change(), &layout);
        assert!(
            run.errors
                .iter()
                .any(|e| e
                    .contains("other.conf:1: a kernel command line still asks for a subvolume")),
            "{:?}",
            run.errors
        );
    }

    /// A symlink is followed as in a chroot at the target: an absolute one
    /// from the target root, never onto the rescue system's own files; a
    /// `..` past the target root stays at it, so the rescue system's file
    /// it would have reached is left alone.
    #[test]
    fn symlinks_stay_in_the_target() {
        let host = crate::testutil::TempDir::new("rewrite-host");
        let victim = host.path().join("victim");
        let orig = "GRUB_CMDLINE_LINUX=\"rootflags=subvol=@ rw\"\n";
        std::fs::write(&victim, orig).unwrap();
        let t = crate::testutil::TempDir::new("rewrite-sym");
        let root = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{root}/etc/default")).unwrap();
        std::fs::write(format!("{root}/etc/fstab"), EOS_FSTAB).unwrap();
        // Absolute: the target's own path of that name, which isn't there.
        std::os::unix::fs::symlink(&victim, format!("{root}/etc/default/grub")).unwrap();
        let bad_layout =
            crate::json::parse(r#"{"boot": {"esps": [{"mounted_at": "/../../etc"}]}}"#).unwrap();
        assert!(!boot_dirs(&bad_layout).iter().any(|d| d.contains("..")));
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        run.rewrite(&change(), &bad_layout, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), orig);
        // Relative, climbing past the root: it stays at the target root,
        // where the victim's path isn't there.
        std::fs::remove_file(format!("{root}/etc/default/grub")).unwrap();
        std::os::unix::fs::symlink(
            format!("{}{}", "../".repeat(64), victim.display()),
            format!("{root}/etc/default/grub"),
        )
        .unwrap();
        std::fs::write(format!("{root}/etc/fstab"), EOS_FSTAB).unwrap();
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        run.rewrite(&change(), &bad_layout, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), orig);
        assert_eq!(
            resolve_in_target(&root, Path::new(&format!("{root}/etc/default/grub"))),
            Ok(None)
        );
        // One `..` too many, as a chroot sees it: the target's own file.
        std::fs::remove_file(format!("{root}/etc/default/grub")).unwrap();
        std::os::unix::fs::symlink("../../../etc/real-grub", format!("{root}/etc/default/grub"))
            .unwrap();
        std::fs::write(format!("{root}/etc/real-grub"), orig).unwrap();
        assert_eq!(
            resolve_in_target(&root, Path::new(&format!("{root}/etc/default/grub"))),
            Ok(Some(PathBuf::from(format!("{root}/etc/real-grub"))))
        );
        std::fs::write(format!("{root}/etc/fstab"), EOS_FSTAB).unwrap();
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        run.rewrite(&change(), &bad_layout, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert!(
            std::fs::symlink_metadata(format!("{root}/etc/default/grub"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_ne!(
            std::fs::read_to_string(format!("{root}/etc/real-grub")).unwrap(),
            orig,
            "the target's file is the one rewritten"
        );
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), orig);
        assert_eq!(
            resolve_in_target(&root, Path::new(&format!("{root}/etc/../etc/fstab"))).map(|_| ()),
            Err(format!(
                "{root}/etc/../etc/fstab: unsafe path traversal refused"
            ))
        );
        // A loop ends.
        std::os::unix::fs::symlink("loop2", format!("{root}/etc/loop1")).unwrap();
        std::os::unix::fs::symlink("loop1", format!("{root}/etc/loop2")).unwrap();
        assert!(
            resolve_in_target(&root, Path::new(&format!("{root}/etc/loop1")))
                .is_err_and(|e| e.contains("too many symlinks"))
        );
    }

    /// RHEL 8 UEFI (and Fedora to 33): /boot/grub2/grubenv is a relative
    /// link to the ESP's ../efi/EFI/redhat/grubenv.  It's followed inside
    /// the target and the ESP's file edited; the link stays a link.  An
    /// absolute link inside the target is followed from the target root.
    #[test]
    fn symlinks_inside_the_target_are_followed() {
        let t = crate::testutil::TempDir::new("rewrite-el8");
        let root = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{root}/boot/grub2")).unwrap();
        std::fs::create_dir_all(format!("{root}/boot/efi/EFI/redhat")).unwrap();
        std::fs::create_dir_all(format!("{root}/etc/default")).unwrap();
        std::fs::create_dir_all(format!("{root}/usr/share/fstab")).unwrap();
        std::fs::write(format!("{root}/usr/share/fstab/fstab"), EOS_FSTAB).unwrap();
        std::os::unix::fs::symlink("/usr/share/fstab/fstab", format!("{root}/etc/fstab")).unwrap();
        let mut env = "# GRUB Environment Block\nsaved_entry=x\nkernelopts=root=UUID=1b64a017-659b-4484-bf36-b97f639c3c35 ro rootflags=subvol=@ rhgb quiet\n".to_string();
        env += &"#".repeat(1024 - env.len());
        std::fs::write(format!("{root}/boot/efi/EFI/redhat/grubenv"), &env).unwrap();
        std::os::unix::fs::symlink(
            "../efi/EFI/redhat/grubenv",
            format!("{root}/boot/grub2/grubenv"),
        )
        .unwrap();
        let layout =
            crate::json::parse(r#"{"boot": {"esps": [{"mounted_at": "/boot/efi"}]}}"#).unwrap();
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        run.rewrite(&change(), &layout, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        let out = std::fs::read_to_string(format!("{root}/boot/efi/EFI/redhat/grubenv")).unwrap();
        assert!(
            out.contains(
                "kernelopts=root=UUID=1b64a017-659b-4484-bf36-b97f639c3c35 ro rhgb quiet\n"
            ),
            "{out}"
        );
        assert_eq!(out.len(), 1024);
        assert!(
            std::fs::symlink_metadata(format!("{root}/boot/grub2/grubenv"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            std::fs::symlink_metadata(format!("{root}/etc/fstab"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let fstab = std::fs::read_to_string(format!("{root}/usr/share/fstab/fstab")).unwrap();
        assert!(
            fstab.contains("\txfs\tnoatime\t") && !fstab.contains("@home"),
            "{fstab}"
        );
    }

    /// The module check is for what the initramfs mounts: /, /usr and an
    /// x-initrd.mount entry, not /boot (`BackShot2` rocky10 `/boot=ext4`).
    #[test]
    fn only_what_the_initramfs_mounts_needs_its_module() {
        let at = |m: &str, o: &str| Change {
            mount: m.into(),
            options: o.into(),
            ..change()
        };
        assert!(initrd_mounts(&at("/", "noatime")));
        assert!(initrd_mounts(&at("/usr", "defaults")));
        assert!(!initrd_mounts(&at("/boot", "defaults")));
        assert!(!initrd_mounts(&at("/home", "noatime")));
        assert!(initrd_mounts(&at("/srv/data", "noatime,x-initrd.mount")));
        assert!(!initrd_mounts(&at("/srv/data", "noatime,x-initrd.mountx")));
    }

    #[test]
    fn kdumps_images_are_told_apart() {
        assert!(is_kdump_image(
            "initramfs-6.12.0-211.69.1.el10_2.x86_64kdump.img"
        ));
        assert!(!is_kdump_image(
            "initramfs-6.12.0-211.69.1.el10_2.x86_64.img"
        ));
        assert!(!is_kdump_image(
            "initramfs-0-rescue-6b6e557af0ae43d5b802b3440e5510d1.img"
        ));
        assert!(!is_kdump_image("initrd.img-6.12.0-amd64"));
    }

    /// A /boot reformat on dracut: no image is listed (no chroot is run),
    /// no error, and the log says why.
    #[test]
    fn a_boot_reformat_checks_no_image() {
        let t = crate::testutil::TempDir::new("rewrite-boot-reformat");
        let root = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{root}/boot")).unwrap();
        std::fs::write(
            format!("{root}/boot/initramfs-6.12.0-211.69.1.el10_2.x86_64kdump.img"),
            "x",
        )
        .unwrap();
        let layout =
            crate::json::parse(r#"{"boot": {"initramfs": {"generator": "dracut"}}}"#).unwrap();
        let c = Change {
            mount: "/boot".into(),
            from: "xfs".into(),
            to: "ext4".into(),
            folded: vec![],
            options: "defaults".into(),
            ..change()
        };
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        run.check_initramfs(&c, &layout);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert!(
            run.log.contains("the initramfs doesn't mount /boot")
                && run.log.contains("not checked for ext4"),
            "{}",
            run.log
        );
    }

    /// kdump's images are left out of the list, each with a log line;
    /// the rescue image and the kernels' are kept.
    #[test]
    fn kdumps_images_are_not_listed() {
        let t = crate::testutil::TempDir::new("rewrite-kdump-list");
        let root = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{root}/boot")).unwrap();
        for n in [
            "initramfs-6.12.0-211.73.1.el10_2.x86_64.img",
            "initramfs-6.12.0-211.73.1.el10_2.x86_64kdump.img",
            "initramfs-0-rescue-6b6e557af0ae43d5b802b3440e5510d1.img",
            "vmlinuz-6.12.0-211.73.1.el10_2.x86_64",
        ] {
            std::fs::write(format!("{root}/boot/{n}"), "x").unwrap();
        }
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        let got: Vec<String> = run
            .initramfs_images(&Value::Null)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            got,
            [
                "initramfs-0-rescue-6b6e557af0ae43d5b802b3440e5510d1.img",
                "initramfs-6.12.0-211.73.1.el10_2.x86_64.img"
            ]
        );
        assert!(
            run.log
                .contains("/boot/initramfs-6.12.0-211.73.1.el10_2.x86_64kdump.img: kdump's image")
                && run.log.contains("not checked"),
            "{}",
            run.log
        );
        assert!(run.errors.is_empty(), "{:?}", run.errors);
    }

    /// A source that boots only from unified kernel images (mkinitcpio's
    /// `default_uki`): each is logged as not checked, and is no error.  With no
    /// image of either kind, there is one.
    #[test]
    fn unified_kernel_images_are_not_checked() {
        let t = crate::testutil::TempDir::new("rewrite-uki");
        let root = t.path().to_string_lossy().into_owned();
        let linux = format!("{root}/efi/EFI/Linux");
        std::fs::create_dir_all(format!("{linux}/arch-linux.efi.extra.d")).unwrap();
        std::fs::create_dir_all(format!("{linux}/folder.efi")).unwrap();
        std::fs::write(format!("{linux}/notes.txt"), "x").unwrap();
        let check = |generator: &str| {
            let layout = crate::json::parse(&format!(
                r#"{{"boot": {{"esps": [{{"mounted_at": "/efi"}}], "initramfs": {{"generator": "{generator}"}}}}}}"#
            ))
            .unwrap();
            let mut run = run_at(&root);
            run.check_initramfs(&change(), &layout);
            (run.log, run.errors)
        };
        let generators = ["mkinitcpio", "dracut", "initramfs-tools"];
        for g in generators {
            let want = ["no initramfs image found under /boot or the ESP to check"];
            assert_eq!(check(g), (String::new(), want.map(String::from).to_vec()));
        }
        for n in ["arch-linux.efi", "OTHER.EFI"] {
            std::fs::write(format!("{linux}/{n}"), "x").unwrap();
        }
        for g in generators {
            let (log, errors) = check(g);
            assert!(errors.is_empty(), "{g}: {errors:?}");
            assert_eq!(
                log,
                "bko-holt rewrite: /efi/EFI/Linux/OTHER.EFI: a unified kernel image; not checked\n\
                 bko-holt rewrite: /efi/EFI/Linux/arch-linux.efi: a unified kernel image; not checked\n"
            );
        }
        // A plain image beside them is still checked (nothing here lists it).
        std::fs::create_dir_all(format!("{root}/boot")).unwrap();
        std::fs::write(format!("{root}/boot/initramfs-linux.img"), "x").unwrap();
        let (log, errors) = check("mkinitcpio");
        assert_eq!(
            log.matches("a unified kernel image; not checked").count(),
            2
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("lsinitcpio"), "{errors:?}");
    }

    /// The copies a kernel's tools leave of the image they replaced
    /// (`PCLinuxOS`'s initrd-K.img.old, Gentoo's initramfs-K.img.old), which
    /// load doesn't remake, are left out of the list with a log line each.
    #[test]
    fn old_copies_are_not_listed() {
        let t = crate::testutil::TempDir::new("rewrite-old-list");
        let root = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{root}/boot")).unwrap();
        for n in [
            "initrd-6.18.64-pclos1.img",
            "initrd-6.18.64-pclos1.img.old",
            "initramfs-7.1.4-gentoo.img.old",
        ] {
            std::fs::write(format!("{root}/boot/{n}"), "x").unwrap();
        }
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        let got = run.initramfs_images(&Value::Null);
        assert_eq!(
            got,
            [PathBuf::from(format!(
                "{root}/boot/initrd-6.18.64-pclos1.img"
            ))]
        );
        for n in [
            "initrd-6.18.64-pclos1.img.old",
            "initramfs-7.1.4-gentoo.img.old",
        ] {
            assert!(
                run.log
                    .contains(&format!("/boot/{n}: the image a later one replaced")),
                "{}",
                run.log
            );
        }
        assert!(run.errors.is_empty(), "{:?}", run.errors);
    }

    /// --reformat of pclinuxos-bios's XFS / to ext4: mkinitrd's image must
    /// mount the new type (its nash init), and hold its module and this
    /// machine's driver, or have them built in; the image made for XFS
    /// fails.  A /home is not the image's to mount.
    #[test]
    fn mkinitrd_rh_images_are_read_back() {
        let t = crate::testutil::TempDir::new("rewrite-mkinitrd-rh");
        let root = t.path().to_string_lossy().into_owned();
        let k = "6.18.64-pclos1";
        std::fs::create_dir_all(format!("{root}/lib/modules/{k}")).unwrap();
        std::fs::write(
            format!("{root}/lib/modules/{k}/modules.builtin"),
            "kernel/fs/ext4/ext4.ko\n",
        )
        .unwrap();
        std::fs::write(
            format!("{root}/lib/modules/{k}/modules.dep"),
            "kernel/fs/xfs/xfs.ko.gz:\nkernel/drivers/block/virtio_blk.ko.gz:\n",
        )
        .unwrap();
        let to_ext4 = Change {
            from: "xfs".into(),
            to: "ext4".into(),
            folded: vec![],
            ..change()
        };
        let drivers = ["virtio_blk".to_string(), "pcieportdrv".to_string()];
        let check = |list: &str, ty: &str, c: &Change| {
            let mut run = Run {
                t: &root,
                log: String::new(),
                errors: vec![],
            };
            let init = format!("#!/bin/nash\nmkrootdev -t {ty} -o defaults,ro UUID=x\n");
            run.mkinitrd_rh_image(k, list, &init, c, &drivers);
            (run.log, run.errors)
        };
        let (log, errors) = check("lib/modules/K/virtio_blk.ko.gz\n", "ext4", &to_ext4);
        assert!(errors.is_empty(), "{errors:?}");
        for l in [
            "its init mounts / as ext4",
            "ext4 is built into its kernel",
            "has virtio_blk",
            "pcieportdrv: its kernel has no module of that name",
        ] {
            assert!(
                log.contains(&format!("bko-holt rewrite: /boot/initrd-{k}.img: {l}")),
                "{l}: {log}"
            );
        }
        let (_, errors) = check("lib/modules/K/xfs.ko.gz\n", "xfs", &to_ext4);
        assert_eq!(
            errors,
            [
                format!("/boot/initrd-{k}.img: its init mounts / as xfs (mkrootdev -t), not ext4"),
                format!(
                    "/boot/initrd-{k}.img: has no virtio_blk module, and its kernel doesn't have it built in"
                ),
            ]
        );
        let home = Change {
            mount: "/home".into(),
            ..to_ext4
        };
        let layout =
            crate::json::parse(r#"{"boot": {"initramfs": {"generator": "mkinitrd-rh"}}}"#).unwrap();
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        run.check_initramfs(&home, &layout);
        assert!(
            run.errors.is_empty() && run.log.contains("mkinitrd's image mounts / only"),
            "{} {:?}",
            run.log,
            run.errors
        );
        // Where dracut made the ones that boot, a nash image stays as it
        // was: not lsinitrd's to list.
        std::fs::create_dir_all(format!("{root}/boot")).unwrap();
        std::fs::write(format!("{root}/boot/initrd-{k}.img"), "i").unwrap();
        let layout = crate::json::parse(&format!(r#"{{"boot": {{"initramfs": {{"generator": "dracut", "mkinitrd_rh": {{"images": [{{"kernel": "{k}", "made_by": "nash"}}]}}}}, "kernels": {{"installed": [{{"version": "{k}", "modules_installed": true}}]}}}}}}"#)).unwrap();
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        let root_change = Change {
            mount: "/".into(),
            ..home
        };
        run.check_initramfs(&root_change, &layout);
        assert!(
            run.errors.is_empty()
                && run
                    .log
                    .contains(&format!("/boot/initrd-{k}.img: not dracut's")),
            "{} {:?}",
            run.log,
            run.errors
        );
    }

    fn run_at(root: &str) -> Run<'_> {
        Run {
            t: root,
            log: String::new(),
            errors: vec![],
        }
    }

    /// `OpenMandriva`'s lister (`bsdtar_list_script`), run by sh with a fake
    /// bsdtar: an image's names, without a leading ./, which `module_in`
    /// reads as it reads lsinitrd's listing; an image bsdtar can't read,
    /// or reads only part of (some names, then a failure), exits non-zero
    /// with a message.
    #[cfg(unix)]
    #[test]
    fn bsdtar_lists_openmandrivas_images() {
        let t = crate::testutil::TempDir::new("rewrite-bsdtar");
        let bin = t.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fake = bin.join("bsdtar");
        std::fs::write(
            &fake,
            "#!/bin/sh\n[ \"$1 $2\" = '-tf -' ] || exit 2\nin=$(cat)\ncase $in in *good*|*partial*) ;; *) exit 1 ;; esac\nprintf '%s\\n' ./usr/lib/modules/7.2.7-desktop-1omv2690/kernel/fs/xfs/xfs.ko.zst usr/lib/dracut/modules.txt\ncase $in in *partial*) exit 1 ;; esac\n",
        )
        .unwrap();
        crate::testutil::executable(&fake);
        let (good, bad) = (t.path().join("good.img"), t.path().join("bad.img"));
        std::fs::write(&good, "ZSTD good\n").unwrap();
        std::fs::write(&bad, "ZSTD\n").unwrap();
        let list = |img: &Path| {
            std::process::Command::new("sh")
                .args(["-c", &bsdtar_list_script(), "sh"])
                .arg(img)
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                .output()
                .unwrap()
        };
        let o = list(&good);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        assert_eq!(
            text,
            "usr/lib/modules/7.2.7-desktop-1omv2690/kernel/fs/xfs/xfs.ko.zst\nusr/lib/dracut/modules.txt\n"
        );
        let mut run = run_at("/nonexistent");
        run.module_in("/boot/initrd-7.2.7-desktop-1omv2690.img", &text, &change());
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        let partial = t.path().join("partial.img");
        std::fs::write(&partial, "ZSTD partial\n").unwrap();
        for img in [&bad, &partial] {
            let o = list(img);
            assert!(!o.status.success(), "{}", img.display());
            assert_eq!(String::from_utf8_lossy(&o.stdout), "", "{}", img.display());
            assert!(
                String::from_utf8_lossy(&o.stderr).contains("bsdtar can't list"),
                "{}",
                String::from_utf8_lossy(&o.stderr)
            );
        }
    }

    /// An image's file list has the new type's module, or names a kernel
    /// (its first lib/modules/K) whose modules.builtin in the target has it
    /// (/usr/lib/modules or /lib/modules); else it's an error naming the
    /// kernel when the list gave one, unless that kernel has no modules in
    /// the target at all (a note).
    #[test]
    fn module_in_the_image_or_built_into_its_kernel() {
        let t = crate::testutil::TempDir::new("rewrite-module-in");
        let root = t.path().to_string_lossy().into_owned();
        for (dir, k) in [
            ("usr/lib/modules", "6.12.9-arch1"),
            ("lib/modules", "6.1.0-44"),
        ] {
            std::fs::create_dir_all(format!("{root}/{dir}/{k}")).unwrap();
            std::fs::write(
                format!("{root}/{dir}/{k}/modules.builtin"),
                "kernel/fs/ext4/ext4.ko\nkernel/fs/xfs/xfs.ko\n",
            )
            .unwrap();
        }
        // A modules.builtin that is a link leading out of the target isn't
        // read: the kernel's own is not known.
        std::fs::create_dir_all(format!("{root}/lib/modules/6.6.6")).unwrap();
        std::os::unix::fs::symlink(
            "../../../../../../../../../etc/hosts",
            format!("{root}/lib/modules/6.6.6/modules.builtin"),
        )
        .unwrap();
        let c = change(); // btrfs to xfs
        let mut run = run_at(&root);
        run.module_in(
            "/boot/initramfs-linux.img",
            "usr/lib/modules/6.12.9-arch1/kernel/fs/btrfs/btrfs.ko.zst\nusr/lib/modules/6.12.9-arch1/kernel/fs/xfs/xfs.ko.zst\n",
            &c,
        );
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(
            run.log,
            "bko-holt rewrite: /boot/initramfs-linux.img has kernel/fs/xfs/xfs.ko\n"
        );
        for (k, list) in [
            (
                "6.12.9-arch1",
                "usr/lib/modules/6.12.9-arch1/kernel/fs/btrfs/btrfs.ko.zst\n",
            ),
            ("6.1.0-44", "./lib/modules/6.1.0-44/modules.dep\n"),
        ] {
            let mut run = run_at(&root);
            run.module_in("/boot/initrd.img", list, &c);
            assert!(run.errors.is_empty(), "{k}: {:?}", run.errors);
            assert_eq!(
                run.log,
                format!("bko-holt rewrite: /boot/initrd.img: xfs is built into {k}\n")
            );
        }
        let to_f2fs = Change {
            to: "f2fs".into(),
            ..change()
        };
        for (list, kernel) in [
            (
                "usr/lib/modules/6.12.9-arch1/kernel/fs/xfs/xfs.ko.zst\n",
                " (6.12.9-arch1)",
            ),
            ("lib/modules/6.6.6/kernel/fs/xfs/xfs.ko\n", " (6.6.6)"),
            ("etc/fstab\nlib/modules//x\n", ""),
        ] {
            let mut run = run_at(&root);
            run.module_in("/boot/initrd.img", list, &to_f2fs);
            assert!(run.log.is_empty(), "{}", run.log);
            assert_eq!(
                run.errors,
                [format!(
                    "/boot/initrd.img has no f2fs module, and its kernel{kernel} doesn't have it built in"
                )]
            );
        }
        // A kernel with no modules in the target at all is a note
        // (`an_image_whose_kernel_has_no_modules_is_noted`).
        let mut run = run_at(&root);
        run.module_in(
            "/boot/initrd.img",
            "lib/modules/9.9.9/kernel/fs/xfs/xfs.ko\n",
            &to_f2fs,
        );
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert!(
            run.log
                .contains("the image of kernel 9.9.9, which has no modules in the restored system"),
            "{}",
            run.log
        );
    }

    /// An image whose kernel has no modules in the restored tree (neither a
    /// kernel/ tree nor a modules.builtin in /usr/lib/modules/K or
    /// /lib/modules/K: gone, or depmod's indexes left behind) is noted, not
    /// an error: load doesn't remake it, nothing but it boots that kernel,
    /// and whether that kernel has the type built in can't be read.  Stock
    /// Fedora's install-time rescue image is one once that kernel is updated
    /// away (audit b6-reformat side finding, open-findings-A entry 3:
    /// `--reformat /=ext4` stopped at the boot stage, the disks booting).
    /// A kernel with modules or a modules.builtin keeps the error.
    #[test]
    fn an_image_whose_kernel_has_no_modules_is_noted() {
        let t = crate::testutil::TempDir::new("rewrite-module-gone");
        let root = t.path().to_string_lossy().into_owned();
        // Fedora: /lib -> usr/lib; 7.3.8 installed, ext4 built in; 7.2.0's
        // directory left with depmod's indexes only.
        std::fs::create_dir_all(format!("{root}/usr/lib/modules/7.3.8-200.fc44.x86_64")).unwrap();
        std::fs::write(
            format!("{root}/usr/lib/modules/7.3.8-200.fc44.x86_64/modules.builtin"),
            "kernel/fs/ext4/ext4.ko\n",
        )
        .unwrap();
        std::fs::create_dir_all(format!("{root}/usr/lib/modules/7.2.0-100.fc44.x86_64")).unwrap();
        std::fs::write(
            format!("{root}/usr/lib/modules/7.2.0-100.fc44.x86_64/modules.dep"),
            "",
        )
        .unwrap();
        // 7.1.0: modules, but no modules.builtin.
        std::fs::create_dir_all(format!(
            "{root}/usr/lib/modules/7.1.0-100.fc44.x86_64/kernel/fs"
        ))
        .unwrap();
        std::os::unix::fs::symlink("usr/lib", format!("{root}/lib")).unwrap();
        let to_ext4 = Change {
            to: "ext4".into(),
            ..change()
        };
        let rescue = "/boot/initramfs-0-rescue-6b6e557af0ae43d5b802b3440e5510d1.img";
        let list = "-rw-r--r--   1 root     root        12 Jan  1  2026 usr/lib/modules/6.19.10-300.fc44.x86_64/kernel/fs/xfs/xfs.ko.xz\n";
        let mut run = run_at(&root);
        run.module_in(rescue, list, &to_ext4);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(
            run.log,
            format!(
                "bko-holt rewrite: {rescue}: dracut's rescue image, for kernel 6.19.10-300.fc44.x86_64, which has no modules in the restored system: load doesn't remake it, and whether it mounts ext4 can't be told here (no ext4 module in it, no modules.builtin for its kernel); as restored, not checked\n"
            )
        );
        // A removed kernel's image left behind, its directory gone or with
        // depmod's indexes only: the same, in other words.
        for k in ["6.17.1-300.fc44.x86_64", "7.2.0-100.fc44.x86_64"] {
            let mut run = run_at(&root);
            run.module_in(
                &format!("/boot/initramfs-{k}.img"),
                &format!("usr/lib/modules/{k}/modules.dep\n"),
                &to_ext4,
            );
            assert!(run.errors.is_empty(), "{k}: {:?}", run.errors);
            assert_eq!(
                run.log,
                format!(
                    "bko-holt rewrite: /boot/initramfs-{k}.img: the image of kernel {k}, which has no modules in the restored system: load doesn't remake it, and whether it mounts ext4 can't be told here (no ext4 module in it, no modules.builtin for its kernel); as restored, not checked\n"
                )
            );
        }
        // The check's own case stays an error: the kernel has modules (load
        // remade its image) or a modules.builtin, and neither the image nor
        // that list has the type; or the list names no kernel.
        for (list, kernel) in [
            (
                "usr/lib/modules/7.3.8-200.fc44.x86_64/kernel/fs/ext4/ext4.ko.xz\n",
                " (7.3.8-200.fc44.x86_64)",
            ),
            (
                "usr/lib/modules/7.1.0-100.fc44.x86_64/kernel/fs/xfs/xfs.ko.xz\n",
                " (7.1.0-100.fc44.x86_64)",
            ),
            ("etc/fstab\n", ""),
            // A version that isn't one path component isn't looked up.
            ("usr/lib/modules/../x\n", " (..)"),
        ] {
            let to_f2fs = Change {
                to: "f2fs".into(),
                ..change()
            };
            let mut run = run_at(&root);
            run.module_in(rescue, list, &to_f2fs);
            assert!(run.log.is_empty(), "{}", run.log);
            assert_eq!(
                run.errors,
                [format!(
                    "{rescue} has no f2fs module, and its kernel{kernel} doesn't have it built in"
                )]
            );
        }
    }

    /// Slackware's initrd check, up to reading the images: only a
    /// reformatted / is checked; mkinitrd's with a microcode archive in
    /// front (-P) isn't; no image is an error (geninitrd's: mkinitrd's -o
    /// is always read, there or not).  The images are mkinitrd's
    /// -o (a path inside the target only), /boot's initrd.gz and
    /// initrd-VERSION.img, and the ESPs' EFI/DIR/initrd.gz copies; each one
    /// found is read (here, with no /bin/sh in the target, each fails).
    #[test]
    fn slackware_initrd_images_to_check() {
        let t = crate::testutil::TempDir::new("rewrite-slackware-initrd");
        let root = t.path().to_string_lossy().into_owned();
        let to_ext4 = Change {
            from: "xfs".into(),
            to: "ext4".into(),
            folded: vec![],
            ..change()
        };
        let layout = |generator: &str, extra: &str| {
            crate::json::parse(&format!(
                r#"{{"boot": {{"initramfs": {{"generator": "{generator}"{extra}}}, "esps": [{{"mounted_at": "/boot/efi"}}, {{"mounted_at": "../../esp"}}]}}}}"#
            ))
            .unwrap()
        };
        let home = Change {
            mount: "/home".into(),
            ..to_ext4.clone()
        };
        let mut run = run_at(&root);
        run.check_initramfs(&home, &layout("mkinitrd", ""));
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(
            run.log,
            "bko-holt rewrite: mkinitrd's initrd mounts / only; not checked for /home\n"
        );
        let mut run = run_at(&root);
        run.check_initramfs(
            &to_ext4,
            &layout(
                "mkinitrd",
                r#", "mkinitrd": {"command_line": "mkinitrd -c -k 6.12.9 -f ext4 -r /dev/sda2 -P /boot/intel-ucode.cpio -o /boot/initrd.gz"}"#,
            ),
        );
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert!(
            run.log
                .contains("microcode archive in front (-P); not checked"),
            "{}",
            run.log
        );
        let mut run = run_at(&root);
        run.check_initramfs(&to_ext4, &layout("geninitrd", ""));
        assert!(run.log.is_empty(), "{}", run.log);
        assert_eq!(
            run.errors,
            ["no geninitrd initrd image found under /boot or the ESP to check"]
        );
        // mkinitrd's -o is read whether or not it's there: one error, for it.
        let mut run = run_at(&root);
        run.check_initramfs(&to_ext4, &layout("mkinitrd", ""));
        assert!(run.log.is_empty(), "{}", run.log);
        assert_eq!(run.errors.len(), 1, "{:?}", run.errors);
        assert!(
            run.errors[0].starts_with("/boot/initrd.gz: ") || run.errors[0].starts_with("chroot "),
            "{:?}",
            run.errors
        );
        std::fs::create_dir_all(format!("{root}/boot/efi/EFI/Slackware")).unwrap();
        std::fs::create_dir_all(format!("{root}/boot/efi/EFI/BOOT")).unwrap();
        for f in [
            "boot/initrd.gz",
            "boot/initrd-6.12.9.img",
            "boot/initrd-6.12.9.img.bak",
            "boot/initrd-tree.img.d",
            "boot/vmlinuz-6.12.9",
            "boot/efi/EFI/Slackware/initrd.gz",
            "boot/efi/EFI/Slackware/vmlinuz",
            "boot/my-initrd.gz",
        ] {
            std::fs::write(format!("{root}/{f}"), "x").unwrap();
        }
        // mkinitrd's -o, here the default /boot/initrd.gz, is listed once;
        // geninitrd's images are found the same way.
        for (g, extra) in [
            ("mkinitrd", ""),
            ("mkinitrd", r#", "mkinitrd": {"output": "/boot/initrd.gz"}"#),
            (
                "mkinitrd",
                r#", "mkinitrd": {"output": "../../outside.gz"}"#,
            ),
            ("geninitrd", ""),
        ] {
            let mut run = run_at(&root);
            run.check_initramfs(&to_ext4, &layout(g, extra));
            assert_eq!(run.errors.len(), 3, "{g}{extra}: {:?}", run.errors);
            for e in &run.errors {
                assert!(
                    e.starts_with("/boot/initrd.gz: ")
                        || e.starts_with("/boot/initrd-6.12.9.img: ")
                        || e.starts_with("/boot/efi/EFI/Slackware/initrd.gz: ")
                        || e.starts_with("chroot "),
                    "{e}"
                );
                assert!(!e.contains("outside") && !e.contains("my-initrd"), "{e}");
            }
        }
    }

    /// Red Hat's mkinitrd: each kernel whose image load made again must have
    /// it in /boot to read; one that isn't there is an error, and the device
    /// / is on (not a mount here) is logged as not known.
    #[test]
    fn mkinitrd_rh_images_must_be_there() {
        let t = crate::testutil::TempDir::new("rewrite-mkinitrd-rh-there");
        let root = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{root}/boot")).unwrap();
        std::fs::write(format!("{root}/boot/initrd-6.18.64-pclos1.img"), "i").unwrap();
        std::fs::create_dir_all(format!("{root}/boot/initrd-6.18.70-pclos1.img")).unwrap();
        let layout = crate::json::parse(r#"{"boot": {"initramfs": {"generator": "mkinitrd-rh", "mkinitrd_rh": {"images": [{"kernel": "6.18.64-pclos1", "made_by": "nash"}, {"kernel": "6.18.70-pclos1", "made_by": "nash"}, {"kernel": "6.18.71-pclos1", "made_by": "nash"}, {"kernel": "6.18.72-pclos1", "made_by": "nash"}]}}, "kernels": {"installed": [{"version": "6.18.64-pclos1", "modules_installed": true}, {"version": "6.18.70-pclos1", "modules_installed": true}, {"version": "6.18.71-pclos1", "modules_installed": true}, {"version": "6.18.72-pclos1", "modules_installed": false}]}}}"#).unwrap();
        let to_ext4 = Change {
            from: "xfs".into(),
            to: "ext4".into(),
            folded: vec![],
            ..change()
        };
        let mut run = run_at(&root);
        run.check_initramfs(&to_ext4, &layout);
        assert!(
            run.log.contains(
                "bko-holt rewrite: / is on a device that isn't known here, whose drivers are not known\n"
            ),
            "{}",
            run.log
        );
        // 64 is there (and can't be read here); 70 is a directory, 71 isn't
        // there; 72 has no modules, so load didn't make its image again.
        assert_eq!(run.errors.len(), 3, "{:?}", run.errors);
        assert!(
            run.errors[0].starts_with("/boot/initrd-6.18.64-pclos1.img: ")
                || run.errors[0].starts_with("chroot "),
            "{:?}",
            run.errors
        );
        assert_eq!(
            run.errors[1..],
            [
                "/boot/initrd-6.18.70-pclos1.img: not there, or not a file, to check",
                "/boot/initrd-6.18.71-pclos1.img: not there, or not a file, to check"
            ]
        );
    }

    /// An edited file is written in place: the same inode, so the
    /// restore's owner, mode, ACLs, `SELinux` label and other xattrs stay;
    /// its mode doesn't depend on the umask.
    #[test]
    fn edits_keep_the_inode_mode_and_xattrs() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let t = crate::testutil::TempDir::new("rewrite-inode");
        let root = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{root}/etc")).unwrap();
        let fstab = format!("{root}/etc/fstab");
        std::fs::write(&fstab, EOS_FSTAB).unwrap();
        std::fs::set_permissions(&fstab, std::fs::Permissions::from_mode(0o640)).unwrap();
        // An xattr where the filesystem and tools allow one (tmpfs since
        // Linux 6.6, ext4, xfs, btrfs); the inode check below stands alone.
        let xattr = std::process::Command::new("setfattr")
            .args(["-n", "user.bko-test", "-v", "kept"])
            .arg(&fstab)
            .status()
            .is_ok_and(|s| s.success());
        let before = std::fs::metadata(&fstab).unwrap();
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        run.rewrite(&change(), &Value::Null, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        let after = std::fs::metadata(&fstab).unwrap();
        assert!(std::fs::read_to_string(&fstab).unwrap().contains("\txfs\t"));
        assert_eq!(
            (after.dev(), after.ino(), after.uid(), after.gid()),
            (before.dev(), before.ino(), before.uid(), before.gid())
        );
        assert_eq!(after.permissions().mode() & 0o7777, 0o640);
        if xattr {
            let out = std::process::Command::new("getfattr")
                .args(["--only-values", "-n", "user.bko-test"])
                .arg(&fstab)
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), "kept");
        }
        // No temporary file left beside it.
        assert_eq!(std::fs::read_dir(format!("{root}/etc")).unwrap().count(), 1);
    }

    /// Change C as --reformat /=btrfs of an ext4 / makes it (Ubuntu's, with
    /// /swap.img on it).
    fn to_btrfs() -> Change {
        Change {
            from: "ext4".into(),
            to: "btrfs".into(),
            folded: vec![],
            options: "errors=remount-ro".into(),
            ..change()
        }
    }

    /// The swap files --reformat /=btrfs makes again: the dump's swapped-on
    /// file and fstab's, once; not a swap device, nor a file on another
    /// filesystem (/home here), nor one of a reformat that isn't onto btrfs
    /// from another type.
    #[test]
    fn swap_files_on_the_reformatted_filesystem() {
        let v = crate::json::parse(
            r#"{"storage": {
              "swaps": [{"file": "/swap.img", "type": "file"}, {"file": "/dev/dm-2", "type": "partition"},
                        {"file": "/home/swapfile", "type": "file"}],
              "fstab": [{"spec": "UUID=x", "file": "/", "type": "ext4", "resolves_to": "vda2"},
                        {"spec": "UUID=y", "file": "/home", "type": "ext4", "resolves_to": "vda3"},
                        {"spec": "/swap.img", "file": "none", "type": "swap", "resolves_to": null},
                        {"spec": "/var/swap2", "file": "none", "type": "swap", "resolves_to": null},
                        {"spec": "/dev/mapper/swap", "file": "none", "type": "swap", "resolves_to": "dm-2"},
                        {"spec": "/home/swapfile", "file": "none", "type": "swap", "resolves_to": null}]}}"#,
        )
        .unwrap();
        let c = to_btrfs();
        assert_eq!(reformat::swap_files(&v, &c), ["/swap.img", "/var/swap2"]);
        assert!(reformat::remakes_swapfiles(&c));
        assert!(!reformat::remakes_swapfiles(&change()));
        assert!(!reformat::remakes_swapfiles(&Change {
            to: "ext4".into(),
            ..to_btrfs()
        }));
    }

    /// A swap file of N pages of 4 KiB, its header mkswap's (v1, UUID, label).
    fn swap_image(pages: u32, uuid: &[u8; 16], label: &str) -> Vec<u8> {
        let mut b = vec![0u8; pages as usize * 4096];
        b[1024..1028].copy_from_slice(&1u32.to_le_bytes());
        b[1028..1032].copy_from_slice(&(pages - 1).to_le_bytes());
        b[1036..1052].copy_from_slice(uuid);
        b[1052..1052 + label.len()].copy_from_slice(label.as_bytes());
        b[4086..4096].copy_from_slice(b"SWAPSPACE2");
        b
    }

    /// BackShot2's ubuntu24-luks --reformat /=btrfs (bs2all-20261128-101037):
    /// the restored /swap.img was an ordinary btrfs file, and the kernel
    /// refused it ("swapfile must not be copy-on-write").  The rewrite makes
    /// it again in place, the same inode emptied, then chattr -c +C,
    /// fallocate to its restored size and mkswap with its header's UUID,
    /// label and page size; its mode and times are the restore's.
    #[test]
    fn swap_file_made_again_for_btrfs() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let t = crate::testutil::TempDir::new("rewrite-swap");
        let state = crate::testutil::TempDir::new("rewrite-swap-state");
        let root = t.path().to_str().unwrap().to_string();
        let uuid = *b"\x5e\x5e\x5e\x5e\x00\x00\x40\x00\x80\x00\x00\x00\x00\x00\x00\x07";
        let f = t.path().join("swap.img");
        std::fs::write(&f, swap_image(10, &uuid, "swaplbl")).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        let then =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_accessed(then)
                    .set_modified(then),
            )
            .unwrap();
        let ino = std::fs::metadata(&f).unwrap().ino();
        let p = f.to_str().unwrap().to_string();
        let mut ran: Vec<Vec<String>> = Vec::new();
        let mut sizes = Vec::new();
        let mut tool = |a: &[String]| -> Result<(), String> {
            sizes.push(std::fs::metadata(&f).unwrap().len());
            ran.push(a.to_vec());
            if a[0] == "fallocate" {
                std::fs::File::options()
                    .write(true)
                    .open(&f)
                    .unwrap()
                    .set_len(40960)
                    .unwrap();
            }
            Ok(())
        };
        let log = remake_swapfile(&root, "/swap.img", state.path(), &mut tool).unwrap();
        let want: Vec<Vec<String>> = [
            vec!["chattr", "-c", "+C", &p],
            vec!["fallocate", "-l", "40960", &p],
            vec![
                "mkswap",
                "-U",
                "5e5e5e5e-0000-4000-8000-000000000007",
                "-L",
                "swaplbl",
                "--pagesize",
                "4096",
                &p,
            ],
        ]
        .iter()
        .map(|a| a.iter().map(|x| (*x).to_string()).collect())
        .collect();
        assert_eq!(ran, want);
        // chattr +C found it empty: btrfs takes the flag only then.
        assert_eq!(sizes, [0, 0, 40960]);
        let m = std::fs::metadata(&f).unwrap();
        assert_eq!((m.ino(), m.mode() & 0o7777, m.len()), (ino, 0o600, 40960));
        assert_eq!((m.modified().unwrap(), m.accessed().unwrap()), (then, then));
        assert!(log.starts_with("bko-holt rewrite: the swap file /swap.img made again for btrfs (no copy-on-write), 40960 bytes:\n    chattr -c +C "), "{log}");
        // What it was made with was kept, and is gone once it is made.
        assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 0);
        // A failing step is an error.
        std::fs::write(&f, swap_image(10, &uuid, "")).unwrap();
        let e = remake_swapfile(&root, "/swap.img", state.path(), &mut |a: &[String]| {
            if a[0] == "chattr" {
                Err("chattr: Operation not supported".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(e, "chattr: Operation not supported");
    }

    /// No label: no -L.  A file without a swap header is left as the restore
    /// wrote it, an error; one the restore didn't write is only logged; a
    /// directory is an error.
    #[test]
    fn swap_file_not_made_again() {
        let t = crate::testutil::TempDir::new("rewrite-swap-not");
        let state = crate::testutil::TempDir::new("rewrite-swap-not-state");
        let root = t.path().to_str().unwrap().to_string();
        let f = t.path().join("swapfile");
        let mut ran = Vec::new();
        std::fs::write(&f, swap_image(4, &[0x11; 16], "")).unwrap();
        remake_swapfile(&root, "/swapfile", state.path(), &mut |a: &[String]| {
            ran.push(a.to_vec());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            &ran[2][..3],
            ["mkswap", "-U", "11111111-1111-1111-1111-111111111111"]
        );
        assert_eq!(&ran[2][3..5], ["--pagesize", "4096"]);
        std::fs::write(&f, vec![0u8; 8192]).unwrap();
        let mut none = |_: &[String]| -> Result<(), String> { panic!("nothing runs") };
        let e = remake_swapfile(&root, "/swapfile", state.path(), &mut none).unwrap_err();
        assert!(e.contains("without a swap header"), "{e}");
        assert_eq!(std::fs::metadata(&f).unwrap().len(), 8192);
        let log = remake_swapfile(&root, "/gone.img", state.path(), &mut none).unwrap();
        assert_eq!(
            log,
            "bko-holt rewrite: the swap file /gone.img isn't in the restored system: not made again\n"
        );
        std::fs::create_dir(t.path().join("d")).unwrap();
        let e = remake_swapfile(&root, "/d", state.path(), &mut none).unwrap_err();
        assert!(e.contains("not a regular file"), "{e}");
    }

    /// A swap file of 10 pages under a new target, its header with UUID and
    /// label `swaplbl`, mode 0600, accessed and modified at 1,700,000,000:
    /// the target, the file and its time.
    fn swap_target(name: &str) -> (crate::testutil::TempDir, PathBuf, std::time::SystemTime) {
        use std::os::unix::fs::PermissionsExt;
        let tgt = crate::testutil::TempDir::new(name);
        let swap = tgt.path().join("swap.img");
        let uuid = *b"\x5e\x5e\x5e\x5e\x00\x00\x40\x00\x80\x00\x00\x00\x00\x00\x00\x07";
        std::fs::write(&swap, swap_image(10, &uuid, "swaplbl")).unwrap();
        std::fs::set_permissions(&swap, std::fs::Permissions::from_mode(0o600)).unwrap();
        let then =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options()
            .write(true)
            .open(&swap)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_accessed(then)
                    .set_modified(then),
            )
            .unwrap();
        (tgt, swap, then)
    }

    /// ext-audit 008: fallocate failing (out of space on the new btrfs)
    /// leaves the swap file emptied, without its header; the boot stage run
    /// again (`--only boot`) makes it from what was kept in the state
    /// directory: chattr, fallocate to the restored size, mkswap with the
    /// header's UUID, label and page size, the same inode and mode, the
    /// restore's times.  The same after mkswap failed on the fallocated
    /// file, all zeros.
    #[test]
    fn swap_file_made_again_after_a_failed_run() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let (tgt, swap, then) = swap_target("rewrite-swap-retry");
        let state = crate::testutil::TempDir::new("rewrite-swap-retry-state");
        let root = tgt.path().to_str().unwrap().to_string();
        let path = swap.to_str().unwrap().to_string();
        let ino = std::fs::metadata(&swap).unwrap().ino();
        let want: Vec<Vec<String>> = [
            vec!["chattr", "-c", "+C", &path],
            vec!["fallocate", "-l", "40960", &path],
            vec![
                "mkswap",
                "-U",
                "5e5e5e5e-0000-4000-8000-000000000007",
                "-L",
                "swaplbl",
                "--pagesize",
                "4096",
                &path,
            ],
        ]
        .iter()
        .map(|a| a.iter().map(|x| (*x).to_string()).collect())
        .collect();
        for failing in ["fallocate", "mkswap"] {
            let err = remake_swapfile(&root, "/swap.img", state.path(), &mut |a: &[String]| {
                if a[0] == "fallocate" && failing == "mkswap" {
                    std::fs::File::options()
                        .write(true)
                        .open(&swap)
                        .unwrap()
                        .set_len(40960)
                        .unwrap();
                }
                if a[0] == failing {
                    Err(format!("{failing}: No space left on device"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
            assert_eq!(err, format!("{failing}: No space left on device"));
            let meta = std::fs::metadata(&swap).unwrap();
            assert_eq!(meta.len(), if failing == "fallocate" { 0 } else { 40960 });
            assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 1);
            let mut ran: Vec<Vec<String>> = Vec::new();
            let log = remake_swapfile(&root, "/swap.img", state.path(), &mut |a: &[String]| {
                ran.push(a.to_vec());
                if a[0] == "fallocate" {
                    std::fs::File::options()
                        .write(true)
                        .open(&swap)
                        .unwrap()
                        .set_len(40960)
                        .unwrap();
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(ran, want, "after {failing} failed");
            assert!(log.starts_with("bko-holt rewrite: the swap file /swap.img has no swap header, as an earlier run left it: made again as "), "{log}");
            assert!(log.contains("\nbko-holt rewrite: the swap file /swap.img made again for btrfs (no copy-on-write), 40960 bytes:\n"), "{log}");
            let meta = std::fs::metadata(&swap).unwrap();
            assert_eq!(
                (meta.ino(), meta.mode() & 0o7777, meta.len()),
                (ino, 0o600, 40960)
            );
            assert_eq!(
                (meta.modified().unwrap(), meta.accessed().unwrap()),
                (then, then)
            );
            assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 0);
            // The test's mkswap wrote no header: put the restore's back.
            let uuid = *b"\x5e\x5e\x5e\x5e\x00\x00\x40\x00\x80\x00\x00\x00\x00\x00\x00\x07";
            std::fs::write(&swap, swap_image(10, &uuid, "swaplbl")).unwrap();
            std::fs::set_permissions(&swap, std::fs::Permissions::from_mode(0o600)).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&swap)
                .unwrap()
                .set_times(
                    std::fs::FileTimes::new()
                        .set_accessed(then)
                        .set_modified(then),
                )
                .unwrap();
        }
    }

    /// What was kept for one swap file isn't used for another: a file a new
    /// restore made (another inode) without a header, the same inode at
    /// another size than 0 or the kept one, or another name; each is an
    /// error, nothing run, the file as it was.
    #[test]
    fn a_stale_kept_swap_state_is_not_used() {
        use std::os::unix::fs::MetadataExt;
        let (tgt, swap, _) = swap_target("rewrite-swap-stale");
        let state = crate::testutil::TempDir::new("rewrite-swap-stale-state");
        let root = tgt.path().to_str().unwrap().to_string();
        remake_swapfile(&root, "/swap.img", state.path(), &mut |a: &[String]| {
            if a[0] == "chattr" {
                Err("chattr: Operation not supported".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        let old_ino = std::fs::metadata(&swap).unwrap().ino();
        let mut none = |_: &[String]| -> Result<(), String> { panic!("nothing runs") };
        // The same inode, at a size no failed run leaves.
        std::fs::File::options()
            .write(true)
            .open(&swap)
            .unwrap()
            .set_len(8192)
            .unwrap();
        let err = remake_swapfile(&root, "/swap.img", state.path(), &mut none).unwrap_err();
        assert!(err.contains("8192 bytes without a swap header"), "{err}");
        // The same inode by another name.
        std::fs::File::options()
            .write(true)
            .open(&swap)
            .unwrap()
            .set_len(0)
            .unwrap();
        std::fs::hard_link(&swap, tgt.path().join("other.img")).unwrap();
        let err = remake_swapfile(&root, "/other.img", state.path(), &mut none).unwrap_err();
        assert!(err.contains("without a swap header"), "{err}");
        std::fs::remove_file(tgt.path().join("other.img")).unwrap();
        // A new restore's file: another inode (the old one kept alive
        // meanwhile, so the number isn't reused), no header.
        let new = tgt.path().join("swap.new");
        std::fs::write(&new, vec![0u8; 8192]).unwrap();
        std::fs::rename(&swap, tgt.path().join("swap.old")).unwrap();
        std::fs::rename(&new, &swap).unwrap();
        assert_ne!(std::fs::metadata(&swap).unwrap().ino(), old_ino);
        std::fs::File::options()
            .write(true)
            .open(&swap)
            .unwrap()
            .set_len(0)
            .unwrap();
        let err = remake_swapfile(&root, "/swap.img", state.path(), &mut none).unwrap_err();
        assert!(err.contains("0 bytes without a swap header"), "{err}");
        assert_eq!(std::fs::metadata(&swap).unwrap().len(), 0);
        assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 1);
    }

    /// The state is kept on the rescue host, not in the restored system: a
    /// run that fails and one that makes the file leave the swap file's
    /// directory with the same entries and modification time.  Times
    /// before the epoch come back as stat gave them.
    #[test]
    fn swap_state_is_not_in_the_target() {
        let (tgt, _f, _) = swap_target("rewrite-swap-target");
        let state = crate::testutil::TempDir::new("rewrite-swap-target-state");
        let root = tgt.path().to_str().unwrap().to_string();
        let names = || {
            let mut v: Vec<_> = std::fs::read_dir(tgt.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            v.sort();
            v
        };
        let (entries, mtime) = (
            names(),
            std::fs::metadata(tgt.path()).unwrap().modified().unwrap(),
        );
        remake_swapfile(&root, "/swap.img", state.path(), &mut |a: &[String]| {
            if a[0] == "fallocate" {
                Err("fallocate: No space left on device".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(
            (
                names(),
                std::fs::metadata(tgt.path()).unwrap().modified().unwrap()
            ),
            (entries.clone(), mtime)
        );
        remake_swapfile(&root, "/swap.img", state.path(), &mut |_: &[String]| Ok(())).unwrap();
        assert_eq!(
            (
                names(),
                std::fs::metadata(tgt.path()).unwrap().modified().unwrap()
            ),
            (entries, mtime)
        );
        let epoch = std::time::UNIX_EPOCH;
        assert_eq!(
            unix_time((-1, 500_000_000)),
            Some(epoch - std::time::Duration::from_millis(500))
        );
        assert_eq!(
            unix_time((1, 5)),
            Some(epoch + std::time::Duration::new(1, 5))
        );
        assert_eq!(unix_time((0, 1_000_000_000)), None);
        assert_eq!(unix_time((0, -1)), None);
    }

    /// Audit rewrite-2: --reformat cuts a label to the new type's limit
    /// (XFS's 12 bytes), so what names the filesystem by its old label
    /// (fstab's LABEL= or by-label, root=LABEL=) finds nothing at boot.  It
    /// must be refused, rewritten, or fail --check.
    #[test]
    fn audit_rewrite2_a_cut_label_leaves_no_reference_behind() {
        const UUID: &str = "1b64a017-659b-4484-bf36-b97f639c3c35";
        const OLD: &str = "home-partition";
        let mut broken = Vec::new();
        for (mount, spec) in [
            ("/home", "LABEL=home-partition"),
            ("/home", "/dev/disk/by-label/home-partition"),
            ("/", "LABEL=home-partition"),
        ] {
            let root = mount == "/";
            let subvol = if root { "@" } else { "@home" };
            // The labelled btrfs is vda3; below /home, / is ext4 on vda2.
            let ext_root = if root {
                ""
            } else {
                r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/", "type": "ext4", "options": "defaults", "resolves_to": "vda2"},"#
            };
            let layout = crate::json::parse(&format!(
                r#"{{"os": {{"id": "arch"}},
  "storage": {{
    "disks": [{{"name": "vda", "partitions": [
      {{"name": "vda2", "number": 2, "content": {{"type": "ext4", "uuid": "0b0e2c6e-1111-4222-8333-444455556666"}}}},
      {{"name": "vda3", "number": 3, "content": {{"type": "btrfs", "uuid": "{UUID}", "label": "{OLD}"}}}}]}}],
    "btrfs": [{{"uuid": "{UUID}", "devices": ["vda3"], "default_subvolume": {{"id": 5}},
               "subvolumes": [{{"id": 256, "path": "<FS_TREE>/{subvol}"}}]}}],
    "fstab": [{ext_root}
      {{"spec": "{spec}", "file": "{mount}", "type": "btrfs", "options": "subvol=/{subvol},noatime", "resolves_to": "vda3"}}]}},
  "boot": {{"loader": {{"name": "systemd-boot", "firmware": "uefi"}},
           "esps": [{{"mounted_at": "/efi"}}],
           "kernels": {{"installed": [{{"version": "6.18.60-1-lts"}}]}},
           "packages": {{"xfsprogs": "7.2.1-1"}}}}}}"#
            ))
            .unwrap();
            let r = reformat::work_out(&layout, &[(mount.to_string(), "xfs".to_string())]);
            // A refusal would do.
            if !r.problems.is_empty() {
                continue;
            }
            let c = &r.changes[0];
            assert_eq!(c.label.as_deref(), Some("home-partiti"));

            let t = crate::testutil::TempDir::new("audit-rewrite2");
            let target = t.path().to_string_lossy().into_owned();
            let w = |p: &str, s: &str| {
                let f = format!("{target}{p}");
                std::fs::create_dir_all(Path::new(&f).parent().unwrap()).unwrap();
                std::fs::write(f, s).unwrap();
            };
            w(
                "/etc/fstab",
                &format!("{spec} {mount} btrfs subvol=/{subvol},noatime 0 0\n"),
            );
            let mut files = vec!["/etc/fstab"];
            if root {
                w(
                    "/efi/loader/entries/arch.conf",
                    &format!("title Arch\noptions root={spec} rw rootflags=subvol=@\n"),
                );
                files.push("/efi/loader/entries/arch.conf");
            }
            let mut run = Run {
                t: &target,
                log: String::new(),
                errors: vec![],
            };
            run.rewrite(c, &layout, false);
            assert!(run.errors.is_empty(), "{mount} {spec}: {:?}", run.errors);
            // --check's parts that run here (the initramfs's need a chroot).
            run.leftovers(c, &layout);
            run.check_grub_stubs(c, &layout);
            if !run.errors.is_empty() {
                continue;
            }
            for f in files {
                let text = std::fs::read_to_string(format!("{target}{f}")).unwrap();
                for l in text.lines().filter(|l| l.contains(OLD)) {
                    broken.push(format!("--reformat {mount}=xfs, {f}: {l:?}"));
                }
            }
        }
        assert!(
            broken.is_empty(),
            "the new label is home-partiti, and --check passes with these still naming {OLD}:\n{}",
            broken.join("\n")
        );
    }

    /// Audit rewrite-4: Fedora with /boot inside its btrfs / (subvolume
    /// root): kernel-install's BLS entries name the kernel and initramfs
    /// under the subvolume (grub2-mkrelpath's /root/boot/...).  On ext4
    /// they are at /boot/..., so the paths must be rewritten, the entries
    /// made again, --check fail, or --reformat refuse.
    #[test]
    fn audit_rewrite4_bls_paths_leave_the_subvolume() {
        use crate::load::commands::build;
        use crate::load::target::Mapping;
        const UUID: &str = "bc000000-0000-4000-8000-000000000006";
        // fedora44-uefi's dump, without its own /boot.
        let mut layout = crate::json::parse(
            &std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/corpus/fedora44-uefi/src.json"
            ))
            .unwrap(),
        )
        .unwrap();
        layout
            .at_mut(&["storage", "fstab"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .retain(|e| e.get_str("file") != Some("/boot"));
        layout
            .at_mut(&["storage", "disks", "0", "partitions"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .retain(|p| p.get_str("name") != Some("vda2"));

        let r = reformat::work_out(&layout, &[("/".to_string(), "ext4".to_string())]);
        // A refusal would do.
        if !r.problems.is_empty() {
            return;
        }
        let edited = reformat::apply(layout.clone(), &r);
        let args: Vec<String> = ["l.json", "--reformat", "/=ext4"]
            .iter()
            .map(ToString::to_string)
            .collect();
        let crate::load::Parsed::Run(o) = crate::load::parse_args(&args).unwrap() else {
            panic!()
        };
        let m = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        let b = build(
            &crate::load::layout::Layout::from_json(edited).unwrap(),
            &o,
            &m,
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let boot: String = b
            .stage(crate::load::Stage::Boot)
            .iter()
            .map(crate::load::commands::Cmd::shell)
            .collect();
        // Entries made again by the boot stage would do too.
        if boot.contains("kernel-install") {
            return;
        }

        let c = &r.changes[0];
        assert_eq!((c.from.as_str(), c.to.as_str()), ("btrfs", "ext4"));
        let t = crate::testutil::TempDir::new("audit-rewrite4");
        let target = t.path().to_string_lossy().into_owned();
        let w = |p: &str, s: &str| {
            let f = format!("{target}{p}");
            std::fs::create_dir_all(Path::new(&f).parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w(
            "/etc/fstab",
            &format!(
                "UUID={UUID} / btrfs subvol=root,compress=zstd:1 0 0\nUUID=BC00-0001 /boot/efi vfat umask=0077,shortname=winnt 0 2\n"
            ),
        );
        let entry = "/boot/loader/entries/fedora-6.19.0.conf";
        w(
            entry,
            &format!(
                "title Fedora Linux 44\nversion 6.19.0\nlinux /root/boot/vmlinuz-6.19.0\ninitrd /root/boot/initramfs-6.19.0.img\noptions root=UUID={UUID} ro rootflags=subvol=root\n"
            ),
        );
        let mut run = Run {
            t: &target,
            log: String::new(),
            errors: vec![],
        };
        run.rewrite(c, &layout, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        let text = std::fs::read_to_string(format!("{target}{entry}")).unwrap();
        // The entry was visited: its options lost the subvolume.
        assert!(
            text.contains(&format!("\noptions root=UUID={UUID} ro\n")),
            "{text}"
        );
        // --check's parts that run here (the initramfs's need a chroot).
        run.leftovers(c, &layout);
        run.check_grub_stubs(c, &layout);
        if !run.errors.is_empty() {
            return;
        }
        assert!(
            text.contains("\nlinux /boot/vmlinuz-6.19.0\n")
                && text.contains("\ninitrd /boot/initramfs-6.19.0.img\n"),
            "on ext4 these files are under /boot, --check passes and the boot stage makes no entry again:\n{text}\nboot stage:\n{boot}"
        );
    }

    /// Audit r2names-3: nothing that reads fstab or /etc/default/grub wants
    /// UTF-8, so a comment in Latin-1 doesn't stop --reformat's rewrite,
    /// after the files are already restored, and is kept byte for byte.
    #[test]
    fn audit_r2names3_a_latin1_byte_does_not_stop_the_rewrite() {
        let t = crate::testutil::TempDir::new("audit-r2names3");
        let root = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{root}/etc/default")).unwrap();
        let fstab_path = format!("{root}/etc/fstab");
        let grub_path = format!("{root}/etc/default/grub");
        std::fs::write(
            &fstab_path,
            b"# Datenpl\xe4tte\nUUID=1b64 / btrfs subvol=/@,noatime 0 0\n",
        )
        .unwrap();
        std::fs::write(
            &grub_path,
            b"# Men\xfc\nGRUB_CMDLINE_LINUX=\"rootflags=subvol=@ rhgb\"\n",
        )
        .unwrap();
        let c = Change {
            folded: vec![],
            ..change()
        };
        let layout = crate::json::parse(r#"{"boot": {"esps": [{"mounted_at": "/efi"}]}}"#).unwrap();
        let mut run = Run {
            t: &root,
            log: String::new(),
            errors: vec![],
        };
        run.rewrite(&c, &layout, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(
            std::fs::read(&fstab_path).unwrap(),
            b"# Datenpl\xe4tte\nUUID=1b64\t/\txfs\tnoatime\t0\t0\n"
        );
        assert_eq!(
            std::fs::read(&grub_path).unwrap(),
            b"# Men\xfc\nGRUB_CMDLINE_LINUX=\"rhgb\"\n"
        );
    }

    /// Audit r2names-4: a quoted command line followed by a space or a
    /// comment is still edited inside its quotes; what follows the closing
    /// quote stays, and so does the quote.
    #[test]
    #[ignore = "r2names-4: text after a closing quote loses the quote when rewritten"]
    fn audit_r2names4_text_after_the_closing_quote_keeps_the_quote() {
        let c = change();
        assert_eq!(
            [
                default_grub("GRUB_CMDLINE_LINUX=\"rhgb rootflags=subvol=root\" \n", &c),
                default_grub(
                    "GRUB_CMDLINE_LINUX=\"rhgb rootflags=subvol=root\" # btrfs\n",
                    &c
                ),
                default_limine("KERNEL_CMDLINE[default]+=\"rw rootflags=subvol=@\" \n", &c),
            ],
            [
                "GRUB_CMDLINE_LINUX=\"rhgb\" \n",
                "GRUB_CMDLINE_LINUX=\"rhgb\" # btrfs\n",
                "KERNEL_CMDLINE[default]+=\"rw\" \n",
            ]
        );
    }

    /// --reformat cut the label: what names it by the old one names it by
    /// its UUID; a spec by the UUID, another label, PARTLABEL= or a label
    /// --reformat kept whole stays as it was (audit rewrite-2).
    #[test]
    fn a_cut_label_is_named_by_uuid() {
        const U: &str = "1b64a017-659b-4484-bf36-b97f639c3c35";
        let by_uuid = format!("UUID={U}");
        let cut = Change {
            mount: "/data".into(),
            folded: vec![],
            label: Some("home part".into()),
            label_was: Some("home part data".into()),
            ..change()
        };
        for (spec, want) in [
            ("LABEL=home\\040part\\040data", by_uuid.as_str()),
            (
                "/dev/disk/by-label/home\\x20part\\x20data",
                by_uuid.as_str(),
            ),
            (
                "/dev/disk/by-label/home\\040part\\040data",
                by_uuid.as_str(),
            ),
            ("LABEL=home\\040part", "LABEL=home\\040part"),
            (
                "PARTLABEL=home\\040part\\040data",
                "PARTLABEL=home\\040part\\040data",
            ),
            (by_uuid.as_str(), by_uuid.as_str()),
        ] {
            let out = fstab(&format!("{spec} /data btrfs subvol=@data 0 0\n"), &cut).unwrap();
            assert_eq!(
                out,
                format!("{want}\t/data\txfs\tnoatime\t0\t0\n"),
                "{spec}"
            );
            // Run again: as it is.
            assert_eq!(fstab(&out, &cut).unwrap(), out, "{spec}");
        }
        // A label kept whole (it fits) stays LABEL=.
        let whole = Change {
            label: Some("shortdata".into()),
            label_was: None,
            ..cut.clone()
        };
        assert_eq!(
            fstab("LABEL=shortdata /data btrfs subvol=@data 0 0\n", &whole).unwrap(),
            "LABEL=shortdata\t/data\txfs\tnoatime\t0\t0\n"
        );
        // root= on a command line, quoted or by-label; root=PARTLABEL=,
        // another label and a label kept whole stay.
        let root = Change {
            mount: "/".into(),
            label: Some("home-partiti".into()),
            label_was: Some("home-partition-data".into()),
            ..cut.clone()
        };
        assert_eq!(
            cmdline("rw root=LABEL=\"home-partition-data\" quiet", &root),
            format!("rw root=UUID={U} quiet")
        );
        assert_eq!(
            cmdline("root=/dev/disk/by-label/home-partition-data rw", &root),
            format!("root=UUID={U} rw")
        );
        for l in [
            "root=PARTLABEL=home-partition-data rw",
            "root=LABEL=home-partiti rw",
            "rw resume=LABEL=home-partition-data",
        ] {
            assert_eq!(cmdline(l, &root), l);
        }
        let kept = Change {
            label_was: None,
            ..root.clone()
        };
        assert_eq!(
            cmdline("rw root=LABEL=home-partition-data", &kept),
            "rw root=LABEL=home-partition-data"
        );
        // A mount unit's What=.
        let unit = "[Mount]\nWhat=/dev/disk/by-label/home\\x20part\\x20data\nWhere=/data\nType=btrfs\nOptions=subvol=@data,noatime\n";
        assert_eq!(
            mount_unit(unit, &cut),
            format!(
                "[Mount]\nWhat=/dev/disk/by-uuid/{U}\nWhere=/data\nType=xfs\nOptions=noatime\n"
            )
        );
        assert_eq!(
            mount_unit(unit, &whole),
            "[Mount]\nWhat=/dev/disk/by-label/home\\x20part\\x20data\nWhere=/data\nType=xfs\nOptions=noatime\n"
        );
        // Anything else still naming it is listed as left over, not an error.
        let t = crate::testutil::TempDir::new("cut-label");
        let target = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{target}/etc")).unwrap();
        std::fs::write(
            format!("{target}/etc/data.rc"),
            "# mount LABEL=home\\040part\\040data /data\nmount LABEL=home\\040part\\040data /data\nmount PARTLABEL=home\\040part\\040data /p\nmount -o x,root=/dev/disk/by-label/home\\x20part\\x20data /q\n",
        )
        .unwrap();
        let layout = crate::json::parse("{}").unwrap();
        let mut run = run_at(&target);
        run.leftovers(&cut, &layout);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(
            run.log.matches("left over: /etc/data.rc:").count(),
            2,
            "{}",
            run.log
        );
        assert!(
            run.log.contains("left over: /etc/data.rc:2: names the label \"home part data\", which --reformat cut to \"home part\""),
            "{}",
            run.log
        );
        assert!(
            run.log.contains("left over: /etc/data.rc:4: "),
            "{}",
            run.log
        );
    }

    /// udev's by-label names.
    #[test]
    fn udev_escapes_a_label() {
        assert_eq!(udev_escape("home-partition_1.x"), "home-partition_1.x");
        assert_eq!(udev_escape("My Data/2"), "My\\x20Data\\x2f2");
        assert_eq!(udev_escape("Datenplätte"), "Datenplätte");
    }

    /// Only the paths of `linux`, `initrd` and `devicetree` lines, and of
    /// those only what MAP changes; the spacing and anything else stay.
    #[test]
    fn bls_paths_through_the_map() {
        let map = |p: &str| p.strip_prefix("/root/boot/").map(|r| format!("/boot/{r}"));
        let entry = "title Fedora\nversion 6.19\nlinux /root/boot/vmlinuz-6.19\ninitrd\t/root/boot/initramfs-6.19.img  $tuned_initrd\ndevicetree /root/boot/dtb\nlinux16 /root/boot/x\noptions root=UUID=x linux /root/boot/y\n  linux /root/boot/indented\r\nlinux /boot/vmlinuz-old";
        assert_eq!(
            bls_paths(entry, map),
            "title Fedora\nversion 6.19\nlinux /boot/vmlinuz-6.19\ninitrd\t/boot/initramfs-6.19.img  $tuned_initrd\ndevicetree /boot/dtb\nlinux16 /root/boot/x\noptions root=UUID=x linux /root/boot/y\n  linux /boot/indented\r\nlinux /boot/vmlinuz-old"
        );
    }

    /// Fedora's BLS entries on its btrfs /, and systemd-boot's on the ESP:
    /// only the first are the reformatted filesystem's, and --check fails
    /// one left inside the subvolume (audit rewrite-4).
    #[test]
    fn bls_entries_on_the_btrfs_only() {
        const U: &str = "bc000000-0000-4000-8000-000000000006";
        let layout = crate::json::parse(&format!(
            r#"{{"storage": {{
    "disks": [{{"name": "vda", "partitions": [
      {{"name": "vda1", "number": 1, "content": {{"type": "vfat", "uuid": "BC00-0001"}}}},
      {{"name": "vda3", "number": 3, "content": {{"type": "btrfs", "uuid": "{U}"}}}}]}}],
    "btrfs": [{{"uuid": "{U}", "devices": ["vda3"], "default_subvolume": {{"id": 5}},
               "subvolumes": [{{"id": 256, "path": "<FS_TREE>/root"}}, {{"id": 257, "path": "<FS_TREE>/home"}}]}}],
    "fstab": [{{"spec": "UUID={U}", "file": "/", "type": "btrfs", "options": "subvol=root", "resolves_to": "vda3"}},
              {{"spec": "UUID={U}", "file": "/home", "type": "btrfs", "options": "subvol=home", "resolves_to": "vda3"}},
              {{"spec": "UUID=BC00-0001", "file": "/boot/efi", "type": "vfat", "options": "umask=0077", "resolves_to": "vda1"}}]}},
  "boot": {{"esps": [{{"mounted_at": "/boot/efi"}}]}}}}"#
        ))
        .unwrap();
        let c = Change {
            uuid: U.into(),
            src: "vda3".into(),
            to: "ext4".into(),
            folded: vec!["/home".into()],
            options: "defaults".into(),
            passno: 1,
            ..change()
        };
        let t = crate::testutil::TempDir::new("bls-on-btrfs");
        let target = t.path().to_string_lossy().into_owned();
        let w = |p: &str, s: &str| {
            let f = format!("{target}{p}");
            std::fs::create_dir_all(Path::new(&f).parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        let on_root = "linux /root/boot/vmlinuz-6.19\ninitrd /root/boot/initramfs-6.19.img\noptions root=UUID=x ro rootflags=subvol=root\n";
        // On the ESP: a path that happens to look like the subvolume's.
        let on_esp = "linux /root/vmlinuz\noptions root=UUID=x ro\n";
        w("/boot/loader/entries/f.conf", on_root);
        w("/boot/efi/loader/entries/e.conf", on_esp);
        let mut run = run_at(&target);
        run.check_bls_paths(&c, &layout);
        assert_eq!(run.errors.len(), 1, "{:?}", run.errors);
        assert!(
            run.errors[0].starts_with("/boot/loader/entries/f.conf: a boot entry still reads from inside the old btrfs's subvolumes: linux /root/boot/vmlinuz-6.19; initrd /root/boot/initramfs-6.19.img"),
            "{:?}",
            run.errors
        );
        let mut run = run_at(&target);
        w(
            "/etc/fstab",
            &format!("UUID={U} / btrfs subvol=root 0 0\nUUID={U} /home btrfs subvol=home 0 0\n"),
        );
        run.rewrite(&c, &layout, false);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        assert_eq!(
            std::fs::read_to_string(format!("{target}/boot/loader/entries/f.conf")).unwrap(),
            "linux /boot/vmlinuz-6.19\ninitrd /boot/initramfs-6.19.img\noptions root=UUID=x ro\n"
        );
        assert_eq!(
            std::fs::read_to_string(format!("{target}/boot/efi/loader/entries/e.conf")).unwrap(),
            on_esp
        );
        run.check_bls_paths(&c, &layout);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        // From ext4 (no subvolumes): nothing to take out.
        let from_ext4 = Change {
            from: "ext4".into(),
            to: "xfs".into(),
            ..c.clone()
        };
        w("/boot/loader/entries/f.conf", on_root);
        let mut run = run_at(&target);
        run.check_bls_paths(&from_ext4, &layout);
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        // A title in Latin-1 (not UTF-8): --check reads the entry still,
        // and fails it (audit r2names-3, nit 9).
        let latin = format!("{target}/boot/loader/entries/l.conf");
        std::fs::write(
            &latin,
            b"title Fedora \xe4\nlinux /root/boot/vmlinuz-6.19\noptions root=UUID=x ro\n",
        )
        .unwrap();
        std::fs::remove_file(format!("{target}/boot/loader/entries/f.conf")).unwrap();
        let mut run = run_at(&target);
        run.check_bls_paths(&c, &layout);
        assert_eq!(run.errors.len(), 1, "{:?}", run.errors);
        assert!(
            run.errors[0].starts_with("/boot/loader/entries/l.conf: a boot entry still reads from inside the old btrfs's subvolumes: linux /root/boot/vmlinuz-6.19"),
            "{:?}",
            run.errors
        );
        // A run of such bytes (cp1252's "â€", e2 80, the start of one
        // character to UTF-8) is shown as the log shows it, one U+FFFD a
        // byte, not one for the run.
        std::fs::write(&latin, b"title x\nlinux /root/boot/vmlinuz-\xe2\x80x\n").unwrap();
        let mut run = run_at(&target);
        run.check_bls_paths(&c, &layout);
        assert!(
            run.errors.len() == 1
                && run.errors[0].ends_with(": linux /root/boot/vmlinuz-\u{fffd}\u{fffd}x"),
            "{:?}",
            run.errors
        );
    }

    /// --check's reads show a file as the log does (`Raw::shown` of
    /// `Raw::decode`'s text): one U+FFFD for each byte that isn't UTF-8.
    #[test]
    fn checks_read_bytes_as_the_log_shows_them() {
        let samples: [&[u8]; 6] = [
            b"\xe2\x80x",
            b"\xf0\x90\x80",
            b"title Fedora \xe4\n",
            b"\xc3\xa4 \xff\xfe \xed\xa0\x80",
            b"plain",
            b"",
        ];
        for b in samples {
            let r = Raw::decode(b.to_vec()).unwrap();
            assert_eq!(Raw::lossy(b), r.shown(&r.text), "{b:?}");
        }
        assert_eq!(Raw::lossy(b"\xe2\x80x"), "\u{fffd}\u{fffd}x");
        assert_eq!(Raw::lossy(b"\xf0\x90\x80"), "\u{fffd}".repeat(3));
        assert_eq!(String::from_utf8_lossy(b"\xf0\x90\x80"), "\u{fffd}");
    }

    /// A file that isn't UTF-8 comes back byte for byte but for the edit;
    /// GRUB's environment block keeps its size; a UTF-8 file with one of
    /// the stand-in characters is edited as before (audit r2names-3).
    #[test]
    fn bytes_that_arent_utf8_are_kept() {
        let raw = b"# Datenpl\xe4tte \xff\xfe\nUUID=1b64 / btrfs subvol=/@ 0 0\n".to_vec();
        let r = Raw::decode(raw.clone()).unwrap();
        assert!(r.mapped && r.len == raw.len());
        assert_eq!(r.text.split_whitespace().count(), 9);
        assert_eq!(r.encode(&r.text), raw);
        assert_eq!(
            r.shown(&r.text),
            "# Datenpl\u{fffd}tte \u{fffd}\u{fffd}\nUUID=1b64 / btrfs subvol=/@ 0 0\n"
        );
        // UTF-8 as it is, stand-in characters and all.
        let utf8 = "# \u{10ff9e}\n".as_bytes().to_vec();
        let r = Raw::decode(utf8.clone()).unwrap();
        assert!(!r.mapped);
        assert_eq!(r.encode(&r.text), utf8);
        // Not UTF-8 and one of them: refused, not guessed.
        let mut both = utf8;
        both.push(0xe4);
        assert!(Raw::decode(both).is_err());

        let t = crate::testutil::TempDir::new("raw-bytes");
        let target = t.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(format!("{target}/boot/grub")).unwrap();
        let mut env = b"# GRUB Environment Block\nsaved_entry=Men\xfc\nkernelopts=root=UUID=1b64 rootflags=subvol=@ rw\n".to_vec();
        env.resize(1024, b'#');
        let at = format!("{target}/boot/grub/grubenv");
        std::fs::write(&at, &env).unwrap();
        let c = Change {
            folded: vec![],
            ..change()
        };
        let mut run = run_at(&target);
        assert!(run.edit_sized(Path::new(&at), |t| grubenv(t, &c)));
        assert!(run.errors.is_empty(), "{:?}", run.errors);
        let got = std::fs::read(&at).unwrap();
        assert_eq!(got.len(), 1024);
        assert!(got.starts_with(
            b"# GRUB Environment Block\nsaved_entry=Men\xfc\nkernelopts=root=UUID=1b64 rw\n#"
        ));
        assert!(
            run.log.contains("    + kernelopts=root=UUID=1b64 rw\n"),
            "{}",
            run.log
        );
        // An edit that drops a stand-in would change the block's size: stopped.
        std::fs::write(&at, &env).unwrap();
        let mut run = run_at(&target);
        assert!(!run.edit_sized(Path::new(&at), |t| grubenv(
            &t.replace("Men\u{10fffc}", "Men"),
            &c
        )));
        assert_eq!(run.errors.len(), 1, "{:?}", run.errors);
        assert_eq!(std::fs::read(&at).unwrap(), env);
    }

    /// A folder that can't be read (here its link leads to itself, which root
    /// can't read either) is an error, once, and the rest of the rewrite goes
    /// on; one that isn't there, or is no folder, is empty.  The command's
    /// exit goes by it.
    #[test]
    fn an_unread_folder_fails_the_rewrite() {
        const U: &str = "bc000000-0000-4000-8000-000000000006";
        let layout = format!(
            r#"{{"os": {{"id": "anduinos"}},
  "boot": {{"esps": [{{"device": "vda2", "mounted_at": "/boot/efi"}}], "kernels": {{"installed": [{{"version": "7.0.0-43-generic"}}]}}, "packages": {{"e2fsprogs": "1.47.2-3"}}}},
  "storage": {{"disks": [{{"name": "vda", "partitions": [{{"name": "vda2", "content": {{"type": "vfat", "uuid": "34CD-367E"}}}}, {{"name": "vda4", "content": {{"type": "btrfs", "uuid": "{U}"}}}}]}}],
    "btrfs": [{{"uuid": "{U}", "devices": ["vda4"], "default_subvolume": {{"id": 5}}, "subvolumes": [{{"id": 256, "path": "<FS_TREE>/@root"}}]}}],
    "fstab": [{{"file": "/", "type": "btrfs", "options": "subvol=@root", "resolves_to": "vda4"}},
              {{"file": "/boot/efi", "type": "vfat", "options": "defaults", "resolves_to": "vda2"}}]}}}}"#
        );
        let t = crate::testutil::TempDir::new("rewrite-unread");
        let target = format!("{}/target", t.path().display());
        let w = |p: &str, s: &str| {
            let f = format!("{target}{p}");
            std::fs::create_dir_all(Path::new(&f).parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        let l = format!("{}/l.json", t.path().display());
        std::fs::write(&l, &layout).unwrap();
        let old = format!("options root=UUID={U} rw rootflags=subvol=@root\n");
        let set_up = || {
            w(
                "/etc/fstab",
                &format!("UUID={U} / btrfs subvol=@root 0 0\n"),
            );
            w("/boot/efi/loader/entries/e.conf", &old);
        };
        set_up();
        w("/etc/cmdline.d", "no folder");
        let args = [l.as_str(), &target, "--reformat", "/=ext4"].map(str::to_string);
        assert_eq!(main(&args), 0);

        set_up();
        let entries = format!("{target}/boot/loader/entries");
        std::fs::create_dir_all(format!("{target}/boot/loader")).unwrap();
        std::os::unix::fs::symlink("entries", &entries).unwrap();
        assert_eq!(main(&args), 1);

        set_up();
        let v = crate::json::parse(&layout).unwrap();
        let r = reformat::work_out(&v, &[("/".to_string(), "ext4".to_string())]);
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let mut run = run_at(&target);
        run.rewrite(&r.changes[0], &v, false);
        assert_eq!(run.errors.len(), 1, "{:?}", run.errors);
        assert!(
            run.errors[0].starts_with(&format!("{entries}: can't read all of this folder")),
            "{:?}",
            run.errors
        );
        let read = |p: &str| std::fs::read_to_string(format!("{target}{p}")).unwrap();
        assert!(
            read("/etc/fstab").contains("ext4"),
            "{}",
            read("/etc/fstab")
        );
        assert_eq!(
            read("/boot/efi/loader/entries/e.conf"),
            format!("options root=UUID={U} rw\n")
        );
    }

    /// The search for leftovers says which folder it couldn't look into.
    #[test]
    fn leftovers_name_an_unread_folder() {
        use std::os::unix::fs::PermissionsExt;
        if crate::sys::euid() == 0 {
            return; // Root reads it all the same.
        }
        let t = crate::testutil::TempDir::new("rewrite-unread-etc");
        let target = t.path().to_string_lossy().into_owned();
        let dir = format!("{target}/etc/closed");
        std::fs::create_dir_all(&dir).unwrap();
        let mode = |m| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o000);
        let mut run = run_at(&target);
        run.leftovers(&change(), &Value::Obj(Vec::new()));
        mode(0o700);
        assert_eq!(run.errors.len(), 1, "{:?}", run.errors);
        assert!(
            run.errors[0].starts_with(&format!("{dir}: ")),
            "{:?}",
            run.errors
        );
    }

    /// One entry that can't be read: the others count, and it is said.
    #[test]
    fn an_unread_entry_is_said() {
        let of = |v: Vec<std::io::Result<PathBuf>>| listed(Path::new("/x"), Ok(v.into_iter()));
        let (b, a) = (PathBuf::from("/x/b"), PathBuf::from("/x/a"));
        let bad = Err(std::io::Error::other("Input/output error"));
        let (v, unread) = of(vec![Ok(b.clone()), bad, Ok(a.clone())]);
        assert_eq!(v, [a.clone(), b]);
        let unread = unread.unwrap();
        assert!(
            unread.starts_with("/x: ") && unread.ends_with(": Input/output error"),
            "{unread}"
        );
        assert_eq!(of(vec![Ok(a.clone())]), (vec![a], None));
    }
}
