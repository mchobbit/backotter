//! `ZFSBootMenu` (docs/design/zfsbootmenu.md): how dump tells that an EFI
//! image on an ESP is `ZFSBootMenu`'s, and what it records of the image and
//! of the boot environments it chooses among (boot.zfsbootmenu).
//!
//! A `ZFSBootMenu` image is a Linux unified kernel image: a PE file built on
//! systemd's EFI stub, with the sections `.osrel`, `.cmdline`, `.initrd`
//! and `.linux` (the v3.1.0 release EFI: also `.sbat`, `.sdmagic`
//! "#### `LoaderInfo`: systemd-stub 256.6 ####", and an embedded command
//! line "quiet loglevel=0 nomodeset").  Nothing in it says `ZFSBootMenu` in
//! plain bytes: its `.osrel` is the build system's os-release (the release
//! image's says Void Linux, as generate-zbm copies the host's
//! /etc/os-release), and its menu's scripts are in the zstd-compressed
//! initramfs.  So a unified kernel image on an ESP, a `.efi` file under its
//! EFI/, is taken for `ZFSBootMenu` when one of these holds (the first that
//! does is its `why`):
//!
//! - its `.osrel` names `ZFSBootMenu` (a build that says so);
//! - its path on the ESP is in a directory `ZBM` or `zfsbootmenu` (the
//!   guides' `EFI/ZBM/VMLINUZ.EFI`, generate-zbm's `EFI/zbm`), or its file
//!   name starts with `zfsbootmenu` (the release's file name);
//! - its embedded command line has a `zbm.` argument;
//! - the running system's / is a ZFS boot environment (`crate::zfs_be`'s
//!   `ZFSBootMenu` rule) and the embedded command line names no `root=`: a
//!   distribution's own unified image must say where its root is;
//! - it is a byte copy (`esp_inventory`'s `same_as`) of one of the above,
//!   whatever its own name and place.
//!
//! Its version is recorded only when its `.osrel` names `ZFSBootMenu`; the
//! release image's identity is its SHA-256 (the whole file streamed, null
//! when it can't be read), with its kernel's version (the bzImage's own
//! string) and stub beside it.
//!
//! The boot environments are those `crate::zfs_be::list` finds by
//! `ZFSBootMenu`'s rule, each with the kernels and initramfs files in its
//! own /boot, which `ZFSBootMenu` boots from: the booted one's from the
//! running tree; those of one mounted somewhere else than at / from there
//! (`mounted_boot`); an inactive one's through a private read-only mount
//! under /run/bko-holt, unmounted at once (as
//! `crate::boot::read_unmounted_esp` reads an ESP).  A BE whose key isn't
//! loaded can't be read:
//! `crate::zfs_be::backup_sources` already warns of it, and its entry says
//! `read: false`.

use crate::json::{Obj, Value};
use crate::mounts::{self, Mount};
use crate::sys::{RUN_DIR, RoMountWords, Sys, safe_name};
use crate::zfs_be::{BootEnv, Rule};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// `ZFSBootMenu`'s per-BE kernel command line (user property).
pub(crate) const COMMANDLINE: &str = "org.zfsbootmenu:commandline";

/// One section of a PE image: its name, where its bytes are in the file
/// and how many there are (the smaller of its virtual and raw sizes).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Section {
    pub name: String,
    pub offset: u64,
    pub size: u64,
}

/// The number at AT of B; None past its end (`crate::bytes`' give 0).
fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

/// Where a file's first bytes say its PE header is.
const PE_AT: usize = 0x3c;

/// The PE header up to its optional part: the signature and COFF's header.
const PE_HEADER: usize = 24;

/// An entry of the section table.
const PE_ENTRY: usize = 40;

/// The most sections a PE image may have: Windows' loader's limit, and
/// all `pe_sections` reads (a real unified image has 6 to 15).
const PE_MAX_SECTIONS: usize = 96;

/// Where in the file the section table starts (after the PE header's
/// optional part) and how many entries it has.  HEADER: the bytes at PE,
/// the PE header's place.
fn section_table(pe: usize, header: &[u8]) -> Option<(usize, usize)> {
    let count = le16(header, 6)?.into();
    let optional = usize::from(le16(header, 20)?);
    Some((pe + PE_HEADER + optional, count))
}

/// The section table of a PE image from its first bytes (`head`, which
/// must reach the end of the table): None when it isn't one, has more
/// than `PE_MAX_SECTIONS` sections, or `head` stops short of its table.
pub(crate) fn pe_sections(head: &[u8]) -> Option<Vec<Section>> {
    // autorewritten
    let pe = le32(head, PE_AT)? as usize;
    let header = head.get(pe..)?;
    if !head.starts_with(b"MZ") || !header.starts_with(b"PE\0\0") {
        return None;
    }
    let (table, count) = section_table(pe, header)?;
    if count > PE_MAX_SECTIONS {
        return None;
    }
    let mut sections = Vec::with_capacity(count);
    for i in 0..count {
        let entry = head.get(table + PE_ENTRY * i..)?.first_chunk()?;
        sections.push(section(entry)?);
    }
    Some(sections)
}

/// The section that an entry of the table describes.  Its raw size is
/// rounded up to the file's alignment; its virtual size is the exact one,
/// or 0 where a linker left it out.
fn section(entry: &[u8; PE_ENTRY]) -> Option<Section> {
    // autorewritten
    let name = String::from_utf8_lossy(entry.first_chunk::<8>()?);
    let virtual_size = le32(entry, 8)?;
    let raw_size = le32(entry, 16)?;
    let size = match virtual_size {
        0 => raw_size,
        exact => exact.min(raw_size),
    };
    Some(Section {
        name: name.trim_end_matches('\0').to_string(),
        offset: le32(entry, 20)?.into(),
        size: size.into(),
    })
}

/// Reads LEN bytes at AT of an open file (fewer at its end).
fn read_at(f: &mut File, at: u64, len: u64) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = Vec::new();
    f.take(len).read_to_end(&mut b).ok()?;
    Some(b)
}

/// The text of a small section: NUL-terminated, trimmed.
fn text(b: &[u8]) -> String {
    crate::bytes::cstr(b).trim().to_string()
}

/// A PE file opened for its sections: the file and its section table.
pub(crate) struct Pe {
    f: File,
    pub sections: Vec<Section>,
}

impl Pe {
    /// The PE file at ABS (its section table read wherever it lies): None
    /// for anything that isn't one, or has its header past the first MiB.
    pub(crate) fn open(sys: &Sys, abs: &str) -> Option<Self> {
        // autorewritten
        let mut f = File::open(sys.p(abs)).ok()?;
        let mut head = read_at(&mut f, 0, 4096)?;
        let pe = le32(&head, PE_AT)?;
        if pe > 1 << 20 {
            return None;
        }
        // The section table can lie beyond the first 4 KiB.
        let header = read_at(&mut f, pe.into(), PE_HEADER as u64)?;
        let (table, count) = section_table(pe as usize, &header)?;
        // No more than `pe_sections` takes (which refuses a longer table).
        let end = table + PE_ENTRY * count.min(PE_MAX_SECTIONS);
        if end > head.len() {
            head = read_at(&mut f, 0, end as u64)?;
        }
        let sections = pe_sections(&head)?;
        Some(Self { f, sections })
    }

    /// The first section named NAME.
    pub(crate) fn find(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.name == name)
    }

    /// A small section's text (at most 64 KiB read), NUL-terminated and
    /// trimmed.
    pub(crate) fn text(&mut self, s: &Section) -> Option<String> {
        self.bytes(s.offset, s.size.min(64 << 10)).map(|b| text(&b))
    }

    /// LEN bytes at AT of the file.
    fn bytes(&mut self, at: u64, len: u64) -> Option<Vec<u8>> {
        read_at(&mut self.f, at, len)
    }
}

/// What a unified kernel image's sections say.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Uki {
    /// `.osrel`, as KEY=value pairs.
    pub osrel: Vec<(String, String)>,
    /// `.cmdline`, trimmed.
    pub cmdline: Option<String>,
    /// The kernel's version string, from `.linux`'s bzImage setup header.
    pub kernel: Option<String>,
    /// The stub, from `.sdmagic` ("systemd-stub 256.6").
    pub stub: Option<String>,
}

impl Uki {
    /// The value of its .osrel's first of KEYS that is there.
    fn osrel(&self, keys: &[&str]) -> Option<&str> {
        keys.iter().find_map(|key| {
            let (_, value) = self.osrel.iter().find(|(k, _)| k == key)?;
            Some(value.as_str())
        })
    }

    /// Whether its .osrel says `ZFSBootMenu`.
    pub(crate) fn names_zbm(&self) -> bool {
        ["NAME", "ID", "PRETTY_NAME"].iter().any(|key| {
            self.osrel(&[key])
                .is_some_and(|v| v.to_ascii_lowercase().contains("zfsbootmenu"))
        })
    }

    /// Its .osrel's `PRETTY_NAME`, or NAME.
    pub(crate) fn osrel_name(&self) -> Option<String> {
        self.osrel(&["PRETTY_NAME", "NAME"]).map(str::to_string)
    }

    /// `ZFSBootMenu`'s version, when its .osrel is `ZFSBootMenu`'s own.
    pub(crate) fn version(&self) -> Option<String> {
        if !self.names_zbm() {
            return None;
        }
        self.osrel(&["VERSION", "VERSION_ID"]).map(str::to_string)
    }
}

/// `.sdmagic`'s text as the stub's name and version ("systemd-stub 262.1").
pub(crate) fn sdmagic(m: &str) -> Option<String> {
    let stub = m
        .trim_matches('#')
        .trim()
        .trim_start_matches("LoaderInfo:")
        .trim();
    (!stub.is_empty()).then(|| stub.to_string())
}

/// A unified kernel image's sections (`.linux` and `.initrd` both there),
/// read from the file at ABS: None for anything else.  A file cut in its
/// kernel's setup header gives no kernel version; one cut between the
/// header's `HdrS` and the end of the version's offset gives None.
pub(crate) fn read_uki(sys: &Sys, abs: &str) -> Option<Uki> {
    // autorewritten
    let mut pe = Pe::open(sys, abs)?;
    let linux = pe.find(".linux")?.clone();
    pe.find(".initrd")?;
    let mut text_of = |name: &str| {
        let section = pe.find(name)?.clone();
        pe.text(&section)
    };
    let osrel = text_of(".osrel")
        .map(|t| crate::boot::parse_shell_assignments(&t))
        .unwrap_or_default();
    let cmdline = text_of(".cmdline").filter(|c| !c.is_empty());
    let stub = text_of(".sdmagic").and_then(|m| sdmagic(&m));
    // The bzImage's setup header: "HdrS" at 0x202, then at 0x20e the
    // offset (less 0x200) of its version string, whose first word is the
    // version.
    let header = pe.bytes(linux.offset, 0x210)?;
    let version_at = if header.get(0x202..0x206) == Some(b"HdrS") {
        Some(u64::from(le16(&header, 0x20e)?) + 0x200)
    } else {
        None
    };
    let kernel = version_at
        .filter(|at| *at < linux.size)
        .and_then(|at| pe.bytes(linux.offset + at, 256))
        .and_then(|b| text(&b).split_whitespace().next().map(str::to_string));
    Some(Uki {
        osrel,
        cmdline,
        kernel,
        stub,
    })
}

/// One `ZFSBootMenu` image on a mounted ESP.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Image {
    pub esp_device: String,
    pub esp_mount: String,
    /// Its path on the ESP, as `esp_inventory` lists it (`EFI/ZBM/VMLINUZ.EFI`).
    pub path: String,
    pub size: u64,
    /// Read to its end, a MiB at a time (`bytes::sha256_file`): None when
    /// it can't be read, which the dump records as null.
    pub sha256: Option<String>,
    pub uki: Uki,
    pub why: String,
}

impl Image {
    pub(crate) fn json(&self) -> Value {
        // autorewritten
        Obj::new()
            .set("esp_device", self.esp_device.as_str())
            .set("esp_mount", self.esp_mount.as_str())
            .set("path", self.path.as_str())
            .set("size", self.size)
            .set("sha256", self.sha256.as_deref())
            .set("version", self.uki.version())
            .set("osrel", self.uki.osrel_name())
            .set("kernel", self.uki.kernel.as_deref())
            .set("stub", self.uki.stub.as_deref())
            .set("cmdline", self.uki.cmdline.as_deref())
            .set("why", self.why.as_str())
            .build()
    }
}

/// Why the unified image at PATH (on an ESP) is `ZFSBootMenu`'s, if it is
/// (the module's rules, less the copies).
fn zbm_why(path: &str, uki: &Uki, root_is_be: bool) -> Option<String> {
    // autorewritten
    if uki.names_zbm() {
        return Some("its .osrel names ZFSBootMenu".into());
    }
    let path = path.to_ascii_lowercase();
    let (dirs, file) = path.rsplit_once('/').unwrap_or(("", &path));
    let zbm_dir = dirs
        .split('/')
        .find(|dir| matches!(*dir, "zbm" | "zfsbootmenu"));
    let has_arg = |start: &str| {
        let cmdline = uki.cmdline.as_deref().unwrap_or_default();
        cmdline.split_whitespace().any(|arg| arg.starts_with(start))
    };
    if let Some(dir) = zbm_dir {
        Some(format!("it is in a {dir} directory"))
    } else if file.starts_with("zfsbootmenu") {
        Some("its file name is ZFSBootMenu's".into())
    } else if has_arg("zbm.") {
        Some("its embedded command line has a zbm. argument".into())
    } else if root_is_be && !has_arg("root=") {
        Some("a unified kernel image whose embedded command line names no root=, on a system whose / is a ZFS boot environment".into())
    } else {
        None
    }
}

/// The `ZFSBootMenu` images on the mounted ESPs (device, mount point,
/// `esp_inventory`'s contents), in the ESPs' order and their files': only
/// `.efi` files under EFI/ are looked at, and the byte copies of those found.
/// `ROOT_IS_BE`: the running / is a ZFS boot environment.
pub(crate) fn find_images(
    sys: &Sys,
    esps: &[(String, String, Value)],
    root_is_be: bool,
) -> Vec<Image> {
    esps.iter()
        .flat_map(|(dev, mnt, inv)| esp_images(sys, dev, mnt, inv, root_is_be))
        .collect()
}

/// `find_images` of one ESP: DEV, mounted at MNT, INV its contents.
fn esp_images(sys: &Sys, dev: &str, mnt: &str, inv: &Value, root_is_be: bool) -> Vec<Image> {
    // autorewritten
    let files = inv.arr_at(&["files"]);
    let mut found: Vec<Image> = Vec::new();
    for f in files {
        let Some(path) = f.get_str("path").filter(|p| is_efi_program(p)) else {
            continue;
        };
        let Some(uki) = read_uki(sys, &format!("{mnt}/{path}")) else {
            continue;
        };
        if let Some(why) = zbm_why(path, &uki, root_is_be) {
            found.push(Image {
                esp_device: dev.to_string(),
                esp_mount: mnt.to_string(),
                path: path.to_string(),
                size: f.get_u64("size").unwrap_or(0),
                sha256: None,
                uki,
                why,
            });
        }
    }
    // The byte copies of those (the fallback path's), whatever their names.
    for f in files {
        let (Some(path), Some(of)) = (f.get_str("path"), f.get_str("same_as")) else {
            continue;
        };
        if found.iter().any(|image| image.path == path) {
            continue;
        }
        if let Some(original) = found.iter().find(|image| image.path == of) {
            found.push(Image {
                path: path.to_string(),
                why: format!("a copy of {of}"),
                ..original.clone()
            });
        }
    }
    found.sort_by_key(|image| {
        files
            .iter()
            .position(|f| f.get_str("path") == Some(image.path.as_str()))
    });
    for image in &mut found {
        // Streamed, as sysupdate's: a 64 MiB release image isn't held
        // whole (ext-audit 007).
        let file = sys.p(&format!("{mnt}/{}", image.path));
        image.sha256 = crate::bytes::sha256_file(&file).ok();
    }
    found
}

/// Whether PATH (on an ESP) is a `.efi` file under EFI/, in any case.
fn is_efi_program(path: &str) -> bool {
    let is = |part: &str, name: &str| part.eq_ignore_ascii_case(name);
    path.split_once('/').is_some_and(|(top, _)| is(top, "efi"))
        && path.rsplit_once('.').is_some_and(|(_, ext)| is(ext, "efi"))
}

/// The files of a /boot that `ZFSBootMenu` boots from, by name.
#[derive(Default)]
struct BootFiles {
    kernels: Vec<String>,
    initramfs: Vec<String>,
}

/// The files in a /boot directory `ZFSBootMenu` takes for kernels and
/// initramfs images (its own patterns: vmlinuz*, vmlinux*, linux*,
/// kernel*; initramfs*, initrd*).
fn boot_files(sys: &Sys, dir: &str) -> BootFiles {
    // autorewritten
    let mut files = BootFiles::default();
    for name in sys.list(dir) {
        if !sys.is_file(&format!("{dir}/{name}")) {
            continue;
        }
        let starts = |with: &[&str]| with.iter().any(|w| name.starts_with(w));
        if starts(&["vmlinuz", "vmlinux", "linux", "kernel"]) {
            files.kernels.push(name);
        } else if starts(&["initramfs", "initrd"]) {
            files.initramfs.push(name);
        }
    }
    files
}

/// An inactive BE's /boot listing: its dataset (or the child mounted at
/// /boot) mounted read-only under dump's run directory
/// (`/run/bko-holt/zbm-be-NAME`), read, unmounted at once.  None when it
/// can't be: said when the mount can't be made, unsaid when dump isn't
/// privileged, the BE's name isn't safe in a path or no command runs
/// (--sysroot, `Sys::with_mount`).
fn inactive_boot(sys: &Sys, be: &BootEnv) -> Option<BootFiles> {
    // autorewritten
    let name = &be.name;
    if !sys.privileged || !safe_name(name, b"-_.+") {
        return None;
    }
    let (ds, legacy, boot) = match be.children.iter().find(|c| c.mountpoint == "/boot") {
        Some(child) => (&child.dataset, false, ""),
        None => (&be.dataset, be.legacy(), "/boot"),
    };
    let at = format!("{RUN_DIR}/zbm-be-{name}");
    let words = RoMountWords {
        cant_make: format!("ZFSBootMenu: can't make {at} to read boot environment {name}'s /boot"),
        mount_failed: format!(
            "ZFSBootMenu: a read-only mount of {ds} at {at} failed, so boot.zfsbootmenu doesn't list boot environment {name}'s kernels"
        ),
        still_mounted: format!(
            "ZFSBootMenu: {ds} is still mounted read-only at {at}; `umount {at}` when this dump is done"
        ),
    };
    let options = crate::zfs_be::ro_options(legacy);
    sys.with_ro_mount("zfs", &options, ds, &at, &words, |at| {
        boot_files(sys, &format!("{at}{boot}"))
    })
}

/// Whether BE, a mounted one, is the booted one, by the mount table ALL: the
/// dataset at /, or, where / is no dataset, the one that / is an overlay of
/// (a live system).  Where ALL is empty (it can't be read), it is if it's
/// the ONLY one mounted.  A table can lack just the / (in a chroot into a
/// plain directory): then none is.
fn is_booted(all: &[Mount], be: &BootEnv, only: bool) -> bool {
    let mut datasets = all.iter().rev().filter(|m| m.fstype == "zfs");
    if let Some(root) = datasets.find(|m| m.target == "/" && !m.source.contains('@')) {
        return root.source == be.dataset;
    }
    let Some(root) = mounts::seen_at(all, "/") else {
        return only && all.is_empty();
    };
    all.iter()
        .any(|m| is_whole(m, &be.dataset) && root.views_in(&m.target))
}

/// Whether M is a mount of the dataset DS, not a bind of a directory in it.
fn is_whole(m: &Mount, ds: &str) -> bool {
    m.fstype == "zfs" && m.source == ds && m.root == "/"
}

/// A mounted BE's /boot listing: the running tree's for the booted one
/// (`is_booted`), else what is where the mount table ALL has the BE, or its
/// child for /boot.  Where ALL doesn't show that one (the child isn't
/// mounted, another mount hides it, or only a directory of it is bound
/// somewhere) the BE goes as an inactive one: the folder the child belongs
/// over is empty, and /boot is another system's.
fn mounted_boot(sys: &Sys, all: &[Mount], be: &BootEnv, only: bool) -> Option<BootFiles> {
    if is_booted(all, be, only) {
        return Some(boot_files(sys, "/boot"));
    }
    let child = be
        .children
        .iter()
        .find(|c| c.mountpoint == "/boot" && c.path.is_some());
    let (ds, boot) = child.map_or((&be.dataset, "/boot"), |c| (&c.dataset, ""));
    let seen = all
        .iter()
        .rev()
        .find(|m| is_whole(m, ds) && !mounts::hidden(all, m));
    match seen {
        Some(m) => Some(boot_files(sys, &format!("{}{boot}", m.target))),
        None => inactive_boot(sys, be),
    }
}

/// The user property KEY of the dataset DS, its own or inherited: its value
/// and the dataset that sets it, the nearest of DS and its ancestors in the
/// dump's tools.datasets (which has a property only where it is set).
fn user_prop<'a>(tools: &'a Value, ds: &'a str, key: &str) -> Option<(&'a str, &'a str)> {
    let datasets = tools.arr_at(&["datasets"]);
    let mut upwards = std::iter::successors(Some(ds), |name| Some(name.rsplit_once('/')?.0));
    upwards.find_map(|name| {
        let dataset = datasets.iter().find(|d| d.get_str("name") == Some(name))?;
        Some((dataset.str_at(&["properties", key, "value"])?, name))
    })
}

/// Whether the running / is a ZFS boot environment (`ZFSBootMenu`'s rule).
pub(crate) fn root_is_be(bes: &[BootEnv]) -> bool {
    bes.iter().any(|b| b.rule == Rule::ZfsBootMenu && b.mounted)
}

/// boot.zfsbootmenu: the images, the pools holding BEs (with their
/// bootfs), and the BEs (`crate::zfs_be::list` of the dump's `tools`).
pub(crate) fn json(sys: &Sys, images: &[Image], tools: &Value) -> Value {
    // autorewritten
    let mut bes = crate::zfs_be::list(tools);
    bes.retain(|be| be.rule == Rule::ZfsBootMenu);
    // The BEs come by dataset name, so each pool's are together.
    let mut pools: Vec<&str> = bes.iter().map(|be| be.pool.as_str()).collect();
    pools.dedup();
    let pools: Vec<Value> = pools.iter().map(|name| pool_json(tools, name)).collect();
    let table = sys.read("/proc/self/mountinfo").unwrap_or_default();
    let all = mounts::parse_mountinfo(&table);
    let only = bes.iter().filter(|be| be.mounted).count() == 1;
    let bes: Vec<Value> = bes
        .iter()
        .map(|be| {
            let files = if be.locked {
                None
            } else if be.inactive() {
                inactive_boot(sys, be)
            } else {
                mounted_boot(sys, &all, be, only)
            };
            be_json(tools, be, files)
        })
        .collect();
    Obj::new()
        .set("images", images.iter().map(Image::json).collect::<Vec<_>>())
        .set("pools", pools)
        .set("bes", bes)
        .build()
}

/// An entry of boot.zfsbootmenu's `pools`: the pool NAME and its bootfs
/// (`zpool get` prints "-" for none).
fn pool_json(tools: &Value, name: &str) -> Value {
    let bootfs = tools
        .arr_at(&["imported_pools"])
        .iter()
        .find(|p| p.get_str("name") == Some(name))
        .and_then(|p| p.str_at(&["properties", "bootfs"]))
        .filter(|bootfs| *bootfs != "-");
    Obj::new().set("name", name).set("bootfs", bootfs).build()
}

/// An entry of boot.zfsbootmenu's `bes`; FILES None: its /boot wasn't read.
fn be_json(tools: &Value, be: &BootEnv, files: Option<BootFiles>) -> Value {
    // autorewritten
    let read = files.is_some();
    let BootFiles { kernels, initramfs } = files.unwrap_or_default();
    let (commandline, set_on) = user_prop(tools, &be.dataset, COMMANDLINE).unzip();
    Obj::new()
        .set("name", be.name.as_str())
        .set("dataset", be.dataset.as_str())
        .set("pool", be.pool.as_str())
        .set("bootfs", be.bootfs)
        .set("mounted", be.mounted)
        .set("origin", be.origin.as_deref())
        .set("commandline", commandline)
        .set("commandline_from", set_on)
        .set("locked", be.locked)
        .set("read", read)
        .set("kernels", kernels)
        .set("initramfs", initramfs)
        .build()
}

/// Test helpers: tiny PE files, a unified kernel image among them.
#[cfg(test)]
pub(crate) mod sample {
    /// A PE image with systemd-stub's sections: `.sdmagic`, `.osrel`
    /// (OSREL), `.cmdline` (CMDLINE), `.initrd` and a `.linux` whose
    /// bzImage header gives KERNEL as its version.  `uki` false leaves out
    /// `.linux` and `.initrd` (a plain EFI program).
    pub(crate) fn uki(osrel: &str, cmdline: &str, kernel: &str, uki: bool) -> Vec<u8> {
        let version = format!("{kernel} (builder@host) #1 SMP\0");
        let linux = linux(0x400, 0x100, version.as_bytes());
        let sections: [(&str, &[u8]); 6] = [
            (".text", &[0xc3; 16]),
            (".sdmagic", b"#### LoaderInfo: systemd-stub 256.6 ####\0"),
            (".osrel", osrel.as_bytes()),
            (".cmdline", cmdline.as_bytes()),
            (".initrd", &[0x28, 0xb5, 0x2f, 0xfd, 0, 0, 0, 0]),
            (".linux", &linux),
        ];
        pe(&sections[..if uki { 6 } else { 4 }])
    }

    /// The first SIZE bytes of a bzImage whose setup header says that its
    /// version string, VERSION, is AT bytes after 0x200.
    pub(super) fn linux(size: usize, at: u16, version: &[u8]) -> Vec<u8> {
        let mut b = vec![0; size];
        put(&mut b, 0x202, b"HdrS");
        put(&mut b, 0x20e, &at.to_le_bytes());
        put(&mut b, 0x200 + usize::from(at), version);
        b
    }

    /// A PE image of SECTIONS (name, bytes), each padded to 512 bytes.
    pub(super) fn pe(sections: &[(&str, &[u8])]) -> Vec<u8> {
        let start = (0x80 + 24 + 240 + 40 * sections.len()).next_multiple_of(0x200);
        let (mut entries, mut body) = (Vec::new(), Vec::new());
        for (name, data) in sections {
            let raw = data.len().next_multiple_of(0x200);
            entries.push((name.as_bytes(), [data.len(), raw, start + body.len()]));
            body.extend_from_slice(data);
            body.resize(body.len().next_multiple_of(0x200), 0);
        }
        let mut image = head(0x80, 240, &entries);
        image.resize(start, 0);
        image.extend(body);
        image
    }

    /// The head of a PE image: "PE\0\0" at AT, an optional header of OPTIONAL
    /// bytes, and a table of ENTRIES (name; virtual size, raw size, offset).
    pub(super) fn head(at: usize, optional: u16, entries: &[(&[u8], [usize; 3])]) -> Vec<u8> {
        let table = at + 24 + usize::from(optional);
        let mut b = vec![0; table + 40 * entries.len()];
        put(&mut b, 0, b"MZ");
        put(&mut b, 0x3c, &(at as u32).to_le_bytes());
        put(&mut b, at, b"PE\0\0\x64\x86");
        put(&mut b, at + 6, &(entries.len() as u16).to_le_bytes());
        put(&mut b, at + 20, &optional.to_le_bytes());
        for (i, (name, numbers)) in entries.iter().enumerate() {
            let entry = &mut b[table + 40 * i..];
            put(entry, 0, name);
            for (field, n) in [8, 16, 20].into_iter().zip(numbers) {
                put(entry, field, &(*n as u32).to_le_bytes());
            }
        }
        b
    }

    fn put(b: &mut [u8], at: usize, bytes: &[u8]) {
        b[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// The v3.1.0 release EFI's .osrel and .cmdline (Void's os-release, as
    /// the release is built in a Void container), with zbm-kcl's serial
    /// console added as the void-zbm guest has it.
    pub(crate) const RELEASE_OSREL: &str = "NAME=\"Void\"\nID=\"void\"\nPRETTY_NAME=\"Void Linux\"\nHOME_URL=\"https://voidlinux.org/\"\nDOCUMENTATION_URL=\"https://docs.voidlinux.org/\"\nLOGO=\"void-logo\"\nANSI_COLOR=\"0;38;2;71;128;97\"\n\nDISTRIB_ID=\"void\"\n";
    pub(crate) const RELEASE_CMDLINE: &str =
        "quiet loglevel=0 nomodeset console=ttyS0,115200n8 zbm.timeout=5";
    pub(crate) const RELEASE_KERNEL: &str = "6.12.63_1";
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json::parse, sys::FakeRunner, testutil::Tree};

    /// What LOOK makes of a file holding IMAGE.
    fn with_file<T>(image: &[u8], look: impl Fn(&Sys, &str) -> T) -> T {
        let t = Tree::new("zbm-pe");
        t.file("/esp/x.efi", image);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        look(&sys, "/esp/x.efi")
    }

    /// The cells of a table's ROW, "-" for none.
    fn cells<const N: usize>(row: &str) -> [Option<&str>; N] {
        let cells = row.split('|').map(str::trim);
        let cells: Vec<_> = cells.map(|c| (c != "-").then_some(c)).collect();
        cells.try_into().unwrap()
    }

    /// The keys of LIST's objects (the same in all), then each one's values.
    fn table(list: &[Value]) -> String {
        let (mut keys, mut rows) = (Vec::new(), Vec::new());
        for object in list {
            let members = object.as_object().unwrap().iter().cloned();
            let (names, values): (Vec<String>, Vec<Value>) = members.unzip();
            keys.push(names.join(" "));
            rows.push(Value::from(values).compact());
        }
        keys.dedup();
        [keys, rows].concat().join("\n")
    }

    /// No sections, one, `PE_MAX_SECTIONS`; and one more, or 256: not a PE,
    /// however much of the file is given or read (ext-audit 007).
    #[test]
    fn pe_sections_capped() {
        for count in [0, 1, 96, 97, 256] {
            let listed = (count <= 96).then_some(count);
            let mut image = sample::head(0x80, 240, &vec![Default::default(); count]);
            image.resize(image.len() + 4096, 0);
            assert_eq!(pe_sections(&image).map(|s| s.len()), listed, "{count}");
            let opened = with_file(&image, Pe::open).map(|pe| pe.sections.len());
            assert_eq!(opened, listed, "{count}");
        }
        // A table of no sections is one, even past the end of the file.
        let none = &sample::head(0x80, 240, &[])[..0x98];
        assert_eq!(pe_sections(none), Some(vec![]));
        assert!(with_file(none, Pe::open).is_some());
        assert_eq!(pe_sections(&none[..0x95]), None); // No size of the optional header.
    }

    #[test]
    fn pe_section_table() {
        let entries: [(&[u8], [usize; 3]); 5] = [
            (b".sdmagic", [0x0102_0304, 0x0506_0708, 0x090a_0b0c]), // Virtual size the less.
            (b".osrel", [9, 8, 0xffff_ffff]),                       // Raw size the less.
            (b"\0a\0b", [0, 0xffff_ffff, 0]),                       // No virtual size.
            (b" \xff ", [5, 0, 1]),                                 // No raw size; not UTF-8.
            (b"1", [1, 0x200, 0x203]),                              // The least; an odd offset.
        ];
        let want = [
            (".sdmagic", 0x090a_0b0c, 0x0102_0304),
            (".osrel", 0xffff_ffff, 8),
            ("\0a\0b", 0, 0xffff_ffff),
            (" \u{fffd} ", 1, 0),
            ("1", 0x203, 1),
        ]
        .map(|(name, offset, size)| {
            let name = name.to_string();
            Section { name, offset, size }
        });
        // The table in the first 4 KiB, one byte past them and all past; the
        // last place "PE\0\0" is looked for, and the one after it.
        let last = 1 << 20;
        for (at, optional) in [(64, 0), (3800, 73), (99, 5000), (last, 9), (last + 1, 0)] {
            let image = sample::head(at, optional, &entries);
            assert_eq!(pe_sections(&image).as_deref(), Some(&want[..]), "{at}");
            let opened = with_file(&image, Pe::open).map(|pe| pe.sections);
            assert_eq!(opened, (at <= last).then(|| want.to_vec()), "{at}");
            assert!(with_file(&image[..image.len() - 1], Pe::open).is_none());
        }
        // No PE; one cut anywhere, or with a byte of a signature changed.
        assert!(pe_sections(b"MZ not a PE").is_none() && pe_sections(&[0; 512]).is_none());
        let image = sample::head(0x40, 3, &entries);
        assert!((0..image.len()).all(|n| pe_sections(&image[..n]).is_none()));
        for at in [0, 1, 0x40, 0x41, 0x42, 0x43] {
            let mut bad = image.clone();
            bad[at] ^= 0x20;
            assert_eq!(pe_sections(&bad), None, "{at}");
        }
    }

    #[test]
    fn pe_text() {
        let long = "x".repeat(65537);
        let first = b" \n one\xfftwo\t\0three";
        let image = sample::pe(&[(".a", first), (".b", long.as_bytes()), (".a", b"2")]);
        let mut pe = with_file(&image, Pe::open).unwrap();
        let (a, b) = (pe.sections[0].clone(), pe.sections[1].clone());
        assert_eq!((pe.find(".a"), pe.find(".c")), (Some(&a), None));
        assert_eq!(pe.text(&a).as_deref(), Some("one\u{fffd}two"));
        assert_eq!(pe.text(&b).as_deref(), Some(&long[..65536]));
        let short = Section { size: 5, ..a };
        assert_eq!(pe.text(&short).as_deref(), Some("on"));
        assert_eq!(pe.text(&Section { size: 0, ..b }).as_deref(), Some(""));
    }

    #[test]
    fn pe_sections_and_uki() {
        let (osrel, kernel) = (sample::RELEASE_OSREL, sample::RELEASE_KERNEL);
        let image = sample::uki(osrel, sample::RELEASE_CMDLINE, kernel, true);
        let sections = pe_sections(&image).unwrap().into_iter();
        let names: String = sections.map(|s| s.name).collect();
        assert_eq!(names, ".text.sdmagic.osrel.cmdline.initrd.linux");
        let uki = with_file(&image, read_uki).unwrap();
        assert_eq!(uki.cmdline.as_deref(), Some(sample::RELEASE_CMDLINE));
        assert_eq!(uki.kernel.as_deref(), Some(kernel));
        assert_eq!(uki.stub.as_deref(), Some("systemd-stub 256.6"));
        // `.linux` and `.initrd` make one; the rest may be missing or empty.
        let blank = |names: &str| {
            let sections = names.split(' ').map(|name| (name, &b" \n"[..]));
            with_file(&sample::pe(&sections.collect::<Vec<_>>()), read_uki)
        };
        assert_eq!(blank(".osrel .linux"), None);
        assert_eq!(blank(".Linux .linux2 .initrd"), None);
        let uki = blank(".osrel .cmdline .sdmagic .initrd .linux");
        assert_eq!(uki, Some(Uki::default()));
        assert!(with_file(b"MZ", read_uki).is_none());
    }

    #[test]
    fn stub_and_kernel_version() {
        let magics = ["## LoaderInfo: stub 262.1 ##", "LoaderInfo:a # b", " #x# "];
        let stubs = magics.map(|magic| sdmagic(magic).unwrap());
        assert_eq!(stubs, ["stub 262.1", "a # b", "#x#"]);
        assert_eq!(sdmagic("#### LoaderInfo: ####"), None);
        let image =
            |linux: &[u8]| sample::pe(&[(".initrd", b""), (".linux", linux), (".next", b"7.0")]);
        let kernel = |image: &[u8]| with_file(image, read_uki).unwrap().kernel;
        for (version, want) in [
            (&b"6.1_2 (a@b) #1\0"[..], Some("6.1_2")), // The first word.
            (b"\t 6.1\xc2\xa0x", Some("6.1")),         // After a tab, before a no-break space.
            (b"\x006.1", None),                        // Empty.
            (&[b'6'; 300], Some(&"6".repeat(256))),    // Longer than what is read.
        ] {
            let got = kernel(&image(&sample::linux(0x500, 0x123, version)));
            assert_eq!(got.as_deref(), want);
        }
        // The version starts at the section's last byte; then, with the size
        // less, just past it; then without "HdrS" (its first and last byte).
        let whole = image(&sample::linux(0x324, 0x123, b"6"));
        assert_eq!(kernel(&whole).as_deref(), Some("6"));
        for at in [0x80 + 24 + 240 + 40 + 8, 0x402, 0x405] {
            let mut bad = whole.clone();
            bad[at] -= 1;
            assert_eq!(kernel(&bad), None, "{at:#x}");
        }
        // (A fault: the next section's bytes are taken for the version's.)
        let kept = kernel(&image(&sample::linux(0x10200, 0xffff, b"6")));
        assert_eq!(kept.as_deref(), Some("67.0"));
        // A file that ends in the setup header.  (A fault: it's no image if
        // "HdrS" is there but not the whole of the version's offset.)
        for (end, taken) in [(0x205, true), (0x206, false), (0x20f, false), (0x210, true)] {
            let got = with_file(&whole[..0x200 + end], read_uki);
            assert_eq!(got.map(|uki| uki.kernel), taken.then_some(None), "{end:#x}");
        }
    }

    fn uki_saying(osrel: Option<&str>, cmdline: Option<&str>) -> Uki {
        let pairs = osrel.unwrap_or_default().split(' ');
        let pairs = pairs.filter_map(|pair| pair.split_once('='));
        Uki {
            osrel: pairs.map(|(k, v)| (k.into(), v.into())).collect(),
            cmdline: cmdline.map(str::to_string),
            ..Uki::default()
        }
    }

    /// `.osrel`, name, version: `ZFSBootMenu` in NAME, ID, `PRETTY_NAME`; no
    /// version; in other keys, or not whole; in a second NAME (the first counts).
    #[test]
    fn osrel_names_and_versions() {
        let table = "NAME=ZFSBootMenu VERSION=3.2.0 VERSION_ID=3 | ZFSBootMenu | 3.2.0
            VERSION_ID=3 VERSION_ID=4 ID=my-zfsbootmenu | - | 3
            NAME=Void PRETTY_NAME=A-ZFSBOOTMENU-x VERSION=1 | A-ZFSBOOTMENU-x | 1
            NAME=zfsbootmenu | zfsbootmenu | -
            NAME=zfsbootmen VERSION=1 VERSION_ID=1 LOGO=zfsbootmenu ID_LIKE=zfsbootmenu | zfsbootmen | -
            NAME= NAME=zfsbootmenu VERSION=1 | | -";
        for row in table.lines() {
            let [osrel, name, version] = cells(row);
            let uki = uki_saying(osrel, None);
            assert_eq!(uki.osrel_name().as_deref(), name, "{row}");
            assert_eq!(uki.version().as_deref(), version, "{row}");
        }
    }

    const NO_ROOT: &str = "a unified kernel image whose embedded command line names no root=, on a system whose / is a ZFS boot environment";

    /// Path, `.osrel`, command line, why: each rule, the first that holds
    /// being the one said; what only looks like one; and a `root=`.
    #[test]
    fn whys() {
        let table = "EFI/ZBM/zfsbootmenu.efi | ID=zfsbootmenu | zbm.x | its .osrel names ZFSBootMenu
            EFI/ZBM/zfsbootmenu.efi | - | zbm.x | it is in a zbm directory
            EFI/zbm/a/vmlinuz-backup.EFI | - | - | it is in a zbm directory
            ZfsBootMenu/ZBM/x.efi | - | - | it is in a zfsbootmenu directory
            EFI/ZFSBootMenu-v3.1.0-linux6.12.EFI | - | zbm.x | its file name is ZFSBootMenu's
            zfsbootmenu | - | - | its file name is ZFSBootMenu's
            EFI/BOOT/BOOTX64.EFI | - | root=1\tzbm.prefer=zroot | its embedded command line has a zbm. argument
            EFI/BOOT/BOOTX64.EFI | - | quiet xzbm.a zbm ZBM.x noroot=1 rootwait | NO_ROOT
            EFI/zbm2/zfsbootmenu2/my-zfsbootmenu.efi | - | - | NO_ROOT
            EFI/a/zbm | - | - | NO_ROOT
            EFI/Linux/void.efi | - | ro root=zfs:zroot/ROOT/void | -";
        for (root_is_be, no_root) in [(true, NO_ROOT), (false, "-")] {
            for row in table.replace("NO_ROOT", no_root).lines() {
                let [path, osrel, cmdline, why] = cells(row);
                let uki = uki_saying(osrel, cmdline);
                let got = zbm_why(path.unwrap(), &uki, root_is_be);
                assert_eq!(got.as_deref(), why, "{row}");
            }
        }
    }

    #[test]
    fn images_in_order() {
        let zbm = sample::uki(sample::RELEASE_OSREL, "quiet", "6.12.1", true);
        let own = b"NAME=\"ZFSBootMenu\"\nVERSION=\"3.2.0\"";
        let own = sample::pe(&[(".osrel", own), (".initrd", b""), (".linux", b"")]);
        let debian = sample::uki("NAME=\"Debian GNU/Linux\"\n", "root=UUID=1 ro", "6", true);
        let t = Tree::new("zbm-images");
        let paths = "a/EFI/BOOT/BOOTX64.EFI a/EFI/ZBM/VMLINUZ.EFI a/EFI/ZBM/x.efi.bak \
            a/efi/zbm/Own.Efi a/loader/zbm/x.efi zbm/EFI/ZBM/v.efi zbm/loader/copy.efi \
            a/EFI/a/zfsbootmenu-v3.1.0.EFI a/EFI/ZBM/xefi a/EFIX/ZBM/x.efi";
        for path in paths.split(' ') {
            t.file(path, &zbm);
        }
        t.file("a/EFI/ZBM/program.efi", sample::uki("", "", "", false));
        t.file("zbm/EFI/a.efi", &own).file("zbm/EFI/b.efi", debian);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let b = crate::boot::esp_inventory(&sys, "/zbm"); // The list dump itself makes.
        // A copy listed before its original, one of a copy (its file gone), one
        // with a rule of its own, one of no `ZFSBootMenu` image, one of b's, two in
        // another case; a size that is text; no `.efi` files under EFI/.
        let a = r#"{"files": [{"size": 1, "same_as": "EFI/ZBM/VMLINUZ.EFI"},
            {"path": "EFI/BOOT/BOOTX64.EFI", "size": 2, "same_as": "EFI/ZBM/VMLINUZ.EFI"},
            {"path": "loader/copy.bin", "size": 3, "same_as": "EFI/BOOT/BOOTX64.EFI"},
            {"path": "EFI/ZBM/x.efi.bak", "size": 4}, {"path": "EFI/ZBM/VMLINUZ.EFI", "size": 5},
            {"path": "EFI/ZBM/program.efi", "size": 6}, {"path": "EFI/ZBM/gone.efi", "size": 7},
            {"path": "loader/zbm/x.efi", "size": 8}, {"path": "EFI/y.efi", "same_as": "EFI/ZBM/v.efi"},
            {"path": "EFI/x.efi", "size": 9, "same_as": "EFI/ZBM/program.efi"}, {"path": "EFI/ZBM/xefi"},
            {"path": "efi/zbm/Own.Efi", "same_as": "EFI/ZBM/VMLINUZ.EFI"}, {"path": "EFIX/ZBM/x.efi"},
            {"path": "EFI/ZBM/vmlinuz.efi", "same_as": "EFI/ZBM/VMLINUZ.EFI"},
            {"path": "EFI/z.efi", "same_as": "efi/zbm/vmlinuz.efi"}, {"path": "EFI/a/zfsbootmenu-v3.1.0.EFI", "size": "5"}]}"#;
        let esps = [("zbm", b), ("c", Value::Null), ("a", parse(a).unwrap())]
            .map(|(name, list)| (format!("vd{name}1"), format!("/{name}"), list));
        let v = json(&sys, &find_images(&sys, &esps, false), &Value::Null);
        let (size, own_size) = (zbm.len(), own.len());
        let [zbm, own] = [zbm, own].map(|image| crate::bytes::sha256_hex(&image));
        // A hash that can't be had is null, not "" (ext-audit 007).
        let want = format!(
            r#"esp_device esp_mount path size sha256 version osrel kernel stub cmdline why
["vdzbm1","/zbm","EFI/ZBM/v.efi",{size},"{zbm}",null,"Void Linux","6.12.1","systemd-stub 256.6","quiet","it is in a zbm directory"]
["vdzbm1","/zbm","EFI/a.efi",{own_size},"{own}","3.2.0","ZFSBootMenu",null,null,null,"its .osrel names ZFSBootMenu"]
["vdzbm1","/zbm","loader/copy.efi",{size},"{zbm}",null,"Void Linux","6.12.1","systemd-stub 256.6","quiet","a copy of EFI/ZBM/v.efi"]
["vda1","/a","EFI/BOOT/BOOTX64.EFI",5,"{zbm}",null,"Void Linux","6.12.1","systemd-stub 256.6","quiet","a copy of EFI/ZBM/VMLINUZ.EFI"]
["vda1","/a","loader/copy.bin",5,null,null,"Void Linux","6.12.1","systemd-stub 256.6","quiet","a copy of EFI/BOOT/BOOTX64.EFI"]
["vda1","/a","EFI/ZBM/VMLINUZ.EFI",5,"{zbm}",null,"Void Linux","6.12.1","systemd-stub 256.6","quiet","it is in a zbm directory"]
["vda1","/a","efi/zbm/Own.Efi",0,"{zbm}",null,"Void Linux","6.12.1","systemd-stub 256.6","quiet","it is in a zbm directory"]
["vda1","/a","EFI/ZBM/vmlinuz.efi",5,null,null,"Void Linux","6.12.1","systemd-stub 256.6","quiet","a copy of EFI/ZBM/VMLINUZ.EFI"]
["vda1","/a","EFI/a/zfsbootmenu-v3.1.0.EFI",0,"{zbm}",null,"Void Linux","6.12.1","systemd-stub 256.6","quiet","its file name is ZFSBootMenu's"]"#
        );
        assert_eq!(table(v.arr_at(&["images"])), want);
        // On a BE the fallback path's has its own rule, before the copies'.
        let mut images = find_images(&sys, &esps, true);
        images.retain(|i| i.why == NO_ROOT);
        assert_eq!(images.iter().map(|i| i.size).collect::<Vec<_>>(), [2]);
    }

    /// Each kind of BE, by its name (y is a pool, x/a isn't listed, stuck legacy): its
    /// /boot read, or why not; the commands run and the warnings ("@" for where
    /// a BE is mounted).  `TrueNAS`'s isn't listed.
    #[test]
    fn boot_environments() {
        const AT: &str = "/run/bko-holt/zbm-be-";
        let t = Tree::new("zbm-bes");
        let files = "/boot/vmlinuz-1 /boot/vmlinux /boot/linux-2 /boot/kernel /boot/initramfs-1.img
            /boot/initrd /boot/Vmlinuz /boot/my-linux /boot/vmlinuz.d/linux /boot/vmlinu /boot/init
            /boot/initramf @file @child/initrd-c @child/boot/linux-no @le-g_a.c+y/boot/linux-l @stuck/kernel-s";
        for file in files.split_whitespace() {
            t.file(&file.replace('@', AT), "");
        }
        t.symlink("/boot/linux", "linux-2");
        t.file("/mnt/be/boot/vmlinuz-e", "");
        let mounted = "1 0 0:1 / / rw - zfs z/ROOT/booted rw\n2 1 0:2 / /mnt/be rw - zfs z/ROOT/elsewhere rw\n";
        t.file("/proc/self/mountinfo", mounted);
        let tools = r#"{"datasets": [
            {"name": "boot-pool/ROOT/25", "mountpoint": "legacy", "mounted": "yes"},
            {"name": "w/locked", "mountpoint": "/", "mounted": "yes", "keystatus": "unavailable"},
            {"name": "x", "properties": {"org.zfsbootmenu:commandline": {"value": "far"}}},
            {"name": "x/a/locked-child", "mountpoint": "/"}, {"name": "x/a/locked-child/b", "keystatus": "unavailable"},
            {"name": "y", "mountpoint": "/", "keystatus": "unavailable"},
            {"name": "z/ROOTx", "properties": {"org.zfsbootmenu:commandline": {"value": "beside"}}},
            {"name": "z/ROOT", "properties": {"org.zfsbootmenu:commandline": {"value": "near"}}},
            {"name": "z/ROOT", "properties": {"org.zfsbootmenu:commandline": {"value": "again"}}},
            {"name": "z/ROOT/booted", "mountpoint": "/", "mounted": "yes"},
            {"name": "z/ROOT/child", "mountpoint": "/", "origin": "z/ROOT/booted@s"},
            {"name": "z/ROOT/child/a", "mountpoint": "/boot/efi"},
            {"name": "z/ROOT/child/boot", "mountpoint": "/boot"}, {"name": "z/ROOT/child/boot2", "mountpoint": "/boot"},
            {"name": "z/ROOT/le-g_a.c+y", "mountpoint": "legacy", "properties": {
                "org.zfsbootmenu:active": {"value": "on"}, "org.zfsbootmenu:commandline": {"value": ""}}},
            {"name": "z/ROOT/elsewhere", "mountpoint": "/", "mounted": "yes"}, {"name": "z/ROOT/file", "mountpoint": "/"},
            {"name": "z/ROOT/nomount", "mountpoint": "/"}, {"name": "z/ROOT/not:safe", "mountpoint": "/"},
            {"name": "z/ROOT/not safe", "mountpoint": "/"}, {"name": "z/ROOT/stuck/boot", "mountpoint": "/boot"},
            {"name": "z/ROOT/stuck", "mountpoint": "legacy", "properties": {"org.zfsbootmenu:active": {"value": "on"}}}],
            "imported_pools": [{"name": "w", "properties": {"bootfs": ""}}, {"name": "w", "properties": {"bootfs": "w/2"}},
            {"name": "y", "properties": {"bootfs": "-"}},
            {"name": "z", "properties": {"bootfs": "z/ROOT/booted"}}]}"#;
        let tools = parse(tools).unwrap();
        let calls = "\
mount -t zfs -o ro,zfsutil,nodev,nosuid,noexec z/ROOT/child/boot @child
umount @child
mount -t zfs -o ro,nodev,nosuid,noexec z/ROOT/le-g_a.c+y @le-g_a.c+y
umount @le-g_a.c+y
mount -t zfs -o ro,zfsutil,nodev,nosuid,noexec z/ROOT/nomount @nomount
mount -t zfs -o ro,zfsutil,nodev,nosuid,noexec z/ROOT/stuck/boot @stuck
umount @stuck";
        let calls = calls.replace('@', AT);
        let fails = |c: &str| c.ends_with("nomount") || c == format!("umount {AT}stuck");
        let works = calls.lines().filter(|call| !fails(call));
        let runner = works.fold(FakeRunner::default(), |runner, call| runner.with(call, ""));
        let called = runner.calls.clone();
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let v = json(&sys, &[], &tools);
        called.borrow_mut().dedup(); // (A umount that fails is tried again.)
        assert_eq!(called.take().join("\n"), calls);
        let said = sys.warnings().join("\n").replace(AT, "@");
        let start = "ZFSBootMenu: can't make @file to read boot environment file's /boot: ";
        let end = "
ZFSBootMenu: a read-only mount of z/ROOT/nomount at @nomount failed, so boot.zfsbootmenu doesn't list boot environment nomount's kernels
ZFSBootMenu: z/ROOT/stuck/boot is still mounted read-only at @stuck; `umount @stuck` when this dump is done";
        assert!(said.starts_with(start) && said.ends_with(end), "{said}");
        assert_eq!(said.lines().count(), 3);
        let want = r#"{"images":[],"pools":[{"name":"w","bootfs":""},{"name":"x","bootfs":null},{"name":"y","bootfs":null},{"name":"z","bootfs":"z/ROOT/booted"}],"bes":["#;
        assert!(v.compact().starts_with(want));
        let want = r#"name dataset pool bootfs mounted origin commandline commandline_from locked read kernels initramfs
["locked","w/locked","w",false,true,null,null,null,true,false,[],[]]
["locked-child","x/a/locked-child","x",false,false,null,"far","x",true,false,[],[]]
["y","y","y",false,false,null,null,null,true,false,[],[]]
["booted","z/ROOT/booted","z",true,true,null,"near","z/ROOT",false,true,["kernel","linux","linux-2","vmlinux","vmlinuz-1"],["initramfs-1.img","initrd"]]
["child","z/ROOT/child","z",false,false,"z/ROOT/booted@s","near","z/ROOT",false,true,[],["initrd-c"]]
["elsewhere","z/ROOT/elsewhere","z",false,true,null,"near","z/ROOT",false,true,["vmlinuz-e"],[]]
["file","z/ROOT/file","z",false,false,null,"near","z/ROOT",false,false,[],[]]
["le-g_a.c+y","z/ROOT/le-g_a.c+y","z",false,false,null,"","z/ROOT/le-g_a.c+y",false,true,["linux-l"],[]]
["nomount","z/ROOT/nomount","z",false,false,null,"near","z/ROOT",false,false,[],[]]
["not safe","z/ROOT/not safe","z",false,false,null,"near","z/ROOT",false,false,[],[]]
["not:safe","z/ROOT/not:safe","z",false,false,null,"near","z/ROOT",false,false,[],[]]
["stuck","z/ROOT/stuck","z",false,false,null,"near","z/ROOT",false,true,["kernel-s"],[]]"#;
        assert_eq!(table(v.arr_at(&["bes"])), want);
        // Not privileged: only the mounted ones', an empty /boot, no mount tried (and said to fail).
        let t = Tree::new("zbm-empty");
        t.file("/proc/self/mountinfo", mounted);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let v = json(&sys, &[], &tools).compact();
        assert_eq!(v.matches(r#""read":true,"kernels":[]"#).count(), 2);
        assert!(sys.warnings().is_empty());
        // `TrueNAS`'s booted BE isn't `ZFSBootMenu`'s.
        let mut bes = crate::zfs_be::list(&tools);
        assert!(root_is_be(&bes));
        bes.retain(|be| be.rule == Rule::TrueNas || !be.mounted);
        assert!(!root_is_be(&bes));
    }

    /// What is read of the BEs z/a and z/b, which `zfs list` calls mounted, by
    /// the mount table: the kernels in their /boot, or why there are none.
    #[test]
    fn mounted_environments() {
        const AT: &str = "/run/bko-holt/zbm-be-";
        const A_AT_ROOT: &str = "1 0 0:1 / / - zfs z/a rw";
        const B: &str = "2 1 0:2 / /mnt/b - zfs z/b rw";
        const LIVE: &str = "1 0 0:9 / / - overlay o rw,lowerdir=/x:/run/a,upperdir=/run/up/u";
        let t = Tree::new("zbm-mounted");
        for file in [
            "/boot",
            "/mnt/b/boot",
            "/mnt/b b/boot",
            "/mnt/child",
            "/run/a/boot",
        ] {
            t.file(
                &format!("{file}/vmlinuz{}", file.replace(['/', ' '], "-")),
                "",
            );
        }
        t.file(&format!("{AT}b/vmlinuz-private"), "");
        let private = format!("mount -t zfs -o ro,zfsutil,nodev,nosuid,noexec z/b/boot {AT}b");
        let read = |mounts: &[&str], a: &str, child: &str| {
            t.file(
                "/proc/self/mountinfo",
                mounts.join("\n").replace(" - ", " rw - "),
            );
            let runner = FakeRunner::default()
                .with(&private, "")
                .with(&format!("umount {AT}b"), "");
            let tools = format!(
                r#"{{"datasets": [{{"name": "z/a", "mountpoint": "/", "mounted": "{a}"}},
                    {{"name": "z/b", "mountpoint": "/", "mounted": "yes"}}{child}]}}"#
            );
            let sys = Sys::new(t.root(), Box::new(runner), true);
            let v = json(&sys, &[], &parse(&tools).unwrap());
            let kernels = |be: &Value| match be.get("read").and_then(Value::as_bool) {
                Some(true) => be.get("kernels").unwrap().compact(),
                _ => "unread".to_string(),
            };
            let bes: Vec<String> = v.arr_at(&["bes"]).iter().map(kernels).collect();
            bes.join(" ")
        };
        let both = |mounts: &[&str]| read(mounts, "yes", "");
        let booted = r#"["vmlinuz-boot"]"#;
        let there = r#"["vmlinuz-boot"] ["vmlinuz-mnt-b-boot"]"#;
        assert_eq!(both(&[A_AT_ROOT, B]), there);
        // (In the order of the table, the last at / is the one on top.)
        assert_eq!(
            both(&[
                "1 0 0:3 / / - tmpfs t rw",
                "3 1 0:1 / / - zfs z/a rw",
                "2 3 0:2 / /mnt/b - zfs z/b rw"
            ]),
            there
        );
        // A path with a space; another place hidden by what is mounted over it.
        let odd = r"4 1 0:2 / /mnt/b\040b - zfs z/b rw";
        let hidden = [
            "5 1 0:2 / /srv/b - zfs z/b rw",
            "6 1 0:5 / /srv - tmpfs t rw",
        ];
        let odd = [A_AT_ROOT, odd, hidden[0], hidden[1]];
        assert_eq!(both(&odd), r#"["vmlinuz-boot"] ["vmlinuz-mnt-b-b-boot"]"#);
        // Only a directory of it, a snapshot of it, or nothing.
        let unread = format!("{booted} unread");
        for b in [
            "2 1 0:2 /boot /mnt/b - zfs z/b rw",
            "2 1 0:2 / /mnt/b - zfs z/b@s ro",
            "",
        ] {
            assert_eq!(both(&[A_AT_ROOT, b]), unread, "{b}");
        }
        // / is an overlay of z/a, or it isn't a BE's at all.
        assert_eq!(both(&[LIVE, "3 1 0:1 / /run/a - zfs z/a rw", B]), there);
        let disk = "1 0 8:1 / / - ext4 /dev/sda1 rw";
        let a = "3 1 0:1 / /run/a - zfs z/a rw";
        assert_eq!(
            both(&[disk, a, B]),
            r#"["vmlinuz-run-a-boot"] ["vmlinuz-mnt-b-boot"]"#
        );
        // No table: the one that is mounted is the booted one; of two, none is known to be.
        assert!(read(&[], "no", "").ends_with(booted));
        assert_eq!(both(&[]), "unread unread");
        // A table without / (in a chroot): it is read where it is, the only one or not.
        let only_there = r#"unread ["vmlinuz-mnt-b-boot"]"#;
        assert_eq!(read(&[B], "no", ""), only_there);
        // Its child for /boot, mounted or not, and one that is only a container.
        let child = r#", {"name": "z/b/boot", "mountpoint": "/boot"}"#;
        let mounted = "7 2 0:7 / /mnt/child - zfs z/b/boot rw";
        assert_eq!(
            read(&[A_AT_ROOT, B, mounted], "yes", child),
            format!(r#"{booted} ["vmlinuz-mnt-child"]"#)
        );
        assert_eq!(
            read(&[A_AT_ROOT, B], "yes", child),
            format!(r#"{booted} ["vmlinuz-private"]"#)
        );
        let none = child.replace('}', r#", "canmount": "off"}"#);
        assert_eq!(read(&[A_AT_ROOT, B], "yes", &none), there);
        // The booted one's child is in its place: /boot.
        let at_boot = [
            "1 0 0:2 / / - zfs z/b rw",
            "7 1 0:7 / /boot - zfs z/b/boot rw",
        ];
        assert!(read(&at_boot, "no", child).ends_with(booted));
    }
}
