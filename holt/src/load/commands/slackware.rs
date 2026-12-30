//! Slackware: its initrd, and the device names its files hold.

use super::Builder;
use super::cmd::Cmd;
use super::names::{part_path, s};
use crate::json::Value;
use crate::load::{RUN_DIR, shell_quote};

/// A plain kernel device path (/dev/vda2, /dev/nvme0n1p2, /dev/md0): what
/// Slackware's lilo.conf, elilo.conf and fstab name, and what changes with
/// the hardware.  Not /dev/mapper/, /dev/disk/by-*/ or /dev/VG/LV.
pub(super) fn kernel_dev_path(p: &str) -> bool {
    let p = md_name(p);
    p.strip_prefix("/dev/")
        .is_some_and(|t| !t.is_empty() && !t.contains('/'))
}

/// /dev/md/N as /dev/mdN: the same array, by mdadm's name or the
/// kernel's (load assembles it as /dev/md/N; it boots as /dev/mdN).
pub(super) fn md_name(p: &str) -> String {
    match p.strip_prefix("/dev/md/") {
        Some(n) if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => format!("/dev/md{n}"),
        _ => p.to_string(),
    }
}

/// A whole disk's kernel name as its driver class, its place among that
/// class's disks (0 for the first) and the rest of the name: vda is
/// ("vd", 0, ""), sdab ("sd", 27, ""), nvme1n1 ("nvme", 1, "n1"; the
/// place is the controller's), mmcblk0 ("mmcblk", 0, "").  None for a
/// name the kernel doesn't hand out by place (md0, dm-0, loop0).
pub(super) fn disk_class(name: &str) -> Option<(&'static str, u32, String)> {
    if let Some(rest) = name.strip_prefix("nvme") {
        let (c, ns) = rest.split_once('n')?;
        let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        if !digits(c) || !digits(ns) {
            return None;
        }
        return Some(("nvme", c.parse().ok()?, format!("n{ns}")));
    }
    if let Some(n) = name.strip_prefix("mmcblk") {
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return Some(("mmcblk", n.parse().ok()?, String::new()));
    }
    for class in ["xvd", "vd", "sd", "hd"] {
        if let Some(l) = name
            .strip_prefix(class)
            .filter(|l| !l.is_empty() && l.len() <= 4 && l.bytes().all(|b| b.is_ascii_lowercase()))
        {
            // The kernel's letters count a, ..., z, aa, ...: base 26 with
            // no zero digit.
            let place = l
                .bytes()
                .fold(0u32, |n, b| n * 26 + u32::from(b - b'a') + 1)
                - 1;
            return Some((class, place, String::new()));
        }
    }
    None
}

/// `disk_class`'s inverse: the kernel's name for the disk of CLASS at PLACE.
pub(super) fn class_disk(class: &str, place: u32, rest: &str) -> String {
    match class {
        "nvme" | "mmcblk" => format!("{class}{place}{rest}"),
        _ => {
            let (mut n, mut l) = (place + 1, Vec::new());
            while n > 0 {
                l.push(b'a' + ((n - 1) % 26) as u8);
                n = (n - 1) / 26;
            }
            l.reverse();
            format!("{class}{}{rest}", String::from_utf8_lossy(&l))
        }
    }
}

/// "first", "second", ... for a place among a class's disks (0 the first).
fn place_word(place: u32) -> String {
    const W: [&str; 8] = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth",
    ];
    W.get(place as usize)
        .map_or_else(|| format!("{}th", place + 1), ToString::to_string)
}

/// Whether the kernel names a class's disks by where they are attached
/// rather than by the order it finds them: mmcblk by its host
/// controller's index (`mmc_block` takes host->index, set by the device
/// tree's or ACPI's aliases), xvd by the vdev the Xen domain's config
/// gives it, hd by its IDE channel and position.  Taking another disk out
/// renames none of them.  vd, sd and nvme are numbered as found, the
/// first free number first.
fn fixed_class(class: &str) -> bool {
    matches!(class, "mmcblk" | "xvd" | "hd")
}

/// The name target disk TARGET will have when the restored machine boots,
/// of TARGETS (every target disk of the plan, the machine's disks then):
/// its own driver class, at its place among the targets of that class, in
/// the kernel's order.  The rescue's own disk and any other disk that
/// isn't a target are left out, as gone by then.  A `fixed_class` disk keeps
/// the name it has here.  None when the name isn't one `disk_class` knows.
pub(super) fn boot_name_of(target: &str, targets: &[&str]) -> Option<String> {
    let (class, place, rest) = disk_class(target)?;
    if fixed_class(class) {
        return Some(target.to_string());
    }
    let mut before: Vec<u32> = targets
        .iter()
        .filter_map(|t| disk_class(t))
        .filter(|(c, p, _)| *c == class && *p < place)
        .map(|(_, p, _)| p)
        .collect();
    before.sort_unstable();
    before.dedup();
    Some(class_disk(class, before.len() as u32, &rest))
}

/// Shell for `mkinitrd_wrap`: `w DIR` says which directory DIR is, in one
/// line that is the same after its file system is mounted again: its inode
/// and birth time (in seconds since 1970, whatever the time zone), or its
/// device and inode where `stat` has no birth time (0, or no number: busybox).
/// Empty where there is none.
pub(super) const WHICH_DIR: &str = "w() { i=$(stat -c '%i %W' \"$1\" 2>/dev/null); case ${i#* } in '' | 0 | *[!0-9]*) i=$(stat -c '%d %i' \"$1\" 2>/dev/null) ;; esac; printf '%s\\n' \"$i\"; }; ";

/// `geninitrd_steps`' result: (image, the commands remaking it) for each
/// image remade, and notes on those that stay as restored.
type GeninitrdSteps = (Vec<(String, Vec<Cmd>)>, Vec<String>);

impl Builder<'_> {
    /// The name the rescue has for the target of source device P (a kernel
    /// name, /dev/md/N as /dev/mdN) when it isn't P: what a tool run here in
    /// the rescue (lilo, `mkinitrd_command_generator.sh`) must open for the
    /// device the restored system calls P at boot.
    pub(super) fn rescue_name(&self, p: &str) -> Option<String> {
        let src = self
            .names
            .src_of_path(&md_name(p))
            .or_else(|| self.names.src_of_path(p))?;
        self.names.dev(&src).filter(|t| md_name(t) != md_name(p))
    }

    /// Every disk's and partition's name and major:minor in the dump
    /// (storage.disks' devno), those with a devno that reads.
    pub(super) fn dump_devnos(&self) -> Vec<(String, (u64, u64))> {
        self.layout
            .arr(&["storage", "disks"])
            .iter()
            .flat_map(|d| {
                std::iter::once(d).chain(
                    d.get("partitions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                )
            })
            .filter_map(|d| {
                let devno = s(d, "devno")?;
                let (ma, mi) = devno.split_once(':')?;
                Some((s(d, "name")?, (ma.parse().ok()?, mi.parse().ok()?)))
            })
            .collect()
    }

    /// Whether source device P (a kernel name) is the name its target has
    /// when the restored machine boots (`slackware_device_names`' rule: the
    /// same class, in the same place among the target's disks of that
    /// class; a device on no such disk by its name here).
    fn boot_name_holds(&self, p: &str) -> bool {
        let src = self
            .names
            .src_of_path(&md_name(p))
            .or_else(|| self.names.src_of_path(p));
        let Some(here) = src.as_deref().and_then(|x| self.names.dev(x)) else {
            return false;
        };
        let targets: Vec<&str> = self
            .names
            .mapping
            .pairs
            .iter()
            .map(|(_, t)| t.as_str())
            .collect();
        let disk = src.as_deref().and_then(|x| {
            self.layout
                .disks
                .iter()
                .find(|d| d.name == x || d.parts.iter().any(|q| q.name == x))
        });
        let boot = disk.and_then(|d| {
            let t = self.names.mapping.target_of(&d.name)?;
            disk_class(&d.name)?;
            disk_class(t)?;
            boot_name_of(t, &targets).map(|b| (b, d.name.clone()))
        });
        match boot {
            Some((b, d)) => b == d,
            None => md_name(&here) == md_name(p),
        }
    }

    /// The source's / when --reformat makes it again: (its old type, its
    /// new type), from the edited layout (fstab's / and the device it
    /// resolves to, whose content `reformat::apply` marked).
    fn root_reformat(&self) -> Option<(String, String)> {
        if !self.opts.reformats.iter().any(|(m, _)| m == "/") {
            return None;
        }
        let e = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .find(|e| s(e, "file").as_deref() == Some("/"))?;
        let d = crate::load::layout::find_device(&self.layout.v, &s(e, "resolves_to")?)?;
        let from = d
            .at(&["content", "reformatted_from"])
            .and_then(Value::as_str)?;
        let to = d.at(&["content", "type"]).and_then(Value::as_str)?;
        Some((from.to_string(), to.to_string()))
    }

    /// Slackware's mkinitrd step, as the dump read it
    /// (boot.initramfs.mkinitrd): the source's own command
    /// (/boot/initrd-tree/command_line) with -k for its kernels, else
    /// `mkinitrd -F` from /etc/mkinitrd.conf; Err with why neither can run.
    fn mkinitrd_cmd(&self, t: &str) -> Result<Cmd, String> {
        let m = self
            .layout
            .v
            .at(&["boot", "initramfs", "mkinitrd"])
            .cloned()
            .unwrap_or(Value::Null);
        let kernels: Vec<String> = m
            .get("kernels")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect();
        let output = s(&m, "output").unwrap_or_else(|| crate::boot::MKINITRD_OUTPUT.into());
        if kernels.is_empty() {
            return Err(format!(
                "no kernel in /lib/modules to make it for, so the restored {output} stays"
            ));
        }
        let k = kernels.join(", ");
        let mut argv = vec!["chroot".to_string(), t.to_string()];
        let root = self.root_reformat();
        if let Some(r) = s(&m, "command_line").and_then(|c| {
            crate::boot::mkinitrd_replay(
                &c,
                &kernels,
                &output,
                root.as_ref().map(|(f, t)| (f.as_str(), t.as_str())),
            )
        }) {
            argv.extend(r);
            let fs = root
                .map(|(f, t)| {
                    format!(", with --reformat's / as {t}: -f {t}, and {t} for {f} in -m")
                })
                .unwrap_or_default();
            return Ok(Cmd {
                argv,
                ..Cmd::default()
            }
            .why(format!(
                "the initrd, by the source's own mkinitrd command ({}), for kernel {k}{fs}",
                crate::boot::MKINITRD_COMMAND_LINE
            )));
        }
        if s(&m, "conf").is_some() {
            argv.extend([
                "mkinitrd".to_string(),
                "-F".into(),
                "-k".into(),
                kernels.join(":"),
            ]);
            return Ok(Cmd {
                argv,
                ..Cmd::default()
            }
            .why(format!(
                "the initrd, as {} says (mkinitrd -F), for kernel {k}",
                crate::boot::MKINITRD_CONF
            )));
        }
        Err(format!(
            "mkinitrd's command can't be found (no {} or {}), so the restored {output} stays",
            crate::boot::MKINITRD_COMMAND_LINE,
            crate::boot::MKINITRD_CONF
        ))
    }

    /// -current's geninitrd step, as the dump read it
    /// (boot.initramfs.geninitrd): each image geninitrd made
    /// (/boot/initrd-VERSION.img, for a kernel /boot and /lib/modules still
    /// have) made again by what its setup.01.mkinitrd runs for that kernel,
    /// in the chroot: `mkinitrd -F /etc/mkinitrd.conf -k V -o IMAGE` with a
    /// mkinitrd.conf, else `mkinitrd_command_generator.sh`'s command for this
    /// machine's root and storage drivers, with setup.01.mkinitrd's `-L -R
    /// -o IMAGE`, run.  Only that: not geninitrd itself, whose pre- and
    /// post-install scripts (DKMS builds, lilo), orphan removal and
    /// update-grub aren't the restore's.  The links to the images
    /// (initrd-generic.img, initrd.gz) came back with /boot and still point
    /// at them.  After each, /boot/initrd-tree (which mkinitrd builds) is
    /// removed as setup.01.mkinitrd removes it, when `AUTO_REMOVE_INITRD_TREE`
    /// is true (its default) and the source had none.  Ok((image, commands)
    /// for each remade, notes on the images that stay), or Err(why) when
    /// every restored image stays.
    fn geninitrd_steps(&self, t: &str) -> Result<GeninitrdSteps, String> {
        let g = self
            .layout
            .v
            .at(&["boot", "initramfs", "geninitrd"])
            .cloned()
            .unwrap_or(Value::Null);
        let runs = s(&g, "runs").unwrap_or_default();
        let setup = crate::boot::GENINITRD_SETUP;
        match runs.as_str() {
            "mkinitrd" | "mkinitrd_command_generator.sh" => {}
            "override" => {
                return Err(format!(
                    "geninitrd runs GENINITRD_OVERRIDE_SCRIPT={} in place of {setup}, which bko-holt load doesn't run, so the restored initrd images stay",
                    s(&g, "override_script").unwrap_or_default()
                ));
            }
            other => {
                return Err(format!(
                    "geninitrd's GENERATOR={} ({setup} runs {other}) isn't one bko-holt load runs (only mkinitrd), so the restored initrd images stay",
                    s(&g, "generator").unwrap_or_default()
                ));
            }
        }
        // A dump before these were read: setup.01.mkinitrd's default, and
        // no tree on the source (geninitrd's default leaves none).
        let remove_tree = g.get("auto_remove_initrd_tree").and_then(Value::as_bool) != Some(false)
            && g.get("initrd_tree").and_then(Value::as_bool) != Some(true);
        // The command generator takes / from fstab (the source's name, the
        // one it has at boot) and probes that device here in the rescue
        // (blkid for -f, lvdisplay and cryptsetup for -L and -C), where it
        // may be another disk's (the rescue's own): when the rescue names
        // the target's root otherwise, the generator is given it
        // (--rootdev), and its command mkinitrd's -r given back as fstab's,
        // or it fails.
        let fstab_root = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .find(|e| s(e, "file").as_deref() == Some("/"))
            .and_then(|e| s(e, "spec"));
        let probe = fstab_root
            .filter(|r| runs != "mkinitrd" && kernel_dev_path(r))
            .and_then(|r| self.rescue_name(&r).map(|h| (r, h)));
        let plain = |d: &str| {
            d.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
        };
        if let Some((r, h)) = probe.as_ref().filter(|(r, h)| !plain(r) || !plain(h)) {
            return Err(format!(
                "fstab's / is {r}, which the rescue names {h}, a name bko-holt doesn't pass to {} and back (letters, digits, /, _ and - only), so the restored initrd images stay",
                crate::boot::MKINITRD_GENERATOR
            ));
        }
        let mut steps = Vec::new();
        let mut notes = Vec::new();
        for img in g
            .get("images")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(file), Some(v)) = (s(img, "file"), s(img, "version")) else {
                continue;
            };
            if !crate::boot::kernel_version_word(&v) || file != format!("/boot/initrd-{v}.img") {
                notes.push(format!("{file} isn't named as geninitrd names its images (/boot/initrd-VERSION.img), so it stays as restored"));
                continue;
            }
            if s(img, "kernel").is_none() {
                notes.push(format!("{file} is for kernel {v}, which has no /boot/vmlinuz-{v}, so it stays as restored"));
                continue;
            }
            if img.get("modules_installed").and_then(Value::as_bool) != Some(true) {
                notes.push(format!("{file} is for kernel {v}, which has no /lib/modules/{v}, so it stays as restored"));
                continue;
            }
            let cmd = if runs == "mkinitrd" {
                Cmd::new(&["chroot", t, "/sbin/mkinitrd", "-F", crate::boot::MKINITRD_CONF, "-k", &v, "-o", &file])
                    .why(format!("the initrd for kernel {v}, as geninitrd makes it ({setup}: GENERATOR=mkinitrd with {})", crate::boot::MKINITRD_CONF))
            } else {
                let generator = crate::boot::MKINITRD_GENERATOR;
                // `file` is /boot/initrd-V.img with V a kernel_version_word: no
                // quote or $ to escape.
                let (line, probed) = match &probe {
                    None => (
                        format!(
                            "set -o pipefail; {generator} -k {v} -a \"-L -R -o {file}\" | bash"
                        ),
                        String::new(),
                    ),
                    Some((r, h)) => (
                        format!(
                            "set -o pipefail; c=$({generator} -k {v} --rootdev {h} -a \"-L -R -o {file}\") || exit; grep -Eq -- ' -r {h}( |$)' <<<\"$c\" || {{ echo '{generator} printed no mkinitrd -r {h}' >&2; exit 1; }}; sed -E 's# -r {h}( |$)# -r {r}\\1#' <<<\"$c\" | bash"
                        ),
                        format!(
                            "; given --rootdev {h}, the target's / as the rescue names it, so it probes that device and not what {r} is here, and mkinitrd's -r given back as {r}, the name fstab and the restored kernel have"
                        ),
                    ),
                };
                Cmd::new(&["chroot", t, "/bin/bash", "-c", &line]).why(format!(
                    "the initrd for kernel {v}, as geninitrd makes it ({setup}: the mkinitrd command {generator} prints for this machine's root and storage drivers, with -L -R -o {file}, run{probed})"
                ))
            };
            let mut cmds = vec![cmd];
            if remove_tree {
                let tree = crate::boot::INITRD_TREE;
                cmds.push(Cmd::new(&["rm", "-rf", &format!("{t}{tree}")]).why(format!("{tree}, which mkinitrd built, removed as {setup} removes it (AUTO_REMOVE_INITRD_TREE=true; the source had none)")));
            }
            steps.push((file, cmds));
        }
        if steps.is_empty() && notes.is_empty() {
            return Err("geninitrd's dump lists no image, so nothing is made again".into());
        }
        Ok((steps, notes))
    }

    /// Why the source's / is on dm-crypt, or None: a crypt target anywhere
    /// in the stack under it (fstab's / by the device it resolves to, else
    /// the mount's), through LVM, md and other dm layers, which
    /// `mkinitrd_command_generator.sh` would find and give mkinitrd -C for
    /// (Slackware's `README_CRYPT` LVM on LUKS, /dev/cryptvg/root, among
    /// them); or, when neither names a device, fstab's / on /dev/mapper.
    fn slackware_root_crypt(&self) -> Option<String> {
        let fstab = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .find(|e| s(e, "file").as_deref() == Some("/"));
        let spec = fstab.and_then(|e| s(e, "spec")).unwrap_or_default();
        let dev = fstab.and_then(|e| s(e, "resolves_to")).or_else(|| {
            self.layout
                .arr(&["storage", "mounts"])
                .iter()
                .find(|m| s(m, "target").as_deref() == Some("/"))
                .and_then(|m| s(m, "device"))
        });
        let Some(dev) = dev else {
            return spec
                .starts_with("/dev/mapper/")
                .then(|| format!("fstab's / is {spec}, on /dev/mapper"));
        };
        let stack: Vec<&Value> = self
            .layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .chain(self.layout.arr(&["storage", "md_arrays"]))
            .collect();
        let (mut todo, mut seen) = (vec![dev.clone()], Vec::new());
        while let Some(n) = todo.pop() {
            if seen.contains(&n) {
                continue;
            }
            seen.push(n.clone());
            let Some(d) = stack
                .iter()
                .find(|d| s(d, "name").as_deref() == Some(n.as_str()))
            else {
                continue;
            };
            if d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt") {
                let name = d
                    .at(&["dm", "dm_name"])
                    .and_then(Value::as_str)
                    .unwrap_or(&n);
                return Some(format!("fstab's / ({spec}) is on dm-crypt {name}"));
            }
            todo.extend(
                d.get("slaves")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_string)),
            );
        }
        None
    }

    /// Whether 15.0's mkinitrd image, restored as the source had it, can
    /// stay: Ok(why) when nothing it was made from changes on the target,
    /// Err(what does) when it is made again.  The initrd holds the root it
    /// mounts and the resume device (-r, -h) by the names given, the root's
    /// type (-f), the modules of -m for the kernels of -k, and the LVM and
    /// RAID tools and mdadm.conf (-L, -R).  The names must be the ones the
    /// target's devices have at boot (`boot_name_holds`; a UUID=, LABEL= or
    /// LVM name load keeps); the type changes only with --reformat; the
    /// replay gives -m as it was, so the modules hold when -k is the
    /// kernels the dump found with modules (and the image was there); load
    /// makes the arrays and volume groups again with the source's UUIDs and
    /// names, and LUKS is refused.  Made again, mkinitrd would put the
    /// rescue's /dev nodes in its tree and rewrite the system's
    /// ld.so.cache, and its image could be no closer to the source's.
    fn mkinitrd_kept(&self) -> Result<String, String> {
        let m = |k: &str| {
            self.layout
                .str_at(&["boot", "initramfs", "mkinitrd", k])
                .map(str::to_string)
        };
        let output = m("output").unwrap_or_else(|| crate::boot::MKINITRD_OUTPUT.into());
        // Only / is the initrd's (its init mounts nothing else): another
        // mount --reformat makes again leaves it as it was.
        if self.opts.reformats.iter().any(|(m, _)| m == "/") {
            return Err(match self.root_reformat() {
                Some((from, to)) => format!(
                    "--reformat makes / {to}, and the initrd mounts it as {from} (its -f) with {from}'s module"
                ),
                None => "--reformat makes / again, of another type than the initrd mounts".into(),
            });
        }
        let Some(cmd) = m("command_line") else {
            return Err(format!(
                "the dump has no {} to say what it was made with",
                crate::boot::MKINITRD_COMMAND_LINE
            ));
        };
        let there = format!("{output} exists");
        if !self
            .layout
            .arr(&["boot", "initramfs", "evidence"])
            .iter()
            .any(|e| e.as_str() == Some(there.as_str()))
        {
            return Err(format!(
                "the dump doesn't say {output} was there on the source"
            ));
        }
        let words: Vec<&str> = cmd.split_whitespace().collect();
        let word = |f: &str| {
            words
                .iter()
                .position(|w| *w == f)
                .and_then(|i| words.get(i + 1))
                .copied()
        };
        let mut was: Vec<&str> = word("-k")
            .unwrap_or_default()
            .split(':')
            .filter(|k| !k.is_empty())
            .collect();
        let mut now: Vec<String> = self
            .layout
            .arr(&["boot", "initramfs", "mkinitrd", "kernels"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        was.sort_unstable();
        now.sort_unstable();
        if was.is_empty() || was != now {
            return Err(format!(
                "its command's -k ({}) isn't the kernels the dump found with modules ({})",
                word("-k").unwrap_or("none"),
                now.join(":")
            ));
        }
        if m("luksdev").is_some() {
            return Err("it unlocks LUKS (-C)".into());
        }
        let Some(root) = m("rootdev") else {
            return Err("the dump doesn't say which root it mounts (-r)".into());
        };
        for (f, p) in [("-r", Some(root.clone())), ("-h", m("resumedev"))] {
            if let Some(p) = p.filter(|p| kernel_dev_path(p) && !self.boot_name_holds(p)) {
                return Err(format!("its {f} {p} won't be that device's name at boot"));
            }
        }
        Ok(format!(
            "mkinitrd's {output} came back as the source made it ({cmd}), and nothing it was made from changes: the root it mounts, {root}, has that name at boot, its filesystem keeps its type, the kernel{} {} kept {} modules, and LVM, RAID and filesystem UUIDs and names are kept; it isn't made again (mkinitrd would put the rescue's /dev nodes in it and rewrite the system's ld.so.cache)",
            if now.len() == 1 { "" } else { "s" },
            now.join(", "),
            if now.len() == 1 { "its" } else { "their" }
        ))
    }

    /// The commands around a Slackware mkinitrd run (INNER: 15.0's replay,
    /// or geninitrd's steps), which leave the restored system as it was
    /// but for the images: mkinitrd ends with a bare `ldconfig`, which
    /// rewrites /etc/ld.so.cache and /var/cache/ldconfig/aux-cache (and
    /// their directories' times) for libraries the restore left as they
    /// were, so they are kept before and put back after.  A stage run again
    /// after a stop in between has mkinitrd's in the tree, so the copy that
    /// is there stays: it is whole, for it is made under another name, and
    /// gets that name again before it is removed (load/kept.rs).  What isn't
    /// in it the source hadn't got, or /var or /boot wasn't mounted then:
    /// `WHICH_DIR` of /var/cache and /boot, kept with it, tells.  Where that
    /// is another directory now, what is there is kept too, before mkinitrd
    /// runs, and nothing is removed that wasn't.  With TREE (the
    /// image mkinitrd packs from /boot/initrd-tree), the tree's /dev, which
    /// mkinitrd fills from the rescue's /proc/partitions (its own disks, by
    /// the rescue's numbers), is put back as the source's tree had it, and
    /// the image packed again as mkinitrd packs it (`build_initrd_image`);
    /// not when the source had no tree, or with -P (a microcode image in
    /// front).
    fn mkinitrd_wrap(&self, t: &str, inner: Vec<Cmd>, tree: Option<&str>) -> Vec<Cmd> {
        let d = format!("{RUN_DIR}/slackware-initrd");
        let q = |p: &str| shell_quote(&format!("{t}{p}"));
        let (cache, aux, etc, ldc) = (
            q("/etc/ld.so.cache"),
            q("/var/cache/ldconfig/aux-cache"),
            q("/etc"),
            q("/var/cache/ldconfig"),
        );
        let (var, boot) = (q("/var/cache"), q("/boot"));
        // Added to a copy that is there, each whole under its name.
        let add = |has: &str, make: &str, name: &str| {
            format!(
                "{{ [ -e {d}/{name} ] || [ ! {has} ] || {{ {make} {d}.new && mv {d}.new {d}/{name}; }}; }}"
            )
        };
        let other = |dir: &str, id: &str, adds: &str| {
            format!(
                "[ \"$(w {dir})\" = \"$(cat {d}/{id})\" ] || {{ {adds} && w {dir} > {d}.new && mv {d}.new {d}/{id}; }} || exit; "
            )
        };
        let mut again = other(
            &var,
            "var.id",
            &format!(
                "{} && {}",
                add(&format!("-e {aux}"), &format!("cp -a {aux}"), "aux-cache"),
                add(
                    &format!("-d {ldc}"),
                    &format!("touch -r {ldc}"),
                    "ldconfig.time"
                )
            ),
        );
        let tdev = q(&format!("{}/dev", crate::boot::INITRD_TREE));
        let mut keep = format!(
            "rm -rf {d}.new && mkdir -p {d}.new && w {var} > {d}.new/var.id && {{ [ ! -e {cache} ] || cp -a {cache} {d}.new/ld.so.cache; }} && {{ [ ! -e {aux} ] || cp -a {aux} {d}.new/aux-cache; }} && touch -r {etc} {d}.new/etc.time && {{ [ ! -d {ldc} ] || touch -r {ldc} {d}.new/ldconfig.time; }}"
        );
        let mut what = "the restored /etc/ld.so.cache and /var/cache/ldconfig/aux-cache, and their directories' times, kept: mkinitrd's ldconfig rewrites them".to_string();
        if tree.is_some() {
            keep += &format!(
                " && w {boot} > {d}.new/boot.id && {{ [ ! -d {tdev} ] || cp -a {tdev} {d}.new/dev; }}"
            );
            again += &other(
                &boot,
                "boot.id",
                &add(&format!("-d {tdev}"), &format!("cp -a {tdev}"), "dev"),
            );
            what += &format!(
                ", and its tree's /dev ({}/dev), which mkinitrd fills from the rescue's disks",
                crate::boot::INITRD_TREE
            );
        }
        keep = format!(
            "{WHICH_DIR}if [ -d {d} ]; then rm -rf {d}.new; {again}exit 0; fi; {keep} && mv {d}.new {d}"
        );
        what += " (unless a boot stage that didn't end kept them)";
        let mut out = vec![Cmd::new(&["sh", "-c", &keep]).why(what)];
        out.extend(inner);
        if let Some(image) = tree {
            let tree = crate::boot::INITRD_TREE;
            let pack = format!(
                "cd {tree} && rm -f {} && find . | cpio -o -H newc | gzip -9c > {}",
                shell_quote(image),
                shell_quote(image)
            );
            out.push(Cmd::new(&["sh", "-c", &format!("[ ! -d {d}/dev ] || {{ rm -rf {tdev} && cp -a {d}/dev {tdev} && chroot {} /bin/sh -c {}; }}", shell_quote(t), shell_quote(&pack))]).why(format!(
                "{tree}/dev as the source's tree had it (the source's devices by the source's numbers, not the rescue's), and {image} packed from the tree again, as mkinitrd packs it"
            )));
        }
        out.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "{WHICH_DIR}[ ! -d {d} ] || {{ if [ \"$(w {var})\" = \"$(cat {d}/var.id)\" ]; then v=1; else v=; fi; {{ if [ -e {d}/ld.so.cache ]; then cp -a {d}/ld.so.cache {cache}; else rm -f {cache}; fi; }} && {{ if [ -e {d}/aux-cache ]; then cp -a {d}/aux-cache {aux}; elif [ -n \"$v\" ]; then rm -f {aux}; fi; }} && touch -r {d}/etc.time {etc} && {{ if [ -e {d}/ldconfig.time ]; then touch -r {d}/ldconfig.time {ldc}; elif [ -n \"$v\" ]; then rm -rf {ldc}; fi; }} && mv {d} {d}.new && rm -rf {d}.new; }}"
                ),
            ])
            .why("the restored /etc/ld.so.cache and /var/cache/ldconfig/aux-cache put back as they were, with their directories' times"),
        );
        out
    }

    /// The initrd images the Slackware initrd step makes again (mkinitrd's
    /// output, or geninitrd's images), for ELILO's copies on the ESP.
    pub(super) fn slackware_remade(&self, t: &str) -> Vec<String> {
        match self.layout.str_at(&["boot", "initramfs", "generator"]) {
            Some("mkinitrd") if self.mkinitrd_cmd(t).is_ok() && self.mkinitrd_kept().is_err() => {
                vec![
                    self.layout
                        .str_at(&["boot", "initramfs", "mkinitrd", "output"])
                        .unwrap_or(crate::boot::MKINITRD_OUTPUT)
                        .to_string(),
                ]
            }
            Some("geninitrd") => self
                .geninitrd_steps(t)
                .map(|(st, _)| st.into_iter().map(|(f, _)| f).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Slackware's initrd step (docs/design/slackware.md): mkinitrd's image
    /// remade (`mkinitrd_cmd`), -current's geninitrd images remade
    /// (`geninitrd_steps`), or nothing when there is none (the huge kernel);
    /// any other generator is refused.
    pub(super) fn slackware_initramfs(&mut self, t: &str) -> Vec<Cmd> {
        let generator = self
            .layout
            .str_at(&["boot", "initramfs", "generator"])
            .unwrap_or("unknown")
            .to_string();
        let root_crypt = self.slackware_root_crypt();
        let root_new = self
            .opts
            .reformats
            .iter()
            .find(|(m, _)| m == "/")
            .map(|(_, t)| t.clone());
        match generator.as_str() {
            "none" => self.notes.push("Slackware: no initrd (no loader configuration names one, and there is no /boot/initrd.gz): nothing is made, and the kernel boots without one, as on the source".into()),
            // LUKS (mkinitrd -C, or a root on /dev/mapper) is out of
            // scope (docs/design/slackware.md): refused, not replayed.
            "mkinitrd" if self.layout.str_at(&["boot", "initramfs", "mkinitrd", "luksdev"]).is_some() || self.layout.str_at(&["boot", "initramfs", "mkinitrd", "rootdev"]).is_some_and(|r| r.starts_with("/dev/mapper/")) || root_crypt.is_some() => {
                let m = |k: &str| self.layout.str_at(&["boot", "initramfs", "mkinitrd", k]).map(str::to_string);
                let why = match (m("luksdev"), m("rootdev")) {
                    (Some(l), r) => format!("-C {l}, root {}", r.unwrap_or_default()),
                    (None, Some(r)) if r.starts_with("/dev/mapper/") => format!("root {r}"),
                    _ => root_crypt.clone().unwrap_or_default(),
                };
                self.problems.push(format!("Slackware: mkinitrd's initrd unlocks LUKS ({why}); bko-holt load doesn't support Slackware on LUKS in this release"));
            }
            // --reformat of /: the restored initrd mounts the old type, so
            // it must be made again for the new one, or load stops here
            // (reformat.rs refuses what it knows can't be: this is for
            // what it didn't see).
            "mkinitrd" if root_new.is_some() && (self.mkinitrd_cmd(t).is_err() || self.root_reformat().is_none()) => {
                let why = self.mkinitrd_cmd(t).err().unwrap_or_else(|| "the reformatted root's old and new types aren't in the layout".into());
                self.problems.push(format!("Slackware: --reformat makes / {}, but mkinitrd's initrd, which mounts it as the source's type, can't be made again: {why}", root_new.unwrap_or_default()));
            }
            "mkinitrd" => match (self.mkinitrd_cmd(t), self.mkinitrd_kept()) {
                (Ok(_), Ok(why)) => self.notes.push(format!("Slackware: {why}")),
                (Ok(c), Err(change)) => {
                    let c = Cmd { why: c.why.map(|w| format!("{w}; made again because {change}")), ..c };
                    let output = self.layout.str_at(&["boot", "initramfs", "mkinitrd", "output"]).unwrap_or(crate::boot::MKINITRD_OUTPUT).to_string();
                    let words = self.layout.str_at(&["boot", "initramfs", "mkinitrd", "command_line"]).unwrap_or_default().to_string();
                    let microcode = words.split_whitespace().any(|w| w == "-P");
                    let tree = (!words.is_empty() && !microcode).then_some(output.as_str());
                    return self.mkinitrd_wrap(t, vec![c], tree);
                }
                (Err(why), _) => self.notes.push(format!("Slackware: {why}")),
            },
            // LUKS again: mkinitrd.conf's LUKSDEV, or a root that the
            // command generator would find on dm-crypt.
            "geninitrd" if self.layout.str_at(&["boot", "initramfs", "geninitrd", "luksdev"]).is_some() || root_crypt.is_some() => {
                let luks = self.layout.str_at(&["boot", "initramfs", "geninitrd", "luksdev"]).map(|l| format!("{} has LUKSDEV={l}", crate::boot::MKINITRD_CONF)).or(root_crypt).unwrap_or_default();
                self.problems.push(format!("Slackware: geninitrd's initrd unlocks LUKS ({luks}); bko-holt load doesn't support Slackware on LUKS in this release"));
            }
            "geninitrd" => match self.geninitrd_steps(t) {
                // --reformat of /: an image that stays mounts the old type
                // (one for a kernel /boot no longer has can't be booted).
                Ok((_, notes)) if root_new.is_some() && notes.iter().any(|n| !n.contains(", which has no /boot/vmlinuz-")) => {
                    let stay: Vec<&str> = notes.iter().map(String::as_str).filter(|n| !n.contains(", which has no /boot/vmlinuz-")).collect();
                    self.problems.push(format!("Slackware: --reformat makes / {}, but geninitrd's restored images that stay mount it as the source's type: {}", root_new.unwrap_or_default(), stay.join("; ")));
                }
                Err(why) if root_new.is_some() => self.problems.push(format!("Slackware: --reformat makes / {}, but geninitrd's images, which mount it as the source's type, can't be made again: {why}", root_new.unwrap_or_default())),
                Ok((steps, notes)) => {
                    self.notes.extend(notes.into_iter().map(|n| format!("Slackware: {n}")));
                    let cmds: Vec<Cmd> = steps.into_iter().flat_map(|(_, c)| c).collect();
                    return if cmds.is_empty() { cmds } else { self.mkinitrd_wrap(t, cmds, None) };
                }
                Err(why) => self.notes.push(format!("Slackware: {why}")),
            },
            other => self.problems.push(format!("Slackware: initramfs generator {other} isn't one bko-holt load can run (only mkinitrd, geninitrd, or none)")),
        }
        Vec::new()
    }

    /// Decision 5, option (d): Slackware's kernel finds / by the root= its
    /// loader gives it (no initrd to resolve a UUID), and fstab names its
    /// filesystems by device name.  Every /dev/NAME in lilo.conf (boot=,
    /// disk=, root=, root= in append=, other=, table=, raid-extra-boot=),
    /// in each elilo.conf, in mkinitrd's
    /// -r and in fstab (those on the layout's disks) is restored as it is,
    /// so it must be the name its target has when the restored machine
    /// boots, not in the rescue: the same driver class (vd, sd, nvme,
    /// mmcblk; a partition by its disk) and the same place among that
    /// class's disks, of the plan's target disks only (`boot_name_of`: the
    /// rescue's own disk, never a target, is gone by then; an mmcblk, xvd
    /// or hd disk keeps its name here).  A note when
    /// every name holds; a problem saying why when the class or the order
    /// changes, since load doesn't rewrite them.  A device that isn't on a
    /// disk (an md array) must have its name here.
    pub(super) fn slackware_device_names(&mut self) {
        let mut refs: Vec<(String, String)> = Vec::new();
        let mut push = |what: String, p: &str| {
            if kernel_dev_path(p) && !refs.iter().any(|(w, q)| q == p && *w == what) {
                refs.push((what, p.to_string()));
            }
        };
        let mut confs: Vec<(String, Value)> = Vec::new();
        if let Some(l) = self.layout.v.at(&["boot", "lilo"]).filter(|v| !v.is_null()) {
            confs.push((
                s(l, "conf").unwrap_or_else(|| crate::boot::LILO_CONF.into()),
                l.clone(),
            ));
        }
        for c in self.layout.arr(&["boot", "elilo", "configs"]) {
            confs.push((s(c, "conf").unwrap_or_default(), c.clone()));
        }
        for (conf, c) in &confs {
            let mut words = |v: &Value| {
                // An other= section's device, the boot sector lilo
                // chain-loads.
                if let Some(p) = s(v, "path").filter(|_| s(v, "kind").as_deref() == Some("other")) {
                    push(format!("{conf}'s other="), &p);
                }
                for k in ["boot", "root"] {
                    if let Some(p) = s(v, k) {
                        push(format!("{conf}'s {k}="), &p);
                    }
                }
                for k in ["append", "addappend"] {
                    for w in s(v, k).unwrap_or_default().split_whitespace() {
                        if let Some(p) = w.strip_prefix("root=") {
                            push(format!("{conf}'s root= in {k}="), p);
                        }
                    }
                }
            };
            words(c);
            for img in c
                .get("images")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                words(img);
            }
            let sections = c
                .get("images")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            for o in c
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .chain(sections.filter_map(|i| i.get("options").and_then(Value::as_array)))
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some(p) = o.strip_prefix("disk=") {
                    push(format!("{conf}'s disk="), p);
                }
                if let Some(p) = o.strip_prefix("table=") {
                    push(format!("{conf}'s table="), p);
                }
                for p in o
                    .strip_prefix("raid-extra-boot=")
                    .into_iter()
                    .flat_map(|l| l.split(','))
                {
                    push(format!("{conf}'s raid-extra-boot="), p.trim());
                }
            }
        }
        // The root the initrd mounts (mkinitrd's -r) and the swap it
        // resumes from (-h): made again with them.
        if let Some(p) = self
            .layout
            .str_at(&["boot", "initramfs", "mkinitrd", "rootdev"])
        {
            push("mkinitrd's -r (the initrd's root)".into(), p);
        }
        if let Some(p) = self
            .layout
            .str_at(&["boot", "initramfs", "mkinitrd", "resumedev"])
        {
            push("mkinitrd's -h (the initrd's resume device)".into(), p);
        }
        // -current's mkinitrd.conf, when geninitrd runs mkinitrd -F with it.
        if let Some(p) = self
            .layout
            .str_at(&["boot", "initramfs", "geninitrd", "rootdev"])
        {
            push(
                format!(
                    "{}'s ROOTDEV (the initrd's root)",
                    crate::boot::MKINITRD_CONF
                ),
                p,
            );
        }
        if let Some(p) = self
            .layout
            .str_at(&["boot", "initramfs", "geninitrd", "resumedev"])
        {
            push(
                format!(
                    "{}'s RESUMEDEV (the initrd's resume device)",
                    crate::boot::MKINITRD_CONF
                ),
                p,
            );
        }
        // A noauto line on a device that isn't one of the source's disks
        // or partitions (Slackware's stock /dev/fd0 /mnt/floppy, a CD
        // drive) isn't mounted at boot and isn't restored: the line is kept
        // as it is, and the mount stage notes it.  A nofail line still
        // mounts at boot, so it is checked like any other.
        for e in self.layout.arr(&["storage", "fstab"]) {
            if let (Some(spec), Some(_)) = (s(e, "spec"), s(e, "resolves_to")) {
                let noauto = s(e, "options")
                    .unwrap_or_default()
                    .split(',')
                    .any(|o| o == "noauto");
                if noauto
                    && self
                        .names
                        .src_of_path(&md_name(&spec))
                        .or_else(|| self.names.src_of_path(&spec))
                        .is_none()
                {
                    continue;
                }
                push(
                    format!("fstab's {}", s(e, "file").unwrap_or_default()),
                    &spec,
                );
            }
        }
        // How the restored system finds / by a name: the huge kernel by
        // root= alone; mkinitrd's initrd (15.0's or geninitrd's) mounts the
        // root it was made with (-r, ROOTDEV) unless root= says another.
        let finds = match self.layout.str_at(&["boot", "initramfs", "generator"]) {
            Some("mkinitrd" | "geninitrd") => {
                "the restored initrd mounts / by the name it was made with (mkinitrd's -r, or the kernel's root=)"
            }
            _ => {
                "the restored kernel finds / by the name root= gives it (it has no initrd to find a UUID)"
            }
        };
        let tail = format!(
            "{finds} and fstab mounts by device names, which bko-holt load restores as the source had them"
        );
        let targets: Vec<&str> = self
            .names
            .mapping
            .pairs
            .iter()
            .map(|(_, t)| t.as_str())
            .collect();
        let mut same: Vec<String> = Vec::new();
        for (what, p) in refs {
            let src = self
                .names
                .src_of_path(&md_name(&p))
                .or_else(|| self.names.src_of_path(&p));
            let Some(here) = src.as_deref().and_then(|x| self.names.dev(x)) else {
                self.problems.push(format!("Slackware: {what} names {p}, which isn't on the layout's disks, so the restored system couldn't find it at boot"));
                continue;
            };
            // The source disk it is on (and its partition's number), and
            // the target disk that disk goes to.
            let on_disk = src.as_deref().and_then(|x| {
                self.layout.disks.iter().find_map(|d| {
                    if d.name == x {
                        Some((d.name.as_str(), None))
                    } else {
                        d.parts
                            .iter()
                            .find(|q| q.name == x)
                            .map(|q| (d.name.as_str(), Some(q.number)))
                    }
                })
            });
            let by_place = on_disk.and_then(|(d, n)| {
                let t = self.names.mapping.target_of(d)?;
                Some((
                    disk_class(d)?,
                    disk_class(t)?,
                    boot_name_of(t, &targets)?,
                    n,
                    d,
                ))
            });
            let Some(((sc, sp, _), (tc, _, _), boot, n, disk)) = by_place else {
                // Not on a disk the kernel names by place: its name here.
                if md_name(&here) == md_name(&p) {
                    if !same.contains(&p) {
                        same.push(p);
                    }
                } else {
                    self.problems.push(format!("Slackware: {what} names {p}, which is {here} here; {tail}: restore onto disks that keep the source's names (a future opt-in to rewrite them, --rename-devices, isn't built)"));
                }
                continue;
            };
            let at_boot = n.map_or_else(|| format!("/dev/{boot}"), |n| part_path(&boot, n));
            if boot == disk {
                if !same.contains(&p) {
                    same.push(p);
                }
                continue;
            }
            let why = if sc != tc {
                format!("on a disk of the {tc} class, where the source's was of the {sc} class")
            } else if fixed_class(tc) {
                format!(
                    "and the kernel names {tc} disks by where they are attached (the controller's number, the slot), not by the order it finds them"
                )
            } else {
                let tp = disk_class(&boot).map_or(0, |(_, p, _)| p);
                format!(
                    "on the {} of the target's {tc} disks (the rescue's own disk and any that isn't a target left out), where the source's was the {}",
                    place_word(tp),
                    place_word(sp)
                )
            };
            self.problems.push(format!(
                "Slackware: {what} names {p}, which is {here} here, {why}, so the restored kernel will call it {at_boot}, not {p}; {tail}: restore onto {sc} disks in the source's order (a future opt-in to rewrite them, --rename-devices, isn't built)"
            ));
        }
        if !same.is_empty() {
            self.notes.push(format!(
                "Slackware: lilo.conf, elilo.conf and fstab name devices by their kernel names ({}), which the target's disks have at boot (the same kind of disk in the same place among the target's, the rescue's own disk left out); they are restored as they are",
                same.join(", ")
            ));
        }
    }
}
