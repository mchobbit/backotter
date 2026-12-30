//! LILO and ELILO.

use super::Builder;
use super::cmd::{Cmd, safe_target_subpath};
use super::efientries::efi_dedupe;
use super::names::s;
use super::slackware::{kernel_dev_path, md_name};
use crate::json::Value;
use crate::load::shell_quote;

/// The name of the lilo.conf copy `lilo_cmds` runs lilo on: the config's
/// own name with this added, beside it.
const LILO_COPY_SUFFIX: &str = ".bko-holt";

/// lilo 24.2's longest kernel command line (lilo.h's `COMMAND_LINE_SIZE`
/// 512, less its NUL): a longer append= it refuses, a longer line it cuts.
const LILO_CMDLINE_MAX: usize = 511;

/// Whether H is a number as lilo writes root= into the kernel's command
/// line (bsect_common's `root=%x`): 1 to 8 hex digits.
fn lilo_hex(h: &str) -> bool {
    (1..=8).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The block majors a driver that asks for any gets: register_blkdev(0,
/// ..) takes the first free one from 254 down (block/genhd.c), within
/// devices.txt's 240-254 for local use.  `virtio_blk`'s is one, 254 under
/// one kernel and 253 under another, as other such drivers load first.
const DYNAMIC_BLOCK_MAJORS: std::ops::RangeInclusive<u64> = 240..=254;

/// BLOCK_EXT_MAJOR (include/linux/major.h): the extended block major,
/// whose minors the kernel hands out in discovery order (NVMe partitions,
/// sd partitions past 15, mmcblk past 7), so a number in it may name
/// another device on the restored hardware (a second NVMe found first).
const BLOCK_EXT_MAJOR: u64 = 259;

/// Whether lilo's `root=HEX` (glibc's makedev of the device's st_rdev where
/// lilo ran) is the device the source's kernel numbers DEVNO
/// (major, minor), so the map's number alone finds the same / on the
/// restored machine: the same minor, and the same major, or two dynamic
/// majors (`DYNAMIC_BLOCK_MAJORS`) when no other device in the dump
/// (OTHERS, every device's devno, DEVNO's included or not) has HEX's own
/// major:minor, since lilo may have run under another kernel than the one
/// dumped (Slackware's installer: virtio_blk 254 there, 253 under the huge
/// kernel).  The minor is the device's place on its driver's disks (vda2
/// 2, vdb2 18), which a renumbered major keeps.  Never for
/// `BLOCK_EXT_MAJOR`, on either side: its minors are discovery order.
pub(super) fn lilo_hex_is(h: &str, (ma, mi): (u64, u64), others: &[(u64, u64)]) -> bool {
    let Some(n) = lilo_hex(h)
        .then(|| u64::from_str_radix(h, 16).ok())
        .flatten()
    else {
        return false;
    };
    let (hma, hmi) = ((n >> 8) & 0xfff, (n & 0xff) | ((n >> 12) & 0xf_ff00));
    if hma == BLOCK_EXT_MAJOR || ma == BLOCK_EXT_MAJOR || hmi != mi {
        return false;
    }
    hma == ma
        || (DYNAMIC_BLOCK_MAJORS.contains(&hma)
            && DYNAMIC_BLOCK_MAJORS.contains(&ma)
            && !others.contains(&(hma, hmi)))
}

/// Whether lilo writes this root= as a device number (bsect.c's
/// `bsect_common)`: any but `current`, /dev/mapper/..., LABEL= and UUID=,
/// which go through as text.  Only /dev/ paths are rewritten here.
fn lilo_numbers_root(root: &str) -> bool {
    root.starts_with("/dev/") && !root.starts_with("/dev/mapper/")
}

/// boot.lilo's items as written (`lilo_list`'s `key` or `key=value`) back
/// into lilo.conf items.
fn lilo_dump_items(v: &Value) -> Option<Vec<crate::boot::LiloItem>> {
    let a = v.get("options").and_then(Value::as_array)?;
    Some(
        a.iter()
            .filter_map(Value::as_str)
            .map(|o| match o.split_once('=') {
                Some((k, v)) => (k.to_string(), Some(v.to_string())),
                None => (o.to_string(), None),
            })
            .collect(),
    )
}

/// lilo.conf as boot.lilo recorded it (its global items, then each image=
/// or other= with its items, in order), written out again for lilo -C,
/// with `root=DEV` at the end of the append= of each image whose root=
/// (its own, else the global one) lilo would turn into a device number.
/// lilo writes such a root= as the device's major:minor under the rescue
/// kernel, and `virtio_blk`'s major is dynamic (254 under the rescue kernel,
/// 253 under Slackware 15's huge kernel), so a kernel with no initrd would
/// look for another device; the kernel takes the last root= it sees and
/// finds /dev/NAME by itself.  The image gets its own append= with it: the
/// one it has, else the global one it inherits (an image's append= replaces
/// the global one in lilo), so other images, which may have other roots,
/// keep theirs.  Images with literal=, or a root= already in append= or
/// addappend=, are left as they are.  So is STOCK, the image the source
/// booted when its command line is the one lilo makes from a stock
/// lilo.conf, with root= only as the number (`lilo_stock_image`), and its
/// root= has the source's number (NUMBER, below): the map then gives its
/// kernel the source's line, byte for byte, and the source's number, which
/// the restored kernel gives the same device.  A source whose line also
/// has a root= by name (Slackware's installer as the test guests' bootstrap
/// runs it, or a map from an earlier bko-holt load) gets it again.
///
/// lilo also opens the devices boot=, disk=, root=, table=,
/// raid-extra-boot= and other= name when it runs, in the rescue, where the
/// source's names may be other disks (the rescue's own /dev/vda while the
/// target is /dev/vdb): RESCUE gives the name the rescue has for a source
/// device when it differs, and the copy names that one in each of them,
/// global or a section's, and in each other= section's device.  The
/// kernel's root= by name stays the source's, the name it has at boot
/// (Decision 5).
///
/// lilo writes a root= it numbers into the map, as the kernel's
/// `root=HEX` (bsect.c's `bsect_common`: `root=%x` of the device's `st_rdev`),
/// so under the rescue kernel it would store the rescue's number for the
/// target's partition (fe12 for /dev/vdb2), not the source's.  NUMBER
/// gives the number the source's map has for a source device, as lilo.conf
/// takes it (`0xfe02`: `dev_number`'s stat fails on it, and `to_number`'s
/// strtol(..., 0) reads it); the copy's root= is that, wherever it has one,
/// so the map stores the source's.  Without one it is renamed as above,
/// and an image with literal= and no root= in it, whose kernel would take
/// the number lilo writes, is refused when its root= is renamed.
/// Ok(None) when the copy would change nothing, else the copy; Err when
/// the copy couldn't say what the user's file says, or lilo would refuse
/// it.
pub(super) fn lilo_root_copy(
    lilo: &Value,
    rescue: &dyn Fn(&str) -> Option<String>,
    number: &dyn Fn(&str) -> Option<String>,
    stock: Option<&Value>,
) -> Result<Option<LiloCopy>, String> {
    use crate::boot::lilo_get;
    let conf = s(lilo, "conf").unwrap_or_else(|| crate::boot::LILO_CONF.into());
    let Some(mut global) = lilo_dump_items(lilo) else {
        return Err(format!(
            "the dump's boot.lilo doesn't keep {conf}'s items (options), so bko-holt can't write the copy of it lilo runs on"
        ));
    };
    let g = |k: &str| lilo_get(&global, k).map(str::to_string);
    let flag = |its: &[crate::boot::LiloItem], k: &str| {
        its.iter().chain(global.iter()).any(|(x, _)| x == k)
    };
    let mut sections: Vec<(String, String, Vec<crate::boot::LiloItem>)> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    let mut renamed: Vec<String> = Vec::new();
    let mut numbered: Vec<String> = Vec::new();
    let mut unnamed: Vec<String> = Vec::new();
    for img in lilo
        .get("images")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let kind = s(img, "kind").unwrap_or_else(|| "image".into());
        let path = s(img, "path").unwrap_or_default();
        let Some(mut its) = lilo_dump_items(img) else {
            return Err(format!(
                "the dump's boot.lilo doesn't keep the items of {conf}'s {kind}={path} (options), so bko-holt can't write the copy of it lilo runs on"
            ));
        };
        let root = lilo_get(&its, "root")
            .map(str::to_string)
            .or_else(|| g("root"));
        let has_root = |t: Option<&str>| {
            t.unwrap_or("")
                .split_whitespace()
                .any(|w| w.starts_with("root="))
        };
        if let Some(root) = root.clone().filter(|r| {
            kind == "image" && lilo_numbers_root(r) && lilo_get(&its, "literal").is_none()
        }) {
            let own = its.iter().rposition(|(k, _)| k == "append");
            let append = match own {
                Some(i) => its[i].1.clone(),
                None => g("append"),
            };
            // The source booted it with lilo's line from a stock lilo.conf
            // (root= only as the number), and the copy gives lilo that
            // number: the map gets the source's line as it was.
            let as_source =
                stock == Some(img) && kernel_dev_path(root.trim()) && number(root.trim()).is_some();
            if as_source && !has_root(append.as_deref()) && !has_root(lilo_get(&its, "addappend")) {
                let label = lilo_get(&its, "label").unwrap_or(&path).to_string();
                unnamed.push(format!("{label}: root={}", md_name(&root)));
            } else if !has_root(append.as_deref()) && !has_root(lilo_get(&its, "addappend")) {
                let dev = md_name(&root);
                let new = match append.as_deref() {
                    Some(a) if !a.trim().is_empty() => format!("{a} root={dev}"),
                    _ => format!("root={dev}"),
                };
                // The line lilo makes (bsect_common): [ro ][rw ]root=HEX
                // [ramdisk=N ]APPEND [ADDAPPEND], less a last space; the
                // device number at its longest, 8 hex digits.
                let mut line = String::new();
                if flag(&its, "read-only") {
                    line += "ro ";
                }
                if flag(&its, "read-write") {
                    line += "rw ";
                }
                line += "root=ffffffff ";
                if let Some(r) = lilo_get(&its, "ramdisk")
                    .map(str::to_string)
                    .or_else(|| g("ramdisk"))
                {
                    line += &format!("ramdisk={r} ");
                }
                line += &new;
                line.push(' ');
                line += lilo_get(&its, "addappend").unwrap_or("");
                let n = line.strip_suffix(' ').unwrap_or(&line).len();
                let label = lilo_get(&its, "label").unwrap_or(&path).to_string();
                if n > LILO_CMDLINE_MAX {
                    return Err(format!(
                        "{conf}'s image {label} would have a kernel command line of up to {n} characters with root={dev} added to its append=, over lilo's {LILO_CMDLINE_MAX}; bko-holt adds it because lilo writes root={root} as the device's number under the rescue kernel, which the restored kernel may number otherwise"
                    ));
                }
                match own {
                    Some(i) => its[i].1 = Some(new),
                    None => its.push(("append".into(), Some(new))),
                }
                added.push(format!("{label}: root={dev}"));
            }
        }
        // literal= replaces the whole command line: with no root= in it the
        // kernel takes the device number lilo writes for root=, which lilo
        // would take from the rescue's device of the target's name here, a
        // number the restored kernel needn't give it.
        if let (Some(lit), Some(root)) = (
            lilo_get(&its, "literal").filter(|_| kind == "image"),
            root.as_deref(),
        ) {
            if !has_root(Some(lit))
                && lilo_numbers_root(root)
                && kernel_dev_path(root)
                && rescue(root).is_some()
                && number(root).is_none()
            {
                let label = lilo_get(&its, "label").unwrap_or(&path);
                return Err(format!(
                    "{conf}'s image {label} has literal= with no root= in it, so its kernel finds / by the device number lilo writes for root={root}, which lilo would take here from the rescue's name for the target's disk (a number the restored kernel needn't give it); bko-holt can't give that image root= by name"
                ));
            }
        }
        sections.push((kind, path, its));
    }
    // Every device lilo opens when it runs, here in the rescue, as the
    // rescue names the target's: boot= (the disk whose MBR it writes),
    // disk= (one it describes), root= (whose number it writes; the kernel
    // finds / by root= by name in append=, the source's, when it has one),
    // table= (an other= section's partition table), raid-extra-boot='s
    // disks, and each other= section's device (whose boot sector it
    // chain-loads).  PREFIX names a section's item.
    let mut rename =
        |prefix: &str, its: &mut Vec<crate::boot::LiloItem>, other: Option<&mut String>| {
            if let Some(path) = other.filter(|p| kernel_dev_path(p)) {
                if let Some(r) = rescue(path) {
                    let line = format!("{prefix}other={path} as {r}");
                    if !renamed.contains(&line) {
                        renamed.push(line);
                    }
                    *path = r;
                }
            }
            for (k, v) in its.iter_mut().filter(|(k, _)| {
                matches!(
                    k.as_str(),
                    "root" | "boot" | "disk" | "table" | "raid-extra-boot"
                )
            }) {
                let Some(old) = v.clone() else { continue };
                let key: &str = k;
                // root=: the source's number, which lilo writes as it is.
                if let Some(n) = Some(old.trim())
                    .filter(|t| key == "root" && kernel_dev_path(t) && lilo_numbers_root(t))
                    .and_then(number)
                {
                    let line = format!("{prefix}root={old} as {n}");
                    if !numbered.contains(&line) {
                        numbered.push(line);
                    }
                    *v = Some(n);
                    continue;
                }
                let one = |d: &str| {
                    let t = d.trim();
                    (kernel_dev_path(t) && (key != "root" || lilo_numbers_root(t)))
                        .then(|| rescue(t))
                        .flatten()
                        .unwrap_or_else(|| d.to_string())
                };
                let new = if key == "raid-extra-boot" {
                    old.split(',').map(one).collect::<Vec<_>>().join(",")
                } else {
                    one(&old)
                };
                if new == old {
                    continue;
                }
                let line = format!("{prefix}{k}={old} as {new}");
                if !renamed.contains(&line) {
                    renamed.push(line);
                }
                *v = Some(new);
            }
        };
    for (kind, path, its) in &mut sections {
        let label = lilo_get(its, "label").unwrap_or(path.as_str()).to_string();
        rename(
            &format!("{label}'s "),
            its,
            (kind == "other").then_some(path),
        );
    }
    rename("", &mut global, None);
    if added.is_empty() && renamed.is_empty() && numbered.is_empty() && unnamed.is_empty() {
        return Ok(None);
    }
    // lilo_items reads no escapes or variables, so an item with a quote, a
    // backslash or a $ (lilo expands $VAR) may not be what lilo read; and
    // password="" keeps the passwords in CONF.shs, named after the config
    // lilo runs on, which the copy's name would miss.
    let all = global
        .iter()
        .chain(sections.iter().flat_map(|(_, _, its)| its.iter()));
    for (k, v) in all {
        if k == "password" && v.as_deref() == Some("") {
            return Err(format!(
                "{conf} has password=\"\", whose passwords lilo keeps in {conf}.shs, beside the config it runs on; bko-holt runs lilo on a copy of {conf} (to give the kernel root= by name) and doesn't support that"
            ));
        }
    }
    let odd = |t: &str| t.contains(['"', '\\', '$']);
    let mut bad = global
        .iter()
        .chain(sections.iter().flat_map(|(_, _, its)| its.iter()))
        .map(|(k, v)| (k.as_str(), v.as_deref()))
        .chain(
            sections
                .iter()
                .map(|(k, p, _)| (k.as_str(), Some(p.as_str()))),
        );
    if let Some((k, v)) = bad.find(|(k, v)| odd(k) || v.is_some_and(odd)) {
        return Err(format!(
            "{conf}'s {k}{} has a quote, backslash or $, which bko-holt can't write into the copy of {conf} it runs lilo on (to give the kernel root= by name, and lilo the target's disks by the rescue's names) as lilo reads it",
            v.map(|v| format!("={v}")).unwrap_or_default()
        ));
    }
    let item = |(k, v): &crate::boot::LiloItem| match v {
        Some(v) => format!("{k}=\"{v}\"\n"),
        None => format!("{k}\n"),
    };
    let copy = LiloCopy {
        text: String::new(),
        added,
        renamed,
        numbered,
        unnamed,
    };
    let mut text = format!(
        "# bko-holt load: {conf} {}; lilo is run on this copy, then it is removed\n",
        copy.what()
    );
    text.extend(global.iter().map(item));
    for (kind, path, its) in &sections {
        text += &format!("{kind}=\"{path}\"\n");
        text.extend(its.iter().map(|i| format!("  {}", item(i))));
    }
    Ok(Some(LiloCopy { text, ..copy }))
}

/// `lilo_root_copy`'s copy of lilo.conf: its text, each `LABEL: root=DEV`
/// added to an append=, each device named as the rescue names it
/// (`boot=/dev/vda as /dev/vdb`), each root= given as the source's
/// device number (`Linux's root=/dev/vda2 as 0xfe02`), and each
/// `LABEL: root=DEV` not added, as the source's command line has none.
#[derive(Debug, PartialEq)]
pub(super) struct LiloCopy {
    pub(super) text: String,
    pub(super) added: Vec<String>,
    pub(super) renamed: Vec<String>,
    pub(super) numbered: Vec<String>,
    pub(super) unnamed: Vec<String>,
}

impl LiloCopy {
    /// What the copy changes, as its first line and the plan say it.
    fn what(&self) -> String {
        let mut w = Vec::new();
        if !self.added.is_empty() {
            w.push(format!(
                "with root= by name added to append= ({})",
                self.added.join(", ")
            ));
        }
        if !self.renamed.is_empty() {
            w.push(format!(
                "with the devices lilo opens named as the rescue names the target's ({})",
                self.renamed.join(", ")
            ));
        }
        if !self.numbered.is_empty() {
            w.push(format!(
                "with root= as the device number the source's map has ({})",
                self.numbered.join(", ")
            ));
        }
        if !self.unnamed.is_empty() {
            w.push(format!(
                "with no root= by name added to append= where the source's command line has none ({})",
                self.unnamed.join(", ")
            ));
        }
        w.join(" and ")
    }
}

impl Builder<'_> {
    /// The source's kernel command line as the dump recorded it, word by
    /// word (boot.cmdline.words; none in a dump that has no boot.cmdline).
    fn cmdline_words(&self) -> Vec<&str> {
        self.layout
            .arr(&["boot", "cmdline", "words"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .collect()
    }

    /// The image of the dump's boot.lilo the source booted: LILO is the
    /// loader, and the image's label (else its file's name) is the command
    /// line's BOOT_IMAGE=.  None when the dump says neither.
    fn lilo_booted(&self) -> Option<&Value> {
        let words = self.cmdline_words();
        let booted = words
            .iter()
            .find_map(|w| w.strip_prefix("BOOT_IMAGE="))
            .filter(|_| self.layout.str_at(&["boot", "loader", "name"]) == Some("lilo"))?;
        self.layout
            .v
            .at(&["boot", "lilo", "images"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|i| {
                s(i, "kind").as_deref() != Some("other")
                    && s(i, "label")
                        .or_else(|| {
                            s(i, "path").and_then(|p| p.rsplit('/').next().map(str::to_string))
                        })
                        .as_deref()
                        == Some(booted)
            })
    }

    /// The image the source booted (`lilo_booted`) when its command line
    /// is the one lilo makes from a stock lilo.conf: one root=, lilo's
    /// `root=HEX` (bsect_common's), and no root= by name after it, as
    /// Slackware's own lilo writes it after a kernel update.  For
    /// `lilo_root_copy`, which then adds no root= by name to its append=,
    /// so the map's number alone finds /.  So HEX must be the device the
    /// image's root= names now (`lilo_hex_is`): lilo.conf's root= changed
    /// and lilo run again, with the dump taken before the reboot, the line
    /// still has the old device's number, which the copy would keep.
    /// None when the dump has no command line (an older dump, or one with
    /// no boot.cmdline), the line has a root= by name, or HEX can't be
    /// checked against the dump's devno, isn't that device, or is in major
    /// 259, whose minors are discovery order: root= by name is added as
    /// before.
    fn lilo_stock_image(&self) -> Option<&Value> {
        let roots: Vec<&str> = self
            .cmdline_words()
            .into_iter()
            .filter_map(|w| w.strip_prefix("root="))
            .collect();
        let [h] = roots.as_slice() else {
            return None;
        };
        let image = self.lilo_booted()?;
        let root = s(image, "root").or_else(|| {
            self.layout
                .str_at(&["boot", "lilo", "root"])
                .map(str::to_string)
        })?;
        let root = root.trim();
        (kernel_dev_path(root) && lilo_numbers_root(root))
            .then(|| self.source_devno(root))
            .flatten()
            .filter(|&d| {
                let all: Vec<(u64, u64)> = self.dump_devnos().into_iter().map(|(_, d)| d).collect();
                lilo_hex_is(h, d, &all)
            })
            .map(|_| image)
    }

    /// The device number the source's /boot/map has for lilo.conf's root=
    /// source device P, as lilo.conf takes a number (`0xfe02`), for
    /// `lilo_root_copy`.  The source's lilo wrote it where it ran, which may
    /// not be the source's own kernel (Slackware's installer runs lilo
    /// under its own, where `virtio_blk` is 254, and the huge kernel's is
    /// 253), so the booted image's is read back from the source's command
    /// line, where LILO put it (`BOOT_IMAGE=Linux ro root=fe02 ...`), for
    /// every root= naming that image's device.  Another device's is the one
    /// the source's kernel gave it (the dump's devno), what the source's
    /// lilo would write when run there.  None when the dump has neither.
    fn lilo_root_number(&self, p: &str) -> Option<String> {
        let words = self.cmdline_words();
        let lilo = self.layout.v.at(&["boot", "lilo"])?;
        let root = self
            .lilo_booted()
            .and_then(|i| s(i, "root").or_else(|| s(lilo, "root")));
        // bsect_common's `root=%x`, the first root= on the line: after it
        // only the append= the user gave.
        let hex = words
            .iter()
            .find_map(|w| w.strip_prefix("root="))
            .filter(|h| lilo_hex(h));
        if let (Some(r), Some(h)) = (root, hex) {
            if md_name(&r) == md_name(p) {
                return Some(format!("0x{}", h.to_ascii_lowercase()));
            }
        }
        let (ma, mi) = self.source_devno(p)?;
        // glibc's makedev, as lilo's int st_rdev holds it.
        (ma <= 0xfff && mi <= 0xf_ffff)
            .then(|| format!("0x{:x}", ((mi & 0xf_ff00) << 12) | (ma << 8) | (mi & 0xff)))
    }

    /// The major:minor the source's kernel gave source device P (a kernel
    /// name), from the dump's devno; None when the dump has none for it.
    fn source_devno(&self, p: &str) -> Option<(u64, u64)> {
        let src = self
            .names
            .src_of_path(&md_name(p))
            .or_else(|| self.names.src_of_path(p))?;
        self.dump_devnos()
            .into_iter()
            .find(|(n, _)| *n == src)
            .map(|(_, d)| d)
    }

    /// LILO (BIOS): `lilo -t -v` (a check that writes nothing), then
    /// `lilo -v`, which writes the MBR of boot= and /boot/map.  Only boot=
    /// a whole disk: LILO in a partition's boot sector is refused by name.
    /// When an image's root= is a /dev/ name lilo would write as a device
    /// number, or a device lilo opens (boot=, disk=, root=, other=, ...) is
    /// one the rescue names otherwise (`lilo_root_copy`), both run with -C on
    /// a copy of lilo.conf
    /// that gives lilo root= as the source's number and the rescue's names,
    /// and the kernel root= by name too unless the source booted that image
    /// with lilo's stock line (`lilo_stock_image`), removed after; the
    /// user's lilo.conf stays as restored.
    pub(super) fn lilo_cmds(&mut self, t: &str) -> Vec<Cmd> {
        let Some(lilo) = self
            .layout
            .v
            .at(&["boot", "lilo"])
            .filter(|v| !v.is_null())
            .cloned()
        else {
            self.problems.push(format!(
                "LILO: the dump has no {} (boot.lilo), so lilo has nothing to install from",
                crate::boot::LILO_CONF
            ));
            return Vec::new();
        };
        let conf = s(&lilo, "conf").unwrap_or_else(|| crate::boot::LILO_CONF.into());
        // The copy is written, and removed, at {t}{conf}.bko-holt from
        // outside the chroot, while the host's /dev, /proc, /sys and /run
        // are bound onto the target's: CONF must be the one file the dump
        // ever keeps, /etc/lilo.conf (ext-audit 001).
        if conf != crate::boot::LILO_CONF {
            self.problems.push(format!(
                "LILO: the dump's boot.lilo.conf {conf:?} isn't {}, the only one bko-holt dump keeps, so bko-holt won't write a copy of it in the restored system",
                crate::boot::LILO_CONF
            ));
            return Vec::new();
        }
        match s(&lilo, "boot") {
            None => self.problems.push(format!("LILO: {conf} has no boot=, so lilo would write to the root partition's boot sector; bko-holt load supports LILO in a disk's MBR only (boot=/dev/DISK)")),
            Some(b) => match self.names.src_of_path(&b) {
                Some(n) if self.layout.disks.iter().any(|d| d.name == n) => {}
                Some(n) => self.problems.push(format!(
                    "LILO: {conf} has boot={b}, partition {n}: LILO in a partition's boot sector (with another loader in the MBR) isn't supported in this release, only boot= a whole disk"
                )),
                None => self.problems.push(format!("LILO: {conf} has boot={b}, which isn't one of the layout's disks")),
            },
        }
        // lilo resolves boot= and disk= on this machine: a link
        // (/dev/disk/by-id/...) could name the source's disk, still
        // attached, and lilo would write its MBR.  Only kernel names, which
        // slackware_device_names checks against the target.
        let mut named: Vec<String> = s(&lilo, "boot")
            .into_iter()
            .map(|b| format!("boot={b}"))
            .collect();
        named.extend(
            lilo.get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|o| o.starts_with("disk="))
                .map(str::to_string),
        );
        for n in named {
            let p = n.split_once('=').map_or("", |(_, p)| p);
            if !kernel_dev_path(p) {
                self.problems.push(format!("LILO: {conf} has {n}, not a kernel device name: lilo would resolve it on this machine, where it may name another disk than the target (the source's, still attached); bko-holt load supports only names like /dev/vda there"));
            }
        }
        // lilo opens boot=, disk=, root= and other= here, not at boot.
        let rescue = |p: &str| self.rescue_name(p);
        let number = |p: &str| self.lilo_root_number(p);
        let stock = self.lilo_stock_image();
        // lilo keeps the boot sector it overwrites in /boot/boot.NNNN, NNNN
        // boot='s device number here (the rescue's vdb, FE10), a file the
        // source doesn't have; the source's own backup came back with
        // /boot.  -S sets force-backup=, which lilo takes before any
        // backup= or force-backup= in the config (lilo.c, raid.c), and
        // make_backup writes nothing to /dev/null (a 1:3 character device).
        let nb = "-S /dev/null: no backup of the boot sector it overwrites, which lilo would name /boot/boot.NNNN after boot='s device number in the rescue, a file the source never had (its own came back with /boot)";
        match lilo_root_copy(&lilo, &rescue, &number, stock) {
            Err(p) => {
                self.problems.push(format!("LILO: {p}"));
                Vec::new()
            }
            Ok(None) => vec![
                Cmd::new(&["chroot", t, "lilo", "-S", "/dev/null", "-t", "-v"]).why(format!("LILO: {conf} checked against the restored kernels; nothing is written (-t)")),
                Cmd::new(&["chroot", t, "lilo", "-S", "/dev/null", "-v"]).why(format!("LILO: the MBR and /boot/map (the restored kernels' sectors), as lilo writes them; {nb}")),
            ],
            Ok(Some(c)) => {
                let copy = format!("{conf}{LILO_COPY_SUFFIX}");
                let mut why = Vec::new();
                if !c.added.is_empty() {
                    why.push(format!(
                        "with root= by name at the end of append= ({}): lilo writes root=/dev/... as the major:minor the rescue kernel gives it, and virtio_blk's major is dynamic, so the restored kernel would look for another device",
                        c.added.join(", ")
                    ));
                }
                if !c.renamed.is_empty() {
                    why.push(format!(
                        "with the target's disks by the names the rescue gives them ({}): lilo opens those devices here, where the source's names may be other disks (the rescue's own), and the restored kernel still finds / by the source's",
                        c.renamed.join(", ")
                    ));
                }
                if !c.numbered.is_empty() {
                    why.push(format!(
                        "with root= as the device number the source's map has ({}): lilo writes a root=/dev/... into the map as the number the rescue kernel gives that device, here the target's, and a number as it is",
                        c.numbered.join(", ")
                    ));
                }
                if !c.unnamed.is_empty() {
                    why.push(format!(
                        "with no root= by name added to append= ({}): the source booted it with lilo's line from {conf} as it is, root= only as that number, which the restored kernel gives the same device, so the map gives it the source's line",
                        c.unnamed.join(", ")
                    ));
                }
                vec![
                    // 0600: lilo.conf can hold password=.
                    Cmd::write_file(&format!("{t}{copy}"), c.text).private().why(format!("LILO: {conf} copied {}; {conf} stays as restored", why.join(", and "))),
                    Cmd::new(&["chroot", t, "lilo", "-C", &copy, "-S", "/dev/null", "-t", "-v"]).why(format!("LILO: {copy} checked against the restored kernels; nothing is written (-t)")),
                    Cmd::new(&["chroot", t, "lilo", "-C", &copy, "-S", "/dev/null", "-v"]).why(format!("LILO: the MBR and /boot/map (the restored kernels' sectors), as lilo writes them from {copy}; {nb}")),
                    Cmd::new(&["rm", "-f", &format!("{t}{copy}")]).why(format!("LILO: {copy} removed; the map is written")),
                ]
            }
        }
    }

    /// ELILO (UEFI): nothing installed.  After the mkinitrd step, the new
    /// image is copied over each ESP initrd that was a copy of it on the
    /// source (EFI/Slackware's, and EFI/BOOT's), beside a kernel that is a
    /// /boot kernel's copy; an ESP kernel that is no /boot kernel's copy
    /// gets a note.  --removable copies the ESP's ELILO directory to
    /// EFI/BOOT, elilo.efi as BOOTX64.EFI, unless the fallback is there.
    pub(super) fn elilo_cmds(&mut self, t: &str) -> Vec<Cmd> {
        let confs = self.layout.arr(&["boot", "elilo", "configs"]).to_vec();
        if confs.is_empty() {
            self.problems.push("ELILO: the dump found no elilo.conf on an ESP (boot.elilo), so there is nothing to boot".into());
            return Vec::new();
        }
        self.notes.push("ELILO: elilo.efi, elilo.conf, the kernel and the initrd came back with the ESP; nothing to install".into());
        // The images the initrd step remade, if it did.
        let remade = self.slackware_remade(t);
        let mut out = Vec::new();
        for c in &confs {
            let mnt = s(c, "mounted_at")
                .filter(|m| safe_target_subpath(m))
                .unwrap_or_else(|| "/boot/efi".into());
            let conf = s(c, "conf").unwrap_or_default();
            for img in c
                .get("images")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let file = s(img, "file").unwrap_or_default();
                let kernel = s(img, "same_as");
                if kernel.is_none() {
                    self.notes.push(format!(
                        "ELILO: {conf}'s image {file} is a copy of no /boot kernel (the source was upgraded and eliloconfig not run): the restored machine boots the same old kernel the source did, with the ESP's initrd as restored"
                    ));
                    continue;
                }
                let Some(ifile) = s(img, "initrd_file") else {
                    continue;
                };
                if remade.is_empty() {
                    continue;
                }
                let Some(new) = s(img, "initrd_same_as").filter(|i| remade.contains(i)) else {
                    self.notes.push(format!("ELILO: {ifile} on the ESP wasn't a copy of {} on the source; it stays as restored", remade.join(" or ")));
                    continue;
                };
                let (src, dst) = (
                    format!("{t}{new}"),
                    format!("{t}{}/{ifile}", mnt.trim_end_matches('/')),
                );
                out.push(Cmd::new(&["cp", &src, &dst]).why(format!(
                    "ELILO: the remade {new} over the ESP's {ifile}, as eliloconfig copies it"
                )));
                out.push(Cmd::new(&["touch", "-r", &src, &dst]));
            }
        }
        if self.opts.removable {
            let main = confs.iter().find(|c| {
                s(c, "dir").is_some_and(|d| !d.eq_ignore_ascii_case("EFI/BOOT"))
                    && s(c, "loader").is_some()
            });
            match main {
                Some(c) => {
                    let mnt = s(c, "mounted_at")
                        .filter(|m| safe_target_subpath(m))
                        .unwrap_or_else(|| "/boot/efi".into());
                    let esp = format!("{t}{}", mnt.trim_end_matches('/'));
                    let dir = s(c, "dir").unwrap_or_default();
                    let loader = s(c, "loader").unwrap_or_default();
                    let name = loader.rsplit('/').next().unwrap_or("elilo.efi").to_string();
                    let (from, to) = (
                        shell_quote(&format!("{esp}/{dir}")),
                        shell_quote(&format!("{esp}/EFI/BOOT")),
                    );
                    let fb = self.boot_names().fallback_file;
                    out.push(
                        Cmd::new(&["sh", "-c", &format!("[ -e {to}/{fb} ] || {{ mkdir -p {to} && cp -r {from}/. {to}/ && mv {to}/{} {to}/{fb}; }}", shell_quote(&name))])
                            .why(format!("--removable: {dir} at the fallback path too, {name} as {fb} (ELILO reads the elilo.conf beside itself)")),
                    );
                }
                None => self.notes.push(
                    "--removable: ELILO is at the fallback path (EFI/BOOT) only already".into(),
                ),
            }
        }
        out
    }

    /// ELILO's boot entry, as eliloconfig makes it (label Slackware, the
    /// loader EFI/Slackware/elilo.efi), when `efi_entries` made none for an
    /// elilo.efi: the test guests' NVRAM is blank, and they boot the
    /// fallback path.  Last, so that it comes first in `BootOrder`.
    pub(super) fn elilo_entry(&mut self) -> Vec<Cmd> {
        let order: Vec<String> = self
            .layout
            .v
            .at(&["boot", "efi", "boot_order"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        let on_layout = |part: &str| {
            self.layout
                .disks
                .iter()
                .any(|d| d.parts.iter().any(|p| p.name == part))
        };
        let made = self
            .layout
            .arr(&["boot", "efi", "entries"])
            .iter()
            .any(|e| {
                s(e, "number").is_some_and(|n| order.contains(&n))
                    && s(e, "file").is_some_and(|f| {
                        f.replace('/', "\\")
                            .to_ascii_lowercase()
                            .ends_with("\\elilo.efi")
                    })
                    && e.at(&["partition", "device"])
                        .and_then(Value::as_str)
                        .is_some_and(on_layout)
            });
        if made {
            return Vec::new();
        }
        let confs = self.layout.arr(&["boot", "elilo", "configs"]).to_vec();
        let Some(c) = confs.iter().find(|c| {
            s(c, "dir").is_some_and(|d| !d.eq_ignore_ascii_case("EFI/BOOT"))
                && s(c, "loader").is_some()
        }) else {
            self.notes.push("ELILO: only at the fallback path (EFI/BOOT), so no boot entry is made: the firmware boots it as removable media".into());
            return Vec::new();
        };
        let part = s(c, "device").unwrap_or_default();
        let Some((disk, num)) = self.layout.disks.iter().find_map(|d| {
            d.parts
                .iter()
                .find(|p| p.name == part)
                .map(|p| (d.name.clone(), p.number))
        }) else {
            self.notes.push(format!(
                "ELILO: its ESP {part} isn't on the layout's disks; no boot entry made"
            ));
            return Vec::new();
        };
        let Some(tgt) = self.names.mapping.target_of(&disk) else {
            return Vec::new();
        };
        let loader = format!(
            "\\{}",
            s(c, "loader").unwrap_or_default().replace('/', "\\")
        );
        vec![
            efi_dedupe(&format!("/dev/{tgt}"), num, &loader),
            Cmd::new(&[
                "efibootmgr",
                "--quiet",
                "--create",
                "--disk",
                &format!("/dev/{tgt}"),
                "--part",
                &num.to_string(),
                "--label",
                "Slackware",
                "--loader",
                &loader,
            ])
            .why("ELILO: the boot entry eliloconfig makes (the source's NVRAM had none for it)"),
        ]
    }
}
