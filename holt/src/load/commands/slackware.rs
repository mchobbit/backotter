//! Slackware: its initrd, and the device names its files hold.

use super::Builder;
use super::cmd::Cmd;
use super::names::part_path;
use crate::boot::{
    GENINITRD_SETUP, INITRD_TREE, MKINITRD_COMMAND_LINE, MKINITRD_CONF, MKINITRD_GENERATOR,
};
use crate::json::Value;
use crate::load::{RUN_DIR, shell_quote};
use std::collections::BTreeSet;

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
    // autorewritten
    let is_number = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if let Some(rest) = name.strip_prefix("nvme") {
        let (controller, namespace) = rest.split_once('n')?;
        if !is_number(controller) || !is_number(namespace) {
            return None;
        }
        return Some(("nvme", controller.parse().ok()?, format!("n{namespace}")));
    }
    if let Some(host) = name.strip_prefix("mmcblk") {
        let place = is_number(host).then(|| host.parse().ok())??;
        return Some(("mmcblk", place, String::new()));
    }
    let is_place =
        |l: &&str| (1..=4).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase());
    let (class, letters) = ["xvd", "vd", "sd", "hd"]
        .into_iter()
        .find_map(|class| Some((class, name.strip_prefix(class).filter(is_place)?)))?;
    // The kernel's letters count a, ..., z, aa, ...: base 26 with
    // no zero digit.
    let letters = letters.bytes().map(|b| u32::from(b - b'a') + 1);
    let place = letters.fold(0, |n, digit| n * 26 + digit) - 1;
    Some((class, place, String::new()))
}

/// `disk_class`'s inverse: the kernel's name for the disk of CLASS at PLACE.
pub(super) fn class_disk(class: &str, place: u32, rest: &str) -> String {
    // autorewritten
    if matches!(class, "nvme" | "mmcblk") {
        return format!("{class}{place}{rest}");
    }
    let (mut n, mut letters) = (place + 1, Vec::new());
    while n > 0 {
        letters.push(char::from(b'a' + ((n - 1) % 26) as u8));
        n = (n - 1) / 26;
    }
    let letters: String = letters.iter().rev().collect();
    format!("{class}{letters}{rest}")
}

/// "first", "second", ... for a place among a class's disks (0 the first).
fn place_word(place: u32) -> String {
    const WORDS: [&str; 8] = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth",
    ];
    WORDS
        .get(place as usize)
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
    // autorewritten
    let (class, place, rest) = disk_class(target)?;
    if fixed_class(class) {
        return Some(target.to_string());
    }
    let before: BTreeSet<u32> = targets
        .iter()
        .filter_map(|t| disk_class(t))
        .filter(|(c, p, _)| *c == class && *p < place)
        .map(|(_, p, _)| p)
        .collect();
    Some(class_disk(class, before.len() as u32, &rest))
}

/// A source device on a disk that the kernel names by its class and place.
struct Placed<'a> {
    disk: &'a str,
    /// Its number, for a partition.
    part: Option<u32>,
    class: &'static str,
    place: u32,
    /// The class of the disk's target.
    target_class: &'static str,
    /// That target's name when the restored machine boots (`boot_name_of`).
    boot: String,
}

/// / as fstab names it, a plain kernel name, and the name that its target
/// has here in the rescue, which is another.
struct RenamedRoot {
    fstabs: String,
    here: String,
}

/// The files that mkinitrd's bare `ldconfig` rewrites, and their
/// directories, in the target, each quoted for a script.
struct LdFiles {
    cache: String,
    aux: String,
    etc: String,
    ldconfig: String,
    var: String,
}

/// Where `Builder::mkinitrd_wrap` keeps them meanwhile.
fn ld_kept() -> String {
    format!("{RUN_DIR}/slackware-initrd")
}

/// PATH of the target at T, quoted for a script.
fn quoted_in(t: &str, path: &str) -> String {
    shell_quote(&format!("{t}{path}"))
}

impl LdFiles {
    fn of(t: &str) -> Self {
        Self {
            cache: quoted_in(t, "/etc/ld.so.cache"),
            aux: quoted_in(t, "/var/cache/ldconfig/aux-cache"),
            etc: quoted_in(t, "/etc"),
            ldconfig: quoted_in(t, "/var/cache/ldconfig"),
            var: quoted_in(t, "/var/cache"),
        }
    }

    /// The script that keeps them, and with `WITH_TREE` the /dev of the initrd
    /// tree in the target at T.
    fn keep_script(&self, t: &str, with_tree: bool) -> String {
        // autorewritten
        let Self {
            cache,
            aux,
            etc,
            ldconfig,
            var,
        } = self;
        let kept = ld_kept();
        // Added to a copy that is there, each whole under its name.
        let add = |has: &str, make: &str, name: &str| {
            format!(
                "{{ [ -e {kept}/{name} ] || [ ! {has} ] || {{ {make} {kept}.new && mv {kept}.new {kept}/{name}; }}; }}"
            )
        };
        let if_another = |dir: &str, id: &str, adds: &str| {
            format!(
                "[ \"$(w {dir})\" = \"$(cat {kept}/{id})\" ] || {{ {adds} && w {dir} > {kept}.new && mv {kept}.new {kept}/{id}; }} || exit; "
            )
        };
        let add_aux = add(&format!("-e {aux}"), &format!("cp -a {aux}"), "aux-cache");
        let add_time = add(
            &format!("-d {ldconfig}"),
            &format!("touch -r {ldconfig}"),
            "ldconfig.time",
        );
        let mut again = if_another(var, "var.id", &format!("{add_aux} && {add_time}"));
        let mut keep = format!(
            "rm -rf {kept}.new && mkdir -p {kept}.new && w {var} > {kept}.new/var.id && {{ [ ! -e {cache} ] || cp -a {cache} {kept}.new/ld.so.cache; }} && {{ [ ! -e {aux} ] || cp -a {aux} {kept}.new/aux-cache; }} && touch -r {etc} {kept}.new/etc.time && {{ [ ! -d {ldconfig} ] || touch -r {ldconfig} {kept}.new/ldconfig.time; }}"
        );
        if with_tree {
            let boot = quoted_in(t, "/boot");
            let dev = quoted_in(t, &format!("{INITRD_TREE}/dev"));
            keep += &format!(
                " && w {boot} > {kept}.new/boot.id && {{ [ ! -d {dev} ] || cp -a {dev} {kept}.new/dev; }}"
            );
            let add_dev = add(&format!("-d {dev}"), &format!("cp -a {dev}"), "dev");
            again += &if_another(&boot, "boot.id", &add_dev);
        }
        format!(
            "{WHICH_DIR}if [ -d {kept} ]; then rm -rf {kept}.new; {again}exit 0; fi; {keep} && mv {kept}.new {kept}"
        )
    }

    fn put_back_script(&self) -> String {
        // autorewritten
        let Self {
            cache,
            aux,
            etc,
            ldconfig,
            var,
        } = self;
        let kept = ld_kept();
        format!(
            "{WHICH_DIR}[ ! -d {kept} ] || {{ if [ \"$(w {var})\" = \"$(cat {kept}/var.id)\" ]; then v=1; else v=; fi; {{ if [ -e {kept}/ld.so.cache ]; then cp -a {kept}/ld.so.cache {cache}; else rm -f {cache}; fi; }} && {{ if [ -e {kept}/aux-cache ]; then cp -a {kept}/aux-cache {aux}; elif [ -n \"$v\" ]; then rm -f {aux}; fi; }} && touch -r {kept}/etc.time {etc} && {{ if [ -e {kept}/ldconfig.time ]; then touch -r {kept}/ldconfig.time {ldconfig}; elif [ -n \"$v\" ]; then rm -rf {ldconfig}; fi; }} && mv {kept} {kept}.new && rm -rf {kept}.new; }}"
        )
    }
}

/// The script that puts the source's /dev back in the initrd tree of the
/// target at T, and packs IMAGE from the tree as mkinitrd packs it
/// (`build_initrd_image`).
fn repack_script(t: &str, image: &str) -> String {
    // autorewritten
    let kept = ld_kept();
    let dev = quoted_in(t, &format!("{INITRD_TREE}/dev"));
    let (root, image) = (shell_quote(t), shell_quote(image));
    let pack = shell_quote(&format!(
        "cd {INITRD_TREE} && rm -f {image} && find . | cpio -o -H newc | gzip -9c > {image}"
    ));
    format!(
        "[ ! -d {kept}/dev ] || {{ rm -rf {dev} && cp -a {kept}/dev {dev} && chroot {root} /bin/sh -c {pack}; }}"
    )
}

/// Whether a note of `geninitrd_steps` is for an image that can't be booted:
/// /boot no longer has its kernel.
fn has_no_kernel(note: &str) -> bool {
    note.contains(", which has no /boot/vmlinuz-")
}

/// Why IMG, one of the images that the dump lists for geninitrd, FILE for
/// kernel V, isn't made again.
fn geninitrd_image_stays(img: &Value, file: &str, v: &str) -> Option<String> {
    // autorewritten
    if !crate::boot::kernel_version_word(v) || file != format!("/boot/initrd-{v}.img") {
        return Some(format!(
            "{file} isn't named as geninitrd names its images (/boot/initrd-VERSION.img), so it stays as restored"
        ));
    }
    let missing = if img.get_str("kernel").is_none() {
        format!("/boot/vmlinuz-{v}")
    } else if img.get_bool("modules_installed") != Some(true) {
        format!("/lib/modules/{v}")
    } else {
        return None;
    };
    Some(format!(
        "{file} is for kernel {v}, which has no {missing}, so it stays as restored"
    ))
}

/// The step that makes FILE for kernel V again in the target at T as
/// geninitrd does with the command generator, given ROOT where the rescue
/// names it otherwise.
fn mkinitrd_generated(t: &str, file: &str, v: &str, root: Option<&RenamedRoot>) -> Cmd {
    // autorewritten
    // FILE is /boot/initrd-V.img with V a kernel_version_word: no
    // quote or $ to escape.
    let (script, probed) = match root {
        None => (
            format!("set -o pipefail; {MKINITRD_GENERATOR} -k {v} -a \"-L -R -o {file}\" | bash"),
            String::new(),
        ),
        Some(RenamedRoot { fstabs, here }) => (
            format!(
                "set -o pipefail; c=$({MKINITRD_GENERATOR} -k {v} --rootdev {here} -a \"-L -R -o {file}\") || exit; grep -Eq -- ' -r {here}( |$)' <<<\"$c\" || {{ echo '{MKINITRD_GENERATOR} printed no mkinitrd -r {here}' >&2; exit 1; }}; sed -E 's# -r {here}( |$)# -r {fstabs}\\1#' <<<\"$c\" | bash"
            ),
            format!(
                "; given --rootdev {here}, the target's / as the rescue names it, so it probes that device and not what {fstabs} is here, and mkinitrd's -r given back as {fstabs}, the name fstab and the restored kernel have"
            ),
        ),
    };
    Cmd::new(&["chroot", t, "/bin/bash", "-c", &script]).why(format!(
        "the initrd for kernel {v}, as geninitrd makes it ({GENINITRD_SETUP}: the mkinitrd command {MKINITRD_GENERATOR} prints for this machine's root and storage drivers, with -L -R -o {file}, run{probed})"
    ))
}

/// The devices that C, the source's lilo.conf or elilo.conf CONF, names by
/// path, each with what names it.
fn conf_devices<'a>(conf: &str, c: &'a Value) -> Vec<(String, &'a str)> {
    // autorewritten
    let mut out = Vec::new();
    let images = c.arr_at(&["images"]);
    let sections = || std::iter::once(c).chain(images);
    for section in sections() {
        // An other= section's device, the boot sector lilo
        // chain-loads.
        if section.get_str("kind") == Some("other") {
            let path = section.get_str("path");
            out.extend(path.map(|p| (format!("{conf}'s other="), p)));
        }
        for key in ["boot", "root"] {
            let path = section.get_str(key);
            out.extend(path.map(|p| (format!("{conf}'s {key}="), p)));
        }
        for key in ["append", "addappend"] {
            let words = section.get_str(key).unwrap_or_default().split_whitespace();
            let roots = words.filter_map(|w| w.strip_prefix("root="));
            out.extend(roots.map(|p| (format!("{conf}'s root= in {key}="), p)));
        }
    }
    let options = sections().flat_map(|section| section.arr_at(&["options"]));
    for option in options.filter_map(Value::as_str) {
        let Some((key, value)) = option.split_once('=') else {
            continue;
        };
        let what = format!("{conf}'s {key}=");
        match key {
            "disk" | "table" => out.push((what, value)),
            "raid-extra-boot" => {
                out.extend(value.split(',').map(|p| (what.clone(), p.trim())));
            }
            _ => {}
        }
    }
    out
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
        let here = self.names.dev(&self.source_of(p)?)?;
        (md_name(&here) != md_name(p)).then_some(here)
    }

    /// The source device that the restored system calls P.
    fn source_of(&self, p: &str) -> Option<String> {
        self.names
            .src_of_path(&md_name(p))
            .or_else(|| self.names.src_of_path(p))
    }

    /// Every disk's and partition's name and major:minor in the dump
    /// (storage.disks' devno), those with a devno that reads.
    pub(super) fn dump_devnos(&self) -> Vec<(String, (u64, u64))> {
        // autorewritten
        let disks = self.layout.arr(&["storage", "disks"]).iter();
        let devices =
            disks.flat_map(|disk| std::iter::once(disk).chain(disk.arr_at(&["partitions"])));
        let named = devices.filter_map(|d| {
            let (major, minor) = d.get_str("devno")?.split_once(':')?;
            let number = (major.parse().ok()?, minor.parse().ok()?);
            Some((d.get_str("name")?.to_string(), number))
        });
        named.collect()
    }

    /// Whether source device P (a kernel name) is the name its target has
    /// when the restored machine boots (`slackware_device_names`' rule: the
    /// same class, in the same place among the target's disks of that
    /// class; a device on no such disk by its name here).
    fn boot_name_holds(&self, p: &str) -> bool {
        // autorewritten
        let Some(src) = self.source_of(p) else {
            return false;
        };
        let Some(here) = self.names.dev(&src) else {
            return false;
        };
        match self.boot_place(&src) {
            Some(placed) => placed.boot == placed.disk,
            None => md_name(&here) == md_name(p),
        }
    }

    /// Where the source device SRC is.  None: it, or its target, is on no
    /// disk that the kernel names by its place.
    fn boot_place(&self, src: &str) -> Option<Placed<'_>> {
        // autorewritten
        let (disk, part) = self.layout.disks.iter().find_map(|d| {
            if d.name == src {
                return Some((&d.name, None));
            }
            let part = d.parts.iter().find(|p| p.name == src)?;
            Some((&d.name, Some(part.number)))
        })?;
        let target = self.names.mapping.target_of(disk)?;
        let targets = self.names.mapping.pairs.iter();
        let targets: Vec<&str> = targets.map(|(_, t)| t.as_str()).collect();
        let (class, place, _) = disk_class(disk)?;
        let (target_class, ..) = disk_class(target)?;
        Some(Placed {
            disk,
            part,
            class,
            place,
            target_class,
            boot: boot_name_of(target, &targets)?,
        })
    }

    /// fstab's line for /.
    fn fstab_root(&self) -> Option<&Value> {
        let mut lines = self.layout.arr(&["storage", "fstab"]).iter();
        lines.find(|e| e.get_str("file") == Some("/"))
    }

    /// The type --reformat gives /, if it does.
    fn new_root_type(&self) -> Option<&str> {
        let mut reformats = self.opts.reformats.iter();
        let (_, ty) = reformats.find(|(dir, _)| dir == "/")?;
        Some(ty)
    }

    /// The source's / when --reformat makes it again: (its old type, its
    /// new type), from the edited layout (fstab's / and the device it
    /// resolves to, whose content `reformat::apply` marked).
    fn root_reformat(&self) -> Option<(String, String)> {
        self.new_root_type()?;
        let device = self.fstab_root()?.get_str("resolves_to")?;
        let device = crate::load::layout::find_device(&self.layout.v, device)?;
        let from = device.str_at(&["content", "reformatted_from"])?;
        let to = device.str_at(&["content", "type"])?;
        Some((from.to_string(), to.to_string()))
    }

    /// What the dump says for KEY of mkinitrd (boot.initramfs.mkinitrd).
    fn mkinitrd(&self, key: &str) -> Option<&str> {
        self.layout.str_at(&["boot", "initramfs", "mkinitrd", key])
    }

    /// And of geninitrd (boot.initramfs.geninitrd).
    fn geninitrd(&self, key: &str) -> Option<&str> {
        self.layout.str_at(&["boot", "initramfs", "geninitrd", key])
    }

    /// The image that the source's mkinitrd makes.
    fn mkinitrd_output(&self) -> &str {
        self.mkinitrd("output")
            .unwrap_or(crate::boot::MKINITRD_OUTPUT)
    }

    /// The kernels that the dump found with modules.
    fn mkinitrd_kernels(&self) -> Vec<String> {
        let kernels = self
            .layout
            .arr(&["boot", "initramfs", "mkinitrd", "kernels"]);
        let kernels = kernels.iter().filter_map(Value::as_str);
        kernels.map(str::to_string).collect()
    }

    /// Slackware's mkinitrd step, as the dump read it: the source's own command
    /// (/boot/initrd-tree/command_line) with -k for its kernels, else
    /// `mkinitrd -F` from /etc/mkinitrd.conf; Err with why neither can run.
    fn mkinitrd_cmd(&self, t: &str) -> Result<Cmd, String> {
        // autorewritten
        let (kernels, output) = (self.mkinitrd_kernels(), self.mkinitrd_output());
        if kernels.is_empty() {
            return Err(format!(
                "no kernel in /lib/modules to make it for, so the restored {output} stays"
            ));
        }
        let listed = kernels.join(", ");
        let in_chroot = |command: Vec<String>| {
            Cmd::new(&[vec!["chroot".to_string(), t.to_string()], command].concat())
        };
        let root = self.root_reformat();
        let types = root.as_ref().map(|(from, to)| (from.as_str(), to.as_str()));
        let replay = self
            .mkinitrd("command_line")
            .and_then(|c| crate::boot::mkinitrd_replay(c, &kernels, output, types));
        if let Some(command) = replay {
            let reformat = types.map(|(from, to)| {
                format!(", with --reformat's / as {to}: -f {to}, and {to} for {from} in -m")
            });
            return Ok(in_chroot(command).why(format!(
                "the initrd, by the source's own mkinitrd command ({MKINITRD_COMMAND_LINE}), for kernel {listed}{}",
                reformat.unwrap_or_default()
            )));
        }
        if self.mkinitrd("conf").is_some() {
            let command = ["mkinitrd", "-F", "-k", &kernels.join(":")].map(str::to_string);
            return Ok(in_chroot(command.to_vec()).why(format!(
                "the initrd, as {MKINITRD_CONF} says (mkinitrd -F), for kernel {listed}"
            )));
        }
        Err(format!(
            "mkinitrd's command can't be found (no {MKINITRD_COMMAND_LINE} or {MKINITRD_CONF}), so the restored {output} stays"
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
        // autorewritten
        let runs_mkinitrd = match self.geninitrd("runs").unwrap_or_default() {
            "mkinitrd" => true,
            "mkinitrd_command_generator.sh" => false,
            "override" => {
                return Err(format!(
                    "geninitrd runs GENINITRD_OVERRIDE_SCRIPT={} in place of {GENINITRD_SETUP}, which bko-holt load doesn't run, so the restored initrd images stay",
                    self.geninitrd("override_script").unwrap_or_default()
                ));
            }
            other => {
                return Err(format!(
                    "geninitrd's GENERATOR={} ({GENINITRD_SETUP} runs {other}) isn't one bko-holt load runs (only mkinitrd), so the restored initrd images stay",
                    self.geninitrd("generator").unwrap_or_default()
                ));
            }
        };
        let root = if runs_mkinitrd {
            None
        } else {
            self.renamed_root()?
        };
        // A dump before these were read: setup.01.mkinitrd's default, and
        // no tree on the source (geninitrd's default leaves none).
        let said = |key| {
            let path = ["boot", "initramfs", "geninitrd", key];
            self.layout.v.bool_at(&path)
        };
        let remove_tree =
            said("auto_remove_initrd_tree") != Some(false) && said("initrd_tree") != Some(true);
        let (mut steps, mut notes) = (Vec::new(), Vec::new());
        for img in self
            .layout
            .arr(&["boot", "initramfs", "geninitrd", "images"])
        {
            let (Some(file), Some(v)) = (img.get_str("file"), img.get_str("version")) else {
                continue;
            };
            if let Some(why) = geninitrd_image_stays(img, file, v) {
                notes.push(why);
                continue;
            }
            let mut cmds = vec![if runs_mkinitrd {
                Cmd::new(&["chroot", t, "/sbin/mkinitrd", "-F", MKINITRD_CONF, "-k", v, "-o", file])
                    .why(format!("the initrd for kernel {v}, as geninitrd makes it ({GENINITRD_SETUP}: GENERATOR=mkinitrd with {MKINITRD_CONF})"))
            } else {
                mkinitrd_generated(t, file, v, root.as_ref())
            }];
            if remove_tree {
                cmds.push(Cmd::new(&["rm", "-rf", &format!("{t}{INITRD_TREE}")]).why(format!("{INITRD_TREE}, which mkinitrd built, removed as {GENINITRD_SETUP} removes it (AUTO_REMOVE_INITRD_TREE=true; the source had none)")));
            }
            steps.push((file.to_string(), cmds));
        }
        if steps.is_empty() && notes.is_empty() {
            return Err("geninitrd's dump lists no image, so nothing is made again".into());
        }
        Ok((steps, notes))
    }

    /// The command generator takes / from fstab (the source's name, the
    /// one it has at boot) and probes that device here in the rescue
    /// (blkid for -f, lvdisplay and cryptsetup for -L and -C), where it
    /// may be another disk's (the rescue's own): when the rescue names
    /// the target's root otherwise, the generator is given it
    /// (--rootdev), and its command mkinitrd's -r given back as fstab's,
    /// or it fails.
    fn renamed_root(&self) -> Result<Option<RenamedRoot>, String> {
        // autorewritten
        let spec = self.fstab_root().and_then(|e| e.get_str("spec"));
        let Some(fstabs) = spec.filter(|spec| kernel_dev_path(spec)) else {
            return Ok(None);
        };
        let Some(here) = self.rescue_name(fstabs) else {
            return Ok(None);
        };
        let is_plain = |path: &str| {
            path.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
        };
        if !is_plain(fstabs) || !is_plain(&here) {
            return Err(format!(
                "fstab's / is {fstabs}, which the rescue names {here}, a name bko-holt doesn't pass to {MKINITRD_GENERATOR} and back (letters, digits, /, _ and - only), so the restored initrd images stay"
            ));
        }
        Ok(Some(RenamedRoot {
            fstabs: fstabs.to_string(),
            here,
        }))
    }

    /// Why the source's / is on dm-crypt, or None: a crypt target anywhere
    /// in the stack under it (fstab's / by the device it resolves to, else
    /// the mount's), through LVM, md and other dm layers, which
    /// `mkinitrd_command_generator.sh` would find and give mkinitrd -C for
    /// (Slackware's `README_CRYPT` LVM on LUKS, /dev/cryptvg/root, among
    /// them); or, when neither names a device, fstab's / on /dev/mapper.
    fn slackware_root_crypt(&self) -> Option<String> {
        // autorewritten
        let layout = self.layout;
        let line = self.fstab_root();
        let spec = line.and_then(|e| e.get_str("spec")).unwrap_or_default();
        let mounted = || {
            let mut mounts = layout.arr(&["storage", "mounts"]).iter();
            let mount = mounts.find(|m| m.get_str("target") == Some("/"))?;
            mount.get_str("device")
        };
        let device = line.and_then(|e| e.get_str("resolves_to"));
        let Some(device) = device.or_else(mounted) else {
            return spec
                .starts_with("/dev/mapper/")
                .then(|| format!("fstab's / is {spec}, on /dev/mapper"));
        };
        let find = |name: &str| {
            let dms = layout.arr(&["storage", "dm_devices"]).iter();
            let mut stack = dms.chain(layout.arr(&["storage", "md_arrays"]));
            stack.find(|d| d.get_str("name") == Some(name))
        };
        let (mut todo, mut seen) = (vec![device], Vec::new());
        while let Some(name) = todo.pop() {
            if seen.contains(&name) {
                continue;
            }
            seen.push(name);
            let Some(d) = find(name) else {
                continue;
            };
            if d.str_at(&["dm", "target"]) == Some("crypt") {
                let name = d.str_at(&["dm", "dm_name"]).unwrap_or(name);
                return Some(format!("fstab's / ({spec}) is on dm-crypt {name}"));
            }
            todo.extend(d.arr_at(&["slaves"]).iter().filter_map(Value::as_str));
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
        // autorewritten
        let output = self.mkinitrd_output();
        // Only / is the initrd's (its init mounts nothing else): another
        // mount --reformat makes again leaves it as it was.
        if self.new_root_type().is_some() {
            return Err(match self.root_reformat() {
                Some((from, to)) => format!(
                    "--reformat makes / {to}, and the initrd mounts it as {from} (its -f) with {from}'s module"
                ),
                None => "--reformat makes / again, of another type than the initrd mounts".into(),
            });
        }
        let Some(command) = self.mkinitrd("command_line") else {
            return Err(format!(
                "the dump has no {MKINITRD_COMMAND_LINE} to say what it was made with"
            ));
        };
        let there = format!("{output} exists");
        let mut evidence = self.layout.arr(&["boot", "initramfs", "evidence"]).iter();
        if !evidence.any(|e| e.as_str() == Some(&there)) {
            return Err(format!(
                "the dump doesn't say {output} was there on the source"
            ));
        }
        let mut words = command.split_whitespace().skip_while(|w| *w != "-k");
        let made_for = words.nth(1);
        let mut was: Vec<&str> = made_for.unwrap_or_default().split(':').collect();
        was.retain(|kernel| !kernel.is_empty());
        was.sort_unstable();
        let mut now = self.mkinitrd_kernels();
        now.sort_unstable();
        if was.is_empty() || was != now {
            return Err(format!(
                "its command's -k ({}) isn't the kernels the dump found with modules ({})",
                made_for.unwrap_or("none"),
                now.join(":")
            ));
        }
        if self.mkinitrd("luksdev").is_some() {
            return Err("it unlocks LUKS (-C)".into());
        }
        let Some(root) = self.mkinitrd("rootdev") else {
            return Err("the dump doesn't say which root it mounts (-r)".into());
        };
        for (flag, device) in [("-r", Some(root)), ("-h", self.mkinitrd("resumedev"))] {
            if let Some(p) = device.filter(|p| kernel_dev_path(p) && !self.boot_name_holds(p)) {
                return Err(format!(
                    "its {flag} {p} won't be that device's name at boot"
                ));
            }
        }
        let (plural, their) = if now.len() == 1 {
            ("", "its")
        } else {
            ("s", "their")
        };
        Ok(format!(
            "mkinitrd's {output} came back as the source made it ({command}), and nothing it was made from changes: the root it mounts, {root}, has that name at boot, its filesystem keeps its type, the kernel{plural} {} kept {their} modules, and LVM, RAID and filesystem UUIDs and names are kept; it isn't made again (mkinitrd would put the rescue's /dev nodes in it and rewrite the system's ld.so.cache)",
            now.join(", ")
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
        // autorewritten
        let files = LdFiles::of(t);
        let trees = if tree.is_some() {
            format!(
                ", and its tree's /dev ({INITRD_TREE}/dev), which mkinitrd fills from the rescue's disks"
            )
        } else {
            String::new()
        };
        let keep = files.keep_script(t, tree.is_some());
        let mut out = vec![Cmd::new(&["sh", "-c", &keep]).why(format!(
            "the restored /etc/ld.so.cache and /var/cache/ldconfig/aux-cache, and their directories' times, kept: mkinitrd's ldconfig rewrites them{trees} (unless a boot stage that didn't end kept them)"
        ))];
        out.extend(inner);
        if let Some(image) = tree {
            out.push(Cmd::new(&["sh", "-c", &repack_script(t, image)]).why(format!(
                "{INITRD_TREE}/dev as the source's tree had it (the source's devices by the source's numbers, not the rescue's), and {image} packed from the tree again, as mkinitrd packs it"
            )));
        }
        out.push(
            Cmd::new(&["sh", "-c", &files.put_back_script()])
                .why("the restored /etc/ld.so.cache and /var/cache/ldconfig/aux-cache put back as they were, with their directories' times"),
        );
        out
    }

    /// The initrd images the Slackware initrd step makes again (mkinitrd's
    /// output, or geninitrd's images), for ELILO's copies on the ESP.
    pub(super) fn slackware_remade(&self, t: &str) -> Vec<String> {
        // autorewritten
        match self.layout.str_at(&["boot", "initramfs", "generator"]) {
            Some("mkinitrd") if self.mkinitrd_cmd(t).is_ok() && self.mkinitrd_kept().is_err() => {
                vec![self.mkinitrd_output().to_string()]
            }
            Some("geninitrd") => {
                let (steps, _) = self.geninitrd_steps(t).unwrap_or_default();
                steps.into_iter().map(|(image, _)| image).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Slackware's initrd step (docs/design/slackware.md): mkinitrd's image
    /// remade (`mkinitrd_cmd`), -current's geninitrd images remade
    /// (`geninitrd_steps`), or nothing when there is none (the huge kernel);
    /// any other generator is refused.
    pub(super) fn slackware_initramfs(&mut self, t: &str) -> Vec<Cmd> {
        match self.layout.str_at(&["boot", "initramfs", "generator"]) {
            Some("mkinitrd") => return self.mkinitrd_step(t),
            Some("geninitrd") => return self.geninitrd_step(t),
            Some("none") => self.notes.push("Slackware: no initrd (no loader configuration names one, and there is no /boot/initrd.gz): nothing is made, and the kernel boots without one, as on the source".into()),
            other => self.problems.push(format!("Slackware: initramfs generator {} isn't one bko-holt load can run (only mkinitrd, geninitrd, or none)", other.unwrap_or("unknown"))),
        }
        Vec::new()
    }

    /// 15.0's: mkinitrd's one image.
    fn mkinitrd_step(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        // LUKS (mkinitrd -C, or a root on /dev/mapper) is out of
        // scope (docs/design/slackware.md): refused, not replayed.
        let root = self.mkinitrd("rootdev");
        let mapped = root.filter(|r| r.starts_with("/dev/mapper/"));
        let luks = match (self.mkinitrd("luksdev"), mapped) {
            (Some(l), _) => Some(format!("-C {l}, root {}", root.unwrap_or_default())),
            (None, Some(root)) => Some(format!("root {root}")),
            (None, None) => self.slackware_root_crypt(),
        };
        if let Some(why) = luks {
            self.problems.push(format!("Slackware: mkinitrd's initrd unlocks LUKS ({why}); bko-holt load doesn't support Slackware on LUKS in this release"));
            return Vec::new();
        }
        let cmd = self.mkinitrd_cmd(t);
        // --reformat of /: the restored initrd mounts the old type, so
        // it must be made again for the new one, or load stops here
        // (reformat.rs refuses what it knows can't be: this is for
        // what it didn't see).
        if let Some(new) = self.new_root_type() {
            let why = match &cmd {
                Err(why) => Some(why.as_str()),
                Ok(_) if self.root_reformat().is_none() => {
                    Some("the reformatted root's old and new types aren't in the layout")
                }
                Ok(_) => None,
            };
            if let Some(why) = why {
                self.problems.push(format!("Slackware: --reformat makes / {new}, but mkinitrd's initrd, which mounts it as the source's type, can't be made again: {why}"));
                return Vec::new();
            }
        }
        let (mut cmd, change) = match (cmd, self.mkinitrd_kept()) {
            (Ok(cmd), Err(change)) => (cmd, change),
            (Ok(_), Ok(why)) | (Err(why), _) => {
                self.notes.push(format!("Slackware: {why}"));
                return Vec::new();
            }
        };
        if let Some(why) = &mut cmd.why {
            *why += &format!("; made again because {change}");
        }
        let command = self.mkinitrd("command_line").unwrap_or_default();
        let microcode = command.split_whitespace().any(|w| w == "-P");
        let tree = (!command.is_empty() && !microcode).then(|| self.mkinitrd_output());
        self.mkinitrd_wrap(t, vec![cmd], tree)
    }

    /// -current's: geninitrd's images.
    fn geninitrd_step(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        // LUKS again: mkinitrd.conf's LUKSDEV, or a root that the
        // command generator would find on dm-crypt.
        let luks = self
            .geninitrd("luksdev")
            .map(|l| format!("{MKINITRD_CONF} has LUKSDEV={l}"));
        if let Some(why) = luks.or_else(|| self.slackware_root_crypt()) {
            self.problems.push(format!("Slackware: geninitrd's initrd unlocks LUKS ({why}); bko-holt load doesn't support Slackware on LUKS in this release"));
            return Vec::new();
        }
        let steps = self.geninitrd_steps(t);
        // --reformat of /: an image that stays mounts the old type
        // (one for a kernel /boot no longer has can't be booted).
        if let Some(new) = self.new_root_type() {
            let why = match &steps {
                Err(why) => Some(format!(
                    "geninitrd's images, which mount it as the source's type, can't be made again: {why}"
                )),
                Ok((_, notes)) => {
                    let stay = notes.iter().filter(|note| !has_no_kernel(note));
                    let stay: Vec<&str> = stay.map(String::as_str).collect();
                    (!stay.is_empty()).then(|| format!("geninitrd's restored images that stay mount it as the source's type: {}", stay.join("; ")))
                }
            };
            if let Some(why) = why {
                self.problems
                    .push(format!("Slackware: --reformat makes / {new}, but {why}"));
                return Vec::new();
            }
        }
        let (steps, notes) = steps.unwrap_or_else(|why| (Vec::new(), vec![why]));
        let notes = notes.iter().map(|note| format!("Slackware: {note}"));
        self.notes.extend(notes);
        let cmds: Vec<Cmd> = steps.into_iter().flat_map(|(_, cmds)| cmds).collect();
        if cmds.is_empty() {
            return cmds;
        }
        self.mkinitrd_wrap(t, cmds, None)
    }

    /// The kernel device names that the restored system goes by, each once
    /// for what names it.
    fn slackware_device_refs(&self) -> Vec<(String, &str)> {
        // autorewritten
        let layout = self.layout;
        let mut refs: Vec<(String, &str)> = Vec::new();
        if let Some(lilo) = layout.v.at(&["boot", "lilo"]) {
            let conf = lilo.get_str("conf").unwrap_or(crate::boot::LILO_CONF);
            refs.extend(conf_devices(conf, lilo));
        }
        for elilo in layout.arr(&["boot", "elilo", "configs"]) {
            refs.extend(conf_devices(
                elilo.get_str("conf").unwrap_or_default(),
                elilo,
            ));
        }
        // The root the initrd mounts (mkinitrd's -r) and the swap it
        // resumes from (-h): made again with them.  And -current's
        // mkinitrd.conf, when geninitrd runs mkinitrd -F with it.
        let initrds = [
            (
                self.mkinitrd("rootdev"),
                "mkinitrd's -r (the initrd's root)".to_string(),
            ),
            (
                self.mkinitrd("resumedev"),
                "mkinitrd's -h (the initrd's resume device)".to_string(),
            ),
            (
                self.geninitrd("rootdev"),
                format!("{MKINITRD_CONF}'s ROOTDEV (the initrd's root)"),
            ),
            (
                self.geninitrd("resumedev"),
                format!("{MKINITRD_CONF}'s RESUMEDEV (the initrd's resume device)"),
            ),
        ];
        refs.extend(initrds.into_iter().filter_map(|(p, what)| Some((what, p?))));
        for line in layout.arr(&["storage", "fstab"]) {
            let (Some(spec), Some(_)) = (line.get_str("spec"), line.get_str("resolves_to")) else {
                continue;
            };
            // A noauto line on a device that isn't one of the source's disks
            // or partitions (Slackware's stock /dev/fd0 /mnt/floppy, a CD
            // drive) isn't mounted at boot and isn't restored: the line is kept
            // as it is, and the mount stage notes it.  A nofail line still
            // mounts at boot, so it is checked like any other.
            let mut options = line.get_str("options").unwrap_or_default().split(',');
            if options.any(|o| o == "noauto") && self.source_of(spec).is_none() {
                continue;
            }
            let file = line.get_str("file").unwrap_or_default();
            refs.push((format!("fstab's {file}"), spec));
        }
        let mut once = Vec::new();
        for named in refs {
            if kernel_dev_path(named.1) && !once.contains(&named) {
                once.push(named);
            }
        }
        once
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
        // autorewritten
        let mut same: Vec<&str> = Vec::new();
        let mut problems = Vec::new();
        for (what, p) in self.slackware_device_refs() {
            match self.name_not_kept(&what, p) {
                Some(problem) => problems.push(problem),
                None if same.contains(&p) => {}
                None => same.push(p),
            }
        }
        let note = (!same.is_empty()).then(|| format!(
            "Slackware: lilo.conf, elilo.conf and fstab name devices by their kernel names ({}), which the target's disks have at boot (the same kind of disk in the same place among the target's, the rescue's own disk left out); they are restored as they are",
            same.join(", ")
        ));
        self.problems.extend(problems);
        self.notes.extend(note);
    }

    /// The problem where the restored system won't have the device that WHAT
    /// names by its kernel name P.
    fn name_not_kept(&self, what: &str, p: &str) -> Option<String> {
        // autorewritten
        let source = self.source_of(p);
        let here = source.and_then(|src| Some((self.names.dev(&src)?, self.boot_place(&src))));
        let Some((here, placed)) = here else {
            return Some(format!(
                "Slackware: {what} names {p}, which isn't on the layout's disks, so the restored system couldn't find it at boot"
            ));
        };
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
        let Some(placed) = placed else {
            // Not on a disk the kernel names by place: its name here.
            return (md_name(&here) != md_name(p)).then(|| format!("Slackware: {what} names {p}, which is {here} here; {tail}: restore onto disks that keep the source's names (a future opt-in to rewrite them, --rename-devices, isn't built)"));
        };
        let Placed {
            class,
            target_class: target,
            boot,
            ..
        } = &placed;
        if boot == placed.disk {
            return None;
        }
        let why = if class != target {
            format!("on a disk of the {target} class, where the source's was of the {class} class")
        } else if fixed_class(target) {
            format!(
                "and the kernel names {target} disks by where they are attached (the controller's number, the slot), not by the order it finds them"
            )
        } else {
            let place = disk_class(boot).map_or(0, |(_, place, _)| place);
            format!(
                "on the {} of the target's {target} disks (the rescue's own disk and any that isn't a target left out), where the source's was the {}",
                place_word(place),
                place_word(placed.place)
            )
        };
        let at_boot = match placed.part {
            Some(number) => part_path(boot, number),
            None => format!("/dev/{boot}"),
        };
        Some(format!(
            "Slackware: {what} names {p}, which is {here} here, {why}, so the restored kernel will call it {at_boot}, not {p}; {tail}: restore onto {class} disks in the source's order (a future opt-in to rewrite them, --rename-devices, isn't built)"
        ))
    }
}
