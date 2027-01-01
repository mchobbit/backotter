//! The machine's keyboard layout, in the dump's `keyboard` section: for the
//! rescue stick to offer before it asks for the repository password, and to
//! say in which layout the start-up prompt takes a disk passphrase
//! (docs/design/holt-json.md, `keyboard`; rescue-screens.md, "What the
//! screens need from bko-holt", item 6).  Also two facts of `boot.initramfs`:
//! the key files an initramfs opens containers with though crypttab doesn't
//! name them (`encrypt_hook_key`, `dracut_key`).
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
//! - `console`: what the console loads at boot: the file that says so
//!   (`source`), the keymap's name in the platform's own words (`native`:
//!   Linux's kbd keymap, FreeBSD's vt or `DragonFly`'s syscons keymap,
//!   wscons's encoding, illumos's layout), and the keymap Linux's boot
//!   entries put on the kernel command line (`cmdline`; null when they
//!   disagree).
//! - `boot_prompt`: where an encrypted system's passphrase is typed at
//!   start-up (`where`: `initramfs`, `grub`, `loader`, `boot`, `none`, or
//!   `system`, the running system after switch-root), which `builder` made
//!   that prompt, the `native` keymap it loads, `us_fallback` when it loads
//!   none (null: not known), `why` in words, and its layout in XKB's names
//!   when known (`xkb`; US for `us_fallback`).  Two prompts in different
//!   layouts give none here: `prompts` says which takes which.  Plymouth isn't
//!   told apart from its initramfs, whose keymap it takes.
//! - `prompts`: each container whose passphrase is asked at start-up, at each
//!   prompt that asks it: `kind` (the plan's key kind: `luks`, `zfs`, `geli`,
//!   `softraid`), `name`, `uuid` and `device` (see `Ask`), `where` and `xkb` as
//!   in `boot_prompt`.  In order: GRUB's, the initramfs's, the running
//!   system's.  A container GRUB opens is in it twice when the initramfs asks
//!   again, having no key for it.  Empty: nothing is asked.  Null: not known,
//!   as the dump names no /, or the list is longer than 32 or too big for the
//!   section.  It names nothing `storage` doesn't.
//! - `xkb`: the system's X11 default (the X server's configuration, Debian's
//!   /etc/default/keyboard, vconsole.conf's or sysconfig's XKB settings).
//! - `desktop`: the users' own layouts (KDE's kxkbrc, GNOME's dconf, Xfce's
//!   xfconf, sway, Hyprland, COSMIC): lists of `{source, layouts}`, each once,
//!   with no user name or path, at most 16 lists of 8.  Null without dump's
//!   `--keyboard-desktop`, or with no user's home to read.
//! - `at_setup`: always null here: the backup tool puts the layout in which the
//!   repository password was typed at set-up.
//! - `canonical`: the layout in XKB's names, `from` `xkb`, else from the
//!   `console`'s keymap (`to_xkb`); null when neither says.
//!
//! `boot_prompt`, its `where` and `why`, and `notes` are always there; anything
//! else may be null.  The section reads files only, and illumos's `svcprop`;
//! `dracut_key` also has cryptsetup try the key file.  Haiku's `Key_map` is
//! binary, and not read.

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
/// The most layouts kept of one desktop list, and the most lists kept: the
/// section stays well under the stick's 16 KiB (`stick::SECTION_MAX`)
/// whatever the users write.
const LAYOUTS_MAX: usize = 8;
const DESKTOP_MAX: usize = 16;

/// What the section needs besides the files: the family (None: Linux), the
/// dump's initramfs builder (`boot.initramfs.generator`) and its `storage`,
/// which says whether a passphrase is asked at start-up.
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
/// `GRUB_CMDLINE_LINUX_DEFAULT` (over all their lines, `assigned_in_turn`), and
/// the `options` of the Boot Loader Specification's entries.  Not /proc/cmdline:
/// that is the running kernel's, a one-off boot's or, in a stick's chroot, the
/// stick's.
fn boot_cmdlines(sys: &Sys) -> Vec<String> {
    // autorewritten
    /// The most entries read of one directory.
    const ENTRIES_MAX: usize = 64;
    let mut lines: Vec<String> = small(sys, "/etc/kernel/cmdline").into_iter().collect();
    let grub = grub_defaults(sys);
    let cmdlines = assigned_in_turn(&grub, ["GRUB_CMDLINE_LINUX", "GRUB_CMDLINE_LINUX_DEFAULT"]);
    lines.extend(cmdlines.into_iter().flatten());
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

/// The text of FILE and then of its drop-ins, the files of DIRS whose names end
/// in EXT, for settings whose last one wins.
fn with_dropins(sys: &Sys, file: &str, dirs: &[&str], ext: &str) -> String {
    let dropins = dirs.iter().flat_map(|dir| files_ending(sys, dir, ext));
    let texts = std::iter::once(file.to_string())
        .chain(dropins)
        .map(|f| small(sys, &f).unwrap_or_default());
    texts.collect::<Vec<_>>().join("\n")
}

/// The value of the last `KEY=` in T (shell words joined).
fn last_assign(t: &str, key: &str) -> Option<String> {
    // The parser gives only the last one of each key.
    let mut assignments = crate::boot::parse_shell_assignments(t).into_iter();
    assignments.find(|(k, _)| k == key).map(|(_, v)| v)
}

/// The values of KEYS once a shell has read T line by line: `KEY+=` adds, and
/// `$KEY` and `${KEY}` are any of KEYS' values at that line.  None: never set.
/// No shell runs: whatever else one would expand stays as written.
fn assigned_in_turn<const N: usize>(t: &str, keys: [&str; N]) -> [Option<String>; N] {
    let mut values = [const { None::<String> }; N];
    let at = |name: &str| keys.iter().position(|k| *k == name);
    for line in t.lines().map(str::trim) {
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, text)) = line.split_once('=') else {
            continue;
        };
        let (key, adds) = key.strip_suffix('+').map_or((key, false), |key| (key, true));
        let Some(i) = at(key) else { continue };
        let text = expanded(text, |name| Some(values[at(name)?].as_deref().unwrap_or_default()));
        let value = crate::boot::shell_words(&text).join(" ");
        match &mut values[i] {
            Some(so_far) if adds => so_far.push_str(&value),
            other => *other = Some(value),
        }
    }
    values
}

/// TEXT, shell words, with the variables that VALUE knows replaced by their
/// values, quoted.  Single quotes, `\$`, other expansions and commands
/// (`${X:-y}`, `$(...)`, backquotes) stay as they are.
fn expanded<'a>(text: &str, value: impl Fn(&str) -> Option<&'a str>) -> String {
    let mut out = String::new();
    let mut in_double = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let variable = variable(rest);
        let len = if let Some((v, len)) = variable.and_then(|(name, len)| Some((value(name)?, len))) {
            let quote = if in_double { "" } else { "\"" };
            out.push_str(quote);
            for c in v.chars() {
                if matches!(c, '"' | '\\' | '$' | '`') {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push_str(quote);
            len
        } else {
            let to = |end: char| rest[1..].find(end).map_or(rest.len(), |i| i + 2);
            let len = match c {
                '\'' if !in_double => to('\''),
                '`' => to('`'),
                '\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
                '$' if rest.starts_with("$(") => command_len(rest),
                '$' => variable.map_or(rest.len(), |(_, len)| len),
                _ => c.len_utf8(),
            };
            in_double ^= c == '"';
            out.push_str(&rest[..len]);
            len
        };
        rest = &rest[len..];
    }
    out
}

/// The name in the `$NAME` or `${NAME}` that TEXT starts with, and the length of
/// it all.  The name is no variable's for `${X:-y}` and a `$` alone; None without
/// a `$`, or without the closing brace.
fn variable(text: &str) -> Option<(&str, usize)> {
    let name = text.strip_prefix('$')?;
    if let Some(braced) = name.strip_prefix('{') {
        let (name, _) = braced.split_once('}')?;
        return Some((name, name.len() + 3));
    }
    let end = name.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let name = &name[..end.unwrap_or(name.len())];
    Some((name, name.len() + 1))
}

/// The length of the `$(...)` that TEXT starts with, to its own `)` or the end.
fn command_len(text: &str) -> usize {
    let mut depth = 0;
    let end = text.find(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        c == ')' && depth == 0
    });
    end.map_or(text.len(), |i| i + 1)
}

/// Whether VALUE of `GRUB_ENABLE_CRYPTODISK` lets GRUB read encrypted disks: it
/// starts with `y`, perhaps after a quote.  That is grub-install's own test
/// (util/config.c), so `yes` does and `true` and `Y` don't.
pub(crate) fn grub_cryptodisk_on(value: &str) -> bool {
    value.strip_prefix(['"', '\'']).unwrap_or(value).starts_with('y')
}

/// What a prompt takes its keys through.
enum Keymap {
    /// The kernel's or the firmware's own US: no keymap is loaded.
    Us,
    /// The console keymap of this name.
    Named(String),
    /// A map without a name that setupcon compiled, and its layout when known.
    Compiled(Option<Xkb>),
    /// Not known to bko-holt.
    Unknown,
}

impl Prompt {
    fn new(where_: &'static str, builder: Option<String>, keymap: Keymap, why: String) -> Prompt {
        // autorewritten
        let (native, us_fallback, xkb) = match keymap {
            Keymap::Us => (None, Some(true), us()),
            Keymap::Named(name) => {
                let xkb = to_xkb(None, &name).map(|(xkb, _)| xkb);
                (Some(name), Some(false), xkb)
            }
            Keymap::Compiled(xkb) => (None, Some(false), xkb),
            Keymap::Unknown => (None, None, None),
        };
        Prompt {
            where_,
            builder,
            native,
            us_fallback,
            why,
            xkb,
        }
    }

    /// No prompt at all.
    fn none(why: &str) -> Prompt {
        Prompt::new("none", None, Keymap::Unknown, why.to_string())
    }
}

/// The keymap the console loads: the kernel command line's before the file's.
fn console_keymap(console: &Console) -> Option<Keymap> {
    let name = console.cmdline.as_ref().or(console.native.as_ref())?;
    Some(Keymap::Named(name.clone()))
}

/// The last of mkinitramfs's files to set KEYMAP, and to what, in the order it
/// reads them: initramfs.conf; /usr/share's conf.d, less the names /etc's has
/// too; /etc's conf.d; then the packages' conf-hooks.d, so that the `y` of
/// cryptsetup-initramfs and of ZFS beats initramfs.conf's stock `n`.  A file
/// that is missing or can't be read changes nothing.
fn initramfs_tools_keymap(sys: &Sys) -> (String, String) {
    // autorewritten
    const ETC: &str = "/etc/initramfs-tools";
    const USR: &str = "/usr/share/initramfs-tools";
    // As the shell's `*` gives them.
    let names = |dir: String| {
        let mut names = sys.list(&dir);
        names.retain(|f| !f.starts_with('.'));
        names.sort();
        names
    };
    let etc = names(format!("{ETC}/conf.d"));
    let mut usr = names(format!("{USR}/conf.d"));
    usr.retain(|f| !etc.contains(f));
    let hooks = names(format!("{USR}/conf-hooks.d"));

    let conf_d = |f: &String| mkinitramfs_takes(f).then(|| format!("conf.d/{f}"));
    let mut files = vec![(ETC, "initramfs.conf".to_string())];
    files.extend(usr.iter().filter_map(conf_d).map(|f| (USR, f)));
    files.extend(etc.iter().filter_map(conf_d).map(|f| (ETC, f)));
    files.extend(hooks.iter().map(|f| (USR, format!("conf-hooks.d/{f}"))));
    files
        .into_iter()
        .filter_map(|(dir, f)| {
            let keymap = last_assign(&small(sys, &format!("{dir}/{f}"))?, "KEYMAP")?;
            Some((f, keymap))
        })
        .reduce(|_, later| later)
        .unwrap_or_else(|| ("initramfs.conf".to_string(), "n".to_string()))
}

/// Whether mkinitramfs reads a conf.d file of this NAME.
fn mkinitramfs_takes(name: &str) -> bool {
    name.starts_with(char::is_alphanumeric)
        && name.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
        && !name.contains(".dpkg-")
}

/// The console's map as setupcon (console-setup: Debian's family, Chimera)
/// loads it, and what a prompt that takes it adds to its `why`: compiled from
/// /etc/default/keyboard's first layout, whatever X11's own configuration says,
/// or the file KMAP names in place of that.  None when no layout is named: US.
fn setupcon_map(sys: &Sys) -> Option<(Keymap, &'static str)> {
    // autorewritten
    const CONF: &str = "/etc/default/keyboard";
    // It reads console-setup's file first, and ignores a KMAP that isn't there.
    let confs = ["/etc/default/console-setup", CONF].map(|f| small(sys, f).unwrap_or_default());
    if last_assign(&confs.join("\n"), "KMAP").is_some_and(|map| !map.is_empty() && sys.is_file(&map)) {
        let note = ", but KMAP names another map, whose layout isn't known";
        return Some((Keymap::Compiled(None), note));
    }
    let conf = shell_xkb(sys, CONF, XKB_KEYS)?;
    let xkb = first_xkb(&conf.layout?, conf.variant.as_deref());
    Some((Keymap::Compiled(xkb), ""))
}

/// The initramfs's prompt, by the BUILDER that made it.
fn initramfs_prompt(sys: &Sys, builder: Option<&str>, console: &Console) -> Prompt {
    // autorewritten
    let (keymap, why) = match builder {
        Some("initramfs-tools") => initramfs_tools_map(sys),
        Some("dracut") => dracut_map(sys, console),
        Some("mkinitcpio") => mkinitcpio_map(sys, console),
        Some("booster") => booster_map(sys, console),
        Some("mkinitfs") => mkinitfs_map(sys, console),
        Some(other) => {
            let why = format!("{}'s start-up prompt map isn't known to bko-holt", shown(other));
            (Keymap::Unknown, why)
        }
        None => (Keymap::Unknown, "the initramfs builder isn't known".to_string()),
    };
    Prompt::new("initramfs", builder.map(shown), keymap, why)
}

/// The map of an initramfs that loads the console's keymap, by WHY.
fn as_console(console: &Console, why: &str) -> (Keymap, String) {
    match console_keymap(console) {
        Some(keymap) => (keymap, why.to_string()),
        None => (Keymap::Us, format!("{why}, but no console keymap is named")),
    }
}

/// Debian's hooks/keymap wants KEYMAP to be y or Y, and has console-setup's
/// setupcon compile the map.  Ubuntu's own hook, in keyboard-configuration,
/// copies the same map where FRAMEBUFFER is set, which the two packages'
/// conf-hooks.d files do beside KEYMAP.
fn initramfs_tools_map(sys: &Sys) -> (Keymap, String) {
    // autorewritten
    let (file, value) = initramfs_tools_keymap(sys);
    let why = format!("{} KEYMAP={}", shown(&file), shown(&value));
    if !matches!(value.as_str(), "y" | "Y") {
        return (Keymap::Us, why);
    }
    if !sys.is_file("/bin/setupcon") {
        return (Keymap::Us, format!("{why}, but console-setup isn't installed"));
    }
    match setupcon_map(sys) {
        Some((keymap, note)) => (keymap, why + note),
        None => (Keymap::Us, why + ", but /etc/default/keyboard names no layout"),
    }
}

fn dracut_map(sys: &Sys, console: &Console) -> (Keymap, String) {
    // autorewritten
    let dirs = ["/usr/lib/dracut/dracut.conf.d", "/etc/dracut.conf.d"];
    let conf = with_dropins(sys, "/etc/dracut.conf", &dirs, ".conf");
    let omits_i18n =
        |l: &str| l.contains("omit_dracutmodules") && l.split(['"', ' ', '=', '+']).any(|word| word == "i18n");
    if conf.lines().map(uncommented).any(omits_i18n) {
        (Keymap::Us, "dracut.conf omits the i18n module".to_string())
    } else {
        as_console(console, "dracut's i18n module loads vconsole.conf's KEYMAP")
    }
}

/// mkinitcpio runs its HOOKS in order: a keymap loaded after the passphrase was
/// asked is too late.  A hook in single quotes isn't recognised.
fn mkinitcpio_map(sys: &Sys, console: &Console) -> (Keymap, String) {
    // autorewritten
    let conf = mkinitcpio_conf(sys);
    let hooks = mkinitcpio_words(&conf, "HOOKS", &['(', ')', '"']).unwrap_or_default();
    let first_of = |names: [&str; 2]| hooks.iter().position(|hook| names.contains(hook));
    let Some(loads) = first_of(["keymap", "sd-vconsole"]) else {
        let why = "mkinitcpio HOOKS has neither keymap nor sd-vconsole";
        return (Keymap::Us, why.to_string());
    };
    let why = format!("mkinitcpio HOOKS has {}", hooks[loads]);
    match first_of(["encrypt", "sd-encrypt"]) {
        Some(asks) if asks < loads => (Keymap::Us, format!("{why} after {}", hooks[asks])),
        _ => as_console(console, &why),
    }
}

fn booster_map(sys: &Sys, console: &Console) -> (Keymap, String) {
    let conf = small(sys, crate::boot::BOOSTER_YAML).unwrap_or_default();
    let mut vconsole = settings(&conf).filter_map(|l| l.strip_prefix("vconsole:"));
    if vconsole.any(|v| v.trim() == "true") {
        as_console(console, "booster.yaml vconsole: true")
    } else {
        (Keymap::Us, "booster.yaml has no vconsole: true".to_string())
    }
}

/// mkinitfs: Alpine's.
fn mkinitfs_map(sys: &Sys, console: &Console) -> (Keymap, String) {
    let features = assignment(sys, "/etc/mkinitfs/mkinitfs.conf", "features").unwrap_or_default();
    if features.split_whitespace().any(|f| f == "keymap") {
        as_console(console, "mkinitfs.conf features has keymap")
    } else {
        (Keymap::Us, "mkinitfs.conf features has no keymap".to_string())
    }
}

/// GRUB's own prompt (Manjaro's LUKS1 /boot), which asks for WHAT: US unless
/// grub.cfg loads a keymap (grub-kbdcomp's .gkb) and takes keys through it
/// (`terminal_input at_keyboard`: GRUB's keymaps work only there).
fn grub_prompt(sys: &Sys, what: &str) -> Prompt {
    // autorewritten
    let cfg = ["/boot/grub/grub.cfg", "/boot/grub2/grub.cfg"].map(|f| small(sys, f).unwrap_or_default());
    let cfg = cfg.join("\n");
    let commands = || cfg.lines().map(str::trim);
    let at_keyboard = commands()
        .filter_map(|l| l.strip_prefix("terminal_input"))
        .any(|inputs| inputs.split_whitespace().any(|input| input == "at_keyboard"));
    let named = commands()
        .filter_map(|l| l.strip_prefix("keymap "))
        .find_map(keymap_name);
    let (keymap, how) = match named {
        Some(name) if at_keyboard => (Keymap::Named(name), ", and grub.cfg loads a keymap for at_keyboard"),
        Some(_) => (
            Keymap::Us,
            "; grub.cfg loads a keymap but not terminal_input at_keyboard",
        ),
        None => (Keymap::Us, ", and grub.cfg loads no keymap"),
    };
    let why = format!("GRUB_ENABLE_CRYPTODISK=y ({what}){how}");
    Prompt::new("grub", Some("grub".to_string()), keymap, why)
}

/// The running system's prompt (systemd-cryptsetup, Debian's cryptdisks,
/// zfs-load-key) for WHAT, after the console's map is loaded: the console's own
/// keymap, else setupcon's map where that has the console's, else the kernel's
/// US.
fn system_prompt(sys: &Sys, console: &Console, what: &str) -> Prompt {
    let map = match console_keymap(console) {
        Some(keymap) => Some((keymap, "")),
        None if console.source.as_deref() == Some("/etc/default/keyboard") => setupcon_map(sys),
        None => None,
    };
    let (keymap, note) = map.unwrap_or((Keymap::Us, ", and no console keymap is named"));
    let why = format!("{what}: asked after start-up, with the console's map{note}");
    Prompt::new("system", None, keymap, why)
}

/// One entry of the `prompts` list: a container, the prompt that asks its
/// passphrase (`where`) and that prompt's layout.
struct Entry {
    ask: Ask,
    where_: &'static str,
    xkb: Option<Xkb>,
}

/// The most entries `prompts` lists; with more it is null (the section stays
/// under the stick's 16 KiB, `stick::SECTION_MAX`; a list that doesn't fit is
/// null too).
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

/// The section's `boot_prompt`, and its `prompts` (None: not known, a dump with
/// no /).
fn boot_prompt(sys: &Sys, inp: &Input<'_>, console: &Console) -> (Prompt, Option<Vec<Entry>>) {
    // autorewritten
    match inp.fam {
        None => linux_prompts(sys, inp, console),
        Some(Family::FreeBsd) => us_prompt(
            geli_asks(inp.storage),
            "loader",
            "FreeBSD's loader asks for GELI passphrases with no keymap",
            "no GELI provider asks for a passphrase",
        ),
        Some(Family::OpenBsd) => us_prompt(
            softraid_asks(inp.storage),
            "boot",
            "OpenBSD's boot asks for a softraid CRYPTO or RAID1C passphrase with no keymap",
            "no softraid CRYPTO or RAID1C volume asks for a passphrase",
        ),
        Some(_) => {
            let why = "bko-holt restores no encrypted start-up on this system";
            (Prompt::none(why), Some(Vec::new()))
        }
    }
}

/// The prompt for ASKS of a boot program, LOADER, that knows no keymap, which WHY
/// says; no prompt, by `why_none`, when there are none.
fn us_prompt(asks: Vec<Ask>, loader: &'static str, why: &str, why_none: &str) -> (Prompt, Option<Vec<Entry>>) {
    if asks.is_empty() {
        return (Prompt::none(why_none), Some(Vec::new()));
    }
    let prompt = Prompt::new(loader, Some(loader.to_string()), Keymap::Us, why.to_string());
    let list = entries(asks, &prompt);
    (prompt, Some(list))
}

/// ASKS, asked at PROMPT where they name no other place.
fn entries(asks: Vec<Ask>, prompt: &Prompt) -> Vec<Entry> {
    let entry = |ask: Ask| Entry {
        where_: ask.at.unwrap_or(prompt.where_),
        xkb: prompt.xkb.clone(),
        ask,
    };
    asks.into_iter().map(entry).collect()
}

/// `boot_prompt` for Linux, where GRUB, the initramfs and the running system
/// may each ask, in this order.
fn linux_prompts(sys: &Sys, inp: &Input<'_>, console: &Console) -> (Prompt, Option<Vec<Entry>>) {
    // autorewritten
    let asks = linux_asks(inp.storage, initramfs_keyed(sys));
    let cryptodisk = last_assign(&grub_defaults(sys), "GRUB_ENABLE_CRYPTODISK");
    let cryptodisk = cryptodisk.as_deref().is_some_and(grub_cryptodisk_on);
    // Where /boot is isn't known without a /: the setting counts alone, when
    // anything is encrypted.
    let (boot_encrypted, what) = if asks.no_root {
        (!asks.early.is_empty(), names(&asks.early))
    } else {
        (asks.boot_encrypted, "/boot is in a LUKS container".to_string())
    };
    let grub = (cryptodisk && boot_encrypted).then(|| grub_prompt(sys, &what));
    let initramfs = (!asks.early.is_empty()).then(|| {
        let mut prompt = initramfs_prompt(sys, inp.generator, console);
        prompt.why = format!("{} ({})", prompt.why, names(&asks.early));
        prompt
    });
    let system = (!asks.late.is_empty()).then(|| system_prompt(sys, console, &names(&asks.late)));

    // A container GRUB opened is asked for again by the initramfs, unless that has
    // a key for it: `linux_asks` leaves it out of `early` then.
    let list = (!asks.no_root).then(|| {
        [(asks.boot, &grub), (asks.early, &initramfs), (asks.late, &system)]
            .into_iter()
            .filter_map(|(asks, prompt)| Some(entries(asks, prompt.as_ref()?)))
            .flatten()
            .collect()
    });
    let prompt = match (grub.or(initramfs), system) {
        (Some(first), Some(later)) => both_prompts(first, &later),
        (Some(only), None) | (None, Some(only)) => only,
        (None, None) => Prompt::none("no encrypted container asks for a passphrase at start-up"),
    };
    (prompt, list)
}

/// The one `boot_prompt` for FIRST and the running system's LATER: FIRST's when
/// both take the same layout.  Else (or when one isn't known) it can't say which
/// passphrase takes which, so it names no layout; `prompts` does.
fn both_prompts(first: Prompt, later: &Prompt) -> Prompt {
    // autorewritten
    if first.xkb.is_some() && first.xkb == later.xkb {
        return Prompt {
            why: format!("{}; {}", first.why, later.why),
            ..first
        };
    }
    let layout = |p: &Prompt| match &p.xkb {
        Some((layout, _)) => layout.clone(),
        None => "an unknown layout".to_string(),
    };
    let why = format!(
        "two start-up prompts in different layouts: {} {} ({}), then the running system {} ({})",
        first.where_,
        layout(&first),
        first.why,
        layout(later),
        later.why
    );
    Prompt::new(first.where_, first.builder, Keymap::Unknown, why)
}

// ---- the users' desktops (--keyboard-desktop) ---------------------------------

/// The homes of the users who can log in: /etc/passwd's, uid 1000 and up
/// (illumos's useradd: 100 and up), below 60000, whose home is a directory.
fn homes(sys: &Sys, fam: Option<Family>) -> Vec<String> {
    // autorewritten
    let first_uid = if fam == Some(Family::Illumos) { 100 } else { 1000 };
    let home = |line: &str| {
        let fields: Vec<&str> = line.split(':').collect();
        let [_, _, uid, _, _, home, ..] = fields[..] else {
            return None;
        };
        let logs_in = (first_uid..60000).contains(&uid.parse::<u32>().ok()?);
        let usable = home.starts_with('/') && home.len() > 1 && !home.contains("..");
        (logs_in && usable).then(|| home.trim_end_matches('/').to_string())
    };
    let passwd = small(sys, "/etc/passwd").unwrap_or_default();
    let mut homes: Vec<String> = passwd.lines().filter_map(home).filter(|h| sys.is_dir(h)).collect();
    homes.sort();
    homes.dedup();
    homes.truncate(HOMES_MAX);
    homes
}

/// XKB layouts from two comma lists, in order (`de,us` and `nodeadkeys,`).
fn pairs(layouts: &str, variants: Option<&str>) -> Vec<Xkb> {
    let mut variants = variants.unwrap_or("").split(',');
    layouts
        .split(',')
        .filter_map(|l| first_xkb(l, variants.next()))
        .collect()
}

/// `pairs` of the two lists VALUE finds under these keys; none without layouts.
fn pairs_at<'a>(value: impl Fn(&str) -> Option<&'a str>, layouts: &str, variants: &str) -> Vec<Xkb> {
    value(layouts).map_or_else(Vec::new, |l| pairs(l, value(variants)))
}

/// KDE's kxkbrc: [Layout] `LayoutList`, `VariantList`, when `Use` isn't false.
fn kxkbrc(t: &str) -> Vec<Xkb> {
    // autorewritten
    let mut section = "";
    let (mut layouts, mut variants, mut used) = (None, None, true);
    for line in t.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if section == "[Layout]" {
            match line.split_once('=') {
                Some(("LayoutList", v)) => layouts = Some(v),
                Some(("VariantList", v)) => variants = Some(v),
                Some(("Use", v)) => used = v.trim() != "false",
                _ => {}
            }
        }
    }
    layouts.filter(|_| used).map_or_else(Vec::new, |l| pairs(l, variants))
}

/// Xfce's xfconf keyboard-layout.xml: the properties `XkbLayout` and
/// `XkbVariant`.
fn xfconf(t: &str) -> Vec<Xkb> {
    let property = |name: &str| {
        let (_, rest) = t.split_once(&format!("name=\"{name}\""))?;
        let (tag, _) = rest.split_once('>')?;
        tag.split("value=\"").nth(1)?.split('"').next()
    };
    pairs_at(property, "XkbLayout", "XkbVariant")
}

/// sway's `input ... xkb_layout de,us` and Hyprland's `kb_layout = de,us`: the
/// first of each key with a value.
fn wm_config(t: &str, layout_key: &str, variant_key: &str) -> Vec<Xkb> {
    // autorewritten
    let value = |key: &str| {
        settings(t).find_map(|line| {
            let (_, rest) = line.split_once(key)?;
            let rest = rest.trim_start();
            let value = rest.strip_prefix('=').unwrap_or(rest).trim();
            // `input * { xkb_layout "de" }` may be all on one line.
            let value = value.trim_end_matches('}').trim().trim_matches(['"', '\'']);
            (!value.is_empty()).then_some(value)
        })
    };
    pairs_at(value, layout_key, variant_key)
}

/// COSMIC's `xkb_config` (RON): `layout: "de,us", variant: "nodeadkeys,"`.
fn cosmic(t: &str) -> Vec<Xkb> {
    let field = |name: &str| t.split_once(&format!("{name}:"))?.1.split('"').nth(1);
    pairs_at(field, "layout", "variant")
}

/// GNOME's input sources from a dconf database (`~/.config/dconf/user`, a GVDB
/// file): `/org/gnome/desktop/input-sources/sources`, an `a(ss)` of ("xkb",
/// "de+nodeadkeys") and the like; other kinds (ibus) left out.
fn dconf(b: &[u8]) -> Vec<Xkb> {
    // autorewritten
    let sources = match gvdb_value(b, "/org/gnome/desktop/input-sources/sources") {
        Some((value, b"a(ss)")) => array_ss(value),
        _ => Vec::new(),
    };
    let layouts = sources.into_iter().filter(|(kind, _)| *kind == "xkb");
    layouts
        .filter_map(|(_, id)| {
            let (layout, variant) = id.split_once('+').unwrap_or((id, ""));
            checked_xkb(layout, variant)
        })
        .collect()
}

/// A GVDB file (`GLib`'s `gvdb-format.h`, little-endian only) and the items of its
/// root hash table.
struct Gvdb<'a> {
    file: &'a [u8],
    items: &'a [[u8; 24]],
}

/// One item: its key is its parent's (`u32::MAX`: it has none) and its own part.
#[derive(Clone, Copy)]
struct GvdbItem<'a> {
    parent: u32,
    key_part: &'a [u8],
    kind: u8,
    /// Where in the file its value starts and ends.
    value: (usize, usize),
}

impl<'a> Gvdb<'a> {
    /// None too for a damaged file, or one of more items than any user's.
    fn of(file: &'a [u8]) -> Option<Self> {
        // autorewritten
        const ITEMS_MAX: usize = 1 << 20;
        if !file.starts_with(b"GVariant") {
            return None;
        }
        let root = file.get(offset(file, 16)..offset(file, 20))?;
        // Before the items: the two counts, the bloom filter, the buckets.
        let bloom_words = offset(root, 0) & 0x07ff_ffff;
        let tables = bloom_words.checked_add(offset(root, 4))?.checked_mul(4)?;
        let (items, _) = root.get(8..)?.get(tables..)?.as_chunks();
        (items.len() <= ITEMS_MAX).then_some(Self { file, items })
    }

    /// Item I; None when there is none, or its key isn't in the file.
    fn item(&self, i: usize) -> Option<GvdbItem<'a>> {
        let item = self.items.get(i)?;
        let key_len = usize::from(crate::bytes::le16(item, 12));
        Some(GvdbItem {
            parent: crate::bytes::le32(item, 4),
            key_part: self.file.get(offset(item, 8)..)?.get(..key_len)?,
            kind: item[14],
            value: (offset(item, 16), offset(item, 20)),
        })
    }

    /// Whether KEY is ITEM's whole key: its parents' parts, then its own.  Not
    /// when its parents are damaged.
    fn has_key(&self, mut item: GvdbItem<'a>, mut key: &[u8]) -> bool {
        // autorewritten
        /// The most items a key is put together from: a damaged file's parents may
        /// go round in a circle.
        const PARTS_MAX: usize = 64;
        for _ in 0..PARTS_MAX {
            let Some(before) = key.strip_suffix(item.key_part) else {
                return false;
            };
            if item.parent == u32::MAX {
                return before.is_empty();
            }
            let Some(parent) = self.item(item.parent as usize) else {
                return false;
            };
            (item, key) = (parent, before);
        }
        false
    }
}

/// The 32-bit little-endian offset, length or count at AT of B (0 past its end).
fn offset(b: &[u8], at: usize) -> usize {
    crate::bytes::le32(b, at) as usize
}

/// A GVDB file's value for KEY: the variant's bytes and its type string.  None
/// also when an item before KEY's is damaged.
fn gvdb_value<'a>(b: &'a [u8], key: &str) -> Option<(&'a [u8], &'a [u8])> {
    // autorewritten
    let gvdb = Gvdb::of(b)?;
    for i in 0..gvdb.items.len() {
        let item = gvdb.item(i)?;
        if item.kind == b'v' && gvdb.has_key(item, key.as_bytes()) {
            // A serialised variant: the value, a nul, its type.
            let variant = b.get(item.value.0..item.value.1)?;
            let nul = variant.iter().rposition(|c| *c == 0)?;
            return Some((&variant[..nul], &variant[nul + 1..]));
        }
    }
    None
}

/// The size of the framing offsets of a `GVariant` container of N bytes.
fn offset_size(n: usize) -> usize {
    match n {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        _ => 4,
    }
}

/// The little-endian number of SIZE bytes at AT.
fn read_off(b: &[u8], at: usize, size: usize) -> Option<usize> {
    let bytes = b.get(at..at + size)?.iter().enumerate();
    Some(bytes.fold(0, |n, (i, x)| n | usize::from(*x) << (8 * i)))
}

/// A serialised `GVariant` container without its last framing offset, and that
/// offset, which must point into the rest.
fn last_offset(container: &[u8]) -> Option<(&[u8], usize)> {
    let size = offset_size(container.len());
    let at = container.len().checked_sub(size)?;
    let offset = read_off(container, at, size).filter(|o| *o <= at)?;
    Some((&container[..at], offset))
}

/// A serialised `GVariant` `a(ss)`: the tuples, then where each of them ends.  At
/// most its first `TUPLES_MAX`, and those before a damaged end.
fn array_ss(v: &[u8]) -> Vec<(&str, &str)> {
    // autorewritten
    const TUPLES_MAX: usize = 64;
    // The last tuple ends where the offsets start.
    let Some((_, offsets)) = last_offset(v) else {
        return Vec::new();
    };
    let size = offset_size(v.len());
    let mut tuples = Vec::new();
    let mut start = 0;
    for at in (offsets..v.len()).step_by(size).take(TUPLES_MAX) {
        let Some(end) = read_off(v, at, size).filter(|end| (start..=offsets).contains(end)) else {
            break;
        };
        tuples.extend(tuple_ss(&v[start..end]));
        start = end;
    }
    tuples
}

/// A serialised `GVariant` `(ss)`: two strings, each with its nul, and where the
/// first ends.
fn tuple_ss(t: &[u8]) -> Option<(&str, &str)> {
    fn text(with_nul: &[u8]) -> Option<&str> {
        std::str::from_utf8(with_nul.strip_suffix(&[0])?).ok()
    }
    let (strings, first_end) = last_offset(t)?;
    let (first, second) = strings.split_at(first_end);
    Some((text(first)?, text(second)?))
}

/// The desktops' lists of layouts, each kept once, with its source.
#[derive(Default)]
struct DesktopLists {
    kept: Vec<(&'static str, Vec<Xkb>)>,
    /// Something was left out: more than `DESKTOP_MAX` lists, or `LAYOUTS_MAX`
    /// layouts in one.
    cut: bool,
}

impl DesktopLists {
    fn add(&mut self, source: &'static str, layouts: Vec<Xkb>) {
        // autorewritten
        let mut list: Vec<Xkb> = Vec::new();
        for xkb in layouts {
            if list.contains(&xkb) {
                continue;
            }
            if list.len() == LAYOUTS_MAX {
                self.cut = true;
                break;
            }
            list.push(xkb);
        }
        let entry = (source, list);
        if entry.1.is_empty() || self.kept.contains(&entry) {
            return;
        }
        if self.kept.len() == DESKTOP_MAX {
            self.cut = true;
        } else {
            self.kept.push(entry);
        }
    }
}

/// The users' desktop layouts (--keyboard-desktop), and whether some were left
/// out (`DesktopLists`).  Null when no user's home is there to read (a /home not
/// mounted, or encrypted).  The files are the users' own, so they are read with
/// `Sys::read_user_file`: no link in their last part followed, no FIFO waited
/// on.
fn desktop(sys: &Sys, fam: Option<Family>) -> (Value, bool) {
    // autorewritten
    type Reader = fn(&str) -> Vec<Xkb>;
    const FILES: [(&str, &str, Reader); 5] = [
        ("kxkbrc", ".config/kxkbrc", kxkbrc),
        (
            "xfconf",
            ".config/xfce4/xfconf/xfce-perchannel-xml/keyboard-layout.xml",
            xfconf,
        ),
        ("sway", ".config/sway/config", |t| {
            wm_config(t, "xkb_layout", "xkb_variant")
        }),
        ("hyprland", ".config/hypr/hyprland.conf", |t| {
            wm_config(t, "kb_layout", "kb_variant")
        }),
        ("cosmic", ".config/cosmic/com.system76.CosmicComp/v1/xkb_config", cosmic),
    ];
    let homes = homes(sys, fam);
    if homes.is_empty() {
        return (Value::Null, false);
    }
    let mut lists = DesktopLists::default();
    for home in homes {
        for (source, file, layouts) in FILES {
            if let Some(text) = sys.read_user_file(&format!("{home}/{file}"), FILE_MAX) {
                lists.add(source, layouts(&String::from_utf8_lossy(&text)));
            }
        }
        if let Some(database) = sys.read_user_file(&format!("{home}/.config/dconf/user"), DCONF_MAX) {
            lists.add("dconf", dconf(&database));
        }
    }
    let list = |(source, layouts): (&str, Vec<Xkb>)| {
        let layouts: Vec<Value> = layouts.into_iter().map(xkb_obj).collect();
        Obj::new().set("source", source).set("layouts", layouts).build()
    };
    let kept: Vec<Value> = lists.kept.into_iter().map(list).collect();
    (kept.into(), lists.cut)
}

fn xkb_obj(x: Xkb) -> Value {
    Obj::new().set("layout", x.0).set("variant", x.1).build()
}

// ---- the section ----------------------------------------------------------------

/// The `keyboard` section of the system SYS.
pub(crate) fn json(sys: &Sys, inp: &Input<'_>) -> Value {
    // autorewritten
    let mut notes: Vec<String> = Vec::new();
    let console = match inp.fam {
        None => linux_console(sys),
        Some(fam) => other_console(sys, fam),
    };
    let x11 = xkb(sys, inp.fam);
    let canonical = canonical_layout(inp.fam, x11.as_ref(), &console, &mut notes);
    let (prompt, entries) = boot_prompt(sys, inp, &console);
    if prompt.us_fallback == Some(true) && canonical.as_ref().is_some_and(|((layout, _), _)| layout != "us") {
        notes.push(format!("the start-up prompt uses US: {}", prompt.why));
    }
    let haiku = inp.fam == Some(Family::Haiku);
    if haiku {
        notes.push("Haiku's Key_map is binary: not read in version 1".to_string());
    }
    let (desktop_lists, cut) = if sys.keyboard_desktop() && !haiku {
        desktop(sys, inp.fam)
    } else {
        (Value::Null, false)
    };
    if cut {
        notes.push(format!(
            "the users' desktop layouts are cut to {DESKTOP_MAX} lists of {LAYOUTS_MAX}"
        ));
    }
    // `both_prompts` says so.  By the words, since the dumps have always had it so:
    // a prompt of one container whose own name begins with them, in a layout that
    // isn't known, gets the note too.
    if prompt.xkb.is_none() && prompt.why.starts_with("two start-up prompts") {
        notes.push("two start-up prompts take different layouts: prompts says which takes which".to_string());
    }
    let prompts = prompts_json(entries, &mut notes);
    let mut section = Obj::new()
        .set("console", console_json(console))
        .set("boot_prompt", prompt_json(prompt))
        .set("prompts", prompts)
        .set("xkb", x11.map(x11_json))
        .set("desktop", desktop_lists)
        .set("at_setup", Value::Null)
        .set("canonical", canonical.map(canonical_json))
        .set("notes", notes.clone())
        .build();
    // The section must fit the stick's 16 KiB or it is dropped whole: long names
    // that JSON escapes can pass it, so `prompts` goes first.
    if section.get_arr("prompts").is_some() && section.compact().len() > crate::stick::SECTION_MAX {
        notes.push("the start-up prompts don't fit the section: prompts is null".to_string());
        section.put("prompts", Value::Null);
        section.put("notes", notes);
    }
    section
}

/// The layout in XKB's names, and whose it is: X11's, else the console's.
fn canonical_layout(
    fam: Option<Family>,
    x11: Option<&XkbConf>,
    console: &Console,
    notes: &mut Vec<String>,
) -> Option<(Xkb, &'static str)> {
    // autorewritten
    let of_x11 = x11.and_then(|c| first_xkb(c.layout.as_deref()?, c.variant.as_deref()));
    let of_console = console.native.as_deref().and_then(|keymap| {
        let xkb = to_xkb(fam, keymap);
        if xkb.is_none() {
            notes.push(format!("the console keymap {keymap} isn't in bko-holt's table"));
        }
        xkb
    });
    if let Some(xkb) = of_x11 {
        return Some((xkb, "xkb"));
    }
    let (xkb, note) = of_console?;
    notes.extend(note);
    Some((xkb, "console"))
}

fn console_json(c: Console) -> Option<Obj> {
    (c.source.is_some() || c.cmdline.is_some()).then(|| {
        Obj::new()
            .set("source", c.source)
            .set("native", c.native)
            .set("cmdline", c.cmdline)
    })
}

fn prompt_json(p: Prompt) -> Obj {
    Obj::new()
        .set("where", p.where_)
        .set("builder", p.builder)
        .set("native", p.native)
        .set("us_fallback", p.us_fallback)
        .set("why", p.why)
        .set("xkb", p.xkb.map(xkb_obj))
}

/// `prompts`.  More than `PROMPTS_MAX` give null, not a cut list, which would say
/// that a container isn't asked for, or at one prompt only; bko-rescue then takes
/// `boot_prompt`.
fn prompts_json(entries: Option<Vec<Entry>>, notes: &mut Vec<String>) -> Option<Vec<Obj>> {
    let entries = entries?;
    if entries.len() > PROMPTS_MAX {
        notes.push(format!("more than {PROMPTS_MAX} start-up prompts: prompts is null"));
        return None;
    }
    Some(entries.into_iter().map(entry_json).collect())
}

fn entry_json(e: Entry) -> Obj {
    Obj::new()
        .set("kind", e.ask.kind)
        .set("name", e.ask.name)
        .set("uuid", e.ask.uuid)
        .set("device", e.ask.device)
        .set("where", e.where_)
        .set("xkb", e.xkb.map(xkb_obj))
}

fn x11_json(c: XkbConf) -> Obj {
    Obj::new()
        .set("source", c.source)
        .set("model", c.model)
        .set("layout", c.layout)
        .set("variant", c.variant)
        .set("options", c.options)
}

fn canonical_json(((layout, variant), from): (Xkb, &str)) -> Obj {
    Obj::new()
        .set("layout", layout)
        .set("variant", variant)
        .set("from", from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::rc::Rc;

    // ---- helpers ------------------------------------------------------------

    /// A made-up root with these files in it.
    fn tree(files: &[(&str, &str)]) -> Tree {
        let t = Tree::new("keyboard");
        for (path, text) in files {
            t.file(path, text);
        }
        t
    }

    fn remove(t: &Tree, path: &str) {
        std::fs::remove_file(t.p(path)).unwrap();
    }

    /// The system in T, as root, no command answering.
    fn sys_of(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), true)
    }

    /// The system in T as root, RUNNER answering, and the commands it was asked.
    fn sys_with(t: &Tree, runner: FakeRunner) -> (Sys, Rc<RefCell<Vec<String>>>) {
        let calls = runner.calls.clone();
        (Sys::new(t.root(), Box::new(runner), true), calls)
    }

    fn value(text: &str) -> Value {
        crate::json::parse(text).unwrap()
    }

    /// The whole section.
    fn section(sys: &Sys, fam: Option<Family>, generator: Option<&str>, storage: &str) -> Value {
        // autorewritten
        let storage = &value(storage);
        json(
            sys,
            &Input {
                fam,
                generator,
                storage,
            },
        )
    }

    /// The fields at PATHS (`xkb/layout`) of V in one line, a null as `-`.
    fn line(v: &Value, paths: &[&str]) -> String {
        let field = |path: &&str| match v.at(&path.split('/').collect::<Vec<_>>()) {
            Some(Value::Str(s)) => s.clone(),
            Some(Value::Null) | None => "-".to_string(),
            Some(other) => other.compact(),
        };
        paths.iter().map(field).collect::<Vec<_>>().join(" ")
    }

    /// The section's `boot_prompt`: "WHERE BUILDER NATIVE US LAYOUT: why", US for
    /// `us_fallback`.
    fn prompt_line(section: &Value) -> String {
        let prompt = section.get("boot_prompt").unwrap();
        let fields = line(prompt, &["where", "builder", "native", "us_fallback", "xkb/layout"]);
        format!("{fields}: {}", line(prompt, &["why"]))
    }

    /// The section's `prompts`: "kind name uuid device where layout" each.
    fn prompt_list(section: &Value) -> Option<Vec<String>> {
        let fields = ["kind", "name", "uuid", "device", "where", "xkb/layout"];
        section
            .get_arr("prompts")
            .map(|list| list.iter().map(|e| line(e, &fields)).collect())
    }

    fn notes(section: &Value) -> Vec<&str> {
        section.arr_at(&["notes"]).iter().filter_map(Value::as_str).collect()
    }

    /// An XKB layout and variant; "": no variant.
    fn named(layout: &str, variant: &str) -> Xkb {
        (layout.to_string(), some(variant))
    }

    /// TEXT, None when it is empty.
    fn some(text: &str) -> Option<String> {
        (!text.is_empty()).then(|| text.to_string())
    }

    const UUID_A: &str = "0d2c6a1e-6f4b-4b8e-9a51-3c2e7d1f0a02";
    const UUID_B: &str = "5e8f2b47-1c3d-4a6e-8b90-7f1a2c3d4e05";

    /// crypttab's lines for `storage`'s two containers, in the dump's shape.
    const ROOT: &str = r#"{"name": "cryptroot", "key_file": null, "options": ["luks"], "resolves_to": "vda2"}"#;
    const HOME: &str = r#"{"name": "home_crypt", "key_file": "none", "options": ["luks"], "resolves_to": "vdb1"}"#;

    /// A storage section: vda1 plain (/boot), vda2 a LUKS container open as
    /// `cryptroot` (dm-0), vda3 plain, vdb1 a LUKS container open as
    /// `home_crypt` (dm-1); MOUNTS (target, device or ZFS dataset) mounted,
    /// CRYPTTAB its entries, ZFS its `zfs.tools.datasets`.
    fn storage(crypttab: &str, mounts: &[(&str, &str)], zfs: &str) -> String {
        // autorewritten
        let mounts: Vec<String> = mounts
            .iter()
            .map(|(target, source)| {
                if source.contains('/') || *source == "rpool" {
                    format!(r#"{{"target": "{target}", "source": "{source}", "fstype": "zfs", "device": null}}"#)
                } else {
                    format!(
                        r#"{{"target": "{target}", "source": "/dev/{source}", "fstype": "ext4", "device": "{source}"}}"#
                    )
                }
            })
            .collect();
        format!(
            r#"{{"crypttab": [{crypttab}],
                "disks": [{{"name": "vda", "partitions": [
                    {{"name": "vda1", "content": {{"type": "ext4", "uuid": "fs"}}}},
                    {{"name": "vda2", "content": {{"type": "crypto_LUKS", "uuid": "{UUID_A}"}}}},
                    {{"name": "vda3", "content": {{"type": "ext4"}}}}]}},
                  {{"name": "vdb", "partitions": [
                    {{"name": "vdb1", "content": {{"type": "crypto_LUKS", "uuid": "{UUID_B}"}}}}]}}],
                "dm_devices": [
                    {{"name": "dm-0", "slaves": ["vda2"], "content": {{"type": "ext4"}},
                      "dm": {{"target": "crypt", "dm_name": "cryptroot"}}}},
                    {{"name": "dm-1", "slaves": ["vdb1"], "content": {{"type": "ext4"}},
                      "dm": {{"target": "crypt", "dm_name": "home_crypt"}}}}],
                "mounts": [{}],
                "zfs": {{"tools": {{"datasets": [{zfs}]}}}}}}"#,
            mounts.join(", ")
        )
    }

    /// / on cryptroot, /boot plain, nothing in crypttab (Arch's cryptdevice=).
    fn luks_root() -> String {
        storage("", &[("/", "dm-0"), ("/boot", "vda1")], "")
    }

    /// / in cryptroot, /boot in it.
    fn luks_boot() -> String {
        storage("", &[("/", "dm-0")], "")
    }

    /// / and /home on containers, both in crypttab.
    fn luks_root_and_home() -> String {
        let mounts = [("/", "dm-0"), ("/boot", "vda1"), ("/home", "dm-1")];
        storage(&format!("{ROOT}, {HOME}"), &mounts, "")
    }

    /// A plain /, and /home on a container.
    fn luks_home() -> String {
        storage(HOME, &[("/", "vda3"), ("/home", "dm-1")], "")
    }

    /// Nothing encrypted.
    const PLAIN: &str = r#"{"crypttab": [], "disks": []}"#;

    // ---- 1: reading, and the console's keymap ---------------------------------

    #[test]
    fn small_reads_files_up_to_the_limit() {
        // autorewritten
        let most = 64 << 10;
        let t = tree(&[
            ("/empty", ""),
            ("/most", &"x".repeat(most)),
            ("/over", &"x".repeat(most + 1)),
        ]);
        t.dir("/dir").file("/latin1", b"d\xe9");
        let sys = sys_of(&t);
        assert_eq!(small(&sys, "/empty").as_deref(), Some(""));
        assert_eq!(small(&sys, "/most").map(|s| s.len()), Some(most));
        assert_eq!(small(&sys, "/over"), None);
        assert_eq!(small(&sys, "/dir"), None);
        assert_eq!(small(&sys, "/missing"), None);
        assert_eq!(small(&sys, "/latin1").as_deref(), Some("d\u{fffd}"));
    }

    #[test]
    fn assignment_takes_the_last_without_its_quotes() {
        // autorewritten
        for (text, found) in [
            ("K=a\nK=b\n", "b"),
            ("K=a", "a"),
            ("  export K=\"a b\"  # c\r\n", "a b"),
            ("K=' a '\n", "a"),
            ("K=a\nKX=b\nk=c\n", "a"),
            ("#K=a\nXK=b\nK =c\n", ""),
            ("K=a\nK=\n", ""),
            ("", ""),
        ] {
            let t = tree(&[("/f", text)]);
            assert_eq!(assignment(&sys_of(&t), "/f", "K"), some(found), "{text:?}");
        }
        assert_eq!(assignment(&sys_of(&tree(&[])), "/f", "K"), None);
        // As written, for `last_assign`.
        assert_eq!(last_assign("K=a\nK=' b '\nKX=c\n", "K").as_deref(), Some(" b "));
        assert_eq!(last_assign("K=a\nK=\n", "K").as_deref(), Some(""));
        assert_eq!(last_assign("L=c\n", "K"), None);
        assert_eq!(nonempty(Some(" \n".to_string())), None);
    }

    /// `K` and `KX` as the shell has them in the end, None when never set.
    #[test]
    fn assigned_in_turn_as_the_shell_does() {
        for (text, k, kx) in [
            ("K='a b'\nK=\"$K c\"\n", Some("a b c"), None),
            ("K='a b'\nK=\"${K} c\" # $K\n", Some("a b c"), None),
            ("K=a\n  export K+=' b'\r\nK+=\" c\"\n", Some("a b c"), None),
            ("K+=a\n", Some("a"), None),
            ("K=\"$K a\"\n", Some(" a"), None),
            ("K=a\nK=b\n", Some("b"), None),
            ("K=a\nK=\n", Some(""), None),
            ("K='a  #b'\nKX=c\nKX=$KX$K\n", Some("a  #b"), Some("ca  #b")),
            // The value the other one has at that line.
            ("K=a\nKX=\"$K x\"\nK=\"$K b\"\n", Some("a b"), Some("a x")),
            ("KX=\"$K x\"\nK=a\n", Some("a"), Some(" x")),
            // What a value holds isn't read again.
            ("K='$K \" \\ `a'\nK=\"$K b\"\nK=$K\n", Some("$K \" \\ `a b"), None),
            // Only the whole name.
            ("K=a\nK=\"$KX $KXY ${KXY} $K-b\"\n", Some(" $KXY ${KXY} a-b"), None),
            // No expansion for the shell either.
            ("K=a\nK='$K b'\n", Some("$K b"), None),
            ("K=a\nK=\"it's \\$K '$K'\"\n", Some("it's $K 'a'"), None),
            ("K=a\nK=\\$K' $K'\"$K\"\n", Some("$K $Ka"), None),
            // Left as written: other variables and expansions, commands.
            ("K=a\nK=\"$X ${K:+$K }b $K\"\n", Some("$X ${K:+$K }b a"), None),
            ("K=a\nK=\"$(f $(g) $K) `h $K` $K\"\n", Some("$(f $(g) $K) `h $K` a"), None),
            // Cut short.
            ("K=a\nK=\"$K $(f $K\n", Some("a $(f $K"), None),
            ("K=a\nK=\"$K \u{e9} $ ${K\n", Some("a \u{e9} $ ${K"), None),
            ("K=a\nK=$K\\\n", Some("a"), None),
            ("K=a\nK=\"$K\" '$K\n", Some("a $K"), None),
            ("#K=a\nXK=a\nK =a\nK+ =a\nK++=a\nK\n", None, None),
        ] {
            let values = assigned_in_turn(text, ["K", "KX"]);
            assert_eq!([values[0].as_deref(), values[1].as_deref()], [k, kx], "{text:?}");
        }
    }

    #[test]
    fn grub_cryptodisk_as_grub_install_reads_it() {
        for value in ["y", "yes", "\"y\"", "'yes'"] {
            assert!(grub_cryptodisk_on(value), "{value}");
        }
        for value in ["", "\"", "n", "true", "1", "Y", " y", "$y"] {
            assert!(!grub_cryptodisk_on(value), "{value}");
        }
    }

    #[test]
    fn with_dropins_reads_the_file_then_each_directory() {
        // autorewritten
        let t = tree(&[
            ("/c", "main"),
            ("/one/10.conf", "one-10\n"),
            ("/one/9.conf", "one-9"),
            ("/one/8.conf~", "no"),
            ("/two/1.conf", "two-1"),
        ]);
        t.dir("/two/0.conf");
        let sys = sys_of(&t);
        let read = |file: &str, dirs: &[&str]| with_dropins(&sys, file, dirs, ".conf");
        assert_eq!(read("/c", &["/one", "/none", "/two"]), "main\none-9\none-10\n\n\ntwo-1");
        assert_eq!(read("/none", &["/two"]), "\n\ntwo-1");
        assert_eq!(read("/none", &[]), "");
    }

    #[test]
    fn words_are_safe_for_the_dump() {
        // autorewritten
        let most = "x".repeat(64);
        for (text, found) in [
            (" de \n", "de"),
            ("\"de\"", "de"),
            ("'\"de'", "de"),
            ("\" de \"", ""),
            (&most, &most),
            (&format!("\"{most}\""), &most),
            (&format!("{most}x"), ""),
            ("a b", ""),
            ("d\u{e9}", ""),
            ("a\u{7}b", ""),
            ("\"\"", ""),
            ("", ""),
        ] {
            assert_eq!(word(text), some(found), "{text:?}");
        }
    }

    #[test]
    fn keymap_names_lose_directory_and_extensions() {
        // autorewritten
        for (path, name) in [
            ("/etc/keymap/de-latin1.bmap.gz", "de-latin1"),
            ("de-latin1.map", "de-latin1"),
            ("/usr/share/kbd/uk.map.gz", "uk"),
            ("own.kmap.gz", "own"),
            ("/boot/grub/layouts/de.gkb", "de"),
            ("de.noacc.kbd", "de.noacc"),
            ("de.gz.map", "de.gz"),
            ("fr", "fr"),
            ("/etc/keymap/", ""),
            (".map.gz", ""),
            ("a b.map", ""),
            ("", ""),
        ] {
            assert_eq!(keymap_name(path), some(name), "{path:?}");
        }
    }

    /// Each file on its own names the console's keymap, and one before it in the
    /// list hides it.
    #[test]
    fn linux_console_files_in_order() {
        // autorewritten
        let files = [
            ("/etc/vconsole.conf", "XKBLAYOUT=xx\nkeymap=yy\nKEYMAP=one\n", "one"),
            ("/etc/conf.d/keymaps", "KEYMAP=xx\nkeymap=\"two\"\n", "two"),
            ("/etc/rc.conf", "keymap=xx\nKEYMAP=three\n", "three"),
            ("/etc/sysconfig/keyboard", "KEYMAP=xx\nKEYTABLE=four.map.gz\n", "four"),
            ("/etc/conf.d/loadkmap", "KEYMAP=/etc/keymap/five.bmap.gz\n", "five"),
            ("/etc/rc.d/rc.keymap", "loadkeys six.map\n", "six"),
            ("/etc/default/keyboard", "KEYMAP=xx\nXKBLAYOUT=de\n", ""),
        ];
        let t = Tree::new("keyboard");
        let said = |t: &Tree| {
            let console = linux_console(&sys_of(t));
            assert_eq!(console.cmdline, None);
            (console.source, console.native)
        };
        assert_eq!(said(&t), (None, None));
        for (file, text, keymap) in files.iter().rev() {
            t.file(file, text);
            assert_eq!(said(&t), (some(file), some(keymap)));
        }
        // One that names none, or nothing fit for the dump, is passed over.
        for (vconsole, keymaps) in [("KEYMAP=\n", "keymap='a b'\n"), ("#KEYMAP=x\n", "keymap=d\u{e9}\n")] {
            t.file("/etc/vconsole.conf", vconsole)
                .file("/etc/conf.d/keymaps", keymaps);
            assert_eq!(said(&t), (some("/etc/rc.conf"), some("three")));
        }
    }

    #[test]
    fn slackwares_loadkeys_line() {
        // autorewritten
        for (script, keymap) in [
            (
                "#!/bin/sh\n# loadkeys us\nif [ -x /usr/bin/loadkeys ]; then\n /usr/bin/loadkeys uk.map\nfi\n",
                "];",
            ),
            ("  loadkeys -q -u /usr/share/kbd/de-latin1.map.gz\n", "de-latin1"),
            (
                "loadkeys\nloadkeys -d\nloadkeys d\u{e9}\nloadkeys fr\nloadkeys us\n",
                "fr",
            ),
            ("  # loadkeys fr\nunloadkeysx fr\n", ""),
        ] {
            let console = linux_console(&sys_of(&tree(&[("/etc/rc.d/rc.keymap", script)])));
            assert_eq!(console.native, some(keymap), "{script}");
            assert_eq!(console.source.is_some(), console.native.is_some());
        }
    }

    #[test]
    fn boot_cmdlines_are_the_boot_entries_own() {
        // autorewritten
        let t = tree(&[
            ("/proc/cmdline", "running"),
            ("/etc/kernel/cmdline", "kernel\nsecond\n"),
            (
                "/etc/default/grub",
                "GRUB_CMDLINE_LINUX_DEFAULT='quiet'\nGRUB_CMDLINE_LINUX=\"old\"\n",
            ),
            ("/etc/default/grub.d/a.cfg", "GRUB_CMDLINE_LINUX=\"new one\"\n"),
            ("/etc/default/grub.d/b.conf", "GRUB_CMDLINE_LINUX=no\n"),
            ("/efi/loader/entries/e.conf", "options e"),
            ("/boot/efi/loader/entries/f.conf", "options f"),
            (
                "/boot/loader/entries/a.conf",
                "title options\n  options a 1\noptions a 2\r\n#options no\n",
            ),
            ("/boot/loader/entries/a.conf.old", "options no\n"),
        ]);
        let lines = ["kernel\nsecond\n", "new one", "quiet", " a 1", " a 2", " e", " f"];
        assert_eq!(boot_cmdlines(&sys_of(&t)), lines);
        assert!(boot_cmdlines(&sys_of(&tree(&[]))).is_empty());
        // At most 64 entries of a directory, other files not counted.
        let t = Tree::new("keyboard");
        for i in 0..70 {
            t.file(&format!("/boot/loader/entries/{i}.conf"), format!("options {i}"))
                .file(&format!("/boot/loader/entries/{i}.bak"), "options no");
        }
        let lines = boot_cmdlines(&sys_of(&t));
        assert_eq!((lines.len(), lines[63].as_str()), (64, " 63"));
    }

    #[test]
    fn cmdline_keymap_when_the_entries_agree() {
        // autorewritten
        let cmdline = |files: &[(&str, &str)]| linux_console(&sys_of(&tree(files))).cmdline;
        let kernel = ("/etc/kernel/cmdline", "root=UUID=x rd.vconsole.keymap=uk quiet\n");
        let entry = (
            "/boot/loader/entries/arch.conf",
            "title Arch\noptions root=x vconsole.keymap=uk\n",
        );
        let grub = ("/etc/default/grub", "GRUB_CMDLINE_LINUX=\"vconsole.keymap=pl\"\n");
        assert_eq!(cmdline(&[("/proc/cmdline", "vconsole.keymap=fr")]), None);
        assert_eq!(cmdline(&[kernel]).as_deref(), Some("uk"));
        assert_eq!(cmdline(&[kernel, entry]).as_deref(), Some("uk"));
        assert_eq!(cmdline(&[kernel, entry, grub]), None);
        assert_eq!(cmdline(&[grub]).as_deref(), Some("pl"));
        // The last on a line counts, and only when it is fit for the dump.
        let last = |line| cmdline(&[("/etc/kernel/cmdline", line)]);
        assert_eq!(
            last("vconsole.keymap=a rd.vconsole.keymap=b xvconsole.keymap=c").as_deref(),
            Some("b")
        );
        assert_eq!(last("rd.vconsole.keymap=b vconsole.keymap=a").as_deref(), Some("a"));
        assert_eq!(last("vconsole.keymap=a vconsole.keymap="), None);
        // A later line of /etc/default/grub adds to it.
        let more = ("/etc/default/grub.d/a.cfg", "GRUB_CMDLINE_LINUX=\"$GRUB_CMDLINE_LINUX quiet\"\n");
        assert_eq!(cmdline(&[grub, more]).as_deref(), Some("pl"));
        // It is there beside the file's.
        let console = linux_console(&sys_of(&tree(&[kernel, ("/etc/vconsole.conf", "KEYMAP=de\n")])));
        assert_eq!(
            (console.source, console.native, console.cmdline),
            (some("/etc/vconsole.conf"), some("de"), some("uk"))
        );
    }

    #[test]
    fn other_systems_consoles() {
        // autorewritten
        const RC: &str = "/etc/rc.conf";
        const LOCAL: &str = "/etc/rc.conf.local";
        let said = |fam, files: &[(&str, &str)]| {
            let console = other_console(&sys_of(&tree(files)), fam);
            assert_eq!(console.cmdline, None);
            console.source.zip(console.native)
        };
        let found = |file: &str, keymap: &str| Some((file.to_string(), keymap.to_string()));
        let rc = (RC, "KEYMAP=xx\nkeymap=\"de.noacc.kbd\"\n");
        for fam in [Family::FreeBsd, Family::DragonFly] {
            let local = (LOCAL, "keymap=us.kbd\n");
            assert_eq!(said(fam, &[rc]), found(RC, "de.noacc"));
            assert_eq!(said(fam, &[rc, local]), found(LOCAL, "us"));
            assert_eq!(said(fam, &[local]), found(LOCAL, "us"));
            assert_eq!(said(fam, &[rc, (LOCAL, "keymap=\"\"\n")]), found(RC, "de.noacc"));
            assert_eq!(said(fam, &[]), None);
        }
        let netbsd = |conf| said(Family::NetBsd, &[("/etc/wscons.conf", conf)]);
        let last = "encoding us\n  encoding\tde.nodead x # sv\n#encoding fr\n";
        assert_eq!(netbsd(last), found("/etc/wscons.conf", "de.nodead"));
        let unfit = "encoding us\nencoding\nencoding d\u{e9}\nencodings fr\nsetvar x encoding pl\n";
        assert_eq!(netbsd(unfit), found("/etc/wscons.conf", "us"));
        assert_eq!(netbsd("font x\n"), None);
        let openbsd = |kbdtype| said(Family::OpenBsd, &[("/etc/kbdtype", kbdtype)]);
        assert_eq!(openbsd("\n sg us\n"), found("/etc/kbdtype", "sg"));
        assert_eq!(openbsd("us.swapctrlcaps"), found("/etc/kbdtype", "us.swapctrlcaps"));
        assert_eq!(openbsd("\n"), None);
        for fam in [Family::Haiku, Family::Redox, Family::Genode] {
            assert_eq!(said(fam, &[rc, ("/etc/kbdtype", "sg")]), None);
        }
    }

    #[test]
    fn illumos_console_from_svcprop() {
        // autorewritten
        const SVCPROP: &str = "svcprop -p keymap/layout svc:/system/keymap:default";
        for (answer, layout) in [
            (Some("US-English\nsecond\n"), "US-English"),
            (Some("\nGerman\n"), ""),
            (Some(""), ""),
            (None, ""),
        ] {
            let runner = FakeRunner::default();
            let runner = answer.map_or_else(FakeRunner::default, |a| runner.with(SVCPROP, a));
            let (sys, calls) = sys_with(&tree(&[]), runner);
            let console = other_console(&sys, Family::Illumos);
            assert_eq!(console.native, some(layout));
            assert_eq!(console.source, some(layout).and(some("svc:/system/keymap:default")));
            assert_eq!(*calls.borrow(), [SVCPROP]);
        }
    }

    // ---- 2: key files in the initramfs ------------------------------------------

    const KEYFILE: (&str, &str) = ("/crypto_keyfile.bin", "k");
    /// What a container's dm uuid and the boot entries name.
    const UUID: &str = "40c0ffee-6b0a-4d6c-9a2e-8f7e1d2c3b4a";

    /// pearOS's Calamares: the encrypt hook, `/crypto_keyfile.bin` in FILES, the
    /// container named by GRUB's cryptdevice=.
    #[test]
    fn encrypt_hook_key_of_pearos() {
        // autorewritten
        const CONF: &str = "MODULES=()\nBINARIES=()\nFILES=(/crypto_keyfile.bin)\n\
            HOOKS=(base udev autodetect microcode kms modconf block keyboard keymap consolefont plymouth encrypt \
            filesystems fsck)\n";
        const GRUB: &str = "GRUB_ENABLE_CRYPTODISK=y\nGRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=1:luks-1 \
            root=/dev/mapper/luks-1 splash loglevel=3'\n";
        let t = tree(&[
            ("/etc/mkinitcpio.conf", CONF),
            ("/etc/default/grub", GRUB),
            ("/proc/cmdline", "cryptdevice=a:b"),
        ]);
        let key = || encrypt_hook_key(&sys_of(&t)).map(|v| v.compact());
        let pearos = |present: bool| {
            Some(format!(
                r#"{{"file":"/crypto_keyfile.bin","present":{present},"cryptdevice":["UUID=1:luks-1"]}}"#
            ))
        };
        // Not on the disk when the dump was made: load says so.
        assert_eq!(key(), pearos(false));
        t.file(KEYFILE.0, KEYFILE.1);
        assert_eq!(key(), pearos(true));

        // mkinitcpio's configuration: a drop-in comes last, comments and quotes.
        for (dropin, there) in [
            ("FILES=()\n", false),
            ("HOOKS=(base sd-encrypt)\n", false),
            ("#FILES=()\n", true),
            (
                "FILES=( /x '/crypto_keyfile.bin' ) # /y\nHOOKS=\"udev encrypt\"\n",
                true,
            ),
            ("  FILES=(/crypto_keyfile.bin)\n\tHOOKS=(encrypt)\n", true),
            ("FILES=(/x # /crypto_keyfile.bin)\n", false),
        ] {
            t.file("/etc/mkinitcpio.conf.d/k.conf", dropin);
            assert_eq!(key(), pearos(true).filter(|_| there), "{dropin}");
        }
        remove(&t, "/etc/mkinitcpio.conf.d/k.conf");
        for conf in [
            "FILES=(/crypto_keyfile.bin)\nHOOKS=(base systemd autodetect block sd-encrypt filesystems)\n",
            "FILES=(/crypto_keyfile.bin)\n",
            "HOOKS=(base udev block encrypt filesystems)\n",
            "XFILES=(/crypto_keyfile.bin)\nHOOKS=(encrypt)\n",
            "",
        ] {
            t.file("/etc/mkinitcpio.conf", conf);
            assert_eq!(key(), None, "{conf}");
        }
        // The running kernel's command line says nothing.
        t.file("/etc/mkinitcpio.conf", CONF).file("/etc/default/grub", "");
        assert_eq!(key(), None);
    }

    /// cryptkey= names another file, or one on a device; cryptdevice= the
    /// container, or several, which load judges.
    #[test]
    fn encrypt_hook_key_from_the_command_line() {
        // autorewritten
        for (options, files, found) in [
            ("cryptdevice=a:b cryptkey=rootfs:/k", "/k", "/k a:b"),
            ("cryptkey=rootfs:/k cryptkey=rootfs:/k cryptdevice=a:b", "/k", "/k a:b"),
            ("cryptdevice=a:b cryptkey=rootfs:/k", KEYFILE.0, ""),
            ("cryptdevice=a:b cryptkey=rootfs:/k cryptkey=rootfs:/x", "/k /x", ""),
            (
                "cryptdevice=a:b cryptkey=LABEL=usb:vfat:/k",
                "/crypto_keyfile.bin /k",
                "",
            ),
            ("cryptdevice=a:b cryptkey=", KEYFILE.0, ""),
            ("cryptdevice= xcryptdevice=a:b", KEYFILE.0, ""),
            (
                "cryptdevice=c:d cryptdevice=a:b cryptdevice=c:d",
                KEYFILE.0,
                "/crypto_keyfile.bin c:d a:b",
            ),
        ] {
            let conf = format!("FILES=({files})\nHOOKS=(encrypt)\n");
            let grub = format!("GRUB_CMDLINE_LINUX=\"{options}\"\n");
            let t = tree(&[
                ("/etc/mkinitcpio.conf", &conf),
                ("/etc/kernel/cmdline", "quiet\n"),
                ("/etc/default/grub", &grub),
            ]);
            let said = encrypt_hook_key(&sys_of(&t)).map(|key| {
                let devices = key.arr_at(&["cryptdevice"]).iter().map(|d| d.as_str().unwrap());
                let all = std::iter::once(key.get_str("file").unwrap()).chain(devices);
                all.collect::<Vec<_>>().join(" ")
            });
            assert_eq!(said, some(found), "{options}");
        }
    }

    /// /etc/default/grub and its drop-ins are shell files: a later line can add to
    /// the one with cryptdevice=.
    #[test]
    fn encrypt_hook_key_of_a_command_line_that_grows() {
        const CONF: &str = "FILES=(/crypto_keyfile.bin)\nHOOKS=(encrypt)\n";
        const SETS: &str = "GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=a:b'\n";
        const ITSELF: &str = "GRUB_CMDLINE_LINUX_DEFAULT=\"$GRUB_CMDLINE_LINUX_DEFAULT nowatchdog\"\n";
        const OTHER: &str = "GRUB_CMDLINE_LINUX=\"cryptdevice=a:b\"\n\
            GRUB_CMDLINE_LINUX_DEFAULT=\"${GRUB_CMDLINE_LINUX} quiet\"\nGRUB_CMDLINE_LINUX=\n";
        for (grub, dropin, found) in [
            (format!("{SETS}{ITSELF}"), "", true),
            (SETS.to_string(), ITSELF, true),
            (
                "GRUB_CMDLINE_LINUX='quiet'\nGRUB_CMDLINE_LINUX+=' cryptdevice=a:b'\n".to_string(),
                "",
                true,
            ),
            (OTHER.to_string(), "", true),
            // What a later line replaces is gone.
            (SETS.to_string(), "GRUB_CMDLINE_LINUX_DEFAULT='nowatchdog'\n", false),
        ] {
            let t = tree(&[
                ("/etc/mkinitcpio.conf", CONF),
                ("/etc/default/grub", &grub),
                ("/etc/default/grub.d/a.cfg", dropin),
            ]);
            let key = encrypt_hook_key(&sys_of(&t)).map(|v| v.compact());
            let said = r#"{"file":"/crypto_keyfile.bin","present":false,"cryptdevice":["a:b"]}"#;
            assert_eq!(key.as_deref(), found.then_some(said), "{grub}{dropin}");
        }
    }

    #[test]
    fn initramfs_keyed_by_the_command_line_or_mkinitcpio() {
        // autorewritten
        const CMDLINE: &str = "/etc/kernel/cmdline";
        const CONF: &str = "/etc/mkinitcpio.conf";
        const DROPIN: &str = "/etc/mkinitcpio.conf.d/a.conf";
        for (path, text, keyed) in [
            (CMDLINE, "root=x rd.luks.key=/k\n", true),
            (CMDLINE, "x cryptkey=rootfs:/k\n", true),
            (CMDLINE, "xcryptkey=/k rd.luks.keyx=/k rd.luks.uuid=x\n", false),
            ("/proc/cmdline", "cryptkey=rootfs:/k\n", false),
            (CONF, "FILES=(/a \"/crypto_keyfile.bin\")\n", true),
            (DROPIN, "FILES=(/crypto_keyfile.bin)\n", true),
            (CONF, "FILES=(/crypto_keyfile.bin)\nFILES=(/etc/x)\n", false),
            (CONF, "#FILES=(/crypto_keyfile.bin)\n", false),
            (CONF, "BINARIES=(/crypto_keyfile.bin)\n", false),
            (CONF, "FILES=(/a\n/crypto_keyfile.bin)\n", false),
        ] {
            let t = tree(&[(path, text)]);
            assert_eq!(initramfs_keyed(&sys_of(&t)), keyed, "{path}: {text}");
        }
    }

    /// The `install_items` `MocaccinoOS`'s Calamares writes.
    const INSTALL: (&str, &str) = (
        "/etc/dracut.conf.d/calamares-luks.conf",
        "install_items+=\" /etc/crypttab /crypto_keyfile.bin \"\n",
    );
    const MOCACCINO: (&str, &str) = ("/etc/os-release", "NAME=x\nID=mocaccinoos\n");

    /// The system `dracut_key` is for, its container named by UUID.
    fn mocaccino() -> Tree {
        let grub = format!("GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid={UUID}'\n");
        tree(&[MOCACCINO, KEYFILE, ("/etc/default/grub", &grub)])
    }

    #[test]
    fn dracut_key_only_on_its_systems() {
        // autorewritten
        let t = mocaccino();
        t.file(INSTALL.0, INSTALL.1);
        for (os_release, there) in [
            ("ID=mocaccinoos\n", true),
            ("ID=\"openmamba\"\n", true),
            ("ID=fedora\nID_LIKE=mocaccinoos\n", false),
            ("ID=MocaccinoOS\n", false),
            ("NAME=mocaccinoos\n", false),
        ] {
            t.file("/etc/os-release", os_release);
            assert_eq!(dracut_key(&sys_of(&t)).is_some(), there, "{os_release}");
            assert_eq!(dracut_key_file(&sys_of(&t)).is_some(), there, "{os_release}");
        }
        remove(&t, "/etc/os-release");
        assert_eq!(dracut_key(&sys_of(&t)), None);
    }

    /// rd.luks.uuid= counts on a line that a drop-in adds to.
    #[test]
    fn dracut_key_of_a_command_line_that_grows() {
        let t = mocaccino();
        let add = "GRUB_CMDLINE_LINUX_DEFAULT=\"$GRUB_CMDLINE_LINUX_DEFAULT nowatchdog\"\n";
        t.file(INSTALL.0, INSTALL.1).file("/etc/default/grub.d/a.cfg", add);
        assert_eq!(dracut_key_file(&sys_of(&t)).as_deref(), Some(KEYFILE.0));
    }

    /// `install_items` as dracut has it once it has read its files: dracut.conf,
    /// then both directories' drop-ins by name, /etc's in place of /usr/lib's;
    /// `=` starts over, `+=` adds.
    #[test]
    fn dracut_key_conf_as_dracut_reads_it() {
        // autorewritten
        const ADD: &str = INSTALL.1;
        const RESET: &str = "install_items=\" /etc/crypttab \"\n";
        const ETC: &str = "/etc/dracut.conf.d";
        const LIB: &str = "/usr/lib/dracut/dracut.conf.d";
        let found = |files: &[(&str, &str, &str)]| {
            let t = mocaccino();
            for (dir, name, text) in files {
                t.file(&format!("{dir}/{name}"), text);
            }
            let key = dracut_key(&sys_of(&t)).map(|v| v.compact());
            let whole =
                format!(r#"{{"file":"/crypto_keyfile.bin","present":true,"luks_uuid":["{UUID}"],"opens":{{}}}}"#);
            assert!(key.as_ref().is_none_or(|k| *k == whole), "{key:?}");
            key.is_some()
        };
        assert!(found(&[(ETC, "calamares-luks.conf", ADD)]));
        assert!(found(&[(LIB, "50-key.conf", ADD)]));
        assert!(found(&[("/etc", "dracut.conf", ADD)]));
        assert!(!found(&[]));
        // By name, whichever directory: 9 before 10.
        assert!(!found(&[(ETC, "10-key.conf", ADD), (LIB, "90-reset.conf", RESET)]));
        assert!(found(&[(ETC, "10-key.conf", ADD), (LIB, "9-reset.conf", RESET)]));
        assert!(!found(&[(LIB, "9-key.conf", ADD), (ETC, "10-reset.conf", RESET)]));
        // /etc/dracut.conf comes first of all.
        assert!(!found(&[(ETC, "10-reset.conf", RESET), ("/etc", "dracut.conf", ADD)]));
        assert!(found(&[("/etc", "dracut.conf", RESET), (ETC, "10-key.conf", ADD)]));
        assert!(found(&[("/etc", "dracut.conf", "# none"), (ETC, "10-key.conf", ADD)]));
        // /etc's file shadows /usr/lib's of the same name.
        assert!(!found(&[(LIB, "50-key.conf", ADD), (ETC, "50-key.conf", "# masked\n")]));
        assert!(!found(&[(ETC, "key.conf.bak", ADD)]));
        let masked = mocaccino();
        masked
            .file(&format!("{LIB}/50-key.conf"), ADD)
            .symlink(&format!("{ETC}/50-key.conf"), "/dev/null");
        assert_eq!(dracut_key(&sys_of(&masked)), None);
        // The assignment itself.
        for (text, there) in [
            ("install_items+=/crypto_keyfile.bin", true),
            ("  install_items+=' /a /crypto_keyfile.bin' # x\r\n", true),
            ("install_items=\"/crypto_keyfile.bin\"\ninstall_items+=\" /a \"\n", true),
            ("install_items+=\" /a \" # /crypto_keyfile.bin\n", false),
            (
                "install_items +=/crypto_keyfile.bin\nxinstall_items=/crypto_keyfile.bin\n",
                false,
            ),
            ("install_optional_items+=/crypto_keyfile.bin\n", false),
            ("install_items+=/crypto_keyfile.bin.old\n", false),
        ] {
            assert_eq!(found(&[(ETC, "a.conf", text)]), there, "{text}");
        }
    }

    #[test]
    fn dracut_key_from_the_boot_entries() {
        // autorewritten
        const STANDARD: &str = "/crypto_keyfile.bin";
        let key = |options: &str| {
            let t = tree(&[MOCACCINO, KEYFILE, ("/etc/kernel/cmdline", options)]);
            t.file(
                "/etc/dracut.conf",
                "install_items+=\" /crypto_keyfile.bin /etc/k etc/k \"\n",
            );
            let sys = sys_of(&t);
            let key = dracut_key(&sys)?;
            let file = key.get_str("file").unwrap().to_string();
            assert_eq!(key.get("present"), Some(&Value::Bool(file == KEYFILE.0)));
            assert_eq!(key.get("opens").is_some(), file == KEYFILE.0);
            assert_eq!(dracut_key_file(&sys), (file == KEYFILE.0).then(|| file.clone()));
            let uuids = key.arr_at(&["luks_uuid"]).iter().map(|u| u.as_str().unwrap());
            Some((file, uuids.collect::<Vec<_>>().join(" ")))
        };
        let found = |file: &str, uuids: &str| Some((file.to_string(), uuids.to_string()));
        // Each container once, `luks-` taken off, case aside.
        assert_eq!(
            key("rd.luks.uuid=luks-ab rd.luks.uuid=AB rd.luks.uuid=cd"),
            found(STANDARD, "ab cd")
        );
        assert_eq!(key("rd.luks.name=cd=root rd.luks.uuid=ab"), found(STANDARD, "cd ab"));
        assert_eq!(key("rd.luks.name=luks-cd"), found(STANDARD, "cd"));
        assert_eq!(key("rd.luks.uuid= rd.luks.uuid=luks- rd.luks.name==x rd.luks=ab"), None);
        assert_eq!(key("root=x"), None);
        // rd.luks.key= names another file, when it is in the initramfs.
        assert_eq!(key("rd.luks.uuid=ab rd.luks.key=/etc/k"), found("/etc/k", "ab"));
        assert_eq!(
            key("rd.luks.uuid=ab rd.luks.key=/etc/k rd.luks.key=/etc/k"),
            found("/etc/k", "ab")
        );
        assert_eq!(key("rd.luks.uuid=ab rd.luks.key=/etc/k:"), found("/etc/k", "ab"));
        assert_eq!(key("rd.luks.uuid=ab rd.luks.key=/etc/k::x"), found("/etc/k", "ab"));
        for bad in [
            "/etc/k:/dev/sdb1",
            "/not-installed",
            "etc/k",
            "",
            "/etc/k rd.luks.key=/crypto_keyfile.bin",
        ] {
            assert_eq!(key(&format!("rd.luks.uuid=ab rd.luks.key={bad}")), None, "{bad}");
        }
    }

    /// `dracut_key`'s test of the key file KEY on a container, as `FakeRunner`
    /// is asked it.
    fn key_test(key: &str, guard: &str) -> String {
        let node = crate::lukscopy::fake_node("/dev/vda2");
        format!("cryptsetup open --test-passphrase --verbose --key-file={key} {guard}{node}")
    }

    /// A LUKS1 header with nothing but its magic and version.
    fn luks1_header() -> Vec<u8> {
        let mut header = vec![0; 4096];
        header[..8].copy_from_slice(b"LUKS\xba\xbe\0\x01");
        header
    }

    /// `mocaccino` with its container open on /dev/vda2, whose header is HEADER.
    fn mocaccino_open(version: u8, header: &[u8]) -> Tree {
        let t = mocaccino();
        let dm_uuid = format!("CRYPT-LUKS{version}-{}-luks-{UUID}\n", UUID.replace('-', ""));
        t.file(INSTALL.0, INSTALL.1)
            .file("/sys/block/dm-0/dm/uuid", dm_uuid)
            .file("/sys/block/dm-0/slaves/vda2", "")
            .file("/dev/vda2", header);
        t
    }

    /// What `dracut_key`'s `opens` says of the one container UUID.
    #[derive(Debug, PartialEq)]
    enum Opens {
        NoField,
        LeftOut,
        Is(Value),
    }

    const YES: Opens = Opens::Is(Value::Bool(true));
    const NO: Opens = Opens::Is(Value::Bool(false));
    const UNKNOWN: Opens = Opens::Is(Value::Null);

    fn opens(sys: &Sys) -> Opens {
        match dracut_key(sys).unwrap().get("opens") {
            None => Opens::NoField,
            Some(o) if o.as_object().unwrap().is_empty() => Opens::LeftOut,
            Some(o) => Opens::Is(o.get(UUID).unwrap().clone()),
        }
    }

    /// The key file is tried on the device under the container's open mapping,
    /// as root and where commands run.
    #[test]
    fn dracut_key_opens_says_what_cryptsetup_did() {
        // autorewritten
        let t = mocaccino_open(1, &luks1_header());
        let test = key_test(KEYFILE.0, "");
        let ask = |runner: FakeRunner| {
            let (sys, calls) = sys_with(&t, runner);
            let said = opens(&sys);
            assert_eq!(calls.borrow()[0], test);
            said
        };
        assert_eq!(ask(FakeRunner::default().with(&test, "")), YES);
        assert_eq!(ask(FakeRunner::default().exits(&test, 2)), NO);
        // Another failure, or no answer: never false.
        assert_eq!(ask(FakeRunner::default().exits(&test, 1)), UNKNOWN);
        assert_eq!(ask(FakeRunner::default()), UNKNOWN);
        // Not tried: no cryptsetup, not root, --sysroot; or no such file.
        let (sys, calls) = sys_with(&t, FakeRunner::default().without("cryptsetup"));
        assert_eq!(opens(&sys), Opens::NoField);
        assert!(calls.borrow().is_empty());
        let runner = FakeRunner::default().with(&test, "");
        let calls = runner.calls.clone();
        assert_eq!(opens(&Sys::new(t.root(), Box::new(runner), false)), Opens::NoField);
        assert!(calls.borrow().is_empty());
        assert_eq!(opens(&Sys::sysroot(t.root(), true)), Opens::NoField);
        // A container that isn't found is left out, not the next.
        let grub = t.p("/etc/default/grub");
        let cmdline = std::fs::read_to_string(&grub).unwrap();
        t.file(
            "/etc/default/grub",
            cmdline.replace("rd.luks", "rd.luks.uuid=ab rd.luks"),
        );
        assert_eq!(ask(FakeRunner::default().with(&test, "")), YES);
        remove(&t, KEYFILE.0);
        assert_eq!(opens(&sys_of(&t)), Opens::NoField);
    }

    /// A token's work is never taken for the key file's.
    #[test]
    fn dracut_key_opens_beside_a_token() {
        // autorewritten
        use crate::probe::luks::sample::{luks2, luks2_plain};
        let t = mocaccino_open(2, &luks2(UUID, ""));
        let plain = key_test(KEYFILE.0, "");
        let guarded = key_test(KEYFILE.0, "--disable-external-tokens ");
        // The one command run, and the warnings.
        let ask = |runner: FakeRunner, said: Opens| {
            let (sys, calls) = sys_with(&t, runner);
            assert_eq!(opens(&sys), said);
            (calls.borrow().join("\n"), sys.warnings().join("\n"))
        };
        let quiet = |call: &str| (call.to_string(), String::new());
        let warns = |call: &str, why: &str| (call.to_string(), why.to_string());
        let says = |text: &str| FakeRunner::default().with(&plain, "").with(&guarded, text);
        let own_slot = says("Key slot 1 unlocked.\nCommand successful.\n");
        assert_eq!(ask(own_slot, YES), quiet(&guarded));
        assert_eq!(ask(FakeRunner::default().exits(&guarded, 2), NO), quiet(&guarded));
        let tokens_slot = says("Key slot 0 unlocked.\nCommand successful.\n");
        let why = "/dev/vda2: cryptsetup's test of dracut's key file /crypto_keyfile.bin opened key slot 0, which a \
            token holds: whether it is a key of the container isn't known, and a restore gives it no keyslot by that";
        assert_eq!(ask(tokens_slot, UNKNOWN), warns(&guarded, why));
        let why = "/dev/vda2: cryptsetup's test of dracut's key file /crypto_keyfile.bin succeeded but didn't say \
            which key slot opened, and a token of the header holds one: whether it is a key of the container isn't \
            known, and a restore gives it no keyslot by that";
        assert_eq!(ask(says("Command successful.\n"), UNKNOWN), warns(&guarded, why));
        // An older cryptsetup without the option; the time limit: the test's own
        // warning, and no second one.
        let on_source = guarded.replace(crate::lukscopy::fake_node("/dev/vda2"), "/dev/vda2");
        let failed = FakeRunner::default().exits(&guarded, 1).exits(&on_source, 1);
        for (runner, why) in [(failed, "failed (exit 1)"), (FakeRunner::default(), "didn't finish")] {
            let (_, warning) = ask(runner, UNKNOWN);
            assert!(warning.contains(why) && !warning.contains('\n'), "{warning}");
        }
        // No token: no --disable-external-tokens, as for LUKS1.
        t.file("/dev/vda2", luks2_plain(UUID, ""));
        assert_eq!(ask(FakeRunner::default().with(&plain, ""), YES), quiet(&plain));
        // A header the dump can't read: nothing run.
        t.file("/dev/vda2", vec![0; 4096]);
        let why = "/dev/vda2: its LUKS header couldn't be read, so whether dracut's key file /crypto_keyfile.bin opens \
            it (and no token does) isn't known: a restore gives the key file no keyslot there";
        assert_eq!(ask(says(""), UNKNOWN), warns("", why));
    }

    /// The dump's record of key files tries each file once per device; its
    /// answer is taken before the header is even read.
    #[test]
    fn dracut_key_opens_takes_the_records_answer() {
        // autorewritten
        let t = mocaccino_open(1, &luks1_header());
        let test = key_test(KEYFILE.0, "");
        for (runner, said) in [
            (FakeRunner::default().with(&test, "Key slot 1 unlocked.\n"), YES),
            (FakeRunner::default().exits(&test, 2), NO),
        ] {
            t.file("/dev/vda2", luks1_header());
            let (sys, calls) = sys_with(&t, runner);
            let device = crate::lukscopy::Header::new(&sys, "/dev/vda2");
            crate::lukskeys::test_key(&sys, KEYFILE.0, &device, "1", &Value::Null);
            t.file("/dev/vda2", vec![0; 4096]);
            assert_eq!(opens(&sys), said);
            assert_eq!(*calls.borrow(), [test.as_str()]);
            assert!(sys.warnings().is_empty());
        }
    }

    /// Only a plain file is tried, as by the record: no link on its path, 1 byte
    /// to 8 MiB.
    #[test]
    fn dracut_key_opens_only_with_a_plain_file() {
        // autorewritten
        let t = mocaccino_open(1, &luks1_header());
        t.file("/etc/keys/real.bin", [7; 2048]);
        let ask = |key: &str, plain: bool| {
            let test = key_test(key, "");
            let (sys, calls) = sys_with(&t, FakeRunner::default().with(&test, ""));
            assert_eq!(dracut_key(&sys).unwrap().get("present"), Some(&Value::Bool(true)));
            assert_eq!(opens(&sys), if plain { YES } else { UNKNOWN });
            let warning = format!(
                "dracut's key file {key} isn't a plain file (a symbolic link on its path, empty, or over 8 MiB): \
                 whether it opens the containers rd.luks.uuid= names wasn't tried, and a restore gives it no keyslot"
            );
            assert_eq!(sys.warnings(), if plain { vec![] } else { vec![warning] });
            assert_eq!(calls.borrow().is_empty(), !plain);
        };
        ask(KEYFILE.0, true);
        t.symlink(KEYFILE.0, "etc/keys/real.bin");
        ask(KEYFILE.0, false);
        t.symlink(KEYFILE.0, &t.p("/etc/keys/real.bin").display().to_string());
        ask(KEYFILE.0, false);
        remove(&t, KEYFILE.0);
        t.file(KEYFILE.0, "");
        ask(KEYFILE.0, false);
        t.file(KEYFILE.0, vec![7; 9 << 20]);
        ask(KEYFILE.0, false);
        // A link above it.
        let grub = format!("GRUB_CMDLINE_LINUX='rd.luks.uuid={UUID} rd.luks.key=/etc/keys/real.bin'\n");
        t.file("/etc/default/grub", grub)
            .file("/etc/dracut.conf", "install_items+=/etc/keys/real.bin\n");
        ask("/etc/keys/real.bin", true);
        std::fs::rename(t.p("/etc/keys"), t.p("/etc/keys.real")).unwrap();
        t.symlink("/etc/keys", "keys.real");
        ask("/etc/keys/real.bin", false);
        // No container found: nothing to warn of.
        std::fs::remove_dir_all(t.p("/sys/block/dm-0")).unwrap();
        let sys = sys_of(&t);
        assert_eq!((opens(&sys), sys.warnings()), (Opens::LeftOut, vec![]));
    }

    /// A container that load finds a crypttab key for is left out: by the
    /// mapping's name or `UUID=`, never by another name of the device.
    #[test]
    fn dracut_key_opens_leaves_out_what_crypttab_keys() {
        // autorewritten
        let t = mocaccino_open(1, &luks1_header());
        t.file("/sys/block/dm-0/dm/name", format!("luks-{UUID}\n"));
        let test = key_test(KEYFILE.0, "");
        let ask = |crypttab: &str| {
            t.file("/etc/crypttab", crypttab);
            let (sys, calls) = sys_with(&t, FakeRunner::default().with(&test, ""));
            let said = opens(&sys);
            assert_eq!(calls.borrow().is_empty(), said == Opens::LeftOut, "{crypttab}");
            said
        };
        let upper = UUID.to_ascii_uppercase();
        for keyed in [
            format!("luks-{UUID} /dev/vda2 /etc/keys/root.key luks\n"),
            format!("cryptroot UUID={upper} /etc/keys/root.key luks\n"),
            format!("luks-{UUID} UUID={UUID} keyname luks,keyscript=decrypt_keyctl\n"),
        ] {
            assert_eq!(ask(&keyed), Opens::LeftOut, "{keyed}");
        }
        for unkeyed in [
            "cryptroot /dev/vda2 /etc/keys/root.key luks\n".to_string(),
            format!("cryptroot PARTUUID={UUID} /etc/keys/root.key luks\nother UUID={UUID}-x /k luks\n"),
            format!("luks-{UUID} UUID={UUID} none luks\n"),
            // The first line for it counts.
            format!("luks-{UUID} UUID={UUID} -\nagain UUID={UUID} /etc/keys/root.key\n"),
        ] {
            assert_eq!(ask(&unkeyed), YES, "{unkeyed}");
        }
        // Another container's key says nothing of the next one.
        let grub = format!("GRUB_CMDLINE_LINUX='rd.luks.uuid=ab rd.luks.uuid={UUID}'\n");
        t.file("/etc/default/grub", grub)
            .symlink("/dev/disk/by-uuid/ab", "../../vda2");
        assert_eq!(ask("other UUID=ab /etc/keys/root.key luks\n"), YES);

        let tab = value(&format!(
            r#"[{{"name": "x", "device": "UUID={UUID}", "key_file": "/k"}},
                {{"name": "", "device": "/a", "key_file": "/k"}},
                {{"name": "y", "device": "/dev/vda2", "key_file": "/k"}},
                {{"name": "z", "device": "/a", "key_file": null}}]"#
        ));
        let keys = |mapping, uuid| crypttab_keys_it(tab.as_array().unwrap(), mapping, uuid);
        assert!(keys(None, UUID) && keys(Some("other"), UUID) && keys(Some("y"), "ab"));
        assert!(!keys(Some("z"), "ab") && !keys(Some("other"), "ab"));
    }

    #[test]
    fn luks_devices_by_their_uuid() {
        // autorewritten
        let hex = UUID.replace('-', "");
        let t = tree(&[
            ("/sys/block/bcache0/slaves/vda9", ""),
            ("/sys/block/crypt0/dm/uuid", "CRYPT-LUKS2-0123abcd-other\n"),
            ("/sys/block/crypt0/slaves/vda8", ""),
            ("/sys/block/dm-0/dm/uuid", &format!("LVM-{hex}-x\n")),
            ("/sys/block/dm-0/slaves/vda1", ""),
            (
                "/sys/block/dm-1/dm/uuid",
                &format!("CRYPT-LUKS2-{}-root\n", hex.to_uppercase()),
            ),
            ("/sys/block/dm-1/dm/name", "root\n"),
            ("/sys/block/dm-1/slaves/vda2", ""),
        ]);
        let of = |uuid: &str| luks_device_of(&sys_of(&t), uuid);
        let open = Some(("/dev/vda2".to_string(), some("root")));
        assert_eq!(of(UUID), open);
        assert_eq!(of(&UUID.to_uppercase()), open);
        assert_eq!(of("40c0ffee"), None);
        remove(&t, "/sys/block/dm-1/dm/name");
        assert_eq!(of(UUID), Some(("/dev/vda2".to_string(), None)));
        t.file("/sys/block/dm-1/dm/uuid", format!("CRYPT-PLAIN-{hex}-root\n"));
        assert_eq!(of(UUID), None);
        t.file("/sys/block/dm-1/dm/uuid", format!("CRYPT-LUKS1-{hex}-root\n"));
        assert!(of(UUID).is_some());
        // Over two devices, it isn't said which: udev's link, with no mapping.
        t.file("/sys/block/dm-1/slaves/vda3", "");
        assert_eq!(of(UUID), None);
        let link = format!("/dev/disk/by-uuid/{UUID}");
        t.symlink(&link, "../../vda2");
        assert_eq!(of(UUID), Some((link, None)));
        // Not a UUID: no path is made of it.
        t.file("/dev/vda2", "").symlink("/dev/disk/by-uuid/xyz", "../../vda2");
        for bad in ["../../vda2", "", "xyz"] {
            assert_eq!(of(bad), None, "{bad}");
        }
    }

    // ---- 3: layouts and their names ---------------------------------------------

    #[test]
    fn console_names_in_xkbs() {
        // autorewritten
        use Family::{DragonFly, FreeBsd, Illumos, NetBsd, OpenBsd};
        for (fam, native, layout, variant) in [
            (None, "us", "us", ""),
            (None, "de-latin1", "de", ""),
            (None, "fr-latin1-nodeadkeys", "fr", "nodeadkeys"),
            (None, "de.kbd", "de", ""),
            (None, "us-dvorak-mac", "us", "dvorak"),
            (Some(FreeBsd), "de.noacc.kbd", "de", "nodeadkeys"),
            (Some(FreeBsd), "us.dvorak", "us", "dvorak"),
            // Linux's table is Linux's only.
            (Some(FreeBsd), "dvorak", "", ""),
            // The country's own variant stays.
            (Some(DragonFly), "swissfrench.noacc", "ch", "fr"),
            (Some(NetBsd), "de.nodead", "de", "nodeadkeys"),
            (Some(OpenBsd), "us.swapctrlcaps.metaesc.dvorak", "us", "dvorak"),
            (Some(OpenBsd), "sg.iopener.declk.nodead_off", "ch", ""),
            (Some(Illumos), "Swiss-German", "ch", ""),
            (Some(Illumos), "German.noacc", "", ""),
            (None, "zz-latin1", "", ""),
            (None, "-de", "", ""),
            (None, "", "", ""),
        ] {
            let xkb = (!layout.is_empty()).then(|| (named(layout, variant), None));
            assert_eq!(to_xkb(fam, native), xkb, "{fam:?} {native}");
        }
        // A part without a counterpart: said, the layout kept.
        for (fam, native, variant, parts) in [
            (Some(FreeBsd), "de.capsctrl.noacc.x.kbd", "nodeadkeys", "capsctrl.x"),
            (None, "de-x-y", "", "x.y"),
        ] {
            let note = format!(
                "the console keymap {native}'s {parts} has no XKB variant in bko-holt's table: the layout de is given \
                 without it"
            );
            assert_eq!(to_xkb(fam, native), Some((named("de", variant), Some(note))));
        }
    }

    /// Each row of the tables, by its layout and variant.
    #[test]
    fn name_tables_are_sound() {
        // autorewritten
        const LINUX: &str = "de:de-mobii de+nodeadkeys:de-latin1-nodeadkeys,de-nodeadkeys de+mac:mac-de-latin1 \
            de+mac_nodeadkeys:mac-de-latin1-nodeadkeys ch:sg,sg-latin1,sg-latin1-lk450 ch+fr:fr_CH,fr_CH-latin1 \
            fr+latin9:fr-latin9 fr+bepo:fr-bepo,fr-bepo-latin9 ca:cf br:br-abnt2,br-abnt jp:jp106 tr:trq tr+f:trf \
            cz:cz-us-qwertz cz+qwerty:cz-qwerty sk:sk-qwertz sk+qwerty:sk-qwerty pl:pl2 hu:hu101 it:it2 \
            ru:ru1,ru2,ru-ms si:slovene hr:croat ee:et ee+nodeadkeys:et-nodeadkeys latam:la-latin1 us+dvorak:dvorak \
            us+dvp:dvorak-programmer us+intl:us-acentos us+colemak:colemak us+mac:mac-us gb:uk se:sv-latin1,se-lat6 \
            is:is-latin1,is-latin1-us bg:bg_bds-utf8 by:by il:il ua:ua-utf gr:gr";
        const COUNTRIES: &str = "us:us,usenglish gb:uk,gb,british,ukenglish de:de,german at:at fr:fr,french \
            be:be,belgian ch:ch,sg,swissgerman ch+fr:sf,swissfrench es:es,spanish it:it,italian pt:pt,portuguese \
            br:br,brazilian nl:nl,dutch dk:dk,danish no:no,norwegian se:se,sv,swedish fi:fi,finnish is:is,icelandic \
            pl:pl,polish cz:cz,cs,czech sk:sk,slovak,slovakian hu:hu,hungarian ru:ru,russian ua:ua,ukrainian by:by \
            gr:gr,el,greek tr:tr,turkish,turkishq tr+f:turkishf jp:jp,japanese kr:kr,korean ca:ca,frca,frenchcanadian \
            ca+multix:canadianbilingual latam:la,latam,latinamerican ee:ee,estonian lt:lt,lithuanian lv:lv,latvian \
            si:si,slovene,slovenian hr:hr,croatian ro:ro,romanian bg:bg,bulgarian mk:mk,macedonian il:il,hebrew \
            ara:ara,arabic";
        const VARIANT_WORDS: &str = "us+nodeadkeys:nodeadkeys,noacc,nodead us+dvorak:dvorak us+colemak:colemak \
            us+mac:macbook,mac us+intl:intl us+fr:fr \
            us:acc,iso,iso2,iso5,latin1,latin2,latin9,latin0,utf8,utf,cp850,cp437,cp866,koi8r,koi8u,pc,kbd,std";
        // How many names ROWS have; each gives what it stands under.
        let names = |rows: &str, fam: Option<Family>, before: &str| {
            let mut count = 0;
            for row in rows.split_whitespace() {
                let (xkb, names) = row.split_once(':').unwrap();
                let (layout, variant) = xkb.split_once('+').unwrap_or((xkb, ""));
                for name in names.split(',') {
                    let native = before.to_string() + name;
                    let native = if fam.is_none() { native } else { native.to_uppercase() };
                    assert_eq!(to_xkb(fam, &native), Some((named(layout, variant), None)), "{name}");
                    count += 1;
                }
            }
            count
        };
        assert_eq!(names(LINUX, None, ""), LINUX_TABLE.len());
        assert_eq!(names(COUNTRIES, Some(Family::Illumos), ""), WORDS.len());
        assert_eq!(names(VARIANT_WORDS, Some(Family::FreeBsd), "us."), VARIANTS.len());
    }

    #[test]
    fn xkb_lists_and_names() {
        // autorewritten
        assert_eq!(key("Swiss_French-ISO \u{c9}"), "swissfrenchiso \u{e9}");
        for (name, fine) in [
            ("mac_nodeadkeys", true),
            ("us-2", true),
            (&"x".repeat(32), true),
            (&"x".repeat(33), false),
            ("DE", false),
            ("de us", false),
            ("d\u{e9}", false),
            ("", false),
        ] {
            assert_eq!(xkb_name(name), fine, "{name}");
        }
        // As `sources`' names: layout+variant, blanks between.
        for (layouts, variants, all) in [
            ("de,us", "nodeadkeys,", "de+nodeadkeys us"),
            (" de , us ", " , intl ", "de us+intl"),
            ("de,us", "nodeadkeys", "de+nodeadkeys us"),
            ("de", "Bad!,x", "de"),
            // A bad layout is left out with its own variant.
            ("us,DE,,fr", "a,b,c,d", "us+a fr+d"),
            ("", "x", ""),
        ] {
            let all: Vec<Xkb> = all
                .split_whitespace()
                .map(|x| x.split_once('+').map_or_else(|| named(x, ""), |(l, v)| named(l, v)))
                .collect();
            assert_eq!(pairs(layouts, Some(variants)), all, "{layouts} {variants}");
            let first = first_xkb(layouts, Some(variants));
            assert_eq!(first.as_ref(), all.first(), "{layouts} {variants}");
        }
        assert_eq!(pairs("de,us", None), [named("de", ""), named("us", "")]);
        assert_eq!(first_xkb("DE,us", None), None);
    }

    /// The X11 default from each file on its own, one before it in the list
    /// hiding it.
    #[test]
    fn x11_files_in_order() {
        // autorewritten
        const XORG: &str = "Option \"XkbLayout\" \"@\"\n";
        const SHELL: &str = "XkbLayout=xx\nXKBLAYOUT=@\n";
        let linux = [
            ("/etc/X11/xorg.conf.d/00-keyboard.conf", XORG),
            ("/etc/X11/xorg.conf.d/10-keyboard.conf", XORG),
            ("/etc/X11/xorg.conf", XORG),
            ("/etc/default/keyboard", SHELL),
            ("/etc/vconsole.conf", SHELL),
            ("/etc/sysconfig/keyboard", "XKBLAYOUT=xx\nXkbLayout=@\n"),
        ];
        let bsd = [
            ("/usr/local/etc/X11/xorg.conf.d/a.conf", XORG),
            ("/etc/X11/xorg.conf.d/a.conf", XORG),
            ("/usr/local/etc/X11/xorg.conf", XORG),
            ("/etc/X11/xorg.conf", XORG),
        ];
        for (fam, files) in [
            (None, &linux[..]),
            (Some(Family::FreeBsd), &bsd),
            (Some(Family::Illumos), &bsd),
        ] {
            let t = tree(&[("/etc/X11/xorg.conf.d/no.conf.bak", "Option \"XkbLayout\" \"xx\"\n")]);
            assert!(xkb(&sys_of(&t), fam).is_none());
            for (i, (file, text)) in files.iter().enumerate().rev() {
                t.file(file, text.replace('@', &format!("l{i}")));
                let conf = xkb(&sys_of(&t), fam).unwrap();
                assert_eq!(
                    (conf.source.as_str(), conf.layout),
                    (*file, some(&format!("l{i}"))),
                    "{fam:?}"
                );
            }
            assert!(xkb(&sys_of(&t), Some(Family::Haiku)).is_none());
        }
        // Linux's own files say nothing elsewhere, nor /usr/local's on Linux.
        let t = tree(&[linux[3], linux[4], linux[5]]);
        assert!(xkb(&sys_of(&t), Some(Family::FreeBsd)).is_none());
        let t = tree(&[bsd[0], bsd[2]]);
        assert!(xkb(&sys_of(&t), None).is_none());
    }

    #[test]
    fn x11_settings_in_each_form() {
        // autorewritten
        let of = |file: &str, text: &str| {
            let conf = xkb(&sys_of(&tree(&[(file, text)])), None)?;
            let all = [conf.model, conf.layout, conf.variant, conf.options];
            Some(all.map(|v| v.unwrap_or_else(|| "-".to_string())).join(" "))
        };
        let whole = "Section \"InputClass\"\n Option \"XkbLayout\" \"de,us\"\n\tOption \"xkbmodel\"  \"pc105\" # x\n \
            Option \"XKBVARIANT\" \"nodeadkeys,\"\n Option \"XkbOptions\" \" grp:x \"\nEndSection\n";
        for (text, found) in [
            (whole, "pc105 de,us nodeadkeys, grp:x"),
            ("Option \"XkbLayout\" \"de\"\nOption \"XkbLayout\" \"fr\"\n", "- fr - -"),
            ("Option \"XkbLayout\" \"de\n", "- de - -"),
            ("Option \"XkbVariant\" \"x\"\n", ""),
            ("#Option \"XkbLayout\" \"de\"\n", ""),
            ("NoOption \"XkbLayout\" \"de\"\n", ""),
            ("Option \"XkbLayout\"\n", ""),
            ("Option \"XkbLayout\" \"\"\n", ""),
            ("Option \"XkbLayout\" \"de\"\nOption \"XkbLayout\" \"a b\"\n", ""),
        ] {
            assert_eq!(of("/etc/X11/xorg.conf", text), some(found), "{text}");
        }
        for (file, prefix) in [
            ("/etc/default/keyboard", "XKB"),
            ("/etc/vconsole.conf", "XKB"),
            ("/etc/sysconfig/keyboard", "Xkb"),
        ] {
            let keys = ["Model", "Layout", "Variant", "Options"];
            let keys = keys.map(|k| {
                if prefix == "XKB" {
                    k.to_uppercase()
                } else {
                    k.to_string()
                }
            });
            for (values, found) in [
                (["m", "l", "v", "o"], "m l v o"),
                (["", "l", "a b", ""], "- l - -"),
                (["m", "", "v", "o"], ""),
            ] {
                let lines = keys.iter().zip(values).map(|(k, v)| format!("{prefix}{k}=\"{v}\"\n"));
                assert_eq!(of(file, &lines.collect::<Vec<_>>().concat()), some(found));
            }
        }
    }

    // ---- 4: who asks ------------------------------------------------------------

    #[test]
    fn labels_for_why() {
        // autorewritten
        for (text, safe) in [
            (" a b ", "a b"),
            ("", "?"),
            ("d\u{e9}", "?"),
            ("a\tb", "?"),
            (&"x".repeat(65), "?"),
        ] {
            assert_eq!(shown(text), safe);
        }
        assert_eq!(shown(&"x".repeat(64)), "x".repeat(64));
        let asks: Vec<Ask> = ["a", "b\n?", "c", "\u{e9}", "e", "f"]
            .map(|l| Ask::label(l.to_string()))
            .into();
        assert_eq!(names(&asks), "a, ?, c, ? and 2 more");
        assert_eq!(names(&asks[..5]), "a, ?, c, ? and 1 more");
        assert_eq!(names(&asks[..4]), "a, ?, c, ?");
        assert_eq!(names(&asks[..1]), "a");
        assert_eq!(names(&[]), "");
        assert_eq!(us(), Some(named("us", "")));
    }

    #[test]
    fn devices_of_the_dump() {
        // autorewritten
        let storage = value(
            r#"{"disks": [{"name": "sda", "partitions": [{"name": "sda1", "content": null}, {"content": {}}]},
                          {"partitions": [{"name": "sdb1", "content": {"type": "x"}}]}],
                "dm_devices": [{"name": "dm-0", "slaves": ["sda1", 7, "sdb1"],
                                "dm": {"target": "crypt", "dm_name": "root", "luks_uuid": "u"}},
                               {"name": "dm-1", "dm": {"target": "linear", "dm_name": "lv", "luks_uuid": "u"}}],
                "md_arrays": [{"name": "md0"}], "loop_devices": [{"name": "loop0"}],
                "other_devices": [{"name": "nbd0"}], "softraid_volumes": [{"name": "sd1"}]}"#,
        );
        let devs = devices(&storage);
        let names: Vec<&str> = devs.iter().map(|d| d.name).collect();
        assert_eq!(names, ["sda", "sda1", "sdb1", "dm-0", "dm-1", "md0", "loop0", "nbd0"]);
        assert!(devs[1].content.is_none() && devs[2].content.is_some());
        assert_eq!(
            (&devs[3].slaves[..], devs[3].crypt, devs[3].luks_uuid),
            (&["sda1", "sdb1"][..], Some("root"), Some("u"))
        );
        assert_eq!(
            (devs[4].slaves.len(), devs[4].crypt, devs[4].luks_uuid),
            (0, None, None)
        );
        assert!(devices(&value("{}")).is_empty());
    }

    #[test]
    fn what_a_mount_sits_on() {
        // autorewritten
        let storage = value(
            r#"{"disks": [{"name": "a", "content": {"type": "btrfs", "uuid": "1"}},
                          {"name": "b", "content": {"type": "btrfs", "uuid": "1"}},
                          {"name": "c", "content": {"type": "btrfs", "uuid": "2"}},
                          {"name": "d", "content": {"type": "bcachefs", "uuid": "1"}},
                          {"name": "e", "content": {"type": "ext4", "uuid": "1"}},
                          {"name": "f", "content": {"type": "zfs_member", "pool_name": "tank"}},
                          {"name": "g", "content": {"type": "zfs_member", "pool_name": "tank"}}, {"name": "h"}],
                "mounts": [{"target": "/", "device": "e"}, {"target": "/", "device": "a", "fstype": "btrfs"},
                           {"target": "/bc", "device": "d"}, {"target": "/ext", "device": "e"},
                           {"target": "/gone", "device": "z"}, {"target": "/net", "source": "x:/y", "device": null},
                           {"target": "/z", "source": "tank/a/b", "fstype": "zfs", "device": "e"},
                           {"target": "/odd", "fstype": "zfs"}]}"#,
        );
        let devs = devices(&storage);
        let at = |target| mounted(&storage, &devs, target);
        // The last mount at a place covers the others.
        assert_eq!(at("/"), Some((vec!["a", "a", "b"], None)));
        assert_eq!(at("/bc"), Some((vec!["d", "d"], None)));
        assert_eq!(at("/ext"), Some((vec!["e"], None)));
        assert_eq!(at("/gone"), Some((vec!["z"], None)));
        assert_eq!(at("/net"), Some((vec![], None)));
        assert_eq!(at("/z"), Some((vec!["f", "g"], Some("tank/a/b"))));
        assert_eq!(at("/odd"), Some((vec![], None)));
        assert_eq!(at("/usr"), None);
    }

    /// The labels of who asks early, late and for /boot, as "a b | c | d".
    fn who(storage: &str, keyed: bool) -> String {
        let asks = linux_asks(&value(storage), keyed);
        assert_eq!(asks.boot_encrypted, asks.no_root || !asks.boot.is_empty());
        let labels = |asks: &[Ask]| asks.iter().map(|a| a.label.as_str()).collect::<Vec<_>>().join(" ");
        [&asks.early, &asks.late, &asks.boot].map(|a| labels(a)).join("|")
    }

    #[test]
    fn containers_are_placed_by_what_is_on_them() {
        // autorewritten
        assert_eq!(who(&luks_root(), false), "cryptroot||");
        assert_eq!(who(&luks_boot(), false), "cryptroot||cryptroot");
        assert_eq!(who(&luks_root_and_home(), false), "cryptroot|home_crypt|");
        assert_eq!(who(&luks_home(), false), "|home_crypt|");
        // /usr is mounted by the initramfs too; /home isn't.
        assert_eq!(
            who(&storage("", &[("/", "vda3"), ("/usr", "dm-1")], ""), false),
            "home_crypt||"
        );
        assert_eq!(who(&storage("", &[("/", "vda3"), ("/home", "dm-1")], ""), false), "||");
        // A container for /boot alone.
        assert_eq!(
            who(&storage(HOME, &[("/", "vda3"), ("/boot", "dm-1")], ""), false),
            "|home_crypt|home_crypt"
        );
        // The initramfs's key counts only where crypttab names no container.
        assert_eq!(who(&luks_boot(), true), "||cryptroot");
        assert_eq!(who(&storage(ROOT, &[("/", "dm-0")], ""), true), "cryptroot||cryptroot");

        // Down through LVM, md and a loop in the dump.
        let deep = r#"{"mounts": [{"target": "/", "device": "dm-9"}],
            "disks": [{"name": "sda"}, {"name": "sdb"}],
            "dm_devices": [{"name": "dm-9", "slaves": ["dm-8", "dm-9"], "dm": {"target": "linear", "dm_name": "root"}},
                           {"name": "dm-8", "slaves": ["md0"], "dm": {"target": "crypt", "dm_name": "pv"}},
                           {"name": "dm-7", "slaves": ["sda"], "dm": {"target": "crypt", "dm_name": "a"}},
                           {"name": "dm-6", "slaves": ["sdb"], "dm": {"target": "crypt", "dm_name": "other"}}],
            "md_arrays": [{"name": "md0", "slaves": ["dm-7", "dm-9"]}]}"#;
        assert_eq!(who(deep, false), "pv a||pv a");
    }

    /// Devices are followed down 512 deep.
    #[test]
    fn containers_are_looked_for_so_far() {
        // autorewritten
        let depth = |crypt: usize| {
            let device = |i: usize| {
                let target = if i == crypt { "crypt" } else { "linear" };
                format!(
                    r#"{{"name": "dm-{i}", "slaves": ["dm-{}"], "dm": {{"target": "{target}", "dm_name": "luks"}}}}"#,
                    i + 1
                )
            };
            let devices: Vec<String> = (0..600).map(device).collect();
            let mounts = r#"[{"target": "/", "device": "dm-0"}]"#;
            who(
                &format!(r#"{{"mounts": {mounts}, "dm_devices": [{}]}}"#, devices.join(", ")),
                false,
            )
        };
        assert_eq!(depth(511), "luks||luks");
        assert_eq!(depth(512), "||");
    }

    #[test]
    fn crypttab_lines_that_ask() {
        // autorewritten
        let line = |fields: &str| storage(&format!("{{{fields}}}"), &[("/", "vda3")], "");
        for (fields, asked) in [
            (r#""name": "data""#, "|data|"),
            (r#""name": "data", "key_file": null, "options": []"#, "|data|"),
            (r#""name": "data", "key_file": " none ""#, "|data|"),
            (r#""name": "data", "key_file": "-""#, "|data|"),
            (r#""name": "data", "key_file": """#, "|data|"),
            (r#""name": "data", "options": ["luks", "initramfs"]"#, "data||"),
            (r#""key_file": null"#, "|?|"),
            // A key file, random keys, not at start-up.
            (
                r#""name": "data", "key_file": "/etc/keys/data.key", "options": ["luks"]"#,
                "||",
            ),
            (
                r#""name": "cryptswap", "key_file": "/dev/urandom", "options": ["swap", "initramfs"]"#,
                "||",
            ),
            (
                r#""name": "backup", "key_file": null, "options": ["luks", "noauto"]"#,
                "||",
            ),
        ] {
            assert_eq!(who(&line(fields), false), asked, "{fields}");
        }
        // For the container under /, by its name or its device: the initramfs's,
        // and not asked again as one crypttab doesn't name.
        let root = |fields: &str| {
            who(
                &storage(&format!("{{{fields}}}"), &[("/", "dm-0"), ("/boot", "vda1")], ""),
                false,
            )
        };
        assert_eq!(root(r#""name": "cryptroot""#), "cryptroot||");
        assert_eq!(root(r#""name": "root", "resolves_to": "vda2""#), "root||");
        assert_eq!(root(r#""name": "root", "resolves_to": "vda2", "key_file": "/k""#), "||");
        assert_eq!(
            root(r#""name": "root", "resolves_to": "vda2", "options": ["noauto"]"#),
            "||"
        );
        assert_eq!(root(r#""name": "data", "resolves_to": "vdb1""#), "cryptroot|data|");
        assert_eq!(root(r#""name": "data""#), "cryptroot|data|");
        // Each line for itself.
        let lines =
            format!(r#"{{"name": "a", "options": ["noauto"]}}, {HOME}, {{"name": "b", "key_file": "/k"}}, {ROOT}"#);
        let lines = storage(&lines, &[("/", "dm-0"), ("/boot", "vda1")], "");
        assert_eq!(who(&lines, false), "cryptroot|home_crypt|");
    }

    #[test]
    fn zfs_keys_that_ask() {
        // autorewritten
        let on = |root: &str, datasets: &str| who(&storage("", &[("/", root)], datasets), false);
        let dataset = |name: &str, root: &str, location: &str| {
            format!(r#"{{"name": "{name}", "encryptionroot": "{root}", "keylocation": "{location}"}}"#)
        };
        let child = dataset("rpool/ROOT", "rpool", "none");
        let tank = dataset("tank/secret", "tank/secret", "prompt");
        let all = |location: &str| [dataset("rpool", "rpool", location), child.clone(), tank.clone()].join(", ");
        assert_eq!(on("rpool/ROOT", &all("prompt")), "ZFS rpool|ZFS tank/secret|");
        assert_eq!(on("rpool/ROOT", &all("file:///etc/zfs/rpool.key")), "|ZFS tank/secret|");
        let keystore = "file:///run/keystore/rpool/system.key";
        assert_eq!(
            on("rpool/ROOT", &all(keystore)),
            "the keystore of rpool|ZFS tank/secret|"
        );
        let nested = [dataset("rpool/ROOT", "rpool/ROOT", keystore), tank.clone()].join(", ");
        assert_eq!(on("rpool/ROOT", &nested), "the keystore of rpool|ZFS tank/secret|");
        assert_eq!(on("vda3", &all("prompt")), "|ZFS rpool ZFS tank/secret|");
        assert_eq!(on("rpool/other", &all("prompt")), "|ZFS rpool ZFS tank/secret|");
        // /usr's key is the initramfs's too, whether / has one or not.
        let mounts = [("/", "rpool/ROOT"), ("/usr", "tank/secret")];
        let usr = |datasets: &str| who(&storage("", &mounts, datasets), false);
        assert_eq!(usr(&all("prompt")), "ZFS rpool ZFS tank/secret||");
        assert_eq!(usr(&tank), "ZFS tank/secret||");
        // The pool itself on a container.
        let on_luks = r#"{"mounts": [{"target": "/", "source": "rpool/ROOT", "fstype": "zfs"}],
            "dm_devices": [{"name": "dm-0", "slaves": ["sda"], "content": {"type": "zfs_member", "pool_name": "rpool"},
                            "dm": {"target": "crypt", "dm_name": "luks"}}]}"#;
        assert_eq!(who(on_luks, false), "luks||luks");
    }

    #[test]
    fn a_dump_without_a_root() {
        // autorewritten
        let luks = r#"{"disks": [{"partitions": [{"content": {"type": "crypto_LUKS"}}]}], "crypttab": []}"#;
        let zfs = r#"{"zfs": {"tools": {"datasets": [{"name": "a", "keylocation": "prompt"}]}}}"#;
        let none = r#"{"type": "ext4", "x": ["crypto_LUKS", "prompt"], "y": {"keylocation": "none", "z": "prompt"}}"#;
        assert_eq!(who(r#"{"crypttab": [{"name": "x"}]}"#, false), "crypttab's entries||");
        assert_eq!(who(luks, true), "a LUKS container||");
        assert_eq!(who(zfs, false), "a ZFS key read at a prompt||");
        assert_eq!(who(none, false), "||");
        let asks = linux_asks(&value(PLAIN), false);
        assert_eq!((asks.no_root, asks.boot_encrypted), (true, true));
        assert!(!linux_asks(&value(&luks_root()), false).no_root);
    }

    /// ASKS, each "kind name uuid device at: label", `-` for none.
    fn ask_lines(asks: &[Ask]) -> Vec<String> {
        // autorewritten
        let line = |a: &Ask| {
            let fields = [
                Some(a.kind),
                a.name.as_deref(),
                a.uuid.as_deref(),
                a.device.as_deref(),
                a.at,
            ];
            format!("{}: {}", fields.map(|f| f.unwrap_or("-")).join(" "), a.label)
        };
        asks.iter().map(line).collect()
    }

    /// What names a container in `prompts`.
    #[test]
    fn asks_name_their_container() {
        // autorewritten
        let late = |crypttab: &str, from: &str, to: &str| {
            let text = storage(crypttab, &[("/", "vda3")], "").replace(from, to);
            ask_lines(&linux_asks(&value(&text), false).late).concat()
        };
        let home = format!("luks home_crypt {UUID_B} vdb1 -: home_crypt");
        assert_eq!(late(HOME, "", ""), home);
        // The mapping's own LUKS UUID before the device's.
        let mapping = r#""dm_name": "home_crypt""#;
        let own = late(HOME, mapping, &format!(r#"{mapping}, "luks_uuid": "ab""#));
        assert_eq!(own, "luks home_crypt ab vdb1 -: home_crypt");
        // On two devices: the first.
        assert_eq!(late(HOME, r#"["vdb1"]"#, r#"["vdb1", "vda2"]"#), home);
        // Not open: crypttab's device and its UUID, or `UUID=`.
        assert_eq!(late(HOME, mapping, r#""dm_name": "other""#), home);
        for (line, ask) in [
            (
                r#""name": "data", "device": "UUID=1111-2222""#,
                "luks data 1111-2222 - -: data",
            ),
            (
                r#""name": "data", "device": "UUID=11", "resolves_to": "vda1""#,
                "luks data 11 vda1 -: data",
            ),
            (r#""name": "data", "device": "/dev/sdz""#, "luks data - - -: data"),
            // A name that isn't one word is null, never copied raw.
            (
                r#""name": "a b", "device": "UUID=a b", "resolves_to": "x y""#,
                "luks - - - -: a b",
            ),
        ] {
            assert_eq!(late(&format!("{{{line}}}"), "", ""), ask);
        }
        // Ubuntu's keystore, closed and open.
        let keystore = r#"{"name": "rpool", "keylocation": "file:///run/keystore/rpool/k", "encryptionroot": "rpool"}"#;
        let closed = storage("", &[("/", "rpool")], keystore);
        let early = |text: &str| ask_lines(&linux_asks(&value(text), false).early).concat();
        assert_eq!(early(&closed), "luks keystore-rpool - - -: the keystore of rpool");
        assert_eq!(
            early(&closed.replace("home_crypt", "keystore-rpool")),
            format!("luks keystore-rpool {UUID_B} vdb1 -: the keystore of rpool")
        );

        let asks = [Ask::label("x y".to_string()), Ask::zfs("a/b"), Ask::zfs("a b")];
        assert_eq!(
            ask_lines(&asks),
            [" - - - -: x y", "zfs a/b - - -: ZFS a/b", "zfs - - - -: ZFS a b"]
        );
    }

    #[test]
    fn geli_providers_a_passphrase_unlocks() {
        // autorewritten
        const LOADERS: &str = "geli ada0p4 - ada0p4 -: ada0p4";
        const SYSTEMS: &str = "geli ada0p4 - ada0p4 system: ada0p4";
        let one = |fields: &str| ask_lines(&geli_asks(&value(&format!(r#"{{"x": [{{"y": {{{fields}}}}}]}}"#))));
        let geli = |rest: &str| one(&format!(r#""name": "ada0p4", "content": {{"type": "geli"}}{rest}"#));
        assert_eq!(geli(""), [LOADERS]);
        assert_eq!(geli(r#", "geli": {"keyed_by": "passphrase"}"#), [LOADERS]);
        let both = r#", "geli": {"keyed_by": "both", "flags": ["BOOT", "GELIBOOT"]}"#;
        assert_eq!(geli(both), [LOADERS]);
        assert_eq!(geli(&both.replace("GELIBOOT", "x")), [SYSTEMS]);
        assert_eq!(geli(r#", "geli": {"flags": []}"#), [SYSTEMS]);
        assert!(geli(&both.replace("both", "keyfile")).is_empty());
        assert!(one(r#""name": "ada0p4", "content": {"type": "ufs"}, "geli": {"keyed_by": "both"}"#).is_empty());
        let unnamed = one(r#""name": "a b", "content": {"type": "geli"}"#);
        assert_eq!(unnamed, ["geli - - - -: a GELI provider"]);
        // A provider before those in it, and those as they come.
        let nested = r#""name": "a", "content": {"type": "geli"}, "b": {"name": "b", "content": {"type": "geli"}},
            "c": [{"name": "c", "content": {"type": "geli"}}]"#;
        assert_eq!(one(nested), ["geli a - a -: a", "geli b - b -: b", "geli c - c -: c"]);
    }

    #[test]
    fn softraid_volumes_a_passphrase_unlocks() {
        // autorewritten
        const VOLUMES: &str = r#"
            {"name": "sd1", "duid": "d1",
             "softraid": {"level": "CRYPTO", "key": "passphrase", "chunks": ["sd0a", "x"]}},
            {"name": "sd2", "duid": "d2", "softraid": {"level": "RAID1C", "chunks": ["sd3a"]}},
            {"name": "sd3", "softraid": {"level": "CRYPTO", "key": "keydisk"}},
            {"name": "sd4", "softraid": {"level": "RAID1", "key": "passphrase"}}"#;
        const SD1: &str = "softraid sd1 d1 sd0a -: sd1";
        const SD2: &str = "softraid sd2 d2 sd3a -: sd2";
        let asks = |mounts: &[(&str, &str)]| {
            let mount = |(target, device): &(&str, &str)| format!(r#"{{"target": "{target}", "device": "{device}"}}"#);
            let mounts = mounts.iter().map(mount).collect::<Vec<_>>().join(", ");
            let text = format!(r#"{{"mounts": [{mounts}], "softraid_volumes": [{VOLUMES}]}}"#);
            ask_lines(&softraid_asks(&value(&text)))
        };
        // No / in the dump: each.
        assert_eq!(asks(&[]), [SD1, SD2]);
        assert_eq!(asks(&[("/usr", "sd1a")]), [SD1, SD2]);
        // boot asks for /'s only.
        assert_eq!(asks(&[("/", "sd2a")]), [SD2]);
        assert_eq!(asks(&[("/", "sd1a"), ("/", "sd2p")]), [SD2]);
        assert!(asks(&[("/", "sd3a")]).is_empty());
        assert!(asks(&[("/", "sd0a")]).is_empty());
        let unnamed = softraid_asks(&value(r#"[{"softraid": {"level": "CRYPTO"}}]"#));
        assert_eq!(ask_lines(&unnamed), ["softraid - - - -: a softraid volume"]);
    }

    /// The places on recorded guests' storage (tests/corpus): a LUKS root, md
    /// under LUKS with a plain md /boot, Ubuntu's ZFS keystore beside a
    /// random-key swap, a root unlocked by a key file, / encrypted with no /boot
    /// of its own.
    #[test]
    fn corpus_storage_placed() {
        // autorewritten
        for (guest, early, boot_encrypted) in [
            ("ubuntu24-luks", &["dm_crypt-0"][..], false),
            ("debian13-stack", &["md1_crypt"], false),
            ("bs1-ubuntu2610-zfsenc", &["the keystore of rpool"], false),
            ("chimera-uefi", &[], false),
            ("debian13-hostile", &[], true),
            ("debian13", &[], false),
        ] {
            let dump = format!("{}/tests/corpus/{guest}/src.json", env!("CARGO_MANIFEST_DIR"));
            let dump = value(&std::fs::read_to_string(dump).unwrap());
            let asks = linux_asks(dump.get("storage").unwrap(), false);
            let labels: Vec<&str> = asks.early.iter().map(|a| a.label.as_str()).collect();
            assert_eq!((&labels[..], asks.late.len()), (early, 0), "{guest}");
            assert_eq!((asks.boot_encrypted, asks.no_root), (boot_encrypted, false), "{guest}");
        }
    }

    // ---- 5: the prompts ------------------------------------------------------------

    /// The initramfs's prompt for `luks_root`, by GENERATOR, from its native keymap
    /// on.
    fn initramfs(t: &Tree, generator: &str) -> String {
        let line = prompt_line(&section(&sys_of(t), None, Some(generator), &luks_root()));
        let line = line.strip_prefix(&format!("initramfs {generator} ")).unwrap();
        line.strip_suffix(" (cryptroot)").unwrap().to_string()
    }

    const DE_LATIN1: (&str, &str) = ("/etc/vconsole.conf", "KEYMAP=de-latin1\n");

    /// cryptsetup-initramfs's conf-hooks.d file (Debian 12 and 13, Ubuntu 24.04);
    /// the `zfs` one of zfs-initramfs sets the same three.
    const CRYPT_HOOK: (&str, &str) = (
        "/usr/share/initramfs-tools/conf-hooks.d/cryptsetup",
        "# This will setup non-us keyboards in early userspace,\n# necessary for punching in passphrases.\nKEYMAP=y\n\n\
         # force busybox and framebuffer (for plymouth) on initramfs\nBUSYBOX=y\nFRAMEBUFFER=y\n",
    );

    /// Debian, German, with console-setup; no package's hook over
    /// initramfs-tools' default KEYMAP=n, so the initramfs asks in US.
    fn debian_de() -> Tree {
        tree(&[
            ("/etc/default/keyboard", "XKBLAYOUT=\"de\"\n"),
            ("/etc/initramfs-tools/initramfs.conf", "MODULES=most\n"),
            ("/bin/setupcon", "#!/bin/sh\n"),
        ])
    }

    #[test]
    fn initramfs_tools_keymap_in_mkinitramfs_order() {
        // autorewritten
        const ETC: &str = "/etc/initramfs-tools";
        const USR: &str = "/usr/share/initramfs-tools";
        let last = |t: &Tree| {
            let (file, keymap) = initramfs_tools_keymap(&sys_of(t));
            format!("{file} {keymap}")
        };
        let t = Tree::new("keyboard");
        assert_eq!(last(&t), "initramfs.conf n");
        // Each file wins over those before it.
        for (dir, file) in [
            (ETC, "initramfs.conf"),
            (USR, "conf.d/b10"),
            (USR, "conf.d/b9"),
            (ETC, "conf.d/a10"),
            (ETC, "conf.d/a9"),
            (USR, "conf-hooks.d/any~ name.dpkg-old"),
            (USR, "conf-hooks.d/zfs"),
        ] {
            t.file(&format!("{dir}/{file}"), format!("KEYMAP=no\nKEYMAP={}\n", file.len()));
            assert_eq!(last(&t), format!("{file} {}", file.len()));
        }
        // Names it passes over, a directory, a file longer than is read, one
        // that says nothing of KEYMAP.
        let t = tree(&[("/etc/initramfs-tools/initramfs.conf", "KEYMAP=\n")]);
        for name in [
            "conf.d/a.dpkg-old",
            "conf.d/a~",
            "conf.d/.a",
            "conf.d/-a",
            "conf.d/a b",
            "conf-hooks.d/.a",
        ] {
            t.file(&format!("{ETC}/{name}"), "KEYMAP=y\n")
                .file(&format!("{USR}/{name}"), "KEYMAP=y\n");
        }
        t.dir(&format!("{USR}/conf-hooks.d/dir"))
            .file(
                &format!("{USR}/conf-hooks.d/long"),
                format!("{}KEYMAP=y\n", "#\n".repeat(40_000)),
            )
            .file(&format!("{USR}/conf-hooks.d/none"), "#KEYMAP=y\nBUSYBOX=y\n")
            .file(&format!("{ETC}/conf-hooks.d/not-read"), "KEYMAP=y\n");
        assert_eq!(last(&t), "initramfs.conf ");
        // /etc's file is read in place of /usr/share's, even one with nothing.
        t.file(&format!("{USR}/conf.d/keymap"), "KEYMAP=y\n");
        assert_eq!(last(&t), "conf.d/keymap y");
        t.file(&format!("{ETC}/conf.d/keymap"), "# none\n");
        assert_eq!(last(&t), "initramfs.conf ");
    }

    #[test]
    fn initramfs_tools_loads_setupcons_map() {
        // autorewritten
        let ask = |t: &Tree| initramfs(t, "initramfs-tools");
        let t = debian_de();
        assert_eq!(ask(&t), "- true us: initramfs.conf KEYMAP=n");
        // The packages' hooks beat the stock n and the user's.
        t.file("/etc/initramfs-tools/conf.d/keymap", "KEYMAP=n\n")
            .file(CRYPT_HOOK.0, CRYPT_HOOK.1);
        assert_eq!(ask(&t), "- false de: conf-hooks.d/cryptsetup KEYMAP=y");
        // y or Y, nothing else; a long value isn't copied.
        for (keymap, said) in [
            ("Y", "- false de: conf-hooks.d/cryptsetup KEYMAP=Y"),
            ("yes", "- true us: conf-hooks.d/cryptsetup KEYMAP=yes"),
            ("", "- true us: conf-hooks.d/cryptsetup KEYMAP=?"),
            (&"x".repeat(5000), "- true us: conf-hooks.d/cryptsetup KEYMAP=?"),
            ("y", "- false de: conf-hooks.d/cryptsetup KEYMAP=y"),
        ] {
            t.file(CRYPT_HOOK.0, format!("KEYMAP={keymap}\n"));
            assert_eq!(ask(&t), said);
        }
        // The console's own keymap and X11's setting don't matter.
        t.file("/etc/X11/xorg.conf", "Option \"XkbLayout\" \"fr\"\n")
            .file("/etc/vconsole.conf", "KEYMAP=uk\n");
        assert_eq!(ask(&t), "- false de: conf-hooks.d/cryptsetup KEYMAP=y");
        t.file("/etc/default/keyboard", "XKBLAYOUT=DE\n");
        assert_eq!(ask(&t), "- false -: conf-hooks.d/cryptsetup KEYMAP=y");
        t.file("/etc/default/keyboard", "XKBMODEL=pc105\n");
        let why = "conf-hooks.d/cryptsetup KEYMAP=y, but /etc/default/keyboard names no layout";
        assert_eq!(ask(&t), format!("- true us: {why}"));
        remove(&t, "/bin/setupcon");
        assert_eq!(
            ask(&t),
            "- true us: conf-hooks.d/cryptsetup KEYMAP=y, but console-setup isn't installed"
        );
    }

    /// KMAP, in /etc/default/keyboard or in console-setup's file (which setupcon
    /// reads first), has it load another map: at both prompts.
    #[test]
    fn setupcon_and_kmap() {
        // autorewritten
        const MAP: &str = "/etc/console-setup/own.kmap.gz";
        const NOTE: &str = ", but KMAP names another map, whose layout isn't known";
        let t = debian_de();
        t.file(CRYPT_HOOK.0, CRYPT_HOOK.1).file(MAP, "");
        let early = |rest: &str| format!("- {rest}: conf-hooks.d/cryptsetup KEYMAP=y");
        let late = |rest: &str| format!("system - - {rest}: home_crypt: asked after start-up, with the console's map");
        let kmap = format!("KMAP={MAP}\n");
        for (keyboard, console_setup, own) in [
            ("XKBLAYOUT=de\n", "", false),
            (&format!("{kmap}XKBLAYOUT=de\n"), "", true),
            ("XKBLAYOUT=de\n", &kmap, true),
            ("", &kmap, true),
            // An empty one after it turns it off; one that isn't there is ignored.
            ("XKBLAYOUT=de\nKMAP=\"\"\n", &kmap, false),
            ("XKBLAYOUT=de\nKMAP=/none\n", &kmap, false),
            (&format!("XKBLAYOUT=de\n{kmap}"), "KMAP=/none\n", true),
        ] {
            t.file("/etc/default/keyboard", keyboard)
                .file("/etc/default/console-setup", console_setup);
            let (prompt, note) = if own { ("false -", NOTE) } else { ("false de", "") };
            assert_eq!(initramfs(&t, "initramfs-tools"), early(prompt) + note, "{keyboard}");
            let system = section(&sys_of(&t), None, None, &luks_home());
            assert_eq!(prompt_line(&system), late(prompt) + note, "{keyboard}");
        }
    }

    #[test]
    fn mkinitcpio_loads_a_keymap_before_it_asks() {
        // autorewritten
        const KEYMAP: &str = "de-latin1 false de: mkinitcpio HOOKS has keymap";
        const VCONSOLE: &str = "de-latin1 false de: mkinitcpio HOOKS has sd-vconsole";
        const NEITHER: &str = "- true us: mkinitcpio HOOKS has neither keymap nor sd-vconsole";
        const LATE: &str = "- true us: mkinitcpio HOOKS has keymap after encrypt";
        const SD_LATE: &str = "- true us: mkinitcpio HOOKS has sd-vconsole after sd-encrypt";
        for (conf, said) in [
            ("HOOKS=(base udev keymap encrypt)\n", KEYMAP),
            ("HOOKS=( base sd-vconsole sd-encrypt )\n", VCONSOLE),
            ("HOOKS=\"keymap\" # encrypt\n", KEYMAP),
            ("HOOKS=(\"base\" \"keymap\" encrypt)\n", KEYMAP),
            ("HOOKS=('keymap' encrypt)\n", NEITHER),
            ("HOOKS=(encrypt keymap)\n", LATE),
            ("HOOKS=(sd-encrypt base sd-vconsole)\n", SD_LATE),
            ("HOOKS=(keymap encrypt keymap)\n", KEYMAP),
            ("HOOKS=(base encrypt)\n", NEITHER),
            ("HOOKS=(base # keymap # x\n", NEITHER),
            ("", NEITHER),
            // The last one counts.
            ("HOOKS=(base)\nHOOKS=(keymap)\n#HOOKS=()\n", KEYMAP),
        ] {
            let t = tree(&[DE_LATIN1, ("/etc/mkinitcpio.conf", conf)]);
            assert_eq!(initramfs(&t, "mkinitcpio"), said, "{conf}");
            t.file("/etc/mkinitcpio.conf.d/a.conf", "HOOKS=(encrypt keymap)\n");
            assert_eq!(initramfs(&t, "mkinitcpio"), LATE);
        }
    }

    #[test]
    fn dracut_loads_a_keymap_unless_i18n_is_omitted() {
        // autorewritten
        const LOADS: &str = "de-latin1 false de: dracut's i18n module loads vconsole.conf's KEYMAP";
        const OMITS: &str = "- true us: dracut.conf omits the i18n module";
        assert_eq!(initramfs(&tree(&[DE_LATIN1]), "dracut"), LOADS);
        for (conf, said) in [
            ("omit_dracutmodules+=\" plymouth i18n \"\n", OMITS),
            ("omit_dracutmodules=i18n", OMITS),
            ("omit_dracutmodules+=\"plymouth i18n-x\"\n", LOADS),
            ("#omit_dracutmodules+=\" i18n \"\n", LOADS),
            ("omit_dracutmodules+=\" x \" # i18n\n", LOADS),
            ("add_dracutmodules+=\" i18n \"\n", LOADS),
        ] {
            for file in [
                "/etc/dracut.conf",
                "/etc/dracut.conf.d/a.conf",
                "/usr/lib/dracut/dracut.conf.d/a.conf",
            ] {
                assert_eq!(
                    initramfs(&tree(&[DE_LATIN1, (file, conf)]), "dracut"),
                    said,
                    "{file} {conf}"
                );
            }
            let other = tree(&[DE_LATIN1, ("/etc/dracut.conf.d/a", conf)]);
            assert_eq!(initramfs(&other, "dracut"), LOADS);
        }
    }

    #[test]
    fn booster_and_mkinitfs_load_a_keymap_when_told() {
        // autorewritten
        const FEATURE: &str = "de-latin1 false de: mkinitfs.conf features has keymap";
        const NO_FEATURE: &str = "- true us: mkinitfs.conf features has no keymap";
        const LOADS: &str = "de-latin1 false de: booster.yaml vconsole: true";
        const NOT: &str = "- true us: booster.yaml has no vconsole: true";
        for (builder, file, text, said) in [
            (
                "booster",
                "/etc/booster.yaml",
                "network: x\n  vconsole:  true # x\n",
                LOADS,
            ),
            ("booster", "/etc/booster.yaml", "vconsole:true", LOADS),
            ("booster", "/etc/booster.yaml", "vconsole: false\n", NOT),
            ("booster", "/etc/booster.yaml", "#vconsole: true\n", NOT),
            (
                "booster",
                "/etc/booster.yaml",
                "vconsole: trueish\nxvconsole: true\n",
                NOT,
            ),
            ("booster", "/x", "", NOT),
            (
                "mkinitfs",
                "/etc/mkinitfs/mkinitfs.conf",
                "features=\"ata keymap kms\"\n",
                FEATURE,
            ),
            (
                "mkinitfs",
                "/etc/mkinitfs/mkinitfs.conf",
                "features=\"ata keymaps\"\n",
                NO_FEATURE,
            ),
            ("mkinitfs", "/x", "", NO_FEATURE),
        ] {
            assert_eq!(initramfs(&tree(&[DE_LATIN1, (file, text)]), builder), said, "{text}");
        }
    }

    /// Which keymap a builder that loads the console's takes.
    #[test]
    fn initramfs_takes_the_consoles_keymap() {
        // autorewritten
        let t = tree(&[]);
        for (file, text, prompt, note) in [
            ("/x", "", "- true us", ", but no console keymap is named"),
            (
                "/etc/default/keyboard",
                "XKBLAYOUT=de\n",
                "- true us",
                ", but no console keymap is named",
            ),
            ("/etc/vconsole.conf", "KEYMAP=klingon\n", "klingon false -", ""),
            // The kernel command line's comes first.
            ("/etc/kernel/cmdline", "vconsole.keymap=uk\n", "uk false gb", ""),
        ] {
            t.file(file, text);
            let why = "dracut's i18n module loads vconsole.conf's KEYMAP";
            assert_eq!(initramfs(&t, "dracut"), format!("{prompt}: {why}{note}"));
        }
    }

    #[test]
    fn unknown_initramfs_builders() {
        // autorewritten
        let t = tree(&[DE_LATIN1]);
        let ask = |generator| section(&sys_of(&t), None, generator, &luks_root());
        let unknown = "'s start-up prompt map isn't known to bko-holt (cryptroot)";
        assert_eq!(
            prompt_line(&ask(Some("tiny-initramfs"))),
            format!("initramfs tiny-initramfs - - -: tiny-initramfs{unknown}")
        );
        let long = "b".repeat(500);
        assert_eq!(prompt_line(&ask(Some(&long))), format!("initramfs ? - - -: ?{unknown}"));
        let none = ask(None);
        let said = "initramfs - - - -: the initramfs builder isn't known (cryptroot)";
        assert_eq!((prompt_line(&none).as_str(), notes(&none).len()), (said, 0));
    }

    /// GRUB asks only with `GRUB_ENABLE_CRYPTODISK` and /boot in a container.
    #[test]
    fn grub_asks_for_an_encrypted_boot() {
        // autorewritten
        let t = tree(&[]);
        let ask = |storage: &str| prompt_line(&section(&sys_of(&t), None, None, storage));
        for (setting, first) in [
            ("GRUB_ENABLE_CRYPTODISK=y\n", "grub "),
            ("GRUB_ENABLE_CRYPTODISK=yes\n", "grub "),
            ("GRUB_ENABLE_CRYPTODISK='y'\n", "grub "),
            ("GRUB_ENABLE_CRYPTODISK=true\n", "initramfs "),
            ("GRUB_ENABLE_CRYPTODISK=n\n", "initramfs "),
            ("GRUB_ENABLE_CRYPTODISK=Y\n", "initramfs "),
            ("", "initramfs "),
        ] {
            t.file("/etc/default/grub", setting);
            assert!(ask(&luks_boot()).starts_with(first), "{setting}");
            assert!(ask(&luks_root()).starts_with("initramfs "), "{setting}");
        }
        t.file("/etc/default/grub.d/a.cfg", "GRUB_ENABLE_CRYPTODISK=y\n");
        assert!(ask(&luks_boot()).starts_with("grub "));
        assert_eq!(
            ask(PLAIN),
            "none - - - -: no encrypted container asks for a passphrase at start-up"
        );
        // Without a / in the dump, the setting alone when anything is encrypted.
        let why = "GRUB_ENABLE_CRYPTODISK=y (crypttab's entries), and grub.cfg loads no keymap";
        assert_eq!(
            ask(r#"{"crypttab": [{"name": "x"}]}"#),
            format!("grub grub - true us: {why}")
        );
    }

    #[test]
    fn grub_keymap_needs_at_keyboard() {
        // autorewritten
        const KEYMAP: &str = "insmod keylayouts\nkeymap /boot/grub/layouts/de.gkb\n";
        const AT: &str = "  terminal_input console at_keyboard\n";
        const OTHERS: &str = "terminal_input at_keyboards\nterminal_output at_keyboard\n";
        const LOADS: &str = ", and grub.cfg loads a keymap for at_keyboard";
        const NOT_AT: &str = "; grub.cfg loads a keymap but not terminal_input at_keyboard";
        const NONE: &str = ", and grub.cfg loads no keymap";
        for (cfg, cfg2, said, how) in [
            (KEYMAP, AT, "de false de", LOADS),
            (AT, KEYMAP, "de false de", LOADS),
            (AT, &format!("terminal_input console\n{KEYMAP}"), "de false de", LOADS),
            (&format!("{AT}keymap uk\n{KEYMAP}"), "", "uk false gb", LOADS),
            (&format!("{AT}keymap klingon\n"), "", "klingon false -", LOADS),
            (KEYMAP, OTHERS, "- true us", NOT_AT),
            (AT, "#keymap de\nkeymap\n", "- true us", NONE),
            ("", "", "- true us", NONE),
        ] {
            let t = tree(&[
                ("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\n"),
                ("/boot/grub/grub.cfg", cfg),
                ("/boot/grub2/grub.cfg", cfg2),
            ]);
            let why = format!("GRUB_ENABLE_CRYPTODISK=y (/boot is in a LUKS container){how}");
            let line = prompt_line(&section(&sys_of(&t), None, None, &luks_boot()));
            assert_eq!(line, format!("grub grub {said}: {why}"));
        }
    }

    /// A container the running system opens takes the console's map, not the
    /// initramfs's US.
    #[test]
    fn the_running_system_asks_in_the_consoles_map() {
        // autorewritten
        const NONE: &str = ", and no console keymap is named";
        const KEYBOARD: &str = "/etc/default/keyboard";
        let own_map = [("/etc/default/console-setup", "KMAP=/own.kmap\n"), ("/own.kmap", "")];
        let uk = [DE_LATIN1, ("/etc/kernel/cmdline", "vconsole.keymap=uk")];
        for (files, prompt, note) in [
            (&[][..], "- true us", NONE),
            (&[(KEYBOARD, "XKBLAYOUT=\"de\"\n")], "- false de", ""),
            (&[(KEYBOARD, "XKBMODEL=pc105\n")], "- true us", NONE),
            (&[DE_LATIN1], "de-latin1 false de", ""),
            (&uk, "uk false gb", ""),
            // setupcon's settings count only where the console is setupcon's.
            (&own_map, "- true us", NONE),
        ] {
            let line = prompt_line(&section(&sys_of(&tree(files)), None, None, &luks_home()));
            let why = format!("home_crypt: asked after start-up, with the console's map{note}");
            assert_eq!(line, format!("system - {prompt}: {why}"));
        }
    }

    #[test]
    fn two_prompts_make_one_answer_or_none() {
        // autorewritten
        const NOTE: &str = "two start-up prompts take different layouts: prompts says which takes which";
        const LATE: &str = "home_crypt: asked after start-up, with the console's map";
        const HOOK: &str = "conf-hooks.d/cryptsetup KEYMAP=y (cryptroot)";
        const DIFFERENT: &str = "initramfs initramfs-tools - - -: two start-up prompts in different layouts: initramfs";
        let t = debian_de();
        let ask = |note: &[&str]| {
            let s = section(&sys_of(&t), None, Some("initramfs-tools"), &luks_root_and_home());
            assert_eq!(notes(&s), note);
            prompt_line(&s)
        };
        // US, then German: no layout, `prompts` says.
        let why = format!("us (initramfs.conf KEYMAP=n (cryptroot)), then the running system de ({LATE})");
        assert_eq!(ask(&[NOTE]), format!("{DIFFERENT} {why}"));
        // The same map at both.
        t.file(CRYPT_HOOK.0, CRYPT_HOOK.1);
        let same = format!("initramfs initramfs-tools - false de: {HOOK}; {LATE}");
        assert_eq!(ask(&[]), same);
        // A layout that isn't known is never the same as another.
        t.file("/etc/default/keyboard", "XKBLAYOUT=DE\n");
        let why = format!("an unknown layout ({HOOK}), then the running system an unknown layout ({LATE})");
        assert_eq!(ask(&[NOTE]), format!("{DIFFERENT} {why}"));
        // The note goes by the words, a container's name too, and by the layout.
        let odd = luks_home().replace("home_crypt", "two start-up prompts");
        for (keymap, note) in [("klingon", &[NOTE][..]), ("de", &[])] {
            let t = tree(&[("/etc/vconsole.conf", &format!("KEYMAP={keymap}\nXKBLAYOUT=de\n"))]);
            let s = section(&sys_of(&t), None, None, &odd);
            let known = notes(&s).into_iter().filter(|n| !n.contains("klingon"));
            assert_eq!(known.collect::<Vec<_>>(), note);
        }
    }

    #[test]
    fn prompts_say_which_takes_which() {
        // autorewritten
        let t = debian_de();
        let list = |storage: &str| prompt_list(&section(&sys_of(&t), None, Some("initramfs-tools"), storage));
        let root = format!("luks cryptroot {UUID_A} vda2 initramfs us");
        let home = format!("luks home_crypt {UUID_B} vdb1 system de");
        assert_eq!(list(&luks_root_and_home()).unwrap(), [root, home]);
        assert_eq!(list(&storage("", &[("/", "vda3")], "")), Some(vec![]));
        assert_eq!(list(r#"{"crypttab": [{"name": "x"}]}"#), None);
        let datasets = r#"{"name": "rpool", "keylocation": "prompt", "encryptionroot": "rpool"},
                          {"name": "tank/secret", "keylocation": "prompt", "encryptionroot": "tank/secret"}"#;
        let zfs = ["zfs rpool - - initramfs us", "zfs tank/secret - - system de"];
        assert_eq!(list(&storage("", &[("/", "rpool")], datasets)).unwrap(), zfs);
        // One entry whole.
        let s = section(&sys_of(&t), None, None, &luks_home());
        let entry =
            format!(r#"[{{"kind":"luks","name":"home_crypt","uuid":"{UUID_B}","device":"vdb1","where":"system","#);
        let xkb = r#""xkb":{"layout":"de","variant":null}}]"#;
        assert_eq!(s.get("prompts").unwrap().compact(), entry + xkb);
    }

    /// GRUB opens /'s container and the initramfs asks again, each in its own
    /// layout, unless the initramfs has a key.
    #[test]
    fn a_container_asked_for_twice() {
        // autorewritten
        let list = |extra: &[(&str, &str)], crypttab: &str| {
            let t = tree(&[
                DE_LATIN1,
                ("/etc/mkinitcpio.conf", "HOOKS=(base udev keymap encrypt)\n"),
                ("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\n"),
            ]);
            for (path, text) in extra {
                t.file(path, text);
            }
            prompt_list(&section(
                &sys_of(&t),
                None,
                Some("mkinitcpio"),
                &storage(crypttab, &[("/", "dm-0")], ""),
            ))
            .unwrap()
        };
        let grub = format!("luks cryptroot {UUID_A} vda2 grub us");
        let both = [grub.clone(), format!("luks cryptroot {UUID_A} vda2 initramfs de")];
        assert_eq!(list(&[], ""), both);
        let only_grub = std::slice::from_ref(&grub);
        assert_eq!(
            list(&[("/etc/kernel/cmdline", "rd.luks.key=/crypto_keyfile.bin\n")], ""),
            only_grub
        );
        let files = ("/etc/mkinitcpio.conf.d/key.conf", "FILES=(/crypto_keyfile.bin)\n");
        assert_eq!(list(&[files], ""), only_grub);
        // crypttab names it: asked by what crypttab says.
        assert_eq!(list(&[files], ROOT), both);
        assert_eq!(list(&[], &ROOT.replace("null", "\"/k\"")), only_grub);
    }

    #[test]
    fn bsd_prompts() {
        // autorewritten
        let sys = sys_of(&tree(&[]));
        let ask = |fam, storage: &str| {
            let s = section(&sys, Some(fam), None, storage);
            (prompt_line(&s), prompt_list(&s).unwrap())
        };
        let none = |why: &str| (format!("none - - - -: {why}"), Vec::new());
        let geli = r#"{"disks": [{"partitions": [
            {"name": "a", "content": {"type": "geli"},
             "geli": {"keyed_by": "passphrase", "flags": ["BOOT", "GELIBOOT"]}},
            {"name": "b", "content": {"type": "geli"}, "geli": {"keyed_by": "both", "flags": ["BOOT"]}},
            {"name": "c", "content": {"type": "geli"}, "geli": {"keyed_by": "keyfile"}}]}]}"#;
        let (line, list) = ask(Family::FreeBsd, geli);
        let why = "FreeBSD's loader asks for GELI passphrases with no keymap";
        assert_eq!(line, format!("loader loader - true us: {why}"));
        assert_eq!(list, ["geli a - a loader us", "geli b - b system us"]);
        let no_provider = none("no GELI provider asks for a passphrase");
        assert_eq!(ask(Family::FreeBsd, PLAIN), no_provider);

        let volume = r#"{"softraid_volumes": [
            {"name": "sd1", "duid": "0f", "softraid": {"level": "CRYPTO", "chunks": ["sd0a"]}}]}"#;
        let (line, list) = ask(Family::OpenBsd, volume);
        let why = "OpenBSD's boot asks for a softraid CRYPTO or RAID1C passphrase with no keymap";
        assert_eq!(line, format!("boot boot - true us: {why}"));
        assert_eq!(list, ["softraid sd1 0f sd0a boot us"]);
        let no_volume = none("no softraid CRYPTO or RAID1C volume asks for a passphrase");
        assert_eq!(ask(Family::OpenBsd, PLAIN), no_volume);
        for fam in [Family::NetBsd, Family::DragonFly, Family::Illumos, Family::Haiku] {
            let other = none("bko-holt restores no encrypted start-up on this system");
            assert_eq!(ask(fam, volume), other);
        }
    }

    // ---- 6: the desktops, and the section ------------------------------------------

    #[test]
    fn homes_of_those_who_log_in() {
        // autorewritten
        // Who logs in, and who does not: too low or too high a uid, a home that
        // isn't there or isn't a usable path, a damaged line.
        let users = [
            ("1000", "/home/ada/"),
            ("59999", "/home/bob"),
            ("1001", "/home/bob"),
            ("1009", "/h"),
            ("0", "/root"),
            ("60000", "/home/nobody"),
            ("999", "/home/sys"),
            ("100", "/home/old"),
            ("99", "/home/daemon"),
            ("1002", "/home/gone"),
            ("1003", "/home/../root"),
            ("1004", "home/rel"),
            ("1005", "/"),
            ("1006", "/etc/passwd"),
            ("abc", "/home/word"),
            ("99999999999", "/home/big"),
        ];
        let lines = users.map(|(uid, home)| format!("u:x:{uid}:1::{home}:/bin/sh\n"));
        let passwd = lines.concat() + "short:x:1007:1:/home/short\nend:x:1008:1::/home/end\n";
        let t = tree(&[("/etc/passwd", &passwd)]);
        for name in "ada bob nobody sys old daemon rel word big short end".split(' ') {
            t.dir(&format!("/home/{name}"));
        }
        t.dir("/root").dir("/h");
        assert_eq!(homes(&sys_of(&t), None), ["/h", "/home/ada", "/home/bob", "/home/end"]);
        assert_eq!(
            homes(&sys_of(&t), Some(Family::FreeBsd)),
            ["/h", "/home/ada", "/home/bob", "/home/end"]
        );
        let illumos = ["/h", "/home/ada", "/home/bob", "/home/end", "/home/old", "/home/sys"];
        assert_eq!(homes(&sys_of(&t), Some(Family::Illumos)), illumos);
        assert!(homes(&sys_of(&tree(&[])), None).is_empty());
        let mut many = Vec::new();
        for i in 0..70 {
            many.push(format!("u{i}:x:{}:1::/home/u{i}:/bin/sh\n", 1000 + i));
            t.dir(&format!("/home/u{i}"));
        }
        t.file("/etc/passwd", many.concat());
        assert_eq!(homes(&sys_of(&t), None).len(), 64);
    }

    #[test]
    fn kdes_kxkbrc() {
        // autorewritten
        let de_us = vec![named("de", "nodeadkeys"), named("us", "")];
        for (text, layouts) in [
            (
                "[Layout]\nLayoutList=de,us\nVariantList=nodeadkeys,\nUse=true\n",
                de_us.clone(),
            ),
            (
                " [Layout] \r\n LayoutList=fr\r\nLayoutList=de,us\r\nVariantList=nodeadkeys\r\n",
                de_us,
            ),
            ("[Layout]\nLayoutList=de\nUse= false \n", vec![]),
            ("[Layout]\nUse=false\nLayoutList=de\nUse=0\n", vec![named("de", "")]),
            ("LayoutList=de\n[Other]\nLayoutList=fr\n", vec![]),
            ("[Other]\nx=y\n[Layout]\nLayoutList=de,x=y\n", vec![named("de", "")]),
            ("[Layout]\nVariantList=x\n", vec![]),
            (
                "[Layout]\nLayoutList=de\n[Other]\nUse=false\nVariantList=x\n",
                vec![named("de", "")],
            ),
            ("", vec![]),
        ] {
            assert_eq!(kxkbrc(text), layouts, "{text}");
        }
    }

    #[test]
    fn xfces_xfconf() {
        // autorewritten
        const LAYOUT: &str = r#"<property name="XkbLayout" type="string" value="fr,us"/>"#;
        const VARIANT: &str = r#"<property name="XkbVariant" type="string" value="bepo,"/>"#;
        let bepo = [named("fr", "bepo"), named("us", "")];
        assert_eq!(xfconf(&format!("<channel>\n{LAYOUT}{VARIANT}</channel>")), bepo);
        assert_eq!(xfconf(&format!("{VARIANT}\n{LAYOUT}")), bepo);
        assert_eq!(xfconf(LAYOUT), [named("fr", ""), named("us", "")]);
        for none in [
            VARIANT,
            r#"<property name="XkbLayout" type="empty"/><property name="x" value="de"/>"#,
            r#"<property name="XkbLayout" value="de""#,
            r#"<property name="XkbLayout" value=""/>"#,
            "",
        ] {
            assert_eq!(xfconf(none), [], "{none}");
        }
        // The first property, and the first value= in its tag.
        let two = r#"<property name="XkbLayout" value="de" value="fr"/>"#;
        assert_eq!(xfconf(&format!("{two}\n{LAYOUT}")), [named("de", "")]);
    }

    #[test]
    fn sway_and_hyprland() {
        // autorewritten
        let sway = |text: &str| wm_config(text, "xkb_layout", "xkb_variant");
        let de_us = [named("de", "nodeadkeys"), named("us", "")];
        assert_eq!(
            sway("input * {\n    xkb_layout \"de,us\"\n    xkb_variant nodeadkeys\n}\n"),
            de_us
        );
        assert_eq!(sway("input type:keyboard { xkb_layout 'de' }\n"), [named("de", "")]);
        assert_eq!(
            sway("input x xkb_variant dvorak\ninput x xkb_layout us # de\n"),
            [named("us", "dvorak")]
        );
        // The first with a value.
        assert_eq!(
            sway("# xkb_layout fr\nxkb_layout\nxkb_layout pl\nxkb_layout us\n"),
            [named("pl", "")]
        );
        assert_eq!(sway("xkb_variant nodeadkeys\n"), []);
        let hyprland = |text: &str| wm_config(text, "kb_layout", "kb_variant");
        assert_eq!(hyprland("input {\n  kb_layout = pl\n}\n"), [named("pl", "")]);
        assert_eq!(
            hyprland("input {\n  kb_variant=nodeadkeys,\n  kb_layout=de, us }\n"),
            de_us
        );
    }

    #[test]
    fn cosmics_xkb_config() {
        let dk = "(\n    rules: \"\",\n    model: \"pc104\",\n    layout: \"dk\",\n    variant: \"\",\n)";
        assert_eq!(cosmic(dk), [named("dk", "")]);
        assert_eq!(
            cosmic("(variant:\"nodeadkeys,\",layout:\"de,us\")"),
            [named("de", "nodeadkeys"), named("us", "")]
        );
        assert_eq!(cosmic("(layout: None)"), []);
        assert_eq!(cosmic("(variant: \"x\")"), []);
    }

    const SOURCES: &str = "/org/gnome/desktop/input-sources/sources";

    /// A GVDB file with one key, as dconf writes a user database: the root
    /// table's items are the key's PARTS, each the parent of the next.  Its
    /// value has the type TYPE.
    fn gvdb(parts: &[&str], value: &[u8], type_: &str) -> Vec<u8> {
        // autorewritten
        const ROOT: usize = 24;
        // One bloom word and one bucket before the items.
        const ITEMS: usize = ROOT + 16;
        let u32_of = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
        let items_end = ITEMS + 24 * parts.len();
        let value_end = items_end + value.len() + 1 + type_.len();
        let mut b = b"GVariant\0\0\0\0\0\0\0\0".to_vec();
        for n in [ROOT, items_end, 1, 1, 0, 0] {
            b.extend(u32_of(n));
        }
        let mut key_at = value_end;
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            b.extend(u32_of(0));
            b.extend(if i == 0 { [0xff; 4] } else { u32_of(i - 1) });
            b.extend(u32_of(key_at));
            b.extend(u16::try_from(part.len()).unwrap().to_le_bytes());
            b.extend([if last { b'v' } else { b'L' }, 0]);
            b.extend(u32_of(items_end));
            b.extend(u32_of(value_end));
            key_at += part.len();
        }
        b.extend(value);
        b.push(0);
        b.extend(type_.as_bytes());
        b.extend(parts.concat().as_bytes());
        b
    }

    /// A serialised `GVariant` container: ITEMS, then the framing OFFSETS, as wide
    /// as the whole's size needs.
    fn framed(mut items: Vec<u8>, offsets: &[usize]) -> Vec<u8> {
        // autorewritten
        let size = match items.len() + offsets.len() {
            0..=0xff => 1,
            0x100..=0xff00 => 2,
            _ => 4,
        };
        for offset in offsets {
            items.extend(&offset.to_le_bytes()[..size]);
        }
        items
    }

    /// `GVariant`'s `a(ss)` of PAIRS, serialised.
    fn array_of(pairs: &[(&str, &str)]) -> Vec<u8> {
        let mut tuples = Vec::new();
        let mut ends = Vec::new();
        for (a, b) in pairs {
            tuples.extend(framed(format!("{a}\0{b}\0").into_bytes(), &[a.len() + 1]));
            ends.push(tuples.len());
        }
        framed(tuples, &ends)
    }

    /// The sources in one user's database.
    fn sources(pairs: &[(&str, &str)]) -> Vec<Xkb> {
        dconf(&gvdb(&["/", &SOURCES[1..]], &array_of(pairs), "a(ss)"))
    }

    #[test]
    fn gnomes_sources() {
        // autorewritten
        assert_eq!(
            sources(&[("xkb", "de+nodeadkeys"), ("ibus", "mozc-jp"), ("xkb", "us")]),
            [named("de", "nodeadkeys"), named("us", "")]
        );
        assert_eq!(
            sources(&[("xkb", "DE"), ("xkb", " fr"), ("xkb", "a,b"), ("xkb", "")]),
            []
        );
        assert_eq!(
            sources(&[("xkb", "de+"), ("xkb", "us+a+b"), ("xkb", "+x")]),
            [named("de", ""), named("us", "")]
        );
        assert_eq!(sources(&[]), []);
        // Offsets of two and four bytes.
        for len in [300, 70_000] {
            let long = "x".repeat(len);
            let all = [("ibus", long.as_str()), ("xkb", "de"), ("xkb", "us")];
            assert_eq!(sources(&all), [named("de", ""), named("us", "")]);
        }
        // At most 64.
        let many: Vec<String> = (0..70).map(|i| format!("l{i}")).collect();
        let many: Vec<(&str, &str)> = many.iter().map(|l| ("xkb", l.as_str())).collect();
        let all = sources(&many);
        assert_eq!((all.len(), &all[63]), (64, &named("l63", "")));
        // The key in more or fewer parts, and other keys.
        let de = array_of(&[("xkb", "de")]);
        let found = [named("de", "")];
        assert_eq!(dconf(&gvdb(&[SOURCES], &de, "a(ss)")), found);
        assert_eq!(
            dconf(&gvdb(
                &["/org/", "gnome/desktop/", "input-sources/", "sources"],
                &de,
                "a(ss)"
            )),
            found
        );
        assert_eq!(dconf(&gvdb(&["/x/", "sources"], &de, "a(ss)")), []);
        assert_eq!(dconf(&gvdb(&["/x", SOURCES], &de, "a(ss)")), []);
        assert_eq!(dconf(&gvdb(&[SOURCES], &de, "s")), []);
        // 64 parts, not more.
        let deep = |n: usize| [vec![""; n - 1], vec![SOURCES]].concat();
        assert_eq!(dconf(&gvdb(&deep(64), &de, "a(ss)")), found);
        assert_eq!(dconf(&gvdb(&deep(65), &de, "a(ss)")), []);
    }

    /// A damaged database gives what can be read, or nothing; never a panic.
    #[test]
    fn damaged_dconf_databases() {
        // autorewritten
        const FIRST: usize = 40;
        const SECOND: usize = FIRST + 24;
        const VALUE: usize = SECOND + 24;
        let whole = gvdb(
            &["/", &SOURCES[1..]],
            &array_of(&[("xkb", "de"), ("xkb", "us")]),
            "a(ss)",
        );
        let both = [named("de", ""), named("us", "")];
        assert_eq!(dconf(&whole), both);
        for n in 0..whole.len() {
            assert_eq!(dconf(&whole[..n]), [], "{n} bytes");
        }
        for at in 0..whole.len() {
            for byte in [0, 1, 0x7f, 0x80, 0xff] {
                let mut b = whole.clone();
                b[at] = byte;
                assert!(dconf(&b).len() <= 2, "{byte} at {at}");
            }
        }
        let with = |at: usize, bytes: &[u8]| {
            let mut b = whole.clone();
            b[at..at + bytes.len()].copy_from_slice(bytes);
            dconf(&b)
        };
        assert_eq!(with(0, b"tnairaVG"), []);
        // The top bits of the bloom filter's size are its shift.
        assert_eq!(with(27, &[0xf8]), both);
        // Tables past the root's end, or past all numbers.
        assert_eq!(with(28, &[0xff; 4]), []);
        // Another value before it whose key ends alike.
        let mut alike = gvdb(&["sources", SOURCES], &array_of(&[("xkb", "de")]), "a(ss)");
        alike[FIRST + 14] = b'v';
        alike[SECOND + 4..SECOND + 8].fill(0xff);
        assert_eq!(dconf(&alike), [named("de", "")]);
        // A key that is its own parent, or whose parent isn't there.
        assert_eq!(with(SECOND + 4, &[1, 0, 0, 0]), []);
        assert_eq!(with(SECOND + 4, &[9, 0, 0, 0]), []);
        // An item before it whose key isn't in the file.
        assert_eq!(with(FIRST + 8, &[0xff; 4]), []);
        // Not a value; a value that ends before it starts, or without a type.
        assert_eq!(with(SECOND + 14, b"L"), []);
        assert_eq!(with(SECOND + 20, &[0; 4]), []);
        // Each string's nul, the first's end (now after the tuple), the first
        // tuple's end (now after the array), the array's.
        assert_eq!(with(VALUE + 3, b"x"), both[1..]);
        assert_eq!(with(VALUE + 7, &[99]), both[1..]);
        assert_eq!(with(VALUE + 4, &[0xff]), both[1..]);
        assert_eq!(with(VALUE + 16, &[99]), []);
        assert_eq!(with(VALUE + 17, &[99]), []);
        // An end before its start: the tuples before it.
        let mut three = array_of(&[("xkb", "de"), ("xkb", "us"), ("xkb", "fr")]);
        let second_end = three.len() - 2;
        three[second_end] = 1;
        assert_eq!(dconf(&gvdb(&[SOURCES], &three, "a(ss)")), both[..1]);
        for (at, size, number) in [
            (0, 1, Some(1)),
            (1, 2, Some(0x302)),
            (0, 4, Some(0x0403_0201)),
            (3, 2, None),
            (4, 0, Some(0)),
            (5, 0, None),
        ] {
            assert_eq!(read_off(&[1, 2, 3, 4], at, size), number, "{size} at {at}");
        }
    }

    /// The lists `desktop` gives, "source layout+variant ..." each.
    fn lists(t: &Tree, fam: Option<Family>) -> Option<Vec<String>> {
        // autorewritten
        let (lists, _) = desktop(&sys_of(t), fam);
        let xkb = |x: &Value| match x.get_str("variant") {
            Some(variant) => format!(" {}+{variant}", x.get_str("layout").unwrap()),
            None => format!(" {}", x.get_str("layout").unwrap()),
        };
        let list = |l: &Value| {
            let layouts: String = l.arr_at(&["layouts"]).iter().map(xkb).collect();
            l.get_str("source").unwrap().to_string() + &layouts
        };
        lists.as_array().map(|a| a.iter().map(list).collect())
    }

    /// Every kind of file, in every home; the same list of the same desktop once.
    #[test]
    fn desktops_of_every_kind() {
        // autorewritten
        let t = tree(&[
            (
                "/etc/passwd",
                "ada:x:1000:1::/home/ada:/bin/sh\nbob:x:1001:1::/home/bob:/bin/sh\n",
            ),
            (
                "/home/ada/.config/kxkbrc",
                "[Layout]\nLayoutList=de,us,de,fr\nVariantList=nodeadkeys,,nodeadkeys\n",
            ),
            (
                "/home/ada/.config/xfce4/xfconf/xfce-perchannel-xml/keyboard-layout.xml",
                r#"<property name="XkbLayout" type="string" value="fr"/>"#,
            ),
            (
                "/home/ada/.config/sway/config",
                "set $kb_layout fr\ninput * xkb_layout pl\ninput * xkb_variant dvorak\n",
            ),
            (
                "/home/ada/.config/hypr/hyprland.conf",
                "kb_layout = pl\nkb_variant = dvorak\n",
            ),
            (
                "/home/ada/.config/cosmic/com.system76.CosmicComp/v1/xkb_config",
                "(layout: \"dk\")",
            ),
            (
                "/home/bob/.config/kxkbrc",
                "[Layout]\nLayoutList=de,us,fr\nVariantList=nodeadkeys\n",
            ),
            ("/home/bob/.config/sway/config", "input * xkb_layout se\n"),
            ("/home/bob/.config/hypr/hyprland.conf", "kb_layout = DE\n"),
        ]);
        let db = gvdb(&[SOURCES], &array_of(&[("xkb", "gb")]), "a(ss)");
        t.file("/home/ada/.config/dconf/user", db);
        let all = [
            "kxkbrc de+nodeadkeys us fr",
            "xfconf fr",
            "sway pl+dvorak",
            "hyprland pl+dvorak",
            "cosmic dk",
            "dconf gb",
            "sway se",
        ];
        assert_eq!(lists(&t, None).unwrap(), all);
        assert!(!desktop(&sys_of(&t), None).1);
        // None there to read: null, not an empty list.
        std::fs::rename(t.p("/home"), t.p("/export")).unwrap();
        assert_eq!(desktop(&sys_of(&t), None), (Value::Null, false));
        t.file("/etc/passwd", "ada:x:101:1::/export/ada:/bin/sh\n");
        assert_eq!(lists(&t, None), None);
        assert_eq!(lists(&t, Some(Family::Illumos)).unwrap(), all[..6]);
    }

    /// The users' files: no link followed, no FIFO waited on, a size limit.
    #[test]
    fn desktop_files_are_read_with_care() {
        // autorewritten
        let t = tree(&[
            ("/etc/passwd", "ada:x:1000:1::/home/ada:/bin/sh\n"),
            ("/root/secret", "[Layout]\nLayoutList=fr\n"),
            ("/home/ada/.config/sway/x", ""),
        ]);
        t.symlink("/home/ada/.config/kxkbrc", "/root/secret");
        let fifo = t.p("/home/ada/.config/sway/config");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(lists(&t, None), Some(vec![]));
        remove(&t, "/home/ada/.config/kxkbrc");
        let padded = |len: usize| {
            let text = "[Layout]\nLayoutList=fr\n";
            text.to_string() + &"\n".repeat(len - text.len())
        };
        t.file("/home/ada/.config/kxkbrc", padded(64 << 10));
        assert_eq!(lists(&t, None).unwrap(), ["kxkbrc fr"]);
        t.file("/home/ada/.config/kxkbrc", padded((64 << 10) + 1));
        assert_eq!(lists(&t, None), Some(vec![]));
        // A database may be bigger.
        let mut db = gvdb(&[SOURCES], &array_of(&[("xkb", "gb")]), "a(ss)");
        db.resize(8 << 20, 0);
        t.file("/home/ada/.config/dconf/user", &db);
        assert_eq!(lists(&t, None).unwrap(), ["dconf gb"]);
        db.push(0);
        t.file("/home/ada/.config/dconf/user", &db);
        assert_eq!(lists(&t, None), Some(vec![]));
    }

    /// COUNT users with a kxkbrc of their own, each of LAYOUTS layouts.
    fn many_desktops(t: &Tree, count: usize, layouts: usize) {
        // autorewritten
        let mut passwd = Vec::new();
        let same = (1..layouts).map(|i| format!(",l{i}")).collect::<Vec<_>>().concat();
        for i in 0..count {
            passwd.push(format!("u{i}:x:{}:100::/home/u{i}:/bin/sh\n", 2000 + i));
            let own = "x".repeat(1 + i);
            t.file(
                &format!("/home/u{i}/.config/kxkbrc"),
                format!("[Layout]\nLayoutList={own}{same}\n"),
            );
        }
        t.file("/etc/passwd", passwd.concat());
    }

    #[test]
    fn desktop_lists_are_capped() {
        // autorewritten
        for (count, layouts, cut) in [(16, 8, false), (17, 8, true), (16, 9, true), (30, 40, true)] {
            let t = Tree::new("keyboard");
            many_desktops(&t, count, layouts);
            t.file("/etc/vconsole.conf", "KEYMAP=klingon\n");
            let s = section(&sys_of(&t).with_keyboard_desktop(true), None, None, PLAIN);
            let lists = s.arr_at(&["desktop"]);
            assert_eq!(lists.len(), 16, "{count} of {layouts}");
            assert!(lists.iter().all(|l| l.arr_at(&["layouts"]).len() == 8));
            let console = "the console keymap klingon isn't in bko-holt's table";
            let note = "the users' desktop layouts are cut to 16 lists of 8";
            assert_eq!(notes(&s), [console, note][..if cut { 2 } else { 1 }]);
        }
    }

    /// Without --keyboard-desktop, or on Haiku, no home is looked into.
    #[test]
    fn desktops_only_when_asked_for() {
        // autorewritten
        let t = Tree::new("keyboard");
        many_desktops(&t, 1, 1);
        let there = |on, fam| {
            !section(&sys_of(&t).with_keyboard_desktop(on), fam, None, PLAIN)
                .get("desktop")
                .unwrap()
                .is_null()
        };
        assert!(there(true, None) && there(true, Some(Family::OpenBsd)));
        assert!(!there(false, None) && !there(true, Some(Family::Haiku)));
    }

    /// `canonical` is X11's layout, else the console's; the notes say what isn't
    /// known.
    #[test]
    fn canonical_layout_and_its_notes() {
        // autorewritten
        let said = |fam, files: &[(&str, &str)]| {
            let s = section(&sys_of(&tree(files)), fam, None, PLAIN);
            let canonical = ["layout", "variant", "from"].map(|k| s.str_at(&["canonical", k]).unwrap_or("-"));
            (canonical.join(" "), notes(&s).join("; "))
        };
        let quiet = |canonical: &str| (canonical.to_string(), String::new());
        let console = |keymap| ("/etc/vconsole.conf", keymap);
        let x11 = |layout| ("/etc/default/keyboard", layout);
        assert_eq!(said(None, &[]), quiet("- - -"));
        assert_eq!(
            said(None, &[console("KEYMAP=de-latin1-nodeadkeys\n")]),
            quiet("de nodeadkeys console")
        );
        let both = [console("KEYMAP=uk\n"), x11("XKBLAYOUT=fr,us\nXKBVARIANT=bepo,\n")];
        assert_eq!(said(None, &both), quiet("fr bepo xkb"));
        // X11's isn't a name of XKB's: the console's.
        assert_eq!(
            said(None, &[console("KEYMAP=uk\n"), x11("XKBLAYOUT=FR\n")]),
            quiet("gb - console")
        );
        let unknown = "the console keymap klingon isn't in bko-holt's table".to_string();
        assert_eq!(
            said(None, &[console("KEYMAP=klingon\n")]),
            ("- - -".to_string(), unknown.clone())
        );
        assert_eq!(
            said(None, &[console("KEYMAP=klingon\n"), x11("XKBLAYOUT=fr\n")]),
            ("fr - xkb".to_string(), unknown)
        );
        // A variant without a counterpart is noted only where it counts.
        let rc = ("/etc/rc.conf", "keymap=de.capsctrl\n");
        let (canonical, note) = said(Some(Family::FreeBsd), &[rc]);
        assert_eq!(canonical, "de - console");
        assert!(
            note.starts_with("the console keymap de.capsctrl's capsctrl has no XKB variant"),
            "{note}"
        );
        let xorg = ("/etc/X11/xorg.conf", "Option \"XkbLayout\" \"us\"\n");
        assert_eq!(said(Some(Family::FreeBsd), &[rc, xorg]), quiet("us - xkb"));
        let haiku = "Haiku's Key_map is binary: not read in version 1".to_string();
        assert_eq!(said(Some(Family::Haiku), &[xorg]), ("- - -".to_string(), haiku));
    }

    /// A prompt in US where the system's layout is another is noted.
    #[test]
    fn a_us_prompt_is_noted() {
        // autorewritten
        let said = |vconsole: &str| {
            let t = tree(&[("/etc/vconsole.conf", vconsole)]);
            let s = section(&sys_of(&t), None, Some("mkinitcpio"), &luks_root());
            notes(&s).join("; ")
        };
        let why = "mkinitcpio HOOKS has neither keymap nor sd-vconsole (cryptroot)";
        assert_eq!(said("KEYMAP=de\n"), format!("the start-up prompt uses US: {why}"));
        assert_eq!(said("KEYMAP=us\n"), "");
        assert_eq!(said(""), "");
        // The console's own is null when neither a file nor a command line names it.
        let console = |files: &[(&str, &str)]| {
            section(&sys_of(&tree(files)), None, None, PLAIN)
                .get("console")
                .unwrap()
                .compact()
        };
        assert_eq!(console(&[]), "null");
        let cmdline = [("/etc/kernel/cmdline", "vconsole.keymap=uk")];
        assert_eq!(console(&cmdline), r#"{"source":null,"native":null,"cmdline":"uk"}"#);
    }

    /// 32 prompts are listed; more, or more than the stick takes, are null, and
    /// the section always fits.
    #[test]
    fn prompts_are_listed_whole_or_not_at_all() {
        // autorewritten
        let geli = |count: usize, name: &dyn Fn(usize) -> String| {
            let providers: Vec<String> = (0..count)
                .map(|i| format!(r#"{{"name": "{}", "content": {{"type": "geli"}}}}"#, name(i)))
                .collect();
            format!(r#"{{"disks": [{}]}}"#, providers.join(", "))
        };
        let short = |i| format!("ada0p{i}");
        let ask = |sys: &Sys, storage: &str| section(sys, Some(Family::FreeBsd), None, storage);
        let sys = sys_of(&tree(&[]));
        let s = ask(&sys, &geli(PROMPTS_MAX, &short));
        assert_eq!((s.arr_at(&["prompts"]).len(), notes(&s).len()), (PROMPTS_MAX, 0));
        let s = ask(&sys, &geli(PROMPTS_MAX + 1, &short));
        assert_eq!(s.get("prompts"), Some(&Value::Null));
        assert_eq!(notes(&s), ["more than 32 start-up prompts: prompts is null"]);
        assert_eq!(s.str_at(&["boot_prompt", "where"]), Some("loader"));

        // The longest names beside the most desktops fit.
        let t = Tree::new("keyboard");
        many_desktops(&t, 30, 40);
        let sys = sys_of(&t).with_keyboard_desktop(true);
        let cut = "the users' desktop layouts are cut to 16 lists of 8";
        let s = ask(&sys, &geli(PROMPTS_MAX, &|i| format!("{i:064}")));
        assert_eq!((s.arr_at(&["prompts"]).len(), notes(&s)), (PROMPTS_MAX, vec![cut]));
        assert!(s.compact().len() < crate::stick::SECTION_MAX, "{}", s.compact().len());
        // Not so when JSON escapes each of their bytes.
        let long = "\\\\".repeat(64);
        let volume = format!(
            r#"{{"name": "{long}", "duid": "{long}",
                "softraid": {{"level": "CRYPTO", "key": "passphrase", "chunks": ["{long}"]}}}}"#
        );
        let volumes = format!(r#"{{"softraid_volumes": [{}]}}"#, vec![volume; PROMPTS_MAX].join(", "));
        let s = section(&sys, Some(Family::OpenBsd), None, &volumes);
        assert_eq!(s.get("prompts"), Some(&Value::Null));
        assert_eq!(
            notes(&s),
            [cut, "the start-up prompts don't fit the section: prompts is null"]
        );
        assert!(s.compact().len() <= crate::stick::SECTION_MAX);
        assert_eq!(s.str_at(&["boot_prompt", "where"]), Some("boot"));
        let keys: Vec<&str> = s.as_object().unwrap().iter().map(|(k, _)| k.as_str()).collect();
        let order = [
            "console",
            "boot_prompt",
            "prompts",
            "xkb",
            "desktop",
            "at_setup",
            "canonical",
            "notes",
        ];
        assert_eq!(keys, order);
    }

    // ---- whole sections, against their goldens ---------------------------------------

    /// One platform's keyboard and time sections against its golden
    /// (tests/fixtures/dump-sections-json/NAME.json, written by
    /// `BKO_HOLT_JSON_GOLDEN=bless`): a document `holt_schema.py` checks as a
    /// `bko-holt` dump.
    fn golden(name: &str, sys: &Sys, fam: Option<Family>, generator: Option<&str>, storage: &str) {
        let doc = Obj::new()
            .set("format", crate::report::FORMAT)
            .set("schema", crate::report::SCHEMA)
            .set("platform", name)
            .set("keyboard", section(sys, fam, generator, storage))
            .set("time", crate::tz::json(sys, fam, "2026-11-22T01:00:00Z"))
            .build();
        crate::testutil::golden_json("dump-sections-json", name, &doc);
    }

    const CET: &str = "CET-1CEST,M3.5.0,M10.5.0/3";

    #[test]
    fn goldens_of_linux() {
        // autorewritten
        let tz = crate::tz::tzif_fixture;
        // The stock KEYMAP=n with cryptsetup-initramfs's hook over it, a crypttab
        // entry, the zone by its link.
        let t = tree(&[
            (
                "/etc/default/keyboard",
                "XKBMODEL=\"pc105\"\nXKBLAYOUT=\"de\"\nXKBVARIANT=\"nodeadkeys\"\nXKBOPTIONS=\"\"\n\
                 BACKSPACE=\"guess\"\n",
            ),
            (
                "/etc/initramfs-tools/initramfs.conf",
                "MODULES=most\nBUSYBOX=auto\nKEYMAP=n\n",
            ),
            CRYPT_HOOK,
            ("/bin/setupcon", "#!/bin/sh\n"),
            ("/etc/timezone", "Europe/Berlin\n"),
            ("/etc/adjtime", "0.0 0 0.0\n0\nUTC\n"),
        ]);
        t.file("/usr/share/zoneinfo/Europe/Berlin", tz(CET))
            .symlink("/etc/localtime", "/usr/share/zoneinfo/Europe/Berlin");
        let luks = storage(ROOT, &[("/", "dm-0"), ("/boot", "vda1")], "");
        golden("linux-debian", &sys_of(&t), None, Some("initramfs-tools"), &luks);

        // The keymap hook before encrypt; KDE's and GNOME's layouts; a relative
        // link, no adjtime (UTC by default).
        let kxkbrc = "[Layout]\nLayoutList=de,us\nVariantList=nodeadkeys,\nUse=true\n";
        let t = tree(&[
            ("/etc/vconsole.conf", "KEYMAP=de-latin1-nodeadkeys\nFONT=eurlatgr\n"),
            (
                "/etc/mkinitcpio.conf",
                "MODULES=()\nHOOKS=(base udev autodetect microcode modconf kms keyboard keymap consolefont block \
                 encrypt filesystems fsck)\n",
            ),
            (
                "/etc/passwd",
                "root:x:0:0::/root:/bin/bash\nada:x:1000:1000::/home/ada:/bin/bash\n\
                 bob:x:1001:1001::/home/bob:/bin/zsh\nnobody:x:65534:65534::/:/usr/bin/nologin\n",
            ),
            ("/home/ada/.config/kxkbrc", kxkbrc),
            ("/home/bob/.config/kxkbrc", kxkbrc),
        ]);
        let sources = array_of(&[("xkb", "de+nodeadkeys"), ("xkb", "us")]);
        t.file(
            "/home/bob/.config/dconf/user",
            gvdb(&["/", &SOURCES[1..]], &sources, "a(ss)"),
        )
        .file("/usr/share/zoneinfo/America/New_York", tz("EST5EDT,M3.2.0,M11.1.0"))
        .symlink("/etc/localtime", "../usr/share/zoneinfo/America/New_York");
        let sys = sys_of(&t).with_keyboard_desktop(true);
        golden("linux-arch", &sys, None, Some("mkinitcpio"), &luks_root());

        // X11's own file beside vconsole.conf, nothing encrypted; a copied
        // /etc/localtime found by its bytes, the clock in local time.
        let t = tree(&[
            ("/etc/vconsole.conf", "KEYMAP=fr\n"),
            (
                "/etc/X11/xorg.conf.d/00-keyboard.conf",
                "Section \"InputClass\"\n        Identifier \"system-keyboard\"\n        \
                 MatchIsKeyboard \"on\"\n        Option \"XkbLayout\" \"fr\"\n        \
                 Option \"XkbModel\" \"pc105\"\nEndSection\n",
            ),
            (
                "/usr/share/zoneinfo/zone1970.tab",
                "#codes\tcoordinates\tTZ\tcomments\nFR,MC\t+4852+00220\tEurope/Paris\n\
                 DE,DK,NO,SE,SJ\t+5230+01322\tEurope/Berlin\n",
            ),
            ("/etc/adjtime", "0.0 0 0.0\n0\nLOCAL\n"),
        ]);
        t.file("/usr/share/zoneinfo/Europe/Paris", tz("CET-1CEST,M3.5.0,M10.5.0/3 "))
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET))
            .file("/etc/localtime", tz(CET));
        golden("linux-fedora", &sys_of(&t), None, Some("dracut"), PLAIN);

        // loadkmap's map, mkinitfs's keymap feature; a link into /etc/zoneinfo,
        // OpenRC's hwclock.
        let t = tree(&[
            ("/etc/conf.d/loadkmap", "KEYMAP=/etc/keymap/de-latin1.bmap.gz\n"),
            (
                "/etc/mkinitfs/mkinitfs.conf",
                "features=\"ata base keymap kms mmc nvme scsi usb virtio cryptsetup ext4\"\n",
            ),
            ("/etc/conf.d/hwclock", "clock=\"local\"\nclock_hctosys=\"YES\"\n"),
        ]);
        t.file("/etc/zoneinfo/Europe/Vienna", tz(CET))
            .symlink("/etc/localtime", "/etc/zoneinfo/Europe/Vienna");
        golden("linux-alpine", &sys_of(&t), None, Some("mkinitfs"), &luks_root());

        // GRUB's own prompt (Manjaro's LUKS1 /boot, inside /): US.
        let t = tree(&[
            ("/etc/vconsole.conf", "KEYMAP=uk\n"),
            ("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\n"),
            ("/boot/grub/grub.cfg", "set timeout=5\n"),
        ]);
        golden("linux-grub-crypto", &sys_of(&t), None, Some("mkinitcpio"), &luks_boot());

        // Arch, German: / asked for without the keymap hook (US), /home by the
        // running system (German).
        let hooks = "HOOKS=(base udev autodetect modconf keyboard block encrypt filesystems fsck)\n";
        let t = tree(&[DE_LATIN1, ("/etc/mkinitcpio.conf", hooks)]);
        let mounts = [("/", "dm-0"), ("/boot", "vda1"), ("/home", "dm-1")];
        golden(
            "linux-two-prompts",
            &sys_of(&t),
            None,
            Some("mkinitcpio"),
            &storage(HOME, &mounts, ""),
        );

        // Nothing to read: every field null, the zone none.
        golden("linux-empty", &sys_of(&tree(&[])), None, None, PLAIN);
    }

    #[test]
    fn goldens_of_the_others() {
        // autorewritten
        let tz = crate::tz::tzif_fixture;
        let zone = |t: &Tree, name: &str| {
            let file = format!("/usr/share/zoneinfo/{name}");
            t.file(&file, tz(CET)).symlink("/etc/localtime", &file);
        };
        let t = tree(&[
            ("/etc/rc.conf", "hostname=\"bsd\"\nkeymap=\"de.noacc.kbd\"\n"),
            ("/var/db/zoneinfo", "Europe/Berlin\n"),
        ]);
        t.file("/etc/localtime", tz(CET))
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET));
        let geli = r#"{"disks": [{"name": "ada0", "partitions": [
            {"name": "ada0p3", "content": {"type": "geli"}, "geli": {"keyed_by": "keyfile"}},
            {"name": "ada0p4", "content": {"type": "geli"}, "geli": {"keyed_by": "passphrase"}}]}]}"#;
        golden("freebsd", &sys_of(&t), Some(Family::FreeBsd), None, geli);

        let t = tree(&[
            ("/etc/rc.conf", "keymap=\"german.iso\"\n"),
            ("/etc/wall_cmos_clock", ""),
        ]);
        zone(&t, "Europe/Berlin");
        golden("dragonfly", &sys_of(&t), Some(Family::DragonFly), None, PLAIN);

        let t = tree(&[
            ("/etc/wscons.conf", "#encoding sv\nencoding de.nodead\n"),
            ("/etc/rc.conf", "rtclocaltime=NO\n"),
        ]);
        zone(&t, "Europe/Zurich");
        golden("netbsd", &sys_of(&t), Some(Family::NetBsd), None, PLAIN);

        let t = tree(&[("/etc/kbdtype", "sg\n"), ("/etc/sysctl.conf", "kern.utc_offset=-60\n")]);
        zone(&t, "Europe/Zurich");
        let softraid = r#"{"disks": [{"name": "sd0", "kind": "disk"}],
            "softraid_volumes": [{"name": "sd1", "kind": "softraid", "duid": "217f006caef0ad87",
                "softraid": {"level": "CRYPTO", "chunks": ["sd0a"], "key": "passphrase"}}]}"#;
        golden("openbsd", &sys_of(&t), Some(Family::OpenBsd), None, softraid);

        let t = tree(&[
            ("/etc/default/init", "TZ=Europe/Berlin\nCMASK=022\n"),
            ("/etc/rtc_config", "zone_info=Europe/Berlin\nzone_lag=-3600\n"),
        ]);
        t.file("/usr/share/lib/zoneinfo/Europe/Berlin", tz(CET));
        let svcprop = "svcprop -p keymap/layout svc:/system/keymap:default";
        let (sys, _) = sys_with(&t, FakeRunner::default().with(svcprop, "German\n"));
        golden("illumos", &sys, Some(Family::Illumos), None, PLAIN);

        let t = Tree::new("keyboard");
        t.file(
            "/boot/home/config/settings/Time settings",
            b"HMF1\0\0\0\0CSTR\0timezone\0\x0e\0\0\0Europe/Berlin\0",
        );
        golden("haiku", &sys_of(&t), Some(Family::Haiku), None, PLAIN);
    }
}
