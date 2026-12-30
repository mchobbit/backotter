//! The dump's `keyboard` section (holt-json.md, "The dump's new facts
//! (J15)", `keyboard`; rescue-screens.md, "What the screens need from
//! bko-holt", item 6): the machine's keyboard layout, so the stick can offer
//! it before the repository password, and the layout its start-up prompt
//! takes a disk passphrase in.
//!
//! ```text
//! "keyboard": {
//!   "console": {"source": "/etc/default/keyboard", "native": null, "cmdline": null},
//!   "boot_prompt": {"where": "initramfs", "builder": "initramfs-tools",
//!                   "native": null, "us_fallback": false,
//!                   "why": "conf-hooks.d/cryptsetup KEYMAP=y (vda3_crypt)",
//!                   "xkb": {"layout": "de", "variant": "nodeadkeys"}},
//!   "prompts": [{"kind": "luks", "name": "vda3_crypt", "uuid": "...",
//!                "device": "vda3", "where": "initramfs",
//!                "xkb": {"layout": "de", "variant": "nodeadkeys"}}],
//!   "xkb": {"source": "/etc/default/keyboard", "model": "pc105",
//!           "layout": "de", "variant": "nodeadkeys", "options": null},
//!   "desktop": null,
//!   "at_setup": null,
//!   "canonical": {"layout": "de", "variant": "nodeadkeys", "from": "xkb"},
//!   "notes": []
//! }
//! ```
//!
//! - `console`: what the console loads at boot, in the platform's own name
//!   (`native`: Linux's kbd keymap, FreeBSD's vt or DragonFly's syscons
//!   keymap, wscons's encoding, illumos's layout), the file it came from,
//!   and a keymap the boot entries put on the kernel command line
//!   (Linux: /etc/kernel/cmdline, /etc/default/grub, BLS entries; never
//!   /proc/cmdline, the running kernel's).
//! - `xkb`: the system's X11 default (the X server's config, Debian's
//!   /etc/default/keyboard, systemd's vconsole.conf `XKB*`).
//! - `canonical`: the layout in XKB's names, `from` `xkb` or `console`
//!   (a console name turned into XKB's by `TABLE` and its rules, as
//!   systemd's kbd-model-map does on Linux); null when neither says.
//! - `boot_prompt`: where an encrypted system's passphrase is typed at
//!   start-up (`initramfs`, `grub`, `loader`, `boot`, `system`: by the
//!   running system after switch-root, `none`), by which `builder`, with
//!   which `native` map, `us_fallback` when no map is loaded there (null:
//!   not known), `why` in words, and `xkb` its layout in XKB's names when
//!   known (US for `us_fallback`), for bko-rescue's "The keyboard at
//!   start-up".  On Linux each container is placed (`linux_asks`): under
//!   / or /usr, or crypttab's `initramfs`, the initramfs's; crypttab's
//!   others the running system's; `noauto`, key files and random keys ask
//!   nothing.  Two prompts in different layouts give no layout here; the
//!   `prompts` list says which takes which.  Plymouth isn't told apart from
//!   its initramfs: it takes the keymap the initramfs loaded.
//! - `prompts`: each container a start-up prompt asks the passphrase of,
//!   at each prompt that asks it (open question 34): `kind` (the plan's
//!   key kind: `luks`, `zfs`, `geli`, `softraid`), `name` (the dm-crypt or
//!   crypttab name, the ZFS encryption root, the GELI provider's device,
//!   the softraid volume), `uuid` (LUKS's, the volume's DUID), `device`
//!   (what it sits on), `where` and `xkb` as in `boot_prompt`.  In order:
//!   GRUB's, the initramfs's, the running system's; a container GRUB opens
//!   and the initramfs asks again is in it twice, unless the initramfs
//!   has a key for it (crypttab's, `cryptkey=`, `rd.luks.key=`,
//!   mkinitcpio's /crypto_keyfile.bin).  FreeBSD: the loader's for a
//!   GELIBOOT provider, else `system`; OpenBSD: /'s volume only.  A
//!   container it doesn't name isn't asked at start-up.  Empty when
//!   nothing is asked; null when not known: the dump names no /, more
//!   than 32 entries, or too big for the section.  It names nothing
//!   `storage` doesn't.
//! - `desktop`: the users' own layouts (KDE's kxkbrc, GNOME's dconf, Xfce's
//!   xfconf, sway, Hyprland, COSMIC), only with dump's
//!   `--keyboard-desktop` (open question 3); a list of `{source, layouts}`,
//!   deduplicated, with no user name or path, at most 16 lists of 8; null
//!   without the flag or with no user's home to read.
//! - `at_setup`: always null here: the backup tool's to fill, with the
//!   layout the repository password was typed in at set-up.
//!
//! Every field may be null.  Files only, but illumos's `svcprop`.  Haiku's
//! `Key_map` is binary: null in version 1.

use crate::json::{Obj, Value};
use crate::lukskeys::CALAMARES_KEY_FILE;
use crate::other::Family;
use crate::sys::Sys;

/// The most of a configuration file read here.
const FILE_MAX: u64 = 64 << 10;
/// The most of a dconf database read (GNOME's input sources).
const DCONF_MAX: u64 = 8 << 20;
/// The most homes looked in with --keyboard-desktop.
const HOMES_MAX: usize = 64;
/// The most layouts kept of one desktop list, and the most lists kept:
/// the section stays well under the stick's 16 KiB (`stick::SECTION_MAX`)
/// whatever the users write (review of RT10l).
const LAYOUTS_MAX: usize = 8;
const DESKTOP_MAX: usize = 16;

/// What the section needs besides the files: the family (None: Linux),
/// the dump's initramfs builder (`boot.initramfs.generator`) and its
/// `storage`, for whether a passphrase is asked at start-up.
pub(crate) struct Input<'a> {
    pub(crate) fam: Option<Family>,
    pub(crate) generator: Option<&'a str>,
    pub(crate) storage: &'a Value,
}

/// An XKB layout and variant.
pub(crate) type Xkb = (String, Option<String>);

/// The text of a file no bigger than `FILE_MAX`.
fn small(sys: &Sys, abs: &str) -> Option<String> {
    if sys.file_size(abs)? > FILE_MAX {
        return None;
    }
    sys.read(abs)
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// The value of the last `KEY=value` in a shell-like file, its quotes off.
fn assignment(sys: &Sys, abs: &str, key: &str) -> Option<String> {
    nonempty(last_assign(&small(sys, abs)?, key))
}

/// A name as safe to put in the dump: printable ASCII without blanks, at most
/// 64 bytes; quotes around it are taken off.
fn word(s: &str) -> Option<String> {
    let s = s.trim().trim_matches(['"', '\'']);
    (!s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_graphic())).then(|| s.to_string())
}

/// The paths of DIR's files whose names end in EXT, in `Sys::list`'s order.
fn files_ending(sys: &Sys, dir: &str, ext: &str) -> impl Iterator<Item = String> {
    sys.list(dir)
        .into_iter()
        .filter(move |f| f.ends_with(ext))
        .map(move |f| format!("{dir}/{f}"))
}

/// LINE up to its comment.
fn uncommented(line: &str) -> &str {
    line.split_once('#').map_or(line, |(code, _)| code)
}

/// TEXT's lines without their comments and the blanks around them.
fn settings(text: &str) -> impl DoubleEndedIterator<Item = &str> {
    text.lines().map(|l| uncommented(l).trim())
}

/// The X11 model, layout, variant and options, as /etc/default/keyboard and
/// vconsole.conf name them.
const XKB_KEYS: [&str; 4] = ["XKBMODEL", "XKBLAYOUT", "XKBVARIANT", "XKBOPTIONS"];

/// /etc/default/grub and its drop-ins.
fn grub_defaults(sys: &Sys) -> String {
    with_dropins(sys, "/etc/default/grub", &["/etc/default/grub.d"], ".cfg")
}

/// mkinitcpio.conf and its drop-ins.
fn mkinitcpio_conf(sys: &Sys) -> String {
    with_dropins(sys, "/etc/mkinitcpio.conf", &["/etc/mkinitcpio.conf.d"], ".conf")
}

/// The words of CONF's last `KEY=(...)` line, each without the MARKS around it
/// (parentheses and quotes); None with no such line.  An array over several
/// lines isn't read past its first.
fn mkinitcpio_words<'a>(conf: &'a str, key: &str, marks: &[char]) -> Option<Vec<&'a str>> {
    let array = settings(conf)
        .rev()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))?;
    let words = array.split_whitespace().map(|w| w.trim_matches(marks));
    Some(words.filter(|w| !w.is_empty()).collect())
}

// ---- the console ------------------------------------------------------------

/// What sets the console's keymap, the keymap's name, and the one on the
/// kernel's command line.
struct Console {
    source: Option<String>,
    native: Option<String>,
    cmdline: Option<String>,
}

/// A keymap file's name without its directory and extensions
/// (/etc/keymap/de-latin1.bmap.gz, de-latin1.map, GRUB's de.gkb).
fn keymap_name(p: &str) -> Option<String> {
    let file = p.rsplit('/').next().unwrap_or(p);
    let name = [".gz", ".bmap", ".map", ".kmap", ".kbd", ".gkb"]
        .iter()
        .fold(file, |name, ext| name.strip_suffix(ext).unwrap_or(name));
    word(name)
}

/// The console keymap the boot entries put on the kernel command line
/// (`vconsole.keymap=`, `rd.vconsole.keymap=`): None when no entry names one,
/// or when they name different ones.
fn boot_cmdline_keymap(sys: &Sys) -> Option<String> {
    // autorewritten
    let mut keymaps = boot_cmdlines(sys).into_iter().filter_map(|line| {
        // The last one on a line counts, as it does for the kernel.
        let last = line.split_whitespace().rev().find_map(|w| {
            w.strip_prefix("rd.vconsole.keymap=")
                .or_else(|| w.strip_prefix("vconsole.keymap="))
        });
        last.and_then(word)
    });
    let first = keymaps.next()?;
    keymaps.all(|k| k == first).then_some(first)
}

/// The kernel command lines of the machine's own boot entries:
/// /etc/kernel/cmdline, /etc/default/grub's `GRUB_CMDLINE_LINUX` and
/// `GRUB_CMDLINE_LINUX_DEFAULT`, and the `options` of the Boot Loader
/// Specification's entries.  Not /proc/cmdline: that is the running kernel's,
/// a one-off boot's or, in a stick's chroot, the stick's.
fn boot_cmdlines(sys: &Sys) -> Vec<String> {
    // autorewritten
    /// The most entries read of one directory.
    const ENTRIES_MAX: usize = 64;
    let mut lines: Vec<String> = small(sys, "/etc/kernel/cmdline").into_iter().collect();
    let grub = grub_defaults(sys);
    lines.extend(last_assign(&grub, "GRUB_CMDLINE_LINUX"));
    lines.extend(last_assign(&grub, "GRUB_CMDLINE_LINUX_DEFAULT"));
    for dir in [
        "/boot/loader/entries",
        "/efi/loader/entries",
        "/boot/efi/loader/entries",
    ] {
        for entry in files_ending(sys, dir, ".conf").take(ENTRIES_MAX) {
            let entry = small(sys, &entry).unwrap_or_default();
            let options = entry.lines().filter_map(|l| l.trim().strip_prefix("options"));
            lines.extend(options.map(str::to_string));
        }
    }
    lines
}

/// What may be around a word of mkinitcpio.conf's arrays.
const ARRAY_MARKS: [char; 4] = ['(', ')', '"', '\''];

/// The words of LINES, the boot entries' command lines.
fn cmdline_words(lines: &[String]) -> impl Iterator<Item = &str> {
    lines.iter().flat_map(|l| l.split_whitespace())
}

/// VALUES without those SAME as an earlier one.
fn distinct<'a>(values: impl Iterator<Item = &'a str>, same: fn(&str, &str) -> bool) -> Vec<&'a str> {
    let mut kept: Vec<&str> = Vec::new();
    for v in values {
        if !kept.iter().any(|k| same(k, v)) {
            kept.push(v);
        }
    }
    kept
}

/// Whether the initramfs opens the containers under / with a key where
/// crypttab doesn't name them: one on the kernel command line (Arch's
/// `cryptkey=`, systemd's and dracut's `rd.luks.key=`), or
/// `/crypto_keyfile.bin` in mkinitcpio's `FILES`, which Arch's `encrypt` hook
/// takes by itself.
fn initramfs_keyed(sys: &Sys) -> bool {
    let lines = boot_cmdlines(sys);
    let conf = mkinitcpio_conf(sys);
    cmdline_words(&lines).any(|w| w.starts_with("cryptkey=") || w.starts_with("rd.luks.key="))
        || mkinitcpio_words(&conf, "FILES", &ARRAY_MARKS).is_some_and(|files| files.contains(&CALAMARES_KEY_FILE))
}

/// `boot.initramfs.encrypt_key` (docs/design/pearos.md, "Real run"): the key
/// file with which mkinitcpio's `encrypt` hook opens the `cryptdevice=`
/// container by itself, and which crypttab may not name.  The stock hook takes
/// `/crypto_keyfile.bin`, or the PATH of `cryptkey=rootfs:PATH`, when the
/// initramfs has it, and mkinitcpio puts there what `FILES` lists.  pearOS's
/// Calamares (luksbootkeyfile) writes `none` as crypttab's key and the file into
/// `FILES`: the container has a keyslot for the file beside the passphrase's,
/// which load must give back.
///
/// `{"file", "present" (a file at the dump), "cryptdevice"}`, the last each
/// different `cryptdevice=` of the boot entries (`boot_cmdlines`).  Which
/// container a value names is load's to judge (the stock hook honours one).
///
/// None when the hook opens nothing with a file it finds in the initramfs: no
/// `encrypt` in `HOOKS` (systemd's `sd-encrypt` reads crypttab.initramfs and
/// `rd.luks.key=`, never this file by itself); the file not in `FILES`; a
/// `cryptkey=` on a device (which the hook prefers to the file), or two
/// different ones; no `cryptdevice=`.
pub(crate) fn encrypt_hook_key(sys: &Sys) -> Option<Value> {
    // autorewritten
    let conf = mkinitcpio_conf(sys);
    if !mkinitcpio_words(&conf, "HOOKS", &ARRAY_MARKS)?.contains(&"encrypt") {
        return None;
    }
    let files = mkinitcpio_words(&conf, "FILES", &ARRAY_MARKS)?;
    let lines = boot_cmdlines(sys);
    let values = |option| cmdline_words(&lines).filter_map(move |w| w.strip_prefix(option));
    let file = match distinct(values("cryptkey="), str::eq)[..] {
        [] => CALAMARES_KEY_FILE,
        [key] => key.strip_prefix("rootfs:")?,
        _ => return None,
    };
    let devices = distinct(values("cryptdevice=").filter(|d| !d.is_empty()), str::eq);
    if !files.contains(&file) || devices.is_empty() {
        return None;
    }
    Some(
        Obj::new()
            .set("file", file)
            .set("present", sys.is_file(file))
            .set("cryptdevice", devices)
            .build(),
    )
}

/// The systems (os-release's ID) whose Calamares puts `/crypto_keyfile.bin` into
/// dracut's `install_items` with `none` as crypttab's key, and whose restore
/// gives that file its keyslot back (`dracut_key`).
pub(crate) const DRACUT_KEY_SYSTEMS: [&str; 2] = ["mocaccinoos", "openmamba"];

/// `boot.initramfs.dracut_key` (docs/design/mocaccino.md): the key file
/// dracut's `install_items` carries into the initramfs for the containers the
/// boot entries name, and which crypttab may not name.  `MocaccinoOS`'s
/// Calamares (luksbootkeyfile, dracutlukscfg) writes `none` as crypttab's key,
/// puts `/crypto_keyfile.bin` into a second keyslot of the LUKS1 root, and
/// `install_items+=" /etc/crypttab /crypto_keyfile.bin "` into
/// /etc/dracut.conf.d/calamares-luks.conf: load must give that keyslot back.
/// (Whether the initramfs opens / with the file by itself isn't known; the
/// keyslot is the source's either way.)
///
/// `{"file", "present" (a file at the dump), "luks_uuid", "opens"}`: the file
/// and the UUIDs as `dracut_key_parts` has them, None where it is None, and,
/// where the file is there, `dracut_key_opens`'s answers.
pub(crate) fn dracut_key(sys: &Sys) -> Option<Value> {
    // autorewritten
    let (file, uuids) = dracut_key_parts(sys)?;
    let present = sys.is_file(&file);
    let opens = present.then(|| dracut_key_opens(sys, &file, &uuids)).flatten();
    Some(
        Obj::new()
            .set("file", file)
            .set("present", present)
            .set("luks_uuid", uuids)
            .set_some("opens", opens)
            .build(),
    )
}

/// `dracut_key`'s file, when it is there: one of the candidates
/// `crate::lukskeys::record` tries (an `rd.luks.key=` path need not be
/// `/crypto_keyfile.bin`, and the record must hold it with its slot,
/// `Builder::untabbed_key`).  Runs no cryptsetup.
pub(crate) fn dracut_key_file(sys: &Sys) -> Option<String> {
    let (file, _) = dracut_key_parts(sys)?;
    sys.is_file(&file).then_some(file)
}

/// `dracut_key`'s file and container UUIDs: `rd.luks.key=`'s path, else
/// `/crypto_keyfile.bin`, and each different UUID of `rd.luks.uuid=` (its `luks-`
/// taken off) and `rd.luks.name=UUID=NAME`, from the boot entries' command
/// lines.  None: another system than `DRACUT_KEY_SYSTEMS` (its dump and its
/// restore stay as they were), a key on a device or two different ones, the
/// file not in `install_items`, or no container named.
fn dracut_key_parts(sys: &Sys) -> Option<(String, Vec<String>)> {
    // autorewritten
    if !DRACUT_KEY_SYSTEMS.contains(&crate::osrel::read(sys)?.get("ID")?) {
        return None;
    }
    let conf = dracut_conf(sys);
    let lines = boot_cmdlines(sys);
    let keys = cmdline_words(&lines).filter_map(|w| w.strip_prefix("rd.luks.key="));
    let file = match distinct(keys, str::eq)[..] {
        [] => CALAMARES_KEY_FILE,
        [key] => path_in_initramfs(key)?,
        _ => return None,
    };
    let uuids = cmdline_words(&lines).filter_map(|w| {
        let uuid = w
            .strip_prefix("rd.luks.uuid=")
            .or_else(|| w.strip_prefix("rd.luks.name=")?.split('=').next())?;
        Some(uuid.strip_prefix("luks-").unwrap_or(uuid)).filter(|u| !u.is_empty())
    });
    let uuids = distinct(uuids, str::eq_ignore_ascii_case);
    if !dracut_install_items(&conf).contains(&file) || uuids.is_empty() {
        return None;
    }
    Some((file.to_string(), uuids.into_iter().map(str::to_string).collect()))
}

/// The path of `rd.luks.key=PATH[:DEVICE[:...]]`; None when it is on a device.
fn path_in_initramfs(key: &str) -> Option<&str> {
    let mut fields = key.split(':');
    let path = fields.next().filter(|p| p.starts_with('/'))?;
    fields.next().is_none_or(str::is_empty).then_some(path)
}

/// The words of `install_items` once dracut has read CONF: `+=` adds, `=`
/// starts over.
fn dracut_install_items(conf: &str) -> Vec<&str> {
    // autorewritten
    let mut items = Vec::new();
    for line in settings(conf) {
        let value = match line.split_once('=') {
            Some(("install_items+", value)) => value,
            Some(("install_items", value)) => {
                items.clear();
                value
            }
            _ => continue,
        };
        items.extend(value.trim_matches(['"', '\'', ' ']).split_whitespace());
    }
    items
}

/// dracut's configuration as dracut itself reads it: /etc/dracut.conf, then the
/// drop-ins of both directories in one list sorted by name (its
/// `dropindirs_sort`: `sort -Vu`, here `natural_cmp`), a file of /etc in place
/// of /usr/lib's of the same name (a link to /dev/null masks it).
/// `with_dropins`, which reads one directory after the other, would get
/// `install_items`' resets wrong.
fn dracut_conf(sys: &Sys) -> String {
    // autorewritten
    const DIRS: [&str; 2] = ["/etc/dracut.conf.d", "/usr/lib/dracut/dracut.conf.d"];
    let mut conf = small(sys, "/etc/dracut.conf").unwrap_or_default();
    let mut names: Vec<String> = DIRS.iter().flat_map(|dir| sys.list(dir)).collect();
    names.retain(|f| f.ends_with(".conf"));
    names.sort_by(|a, b| crate::sys::natural_cmp(a, b));
    names.dedup();
    for name in names {
        let there = |path: &String| sys.exists(path) || sys.readlink(path).is_some();
        if let Some(path) = DIRS.map(|dir| format!("{dir}/{name}")).iter().find(|p| there(p)) {
            conf.push('\n');
            conf.push_str(&small(sys, path).unwrap_or_default());
        }
    }
    conf
}

/// `dracut_key`'s `opens`: for each container of UUIDS whose device the dump
/// finds (`luks_device_of`), whether the key file FILE opens it
/// (`dracut_key_opens_one`).  This is the evidence load needs before it gives
/// the file a keyslot; null, not known, gives it none.
///
/// Left out: a container crypttab gives a key (`crypttab_keys_it`), as load's
/// crypttab steps cover it and never read `opens`.  Null for each, with a
/// warning: a FILE that isn't a plain one (`crate::lukskeys::plain_file`, the
/// rule by which the dump's record tries files).  None, no field: under
/// --sysroot (no command runs), without root (the file is root's), or without
/// cryptsetup.
fn dracut_key_opens(sys: &Sys, file: &str, uuids: &[String]) -> Option<Value> {
    // autorewritten
    if !sys.privileged || !sys.runs_commands() || !sys.installed("cryptsetup") {
        return None;
    }
    let crypttab = sys.read("/etc/crypttab").unwrap_or_default();
    let crypttab = crate::mounts::parse_crypttab(&crypttab);
    let crypttab: Vec<Value> = crypttab.iter().map(|line| line.to_json(None)).collect();
    let plain = crate::lukskeys::plain_file(sys, file);
    let mut opens = Obj::new();
    for uuid in uuids {
        let Some((dev, mapping)) = luks_device_of(sys, uuid) else {
            continue;
        };
        if !crypttab_keys_it(&crypttab, mapping.as_deref(), uuid) {
            let answer = plain.then(|| dracut_key_opens_one(sys, file, &dev)).flatten();
            opens.put(uuid, answer);
        }
    }
    if !plain && !opens.is_empty() {
        sys.warn(format!(
            "dracut's key file {file} isn't a plain file (a symbolic link on its path, empty, or over 8 MiB): \
             whether it opens the containers rd.luks.uuid= names wasn't tried, and a restore gives it no keyslot"
        ));
    }
    Some(opens.build())
}

/// Whether CRYPTTAB (its lines in the dump's shape) gives a key to the
/// container of LUKS UUID U, open as MAPPING.  By load's own rule, so that the
/// two never disagree: the line named MAPPING (load's `dm.dm_name`) or whose
/// device is `UUID=U`.  One that names the device another way (`/dev/vda2`)
/// isn't load's line for the container.
fn crypttab_keys_it(crypttab: &[Value], mapping: Option<&str>, u: &str) -> bool {
    use crate::load::layout::{crypttab_gives_key, crypttab_line};
    // Not open: a name no line has, as crypttab's first field is never empty.
    crypttab_line(crypttab, mapping.unwrap_or(""), Some(u)).is_some_and(crypttab_gives_key)
}

/// Whether the key file FILE opens the LUKS device DEV: true where cryptsetup
/// opened a key slot no token holds (LUKS1, or LUKS2 where no token holds one:
/// where it opened it at all), false where it said that no key is available
/// (its exit 2).  None where that isn't known, with a warning: a token's slot, or
/// none named beside a token's; another failure, or the time limit; a header the
/// dump can't read.
fn dracut_key_opens_one(sys: &Sys, file: &str, dev: &str) -> Option<bool> {
    // autorewritten
    use crate::lukskeys::KeyTest;
    let why = match dracut_key_test(sys, file, dev)? {
        KeyTest::Opens(_) => return Some(true),
        KeyTest::NotKey => return Some(false),
        // `test_key` has said why.
        KeyTest::Unknown => return None,
        KeyTest::Token(slot) => format!("opened key slot {slot}, which a token holds"),
        KeyTest::Unsaid(_) => {
            "succeeded but didn't say which key slot opened, and a token of the header holds one".to_string()
        }
    };
    sys.warn(format!(
        "{dev}: cryptsetup's test of dracut's key file {file} {why}: whether it is a key of the container \
         isn't known, and a restore gives it no keyslot by that"
    ));
    None
}

/// cryptsetup's test of the key file FILE on the LUKS device DEV: the dump's
/// record of key files has the answer where it tried them, and then the header
/// isn't read.  None, with a warning, when the header can't be.
fn dracut_key_test(sys: &Sys, file: &str, dev: &str) -> Option<crate::lukskeys::KeyTest> {
    // autorewritten
    if let Some(kept) = crate::lukskeys::kept_test(sys, file, dev) {
        return Some(kept);
    }
    let Some(header) = sys.open_dev(dev).and_then(|s| crate::probe::luks::probe(&s)) else {
        sys.warn(format!(
            "{dev}: its LUKS header couldn't be read, so whether dracut's key file {file} opens it \
             (and no token does) isn't known: a restore gives the key file no keyslot there"
        ));
        return None;
    };
    let version = header.version.unwrap_or_default();
    let details = header.details.build();
    let device = crate::lukscopy::Header::new(sys, dev);
    Some(crate::lukskeys::test_key(sys, file, &device, &version, &details))
}

/// The device (/dev/NAME) of the container of LUKS UUID UUID, and the name of
/// its open mapping (/sys/block/DM/dm/name, the dump's `dm.dm_name`): the one
/// device under the dm-crypt mapping whose dm uuid carries the UUID
/// (`CRYPT-LUKS1-HEX-NAME`, `CRYPT-LUKS2-...`).  Else udev's
/// /dev/disk/by-uuid/UUID, with no mapping.  None with no such device, or for
/// a UUID that isn't one: it becomes part of a path.
fn luks_device_of(sys: &Sys, uuid: &str) -> Option<(String, Option<String>)> {
    // autorewritten
    if uuid.is_empty() || !uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    let hex = uuid.replace('-', "");
    let is_its = |dm_uuid: String| {
        dm_uuid
            .strip_prefix("CRYPT-LUKS1-")
            .or_else(|| dm_uuid.strip_prefix("CRYPT-LUKS2-"))
            .and_then(|rest| rest.split('-').next())
            .is_some_and(|its_hex| its_hex.eq_ignore_ascii_case(&hex))
    };
    for block in sys.list("/sys/block") {
        let block = format!("/sys/block/{block}");
        if !sys.read_trim(&format!("{block}/dm/uuid")).is_some_and(is_its) {
            continue;
        }
        if let [under] = &sys.list(&format!("{block}/slaves"))[..]
            && crate::sys::safe_dev_name(under)
        {
            return Some((format!("/dev/{under}"), sys.read_trim(&format!("{block}/dm/name"))));
        }
    }
    let link = format!("/dev/disk/by-uuid/{uuid}");
    sys.exists(&link).then_some((link, None))
}

fn linux_console(sys: &Sys) -> Console {
    // autorewritten
    const DEBIAN: &str = "/etc/default/keyboard";
    let cmdline = boot_cmdline_keymap(sys);
    let (source, native) = match linux_keymap(sys) {
        Some((file, keymap)) => (Some(file), Some(keymap)),
        // Debian's family and Chimera: setupcon compiles the console's map from
        // the XKB values (keyboard(5)), so it has no name.
        None => (sys.is_file(DEBIAN).then_some(DEBIAN), None),
    };
    Console {
        source: source.map(str::to_string),
        native,
        cmdline,
    }
}

/// The first file that names a keymap for the console, and that keymap.
fn linux_keymap(sys: &Sys) -> Option<(&'static str, String)> {
    // autorewritten
    [
        // systemd (vconsole.conf(5)), NixOS's generated one included.
        ("/etc/vconsole.conf", "KEYMAP"),
        // OpenRC (Gentoo, Artix).
        ("/etc/conf.d/keymaps", "keymap"),
        // Void.
        ("/etc/rc.conf", "KEYMAP"),
        // Mageia, PCLinuxOS, old SUSE.
        ("/etc/sysconfig/keyboard", "KEYTABLE"),
        // Alpine: the path of loadkmap's binary map.
        ("/etc/conf.d/loadkmap", "KEYMAP"),
    ]
    .into_iter()
    .find_map(|(file, key)| keymap_setting(sys, file, key))
    .or_else(|| slackware_keymap(sys))
}

/// FILE, and the keymap its KEY names.
fn keymap_setting(sys: &Sys, file: &'static str, key: &str) -> Option<(&'static str, String)> {
    Some((file, keymap_name(&assignment(sys, file, key)?)?))
}

/// Slackware's rc.keymap, a shell script, and the first keymap a `loadkeys` in it
/// loads.
fn slackware_keymap(sys: &Sys) -> Option<(&'static str, String)> {
    const RC_KEYMAP: &str = "/etc/rc.d/rc.keymap";
    let script = small(sys, RC_KEYMAP)?;
    let commands = script.lines().map(str::trim).filter(|l| !l.starts_with('#'));
    let keymap = commands.map(str::split_whitespace).find_map(|mut words| {
        words.find(|w| w.ends_with("loadkeys"))?;
        words.find(|w| !w.starts_with('-')).and_then(keymap_name)
    });
    Some((RC_KEYMAP, keymap?))
}

fn other_console(sys: &Sys, fam: Family) -> Console {
    // autorewritten
    let first_word = |text: String| text.split_whitespace().next().and_then(word);
    let keymap = match fam {
        // rc.conf(5): rc.conf.local is read after rc.conf.
        Family::FreeBsd | Family::DragonFly => {
            let [first, later] = ["/etc/rc.conf", "/etc/rc.conf.local"].map(|f| keymap_setting(sys, f, "keymap"));
            later.or(first)
        }
        Family::NetBsd => small(sys, "/etc/wscons.conf")
            .and_then(|t| wscons_encoding(&t))
            .map(|encoding| ("/etc/wscons.conf", encoding)),
        Family::OpenBsd => small(sys, "/etc/kbdtype")
            .and_then(first_word)
            .map(|encoding| ("/etc/kbdtype", encoding)),
        Family::Illumos => {
            const SERVICE: &str = "svc:/system/keymap:default";
            sys.run("svcprop", &["-p", "keymap/layout", SERVICE])
                .and_then(|said| said.lines().next().and_then(word))
                .map(|layout| (SERVICE, layout))
        }
        _ => None,
    };
    let (source, native) = keymap.unzip();
    Console {
        source: source.map(str::to_string),
        native,
        cmdline: None,
    }
}

/// The last `encoding NAME` of NetBSD's wscons.conf.
fn wscons_encoding(conf: &str) -> Option<String> {
    settings(conf).rev().find_map(|line| {
        let mut words = line.split_whitespace();
        words.next().filter(|w| *w == "encoding")?;
        words.next().and_then(word)
    })
}

// ---- XKB --------------------------------------------------------------------

/// The keyboard settings X11 finds in one file (`source`).
struct XkbConf {
    source: String,
    model: Option<String>,
    layout: Option<String>,
    variant: Option<String>,
    options: Option<String>,
}

/// An X server configuration's `Option "XkbLayout" "de"` lines, the last of each
/// option; None when they set no layout.
fn xorg_conf(sys: &Sys, abs: &str) -> Option<XkbConf> {
    // autorewritten
    let text = small(sys, abs)?;
    let mut conf = XkbConf {
        source: abs.to_string(),
        model: None,
        layout: None,
        variant: None,
        options: None,
    };
    for line in settings(&text).filter(|l| l.starts_with("Option")) {
        let [_, name, _, value, ..] = line.split('"').collect::<Vec<_>>()[..] else {
            continue;
        };
        let field = match name.to_ascii_lowercase().as_str() {
            "xkbmodel" => &mut conf.model,
            "xkblayout" => &mut conf.layout,
            "xkbvariant" => &mut conf.variant,
            "xkboptions" => &mut conf.options,
            _ => continue,
        };
        *field = word(value);
    }
    conf.layout.is_some().then_some(conf)
}

/// The XKB values a shell-like file sets under KEYS (model, layout, variant,
/// options); None when it sets no layout.
fn shell_xkb(sys: &Sys, abs: &str, keys: [&str; 4]) -> Option<XkbConf> {
    let [model, layout, variant, options] = keys.map(|key| assignment(sys, abs, key).and_then(|v| word(&v)));
    layout.is_some().then(|| XkbConf {
        source: abs.to_string(),
        model,
        layout,
        variant,
        options,
    })
}

/// The system's X11 default: the X server's snippets, its xorg.conf, then on
/// Linux the files its set-up tools keep.  The BSDs' and illumos's X may be a
/// package's, under /usr/local.
fn xkb(sys: &Sys, fam: Option<Family>) -> Option<XkbConf> {
    // autorewritten
    let prefixes: &[&str] = match fam {
        None => &[""],
        Some(Family::Haiku) => return None,
        Some(_) => &["/usr/local", ""],
    };
    let snippet = |prefix: &&str| {
        let dir = format!("{prefix}/etc/X11/xorg.conf.d");
        files_ending(sys, &dir, ".conf").find_map(|f| xorg_conf(sys, &f))
    };
    let main = |prefix: &&str| xorg_conf(sys, &format!("{prefix}/etc/X11/xorg.conf"));
    let x_server = prefixes
        .iter()
        .find_map(snippet)
        .or_else(|| prefixes.iter().find_map(main));
    if fam.is_none() {
        x_server.or_else(|| linux_xkb(sys))
    } else {
        x_server
    }
}

/// The XKB values Debian's console-setup, systemd or /etc/sysconfig keep.
fn linux_xkb(sys: &Sys) -> Option<XkbConf> {
    // autorewritten
    [
        ("/etc/default/keyboard", XKB_KEYS),
        ("/etc/vconsole.conf", XKB_KEYS),
        (
            "/etc/sysconfig/keyboard",
            ["XkbModel", "XkbLayout", "XkbVariant", "XkbOptions"],
        ),
    ]
    .into_iter()
    .find_map(|(file, keys)| shell_xkb(sys, file, keys))
}

/// The first layout of an XKB list (`de,us`) and its variant (`nodeadkeys,`).
fn first_xkb(layout: &str, variant: Option<&str>) -> Option<Xkb> {
    fn first(list: &str) -> &str {
        list.split_once(',').map_or(list, |(first, _)| first).trim()
    }
    checked_xkb(first(layout), variant.map_or("", first))
}

/// LAYOUT with VARIANT, left out when it isn't a name of XKB's; None when LAYOUT
/// isn't one.
fn checked_xkb(layout: &str, variant: &str) -> Option<Xkb> {
    xkb_name(layout).then(|| (layout.to_string(), xkb_name(variant).then(|| variant.to_string())))
}

/// Whether S has XKB's own form of a name (as bko-rescue's
/// `keyboard::xkb_name`).
fn xkb_name(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

// ---- console names to XKB's --------------------------------------------------

/// Linux's kbd keymaps with no rule-made counterpart: systemd's
/// kbd-model-map, the rows that matter (console name, layout, variant).
const LINUX_TABLE: &[(&str, &str, Option<&str>)] = &[
    ("de-latin1-nodeadkeys", "de", Some("nodeadkeys")),
    ("de-nodeadkeys", "de", Some("nodeadkeys")),
    ("de-mobii", "de", None),
    ("fr_CH", "ch", Some("fr")),
    ("fr_CH-latin1", "ch", Some("fr")),
    ("fr-latin9", "fr", Some("latin9")),
    ("fr-bepo", "fr", Some("bepo")),
    ("fr-bepo-latin9", "fr", Some("bepo")),
    ("sg", "ch", None),
    ("sg-latin1", "ch", None),
    ("sg-latin1-lk450", "ch", None),
    ("cf", "ca", None),
    ("br-abnt2", "br", None),
    ("br-abnt", "br", None),
    ("jp106", "jp", None),
    ("trq", "tr", None),
    ("trf", "tr", Some("f")),
    ("cz-us-qwertz", "cz", None),
    ("cz-qwerty", "cz", Some("qwerty")),
    ("sk-qwerty", "sk", Some("qwerty")),
    ("sk-qwertz", "sk", None),
    ("pl2", "pl", None),
    ("hu101", "hu", None),
    ("it2", "it", None),
    ("ru1", "ru", None),
    ("ru2", "ru", None),
    ("ru-ms", "ru", None),
    ("slovene", "si", None),
    ("croat", "hr", None),
    ("et", "ee", None),
    ("et-nodeadkeys", "ee", Some("nodeadkeys")),
    ("la-latin1", "latam", None),
    ("dvorak", "us", Some("dvorak")),
    ("dvorak-programmer", "us", Some("dvp")),
    ("us-acentos", "us", Some("intl")),
    ("colemak", "us", Some("colemak")),
    ("mac-us", "us", Some("mac")),
    ("mac-de-latin1-nodeadkeys", "de", Some("mac_nodeadkeys")),
    ("mac-de-latin1", "de", Some("mac")),
    ("uk", "gb", None),
    ("sv-latin1", "se", None),
    ("se-lat6", "se", None),
    ("is-latin1", "is", None),
    ("is-latin1-us", "is", None),
    ("bg_bds-utf8", "bg", None),
    ("by", "by", None),
    ("il", "il", None),
    ("ua-utf", "ua", None),
    ("gr", "gr", None),
];

/// Country and language words in console names, to XKB layouts (and a
/// variant): Linux kbd's, FreeBSD's vt and syscons's (`DragonFly`'s), wscons's
/// (NetBSD, OpenBSD) and illumos's names, lower-cased, `-` and `_` taken out.
const WORDS: &[(&str, &str, Option<&str>)] = &[
    ("us", "us", None),
    ("usenglish", "us", None),
    ("uk", "gb", None),
    ("gb", "gb", None),
    ("british", "gb", None),
    ("ukenglish", "gb", None),
    ("de", "de", None),
    ("german", "de", None),
    ("at", "at", None),
    ("fr", "fr", None),
    ("french", "fr", None),
    ("be", "be", None),
    ("belgian", "be", None),
    ("ch", "ch", None),
    ("sg", "ch", None),
    ("swissgerman", "ch", None),
    ("sf", "ch", Some("fr")),
    ("swissfrench", "ch", Some("fr")),
    ("es", "es", None),
    ("spanish", "es", None),
    ("it", "it", None),
    ("italian", "it", None),
    ("pt", "pt", None),
    ("portuguese", "pt", None),
    ("br", "br", None),
    ("brazilian", "br", None),
    ("nl", "nl", None),
    ("dutch", "nl", None),
    ("dk", "dk", None),
    ("danish", "dk", None),
    ("no", "no", None),
    ("norwegian", "no", None),
    ("se", "se", None),
    ("sv", "se", None),
    ("swedish", "se", None),
    ("fi", "fi", None),
    ("finnish", "fi", None),
    ("is", "is", None),
    ("icelandic", "is", None),
    ("pl", "pl", None),
    ("polish", "pl", None),
    ("cz", "cz", None),
    ("cs", "cz", None),
    ("czech", "cz", None),
    ("sk", "sk", None),
    ("slovak", "sk", None),
    ("slovakian", "sk", None),
    ("hu", "hu", None),
    ("hungarian", "hu", None),
    ("ru", "ru", None),
    ("russian", "ru", None),
    ("ua", "ua", None),
    ("ukrainian", "ua", None),
    ("by", "by", None),
    ("gr", "gr", None),
    ("el", "gr", None),
    ("greek", "gr", None),
    ("tr", "tr", None),
    ("turkish", "tr", None),
    ("turkishq", "tr", None),
    ("turkishf", "tr", Some("f")),
    ("jp", "jp", None),
    ("japanese", "jp", None),
    ("kr", "kr", None),
    ("korean", "kr", None),
    ("ca", "ca", None),
    ("frca", "ca", None),
    ("frenchcanadian", "ca", None),
    ("canadianbilingual", "ca", Some("multix")),
    ("la", "latam", None),
    ("latam", "latam", None),
    ("latinamerican", "latam", None),
    ("ee", "ee", None),
    ("estonian", "ee", None),
    ("lt", "lt", None),
    ("lithuanian", "lt", None),
    ("lv", "lv", None),
    ("latvian", "lv", None),
    ("si", "si", None),
    ("slovene", "si", None),
    ("slovenian", "si", None),
    ("hr", "hr", None),
    ("croatian", "hr", None),
    ("ro", "ro", None),
    ("romanian", "ro", None),
    ("bg", "bg", None),
    ("bulgarian", "bg", None),
    ("mk", "mk", None),
    ("macedonian", "mk", None),
    ("il", "il", None),
    ("hebrew", "il", None),
    ("ara", "ara", None),
    ("arabic", "ara", None),
];

/// Variant words in console names, to XKB variants: None, a word that
/// names no variant (an encoding, `acc`: XKB's layouts have dead keys).
const VARIANTS: &[(&str, Option<&str>)] = &[
    ("nodeadkeys", Some("nodeadkeys")),
    ("noacc", Some("nodeadkeys")),
    ("nodead", Some("nodeadkeys")),
    ("dvorak", Some("dvorak")),
    ("colemak", Some("colemak")),
    ("macbook", Some("mac")),
    ("mac", Some("mac")),
    ("intl", Some("intl")),
    ("fr", Some("fr")),
    ("acc", None),
    ("iso", None),
    ("iso2", None),
    ("iso5", None),
    ("latin1", None),
    ("latin2", None),
    ("latin9", None),
    ("latin0", None),
    ("utf8", None),
    ("utf", None),
    ("cp850", None),
    ("cp437", None),
    ("cp866", None),
    ("koi8r", None),
    ("koi8u", None),
    ("pc", None),
    ("kbd", None),
    ("std", None),
];

/// wscons's encoding flags that change no layout (wsconsctl(8)).
const WSCONS_FLAGS: &[&str] = &["swapctrlcaps", "metaesc", "iopener", "declk", "nodead_off"];

/// A part of a console name as `WORDS` and `VARIANTS` have it.
fn key(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// A console name in XKB's names, and a note when a part of it had no
/// counterpart (the layout kept, the variant left out).  None: the layout
/// itself is unknown.
pub(crate) fn to_xkb(fam: Option<Family>, native: &str) -> Option<(Xkb, Option<String>)> {
    // autorewritten
    let xkb = |layout: &str, variant: Option<&str>| (layout.to_string(), variant.map(str::to_string));
    if fam.is_none()
        && let Some(&(_, layout, variant)) = LINUX_TABLE.iter().find(|row| row.0 == native)
    {
        return Some((xkb(layout, variant), None));
    }
    // Linux names part by '-' (de-latin1-nodeadkeys); the BSDs' and
    // wscons's by '.' (de.noacc, german.iso.acc, de.nodead); illumos's
    // are one word (Swiss-German).
    let separators: &[char] = match fam {
        None => &['-'],
        Some(Family::Illumos) => &[],
        Some(_) => &['.'],
    };
    let mut parts = native.strip_suffix(".kbd").unwrap_or(native).split(separators);
    let first = key(parts.next()?);
    let &(_, layout, mut variant) = WORDS.iter().find(|row| row.0 == first)?;
    let mut unknown: Vec<&str> = Vec::new();
    for part in parts.filter(|part| !WSCONS_FLAGS.contains(part)) {
        let word = key(part);
        match VARIANTS.iter().find(|row| row.0 == word) {
            Some((_, named)) => variant = variant.or(*named),
            None => unknown.push(part),
        }
    }
    let note = (!unknown.is_empty()).then(|| {
        format!(
            "the console keymap {native}'s {} has no XKB variant in bko-holt's table: \
             the layout {layout} is given without it",
            unknown.join(".")
        )
    });
    Some((xkb(layout, variant), note))
}

// ---- the start-up prompt -------------------------------------------------------

/// A prompt for a passphrase at start-up: `boot_prompt`'s fields.
struct Prompt {
    where_: &'static str,
    builder: Option<String>,
    native: Option<String>,
    us_fallback: Option<bool>,
    why: String,
    xkb: Option<Xkb>,
}

fn us() -> Option<Xkb> {
    Some(("us".to_string(), None))
}

/// A value from a configuration file as safe to put in `why`: printable
/// ASCII and blanks, at most 64 bytes, else `?`.
fn shown(s: &str) -> String {
    let s = s.trim();
    let safe = !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_graphic() || b == b' ');
    if safe { s } else { "?" }.to_string()
}

/// The labels of ASKS for `why`: at most four, then how many more.
fn names(asks: &[Ask]) -> String {
    const MOST: usize = 4;
    let labels: Vec<String> = asks.iter().take(MOST).map(|a| shown(&a.label)).collect();
    let labels = labels.join(", ");
    match asks.len().saturating_sub(MOST) {
        0 => labels,
        more => format!("{labels} and {more} more"),
    }
}

/// A block device in the dump's `storage`: its name, what it sits on, its
/// content, and its dm-crypt name and LUKS UUID when it is an open
/// container.
struct Dev<'a> {
    name: &'a str,
    slaves: Vec<&'a str>,
    content: Option<&'a Value>,
    crypt: Option<&'a str>,
    luks_uuid: Option<&'a str>,
}

impl<'a> Dev<'a> {
    /// The device D describes; None for one with no name.
    fn new(d: &'a Value) -> Option<Self> {
        // autorewritten
        let crypt = d
            .str_at(&["dm", "dm_name"])
            .filter(|_| d.str_at(&["dm", "target"]) == Some("crypt"));
        Some(Dev {
            name: d.get_str("name")?,
            slaves: d.arr_at(&["slaves"]).iter().filter_map(Value::as_str).collect(),
            content: d.get("content").filter(|c| !c.is_null()),
            crypt,
            luks_uuid: crypt.and_then(|_| d.str_at(&["dm", "luks_uuid"])),
        })
    }

    /// Whether its content is of TYPE, with ID under KEY.
    fn holds(&self, type_: &str, key: &str, id: &str) -> bool {
        self.content
            .is_some_and(|c| c.get_str("type") == Some(type_) && c.get_str(key) == Some(id))
    }
}

/// The disks, their partitions, and the devices made of them.
fn devices(storage: &Value) -> Vec<Dev<'_>> {
    let mut devs = Vec::new();
    for list in ["disks", "dm_devices", "md_arrays", "loop_devices", "other_devices"] {
        for d in storage.arr_at(&[list]) {
            devs.extend(Dev::new(d));
            devs.extend(d.arr_at(&["partitions"]).iter().filter_map(Dev::new));
        }
    }
    devs
}

fn device_named<'d, 'a>(devs: &'d [Dev<'a>], name: &str) -> Option<&'d Dev<'a>> {
    devs.iter().find(|d| d.name == name)
}

/// The container open under the dm-crypt name NAME.
fn container_named<'d, 'a>(devs: &'d [Dev<'a>], name: &str) -> Option<&'d Dev<'a>> {
    devs.iter().find(|d| d.crypt == Some(name))
}

/// The open containers among STARTS and what they sit on (their `slaves`,
/// all the way down), each with its dm-crypt name.
fn containers_under<'d, 'a>(devs: &'d [Dev<'a>], starts: Vec<&'a str>) -> Vec<(&'a str, &'d Dev<'a>)> {
    // autorewritten
    // Far more than a real stack has: a bound on a damaged dump's.
    const DEVICES_MAX: usize = 512;
    let mut under: Vec<&str> = Vec::new();
    let mut todo = starts;
    while under.len() < DEVICES_MAX
        && let Some(name) = todo.pop()
    {
        if !under.contains(&name) {
            under.push(name);
            todo.extend(device_named(devs, name).iter().flat_map(|d| &d.slaves));
        }
    }
    devs.iter()
        .filter_map(|d| Some((d.crypt?, d)))
        .filter(|(_, d)| under.contains(&d.name))
        .collect()
}

/// What the dump has mounted at TARGET, the last mount over any others.
fn mount_at<'a>(storage: &'a Value, target: &str) -> Option<&'a Value> {
    storage
        .arr_at(&["mounts"])
        .iter()
        .rfind(|m| m.get_str("target") == Some(target))
}

/// What the file system mounted at TARGET sits on: its device, the other
/// members of a btrfs or bcachefs file system or a ZFS pool; and a ZFS
/// dataset's name.  None when nothing is mounted there.
fn mounted<'a>(storage: &'a Value, devs: &[Dev<'a>], target: &str) -> Option<(Vec<&'a str>, Option<&'a str>)> {
    // autorewritten
    let mount = mount_at(storage, target)?;
    let members = |type_: &str, key: &str, id: &str| -> Vec<&'a str> {
        devs.iter()
            .filter(|d| d.holds(type_, key, id))
            .map(|d| d.name)
            .collect()
    };
    if mount.get_str("fstype") == Some("zfs") {
        let dataset = mount.get_str("source");
        let pool = dataset.and_then(|d| d.split('/').next()).unwrap_or("");
        return Some((members("zfs_member", "pool_name", pool), dataset));
    }
    let device = mount.get_str("device");
    let mut starts: Vec<&str> = device.into_iter().collect();
    if let Some(content) = device.and_then(|name| device_named(devs, name)?.content)
        && let (Some(type_ @ ("btrfs" | "bcachefs")), Some(uuid)) = (content.get_str("type"), content.get_str("uuid"))
    {
        starts.extend(members(type_, "uuid", uuid));
    }
    Some((starts, None))
}

/// The ZFS datasets the dump's tools listed.
fn datasets(storage: &Value) -> &[Value] {
    storage.arr_at(&["zfs", "tools", "datasets"])
}

/// A ZFS dataset's encryption root and that root's `keylocation`.
fn zfs_key<'a>(storage: &'a Value, dataset: &str) -> Option<(&'a str, &'a str)> {
    let named = |name| datasets(storage).iter().find(|d| d.get_str("name") == Some(name));
    let root = named(dataset)?.get_str("encryptionroot")?;
    Some((root, named(root)?.get_str("keylocation")?))
}

/// One container a start-up prompt asks the passphrase of.
#[derive(Default, Debug, PartialEq, Clone)]
struct Ask {
    /// In words, for `why`.
    label: String,
    /// The plan's key kind: `luks`, `zfs`, `geli`, `softraid`.
    kind: &'static str,
    /// The dm-crypt or crypttab name, the ZFS encryption root, the GELI
    /// provider's device, the softraid volume.
    name: Option<String>,
    /// LUKS's, or the softraid volume's DUID.
    uuid: Option<String>,
    /// What it sits on.
    device: Option<String>,
    /// The prompt that asks it, when not the one it is listed under (a FreeBSD
    /// provider without GELIBOOT: the kernel or rc.d/geli, not the loader).
    at: Option<&'static str>,
}

impl Ask {
    /// Named in words only (a dump without a /).
    fn label(label: String) -> Ask {
        Ask {
            label,
            ..Ask::default()
        }
    }

    /// A ZFS encryption root read at a prompt.
    fn zfs(root: &str) -> Ask {
        Ask {
            label: format!("ZFS {root}"),
            kind: "zfs",
            name: word(root),
            ..Ask::default()
        }
    }

    /// An open LUKS container (its dm-crypt name NAME, or crypttab's).
    fn luks(devs: &[Dev<'_>], d: &Dev<'_>, name: &str) -> Ask {
        let under = d.slaves.first().copied();
        Ask::luks_on(name, under, d.luks_uuid.or_else(|| luks_uuid_of(devs, under?)))
    }

    /// The LUKS container NAME on DEVICE, as far as they are known.
    fn luks_on(name: &str, device: Option<&str>, uuid: Option<&str>) -> Ask {
        Ask {
            label: name.to_string(),
            kind: "luks",
            name: word(name),
            uuid: uuid.and_then(word),
            device: device.and_then(word),
            at: None,
        }
    }
}

/// The LUKS UUID of the device named NAME, from its content.
fn luks_uuid_of<'a>(devs: &[Dev<'a>], name: &str) -> Option<&'a str> {
    let content = device_named(devs, name)?.content?;
    content
        .get_str("uuid")
        .filter(|_| content.get_str("type") == Some("crypto_LUKS"))
}

/// Who asks for a disk passphrase when the Linux system starts.
#[derive(Default, Debug, PartialEq)]
struct Asks {
    /// What the initramfs asks for: the containers under / and /usr (and
    /// a ZFS root's key: a prompt, or Ubuntu's LUKS keystore), crypttab's
    /// `initramfs` ones.
    early: Vec<Ask>,
    /// What the running system asks for after switch-root, with the
    /// console's map loaded: crypttab's other entries, other ZFS keys read
    /// at a prompt.
    late: Vec<Ask>,
    /// The open containers under /boot (or under / with no /boot of its
    /// own): what GRUB's own prompt opens with `GRUB_ENABLE_CRYPTODISK`.
    boot: Vec<Ask>,
    /// A container is under /boot (or under / with no /boot of its own);
    /// always with no / in the dump.
    boot_encrypted: bool,
    /// The dump names no file system on /: any container counts as the
    /// initramfs's.
    no_root: bool,
}

/// Who asks for which passphrase at start-up.  Nobody asks for a crypttab entry
/// with `noauto` or with a key (a key file, or random keys for swap and /tmp),
/// nor for a LUKS container that no one opens at start-up (neither in crypttab
/// nor under / or /usr).  KEYED: the initramfs has a key for the containers under
/// those that crypttab doesn't name (`initramfs_keyed`).
fn linux_asks(storage: &Value, keyed: bool) -> Asks {
    // autorewritten
    let devs = devices(storage);
    let Some((root_devs, root_dataset)) = mounted(storage, &devs, "/") else {
        return asks_without_root(storage);
    };
    let (usr_devs, usr_dataset) = mounted(storage, &devs, "/usr").unwrap_or_default();
    let boot_devs = mounted(storage, &devs, "/boot").map_or_else(|| root_devs.clone(), |(on, _)| on);
    let boot_containers = containers_under(&devs, boot_devs);
    let containers = containers_under(&devs, [root_devs, usr_devs].concat());

    let their_datasets = [root_dataset, usr_dataset].into_iter().flatten();
    let zfs_keys: Vec<(&str, &str)> = their_datasets.filter_map(|d| zfs_key(storage, d)).collect();
    let mut early: Vec<Ask> = zfs_keys
        .iter()
        .filter_map(|(root, location)| early_zfs_ask(&devs, root, location))
        .collect();
    let mut late = Vec::new();

    // The containers crypttab names, also where it gives them a key or `noauto`.
    let mut listed: Vec<&str> = Vec::new();
    for entry in storage.arr_at(&["crypttab"]) {
        let container = entry_container(&containers, entry);
        listed.extend(container.map(|d| d.name));
        if !entry_asks(entry) {
            continue;
        }
        let ask = entry_ask(&devs, entry, container);
        if container.is_some() || has_option(entry, "initramfs") {
            early.push(ask);
        } else {
            late.push(ask);
        }
    }
    // Containers under / that crypttab doesn't name, not even to give them a
    // key: opened by the initramfs from the kernel command line (Arch's
    // cryptdevice=, rd.luks.uuid=), asking unless it has a key for them.
    if !keyed {
        let unlisted = containers.iter().filter(|(_, d)| !listed.contains(&d.name));
        early.extend(unlisted.map(|(name, d)| Ask::luks(&devs, d, name)));
    }
    // Other ZFS keys read at a prompt: zfs-load-key, after switch-root.
    for dataset in datasets(storage) {
        if let (Some(name), Some("prompt")) = (dataset.get_str("name"), dataset.get_str("keylocation"))
            && zfs_keys.iter().all(|(root, _)| *root != name)
        {
            late.push(Ask::zfs(name));
        }
    }

    Asks {
        early,
        late,
        boot: boot_containers
            .iter()
            .map(|(name, d)| Ask::luks(&devs, d, name))
            .collect(),
        boot_encrypted: !boot_containers.is_empty(),
        no_root: false,
    }
}

/// With no / in the dump nothing can be placed: anything encrypted is the
/// initramfs's, named in words only.
fn asks_without_root(storage: &Value) -> Asks {
    // autorewritten
    let encrypted = if !storage.arr_at(&["crypttab"]).is_empty() {
        Some("crypttab's entries")
    } else if any_field(storage, "type", "crypto_LUKS") {
        Some("a LUKS container")
    } else if any_field(storage, "keylocation", "prompt") {
        Some("a ZFS key read at a prompt")
    } else {
        None
    };
    let early = encrypted.map(|what| Ask::label(what.to_string())).into_iter().collect();
    Asks {
        early,
        boot_encrypted: true,
        no_root: true,
        ..Asks::default()
    }
}

/// What the initramfs asks to load the key of the encryption root ROOT that
/// / or /usr is under, by its `keylocation`: the passphrase itself, or that
/// of Ubuntu's keystore, a LUKS volume in the pool which the initramfs opens
/// as keystore-POOL (Ubuntu's zfs-initramfs) and mounts at /run/keystore.
fn early_zfs_ask(devs: &[Dev<'_>], root: &str, location: &str) -> Option<Ask> {
    // autorewritten
    if location == "prompt" {
        return Some(Ask::zfs(root));
    }
    if !location.starts_with("file:///run/keystore/") {
        return None;
    }
    let pool = root.split('/').next().unwrap_or(root);
    let name = format!("keystore-{pool}");
    let ask =
        container_named(devs, &name).map_or_else(|| Ask::luks_on(&name, None, None), |d| Ask::luks(devs, d, &name));
    Some(Ask {
        label: format!("the keystore of {pool}"),
        ..ask
    })
}

fn entry_name(entry: &Value) -> &str {
    entry.get_str("name").unwrap_or("?")
}

fn has_option(entry: &Value, option: &str) -> bool {
    entry.arr_at(&["options"]).iter().any(|o| o.as_str() == Some(option))
}

/// Whether the crypttab ENTRY is opened at start-up with a passphrase.
fn entry_asks(entry: &Value) -> bool {
    let has_key = entry
        .get_str("key_file")
        .is_some_and(|k| !matches!(k.trim(), "" | "-" | "none"));
    !has_key && !has_option(entry, "noauto")
}

/// Which of CONTAINERS the crypttab ENTRY opens, by its dm-crypt name or the
/// device it sits on.
fn entry_container<'d, 'a>(containers: &[(&'a str, &'d Dev<'a>)], entry: &Value) -> Option<&'d Dev<'a>> {
    let name = entry_name(entry);
    let device = entry.get_str("resolves_to");
    let opens = |dm_name: &str, d: &Dev<'_>| dm_name == name || device.is_some_and(|on| d.slaves.contains(&on));
    let container = containers.iter().find(|(dm_name, d)| opens(dm_name, d));
    container.map(|(_, d)| *d)
}

/// The crypttab ENTRY's passphrase, named by the open CONTAINER (else the
/// one open under its name), else by crypttab: its device by `resolves_to`,
/// its UUID by that device or `UUID=`.
fn entry_ask(devs: &[Dev<'_>], entry: &Value, container: Option<&Dev<'_>>) -> Ask {
    // autorewritten
    let name = entry_name(entry);
    if let Some(d) = container.or_else(|| container_named(devs, name)) {
        return Ask::luks(devs, d, name);
    }
    let device = entry.get_str("resolves_to");
    let uuid = device.and_then(|on| luks_uuid_of(devs, on));
    Ask::luks_on(
        name,
        device,
        uuid.or_else(|| entry.get_str("device")?.strip_prefix("UUID=")),
    )
}

/// A file's lines, its own and its drop-ins', in order (the drop-ins
/// sorted), for settings whose last one wins.
fn with_dropins(sys: &Sys, file: &str, dirs: &[&str], ext: &str) -> String {
    let mut t = small(sys, file).unwrap_or_default();
    for d in dirs {
        for f in sys.list(d) {
            if f.ends_with(ext) {
                t.push('\n');
                t.push_str(&small(sys, &format!("{d}/{f}")).unwrap_or_default());
            }
        }
    }
    t
}

/// The value of the last `KEY=` in T (shell words joined).
fn last_assign(t: &str, key: &str) -> Option<String> {
    crate::boot::parse_shell_assignments(t)
        .into_iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

/// The last of mkinitramfs's files to set KEYMAP, and to what, in the order
/// it reads them: initramfs.conf; /usr/share's conf.d, less the names
/// /etc's has too; /etc's conf.d; then the packages' conf-hooks.d, so
/// cryptsetup-initramfs's `y` and ZFS's beat initramfs.conf's stock `n`.
/// A file that is missing or can't be read changes nothing.
fn initramfs_tools_keymap(sys: &Sys) -> (String, String) {
    const ETC: &str = "/etc/initramfs-tools";
    const USR: &str = "/usr/share/initramfs-tools";
    // As the shell's `*` gives them.
    let names = |d: String| {
        let mut v = sys.list(&d);
        v.retain(|f| !f.starts_with('.'));
        v.sort();
        v
    };
    // The names mkinitramfs takes from a conf.d.
    let takes = |f: &str| {
        f.starts_with(char::is_alphanumeric)
            && f.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
            && !f.contains(".dpkg-")
    };
    let own = names(format!("{ETC}/conf.d"));
    let mut files = vec![(ETC, "initramfs.conf".to_string())];
    for f in names(format!("{USR}/conf.d")) {
        if takes(&f) && !own.contains(&f) {
            files.push((USR, format!("conf.d/{f}")));
        }
    }
    files.extend(own.iter().filter(|f| takes(f)).map(|f| (ETC, format!("conf.d/{f}"))));
    for f in names(format!("{USR}/conf-hooks.d")) {
        files.push((USR, format!("conf-hooks.d/{f}")));
    }
    let mut last = ("initramfs.conf".to_string(), "n".to_string());
    for (dir, f) in files {
        if let Some(k) = small(sys, &format!("{dir}/{f}")).and_then(|t| last_assign(&t, "KEYMAP")) {
            last = (f, k);
        }
    }
    last
}

/// The console's map as setupcon (console-setup: Debian's family, Chimera)
/// loads it.
enum Setupcon {
    /// Made from /etc/default/keyboard's layout, the first it names (None:
    /// not a name of XKB's), whatever X11's own configuration says.
    Layout(Option<Xkb>),
    /// The file KMAP names, as it is, in the place of that layout.
    File,
    /// No layout is named: US.
    Unset,
}

fn setupcon_map(sys: &Sys) -> Setupcon {
    const CONF: &str = "/etc/default/keyboard";
    // It reads console-setup's file first, and ignores a KMAP that isn't
    // there.
    let t = ["/etc/default/console-setup", CONF].map(|f| small(sys, f).unwrap_or_default());
    if last_assign(&t.join("\n"), "KMAP").is_some_and(|k| !k.is_empty() && sys.is_file(&k)) {
        return Setupcon::File;
    }
    shell_xkb(
        sys,
        CONF,
        ["XKBMODEL", "XKBLAYOUT", "XKBVARIANT", "XKBOPTIONS"],
    )
    .map_or(Setupcon::Unset, |c| {
        Setupcon::Layout(c.layout.and_then(|l| first_xkb(&l, c.variant.as_deref())))
    })
}

/// What a prompt says of `Setupcon::File`, after its WHY.
const KMAP_WHY: &str = ", but KMAP names another map, whose layout isn't known";

/// The initramfs's prompt map, by its builder.
fn initramfs_prompt(sys: &Sys, builder: Option<&str>, console: &Console) -> Prompt {
    let native = console.cmdline.clone().or_else(|| console.native.clone());
    let to = |n: &Option<String>| n.as_deref().and_then(|n| to_xkb(None, n)).map(|x| x.0);
    let mk = |native: Option<String>, us_fallback: Option<bool>, why: String, x: Option<Xkb>| Prompt {
        where_: "initramfs",
        builder: builder.map(shown),
        native,
        us_fallback,
        why,
        xkb: x,
    };
    let loads = |why: String| {
        if native.is_some() {
            let x = to(&native);
            mk(native.clone(), Some(false), why, x)
        } else {
            mk(
                None,
                Some(true),
                format!("{why}, but no console keymap is named"),
                us(),
            )
        }
    };
    let fallback = |why: String| mk(None, Some(true), why, us());
    match builder {
        Some("initramfs-tools") => {
            let (file, k) = initramfs_tools_keymap(sys);
            let why = format!("{} KEYMAP={}", shown(&file), shown(&k));
            // Debian's hooks/keymap wants y or Y, and has console-setup's
            // setupcon compile the map from /etc/default/keyboard (us when
            // that names no layout).  Ubuntu's own hook, in
            // keyboard-configuration, copies the same map where FRAMEBUFFER
            // is set: the two conf-hooks.d files set it beside KEYMAP.
            if k != "y" && k != "Y" {
                fallback(why)
            } else if !sys.is_file("/bin/setupcon") {
                fallback(format!("{why}, but console-setup isn't installed"))
            } else {
                match setupcon_map(sys) {
                    Setupcon::Layout(x) => mk(None, Some(false), why, x),
                    Setupcon::File => mk(None, Some(false), why + KMAP_WHY, None),
                    Setupcon::Unset => {
                        fallback(format!("{why}, but /etc/default/keyboard names no layout"))
                    }
                }
            }
        }
        Some("dracut") => {
            let t = with_dropins(
                sys,
                "/etc/dracut.conf",
                &["/usr/lib/dracut/dracut.conf.d", "/etc/dracut.conf.d"],
                ".conf",
            );
            let omitted = t.lines().any(|l| {
                let l = l.split('#').next().unwrap_or("");
                l.contains("omit_dracutmodules") && l.split(['"', ' ', '=', '+']).any(|w| w == "i18n")
            });
            if omitted {
                fallback("dracut.conf omits the i18n module".to_string())
            } else {
                loads("dracut's i18n module loads vconsole.conf's KEYMAP".to_string())
            }
        }
        Some("mkinitcpio") => {
            let t = with_dropins(sys, "/etc/mkinitcpio.conf", &["/etc/mkinitcpio.conf.d"], ".conf");
            let hooks: Vec<String> = t
                .lines()
                .map(|l| l.split('#').next().unwrap_or("").trim())
                .filter_map(|l| l.strip_prefix("HOOKS="))
                .last()
                .map(|h| {
                    h.trim_matches(|c| c == '(' || c == ')' || c == '"')
                        .split_whitespace()
                        .map(|w| w.trim_matches(|c| c == '(' || c == ')' || c == '"').to_string())
                        .collect()
                })
                .unwrap_or_default();
            let at = |names: &[&str]| hooks.iter().position(|h| names.contains(&h.as_str()));
            let km = at(&["keymap", "sd-vconsole"]);
            let enc = at(&["encrypt", "sd-encrypt"]);
            match (km, enc) {
                (Some(k), Some(e)) if k > e => fallback(format!(
                    "mkinitcpio HOOKS has {} after {}",
                    shown(&hooks[k]),
                    shown(&hooks[e])
                )),
                (Some(k), _) => loads(format!("mkinitcpio HOOKS has {}", shown(&hooks[k]))),
                (None, _) => fallback("mkinitcpio HOOKS has neither keymap nor sd-vconsole".to_string()),
            }
        }
        Some("booster") => {
            let on = small(sys, "/etc/booster.yaml").is_some_and(|t| {
                t.lines().any(|l| {
                    let l = l.split('#').next().unwrap_or("").trim();
                    l.strip_prefix("vconsole:")
                        .is_some_and(|v| v.trim() == "true")
                })
            });
            if on {
                loads("booster.yaml vconsole: true".to_string())
            } else {
                fallback("booster.yaml has no vconsole: true".to_string())
            }
        }
        Some("mkinitfs") => {
            let f = assignment(sys, "/etc/mkinitfs/mkinitfs.conf", "features").unwrap_or_default();
            if f.split_whitespace().any(|w| w == "keymap") {
                loads("mkinitfs.conf features has keymap".to_string())
            } else {
                fallback("mkinitfs.conf features has no keymap".to_string())
            }
        }
        Some(b) => mk(
            None,
            None,
            format!("{}'s start-up prompt map isn't known to bko-holt", shown(b)),
            None,
        ),
        None => mk(
            None,
            None,
            "the initramfs builder isn't known".to_string(),
            None,
        ),
    }
}

/// GRUB's own prompt (Manjaro's LUKS1 /boot): US unless grub.cfg loads a
/// keymap (grub-kbdcomp's .gkb) and takes keys through it (`terminal_input
/// at_keyboard`: GRUB's keymaps work only there).
fn grub_prompt(sys: &Sys, what: &str) -> Prompt {
    let cfg: Vec<String> = ["/boot/grub/grub.cfg", "/boot/grub2/grub.cfg"]
        .iter()
        .filter_map(|f| small(sys, f))
        .collect();
    let lines = || cfg.iter().flat_map(|t| t.lines().map(str::trim));
    let at_keyboard = lines().any(|l| {
        l.strip_prefix("terminal_input")
            .is_some_and(|r| r.split_whitespace().any(|w| w == "at_keyboard"))
    });
    let km = lines()
        .filter_map(|l| l.strip_prefix("keymap "))
        .find_map(keymap_name);
    match km {
        Some(k) if at_keyboard => {
            let x = to_xkb(None, &k).map(|x| x.0);
            Prompt {
                where_: "grub",
                builder: Some("grub".to_string()),
                native: Some(k),
                us_fallback: Some(false),
                why: format!("GRUB_ENABLE_CRYPTODISK=y ({what}), and grub.cfg loads a keymap for at_keyboard"),
                xkb: x,
            }
        }
        km => Prompt {
            where_: "grub",
            builder: Some("grub".to_string()),
            native: None,
            us_fallback: Some(true),
            why: match km {
                Some(_) => format!(
                    "GRUB_ENABLE_CRYPTODISK=y ({what}); grub.cfg loads a keymap but not terminal_input at_keyboard"
                ),
                None => format!("GRUB_ENABLE_CRYPTODISK=y ({what}), and grub.cfg loads no keymap"),
            },
            xkb: us(),
        },
    }
}

/// The running system's prompt (systemd-cryptsetup, Debian's cryptdisks,
/// zfs-load-key), after the console's map is loaded: the console's own
/// keymap, Debian's setupcon map (`setupcon_map`), else the kernel's US.
fn system_prompt(sys: &Sys, console: &Console, what: &str) -> Prompt {
    let native = console.cmdline.clone().or_else(|| console.native.clone());
    let mk = |native: Option<String>, us_fallback: bool, why: String, x: Option<Xkb>| Prompt {
        where_: "system",
        builder: None,
        native,
        us_fallback: Some(us_fallback),
        why,
        xkb: x,
    };
    let why = format!("{what}: asked after start-up, with the console's map");
    if let Some(n) = native {
        let x = to_xkb(None, &n).map(|x| x.0);
        return mk(Some(n), false, why, x);
    }
    let map = if console.source.as_deref() == Some("/etc/default/keyboard") {
        setupcon_map(sys)
    } else {
        Setupcon::Unset
    };
    match map {
        Setupcon::Layout(x) => mk(None, false, why, x),
        Setupcon::File => mk(None, false, why + KMAP_WHY, None),
        Setupcon::Unset => mk(
            None,
            true,
            format!("{why}, and no console keymap is named"),
            us(),
        ),
    }
}

/// One entry of the `prompts` list: a container, the prompt that asks its
/// passphrase (`where`) and that prompt's layout (holt-json.md's open
/// question 34).
struct Entry {
    ask: Ask,
    where_: &'static str,
    xkb: Option<Xkb>,
}

/// The most entries `prompts` lists; with more it is null (the section
/// stays under the stick's 16 KiB, `stick::SECTION_MAX`; a list that
/// doesn't fit is null too).
const PROMPTS_MAX: usize = 32;

/// The objects in V, at any depth, V itself included; an object comes before
/// those in it.
fn objects(v: &Value) -> impl Iterator<Item = &Value> {
    // autorewritten
    let mut todo = vec![v];
    std::iter::from_fn(move || {
        loop {
            let v = todo.pop()?;
            match v {
                Value::Arr(items) => todo.extend(items.iter().rev()),
                Value::Obj(fields) => {
                    todo.extend(fields.iter().rev().map(|(_, x)| x));
                    return Some(v);
                }
                _ => {}
            }
        }
    })
}

/// Whether an object in V, at any depth, has the string TEXT as its KEY.
fn any_field(v: &Value, key: &str, text: &str) -> bool {
    match v {
        Value::Arr(items) => items.iter().any(|x| any_field(x, key, text)),
        Value::Obj(fields) => fields.iter().any(|(k, x)| match x {
            Value::Str(s) => k == key && s == text,
            _ => any_field(x, key, text),
        }),
        _ => false,
    }
}

/// FreeBSD's GELI providers a passphrase unlocks (`keyed_by` `passphrase` or
/// `both`; any, in a dump that doesn't say).  The loader asks only for those
/// with GELIBOOT, or in a dump without `flags` for all; the kernel (BOOT) or
/// rc.d/geli asks for the others, before rc.d/syscons loads the keymap: in US
/// too, but `where` `system`.
fn geli_asks(storage: &Value) -> Vec<Ask> {
    // autorewritten
    let providers = objects(storage).filter(|o| {
        o.str_at(&["content", "type"]) == Some("geli") && o.str_at(&["geli", "keyed_by"]) != Some("keyfile")
    });
    let ask = |o: &Value| {
        let device = o.get_str("name").and_then(word);
        let flags = o.at(&["geli", "flags"]).and_then(Value::as_array);
        let by_loader = flags.is_none_or(|f| f.iter().any(|x| x.as_str() == Some("GELIBOOT")));
        Ask {
            label: device.clone().unwrap_or_else(|| "a GELI provider".to_string()),
            kind: "geli",
            name: device.clone(),
            uuid: None,
            device,
            at: (!by_loader).then_some("system"),
        }
    };
    providers.map(ask).collect()
}

/// OpenBSD's softraid CRYPTO and RAID1C volumes a passphrase unlocks (not a key
/// disk).  boot asks only for the volume it starts from, the one holding /;
/// OpenBSD attaches no other at start-up (bioctl does, by hand or from
/// rc.local, later).  A dump that names no / gives them all.
fn softraid_asks(storage: &Value) -> Vec<Ask> {
    // autorewritten
    // / on sd1a: the volume sd1.
    let root = mount_at(storage, "/")
        .and_then(|m| m.get_str("device"))
        .and_then(|d| d.strip_suffix(|c| matches!(c, 'a'..='p')));
    let volumes = objects(storage).filter(|o| {
        matches!(o.str_at(&["softraid", "level"]), Some("CRYPTO" | "RAID1C"))
            && o.str_at(&["softraid", "key"]) != Some("keydisk")
            && root.is_none_or(|r| o.get_str("name") == Some(r))
    });
    let ask = |o: &Value| {
        let name = o.get_str("name").and_then(word);
        let chunks = o.arr_at(&["softraid", "chunks"]);
        Ask {
            label: name.clone().unwrap_or_else(|| "a softraid volume".to_string()),
            kind: "softraid",
            name,
            uuid: o.get_str("duid").and_then(word),
            device: chunks.first().and_then(Value::as_str).and_then(word),
            at: None,
        }
    };
    volumes.map(ask).collect()
}

/// The section's `boot_prompt`, and its `prompts` (None: not known, a dump
/// with no /).
fn boot_prompt(sys: &Sys, inp: &Input<'_>, console: &Console) -> (Prompt, Option<Vec<Entry>>) {
    let none = |why: &str| Prompt {
        where_: "none",
        builder: None,
        native: None,
        us_fallback: None,
        why: why.to_string(),
        xkb: None,
    };
    let us_at = |where_: &'static str, builder: &str, why: &str| Prompt {
        where_,
        builder: Some(builder.to_string()),
        native: None,
        us_fallback: Some(true),
        why: why.to_string(),
        xkb: us(),
    };
    let entries = |asks: &[Ask], p: &Prompt| -> Vec<Entry> {
        asks.iter()
            .map(|a| Entry {
                ask: a.clone(),
                where_: a.at.unwrap_or(p.where_),
                xkb: p.xkb.clone(),
            })
            .collect()
    };
    match inp.fam {
        None => {
            let a = linux_asks(inp.storage, initramfs_keyed(sys));
            let grub = with_dropins(sys, "/etc/default/grub", &["/etc/default/grub.d"], ".cfg");
            let cryptodisk = last_assign(&grub, "GRUB_ENABLE_CRYPTODISK")
                .is_some_and(|v| matches!(v.as_str(), "y" | "true"));
            // GRUB asks first when it must open /boot's container itself.
            // (Without a / in the dump, as before the review of RT10l: the
            // setting alone, when anything is encrypted.)
            let grub_p = (cryptodisk && a.boot_encrypted && (!a.no_root || !a.early.is_empty())).then(|| {
                let what = if a.no_root {
                    names(&a.early)
                } else {
                    "/boot is in a LUKS container".to_string()
                };
                grub_prompt(sys, &what)
            });
            let early_p = (!a.early.is_empty()).then(|| {
                let mut p = initramfs_prompt(sys, inp.generator, console);
                p.why = format!("{} ({})", p.why, names(&a.early));
                p
            });
            let later = (!a.late.is_empty()).then(|| system_prompt(sys, console, &names(&a.late)));
            // Each container at each prompt that asks it: GRUB's, then the
            // initramfs's (a container GRUB opened is asked again there
            // unless the initramfs has a key for it: crypttab's key file,
            // `initramfs_keyed`), then the running system's.  Not known
            // without a /.
            let list = (!a.no_root).then(|| {
                let mut v = Vec::new();
                if let Some(p) = &grub_p {
                    v.extend(entries(&a.boot, p));
                }
                if let Some(p) = &early_p {
                    v.extend(entries(&a.early, p));
                }
                if let Some(p) = &later {
                    v.extend(entries(&a.late, p));
                }
                v
            });
            let first = grub_p.or(early_p);
            let p = match (first, later) {
                (None, None) => none("no encrypted container asks for a passphrase at start-up"),
                (Some(p), None) => p,
                (None, Some(q)) => q,
                (Some(p), Some(q)) if p.xkb.is_some() && p.xkb == q.xkb => Prompt {
                    why: format!("{}; {}", p.why, q.why),
                    ..p
                },
                // Two prompts in different layouts (or one not known): one
                // `boot_prompt` can't say which passphrase takes which, so
                // it names no layout; `prompts` says (holt-json.md's open
                // question 34).
                (Some(p), Some(q)) => {
                    let l = |x: &Option<Xkb>| x.as_ref().map_or("an unknown layout".to_string(), |x| x.0.clone());
                    Prompt {
                        where_: p.where_,
                        builder: p.builder,
                        native: None,
                        us_fallback: None,
                        why: format!(
                            "two start-up prompts in different layouts: {} {} ({}), then the running system {} ({})",
                            p.where_,
                            l(&p.xkb),
                            p.why,
                            l(&q.xkb),
                            q.why
                        ),
                        xkb: None,
                    }
                }
            };
            (p, list)
        }
        Some(Family::FreeBsd) => {
            let asks = geli_asks(inp.storage);
            if asks.is_empty() {
                (none("no GELI provider asks for a passphrase"), Some(Vec::new()))
            } else {
                let p = us_at("loader", "loader", "FreeBSD's loader asks for GELI passphrases with no keymap");
                let v = entries(&asks, &p);
                (p, Some(v))
            }
        }
        Some(Family::OpenBsd) => {
            let asks = softraid_asks(inp.storage);
            if asks.is_empty() {
                (none("no softraid CRYPTO or RAID1C volume asks for a passphrase"), Some(Vec::new()))
            } else {
                let p = us_at("boot", "boot", "OpenBSD's boot asks for a softraid CRYPTO or RAID1C passphrase with no keymap");
                let v = entries(&asks, &p);
                (p, Some(v))
            }
        }
        Some(_) => (none("bko-holt restores no encrypted start-up on this system"), Some(Vec::new())),
    }
}

// ---- the users' desktops (--keyboard-desktop) ---------------------------------

/// The homes of the users who can log in: /etc/passwd's, uid 1000 and up
/// (illumos's useradd: 100 and up), below 60000, whose home is a
/// directory.
fn homes(sys: &Sys, fam: Option<Family>) -> Vec<String> {
    let first: u32 = if fam == Some(Family::Illumos) { 100 } else { 1000 };
    let Some(t) = small(sys, "/etc/passwd") else {
        return Vec::new();
    };
    let mut v: Vec<String> = t
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let uid: u32 = f.get(2)?.parse().ok()?;
            let home = *f.get(5)?;
            ((first..60000).contains(&uid) && home.starts_with('/') && home.len() > 1 && !home.contains(".."))
                .then(|| home.trim_end_matches('/').to_string())
        })
        .filter(|h| sys.is_dir(h))
        .collect();
    v.sort();
    v.dedup();
    v.truncate(HOMES_MAX);
    v
}

/// XKB layouts from two comma lists, in order (`de,us` and `nodeadkeys,`).
fn pairs(layouts: &str, variants: Option<&str>) -> Vec<Xkb> {
    let vs: Vec<&str> = variants.map(|v| v.split(',').collect()).unwrap_or_default();
    layouts
        .split(',')
        .enumerate()
        .filter_map(|(i, l)| {
            let l = l.trim();
            xkb_name(l).then(|| {
                let v = vs
                    .get(i)
                    .map(|v| v.trim())
                    .filter(|v| xkb_name(v))
                    .map(str::to_string);
                (l.to_string(), v)
            })
        })
        .collect()
}

/// KDE's kxkbrc: [Layout] `LayoutList`, `VariantList`, when `Use` isn't false.
fn kxkbrc(t: &str) -> Vec<Xkb> {
    let mut sect = "";
    let (mut layouts, mut variants, mut use_) = (None, None, true);
    for l in t.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            sect = l;
            continue;
        }
        if sect != "[Layout]" {
            continue;
        }
        match l.split_once('=') {
            Some(("LayoutList", v)) => layouts = Some(v.to_string()),
            Some(("VariantList", v)) => variants = Some(v.to_string()),
            Some(("Use", v)) => use_ = v.trim() != "false",
            _ => {}
        }
    }
    match (use_, layouts) {
        (true, Some(l)) => pairs(&l, variants.as_deref()),
        _ => Vec::new(),
    }
}

/// Xfce's xfconf keyboard-layout.xml: `XkbLayout` and `XkbVariant`.
fn xfconf(t: &str) -> Vec<Xkb> {
    let prop = |name: &str| -> Option<String> {
        let at = t.find(&format!("name=\"{name}\""))?;
        let rest = &t[at..];
        let end = rest.find('>')?;
        let v = rest[..end].split("value=\"").nth(1)?;
        Some(v.split('"').next()?.to_string())
    };
    prop("XkbLayout").map_or_else(Vec::new, |l| pairs(&l, prop("XkbVariant").as_deref()))
}

/// sway's `input ... xkb_layout de,us` and Hyprland's `kb_layout = de,us`.
fn wm_config(t: &str, layout_key: &str, variant_key: &str) -> Vec<Xkb> {
    let find = |k: &str| -> Option<String> {
        t.lines()
            .map(|l| l.split('#').next().unwrap_or("").trim())
            .filter_map(|l| {
                let at = l.find(k)?;
                let rest = l[at + k.len()..].trim_start();
                let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
                let v = rest
                    .trim_end_matches('}')
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'');
                (!v.is_empty()).then(|| v.to_string())
            })
            .next()
    };
    find(layout_key).map_or_else(Vec::new, |l| pairs(&l, find(variant_key).as_deref()))
}

/// COSMIC's `xkb_config` (RON): `layout: "de,us", variant: "nodeadkeys,"`.
fn cosmic(t: &str) -> Vec<Xkb> {
    let field = |k: &str| -> Option<String> {
        let at = t.find(&format!("{k}:"))?;
        let rest = &t[at + k.len() + 1..];
        let s = rest.split('"').nth(1)?;
        Some(s.to_string())
    };
    field("layout").map_or_else(Vec::new, |l| pairs(&l, field("variant").as_deref()))
}

/// GNOME's input sources from a dconf database (`~/.config/dconf/user`, a
/// GVDB file): `/org/gnome/desktop/input-sources/sources`, an `a(ss)` of
/// ("xkb", "de+nodeadkeys") and the like; other kinds (ibus) left out.
fn dconf(b: &[u8]) -> Vec<Xkb> {
    gvdb_value(b, "/org/gnome/desktop/input-sources/sources")
        .and_then(|(v, ty)| (ty == b"a(ss)").then(|| array_ss(v)))
        .unwrap_or_default()
        .into_iter()
        .filter(|(kind, _)| kind == "xkb")
        .filter_map(|(_, id)| {
            let (l, v) = id.split_once('+').map_or((id.as_str(), None), |(l, v)| (l, Some(v)));
            xkb_name(l).then(|| {
                (
                    l.to_string(),
                    v.filter(|v| xkb_name(v)).map(str::to_string),
                )
            })
        })
        .collect()
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// A GVDB file's value for KEY (GLib's gvdb-format.h, little-endian only):
/// the variant's bytes and its type string.
fn gvdb_value<'a>(b: &'a [u8], key: &str) -> Option<(&'a [u8], &'a [u8])> {
    if b.get(..8)? != b"GVariant" {
        return None;
    }
    let (rs, re) = (u32_at(b, 16)? as usize, u32_at(b, 20)? as usize);
    let root = b.get(rs..re)?;
    let n_bloom = (u32_at(root, 0)? & 0x07ff_ffff) as usize;
    let n_buckets = u32_at(root, 4)? as usize;
    let items_at = 8usize.checked_add(n_bloom.checked_mul(4)?)?.checked_add(n_buckets.checked_mul(4)?)?;
    let items = root.get(items_at..)?;
    let n = items.len() / 24;
    if n > 1 << 20 {
        return None;
    }
    // Each item's key is its parent's key and its own part.
    let part = |i: usize| -> Option<(u32, &'a [u8], u8, usize, usize)> {
        let it = items.get(i * 24..i * 24 + 24)?;
        let parent = u32::from_le_bytes(it[4..8].try_into().ok()?);
        let ks = u32::from_le_bytes(it[8..12].try_into().ok()?) as usize;
        let kl = usize::from(u16::from_le_bytes(it[12..14].try_into().ok()?));
        let ty = it[14];
        let vs = u32::from_le_bytes(it[16..20].try_into().ok()?) as usize;
        let ve = u32::from_le_bytes(it[20..24].try_into().ok()?) as usize;
        Some((parent, b.get(ks..ks.checked_add(kl)?)?, ty, vs, ve))
    };
    let full = |mut i: usize| -> Option<Vec<u8>> {
        let mut parts: Vec<&[u8]> = Vec::new();
        for _ in 0..64 {
            let (parent, k, ..) = part(i)?;
            parts.push(k);
            if parent == u32::MAX {
                parts.reverse();
                return Some(parts.concat());
            }
            i = parent as usize;
            if i >= n {
                return None;
            }
        }
        None
    };
    for i in 0..n {
        let (_, k, ty, vs, ve) = part(i)?;
        if ty != b'v' || !key.as_bytes().ends_with(k) {
            continue;
        }
        if full(i).as_deref() != Some(key.as_bytes()) {
            continue;
        }
        // A serialised variant: the value, a nul, its type.
        let v = b.get(vs..ve)?;
        let nul = v.iter().rposition(|c| *c == 0)?;
        return Some((&v[..nul], &v[nul + 1..]));
    }
    None
}

/// The size of a GVariant container's framing offsets.
fn offset_size(n: usize) -> usize {
    match n {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        _ => 4,
    }
}

fn read_off(b: &[u8], at: usize, size: usize) -> Option<usize> {
    let s = b.get(at..at + size)?;
    let mut n: usize = 0;
    for (i, x) in s.iter().enumerate() {
        n |= usize::from(*x) << (8 * i);
    }
    Some(n)
}

/// A serialised GVariant `a(ss)`.
fn array_ss(v: &[u8]) -> Vec<(String, String)> {
    let n = v.len();
    if n == 0 {
        return Vec::new();
    }
    let os = offset_size(n);
    let Some(fo) = read_off(v, n - os, os).filter(|f| *f <= n - os) else {
        return Vec::new();
    };
    let count = (n - fo) / os;
    let mut out = Vec::new();
    let mut start = 0;
    for i in 0..count.min(64) {
        let Some(end) = read_off(v, fo + i * os, os).filter(|e| *e >= start && *e <= fo) else {
            break;
        };
        if let Some(t) = tuple_ss(&v[start..end]) {
            out.push(t);
        }
        start = end;
    }
    out
}

/// A serialised GVariant `(ss)`: the first string's end is the tuple's last
/// framing offset.
fn tuple_ss(t: &[u8]) -> Option<(String, String)> {
    let n = t.len();
    let os = offset_size(n);
    let e1 = read_off(t, n.checked_sub(os)?, os)?;
    let a = t.get(..e1)?;
    let b = t.get(e1..n - os)?;
    let s = |x: &[u8]| -> Option<String> {
        let x = x.strip_suffix(&[0])?;
        std::str::from_utf8(x).ok().map(str::to_string)
    };
    Some((s(a)?, s(b)?))
}

/// The users' desktop layouts (--keyboard-desktop): per kind of desktop
/// config, every user's list as found, the same list once; at most
/// `DESKTOP_MAX` lists of `LAYOUTS_MAX` (true: some left out).  Null when
/// no user's home is there to read (a /home not mounted, or encrypted).
/// The users' files are read with `Sys::read_user_file`: no link in
/// their last part followed, no FIFO waited on.
fn desktop(sys: &Sys, fam: Option<Family>) -> (Value, bool) {
    type Reader = fn(&str) -> Vec<Xkb>;
    const FILES: &[(&str, &str, Reader)] = &[
        ("kxkbrc", ".config/kxkbrc", kxkbrc),
        (
            "xfconf",
            ".config/xfce4/xfconf/xfce-perchannel-xml/keyboard-layout.xml",
            xfconf,
        ),
        ("sway", ".config/sway/config", |t| wm_config(t, "xkb_layout", "xkb_variant")),
        ("hyprland", ".config/hypr/hyprland.conf", |t| {
            wm_config(t, "kb_layout", "kb_variant")
        }),
        (
            "cosmic",
            ".config/cosmic/com.system76.CosmicComp/v1/xkb_config",
            cosmic,
        ),
    ];
    let homes = homes(sys, fam);
    if homes.is_empty() {
        return (Value::Null, false);
    }
    let mut seen: Vec<(String, Vec<Xkb>)> = Vec::new();
    let mut cut = false;
    let mut add = |source: &str, l: Vec<Xkb>| {
        let mut d: Vec<Xkb> = Vec::new();
        for x in l {
            if !d.contains(&x) {
                if d.len() == LAYOUTS_MAX {
                    cut = true;
                    break;
                }
                d.push(x);
            }
        }
        if !d.is_empty() && !seen.iter().any(|(s, x)| s == source && *x == d) {
            if seen.len() == DESKTOP_MAX {
                cut = true;
            } else {
                seen.push((source.to_string(), d));
            }
        }
    };
    for h in homes {
        for (source, rel, read) in FILES {
            if let Some(b) = sys.read_user_file(&format!("{h}/{rel}"), FILE_MAX) {
                add(source, read(&String::from_utf8_lossy(&b)));
            }
        }
        if let Some(b) = sys.read_user_file(&format!("{h}/.config/dconf/user"), DCONF_MAX) {
            add("dconf", dconf(&b));
        }
    }
    let v = seen.into_iter()
        .map(|(source, l)| {
            Obj::new()
                .set("source", source)
                .set("layouts", l.into_iter().map(xkb_obj).collect::<Vec<_>>())
                .build()
        })
        .collect::<Vec<_>>();
    (v.into(), cut)
}

fn xkb_obj(x: Xkb) -> Value {
    Obj::new().set("layout", x.0).set("variant", x.1).build()
}

// ---- the section ----------------------------------------------------------------

/// The `keyboard` section of the system SYS.
pub(crate) fn json(sys: &Sys, inp: &Input<'_>) -> Value {
    let mut notes: Vec<String> = Vec::new();
    let console = match inp.fam {
        None => linux_console(sys),
        Some(f) => other_console(sys, f),
    };
    let x = xkb(sys, inp.fam);
    let xkb_first = x.as_ref().and_then(|c| first_xkb(c.layout.as_deref()?, c.variant.as_deref()));
    let console_xkb = console.native.as_deref().and_then(|n| {
        let r = to_xkb(inp.fam, n);
        if r.is_none() {
            notes.push(format!("the console keymap {n} isn't in bko-holt's table"));
        }
        r
    });
    let canonical = match (&xkb_first, &console_xkb) {
        (Some(k), _) => Some((k.clone(), "xkb")),
        (None, Some((k, note))) => {
            notes.extend(note.clone());
            Some((k.clone(), "console"))
        }
        (None, None) => None,
    };
    let (p, list) = boot_prompt(sys, inp, &console);
    if p.us_fallback == Some(true) {
        if let Some(((l, _), _)) = &canonical {
            if l != "us" {
                notes.push(format!("the start-up prompt uses US: {}", p.why));
            }
        }
    }
    if inp.fam == Some(Family::Haiku) {
        notes.push("Haiku's Key_map is binary: not read in version 1".to_string());
    }
    let desktop = if sys.keyboard_desktop() && inp.fam != Some(Family::Haiku) {
        let (d, cut) = desktop(sys, inp.fam);
        if cut {
            notes.push(format!(
                "the users' desktop layouts are cut to {DESKTOP_MAX} lists of {LAYOUTS_MAX}"
            ));
        }
        d
    } else {
        Value::Null
    };
    if p.where_ != "none" && p.xkb.is_none() && p.why.starts_with("two start-up prompts") {
        notes.push("two start-up prompts take different layouts: prompts says which takes which".to_string());
    }
    // More than PROMPTS_MAX: null, not cut (review of open question 34: a
    // cut list would say a container isn't asked, or is asked at one
    // prompt only); bko-rescue then takes `boot_prompt`.
    let list = list.filter(|v| {
        let fits = v.len() <= PROMPTS_MAX;
        if !fits {
            notes.push(format!("more than {PROMPTS_MAX} start-up prompts: prompts is null"));
        }
        fits
    });
    let prompts = list.map(|v| {
        v.into_iter()
            .map(|e| {
                Obj::new()
                    .set("kind", e.ask.kind)
                    .set("name", e.ask.name)
                    .set("uuid", e.ask.uuid)
                    .set("device", e.ask.device)
                    .set("where", e.where_)
                    .set("xkb", e.xkb.map(xkb_obj))
                    .build()
            })
            .collect::<Vec<Value>>()
    });
    let console_v = (console.source.is_some() || console.cmdline.is_some()).then(|| {
        Obj::new()
            .set("source", console.source)
            .set("native", console.native)
            .set("cmdline", console.cmdline)
    });
    let xkb_v = x.map(|c| {
        Obj::new()
            .set("source", c.source)
            .set("model", c.model)
            .set("layout", c.layout)
            .set("variant", c.variant)
            .set("options", c.options)
    });
    let doc = |prompts: Option<Vec<Value>>, notes: &[String]| {
        Obj::new()
            .set("console", console_v.clone())
            .set(
                "boot_prompt",
                Obj::new()
                    .set("where", p.where_)
                    .set("builder", p.builder.clone())
                    .set("native", p.native.clone())
                    .set("us_fallback", p.us_fallback)
                    .set("why", p.why.clone())
                    .set("xkb", p.xkb.clone().map(xkb_obj)),
            )
            .set("prompts", prompts)
            .set("xkb", xkb_v.clone())
            .set("desktop", desktop.clone())
            .set("at_setup", Value::Null)
            .set(
                "canonical",
                canonical.clone().map(|((l, v), from)| {
                    Obj::new()
                        .set("layout", l)
                        .set("variant", v)
                        .set("from", from)
                }),
            )
            .set("notes", notes.to_vec())
            .build()
    };
    let whole = doc(prompts.clone(), &notes);
    // The section must fit the stick's 16 KiB or it is dropped whole:
    // long names JSON escapes can pass it, so `prompts` goes first.
    if prompts.is_some() && whole.compact().len() > crate::stick::SECTION_MAX {
        notes.push("the start-up prompts don't fit the section: prompts is null".to_string());
        return doc(None, &notes);
    }
    whole
}

#[cfg(test)]
mod tests {
    use super::*;

    fn x(l: &str, v: Option<&str>) -> Option<(Xkb, Option<String>)> {
        Some(((l.to_string(), v.map(str::to_string)), None))
    }

    #[test]
    fn console_names() {
        let lin = None;
        assert_eq!(to_xkb(lin, "de-latin1-nodeadkeys"), x("de", Some("nodeadkeys")));
        assert_eq!(to_xkb(lin, "de-latin1"), x("de", None));
        assert_eq!(to_xkb(lin, "uk"), x("gb", None));
        assert_eq!(to_xkb(lin, "fr_CH-latin1"), x("ch", Some("fr")));
        assert_eq!(to_xkb(lin, "us"), x("us", None));
        assert_eq!(to_xkb(lin, "sv-latin1"), x("se", None));
        assert_eq!(to_xkb(lin, "zz-latin1"), None);
        let fb = Some(Family::FreeBsd);
        assert_eq!(to_xkb(fb, "de.noacc.kbd"), x("de", Some("nodeadkeys")));
        assert_eq!(to_xkb(fb, "uk.kbd"), x("gb", None));
        assert_eq!(to_xkb(fb, "ch.fr.acc"), x("ch", Some("fr")));
        assert_eq!(to_xkb(fb, "us.dvorak"), x("us", Some("dvorak")));
        let (k, note) = to_xkb(fb, "de.capsctrl.kbd").unwrap();
        assert_eq!(k, ("de".to_string(), None));
        assert!(note.unwrap().contains("capsctrl"));
        let df = Some(Family::DragonFly);
        assert_eq!(to_xkb(df, "german.iso"), x("de", None));
        assert_eq!(to_xkb(df, "swissfrench.iso.acc.kbd"), x("ch", Some("fr")));
        let ws = Some(Family::NetBsd);
        assert_eq!(to_xkb(ws, "de.nodead"), x("de", Some("nodeadkeys")));
        assert_eq!(to_xkb(ws, "sv.swapctrlcaps"), x("se", None));
        assert_eq!(to_xkb(Some(Family::OpenBsd), "sg"), x("ch", None));
        let il = Some(Family::Illumos);
        assert_eq!(to_xkb(il, "Swiss-German"), x("ch", None));
        assert_eq!(to_xkb(il, "US-English"), x("us", None));
        assert_eq!(to_xkb(il, "Turkish-F"), x("tr", Some("f")));
        assert_eq!(to_xkb(il, "Klingon"), None);
    }

    #[test]
    fn desktop_files() {
        assert_eq!(
            kxkbrc("[Layout]\nLayoutList=de,us\nVariantList=nodeadkeys,\nUse=true\n"),
            vec![("de".to_string(), Some("nodeadkeys".to_string())), ("us".to_string(), None)]
        );
        assert!(kxkbrc("[Layout]\nLayoutList=de\nUse=false\n").is_empty());
        assert_eq!(
            xfconf(r#"<property name="XkbLayout" type="string" value="fr,us"/><property name="XkbVariant" type="string" value="bepo,"/>"#),
            vec![("fr".to_string(), Some("bepo".to_string())), ("us".to_string(), None)]
        );
        assert_eq!(
            wm_config("input * {\n    xkb_layout \"de,us\"\n    xkb_variant nodeadkeys\n}\n", "xkb_layout", "xkb_variant"),
            vec![("de".to_string(), Some("nodeadkeys".to_string())), ("us".to_string(), None)]
        );
        assert_eq!(
            wm_config("input {\n  kb_layout = pl\n}\n", "kb_layout", "kb_variant"),
            vec![("pl".to_string(), None)]
        );
        assert_eq!(
            cosmic("(\n    rules: \"\",\n    model: \"pc104\",\n    layout: \"dk\",\n    variant: \"\",\n)"),
            vec![("dk".to_string(), None)]
        );
    }

    /// A GVDB file holding one key, as dconf writes a user database: the
    /// root table's items "/" and the key below it.
    pub(crate) fn gvdb(key: &str, value: &[u8], ty: &str) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"GVariant");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        // root pointer, filled below
        b.extend_from_slice(&[0; 8]);
        let root_start = b.len();
        b.extend_from_slice(&0u32.to_le_bytes()); // no bloom words
        b.extend_from_slice(&1u32.to_le_bytes()); // one bucket
        b.extend_from_slice(&0u32.to_le_bytes());
        let items_at = b.len();
        b.extend_from_slice(&[0; 48]);
        let root_end = b.len();
        let k0 = b.len();
        b.extend_from_slice(b"/");
        let rest = key.trim_start_matches('/');
        let k1 = b.len();
        b.extend_from_slice(rest.as_bytes());
        let vs = b.len();
        b.extend_from_slice(value);
        b.push(0);
        b.extend_from_slice(ty.as_bytes());
        let ve = b.len();
        let item = |parent: u32, ks: usize, kl: usize, t: u8, vs: usize, ve: usize| {
            let mut i = Vec::new();
            i.extend_from_slice(&0u32.to_le_bytes());
            i.extend_from_slice(&parent.to_le_bytes());
            i.extend_from_slice(&(ks as u32).to_le_bytes());
            i.extend_from_slice(&(kl as u16).to_le_bytes());
            i.push(t);
            i.push(0);
            i.extend_from_slice(&(vs as u32).to_le_bytes());
            i.extend_from_slice(&(ve as u32).to_le_bytes());
            i
        };
        let i0 = item(u32::MAX, k0, 1, b'L', 0, 0);
        let i1 = item(0, k1, rest.len(), b'v', vs, ve);
        b[items_at..items_at + 24].copy_from_slice(&i0);
        b[items_at + 24..items_at + 48].copy_from_slice(&i1);
        b[16..20].copy_from_slice(&(root_start as u32).to_le_bytes());
        b[20..24].copy_from_slice(&(root_end as u32).to_le_bytes());
        b
    }

    /// GVariant's `a(ss)` of PAIRS, serialised.
    pub(crate) fn a_ss(pairs: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut ends = Vec::new();
        for (a, b) in pairs {
            let mut t = Vec::new();
            t.extend_from_slice(a.as_bytes());
            t.push(0);
            let e1 = t.len();
            t.extend_from_slice(b.as_bytes());
            t.push(0);
            t.push(u8::try_from(e1).unwrap());
            out.extend_from_slice(&t);
            ends.push(out.len());
        }
        for e in ends {
            out.push(u8::try_from(e).unwrap());
        }
        out
    }

    #[test]
    fn gnome_dconf() {
        let key = "/org/gnome/desktop/input-sources/sources";
        let db = gvdb(key, &a_ss(&[("xkb", "de+nodeadkeys"), ("ibus", "mozc-jp"), ("xkb", "us")]), "a(ss)");
        assert_eq!(
            dconf(&db),
            vec![("de".to_string(), Some("nodeadkeys".to_string())), ("us".to_string(), None)]
        );
        assert!(dconf(&gvdb("/org/gnome/other", &a_ss(&[("xkb", "de")]), "a(ss)")).is_empty());
        assert!(dconf(&gvdb(key, b"x", "s")).is_empty());
        assert!(dconf(b"GVariant").is_empty());
        assert!(dconf(&[]).is_empty());
    }

    /// One platform's keyboard and time sections from a fake tree, against
    /// its golden (tests/fixtures/dump-sections-json/NAME.json, written by
    /// BKO_HOLT_JSON_GOLDEN=bless): a document holt_schema.py checks as a
    /// `bko-holt` dump.
    fn golden(name: &str, sys: &Sys, fam: Option<Family>, generator: Option<&str>, storage: &str) {
        let storage = crate::json::parse(storage).unwrap();
        let kb = json(
            sys,
            &Input {
                fam,
                generator,
                storage: &storage,
            },
        );
        let time = crate::tz::json(sys, fam, "2026-11-22T01:00:00Z");
        let doc = Obj::new()
            .set("format", crate::report::FORMAT)
            .set("schema", crate::report::SCHEMA)
            .set("platform", name)
            .set("keyboard", kb)
            .set("time", time)
            .build();
        crate::testutil::golden_json("dump-sections-json", name, &doc);
    }

    fn sys_of(t: &crate::testutil::Tree) -> Sys {
        Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true)
    }

    /// `boot.initramfs.dracut_key`'s configuration as dracut reads it:
    /// /etc/dracut.conf, then the drop-ins of /etc/dracut.conf.d and
    /// /usr/lib/dracut/dracut.conf.d sorted together by name, an /etc file
    /// shadowing the /usr/lib one of its name; `install_items=` starting
    /// over, `+=` adding.  And `opens`: the key file tried on each
    /// container's device as root, not without root.
    #[test]
    fn dracut_key_conf_as_dracut_reads_it() {
        let u = "40c0ffee-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
        let grub = format!("GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid={u}'\n");
        let add = "install_items+=\" /etc/crypttab /crypto_keyfile.bin \"\n";
        let key = |files: &[(&str, &str)]| {
            let t = crate::testutil::Tree::new("kb-dracut-key");
            t.file("/etc/os-release", "ID=mocaccinoos\n").file("/etc/default/grub", &grub).file("/crypto_keyfile.bin", "k");
            for (f, c) in files {
                t.file(f, *c);
            }
            dracut_key(&sys_of(&t)).map(|v| v.compact())
        };
        let found = Some(format!(r#"{{"file":"/crypto_keyfile.bin","present":true,"luks_uuid":["{u}"],"opens":{{}}}}"#));
        assert_eq!(key(&[("/etc/dracut.conf.d/calamares-luks.conf", add)]), found);
        // A later drop-in's `=` starts over, wherever it lives: /usr/lib's
        // 90-reset.conf comes after /etc's 10-key.conf.
        let reset = "install_items=\" /etc/crypttab \"\n";
        assert_eq!(key(&[("/etc/dracut.conf.d/10-key.conf", add), ("/usr/lib/dracut/dracut.conf.d/90-reset.conf", reset)]), None);
        // An earlier one doesn't: /usr/lib's 05-reset.conf before /etc's 10-key.conf.
        assert_eq!(key(&[("/etc/dracut.conf.d/10-key.conf", add), ("/usr/lib/dracut/dracut.conf.d/05-reset.conf", reset)]), found);
        // /etc/dracut.conf comes first of all.
        assert_eq!(key(&[("/etc/dracut.conf.d/10-reset.conf", reset), ("/etc/dracut.conf", add)]), None);
        assert_eq!(key(&[("/etc/dracut.conf", reset), ("/etc/dracut.conf.d/10-key.conf", add)]), found);
        // /etc's file shadows /usr/lib's of the same name.
        assert_eq!(key(&[("/usr/lib/dracut/dracut.conf.d/50-key.conf", add), ("/etc/dracut.conf.d/50-key.conf", "# masked\n")]), None);
        assert_eq!(key(&[("/usr/lib/dracut/dracut.conf.d/50-key.conf", add)]), found);
        // Not a .conf: not read.
        assert_eq!(key(&[("/etc/dracut.conf.d/key.conf.bak", add)]), None);

        // `opens`: cryptsetup on the device under the open dm-crypt mapping
        // the UUID is of; without root, not tried (no field).
        let t = crate::testutil::Tree::new("kb-dracut-key-opens");
        t.file("/etc/os-release", "ID=mocaccinoos\n").file("/etc/default/grub", &grub)
            .file("/crypto_keyfile.bin", "k")
            .file("/etc/dracut.conf.d/calamares-luks.conf", add)
            .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS1-{}-luks-{u}\n", u.replace('-', "")))
            .file("/sys/block/dm-0/slaves/vda2", "")
            .file("/dev/vda2", luks1_head());
        let try_it = format!("cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin {}", crate::lukscopy::fake_node("/dev/vda2"));
        let opens = |sys: &Sys, calls: &std::rc::Rc<std::cell::RefCell<Vec<String>>>| {
            let v = dracut_key(sys).unwrap();
            let c = calls.borrow().clone();
            (v.get("opens").map(Value::compact), c)
        };
        let run = |privileged: bool, r: crate::sys::FakeRunner| {
            let calls = r.calls.clone();
            opens(&Sys::new(t.root(), Box::new(r), privileged), &calls)
        };
        // LUKS1 opened (no slot said: no token there could have): true.
        let (o, c) = run(true, crate::sys::FakeRunner::default().with(&try_it, ""));
        assert_eq!(o, Some(format!(r#"{{"{u}":true}}"#)));
        assert_eq!(c, std::slice::from_ref(&try_it));
        // Exit 2: false.  No answer (the time limit) or exit 1: tried,
        // the answer unknown (null), never false.
        assert_eq!(run(true, crate::sys::FakeRunner::default().exits(&try_it, 2)).0, Some(format!(r#"{{"{u}":false}}"#)));
        assert_eq!(run(true, crate::sys::FakeRunner::default()).0, Some(format!(r#"{{"{u}":null}}"#)));
        assert_eq!(run(true, crate::sys::FakeRunner::default().exits(&try_it, 1)).0, Some(format!(r#"{{"{u}":null}}"#)));
        // No cryptsetup, not root, or --sysroot (no command runs): not
        // tried (no field), nothing run.
        assert_eq!(run(true, crate::sys::FakeRunner::default().without("cryptsetup")).0, None);
        let (o, c) = run(false, crate::sys::FakeRunner::default().with(&try_it, ""));
        assert_eq!(o, None);
        assert!(c.is_empty(), "{c:?}");
        assert_eq!(dracut_key(&Sys::sysroot(t.root(), true)).unwrap().get("opens"), None);
        // The dump's record tried the file on the device first: its answer,
        // no second cryptsetup run (one per key file and device).
        let r = crate::sys::FakeRunner::default().with(&try_it, "Key slot 1 unlocked.\n");
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        assert_eq!(crate::lukskeys::test_key(&sys, "/crypto_keyfile.bin", &crate::lukscopy::Header::new(&sys, "/dev/vda2"), "1", &Value::Null), crate::lukskeys::KeyTest::Opens(Some(1)));
        assert_eq!(opens(&sys, &calls), (Some(format!(r#"{{"{u}":true}}"#)), vec![try_it.clone()]));
        // crypttab, read by load's rule (`crate::load::layout::crypttab_line`):
        // a line load takes for the container (its open mapping's name, or
        // `UUID=` it) that gives a key leaves the container out, nothing
        // tried (load's crypttab key steps cover it, never `opens`).  A
        // line naming the device another way (`/dev/vda2`, which the
        // record, made first, resolves and tries nothing on) isn't load's:
        // tried here, load's evidence for the key file's keyslot.  A line
        // with no key, or a keyless line load finds first: tried.
        t.file("/sys/block/dm-0/dm/name", format!("luks-{u}\n"));
        let record = |crypttab: &str, tab: &str| {
            t.file("/etc/crypttab", crypttab);
            let r = crate::sys::FakeRunner::default().with(&try_it, "");
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut none: Vec<Value> = Vec::new();
            crate::lukskeys::record(&sys, &mut [&mut none], &crate::json::parse(tab).unwrap(), &Value::Null, &[]);
            opens(&sys, &calls)
        };
        let keyed = r#"[{"resolves_to":"vda2","key_file":"/etc/keys/root.key"}]"#;
        let left_out = (Some("{}".to_string()), vec![]);
        let tried = (Some(format!(r#"{{"{u}":true}}"#)), vec![try_it.clone()]);
        assert_eq!(record(&format!("luks-{u} /dev/vda2 /etc/keys/root.key luks\n"), keyed), left_out);
        assert_eq!(record(&format!("cryptroot UUID={} /etc/keys/root.key luks\n", u.to_ascii_uppercase()), keyed), left_out);
        assert_eq!(record(&format!("luks-{u} UUID={u} keyname luks,keyscript=decrypt_keyctl\n"), keyed), left_out);
        assert_eq!(record("cryptroot /dev/vda2 /etc/keys/root.key luks\n", keyed), tried);
        assert_eq!(record(&format!("cryptroot PARTUUID=40c0ffee-0000-4000-8000-000000000002 /etc/keys/root.key luks\nother UUID={u}-x /k luks\n"), keyed), tried);
        assert_eq!(record(&format!("luks-{u} UUID={u} none luks\n"), r#"[{"resolves_to":"vda2","key_file":null}]"#), tried);
        assert_eq!(record(&format!("luks-{u} UUID={u} -\nagain UUID={u} /etc/keys/root.key\n"), keyed), tried);
        std::fs::remove_file(t.p("/etc/crypttab")).unwrap();
        // Not a UUID (a path, say): no device looked for.
        assert_eq!(luks_device_of(&sys_of(&t), "../../vda2"), None);
        assert_eq!(luks_device_of(&sys_of(&t), &u.to_ascii_uppercase()), Some(("/dev/vda2".to_string(), Some(format!("luks-{u}")))));
        // Not open: udev's link, no mapping (only `UUID=` finds its line).
        let closed = crate::testutil::Tree::new("kb-dracut-key-closed");
        closed.file("/dev/vda2", "").symlink(&format!("/dev/disk/by-uuid/{u}"), "../../vda2");
        assert_eq!(luks_device_of(&sys_of(&closed), u), Some((format!("/dev/disk/by-uuid/{u}"), None)));
        assert!(crypttab_keys_it(&crate::json::parse(&format!(r#"[{{"name":"x","device":"UUID={u}","key_file":"/k"}}]"#)).unwrap().as_array().unwrap().clone(), None, u));
        assert!(!crypttab_keys_it(&crate::json::parse(r#"[{"name":"cryptroot","device":"/dev/vda2","key_file":"/k"}]"#).unwrap().as_array().unwrap().clone(), None, u));
    }

    /// dracut's key file is tried only as the record tries files
    /// (`crate::lukskeys::plain_file`): a symbolic link (to the system's
    /// own file, or absolute), a link above it, an empty file or one over
    /// 8 MiB is tried nowhere (no cryptsetup run): each container's answer
    /// is null, a warning says why, and load adds no keyslot.
    #[test]
    fn dracut_key_opens_plain_file_only() {
        let u = "40c0ffee-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
        let t = crate::testutil::Tree::new("kb-dracut-key-plain");
        t.file("/etc/os-release", "ID=mocaccinoos\n").file("/etc/default/grub", format!("GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid={u}'\n"))
            .file("/etc/dracut.conf.d/calamares-luks.conf", "install_items+=\" /crypto_keyfile.bin /etc/keys/k.bin \"\n")
            .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS1-{}-luks-{u}\n", u.replace('-', "")))
            .file("/sys/block/dm-0/slaves/vda2", "")
            .file("/dev/vda2", luks1_head())
            .file("/etc/keys/real.bin", vec![7u8; 2048]);
        let try_it = format!("cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin {}", crate::lukscopy::fake_node("/dev/vda2"));
        let opens = || {
            let r = crate::sys::FakeRunner::default().with(&try_it, "Key slot 1 unlocked.\n");
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let v = dracut_key(&sys).unwrap();
            let c = calls.borrow().clone();
            (v.get("present").cloned(), v.get("opens").map(Value::compact), c, sys.warnings())
        };
        let null = Some(format!(r#"{{"{u}":null}}"#));
        let refused = |what: &str| {
            let (present, o, c, w) = opens();
            assert_eq!(present, Some(Value::Bool(true)), "{what}");
            assert_eq!(o, null, "{what}");
            assert!(c.is_empty(), "{what}: {c:?}");
            assert!(w.iter().any(|w| w.contains("dracut's key file /crypto_keyfile.bin isn't a plain file")), "{what}: {w:?}");
        };
        t.symlink("/crypto_keyfile.bin", "etc/keys/real.bin");
        refused("a relative link");
        // (An absolute link, here to the tree's own file: the dump reads
        // the tree at /, where /etc/keys/real.bin is that.)
        t.symlink("/crypto_keyfile.bin", &t.p("/etc/keys/real.bin").display().to_string());
        refused("an absolute link");
        std::fs::remove_file(t.p("/crypto_keyfile.bin")).unwrap();
        t.file("/crypto_keyfile.bin", vec![7u8; 9 << 20]);
        refused("over 8 MiB");
        std::fs::remove_file(t.p("/crypto_keyfile.bin")).unwrap();
        t.file("/crypto_keyfile.bin", "");
        let (present, o, c, _) = opens();
        // An empty file: dracut_key's `present` is is_file's (true), the
        // test isn't made.
        assert_eq!((present, o, c.is_empty()), (Some(Value::Bool(true)), null.clone(), true));
        // A plain file: tried, true.
        std::fs::remove_file(t.p("/crypto_keyfile.bin")).unwrap();
        t.file("/crypto_keyfile.bin", vec![7u8; 2048]);
        let (_, o, c, w) = opens();
        assert_eq!(o, Some(format!(r#"{{"{u}":true}}"#)));
        assert_eq!(c, std::slice::from_ref(&try_it));
        assert!(w.is_empty(), "{w:?}");
        // A link above it (rd.luks.key= naming /etc/keys/k.bin, /etc/keys
        // a link): not plain either.
        t.file("/etc/default/grub", format!("GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid={u} rd.luks.key=/etc/keys/k.bin'\n"))
            .file("/srv/keys/k.bin", vec![7u8; 64]);
        std::fs::rename(t.p("/etc/keys"), t.p("/etc/keys.old")).unwrap();
        t.symlink("/etc/keys", "../srv/keys");
        let r = crate::sys::FakeRunner::default();
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let v = dracut_key(&sys).unwrap();
        assert_eq!(v.get("file").and_then(Value::as_str), Some("/etc/keys/k.bin"));
        assert_eq!(v.get("opens").map(Value::compact), null);
        assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
        // No container found: no answer, and no warning about one.
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        std::fs::remove_dir_all(t.p("/sys/block/dm-0")).unwrap();
        assert_eq!(dracut_key(&sys).unwrap().get("opens").map(Value::compact).as_deref(), Some("{}"));
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
    }

    /// A LUKS1 header with nothing but its magic and version: what
    /// `dracut_key_opens` reads before it tries the key file.
    fn luks1_head() -> Vec<u8> {
        let mut h = vec![0u8; 4096];
        h[0..6].copy_from_slice(b"LUKS\xba\xbe");
        h[6..8].copy_from_slice(&1u16.to_be_bytes());
        h
    }

    /// `dracut_key.opens` never takes a token's work for the key file's
    /// (`crate::lukskeys::test_key`, the record's own test).  A LUKS2
    /// header with a token (systemd-tpm2's, holding slot 0): tried with
    /// `--verbose --disable-external-tokens`, true only on exit 0 with a
    /// slot no token holds; the token's slot, no slot said, or a failure
    /// other than exit 2 are unknown (null) with a warning; exit 2 is
    /// false.  LUKS2 with no token: no `--disable-external-tokens`, as
    /// LUKS1.  A header the dump can't read: unknown, nothing run.
    #[test]
    fn dracut_key_opens_token_guard() {
        let u = "40c0ffee-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
        let t = crate::testutil::Tree::new("kb-dracut-key-token");
        t.file("/etc/os-release", "ID=mocaccinoos\n").file("/etc/default/grub", format!("GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid={u}'\n"))
            .file("/crypto_keyfile.bin", "k")
            .file("/etc/dracut.conf.d/calamares-luks.conf", "install_items+=\" /crypto_keyfile.bin \"\n")
            .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{}-luks-{u}\n", u.replace('-', "")))
            .file("/sys/block/dm-0/slaves/vda2", "")
            .file("/dev/vda2", crate::probe::luks::sample::luks2(u, ""));
        let plain = format!("cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin {}", crate::lukscopy::fake_node("/dev/vda2"));
        let guarded = format!("cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin --disable-external-tokens {}", crate::lukscopy::fake_node("/dev/vda2"));
        let opens = |r: crate::sys::FakeRunner| {
            let calls = r.calls.clone();
            let sys = Sys::new(t.root(), Box::new(r), true);
            let v = dracut_key(&sys).unwrap();
            let c = calls.borrow().clone();
            (v.get("opens").map(Value::compact), c, sys.warnings())
        };
        let null = format!(r#"{{"{u}":null}}"#);
        // The token's slot 0 unlocked: unknown, said.
        let (o, c, w) = opens(crate::sys::FakeRunner::default().with(&plain, "").with(&guarded, "Key slot 0 unlocked.\nCommand successful.\n"));
        assert_eq!(o.as_ref(), Some(&null));
        assert_eq!(c, std::slice::from_ref(&guarded));
        assert!(w.iter().any(|w| w.contains("opened key slot 0, which a token holds")), "{w:?}");
        // No slot said: unknown.
        let (o, _, w) = opens(crate::sys::FakeRunner::default().with(&guarded, "Command successful.\n"));
        assert_eq!(o.as_ref(), Some(&null));
        assert!(w.iter().any(|w| w.contains("didn't say which key slot")), "{w:?}");
        // A slot of its own: true.
        let (o, _, w) = opens(crate::sys::FakeRunner::default().with(&guarded, "Key slot 1 unlocked.\nCommand successful.\n"));
        assert_eq!(o, Some(format!(r#"{{"{u}":true}}"#)));
        assert!(w.is_empty(), "{w:?}");
        // Exit 2: false.  Exit 1 (an older cryptsetup without the option),
        // or no answer: unknown.
        assert_eq!(opens(crate::sys::FakeRunner::default().exits(&guarded, 2)).0, Some(format!(r#"{{"{u}":false}}"#)));
        let on_source = guarded.replace(crate::lukscopy::fake_node("/dev/vda2"), "/dev/vda2");
        let (o, _, w) = opens(crate::sys::FakeRunner::default().exits(&guarded, 1).exits(&on_source, 1));
        assert_eq!(o.as_ref(), Some(&null));
        assert!(w.iter().any(|w| w.contains("failed (exit 1)")), "{w:?}");
        let (o, _, w) = opens(crate::sys::FakeRunner::default());
        assert_eq!(o.as_ref(), Some(&null));
        assert!(w.iter().any(|w| w.contains("didn't finish")), "{w:?}");
        // LUKS2 with no token: no --disable-external-tokens, as LUKS1.
        t.file("/dev/vda2", crate::probe::luks::sample::luks2_plain(u, ""));
        let (o, c, _) = opens(crate::sys::FakeRunner::default().with(&plain, ""));
        assert_eq!(o, Some(format!(r#"{{"{u}":true}}"#)));
        assert_eq!(c, std::slice::from_ref(&plain));
        // No header the dump reads: unknown, nothing run.
        t.file("/dev/vda2", vec![0u8; 4096]);
        let (o, c, w) = opens(crate::sys::FakeRunner::default().with(&plain, ""));
        assert_eq!(o.as_ref(), Some(&null));
        assert!(c.is_empty(), "{c:?}");
        assert!(w.iter().any(|w| w.contains("LUKS header couldn't be read")), "{w:?}");
        // The record's answer, kept, comes before the header is read: a
        // header read failing after it changes nothing, and says nothing.
        t.file("/dev/vda2", crate::probe::luks::sample::luks2_plain(u, ""));
        let r = crate::sys::FakeRunner::default().with(&plain, "Key slot 1 unlocked.\n");
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let h = crate::json::parse(r#"{"tokens":[]}"#).unwrap();
        assert_eq!(crate::lukskeys::test_key(&sys, "/crypto_keyfile.bin", &crate::lukscopy::Header::new(&sys, "/dev/vda2"), "2", &h), crate::lukskeys::KeyTest::Opens(Some(1)));
        t.file("/dev/vda2", vec![0u8; 4096]);
        assert_eq!(dracut_key(&sys).unwrap().get("opens").map(Value::compact), Some(format!(r#"{{"{u}":true}}"#)));
        assert_eq!(*calls.borrow(), std::slice::from_ref(&plain));
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
    }

    /// `boot.initramfs.encrypt_key` (docs/design/pearos.md): pearOS's
    /// Calamares, the encrypt hook, /crypto_keyfile.bin in FILES, the
    /// container named by GRUB's cryptdevice=; `cryptkey=rootfs:` names
    /// another file; nothing for sd-encrypt, a file FILES doesn't list, a
    /// cryptkey= on a device, or no cryptdevice=.
    #[test]
    fn encrypt_hook_key_pearos() {
        let u = "5e7a0b1c-2d3e-4f50-8a6b-7c8d9e0f1a2b";
        let grub = format!("GRUB_ENABLE_CRYPTODISK=y\nGRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID={u}:luks-{u} root=/dev/mapper/luks-{u} splash loglevel=3'\n");
        let pear = "MODULES=()\nBINARIES=()\nFILES=(/crypto_keyfile.bin)\nHOOKS=(base udev autodetect microcode kms modconf block keyboard keymap consolefont plymouth encrypt filesystems fsck)\n";
        let key = |conf: &str, grub: &str, files: &[(&str, &str)]| {
            let t = crate::testutil::Tree::new("kb-encrypt-key");
            t.file("/etc/mkinitcpio.conf", conf).file("/etc/default/grub", grub);
            for (f, c) in files {
                t.file(f, *c);
            }
            encrypt_hook_key(&sys_of(&t)).map(|v| v.compact())
        };
        let kf = [("/crypto_keyfile.bin", "k")];
        assert_eq!(
            key(pear, &grub, &kf).as_deref(),
            Some(format!(r#"{{"file":"/crypto_keyfile.bin","present":true,"cryptdevice":["UUID={u}:luks-{u}"]}}"#).as_str())
        );
        // Not on the disk when the dump was made: said so (load notes it).
        assert!(key(pear, &grub, &[]).is_some_and(|v| v.contains(r#""present":false"#)));
        // A drop-in's FILES wins, as mkinitcpio sources it last.
        assert!(key(pear, &grub, &[kf[0], ("/etc/mkinitcpio.conf.d/k.conf", "FILES=()\n")]).is_none());
        // cryptkey=rootfs:PATH: that file, when FILES lists it.
        let other = format!("GRUB_CMDLINE_LINUX=\"cryptdevice=UUID={u}:root cryptkey=rootfs:/etc/root.key\"\n");
        assert!(key("FILES=(/etc/root.key)\nHOOKS=(base udev encrypt filesystems)\n", &other, &[("/etc/root.key", "k")]).is_some_and(|v| v.contains(r#""file":"/etc/root.key","present":true"#)));
        assert!(key(pear, &other, &kf).is_none());
        // A cryptkey= on a device: the hook reads it from there.
        let dev = format!("GRUB_CMDLINE_LINUX=\"cryptdevice=UUID={u}:root cryptkey=LABEL=usb:vfat:/k\"\n");
        assert!(key(pear, &dev, &kf).is_none());
        // sd-encrypt, no encrypt hook, no FILES, no cryptdevice=: nothing.
        assert!(key("FILES=(/crypto_keyfile.bin)\nHOOKS=(base systemd autodetect block sd-encrypt filesystems)\n", &grub, &kf).is_none());
        assert!(key("FILES=(/crypto_keyfile.bin)\nHOOKS=(base udev block filesystems)\n", &grub, &kf).is_none());
        assert!(key("HOOKS=(base udev block encrypt filesystems)\n", &grub, &kf).is_none());
        assert!(key(pear, "GRUB_ENABLE_CRYPTODISK=y\n", &kf).is_none());
        // /proc/cmdline is the running kernel's, not a boot entry: not read.
        let proc = format!("BOOT_IMAGE=/vmlinuz-linux cryptdevice=UUID={u}:luks-{u} root=/dev/mapper/luks-{u}\n");
        assert!(key(pear, "GRUB_ENABLE_CRYPTODISK=y\n", &[kf[0], ("/proc/cmdline", proc.as_str())]).is_none());
        // Two boot entries' different values: both kept, load judges.
        let both = format!("{grub}GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/sda2:old\"\n");
        assert!(key(pear, &both, &kf).is_some_and(|v| v.contains(&format!(r#""cryptdevice":["/dev/sda2:old","UUID={u}:luks-{u}"]"#))), "{:?}", key(pear, &both, &kf));
    }

    const CET: &str = "CET-1CEST,M3.5.0,M10.5.0/3";
    const PLAIN: &str = r#"{"crypttab": [], "disks": []}"#;

    /// A storage section: vda1 plain (/boot), vda2 a LUKS container open
    /// as `cryptroot` (dm-0), vda3 plain, vdb1 a LUKS container open as
    /// `home_crypt` (dm-1); MOUNTS (target, device) mounted, CRYPTTAB its
    /// entries, ZFS its `zfs.tools.datasets`.
    fn storage(crypttab: &str, mounts: &[(&str, &str)], zfs: &str) -> String {
        let m: Vec<String> = mounts
            .iter()
            .map(|(t, d)| {
                if d.contains('/') || *d == "rpool" {
                    format!(r#"{{"target": "{t}", "source": "{d}", "fstype": "zfs", "device": null}}"#)
                } else {
                    format!(r#"{{"target": "{t}", "source": "/dev/{d}", "fstype": "ext4", "device": "{d}"}}"#)
                }
            })
            .collect();
        format!(
            r#"{{"crypttab": [{crypttab}],
                "disks": [{{"name": "vda", "partitions": [
                    {{"name": "vda1", "content": {{"type": "ext4"}}}},
                    {{"name": "vda2", "content": {{"type": "crypto_LUKS", "uuid": "0d2c6a1e-6f4b-4b8e-9a51-3c2e7d1f0a02"}}}},
                    {{"name": "vda3", "content": {{"type": "ext4"}}}}]}},
                  {{"name": "vdb", "partitions": [{{"name": "vdb1", "content": {{"type": "crypto_LUKS", "uuid": "5e8f2b47-1c3d-4a6e-8b90-7f1a2c3d4e05"}}}}]}}],
                "dm_devices": [
                    {{"name": "dm-0", "slaves": ["vda2"], "content": {{"type": "ext4"}}, "dm": {{"target": "crypt", "dm_name": "cryptroot"}}}},
                    {{"name": "dm-1", "slaves": ["vdb1"], "content": {{"type": "ext4"}}, "dm": {{"target": "crypt", "dm_name": "home_crypt"}}}}],
                "mounts": [{}],
                "zfs": {{"tools": {{"datasets": [{zfs}]}}}}}}"#,
            m.join(", ")
        )
    }

    /// / on cryptroot, /boot plain, nothing in crypttab (Arch's
    /// cryptdevice=).
    fn luks_root() -> String {
        storage("", &[("/", "dm-0"), ("/boot", "vda1")], "")
    }

    #[test]
    fn platforms_linux() {
        use crate::testutil::Tree;
        let tz = crate::tz::tzif_fixture;
        // Debian: XKB in /etc/default/keyboard, initramfs-tools with the
        // stock KEYMAP=n and cryptsetup-initramfs's hook over it, a crypttab
        // entry, the zone by its link.
        let t = Tree::new("kb-debian");
        t.file("/etc/default/keyboard", "XKBMODEL=\"pc105\"\nXKBLAYOUT=\"de\"\nXKBVARIANT=\"nodeadkeys\"\nXKBOPTIONS=\"\"\nBACKSPACE=\"guess\"\n")
            .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nKEYMAP=n\n")
            .file(CRYPT_HOOK.0, CRYPT_HOOK.1)
            .file("/bin/setupcon", "#!/bin/sh\n")
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET))
            .symlink("/etc/localtime", "/usr/share/zoneinfo/Europe/Berlin")
            .file("/etc/timezone", "Europe/Berlin\n")
            .file("/etc/adjtime", "0.0 0 0.0\n0\nUTC\n");
        golden(
            "linux-debian",
            &sys_of(&t),
            None,
            Some("initramfs-tools"),
            &storage(
                r#"{"name": "cryptroot", "key_file": null, "options": ["luks"], "resolves_to": "vda2"}"#,
                &[("/", "dm-0"), ("/boot", "vda1")],
                "",
            ),
        );
        // Arch: vconsole.conf's KEYMAP, mkinitcpio's keymap hook before
        // encrypt, a LUKS container, a relative link; the users' desktops
        // read (KDE's and GNOME's), no adjtime (UTC by default).
        let t = Tree::new("kb-arch");
        let db = gvdb(
            "/org/gnome/desktop/input-sources/sources",
            &a_ss(&[("xkb", "de+nodeadkeys"), ("xkb", "us")]),
            "a(ss)",
        );
        t.file("/etc/vconsole.conf", "KEYMAP=de-latin1-nodeadkeys\nFONT=eurlatgr\n")
            .file("/etc/mkinitcpio.conf", "MODULES=()\nHOOKS=(base udev autodetect microcode modconf kms keyboard keymap consolefont block encrypt filesystems fsck)\n")
            .file("/usr/share/zoneinfo/America/New_York", tz("EST5EDT,M3.2.0,M11.1.0"))
            .symlink("/etc/localtime", "../usr/share/zoneinfo/America/New_York")
            .file("/etc/passwd", "root:x:0:0::/root:/bin/bash\nada:x:1000:1000::/home/ada:/bin/bash\nbob:x:1001:1001::/home/bob:/bin/zsh\nnobody:x:65534:65534::/:/usr/bin/nologin\n")
            .file("/home/ada/.config/kxkbrc", "[Layout]\nLayoutList=de,us\nVariantList=nodeadkeys,\nUse=true\n")
            .file("/home/bob/.config/kxkbrc", "[Layout]\nLayoutList=de,us\nVariantList=nodeadkeys,\nUse=true\n")
            .file("/home/bob/.config/dconf/user", &db);
        golden(
            "linux-arch",
            &sys_of(&t).with_keyboard_desktop(true),
            None,
            Some("mkinitcpio"),
            &luks_root(),
        );
        // Fedora: X11's 00-keyboard.conf and vconsole.conf, dracut, nothing
        // encrypted, a copied /etc/localtime found by its bytes, the clock
        // in local time.
        let t = Tree::new("kb-fedora");
        t.file("/etc/vconsole.conf", "KEYMAP=fr\n")
            .file("/etc/X11/xorg.conf.d/00-keyboard.conf", "Section \"InputClass\"\n        Identifier \"system-keyboard\"\n        MatchIsKeyboard \"on\"\n        Option \"XkbLayout\" \"fr\"\n        Option \"XkbModel\" \"pc105\"\nEndSection\n")
            .file("/usr/share/zoneinfo/zone1970.tab", "#codes\tcoordinates\tTZ\tcomments\nFR,MC\t+4852+00220\tEurope/Paris\nDE,DK,NO,SE,SJ\t+5230+01322\tEurope/Berlin\n")
            .file("/usr/share/zoneinfo/Europe/Paris", tz("CET-1CEST,M3.5.0,M10.5.0/3 "))
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET))
            .file("/etc/localtime", tz(CET))
            .file("/etc/adjtime", "0.0 0 0.0\n0\nLOCAL\n");
        golden("linux-fedora", &sys_of(&t), None, Some("dracut"), PLAIN);
        // Alpine: loadkmap's map, mkinitfs's keymap feature, a link into
        // /etc/zoneinfo, OpenRC's hwclock.
        let t = Tree::new("kb-alpine");
        t.file("/etc/conf.d/loadkmap", "KEYMAP=/etc/keymap/de-latin1.bmap.gz\n")
            .file("/etc/mkinitfs/mkinitfs.conf", "features=\"ata base keymap kms mmc nvme scsi usb virtio cryptsetup ext4\"\n")
            .file("/etc/zoneinfo/Europe/Vienna", tz(CET))
            .symlink("/etc/localtime", "/etc/zoneinfo/Europe/Vienna")
            .file("/etc/conf.d/hwclock", "clock=\"local\"\nclock_hctosys=\"YES\"\n");
        golden("linux-alpine", &sys_of(&t), None, Some("mkinitfs"), &luks_root());
        // GRUB's own prompt (Manjaro's LUKS1 /boot, inside /): US.
        let t = Tree::new("kb-grub");
        t.file("/etc/vconsole.conf", "KEYMAP=uk\n")
            .file("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\n")
            .file("/boot/grub/grub.cfg", "set timeout=5\n");
        golden(
            "linux-grub-crypto",
            &sys_of(&t),
            None,
            Some("mkinitcpio"),
            &storage("", &[("/", "dm-0")], ""),
        );
        // Two prompts in different layouts (open question 34): Arch,
        // German, LUKS / asked by mkinitcpio's encrypt hook without keymap
        // (US), LUKS /home in crypttab asked by the running system (German).
        let t = Tree::new("kb-two-prompts");
        t.file("/etc/vconsole.conf", "KEYMAP=de-latin1\n")
            .file("/etc/mkinitcpio.conf", "HOOKS=(base udev autodetect modconf keyboard block encrypt filesystems fsck)\n");
        golden(
            "linux-two-prompts",
            &sys_of(&t),
            None,
            Some("mkinitcpio"),
            &storage(HOME, &[("/", "dm-0"), ("/boot", "vda1"), ("/home", "dm-1")], ""),
        );
    }

    #[test]
    fn platforms_others() {
        use crate::testutil::Tree;
        let tz = crate::tz::tzif_fixture;
        let t = Tree::new("kb-freebsd");
        t.file("/etc/rc.conf", "hostname=\"bsd\"\nkeymap=\"de.noacc.kbd\"\n")
            .file("/var/db/zoneinfo", "Europe/Berlin\n")
            .file("/etc/localtime", tz(CET))
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET));
        golden(
            "freebsd",
            &sys_of(&t),
            Some(Family::FreeBsd),
            None,
            r#"{"disks": [{"name": "ada0", "partitions": [
                {"name": "ada0p3", "content": {"type": "geli"}, "geli": {"keyed_by": "keyfile"}},
                {"name": "ada0p4", "content": {"type": "geli"}, "geli": {"keyed_by": "passphrase"}}]}]}"#,
        );
        let t = Tree::new("kb-dragonfly");
        t.file("/etc/rc.conf", "keymap=\"german.iso\"\n")
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET))
            .symlink("/etc/localtime", "/usr/share/zoneinfo/Europe/Berlin")
            .file("/etc/wall_cmos_clock", "");
        golden("dragonfly", &sys_of(&t), Some(Family::DragonFly), None, PLAIN);
        let t = Tree::new("kb-netbsd");
        t.file("/etc/wscons.conf", "#encoding sv\nencoding de.nodead\n")
            .file("/usr/share/zoneinfo/Europe/Zurich", tz(CET))
            .symlink("/etc/localtime", "/usr/share/zoneinfo/Europe/Zurich")
            .file("/etc/rc.conf", "rtclocaltime=NO\n");
        golden("netbsd", &sys_of(&t), Some(Family::NetBsd), None, PLAIN);
        let t = Tree::new("kb-openbsd");
        t.file("/etc/kbdtype", "sg\n")
            .file("/usr/share/zoneinfo/Europe/Zurich", tz(CET))
            .symlink("/etc/localtime", "/usr/share/zoneinfo/Europe/Zurich")
            .file("/etc/sysctl.conf", "kern.utc_offset=-60\n");
        golden(
            "openbsd",
            &sys_of(&t),
            Some(Family::OpenBsd),
            None,
            r#"{"disks": [{"name": "sd0", "kind": "disk"}],
                "softraid_volumes": [{"name": "sd1", "kind": "softraid", "duid": "217f006caef0ad87",
                    "softraid": {"level": "CRYPTO", "chunks": ["sd0a"], "key": "passphrase"}}]}"#,
        );
        let t = Tree::new("kb-illumos");
        t.file("/etc/default/init", "TZ=Europe/Berlin\nCMASK=022\n")
            .file("/usr/share/lib/zoneinfo/Europe/Berlin", tz(CET))
            .file("/etc/rtc_config", "zone_info=Europe/Berlin\nzone_lag=-3600\n");
        let sys = Sys::new(
            t.root(),
            Box::new(crate::sys::FakeRunner::default().with(
                "svcprop -p keymap/layout svc:/system/keymap:default",
                "German\n",
            )),
            true,
        );
        golden("illumos", &sys, Some(Family::Illumos), None, PLAIN);
        let t = Tree::new("kb-haiku");
        t.file(
            "/boot/home/config/settings/Time settings",
            b"HMF1\x00\x00\x00\x00CSTR\x00timezone\x00\x0e\x00\x00\x00Europe/Berlin\x00".as_slice(),
        );
        golden("haiku", &sys_of(&t), Some(Family::Haiku), None, PLAIN);
        // Nothing to read: every field null, the zone none.
        let t = Tree::new("kb-empty");
        golden("linux-empty", &sys_of(&t), None, None, PLAIN);
    }
    /// The `boot_prompt` SYS gives for STORAGE.
    fn prompt(sys: &Sys, generator: Option<&str>, storage: &str) -> Value {
        let storage = crate::json::parse(storage).unwrap();
        json(
            sys,
            &Input {
                fam: None,
                generator,
                storage: &storage,
            },
        )
        .get("boot_prompt")
        .cloned()
        .unwrap()
    }

    fn layout(p: &Value) -> Option<&str> {
        p.str_at(&["xkb", "layout"])
    }

    /// Debian, German, with console-setup; initramfs-tools with the default
    /// KEYMAP=n and no package's hook over it (`CRYPT_HOOK`), so the
    /// initramfs asks in US.
    fn debian_de(tag: &str) -> crate::testutil::Tree {
        let t = crate::testutil::Tree::new(tag);
        t.file("/etc/default/keyboard", "XKBLAYOUT=\"de\"\n")
            .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\n")
            .file("/bin/setupcon", "#!/bin/sh\n");
        t
    }

    /// cryptsetup-initramfs's conf-hooks.d file (Debian 12 and 13, Ubuntu
    /// 24.04); the `zfs` one of zfs-initramfs sets the same three.
    const CRYPT_HOOK: (&str, &str) = (
        "/usr/share/initramfs-tools/conf-hooks.d/cryptsetup",
        "# This will setup non-us keyboards in early userspace,\n# necessary for punching in passphrases.\nKEYMAP=y\n\n# force busybox and framebuffer (for plymouth) on initramfs\nBUSYBOX=y\nFRAMEBUFFER=y\n",
    );

    const HOME: &str = r#"{"name": "home_crypt", "key_file": "none", "options": ["luks"], "resolves_to": "vdb1"}"#;
    const ROOT: &str = r#"{"name": "cryptroot", "key_file": null, "options": ["luks"], "resolves_to": "vda2"}"#;

    /// Review of RT10l: a container the running system opens takes the
    /// console's map, not the initramfs's US.
    #[test]
    fn late_containers_take_the_console_map() {
        let t = debian_de("kb-late");
        let sys = sys_of(&t);
        // A plain /, LUKS /home in crypttab: asked after switch-root, in de.
        let st = storage(HOME, &[("/", "vda3"), ("/home", "dm-1")], "");
        let p = prompt(&sys, Some("initramfs-tools"), &st);
        assert_eq!(p.get_str("where"), Some("system"));
        assert_eq!(p.get_bool("us_fallback"), Some(false));
        assert_eq!(layout(&p), Some("de"));
        assert!(p.get_str("why").unwrap().contains("home_crypt"));
        // The same container not open yet (no /home mounted): the same.
        let p = prompt(&sys, Some("initramfs-tools"), &storage(HOME, &[("/", "vda3")], ""));
        assert_eq!(p.get_str("where"), Some("system"));
        // Encrypted / too: two prompts, US then de: no layout given.
        let st = storage(&format!("{ROOT}, {HOME}"), &[("/", "dm-0"), ("/boot", "vda1"), ("/home", "dm-1")], "");
        let p = prompt(&sys, Some("initramfs-tools"), &st);
        assert_eq!(p.get_str("where"), Some("initramfs"));
        assert!(p.get("xkb").is_some_and(Value::is_null));
        assert!(p.get("us_fallback").is_some_and(Value::is_null));
        assert!(p.get_str("why").unwrap().starts_with("two start-up prompts"));
        // With KEYMAP=y both take de: one answer.
        t.file("/etc/initramfs-tools/conf.d/keymap", "KEYMAP=y\n");
        let p = prompt(&sys, Some("initramfs-tools"), &st);
        assert_eq!(p.get_str("where"), Some("initramfs"));
        assert_eq!(layout(&p), Some("de"));
        // crypttab's `initramfs` option: the initramfs's (KEYMAP=y: de).
        let early_home = HOME.replace(r#"["luks"]"#, r#"["luks", "initramfs"]"#);
        let p = prompt(&sys, Some("initramfs-tools"), &storage(&early_home, &[("/", "vda3")], ""));
        assert_eq!(p.get_str("where"), Some("initramfs"));
        // No console map named (not Debian): the kernel's US.
        let t = crate::testutil::Tree::new("kb-late-us");
        let p = prompt(&sys_of(&t), Some("dracut"), &storage(HOME, &[("/", "vda3")], ""));
        assert_eq!(p.get_str("where"), Some("system"));
        assert_eq!(p.get_bool("us_fallback"), Some(true));
        assert_eq!(layout(&p), Some("us"));
    }

    /// Review of QA 29: the running system's prompt has setupcon's map, as
    /// the initramfs's does, not X11's own setting; and neither has a known
    /// layout where KMAP has setupcon load another map.
    #[test]
    fn both_prompts_take_setupcons_map() {
        let t = debian_de("kb-setupcon-late");
        t.file(CRYPT_HOOK.0, CRYPT_HOOK.1).file(
            "/etc/X11/xorg.conf.d/00-keyboard.conf",
            "Section \"InputClass\"\n Option \"XkbLayout\" \"us\"\nEndSection\n",
        );
        let sys = sys_of(&t);
        let st = storage(
            &format!("{ROOT}, {HOME}"),
            &[("/", "dm-0"), ("/boot", "vda1"), ("/home", "dm-1")],
            "",
        );
        let rows = |l: &str| {
            Some(vec![
                row(["luks", "cryptroot", UUID_A, "vda2", "initramfs", l]),
                row(["luks", "home_crypt", UUID_B, "vdb1", "system", l]),
            ])
        };
        assert_eq!(prompts(&sys, Some("initramfs-tools"), &st), rows("de"));
        let p = prompt(&sys, Some("initramfs-tools"), &st);
        assert_eq!(
            (p.get_bool("us_fallback"), layout(&p)),
            (Some(false), Some("de")),
            "{}",
            p.compact()
        );
        // KMAP in /etc/default/keyboard, or in console-setup's file, which
        // setupcon reads first; one that isn't there is ignored.
        let map = "/etc/console-setup/own.kmap.gz";
        let late = storage(HOME, &[("/", "vda3"), ("/home", "dm-1")], "");
        for (keyboard, console_setup) in [
            (format!("XKBLAYOUT=\"de\"\nKMAP=\"{map}\"\n"), String::new()),
            ("XKBLAYOUT=\"de\"\n".to_string(), format!("KMAP={map}\n")),
        ] {
            t.file("/etc/default/keyboard", keyboard)
                .file("/etc/default/console-setup", console_setup);
            assert_eq!(prompts(&sys, Some("initramfs-tools"), &st), rows("de"));
            t.file(map, "");
            assert_eq!(prompts(&sys, Some("initramfs-tools"), &st), rows(""));
            for (st, why) in [
                (
                    luks_root(),
                    "conf-hooks.d/cryptsetup KEYMAP=y, but KMAP names another map, whose layout isn't known (cryptroot)",
                ),
                (
                    late.clone(),
                    "home_crypt: asked after start-up, with the console's map, but KMAP names another map, whose layout isn't known",
                ),
            ] {
                let p = prompt(&sys, Some("initramfs-tools"), &st);
                assert_eq!(
                    (p.get_bool("us_fallback"), layout(&p), p.get_str("why")),
                    (Some(false), None, Some(why))
                );
            }
            std::fs::remove_file(t.p(map)).unwrap();
        }
        // An empty one there turns off console-setup's.
        t.file(map, "")
            .file("/etc/default/console-setup", format!("KMAP={map}\n"))
            .file("/etc/default/keyboard", "XKBLAYOUT=\"de\"\nKMAP=\"\"\n");
        assert_eq!(prompts(&sys, Some("initramfs-tools"), &st), rows("de"));
        // No layout there: US at both, whatever X11's is.
        t.file("/etc/default/keyboard", "XKBMODEL=\"pc105\"\n")
            .file("/etc/default/console-setup", "");
        let p = prompt(&sys, Some("initramfs-tools"), &late);
        assert_eq!(
            (p.get_bool("us_fallback"), layout(&p)),
            (Some(true), Some("us"))
        );
    }

    /// QA 29: KEYMAP as mkinitramfs has it once it has read all its files,
    /// the packages' conf-hooks.d last, and the layout setupcon compiles.
    #[test]
    fn initramfs_tools_keymap_in_mkinitramfs_order() {
        let ask = |t: &crate::testutil::Tree| prompt(&sys_of(t), Some("initramfs-tools"), &luks_root());
        let german = |t: &crate::testutil::Tree, file: &str| {
            let p = ask(t);
            assert_eq!(p.get_bool("us_fallback"), Some(false), "{}", p.compact());
            assert_eq!(layout(&p), Some("de"));
            assert_eq!(p.get_str("why"), Some(format!("{file} KEYMAP=y (cryptroot)").as_str()));
        };
        let us = |t: &crate::testutil::Tree, why: &str| {
            let p = ask(t);
            assert_eq!(p.get_bool("us_fallback"), Some(true), "{}", p.compact());
            assert_eq!(layout(&p), Some("us"));
            assert_eq!(p.get_str("why"), Some(format!("{why} (cryptroot)").as_str()));
        };
        // Debian's stock n, and Ubuntu's file with no KEYMAP line:
        // cryptsetup-initramfs says y after either, and after the user's n.
        for conf in ["MODULES=most\nKEYMAP=n\n", "MODULES=most\n"] {
            let t = debian_de("kb-hook");
            t.file("/etc/initramfs-tools/initramfs.conf", conf);
            us(&t, "initramfs.conf KEYMAP=n");
            t.file(CRYPT_HOOK.0, CRYPT_HOOK.1);
            german(&t, "conf-hooks.d/cryptsetup");
            t.file("/etc/initramfs-tools/conf.d/keymap", "KEYMAP=n\n");
            german(&t, "conf-hooks.d/cryptsetup");
        }
        // ZFS's hook alone, for an encrypted ZFS root.
        let t = debian_de("kb-hook-zfs");
        t.file("/usr/share/initramfs-tools/conf-hooks.d/zfs", CRYPT_HOOK.1);
        let ds = r#"{"name": "rpool", "keylocation": "prompt", "encryptionroot": "rpool"}"#;
        let p = prompt(&sys_of(&t), Some("initramfs-tools"), &storage("", &[("/", "rpool")], ds));
        assert_eq!(layout(&p), Some("de"), "{}", p.compact());
        // A hook that is a directory, or longer than bko-holt reads: as if
        // it weren't there.
        let t = debian_de("kb-hook-odd");
        t.dir("/usr/share/initramfs-tools/conf-hooks.d/a")
            .file("/usr/share/initramfs-tools/conf-hooks.d/b", format!("{}KEYMAP=y\n", "#\n".repeat(40_000)));
        us(&t, "initramfs.conf KEYMAP=n");
        // conf.d: /usr/share's after initramfs.conf, unless /etc's has one
        // of its name; then /etc's.
        let t = debian_de("kb-confd");
        t.file("/etc/initramfs-tools/initramfs.conf", "KEYMAP=n\n")
            .file("/usr/share/initramfs-tools/conf.d/keymap", "KEYMAP=y\n");
        german(&t, "conf.d/keymap");
        t.file("/etc/initramfs-tools/conf.d/keymap", "# none\n");
        us(&t, "initramfs.conf KEYMAP=n");
        t.file("/etc/initramfs-tools/conf.d/local", "KEYMAP=y\n");
        german(&t, "conf.d/local");
        // Names mkinitramfs passes over.
        let t = debian_de("kb-confd-names");
        for f in ["keymap.dpkg-old", "keymap~", ".keymap"] {
            t.file(&format!("/etc/initramfs-tools/conf.d/{f}"), "KEYMAP=y\n");
        }
        us(&t, "initramfs.conf KEYMAP=n");
        // initramfs-tools' own hook takes y or Y, nothing else.
        let t = debian_de("kb-yes");
        t.file("/etc/initramfs-tools/initramfs.conf", "KEYMAP=yes\n");
        us(&t, "initramfs.conf KEYMAP=yes");
        // The map is setupcon's, from /etc/default/keyboard: not X11's own
        // setting, and none without console-setup or a layout there.
        let t = debian_de("kb-setupcon");
        t.file(CRYPT_HOOK.0, CRYPT_HOOK.1)
            .file("/etc/X11/xorg.conf.d/00-keyboard.conf", "Section \"InputClass\"\n Option \"XkbLayout\" \"us\"\nEndSection\n");
        german(&t, "conf-hooks.d/cryptsetup");
        std::fs::remove_file(t.p("/bin/setupcon")).unwrap();
        us(&t, "conf-hooks.d/cryptsetup KEYMAP=y, but console-setup isn't installed");
        t.file("/bin/setupcon", "").file("/etc/default/keyboard", "XKBMODEL=\"pc105\"\n");
        us(&t, "conf-hooks.d/cryptsetup KEYMAP=y, but /etc/default/keyboard names no layout");
    }

    /// The `prompts` SYS gives for STORAGE: (kind, name, uuid, device,
    /// where, layout) each.
    fn prompts(sys: &Sys, generator: Option<&str>, storage: &str) -> Option<Vec<[Option<String>; 6]>> {
        let storage = crate::json::parse(storage).unwrap();
        let kb = json(sys, &Input { fam: None, generator, storage: &storage });
        let v = kb.get("prompts")?.as_array()?.clone();
        let s = |e: &Value, k: &[&str]| e.str_at(k).map(str::to_string);
        Some(
            v.iter()
                .map(|e| {
                    [
                        s(e, &["kind"]),
                        s(e, &["name"]),
                        s(e, &["uuid"]),
                        s(e, &["device"]),
                        s(e, &["where"]),
                        s(e, &["xkb", "layout"]),
                    ]
                })
                .collect(),
        )
    }

    fn row(v: [&str; 6]) -> [Option<String>; 6] {
        v.map(|x| (!x.is_empty()).then(|| x.to_string()))
    }

    const UUID_A: &str = "0d2c6a1e-6f4b-4b8e-9a51-3c2e7d1f0a02";
    const UUID_B: &str = "5e8f2b47-1c3d-4a6e-8b90-7f1a2c3d4e05";

    /// Open question 34: each container at each prompt, with its layout.
    #[test]
    fn prompts_say_which_takes_which() {
        let t = debian_de("kb-prompts");
        let sys = sys_of(&t);
        // LUKS / (US: KEYMAP=n), LUKS /home in crypttab (German).
        let st = storage(&format!("{ROOT}, {HOME}"), &[("/", "dm-0"), ("/boot", "vda1"), ("/home", "dm-1")], "");
        assert_eq!(
            prompts(&sys, Some("initramfs-tools"), &st),
            Some(vec![
                row(["luks", "cryptroot", UUID_A, "vda2", "initramfs", "us"]),
                row(["luks", "home_crypt", UUID_B, "vdb1", "system", "de"]),
            ])
        );
        // /home's container not open: crypttab's name, its device by
        // resolves_to and that device's UUID; or crypttab's UUID=.
        let st = storage(&format!("{ROOT}, {HOME}"), &[("/", "dm-0"), ("/boot", "vda1")], "")
            .replace(r#""dm_name": "home_crypt""#, r#""dm_name": "other""#);
        assert_eq!(
            prompts(&sys, Some("initramfs-tools"), &st).unwrap()[1],
            row(["luks", "home_crypt", UUID_B, "vdb1", "system", "de"])
        );
        let by_uuid = r#"{"name": "data", "device": "UUID=11111111-2222-4333-8444-555555555555", "key_file": null, "options": ["luks"]}"#;
        assert_eq!(
            prompts(&sys, Some("initramfs-tools"), &storage(by_uuid, &[("/", "vda3")], "")),
            Some(vec![row(["luks", "data", "11111111-2222-4333-8444-555555555555", "", "system", "de"])])
        );
        // Nothing asked: an empty list; no / in the dump: null.
        assert_eq!(prompts(&sys, Some("initramfs-tools"), &storage("", &[("/", "vda3")], "")), Some(Vec::new()));
        assert_eq!(prompts(&sys, Some("initramfs-tools"), r#"{"crypttab": [{"name": "x"}]}"#), None);
        // ZFS: the encryption roots; Ubuntu's keystore by its dm name.
        let ds = r#"{"name": "rpool", "keylocation": "prompt", "encryptionroot": "rpool"},
                    {"name": "rpool/ROOT/debian", "keylocation": "none", "encryptionroot": "rpool"},
                    {"name": "tank/secret", "keylocation": "prompt", "encryptionroot": "tank/secret"}"#;
        assert_eq!(
            prompts(&sys, Some("initramfs-tools"), &storage("", &[("/", "rpool/ROOT/debian")], ds)),
            Some(vec![
                row(["zfs", "rpool", "", "", "initramfs", "us"]),
                row(["zfs", "tank/secret", "", "", "system", "de"]),
            ])
        );
        let ds = r#"{"name": "rpool", "keylocation": "file:///run/keystore/rpool/system.key", "encryptionroot": "rpool"}"#;
        assert_eq!(
            prompts(&sys, Some("initramfs-tools"), &storage("", &[("/", "rpool")], ds)),
            Some(vec![row(["luks", "keystore-rpool", "", "", "initramfs", "us"])])
        );
        // GRUB opens / (no /boot of its own) and the initramfs asks again:
        // twice, each in its own layout.
        let t = crate::testutil::Tree::new("kb-prompts-grub");
        t.file("/etc/vconsole.conf", "KEYMAP=de-latin1\n")
            .file("/etc/mkinitcpio.conf", "HOOKS=(base udev keymap encrypt)\n")
            .file("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\n");
        assert_eq!(
            prompts(&sys_of(&t), Some("mkinitcpio"), &storage("", &[("/", "dm-0")], "")),
            Some(vec![
                row(["luks", "cryptroot", UUID_A, "vda2", "grub", "us"]),
                row(["luks", "cryptroot", UUID_A, "vda2", "initramfs", "de"]),
            ])
        );
        // A name that isn't one word is null, never copied raw.
        let odd = HOME.replace("home_crypt", "home crypt").replace(r#""resolves_to": "vdb1""#, r#""resolves_to": "x y""#);
        assert_eq!(
            prompts(&sys, Some("initramfs-tools"), &storage(&odd, &[("/", "vda3")], "")),
            Some(vec![row(["luks", "", "", "", "system", "de"])])
        );
    }

    /// The BSDs: each GELI provider a passphrase unlocks, each softraid
    /// volume; more than 32 entries, or more than the section holds: null.
    #[test]
    fn bsd_prompts_list_and_cap() {
        let t = crate::testutil::Tree::new("kb-bsd-list");
        let sys = sys_of(&t);
        let list = |fam, st: &str| {
            let st = crate::json::parse(st).unwrap();
            let kb = json(&sys, &Input { fam: Some(fam), generator: None, storage: &st });
            (kb.arr_at(&["prompts"]).to_vec(), kb.arr_at(&["notes"]).to_vec())
        };
        let parts: Vec<String> = (0..40)
            .map(|i| format!(r#"{{"name": "ada0p{i}", "content": {{"type": "geli"}}, "geli": {{"keyed_by": "both"}}}}"#))
            .collect();
        let st = crate::json::parse(&format!(r#"{{"disks": [{{"partitions": [{}]}}]}}"#, parts.join(", "))).unwrap();
        let kb = json(&sys, &Input { fam: Some(Family::FreeBsd), generator: None, storage: &st });
        assert!(kb.get("prompts").is_some_and(Value::is_null), "{}", kb.compact());
        assert!(kb.arr_at(&["notes"]).iter().any(|n| n.as_str() == Some("more than 32 start-up prompts: prompts is null")));
        let (v, _) = list(Family::FreeBsd, &format!(r#"{{"disks": [{{"partitions": [{}]}}]}}"#, parts[..32].join(", ")));
        assert_eq!(v.len(), PROMPTS_MAX);
        assert_eq!(v[0].get_str("device"), Some("ada0p0"));
        let (v, _) = list(
            Family::OpenBsd,
            r#"{"softraid_volumes": [{"name": "sd2", "softraid": {"level": "CRYPTO", "key": "keydisk"}},
                                     {"name": "sd3", "duid": "0123456789abcdef", "softraid": {"level": "RAID1C", "key": "passphrase", "chunks": ["sd0d", "sd1d"]}}]}"#,
        );
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].get_str("name"), v[0].get_str("device"), v[0].get_str("where")), (Some("sd3"), Some("sd0d"), Some("boot")));
        let (v, _) = list(Family::Illumos, PLAIN);
        assert!(v.is_empty());
        // The most: 32 entries of 64-byte names beside the most desktop
        // lists still fit the stick's section.
        let t = crate::testutil::Tree::new("kb-bsd-most");
        let many: Vec<String> = (0..40).map(|i| format!("l{i}")).collect();
        let mut pw = String::new();
        for i in 0..30 {
            pw.push_str(&format!("u{i}:x:{}:100::/home/u{i}:/bin/sh\n", 2000 + i));
            t.file(
                &format!("/home/u{i}/.config/kxkbrc"),
                format!("[Layout]\nLayoutList={},{}\n", "x".repeat(30 + i), many.join(",")),
            );
        }
        t.file("/etc/passwd", &pw);
        let long = |i: usize| format!("{i:02}{}", "p".repeat(62));
        let parts: Vec<String> = (0..32)
            .map(|i| format!(r#"{{"name": "{}", "content": {{"type": "geli"}}}}"#, long(i)))
            .collect();
        let st = crate::json::parse(&format!(r#"{{"disks": [{{"partitions": [{}]}}]}}"#, parts.join(", "))).unwrap();
        let kb_sys = sys_of(&t).with_keyboard_desktop(true);
        let doc = json(&kb_sys, &Input { fam: Some(Family::FreeBsd), generator: None, storage: &st });
        assert_eq!(doc.arr_at(&["prompts"]).len(), PROMPTS_MAX);
        assert!(doc.compact().len() < crate::stick::SECTION_MAX, "{}", doc.compact().len());
        // The worst: 32 volumes whose name, DUID and chunk are 64 bytes
        // JSON escapes to 128 each.  Too big for the section: prompts is
        // null, never the section dropped.
        let bad = "\\\\".repeat(64);
        let vols: Vec<String> = (0..32)
            .map(|_| format!(r#"{{"name": "{bad}", "duid": "{bad}", "softraid": {{"level": "CRYPTO", "key": "passphrase", "chunks": ["{bad}"]}}}}"#))
            .collect();
        let st = crate::json::parse(&format!(r#"{{"softraid_volumes": [{}]}}"#, vols.join(", "))).unwrap();
        let doc = json(&kb_sys, &Input { fam: Some(Family::OpenBsd), generator: None, storage: &st });
        assert!(doc.get("prompts").is_some_and(Value::is_null), "{}", doc.compact().len());
        assert!(doc.arr_at(&["notes"]).iter().any(|n| n.as_str() == Some("the start-up prompts don't fit the section: prompts is null")));
        assert!(doc.compact().len() <= crate::stick::SECTION_MAX, "{}", doc.compact().len());
        assert_eq!(doc.str_at(&["boot_prompt", "where"]), Some("boot"));
    }

    /// Review of open question 34: a key for the initramfs drops its
    /// prompt; GELI's `where` by GELIBOOT; OpenBSD's boot asks only for /'s
    /// volume.
    #[test]
    fn prompts_review_fixes() {
        // Arch, GRUB opens / (cryptodisk), the encrypt hook with German;
        // the initramfs has a key: GRUB's prompt only.
        let arch = |extra: &[(&str, &str)]| {
            let t = crate::testutil::Tree::new("kb-prompts-keyed");
            t.file("/etc/vconsole.conf", "KEYMAP=de-latin1\n")
                .file("/etc/mkinitcpio.conf", "HOOKS=(base udev keymap encrypt)\n")
                .file("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\n");
            for (f, c) in extra {
                t.file(f, *c);
            }
            prompts(&sys_of(&t), Some("mkinitcpio"), &storage("", &[("/", "dm-0")], ""))
        };
        let grub_only = Some(vec![row(["luks", "cryptroot", UUID_A, "vda2", "grub", "us"])]);
        assert_eq!(arch(&[("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\nGRUB_CMDLINE_LINUX=\"cryptdevice=UUID=x:cryptroot cryptkey=rootfs:/crypto_keyfile.bin\"\n")]), grub_only);
        assert_eq!(
            arch(&[("/etc/mkinitcpio.conf", "FILES=(/crypto_keyfile.bin)\nHOOKS=(base udev keymap encrypt)\n")]),
            grub_only
        );
        assert_eq!(arch(&[("/etc/kernel/cmdline", "root=/dev/mapper/cryptroot rd.luks.key=/crypto_keyfile.bin\n")]), grub_only);
        // A commented FILES, or another file: asked again.
        assert_eq!(arch(&[("/etc/mkinitcpio.conf", "#FILES=(/crypto_keyfile.bin)\nFILES=(/etc/x)\nHOOKS=(base udev keymap encrypt)\n")]).map(|v| v.len()), Some(2));
        // crypttab names it with no key file: asked, whatever the cmdline.
        let t = crate::testutil::Tree::new("kb-prompts-keyed-ct");
        t.file("/etc/default/grub", "GRUB_CMDLINE_LINUX=\"cryptkey=rootfs:/k\"\n");
        let ct = r#"{"name": "cryptroot", "key_file": null, "options": ["luks"], "resolves_to": "vda2"}"#;
        assert_eq!(prompts(&sys_of(&t), Some("mkinitcpio"), &storage(ct, &[("/", "dm-0")], "")).map(|v| v.len()), Some(1));

        let t = crate::testutil::Tree::new("kb-prompts-bsd");
        let sys = sys_of(&t);
        let list = |fam, st: &str| {
            let st = crate::json::parse(st).unwrap();
            json(&sys, &Input { fam: Some(fam), generator: None, storage: &st })
        };
        let wheres = |kb: &Value| -> Vec<(String, String)> {
            kb.arr_at(&["prompts"])
                .iter()
                .map(|e| (e.get_str("name").unwrap_or("").to_string(), e.get_str("where").unwrap_or("").to_string()))
                .collect()
        };
        let p = |n: &str, f: &str| format!(r#"{{"name": "{n}", "content": {{"type": "geli"}}, "geli": {{"keyed_by": "passphrase"{f}}}}}"#);
        let kb = list(
            Family::FreeBsd,
            &format!(
                r#"{{"disks": [{{"partitions": [{}, {}, {}]}}]}}"#,
                p("ada0p3", r#", "flags": ["BOOT", "GELIBOOT"]"#),
                p("ada0p4", r#", "flags": ["BOOT"]"#),
                p("ada0p5", "")
            ),
        );
        assert_eq!(
            wheres(&kb),
            vec![("ada0p3".into(), "loader".into()), ("ada0p4".into(), "system".into()), ("ada0p5".into(), "loader".into())]
        );
        assert!(kb.arr_at(&["prompts"]).iter().all(|e| e.str_at(&["xkb", "layout"]) == Some("us")));
        // OpenBSD: / on sd1a; sd2 is attached later, by hand.
        let vols = r#""softraid_volumes": [{"name": "sd1", "duid": "1111111111111111", "softraid": {"level": "CRYPTO", "key": "passphrase", "chunks": ["sd0a"]}},
                                            {"name": "sd2", "duid": "2222222222222222", "softraid": {"level": "CRYPTO", "key": "passphrase", "chunks": ["sd0d"]}}]"#;
        let kb = list(Family::OpenBsd, &format!(r#"{{"mounts": [{{"target": "/", "device": "sd1a"}}], {vols}}}"#));
        assert_eq!(wheres(&kb), vec![("sd1".into(), "boot".into())]);
        // / not on one: boot asks nothing.
        let kb = list(Family::OpenBsd, &format!(r#"{{"mounts": [{{"target": "/", "device": "sd0a"}}], {vols}}}"#));
        assert!(wheres(&kb).is_empty());
        assert_eq!(kb.str_at(&["boot_prompt", "where"]), Some("none"));
        // No / in the dump: each, as before.
        let kb = list(Family::OpenBsd, &format!("{{{vols}}}"));
        assert_eq!(wheres(&kb).len(), 2);
    }

    /// Review of RT10l: what asks nothing isn't a prompt.
    #[test]
    fn entries_that_ask_nothing() {
        let t = debian_de("kb-quiet");
        let sys = sys_of(&t);
        let plain = |ct: &str| storage(ct, &[("/", "vda3")], "");
        for ct in [
            // Random-key swap (Ubuntu's cryptswap).
            r#"{"name": "cryptswap", "key_file": "/dev/urandom", "options": ["swap", "initramfs"]}"#,
            // A key file.
            r#"{"name": "data", "key_file": "/etc/keys/data.key", "options": ["luks"]}"#,
            // Not at start-up.
            r#"{"name": "backup", "key_file": null, "options": ["luks", "noauto"]}"#,
        ] {
            let p = prompt(&sys, Some("initramfs-tools"), &plain(ct));
            assert_eq!(p.get_str("where"), Some("none"), "{ct}");
        }
        // A LUKS container no one opens at start-up (vdb1 with nothing in
        // crypttab and nothing mounted from it).
        let p = prompt(&sys, Some("initramfs-tools"), &plain(""));
        assert_eq!(p.get_str("where"), Some("none"));
        // Without a / in the dump: as before, any entry is the initramfs's.
        let p = prompt(&sys, Some("initramfs-tools"), r#"{"crypttab": [{"name": "x"}]}"#);
        assert_eq!(p.get_str("where"), Some("initramfs"));
    }

    /// The containers under / that crypttab doesn't name (Arch's
    /// cryptdevice=), and ZFS keys.
    #[test]
    fn root_containers_and_zfs_keys() {
        let t = crate::testutil::Tree::new("kb-zfs");
        t.file("/etc/vconsole.conf", "KEYMAP=de-latin1\n")
            .file("/etc/mkinitcpio.conf", "HOOKS=(base udev keyboard keymap block encrypt filesystems)\n");
        let sys = sys_of(&t);
        let p = prompt(&sys, Some("mkinitcpio"), &luks_root());
        assert_eq!(p.get_str("where"), Some("initramfs"));
        assert!(p.get_str("why").unwrap().contains("cryptroot"));
        // Ubuntu's keystore: the root's key in /run/keystore.
        let ds = r#"{"name": "rpool", "keylocation": "file:///run/keystore/rpool/system.key", "encryptionroot": "rpool"},
                    {"name": "rpool/ROOT/ubuntu", "keylocation": "none", "encryptionroot": "rpool"}"#;
        let p = prompt(&sys, Some("dracut"), &storage("", &[("/", "rpool/ROOT/ubuntu")], ds));
        assert_eq!(p.get_str("where"), Some("initramfs"));
        assert!(p.get_str("why").unwrap().contains("keystore of rpool"));
        // A root key read at a prompt: the initramfs's; another pool's:
        // the running system's, in the same map here (one answer).
        let ds = r#"{"name": "rpool", "keylocation": "prompt", "encryptionroot": "rpool"},
                    {"name": "rpool/ROOT/arch", "keylocation": "none", "encryptionroot": "rpool"},
                    {"name": "tank/secret", "keylocation": "prompt", "encryptionroot": "tank/secret"}"#;
        let p = prompt(&sys, Some("mkinitcpio"), &storage("", &[("/", "rpool/ROOT/arch")], ds));
        assert_eq!(p.get_str("where"), Some("initramfs"));
        assert_eq!(layout(&p), Some("de"));
        assert!(p.get_str("why").unwrap().contains("ZFS tank/secret"));
        // A key file on a plain disk: nothing asked.
        let ds = r#"{"name": "rpool", "keylocation": "file:///etc/zfs/rpool.key", "encryptionroot": "rpool"}"#;
        let p = prompt(&sys, Some("mkinitcpio"), &storage("", &[("/", "rpool")], ds));
        assert_eq!(p.get_str("where"), Some("none"));
    }

    /// Review of RT10l: GRUB asks only when /boot is in a container, and
    /// its keymap works only with at_keyboard.
    #[test]
    fn grub_prompt_needs_an_encrypted_boot() {
        let t = crate::testutil::Tree::new("kb-grub2");
        t.file("/etc/vconsole.conf", "KEYMAP=de-latin1\n")
            .file("/etc/mkinitcpio.conf", "HOOKS=(base udev keymap encrypt)\n")
            .file("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\n")
            .file("/boot/grub/grub.cfg", "insmod keylayouts\nkeymap /boot/grub/layouts/de.gkb\n");
        let sys = sys_of(&t);
        // A plain /boot: the setting left on, the initramfs asks.
        let p = prompt(&sys, Some("mkinitcpio"), &luks_root());
        assert_eq!(p.get_str("where"), Some("initramfs"));
        assert_eq!(layout(&p), Some("de"));
        // /boot inside /: GRUB asks; a keymap without at_keyboard is US.
        let inside = storage("", &[("/", "dm-0")], "");
        let p = prompt(&sys, Some("mkinitcpio"), &inside);
        assert_eq!(p.get_str("where"), Some("grub"));
        assert_eq!(p.get_bool("us_fallback"), Some(true));
        assert_eq!(layout(&p), Some("us"));
        // With at_keyboard: the .gkb's name, without its extension.
        t.file(
            "/boot/grub/grub.cfg",
            "insmod at_keyboard\nterminal_input at_keyboard\nkeymap /boot/grub/layouts/de.gkb\n",
        );
        let p = prompt(&sys, Some("mkinitcpio"), &inside);
        assert_eq!(p.get_str("native"), Some("de"));
        assert_eq!(layout(&p), Some("de"));
    }

    /// Review of RT10l: the configured kernel command line, not
    /// /proc/cmdline; `why` holds no raw line.
    #[test]
    fn cmdline_from_the_boot_entries_and_short_why() {
        let t = crate::testutil::Tree::new("kb-cmdline");
        t.file("/proc/cmdline", "root=/dev/vda2 vconsole.keymap=fr\n")
            .file("/etc/vconsole.conf", "KEYMAP=de-latin1\n");
        let sys = sys_of(&t);
        let c = |sys: &Sys| linux_console(sys).cmdline;
        assert_eq!(c(&sys), None);
        t.file("/etc/kernel/cmdline", "root=UUID=x rd.vconsole.keymap=uk quiet\n");
        assert_eq!(c(&sys).as_deref(), Some("uk"));
        t.file("/boot/loader/entries/arch.conf", "title Arch\noptions root=UUID=x vconsole.keymap=uk\n");
        assert_eq!(c(&sys).as_deref(), Some("uk"));
        // Entries that disagree: none named.
        t.file("/etc/default/grub", "GRUB_CMDLINE_LINUX=\"vconsole.keymap=pl\"\n");
        assert_eq!(c(&sys), None);
        // A long KEYMAP= value isn't copied into `why`.
        let t = crate::testutil::Tree::new("kb-why");
        t.file("/etc/initramfs-tools/initramfs.conf", format!("KEYMAP={}\n", "x".repeat(5000)));
        let p = prompt(&sys_of(&t), Some("initramfs-tools"), &luks_root());
        assert!(p.get_str("why").unwrap().len() < 200);
        assert!(p.get_str("why").unwrap().contains("KEYMAP=?"));
        assert!(prompt(&sys_of(&t), Some("b".repeat(500).as_str()), &luks_root()).get_str("builder") == Some("?"));
    }

    /// Review of RT10l: the BSDs' prompts only where a passphrase is asked.
    #[test]
    fn bsd_prompts() {
        let t = crate::testutil::Tree::new("kb-bsd");
        let sys = sys_of(&t);
        let p = |fam, st: &str| {
            let st = crate::json::parse(st).unwrap();
            json(&sys, &Input { fam: Some(fam), generator: None, storage: &st })
                .str_at(&["boot_prompt", "where"])
                .map(str::to_string)
        };
        let geli = |k: &str| {
            format!(r#"{{"disks": [{{"partitions": [{{"content": {{"type": "geli"}}, "geli": {{"keyed_by": "{k}"}}}}]}}]}}"#)
        };
        assert_eq!(p(Family::FreeBsd, &geli("passphrase")).as_deref(), Some("loader"));
        assert_eq!(p(Family::FreeBsd, &geli("both")).as_deref(), Some("loader"));
        assert_eq!(p(Family::FreeBsd, &geli("keyfile")).as_deref(), Some("none"));
        let sr = |level: &str, key: &str| {
            format!(r#"{{"disks": [{{"softraid": {{"level": "{level}", "key": "{key}"}}}}]}}"#)
        };
        assert_eq!(p(Family::OpenBsd, &sr("CRYPTO", "passphrase")).as_deref(), Some("boot"));
        assert_eq!(p(Family::OpenBsd, &sr("RAID1C", "passphrase")).as_deref(), Some("boot"));
        assert_eq!(p(Family::OpenBsd, &sr("CRYPTO", "keydisk")).as_deref(), Some("none"));
        assert_eq!(p(Family::OpenBsd, &sr("1", "")).as_deref(), Some("none"));
    }

    /// Review of RT10l: the users' files read without following their
    /// links or waiting on a FIFO; the lists capped; null with no homes;
    /// illumos's users from uid 100.
    #[test]
    fn desktop_reads_are_bounded() {
        let t = crate::testutil::Tree::new("kb-desk");
        t.file("/etc/passwd", "ada:x:1000:1000::/home/ada:/bin/sh\nbob:x:1001:1001::/home/bob:/bin/sh\n")
            .file("/root/secret", "[Layout]\nLayoutList=fr\n")
            .symlink("/home/ada/.config/kxkbrc", "/root/secret")
            .dir("/home/bob/.config/sway");
        let fifo = t.root().join("home/bob/.config/sway/config");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let sys = sys_of(&t).with_keyboard_desktop(true);
        // Neither read: an empty list, and no hang.
        let (d, cut) = desktop(&sys, None);
        assert_eq!(d.as_array().map(Vec::len), Some(0));
        assert!(!cut);
        // Many layouts in many files: capped.
        let many: Vec<String> = (0..40).map(|i| format!("l{i}")).collect();
        let mut pw = String::new();
        for i in 0..30 {
            pw.push_str(&format!("u{i}:x:{}:100::/home/u{i}:/bin/sh\n", 2000 + i));
            t.file(
                &format!("/home/u{i}/.config/kxkbrc"),
                format!("[Layout]\nLayoutList={},{}\n", "x".repeat(i + 1), many.join(",")),
            );
        }
        t.file("/etc/passwd", &pw);
        let (d, cut) = desktop(&sys, None);
        assert!(cut);
        let d = d.as_array().unwrap();
        assert_eq!(d.len(), DESKTOP_MAX);
        assert!(d.iter().all(|x| x.arr_at(&["layouts"]).len() == LAYOUTS_MAX));
        let doc = json(&sys, &Input { fam: None, generator: None, storage: &crate::json::parse(PLAIN).unwrap() });
        assert!(doc.compact().len() < crate::stick::SECTION_MAX);
        assert!(doc.arr_at(&["notes"]).iter().any(|n| n.as_str().unwrap().contains("cut to")));
        // No home to read: null.
        let t = crate::testutil::Tree::new("kb-desk-none");
        t.file("/etc/passwd", "ada:x:1000:1000::/home/ada:/bin/sh\n");
        assert!(desktop(&sys_of(&t), None).0.is_null());
        // illumos: uid 100 and up.
        t.file("/etc/passwd", "ada:x:101:10::/export/home/ada:/bin/sh\n")
            .file("/export/home/ada/.config/kxkbrc", "[Layout]\nLayoutList=de\n");
        assert_eq!(desktop(&sys_of(&t), Some(Family::Illumos)).0.as_array().map(Vec::len), Some(1));
        assert!(desktop(&sys_of(&t), None).0.is_null());
    }
    /// The places on recorded guests' storage (holt/tests/corpus): a
    /// LUKS root, md under LUKS with a plain md /boot, Ubuntu's ZFS
    /// keystore beside a random-key swap, a root unlocked by a key file.
    #[test]
    fn corpus_storage_placed() {
        let asks = |guest: &str| {
            let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/corpus")
                .join(guest)
                .join("src.json");
            let v = crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
            let a = linux_asks(v.get("storage").unwrap(), false);
            let l = |v: &[Ask]| v.iter().map(|x| x.label.clone()).collect::<Vec<_>>();
            (l(&a.early), l(&a.late), a.boot_encrypted, a.no_root)
        };
        let a = |early: &[&str], boot_encrypted: bool| {
            (early.iter().map(|s| (*s).to_string()).collect::<Vec<_>>(), Vec::<String>::new(), boot_encrypted, false)
        };
        assert_eq!(asks("ubuntu24-luks"), a(&["dm_crypt-0"], false));
        assert_eq!(asks("debian13-stack"), a(&["md1_crypt"], false));
        assert_eq!(asks("bs1-ubuntu2610-zfsenc"), a(&["the keystore of rpool"], false));
        assert_eq!(asks("chimera-uefi"), a(&[], false));
        // / encrypted with no /boot of its own: GRUB's, with cryptodisk.
        assert_eq!(asks("debian13-hostile"), a(&[], true));
        assert_eq!(asks("debian13"), a(&[], false));
    }
}
