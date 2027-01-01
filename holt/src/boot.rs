//! The boot setup above the firmware: which loader boots the system and how
//! it's configured (GRUB, systemd-boot, shim), what's on the EFI system
//! partitions, the kernels and initramfs images in /boot, the kernel command
//! line, and the Debian packages behind all of it.

use crate::json::{Obj, Value};
use crate::sys::Sys;

// --- Package databases (boot/packages.rs) ---------------------------------------

mod gentoo_bls;
mod packages;
pub(crate) use packages::*;

// --- Shell-ish text -------------------------------------------------------------

/// Splits one line into words the way sh would for plain quoting: '...',
/// "..." (with \\ \" \$ escapes), and backslash escapes outside quotes.
/// Words glued to quotes ('a'\''b') come out as one word.
pub(crate) fn shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            ' ' | '\t' => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                for d in it.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    cur.push(d);
                }
            }
            '"' => {
                in_word = true;
                while let Some(d) = it.next() {
                    match d {
                        '"' => break,
                        '\\' if matches!(it.peek(), Some('"' | '\\' | '$' | '`')) => {
                            if let Some(esc) = it.next() {
                                cur.push(esc);
                            }
                        }
                        d => cur.push(d),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(d) = it.next() {
                    cur.push(d);
                }
            }
            '#' if !in_word => break,
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    words
}

/// Whether mkinitramfs's `maybe_add_conf` takes a conf.d file of NAME:
/// `basename "$1" | grep '^[[:alnum:]][[:alnum:]\._-]*$' | grep -qv
/// '\.dpkg-.*$'`, line by line as grep reads it (a name with a newline is
/// two lines): some line of letters, digits, `\` (a bracket expression's
/// backslash is itself), `.`, `_` and `-`, a letter or digit first, that
/// has no `.dpkg-`.  `[[:alnum:]]` as the C locale has it (ASCII).  That's
/// an approximation: mkinitramfs's greps run in the system's locale
/// (zh_CN.UTF-8 on openKylin), where `[[:alnum:]]` also matches non-ASCII
/// letters, so a conf.d file whose name has them is taken there and not
/// here.  Irrelevant in practice: no package or admin names one so.
fn initramfs_conf_name_taken(name: &str) -> bool {
    name.split('\n')
        .filter(|l| {
            l.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
                && l.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '\\' | '.' | '_' | '-'))
        })
        .any(|l| !l.contains(".dpkg-"))
}

/// initramfs-tools' settings as mkinitramfs sources them (openKylin 3.0
/// SP1's /usr/sbin/mkinitramfs, as Debian's): initramfs.conf; then each
/// conf.d file in /usr/share/initramfs-tools/conf.d whose name
/// /etc/initramfs-tools/conf.d has nothing at (`[ -e ]`: a dangling link
/// masks nothing), then each of /etc's, of both only those
/// `maybe_add_conf` takes (a name `initramfs_conf_name_taken` takes, there
/// by `[ -e ]`, not a directory); then each file of
/// /usr/share/initramfs-tools/conf-hooks.d (any name, there by `[ -e ]`,
/// not a directory).  Each directory in
/// name order (bytes: the C locale's glob; `*` leaves out dot names).
/// Every assignment in that order: the last of a name is the one that
/// counts.  Values as `parse_shell_assignments` has them: an expansion or
/// a command substitution is kept as written, not run.  Existence follows
/// links, as `[ -e ]` does (through the running /etc: on ostree, the
/// booted deployment's, kylin's overlay included).
pub(crate) fn initramfs_tools_conf(sys: &Sys) -> Vec<(String, String)> {
    const ETC: &str = "/etc/initramfs-tools/conf.d";
    const SHARE: &str = "/usr/share/initramfs-tools/conf.d";
    const HOOKS: &str = "/usr/share/initramfs-tools/conf-hooks.d";
    let there = |f: &str| std::fs::metadata(sys.p(f)).is_ok();
    let mut out = sys
        .read("/etc/initramfs-tools/initramfs.conf")
        .map(|t| parse_shell_assignments(&t))
        .unwrap_or_default();
    let names = |d: &str| {
        let mut v: Vec<String> = sys
            .list(d)
            .into_iter()
            .filter(|n| !n.starts_with('.'))
            .collect();
        v.sort();
        v
    };
    let share: Vec<String> = names(SHARE)
        .into_iter()
        .filter(|n| !there(&format!("{ETC}/{n}")))
        .filter(|n| initramfs_conf_name_taken(n))
        .collect();
    let etc: Vec<String> = names(ETC)
        .into_iter()
        .filter(|n| initramfs_conf_name_taken(n))
        .collect();
    let hooks = names(HOOKS);
    for (dir, list) in [(SHARE, share), (ETC, etc), (HOOKS, hooks)] {
        for n in list {
            let f = format!("{dir}/{n}");
            if !there(&f) || sys.is_dir(&f) {
                continue;
            }
            if let Some(t) = sys.read(&f) {
                out.extend(parse_shell_assignments(&t));
            }
        }
    }
    out
}

/// KEY=value assignments from a shell file like /etc/default/grub, values
/// unquoted; later assignments win.  Command substitutions are kept as
/// written.
pub(crate) fn parse_shell_assignments(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if k.is_empty()
            || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || k.starts_with('#')
        {
            continue;
        }
        let value = if v.starts_with('`') || v.starts_with("$(") {
            v.to_string()
        } else {
            shell_words(v).join(" ")
        };
        out.retain(|(key, _)| key != k);
        out.push((k.to_string(), value));
    }
    out
}

fn pairs_obj(pairs: &[(String, String)]) -> Value {
    let mut o = Obj::new();
    for (k, v) in pairs {
        o.put(k, v.as_str());
    }
    o.build()
}

// --- GRUB -------------------------------------------------------------------------

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct GrubCfg {
    /// Titles, submenu entries as "Submenu>Entry".
    pub entries: Vec<String>,
    pub search_uuids: Vec<String>,
    pub modules: Vec<String>,
    /// The first entry's `linux` line: kernel path and arguments.
    pub default_linux: Option<String>,
    pub default_initrd: Option<String>,
    pub prefix: Option<String>,
    pub configfile: Option<String>,
    /// `set lang=...`: grub-mkconfig writes it (with `insmod gettext`) when
    /// it ran with LANG set to something other than C.
    pub lang: Option<String>,
}

pub(crate) fn parse_grub_cfg(text: &str) -> GrubCfg {
    let mut g = GrubCfg::default();
    // Open blocks: Some(title) for submenus, None for other braces.
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut in_entry = 0usize;
    let mut first_entry_done = false;
    for raw in text.lines() {
        let w = shell_words(raw.trim());
        let Some(cmd) = w.first().map(String::as_str) else {
            continue;
        };
        let opens = raw.trim_end().ends_with('{');
        match cmd {
            "menuentry" | "submenu" => {
                let title = w.get(1).cloned().unwrap_or_default();
                if cmd == "menuentry" {
                    let mut path: Vec<&str> = stack.iter().flatten().map(String::as_str).collect();
                    path.push(&title);
                    g.entries.push(path.join(">"));
                    if opens {
                        in_entry = stack.len() + 1;
                    }
                }
                if opens {
                    stack.push(if cmd == "submenu" { Some(title) } else { None });
                }
                continue;
            }
            "}" => {
                if stack.len() == in_entry && in_entry > 0 {
                    in_entry = 0;
                    if !g.entries.is_empty() {
                        first_entry_done = true;
                    }
                }
                stack.pop();
                continue;
            }
            "insmod" => {
                for m in &w[1..] {
                    if !g.modules.contains(m) {
                        g.modules.push(m.clone());
                    }
                }
            }
            "search" | "search.fs_uuid" => {
                // "search ... --fs-uuid ... UUID" or "search.fs_uuid UUID var".
                let uuid = if cmd == "search.fs_uuid" {
                    w.get(1).cloned()
                } else if w.iter().any(|x| x == "--fs-uuid" || x == "-u") {
                    w.iter().skip(1).rfind(|x| !x.starts_with('-')).cloned()
                } else {
                    None
                };
                if let Some(u) = uuid {
                    if !g.search_uuids.contains(&u) {
                        g.search_uuids.push(u);
                    }
                }
            }
            "linux" | "linuxefi"
                if in_entry > 0 && !first_entry_done && g.default_linux.is_none() =>
            {
                g.default_linux = Some(w[1..].join(" "));
            }
            "initrd" | "initrdefi"
                if in_entry > 0 && !first_entry_done && g.default_initrd.is_none() =>
            {
                g.default_initrd = Some(w[1..].join(" "));
            }
            "set" => {
                if let Some(p) = w.get(1).and_then(|x| x.strip_prefix("prefix=")) {
                    g.prefix = Some(p.to_string());
                }
                if let (Some(l), true) = (
                    w.get(1).and_then(|x| x.strip_prefix("lang=")),
                    stack.is_empty(),
                ) {
                    g.lang = Some(l.to_string());
                }
            }
            "configfile" => g.configfile = w.get(1).cloned(),
            _ => {}
        }
        if opens && !matches!(cmd, "menuentry" | "submenu") {
            stack.push(None);
        }
    }
    g
}

/// grub-editenv's block: "# GRUB Environment Block" then key=value lines,
/// padded with '#'.
pub(crate) fn parse_grubenv(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            l.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect()
}

fn grub_json(sys: &Sys) -> Value {
    let mut o = Obj::new();
    // Fedora's GRUB lives in /boot/grub2.
    let dir = if !sys.is_dir("/boot/grub") && sys.is_dir("/boot/grub2") {
        "/boot/grub2"
    } else {
        "/boot/grub"
    };
    o.put("dir", dir);
    // Ubuntu's signed images' directory (x86_64-efi-signed), not a platform.
    let signed = format!("{}-signed", crate::arch::names_of(sys).grub_efi_target);
    let platforms: Vec<String> = sys
        .list(dir)
        .into_iter()
        .filter(|d| sys.is_dir(&format!("{dir}/{d}")) && d.contains('-') && *d != signed)
        .filter(|d| {
            sys.is_file(&format!("{dir}/{d}/normal.mod"))
                || sys.is_file(&format!("{dir}/{d}/core.img"))
                || sys.is_file(&format!("{dir}/{d}/core.efi"))
        })
        .collect();
    o.put("installed_platforms", platforms);
    match sys.read(&format!("{dir}/grub.cfg")) {
        Some(t) => {
            let g = parse_grub_cfg(&t);
            o.put(
                "grub_cfg",
                Obj::new()
                    .set("entries", g.entries)
                    .set("search_uuids", g.search_uuids)
                    .set("modules", g.modules)
                    .set("default_linux", g.default_linux)
                    .set("default_initrd", g.default_initrd)
                    .set("lang", g.lang),
            );
        }
        None => {
            if sys.exists(&format!("{dir}/grub.cfg")) {
                sys.warn(format!("{dir}/grub.cfg: not readable (run as root)"));
                o.put("grub_cfg", "unreadable");
            } else {
                o.put("grub_cfg", Value::Null);
            }
        }
    }
    o.put(
        "grubenv",
        sys.read(&format!("{dir}/grubenv"))
            .map(|t| pairs_obj(&parse_grubenv(&t))),
    );
    let mut defaults = sys
        .read("/etc/default/grub")
        .map(|t| parse_shell_assignments(&t))
        .unwrap_or_default();
    for f in sys.list("/etc/default/grub.d") {
        if f.ends_with(".cfg") {
            for (k, v) in sys
                .read(&format!("/etc/default/grub.d/{f}"))
                .map(|t| parse_shell_assignments(&t))
                .unwrap_or_default()
            {
                defaults.retain(|(key, _)| *key != k);
                defaults.push((k, v));
            }
        }
    }
    o.put("default_grub", pairs_obj(&defaults));
    o.put(
        "debconf",
        sys.read("/var/cache/debconf/config.dat")
            .map(|t| pairs_obj(&parse_debconf(&t, &["grub-pc/", "grub2/", "grub-efi/"]))),
    );
    o.build()
}

// --- EFI system partitions --------------------------------------------------------

/// Files under an ESP's EFI/ and loader/ directories (relative paths, sizes),
/// noting which ones are byte-identical copies (the removable-media fallback
/// EFI/BOOT/BOOTX64.EFI usually is one); then the kernels and initrds its
/// loader/entries name in other directories (sdbootutil's
/// /aeon/KVER/linux-HASH, kernel-install's /MACHINE-ID/KVER/linux), which
/// load's plan checks a read-only system's entries against
/// (load/transactional.rs).  Not those at its top: a /boot that is the ESP
/// keeps every kernel there, and boot.kernels lists them.
///
/// To `ESP_INVENTORY_DEPTH` directories below EFI/ and loader/, and about
/// `ESP_INVENTORY_CAP` files: the old walk's (each directory's entries
/// sorted, EFI/ before loader/, then the entries' kernels; it stops at the
/// first directory it starts with the cap's files listed, but lists a
/// directory it started whole).  When everything fits, that is every file,
/// as it always was.  Over that, the list is the old walk's files and, on
/// top, the files of the `drivers*` directories (rEFInd's EFI drivers,
/// which load's `--reformat` check reads) and of loader/entries, the
/// ESP's own kernels (`is_esp_kernel`: rEFInd boots those without a
/// driver, and that check says so) and the kernels the entries name, up to
/// the cap's of those (audit list A item
/// 13: a large rEFInd theme in EFI/BOOT used to fill the list before
/// EFI/refind's drivers); never fewer than the old walk listed, so what
/// the loader detection and load read from it (refind.conf,
/// BOOTX64.EFI...) stays.  Still in the walk's order.  `truncated` says
/// whether any file was left out, `truncated_drivers` names each
/// `drivers*` directory not listed whole (a deeper one too).  Both are
/// written on a list that left a file out, a non-empty directory deeper
/// than the walk goes included, whatever its length; `truncated` (false)
/// alone on one of the cap's files or more that left nothing out; neither
/// otherwise, as in a dump older than the flag (whose list of 500 or more
/// may have been cut, unsaid).
pub(crate) fn esp_inventory(sys: &Sys, mount: &str) -> Value {
    /// The tree under EFI/ and loader/: every file to the depth, in walk
    /// order, with its size, whether it is a priority file and whether the
    /// old walk listed it (`old`, how many it had listed); and the
    /// directories one below the depth, which aren't listed (non-empty ones
    /// only).
    #[derive(Default)]
    struct Tree {
        files: Vec<InvFile>,
        deeper: Vec<String>,
        old: usize,
    }
    /// OLD: whether the old walk got as far as this directory's parent.
    fn walk(sys: &Sys, base: &str, rel: &str, depth: usize, old: bool, t: &mut Tree) {
        let dir = format!("{base}/{rel}");
        let names = sys.list(&dir);
        if depth > ESP_INVENTORY_DEPTH {
            if !names.is_empty() {
                t.deeper.push(rel.to_string());
            }
            return;
        }
        // The old walk checked the cap only here, where a directory starts.
        let old = old && t.old < ESP_INVENTORY_CAP;
        let first = is_drivers_dir(rel) || rel.eq_ignore_ascii_case("loader/entries");
        for e in names {
            let r = format!("{rel}/{e}");
            let p = format!("{base}/{r}");
            if sys.is_dir(&p) {
                walk(sys, base, &r, depth + 1, old, t);
            } else if let Some(sz) = sys.file_size(&p) {
                t.old += usize::from(old);
                t.files.push(InvFile {
                    first: first || is_esp_kernel(&r),
                    path: r,
                    size: sz,
                    old,
                });
            }
        }
    }
    let mut tree = Tree::default();
    for top in sys.list(mount) {
        if top.eq_ignore_ascii_case("EFI") || top.eq_ignore_ascii_case("loader") {
            walk(sys, mount, &top, 0, true, &mut tree);
        }
    }
    // The kernels and initrds the entries name outside EFI/ and loader/,
    // once each (a priority file each).
    let mut kernels: Vec<InvFile> = Vec::new();
    let entries = format!("{mount}/loader/entries");
    for f in sys
        .list(&entries)
        .into_iter()
        .filter(|f| f.ends_with(".conf"))
    {
        for l in sys
            .read(&format!("{entries}/{f}"))
            .unwrap_or_default()
            .lines()
        {
            let mut w = l.split_whitespace();
            let (Some("linux" | "initrd"), Some(p)) = (w.next(), w.next()) else {
                continue;
            };
            let r = p.trim_start_matches('/').to_string();
            if !r.contains('/')
                || r.split('/').any(|c| c.is_empty() || c == "..")
                || tree.files.iter().any(|f| f.path.eq_ignore_ascii_case(&r))
                || kernels.iter().any(|f| f.path.eq_ignore_ascii_case(&r))
            {
                continue;
            }
            if let Some(sz) = sys.file_size(&format!("{mount}/{r}")) {
                // The old walk took one while it had fewer than the cap's.
                let old = tree.old < ESP_INVENTORY_CAP;
                tree.old += usize::from(old);
                kernels.push(InvFile {
                    path: r,
                    size: sz,
                    first: true,
                    old,
                });
            }
        }
    }
    let (files, truncated_drivers) = esp_inventory_cut(tree.files, kernels, &tree.deeper);
    let efi: Vec<&(String, u64)> = files
        .iter()
        .filter(|(p, _)| p.to_ascii_lowercase().ends_with(".efi"))
        .collect();
    let mut list = Vec::new();
    for (path, size) in &files {
        let mut o = Obj::new().set("path", path.as_str()).set("size", *size);
        if path.to_ascii_lowercase().ends_with(".efi") && *size <= 64 << 20 {
            let others = efi
                .iter()
                .filter(|(p, _)| p != path)
                .map(|(p, s)| (p.as_str(), *s));
            o.put_some(
                "same_as",
                byte_copy_of(sys, &format!("{mount}/{path}"), *size, others, mount),
            );
        }
        list.push(o.build());
    }
    let find = |want: &str| {
        files
            .iter()
            .find(|(p, _)| p.eq_ignore_ascii_case(want))
            .map(|(p, _)| p.clone())
    };
    let stub = find("EFI/debian/grub.cfg")
        .and_then(|p| sys.read(&format!("{mount}/{p}")))
        .map(|t| parse_grub_cfg(&t));
    let mut o = Obj::new().set("files", list).set(
        "debian_grub_stub",
        stub.map(|g| {
            Obj::new()
                .set("search_uuids", g.search_uuids)
                .set("prefix", g.prefix)
                .set("configfile", g.configfile)
        }),
    );
    // Said when the list is cut, and when it holds the cap's files though
    // nothing is cut; not otherwise, so that a list under the cap is the
    // one it always was (a dump older than the flag: no `truncated`, its
    // list cut or not when it holds the cap's files or more).
    if truncated_drivers.is_some() || files.len() >= ESP_INVENTORY_CAP {
        o.put("truncated", truncated_drivers.is_some());
    }
    o.put_some("truncated_drivers", truncated_drivers);
    o.build()
}

/// How many files `esp_inventory` lists of one ESP at most.
pub(crate) const ESP_INVENTORY_CAP: usize = 500;
/// How deep below EFI/ and loader/ it lists (EFI/ itself is 0).
const ESP_INVENTORY_DEPTH: usize = 4;

/// Whether REL (a file's path on an ESP) is a kernel of the ESP's own,
/// which rEFInd may boot without a driver: a vmlinuz* anywhere, or a file
/// under EFI/Linux/ (unified kernel images); load's `--reformat` check
/// (load/reformat.rs, refind_reads) reads the ESP's list the same way.
pub(crate) fn is_esp_kernel(rel: &str) -> bool {
    let l = rel.to_ascii_lowercase();
    l.rsplit('/').next().is_some_and(|f| f.starts_with("vmlinuz"))
        || l.starts_with("efi/linux/")
}

/// Whether REL (a directory's path on an ESP) is a `drivers*` directory,
/// where rEFInd keeps its EFI drivers (`EFI/refind/drivers_x64`), case
/// aside as FAT has it.
pub(crate) fn is_drivers_dir(rel: &str) -> bool {
    rel.rsplit('/')
        .next()
        .is_some_and(|d| d.to_ascii_lowercase().starts_with("drivers"))
}

/// A file `esp_inventory`'s walk found: its path on the ESP and size,
/// whether it is a priority file (a `drivers*` directory's, loader/entries',
/// an entry's kernel) and whether the old walk listed it.
struct InvFile {
    path: String,
    size: u64,
    first: bool,
    old: bool,
}

/// `esp_inventory`'s choice of files from the whole tree TREE (walk
/// order), the entries' KERNELS (after it) and the directories DEEPER than
/// it lists: all of them, in that order, when they fit the cap and nothing
/// is deeper, with None; else the old walk's files and the priority files
/// (up to the cap's of those), still in that order, with None when that
/// is every file and nothing is deeper, else Some of the `drivers*`
/// directories not listed whole (a deeper one among them).
fn esp_inventory_cut(
    tree: Vec<InvFile>,
    kernels: Vec<InvFile>,
    deeper: &[String],
) -> (Vec<(String, u64)>, Option<Vec<String>>) {
    let all: Vec<InvFile> = tree.into_iter().chain(kernels).collect();
    if all.len() <= ESP_INVENTORY_CAP && deeper.is_empty() {
        return (all.into_iter().map(|f| (f.path, f.size)).collect(), None);
    }
    // Never fewer than the old walk listed (the loader detection reads
    // refind.conf, BOOTX64.EFI and the like from this list); the priority
    // files on top, up to the cap's of them.
    let mut room = ESP_INVENTORY_CAP;
    let keep: Vec<bool> = all
        .iter()
        .map(|f| {
            let k = f.old || (f.first && room > 0);
            if f.first && room > 0 {
                room -= 1;
            }
            k
        })
        .collect();
    if keep.iter().all(|k| *k) && deeper.is_empty() {
        return (all.into_iter().map(|f| (f.path, f.size)).collect(), None);
    }
    let mut cut: Vec<String> = Vec::new();
    for (f, k) in all.iter().zip(&keep) {
        let dir = f.path.rsplit_once('/').map_or("", |(d, _)| d);
        if !k && is_drivers_dir(dir) && !cut.iter().any(|c| c == dir) {
            cut.push(dir.to_string());
        }
    }
    cut.extend(deeper.iter().filter(|d| is_drivers_dir(d)).cloned());
    let files = all
        .into_iter()
        .zip(keep)
        .filter_map(|(f, k)| k.then_some((f.path, f.size)))
        .collect();
    (files, Some(cut))
}

/// The first of `candidates` (a path under `under`, or an absolute path when
/// `under` is empty, and its size) that the file at `path`, of `size` bytes,
/// is a byte copy of.  Only a candidate of the same size is compared, a MiB
/// at a time (`Sys::same_bytes`) and stopping at the first MiB that differs,
/// so neither file is ever held in memory whole and a different one is
/// seldom read past its first MiB.
fn byte_copy_of<'a>(
    sys: &Sys,
    path: &str,
    size: u64,
    candidates: impl IntoIterator<Item = (&'a str, u64)>,
    under: &str,
) -> Option<&'a str> {
    candidates
        .into_iter()
        .filter(|&(_, n)| n == size)
        .map(|(p, _)| p)
        .find(|p| {
            let full = if under.is_empty() {
                (*p).to_string()
            } else {
                format!("{under}/{p}")
            };
            sys.same_bytes(path, &full) == Some(true)
        })
}

/// systemd-boot's loader.conf and its Boot Loader Specification entries,
/// each as an object of its `key value` lines in file order.
///
/// A key the file repeats keeps its first line's place and, mostly, its
/// last line's value; the Boot Loader Specification lets an entry repeat
/// two keys, and those say all their lines.  Several `options` lines are
/// one command line, their values joined with spaces in file order, as
/// systemd-boot joins them.  Several `initrd` lines are all loaded, in
/// order: `initrd` stays the last line's (what an older dump said, the
/// main initramfs after a microcode image), and `initrds`, after it, has
/// every one: an entry with `initrd /intel-ucode.img` then `initrd
/// /initramfs-linux.img` dumps initrd "/initramfs-linux.img" and initrds
/// ["/intel-ucode.img", "/initramfs-linux.img"].  An entry with one initrd
/// line has no `initrds`.  load's ESP check reads both
/// (load/transactional.rs, `bls_problems`).
pub(crate) fn systemd_boot_json(sys: &Sys, mount: &str) -> Option<Value> {
    let conf = sys.read(&format!("{mount}/loader/loader.conf"));
    let entries_dir = format!("{mount}/loader/entries");
    let entry_files: Vec<String> = sys
        .list(&entries_dir)
        .into_iter()
        .filter(|f| f.ends_with(".conf"))
        .collect();
    if conf.is_none() && entry_files.is_empty() {
        return None;
    }
    // BLS: an entry (not loader.conf) whose options and initrd lines repeat.
    let kv = |t: &str, bls: bool| {
        let mut o = Obj::new();
        let (mut options, mut initrds): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
        for l in t.lines() {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let (k, v) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
            let v = v.trim();
            match k {
                "options" if bls => {
                    options.extend((!v.is_empty()).then_some(v));
                    o.put(k, options.join(" "));
                }
                "initrd" if bls => {
                    initrds.extend((!v.is_empty()).then_some(v));
                    o.put(k, v);
                }
                _ => o.put(k, v),
            }
        }
        if initrds.len() > 1 {
            let at =
                o.0.iter()
                    .position(|(k, _)| k == "initrd")
                    .map_or(o.0.len(), |i| i + 1);
            o.0.insert(at, ("initrds".into(), Value::from(initrds)));
        }
        o.build()
    };
    let entries: Vec<Value> = entry_files
        .iter()
        .filter_map(|f| sys.read(&format!("{entries_dir}/{f}")).map(|t| (f, t)))
        .map(|(f, t)| {
            let mut v = kv(&t, true);
            if let Value::Obj(o) = &mut v {
                o.insert(0, ("file".into(), Value::from(f.as_str())));
            }
            v
        })
        .collect();
    Some(
        Obj::new()
            .set("loader_conf", conf.map(|t| kv(&t, false)))
            .set("entries", entries)
            .build(),
    )
}

// --- Proxmox VE's proxmox-boot-tool ------------------------------------------------

/// proxmox-boot-tool's list of the ESPs it keeps, one vfat volume ID a line.
pub(crate) const PROXMOX_BOOT_UUIDS: &str = "/etc/kernel/proxmox-boot-uuids";
/// Where dump mounts each of those ESPs, read-only, while it reads it.
pub(crate) const UNMOUNTED_ESP_MOUNTS: &str = crate::sys::RUN_DIR;

/// Where a backup's tree has the ESPs the installed system never mounts
/// (an ESP copy beside a RAID's, proxmox-boot-tool's), one per directory
/// named by its PARTUUID, or otherwise where two have one PARTUUID
/// (`Opener::tree_esps`; docs/design/stick-stacks.md, D9): `bko-holt
/// source open` mounts them there read-only, the dump lists them in
/// boot.esps and backup_sources at that path, and load mounts each
/// restored one there for the restore, then unmounts it and removes the
/// directories (`crate::load::espdir`), as it does `/run/bko-be`.
pub(crate) const TREE_ESP_DIR: &str = "/run/bko-esp";

/// One ESP proxmox-boot-tool keeps: its volume ID, the partition it is
/// (None: nothing has that ID), and what a read of it found (`mode` is
/// proxmox-boot-tool's: "systemd-boot", "grub-efi" or "grub-bios").
pub(crate) struct ProxmoxEsp {
    pub uuid: String,
    pub device: Option<String>,
    pub mode: Option<&'static str>,
    pub contents: Value,
    pub systemd_boot: Option<Value>,
    /// Where it was already mounted, when it was (then boot.esps has it).
    pub mounted_at: Option<String>,
}

/// `boot.proxmox_boot`, and its ESPs for boot.esps.
pub(crate) struct ProxmoxBoot {
    pub json: Value,
    pub esps: Vec<ProxmoxEsp>,
}

/// "Proxmox VE 9.2" from pve-manager's version (9.2.3), when it is installed.
pub(crate) fn proxmox_product(packages: &[Package]) -> Option<String> {
    let v = &find_package(packages, "pve-manager")?.version;
    let nums: Vec<&str> = v
        .split(|c: char| !c.is_ascii_digit())
        .filter(|n| !n.is_empty())
        .take(2)
        .collect();
    (!nums.is_empty()).then(|| format!("Proxmox VE {}", nums.join(".")))
}

/// The proxmox-boot-tool mode an ESP's files say: systemd-boot's loader,
/// GRUB's EFI image as proxmox-boot-tool names it, or GRUB's BIOS modules.
fn proxmox_mode(sys: &Sys, mount: &str, contents: &Value) -> Option<&'static str> {
    let has = |want: &str| {
        contents
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|f| {
                f.get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|p| p.eq_ignore_ascii_case(want))
            })
    };
    // The machine's names (crate::arch): systemd-bootx64.efi, grubx64.efi.
    let n = crate::arch::names_of(sys);
    if has(&format!("EFI/systemd/{}", n.systemd_boot)) {
        Some("systemd-boot")
    } else if has(&format!("EFI/proxmox/{}", n.grub)) {
        Some("grub-efi")
    } else if sys.is_dir(&format!("{mount}/grub/i386-pc")) {
        Some("grub-bios")
    } else {
        None
    }
}

/// F(AT) with the ESP DEV (a kernel name) mounted read-only at AT, a
/// directory dump makes under its run directory and removes after: the
/// way dump reads an ESP the running system doesn't mount (Proxmox's,
/// `TrueNAS`'s), as their own tools mount them only while they work.  None
/// when it can't be mounted, said with WHO (how the warnings name the ESP)
/// and WHAT (what the dump then lacks).
pub(crate) fn read_unmounted_esp<R>(
    sys: &Sys,
    who: &str,
    dev: &str,
    at: &str,
    what: &str,
    f: impl FnOnce(&str) -> R,
) -> Option<R> {
    let words = crate::sys::RoMountWords {
        cant_make: format!("ESP {who}: can't make {at} to read it"),
        mount_failed: format!(
            "ESP {who}: a read-only mount at {at} failed, so {what} aren't in this dump"
        ),
        still_mounted: format!(
            "ESP {who}: still mounted read-only at {at}; `umount {at}` when this dump is done"
        ),
    };
    sys.with_ro_mount(
        "vfat",
        "ro,noexec,nodev,nosuid",
        &format!("/dev/{dev}"),
        at,
        &words,
        f,
    )
}

/// `boot.proxmox_boot` (docs/design/proxmox.md): on Proxmox VE with
/// proxmox-boot-tool (ZFS root), the ESPs aren't mounted, only listed by
/// volume ID in /etc/kernel/proxmox-boot-uuids.  Each is found by that ID
/// (`resolve`, "UUID=ID" to a kernel name) and read as a mounted ESP is,
/// from a private read-only mount under /run/bko-holt, unmounted at once
/// (as proxmox-boot-tool itself mounts them); one already mounted
/// (`mounted`, device and mount point) is read where it is.  None when the
/// list or proxmox-kernel-helper isn't there.
pub(crate) fn proxmox_boot_json(
    sys: &Sys,
    packages: &[Package],
    resolve: &dyn Fn(&str) -> Option<String>,
    mounted: &[(String, String)],
) -> Option<ProxmoxBoot> {
    if !has_package(packages, "proxmox-kernel-helper") {
        return None;
    }
    let text = sys.read(PROXMOX_BOOT_UUIDS)?;
    let uuids: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect();
    let mut esps = Vec::new();
    for uuid in &uuids {
        let device = resolve(&format!("UUID={uuid}"));
        let mut e = ProxmoxEsp {
            uuid: uuid.clone(),
            device: device.clone(),
            mode: None,
            contents: Value::Null,
            systemd_boot: None,
            mounted_at: None,
        };
        let Some(dev) = device else {
            sys.warn_refused(format!("{PROXMOX_BOOT_UUIDS} lists ESP {uuid}, but no disk in this dump has a file system with that volume ID: bko-holt load refuses this layout; if that ESP's disk is gone, `proxmox-boot-tool clean` takes it off the list, and if --only-disk or --exclude-disk left it out, dump with it; then back up again"), None);
            esps.push(e);
            continue;
        };
        if let Some((_, m)) = mounted.iter().find(|(d, _)| *d == dev) {
            e.contents = esp_inventory(sys, m);
            e.mode = proxmox_mode(sys, m, &e.contents);
            e.systemd_boot = systemd_boot_json(sys, m);
            e.mounted_at = Some(m.clone());
            esps.push(e);
            continue;
        }
        // The ID names the mount point: only a volume ID's characters.
        if !sys.privileged
            || uuid.is_empty()
            || !uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        {
            esps.push(e);
            continue;
        }
        let at = format!("{UNMOUNTED_ESP_MOUNTS}/esp-{uuid}");
        let read = read_unmounted_esp(
            sys,
            &format!("{uuid} ({dev})"),
            &dev,
            &at,
            "its files and proxmox-boot-tool mode",
            |at| {
                let contents = esp_inventory(sys, at);
                let mode = proxmox_mode(sys, at, &contents);
                (contents, mode, systemd_boot_json(sys, at))
            },
        );
        if let Some((contents, mode, sd)) = read {
            e.contents = contents;
            e.mode = mode;
            e.systemd_boot = sd;
        }
        esps.push(e);
    }
    // (Not root: said once for the whole dump.)
    for e in esps.iter().filter(|e| sys.privileged && e.mode.is_none()) {
        if let Some(dev) = &e.device {
            sys.warn_refused(format!("ESP {} ({dev}): what proxmox-boot-tool boots from it (systemd-boot or GRUB) isn't known, as it couldn't be read or has neither: bko-holt load refuses this layout; see what `proxmox-boot-tool status` says of it (`proxmox-boot-tool init` sets one up), then dump and back up again", e.uuid), None);
        }
    }
    let manual: Option<Vec<String>> =
        sys.read("/etc/kernel/proxmox-boot-manual-kernels")
            .map(|t| {
                t.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect()
            });
    let json = Obj::new()
        .set("uuids", uuids.clone())
        .set(
            "esps",
            esps.iter()
                .map(|e| {
                    Obj::new()
                        .set("uuid", e.uuid.as_str())
                        .set("device", e.device.clone())
                        .set("mode", e.mode)
                        .set("contents", e.contents.clone())
                        .build()
                })
                .collect::<Vec<_>>(),
        )
        .set("cmdline", sys.read_trim("/etc/kernel/cmdline"))
        .set("pin", sys.read_trim("/etc/kernel/proxmox-boot-pin"))
        .set("manual_kernels", manual)
        .build();
    Some(ProxmoxBoot { json, esps })
}

// --- Kernels -----------------------------------------------------------------------

/// One kernel of boot.kernels (or of Solus's): its version, the directory
/// it is in when that isn't /boot, its image's and initrd's sizes, whether
/// it has a config, whether it is the running one and whether its modules
/// are installed (/lib/modules/V or /usr/lib/modules/V), in that order.
fn kernel_obj(
    sys: &Sys,
    v: &str,
    dir: Option<&str>,
    vmlinuz: Option<u64>,
    initrd: Option<u64>,
    config: bool,
    running: Option<&str>,
) -> Value {
    Obj::new()
        .set("version", v)
        .set_some("dir", dir)
        .set("vmlinuz_bytes", vmlinuz)
        .set("initrd_bytes", initrd)
        .set("config", config)
        .set("running", running == Some(v))
        .set(
            "modules_installed",
            sys.is_dir(&format!("/lib/modules/{v}"))
                || sys.is_dir(&format!("/usr/lib/modules/{v}")),
        )
        .build()
}

pub(crate) fn kernels_json(sys: &Sys, running: Option<&str>) -> Value {
    let mut versions: Vec<String> = Vec::new();
    let files = sys.list("/boot");
    // Gentoo's installkernel keeps the kernel's files it replaced as
    // vmlinuz-V.old, initramfs-V.img.old, config-V.old and
    // System.map-V.old: no kernel of their own, listed apart.  Under
    // systemd's kernel-install, its plugin (90-compat.install, layout grub)
    // names the kernel kernel-V.  PikaOS's booster keeps the image it
    // replaced as booster.img-V.dpkg-bak or .bak: set aside the same way.
    // PCLinuxOS's bootloader-config (rebuild-initrds) leaves the image it
    // replaced as initrd-V.img.old.
    let mut old_copies: Vec<&str> = Vec::new();
    for f in &files {
        // Gentoo genkernel 3's leftovers (kernel-genkernel-ARCH-K, its
        // initramfs and System.map): not a kernel named genkernel-ARCH-K.
        if f.split_once('-').is_some_and(|(_, v)| v.starts_with("genkernel-")) {
            continue;
        }
        if (f.ends_with(".old")
            && [
                "vmlinuz-",
                "kernel-",
                "initrd.img-",
                "config-",
                "System.map-",
                "initramfs-",
                "initrd-",
            ]
            .iter()
            .any(|p| f.starts_with(p)))
            || (f.starts_with("booster.img-") && (f.ends_with(".dpkg-bak") || f.ends_with(".bak")))
        {
            old_copies.push(f);
            continue;
        }
        // Debian's initrd.img-V, Arch's and Fedora's initramfs-V.img
        // (Mageia's initrd-V.img isn't a source of versions: its
        // initrd-desktop.img links would name flavours).  Alpine's are vmlinuz-FLAVOR and initramfs-FLAVOR, with no .img;
        // booster's (PikaOS) booster.img-V.
        let initramfs = f
            .strip_prefix("initramfs-")
            .map(|v| v.strip_suffix(".img").unwrap_or(v))
            .filter(|v| !v.ends_with("-fallback") && !v.ends_with("kdump"));
        for p in [
            "vmlinuz-",
            "kernel-",
            "initrd.img-",
            "config-",
            "System.map-",
            "initramfs-",
            "booster.img-",
        ] {
            let v = if p == "initramfs-" {
                initramfs
            } else {
                f.strip_prefix(p)
            };
            if let Some(v) = v {
                if !versions.iter().any(|x| x == v) {
                    versions.push(v.to_string());
                }
            }
        }
    }
    // A vmlinuz-X that is a symlink to another listed kernel's image is a
    // name for that kernel, not one of its own: Slackware's vmlinuz-huge
    // (to vmlinuz-huge-V), a flavour link (vmlinuz-desktop to
    // vmlinuz-V-desktop-1.mga10).  Its X would otherwise be a kernel with
    // an image and no modules (docs/design/mageia.md, decision 6).
    let alias_of = |x: &str| -> Option<String> {
        ["vmlinuz-", "kernel-"].iter().find_map(|p| {
            let target = sys.readlink(&format!("/boot/{p}{x}"))?;
            let name = target.rsplit('/').next().unwrap_or(&target).to_string();
            ["vmlinuz-", "kernel-"]
                .iter()
                .find_map(|q| name.strip_prefix(q).map(str::to_string))
        })
    };
    let aliases: Vec<String> = versions
        .iter()
        .filter(|x| alias_of(x).is_some_and(|w| w != **x && versions.contains(&w)))
        .cloned()
        .collect();
    versions.retain(|v| !aliases.contains(v));
    versions.sort_by(|a, b| crate::sys::natural_cmp(a, b));
    let mut list: Vec<Value> = versions
        .iter()
        .map(|v| {
            let vmlinuz = sys
                .file_size(&format!("/boot/vmlinuz-{v}"))
                .or_else(|| sys.file_size(&format!("/boot/kernel-{v}")));
            let initrd = sys
                .file_size(&format!("/boot/initrd.img-{v}"))
                .or_else(|| sys.file_size(&format!("/boot/initramfs-{v}.img")))
                .or_else(|| sys.file_size(&format!("/boot/initramfs-{v}")))
                .or_else(|| sys.file_size(&format!("/boot/booster.img-{v}")))
                // Mageia's (dracut's own name there, Slackware's
                // mkinitrd's under -current's installer, and PCLinuxOS's
                // mkinitrd's).
                .or_else(|| sys.file_size(&format!("/boot/initrd-{v}.img")));
            kernel_obj(
                sys,
                v,
                None,
                vmlinuz,
                initrd,
                sys.is_file(&format!("/boot/config-{v}")),
                running,
            )
        })
        .collect();
    // ostree's: /boot/ostree/STATEROOT-BOOTCSUM/vmlinuz-V and
    // initramfs-V.img, one directory per kernel and initramfs pair.
    for d in sys.list("/boot/ostree") {
        let dir = format!("/boot/ostree/{d}");
        if !sys.is_dir(&dir) {
            continue;
        }
        for f in sys.list(&dir) {
            let Some(v) = f.strip_prefix("vmlinuz-") else {
                continue;
            };
            let (vmlinuz, initrd) = (
                sys.file_size(&format!("{dir}/{f}")),
                sys.file_size(&format!("{dir}/initramfs-{v}.img")),
            );
            list.push(kernel_obj(
                sys,
                v,
                Some(&dir),
                vmlinuz,
                initrd,
                sys.is_file(&format!("{dir}/config-{v}")),
                running,
            ));
        }
    }
    let mut links = Obj::new();
    for l in [
        "/vmlinuz",
        "/vmlinuz.old",
        "/initrd.img",
        "/initrd.img.old",
        "/boot/vmlinuz",
        "/boot/initrd.img",
    ] {
        if let Some(t) = sys.readlink(l) {
            links.put(l, t);
        }
    }
    let mut o = Obj::new().set("installed", list).set("symlinks", links);
    if !old_copies.is_empty() {
        o.put("old_copies", old_copies);
    }
    o.build()
}

/// /proc/cmdline split into words, with the storage-related ones picked out.
/// The file's trailing newline is trimmed first (shell_words splits on
/// blanks only), so neither the last word nor its value carries it.
pub(crate) fn cmdline_json(cmdline: &str) -> Value {
    let cmdline = cmdline.trim();
    let words = shell_words(cmdline);
    let mut picked = Obj::new();
    for w in &words {
        let (k, v) = w.split_once('=').unwrap_or((w.as_str(), ""));
        if matches!(
            k,
            "root"
                | "rootflags"
                | "rootfstype"
                | "ro"
                | "rw"
                | "resume"
                | "resume_offset"
                | "cryptdevice"
                | "rd.luks.uuid"
                | "rd.luks.name"
                | "rd.lvm.vg"
                | "rd.lvm.lv"
                | "rd.md.uuid"
                | "rd.auto"
                | "zfs"
                | "zfsforce"
                | "boot"
                | "BOOT_IMAGE"
                | "init"
                | "systemd.mount-extra"
                | "rootdelay"
        ) {
            picked.put(k, v);
        }
    }
    Obj::new()
        .set("raw", cmdline)
        .set("words", words)
        .set("storage", picked)
        .build()
}

/// installkernel's configuration on Gentoo: the first of these that
/// exists, as installkernel itself reads them.
pub(crate) const INSTALL_CONF: &[&str] =
    &["/etc/kernel/install.conf", "/usr/lib/kernel/install.conf"];

/// Gentoo's initramfs generator is the owner's choice, not the
/// distribution's (docs/design/gentoo.md): installkernel's install.conf
/// names it (`initrd_generator`: dracut, ugrd or none; `uki_generator`; layout,
/// where the images go).  Without one: none if /boot has no initramfs-*,
/// genkernel if it's installed, else dracut if that is, else unknown
/// (which load refuses).  The generator, then the
/// boot.initramfs fields only Gentoo's dumps have: installkernel (the file
/// and its three keys, or null), evidence, and `lib_modules_initrd` (the
/// kernels with an image at /lib/modules/K/initrd, which load refuses
/// unless it is a kept generic UKI's: `gentoo_uki_initrd_kept`, which also
/// reads the evidence's USE=initramfs lines).
fn gentoo_initramfs(
    sys: &Sys,
    packages: &[Package],
) -> (Option<String>, Vec<(&'static str, Value)>) {
    let has = |p: &str| has_package(packages, p);
    let mut why: Vec<String> = Vec::new();
    let conf = INSTALL_CONF.iter().find(|p| sys.is_file(p)).map(|p| {
        (
            *p,
            sys.read(p)
                .map(|t| parse_shell_assignments(&t))
                .unwrap_or_default(),
        )
    });
    let key = |k: &str| {
        conf.as_ref()
            .and_then(|(_, a)| a.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()))
    };
    let installkernel = conf.as_ref().map(|(p, _)| {
        Obj::new()
            .set("conf", *p)
            .set("layout", key("layout"))
            .set("initrd_generator", key("initrd_generator"))
            .set("uki_generator", key("uki_generator"))
            .build()
    });
    // genkernel 3's leftovers (initramfs-genkernel-ARCH-K) are no kernel's
    // image (kernels_json skips them too), so they make no generator.
    let in_boot = sys.list("/boot").iter().any(|f| {
        f.starts_with("initramfs-")
            && !f.starts_with("initramfs-genkernel-")
            && !f.ends_with(".old")
    });
    let generator = match (&conf, key("initrd_generator").filter(|g| !g.is_empty())) {
        (Some((p, _)), Some(g)) => {
            why.push(format!("{p} says initrd_generator={g}"));
            g
        }
        (c, _) => {
            match c {
                Some((p, _)) => why.push(format!("{p} names no initrd_generator")),
                None => why.push(format!(
                    "no installkernel configuration ({})",
                    INSTALL_CONF.join(", ")
                )),
            }
            if !in_boot {
                why.push("/boot has no initramfs-*".into());
                "none".into()
            } else if has("genkernel") {
                why.push("genkernel is installed".into());
                "genkernel".into()
            } else if has("dracut") {
                why.push("/boot has initramfs-* and genkernel isn't installed".into());
                why.push("dracut is installed".into());
                "dracut".into()
            } else {
                // Not dracut's, as far as this can tell (a hand-made cpio,
                // better-initramfs, ugrd without installkernel): load
                // refuses it by name (GF1).
                why.push("/boot has initramfs-* and genkernel isn't installed".into());
                why.push("dracut isn't installed either".into());
                "unknown".into()
            }
        }
    };
    // The distribution kernels' USE=initramfs: a second clue, said beside
    // the first.
    for cat_pf in sys.list("/var/db/pkg/sys-kernel") {
        let Some((n, _)) = split_pf(&cat_pf) else {
            continue;
        };
        if !matches!(n, "gentoo-kernel-bin" | "gentoo-kernel") {
            continue;
        }
        let use_ = sys
            .read(&format!("/var/db/pkg/sys-kernel/{cat_pf}/USE"))
            .unwrap_or_default();
        let on = use_.split_whitespace().any(|w| w == "initramfs");
        why.push(format!(
            "{cat_pf} is built {} USE=initramfs",
            if on { "with" } else { "without" }
        ));
    }
    let lib_initrd: Vec<String> = sys
        .list("/lib/modules")
        .into_iter()
        .filter(|k| sys.is_file(&format!("/lib/modules/{k}/initrd")))
        .collect();
    let mut fields = vec![
        ("installkernel", installkernel.into()),
        ("evidence", why.into()),
        ("lib_modules_initrd", lib_initrd.into()),
    ];
    // ugrd's containers and key files (boot/ugrd.rs), when it has a
    // configuration: only then, so no other Gentoo dump changes.
    if let Some(u) = ugrd::json(sys) {
        fields.push(("ugrd", u));
    }
    (Some(generator), fields)
}

/// `initramfs_json` with no ESPs mounted, for the tests.
#[cfg(test)]
fn initramfs_json(sys: &Sys, packages: &[Package], ostree: bool) -> Value {
    initramfs_json_esps(sys, packages, ostree, &[])
}

/// boot.initramfs; `esps` (device, mount point) for Slackware's
/// elilo.conf initrd= lines.
fn initramfs_json_esps(
    sys: &Sys,
    packages: &[Package],
    ostree: bool,
    esps: &[(String, String)],
) -> Value {
    let has = |p: &str| has_package(packages, p);
    // Gentoo's and Slackware's generator is read from their own files,
    // with fields of their own beside it; so is Red Hat's mkinitrd's
    // (PCLinuxOS), after Slackware's, whose package has the same name.
    let (gentoo_generator, gentoo) = if is_gentoo(sys) && !ostree {
        gentoo_initramfs(sys, packages)
    } else if is_slackware(sys) {
        slackware_initramfs(sys, esps)
    } else if ostree {
        (None, Vec::new())
    } else {
        mkinitrd_rh(sys, packages).map_or((None, Vec::new()), |(g, f)| (Some(g.to_string()), f))
    };
    // AerynOS: each kernel package ships its initramfs (/usr/lib/kernel's
    // *.initrd), which blsforme copies to the ESP; nothing is generated.
    // ostree: the image's own, in /boot/ostree (its directory is named after
    // the kernel's and initramfs's checksum), though dracut is installed.
    // Solus: each kernel package ships its dracut initrd, built when the
    // package was (/usr/lib64/kernel/initrd-com.solus-project.FLAVOUR.V-R,
    // with /usr/lib a link to lib64), which clr-boot-manager copies to the
    // ESP; dracut is installed, but nothing on the machine runs it.
    let prebuilt = ostree
        || sys
            .list("/usr/lib/kernel")
            .iter()
            .any(|f| f.ends_with(".initrd"))
        || ["/usr/lib64/kernel", "/usr/lib/kernel"]
            .iter()
            .any(|d| sys.list(d).iter().any(|f| f.starts_with(SOLUS_INITRD)));
    // MocaccinoOS: mocaccino-dracut's dracut, whatever luet names its package.
    let mocaccino = !ostree && is_mocaccino(sys);
    let generator = if let Some(g) = gentoo_generator.as_deref() {
        Some(g)
    } else if mocaccino {
        Some("dracut")
    } else if prebuilt {
        Some("prebuilt")
    } else if has("mkinitcpio") {
        Some("mkinitcpio")
    } else if has("booster") {
        // PikaOS: booster's package puts its own update-initramfs over
        // Debian's, and initramfs-tools or dracut may be installed beside it.
        Some("booster")
    } else if has("dracut") {
        Some("dracut")
    } else if has("initramfs-tools") {
        Some("initramfs-tools")
    } else if has("tiny-initramfs") {
        Some("tiny-initramfs")
    } else if has("mkinitfs") {
        Some("mkinitfs")
    } else {
        None
    };
    let conf = initramfs_tools_conf(sys);
    let resume = sys
        .read("/etc/initramfs-tools/conf.d/resume")
        .and_then(|t| {
            parse_shell_assignments(&t)
                .into_iter()
                .find(|(k, _)| k == "RESUME")
                .map(|(_, v)| v)
        });
    // The last assignment wins, as mkinitramfs sources them.
    let pick = |k: &str| {
        conf.iter()
            .rfind(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
    };
    let mut o = Obj::new()
        .set("generator", generator)
        .set("modules", pick("MODULES"))
        .set("compress", pick("COMPRESS"))
        .set("resume", resume)
        .set("crypttab_in_initramfs", sys.is_file("/etc/crypttab"));
    for (k, v) in gentoo {
        o.put(k, v);
    }
    // No generator bko-holt knows, or one that isn't update-initramfs's:
    // load runs update-initramfs only when the source has it.
    if matches!(generator, None | Some("tiny-initramfs")) && sys.is_file(UPDATE_INITRAMFS) {
        o.put("update_initramfs", true);
    }
    if generator == Some("booster") {
        o.put("booster", booster_json(sys));
    }
    // mkinitcpio's encrypt hook's own key file, which crypttab may not
    // name (pearOS): only where there is one, so no other dump changes.
    if generator == Some("mkinitcpio") {
        o.put_some("encrypt_key", crate::keyboard::encrypt_hook_key(sys));
    }
    // dracut's install_items carrying a key file crypttab doesn't name
    // (MocaccinoOS's Calamares): likewise only where there is one.
    if generator == Some("dracut") {
        o.put_some("dracut_key", crate::keyboard::dracut_key(sys));
    }
    // MocaccinoOS: whether its mocaccino-dracut is there, which load runs.
    if mocaccino {
        o.put("mocaccino_dracut", sys.is_file(MOCACCINO_DRACUT));
        o.put_some("mocaccino_dracut_conf", mocaccino_dracut_conf(sys));
    }
    o.build()
}

/// `MocaccinoOS`'s initramfs maker (docs/design/mocaccino.md).
pub(crate) const MOCACCINO_DRACUT: &str = "/usr/bin/mocaccino-dracut";

/// The file mocaccino-dracut sources first, which can set its variables.
pub(crate) const MOCACCINO_DRACUT_CONF: &str = "/etc/mocaccino-dracut.conf";

/// mocaccino-dracut's variables that /etc/mocaccino-dracut.conf can set
/// (`${VAR:-default}` in the script): where its images go and what they
/// and the kernels are called, then dracut's arguments.
pub(crate) const MOCACCINO_DRACUT_VARS: [&str; 7] = [
    "MOCACCINO_INITRD_DIR",
    "MOCACCINO_INITRD_PREFIX",
    "MOCACCINO_KERNEL_PREFIX",
    "MOCACCINO_INITRD_SUFFIX",
    "MOC_DEFAULT_KTYPE",
    "MOC_ARCH",
    "MOCACCINO_DRACUT_COMMON_ARGS",
];

/// `boot.initramfs.mocaccino_dracut_conf`: with /etc/mocaccino-dracut.conf
/// there, which of `MOCACCINO_DRACUT_VARS` it names (any line that isn't a
/// comment with the name as a word: bash sources the file, so a name
/// anywhere may set it), and "source" where it sources another file or
/// runs eval, which could set anything; null when it can't be read.
/// None without the file.
pub(crate) fn mocaccino_dracut_conf(sys: &Sys) -> Option<Value> {
    if !sys.exists(MOCACCINO_DRACUT_CONF) && sys.readlink(MOCACCINO_DRACUT_CONF).is_none() {
        return None;
    }
    let Some(t) = sys.read(MOCACCINO_DRACUT_CONF) else {
        return Some(Value::Null);
    };
    let mut named: Vec<&str> = Vec::new();
    for l in t.lines() {
        let l = l.trim_start();
        if l.starts_with('#') {
            continue;
        }
        let words: Vec<&str> = l
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        for v in MOCACCINO_DRACUT_VARS {
            if words.contains(&v) && !named.contains(&v) {
                named.push(v);
            }
        }
        let dot = l.split([';', '&', '|', '(', '{']).any(|c| {
            let c = c.trim_start();
            c == "." || c.starts_with(". ") || c.starts_with(".\t")
        });
        let sources = dot || words.contains(&"source") || words.contains(&"eval");
        if sources && !named.contains(&"source") {
            named.push("source");
        }
    }
    Some(Value::Arr(named.into_iter().map(Value::from).collect()))
}

/// Debian's initramfs-tools' tool, which other generators' packages put
/// their own in place of.
const UPDATE_INITRAMFS: &str = "/usr/sbin/update-initramfs";
/// booster's configuration file.
pub(crate) const BOOSTER_YAML: &str = "/etc/booster.yaml";

/// The keys of /etc/booster.yaml that decide what booster puts in an image,
/// each null when the file (or the key) is absent: universal (all modules,
/// or only this machine's) and `enable_lvm` as booleans, the module lists and
/// the compression as written.
fn booster_json(sys: &Sys) -> Value {
    let text = sys.read(BOOSTER_YAML);
    let keys = text.as_deref().map(parse_flat_yaml).unwrap_or_default();
    let key = |k: &str| {
        keys.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
    };
    let flag = |k: &str| {
        key(k).map(|v| match v.to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" => Value::from(true),
            "false" | "no" | "off" => Value::from(false),
            _ => Value::from(v),
        })
    };
    Obj::new()
        .set("conf", text.is_some().then_some(BOOSTER_YAML))
        .set("universal", flag("universal"))
        .set("enable_lvm", flag("enable_lvm"))
        .set("modules", key("modules"))
        .set("modules_force_load", key("modules_force_load"))
        .set("compression", key("compression"))
        .build()
}

/// A YAML file's top-level `key: value` lines (booster.yaml's are flat):
/// indented lines, list items and comments skipped, a trailing ` #`
/// comment dropped, a quoted value unquoted.  A key with no value on its
/// line (a nested map) is left out.
pub(crate) fn parse_flat_yaml(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t', '#', '-']) {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.split(" #").next().unwrap_or("").trim();
        if k.is_empty() || v.is_empty() {
            continue;
        }
        let v = if v.len() >= 2
            && ((v.starts_with('"') && v.ends_with('"'))
                || (v.starts_with('\'') && v.ends_with('\'')))
        {
            &v[1..v.len() - 1]
        } else {
            v
        };
        out.push((k.trim().to_string(), v.to_string()));
    }
    out
}

// --- Which loader ------------------------------------------------------------------

/// What the report already knows that decides the loader.
pub(crate) struct Evidence<'a> {
    pub uefi: bool,
    /// The file of the entry the firmware booted (`BootCurrent`).
    pub current_file: Option<String>,
    pub loader_info: Option<String>,
    pub shim_variables: bool,
    /// (disk, boot code kind) for every disk.
    pub mbr_codes: Vec<(String, String)>,
    /// The disks under / and /boot, whose MBRs count before the others'.
    pub boot_disks: Vec<String>,
    pub packages: &'a [Package],
    pub esp_files: Vec<String>,
    /// The ESP file the fallback path (EFI/BOOT/BOOTX64.EFI, or ARM64's
    /// BOOTAA64.EFI) is a byte copy of, if any
    /// (`esp_inventory`'s `same_as)`: shim's, when the fallback path is shim.
    pub fallback_copy_of: Option<String>,
    /// The ESP paths of the `ZFSBootMenu` images on mounted ESPs
    /// (`crate::zfsbootmenu::find_images`), `EFI/ZBM/VMLINUZ.EFI`.
    pub zbm_images: Vec<String>,
    /// The dump runs in a source the rescue stick opened (`Sys::source`):
    /// `current_file` is then the file of NVRAM's first boot entry for the
    /// system's ESPs (the stick's own boot isn't the system's), and
    /// `loader_info` and `shim_variables` are left unset; a loader found on
    /// an ESP with shim beside it is taken as loaded by shim.
    pub offline: bool,
}

/// A loader whose boot code an MBR holds.
#[derive(Clone, Copy)]
struct MbrLoader<'e> {
    disk: &'e str,
    /// As boot.loader.name has it.
    name: &'static str,
    /// The loader in words, and its code.
    called: &'static str,
    code: &'static str,
}

/// The loader of DISK's MBR, by its boot code's KIND (`crate::bootcode`);
/// None for no loader's.
fn mbr_loader<'e>(disk: &'e str, kind: &str) -> Option<MbrLoader<'e>> {
    let (name, called, code) = match kind {
        "grub2" => ("grub", "GRUB 2", "boot.img"),
        "syslinux" => ("syslinux", "syslinux", "mbr.bin"),
        "grub-legacy" => ("grub-legacy", "GRUB Legacy", "stage1"),
        "lilo" => ("lilo", "LILO", "first stage"),
        _ => return None,
    };
    Some(MbrLoader {
        disk,
        name,
        called,
        code,
    })
}

/// The loader that a BIOS system starts by, from the MBRs: that of the disks
/// under / and /boot, and that of every disk alike.  The first counts where
/// there is one: another disk's MBR may hold the loader of another system, or
/// of one long gone.  In each, GRUB 2 comes before the others, else the first
/// disk's.
fn mbr_loaders<'e>(e: &'e Evidence<'_>) -> (Option<MbrLoader<'e>>, Option<MbrLoader<'e>>) {
    let first = |found: Vec<MbrLoader<'e>>| {
        let grub = found.iter().find(|l| l.name == "grub");
        grub.or(found.first()).copied()
    };
    let all: Vec<MbrLoader<'e>> = e
        .mbr_codes
        .iter()
        .filter_map(|(disk, kind)| mbr_loader(disk, kind))
        .collect();
    // Syslinux's mbr.bin is also what others use as a generic MBR, so on the
    // system's own disks it counts only where syslinux is installed.
    let syslinux = ["extlinux", "syslinux"]
        .iter()
        .any(|p| has_package(e.packages, p));
    let own = all
        .iter()
        .filter(|l| e.boot_disks.iter().any(|d| d == l.disk))
        .filter(|l| l.name != "syslinux" || syslinux)
        .copied()
        .collect();
    (first(own), first(all))
}

/// A warning where the MBRs of a BIOS system's own disks hold another loader
/// than one that would come first among all the disks (`mbr_loaders`): old
/// code may be left there, and the source is still here to put it right.
/// LILO_CONF: the dump has boot.lilo, without which load can't run lilo.
fn warn_other_mbr(sys: &Sys, e: &Evidence<'_>, lilo_conf: bool) {
    let (Some(own), Some(any)) = mbr_loaders(e) else {
        return;
    };
    if e.uefi || own.name == any.name {
        return;
    }
    let (disk, loader, other) = (own.disk, own.called, any.called);
    let found = format!(
        "{disk}, a disk under / or /boot, has {loader}'s boot code in its MBR, and {} has {other}'s: this dump takes {loader} for the loader that starts this system",
        any.disk
    );
    let way = format!("if {other} starts it, install {other} on {disk} too, and dump again");
    if own.name == "lilo" && lilo_conf {
        sys.warn(format!(
            "{found}, and bko-holt load will install LILO, not {other}; {way}"
        ));
    } else {
        let only = if own.name == "lilo" {
            " here (it does so only on Slackware, by /etc/lilo.conf)"
        } else {
            ""
        };
        sys.warn_refused(
            format!("{found}, and bko-holt load can't install {loader}{only}, so it refuses this dump; {way}"),
            None,
        );
    }
}

/// The loader on `x86_64` (`crate::arch::X86_64`'s names), for the tests.
#[cfg(test)]
pub(crate) fn detect_loader(e: &Evidence<'_>) -> Value {
    detect_loader_on(e, &crate::arch::X86_64)
}

/// The loader, from E, on a machine whose boot files have N's names
/// (`crate::arch`: grubx64.efi or grubaa64.efi, and so on).
pub(crate) fn detect_loader_on(e: &Evidence<'_>, n: &crate::arch::Names) -> Value {
    let has = |p: &str| has_package(e.packages, p);
    let mut why: Vec<String> = Vec::new();
    let mut name: Option<&str> = None;
    let mut shim = false;
    if e.uefi {
        if let Some(f) = &e.current_file {
            let u = f.to_ascii_uppercase().replace('/', "\\");
            why.push(if e.offline {
                format!("NVRAM's first boot entry for the system's ESPs boots {f}")
            } else {
                format!("firmware booted {f}")
            });
            let zbm = e
                .zbm_images
                .iter()
                .find(|p| u.trim_start_matches('\\') == p.to_ascii_uppercase().replace('/', "\\"));
            if let Some(p) = zbm {
                // ZFSBootMenu (crate::zfsbootmenu): a unified kernel image
                // whose name says nothing a loader's would.
                name = Some("zfsbootmenu");
                why.push(format!("that is a ZFSBootMenu image ({p})"));
            } else if has(CBM)
                && u.trim_start_matches('\\')
                    .eq_ignore_ascii_case(&CBM_SHIM.replace('/', "\\"))
            {
                // clr-boot-manager's names (Solus): shim as bootloaderx64.efi,
                // and systemd-boot as the grubx64.efi it loads.
                shim = true;
                name = Some("systemd-boot");
                why.push(format!("that is clr-boot-manager's shim ({CBM_SHIM}), which loads systemd-boot as {CBM_SD_BOOT}"));
            } else if u.contains("SHIM") {
                shim = true;
                // Shim in another loader's own directory loads that loader
                // (refind-install --shim: rEFInd as grubx64.efi beside it in
                // EFI/refind; openSUSE's sdbootutil: systemd-boot as grub.efi
                // in EFI/systemd); elsewhere it loads GRUB.
                name = Some(if u.contains("\\REFIND\\") {
                    "refind"
                } else if u.contains("\\LIMINE\\") {
                    "limine"
                } else if u.contains("\\EFI\\SYSTEMD\\") {
                    "systemd-boot"
                } else {
                    "grub"
                });
                if let Some(l) = name.filter(|&l| l != "grub") {
                    why.push(format!(
                        "that is shim in {l}'s own directory, which loads {l}"
                    ));
                }
            } else if u.contains("GRUB") {
                name = Some("grub");
            } else if u.contains("SYSTEMD-BOOT") || u.contains("\\EFI\\SYSTEMD\\") {
                name = Some("systemd-boot");
            } else if u.contains("REFIND") {
                name = Some("refind");
            } else if u.contains("LIMINE") {
                name = Some("limine");
            } else if u.ends_with("\\ELILO.EFI") {
                // Slackware's eliloconfig: \EFI\Slackware\elilo.efi.
                name = Some("elilo");
            } else if u.ends_with(&n.fallback_dp()) {
                why.push("that is the removable-media fallback path".into());
                // AnduinOS's installer copies shim there, with GRUB and
                // MokManager beside it; with Secure Boot off, shim may set no
                // MOK variables to tell by.
                if let Some(of) = e
                    .fallback_copy_of
                    .as_deref()
                    .filter(|p| p.to_ascii_lowercase().ends_with(&format!("/{}", n.shim)))
                {
                    shim = true;
                    why.push(format!("{} is a copy of {of}", n.fallback));
                } else if let Some(of) = e
                    .fallback_copy_of
                    .as_deref()
                    .filter(|p| has(CBM) && p.eq_ignore_ascii_case(CBM_SHIM))
                {
                    // clr-boot-manager copies its shim there too (Solus).
                    shim = true;
                    name = Some("systemd-boot");
                    why.push(format!("{} is a copy of {of}, clr-boot-manager's shim, which loads systemd-boot as {CBM_SD_BOOT}", n.fallback));
                }
            }
        }
        if let Some(info) = &e.loader_info {
            why.push(format!("LoaderInfo says {info:?}"));
            if info.starts_with("GRUB") {
                name = name.or(Some("grub"));
            } else if info.starts_with("systemd-boot") {
                name = Some("systemd-boot");
            } else if info.starts_with("Limine") {
                // Limine sets LoaderInfo ("Limine 12.9.6") too: the only word
                // left when the firmware booted its copy at the fallback
                // path, as with no NVRAM entry (cachyos-zfs under vm-run).
                name = Some("limine");
            }
        }
        if e.shim_variables {
            why.push("shim's MOK variables are set".into());
            shim = true;
        }
        if name.is_none() {
            let lc: Vec<String> = e.esp_files.iter().map(|f| f.to_ascii_lowercase()).collect();
            if let Some(p) = e.zbm_images.first() {
                name = Some("zfsbootmenu");
                why.push(format!("an ESP holds a ZFSBootMenu image ({p})"));
            } else if has(CBM) && lc.iter().any(|f| f.eq_ignore_ascii_case(CBM_SD_BOOT)) {
                // Before grubx64.efi's rule: clr-boot-manager's is systemd-boot.
                name = Some("systemd-boot");
                why.push(format!(
                    "an ESP holds clr-boot-manager's {CBM_SD_BOOT}, which is systemd-boot"
                ));
                if lc.iter().any(|f| f.eq_ignore_ascii_case(CBM_SHIM)) {
                    shim = true;
                    why.push(format!("and its shim, {CBM_SHIM}"));
                }
            } else if lc.iter().any(|f| f.ends_with(&format!("/{}", n.grub))) {
                name = Some("grub");
                why.push(format!("an ESP holds {}", n.grub));
                // Offline, with no boot entry that names the loader: shim in the same
                // directory loads it (EFI/ubuntu/shimx64.efi beside
                // EFI/ubuntu/grubx64.efi); the running system's MOK
                // variables would have said so.
                // Also when NVRAM's entry named nothing known (a shared
                // ESP's Windows Boot Manager, the fallback path).
                if e.offline && !shim {
                    // shim.efi: SUSE's name for it (EFI/opensuse/shim.efi).
                    let beside = lc.iter().find_map(|f| {
                        let dir = f.strip_suffix(&format!("/{}", n.grub))?;
                        [n.shim, "shim.efi"].iter().find_map(|sh| {
                            let s = format!("{dir}/{sh}");
                            let i = lc.iter().position(|x| *x == s)?;
                            e.esp_files.get(i).cloned()
                        })
                    });
                    if let Some(s) = beside {
                        shim = true;
                        why.push(format!("shim ({s}) is beside it"));
                    }
                }
            } else if lc
                .iter()
                .any(|f| f.ends_with(&format!("/{}", n.systemd_boot)))
            {
                name = Some("systemd-boot");
                why.push(format!("an ESP holds {}", n.systemd_boot));
            } else if lc.iter().any(|f| {
                f == "limine.conf" || f.ends_with("/limine.conf") || f.starts_with("efi/limine/")
            }) {
                // esp_inventory's paths are relative to the ESP: EFI/limine/.
                name = Some("limine");
                why.push("an ESP holds Limine's EFI/limine/ or limine.conf".into());
            } else if lc
                .iter()
                .any(|f| f.ends_with(&format!("/{}", n.refind)) || f.ends_with("/refind.conf"))
            {
                // PikaOS's installer copies rEFInd to EFI/BOOT too, and its
                // "BOOTX64 mode" makes no boot entry: the firmware boots the
                // fallback path, which names no loader.
                name = Some("refind");
                why.push(format!("an ESP holds rEFInd's {} or refind.conf", n.refind));
            } else if lc.iter().any(|f| {
                f.ends_with("/elilo.efi")
                    || f.ends_with("/elilo.conf")
                    || f.ends_with("/elilo-x86_64.conf")
            }) {
                // Slackware's test guests boot ELILO's copy at the fallback
                // path (EFI/BOOT, with its elilo.conf) under blank NVRAM.
                name = Some("elilo");
                why.push("an ESP holds ELILO's elilo.efi or elilo.conf".into());
            }
        }
    } else {
        for (disk, kind) in &e.mbr_codes {
            if let Some(l) = mbr_loader(disk, kind) {
                why.push(format!("{disk}'s MBR holds {}'s {}", l.called, l.code));
            }
        }
        let (own, any) = mbr_loaders(e);
        let (own, any) = (own.map(|l| l.name), any.map(|l| l.name));
        if own.is_some() && own != any {
            why.push(format!(
                "/ and /boot are on {}, whose MBR counts before another disk's",
                e.boot_disks.join(", ")
            ));
        }
        name = own.or(any);
    }
    let package = match (name, e.uefi) {
        // Chimera's (and Void's) GRUB for each platform is grub-PLATFORM;
        // Fedora's (and its atomic desktops') is grub2-efi-x64.
        // AnduinOS's own GRUB, first: when it's installed, it's the one on
        // the ESP.
        // The names are crate::arch's, the machine's own.
        (Some("grub"), true) => n.grub_efi_packages.iter().copied().find(|p| has(p)),
        // PCLinuxOS's (told by nash, which only it has) is "grub2", the name
        // of openSUSE's and Mageia's too, whose dumps name none.
        (Some("grub"), false) => n
            .grub_bios_packages
            .iter()
            .copied()
            .find(|p| has(p))
            .or_else(|| (has("nash") && has("grub2")).then_some("grub2")),
        (Some("systemd-boot"), _) => ["systemd-boot"].into_iter().find(|p| has(p)),
        (Some("refind"), _) => ["refind"].into_iter().find(|p| has(p)),
        (Some("limine"), _) => ["limine"].into_iter().find(|p| has(p)),
        (Some("syslinux"), _) => ["extlinux", "syslinux"].into_iter().find(|p| has(p)),
        (Some("lilo"), false) => ["lilo"].into_iter().find(|p| has(p)),
        (Some("elilo"), true) => ["elilo"].into_iter().find(|p| has(p)),
        (Some("zfsbootmenu"), _) => ["zfsbootmenu"].into_iter().find(|p| has(p)),
        _ => None,
    };
    if let Some(p) = package {
        why.push(format!("package {p} is installed"));
    } else if name.is_none() {
        // Last resort: what's installed.
        for &(p, l) in n.last_resort_packages {
            if has(p) {
                name = Some(l);
                why.push(format!("only evidence: package {p} is installed"));
                break;
            }
        }
    }
    // Debian's signed shim, Fedora's, AnduinOS's.
    let shim_package = (e.uefi && shim)
        .then(|| n.shim_packages.iter().copied().find(|p| has(p)))
        .flatten();
    let mut o = Obj::new()
        .set("name", name.unwrap_or("unknown"))
        .set("firmware", if e.uefi { "uefi" } else { "bios" })
        .set("via_shim", e.uefi && shim)
        .set("package", package);
    o.put_some("shim_package", shim_package);
    // What writes the loader and the kernels to the ESP, when it isn't the
    // loader's own tool: clr-boot-manager (Solus), on either firmware.
    o.put_some("manager", has(CBM).then_some(CBM));
    o.set("evidence", why).build()
}

/// The file of the first boot entry in NVRAM's `BootOrder` (EFI_BOOT,
/// `crate::efi::boot_json`) whose partition is one of ESP_DEVS, the
/// system's own ESPs: in a source the stick opened, what the firmware
/// boots when the stick is gone.  Windows Boot Manager's entry on a
/// shared ESP (`\EFI\Microsoft\`) is never the Linux system's loader,
/// so passed over.
pub(crate) fn offline_boot_file(efi_boot: &Value, esp_devs: &[String]) -> Option<String> {
    let mut entries: Vec<(u64, String)> = efi_boot
        .get("entries")
        .and_then(Value::as_array)?
        .iter()
        .filter(|e| {
            e.at(&["partition", "device"])
                .and_then(Value::as_str)
                .is_some_and(|d| esp_devs.iter().any(|x| x == d))
        })
        .filter_map(|e| {
            Some((
                e.get("in_boot_order").and_then(Value::as_u64)?,
                e.get("file").and_then(Value::as_str)?.to_string(),
            ))
        })
        .filter(|(_, f)| {
            !f.to_ascii_uppercase()
                .replace('/', "\\")
                .contains("\\EFI\\MICROSOFT\\")
        })
        .collect();
    entries.sort();
    entries.into_iter().next().map(|(_, f)| f)
}

/// clr-boot-manager's package (Solus, docs/design/solus.md).
pub(crate) const CBM: &str = "clr-boot-manager";
/// clr-boot-manager's shim on the ESP (shim-signed's shimx64.efi, renamed).
pub(crate) const CBM_SHIM: &str = "EFI/com.solus-project/bootloaderx64.efi";
/// The systemd-boot it copies beside its shim, by the name shim loads.
pub(crate) const CBM_SD_BOOT: &str = "EFI/com.solus-project/grubx64.efi";
/// The NVRAM entry clr-boot-manager makes for its shim.
pub(crate) const CBM_ENTRY: &str = "Solus Linux Bootloader";
/// The start of a Solus kernel package's prebuilt initrd's name.
pub(crate) const SOLUS_INITRD: &str = "initrd-com.solus-project.";
/// The start of a Solus kernel's name in its package's directory.
pub(crate) const SOLUS_KERNEL: &str = "com.solus-project.";

/// A Solus kernel's file name, com.solus-project.FLAVOUR.VER-REL, as
/// `uname -r` says it: VER-REL.FLAVOUR (com.solus-project.current.7.3.4-373
/// is 7.3.4-373.current).
pub(crate) fn solus_kernel_version(file: &str) -> Option<String> {
    let (flavour, vr) = file.strip_prefix(SOLUS_KERNEL)?.split_once('.')?;
    let (ver, rel) = vr.rsplit_once('-')?;
    (!flavour.is_empty()
        && !ver.is_empty()
        && !rel.is_empty()
        && rel.bytes().all(|c| c.is_ascii_digit()))
    .then(|| format!("{vr}.{flavour}"))
}

/// Solus's kernels (clr-boot-manager's sources, which it copies to the
/// ESP): each package's com.solus-project.FLAVOUR.VER-REL in
/// /usr/lib64/kernel (or /usr/lib/kernel, the same directory), with its
/// initrd-com.solus-project.FLAVOUR.VER-REL and config-VER-REL.FLAVOUR
/// beside it, `dir` saying where; and the default-FLAVOUR links (the
/// kernel each flavour boots by default), as (link, target).
pub(crate) fn solus_kernels(
    sys: &Sys,
    running: Option<&str>,
) -> (Vec<Value>, Vec<(String, String)>) {
    let Some(dir) = ["/usr/lib64/kernel", "/usr/lib/kernel"]
        .into_iter()
        .find(|d| sys.is_dir(d))
    else {
        return (Vec::new(), Vec::new());
    };
    let files = sys.list(dir);
    let mut kernels: Vec<(String, &String)> = files
        .iter()
        .filter_map(|f| solus_kernel_version(f).map(|v| (v, f)))
        .collect();
    kernels.sort_by(|a, b| crate::sys::natural_cmp(&a.0, &b.0));
    let list = kernels
        .iter()
        .map(|(v, f)| {
            let (vmlinuz, initrd) = (
                sys.file_size(&format!("{dir}/{f}")),
                sys.file_size(&format!("{dir}/initrd-{f}")),
            );
            kernel_obj(
                sys,
                v,
                Some(dir),
                vmlinuz,
                initrd,
                sys.is_file(&format!("{dir}/config-{v}")),
                running,
            )
        })
        .collect();
    let links = files
        .iter()
        .filter(|f| f.starts_with("default-"))
        .filter_map(|f| {
            sys.readlink(&format!("{dir}/{f}"))
                .map(|t| (format!("{dir}/{f}"), t))
        })
        .collect();
    (list, links)
}

/// boot.kernels with Solus's kernels (`solus_kernels`) added, when
/// clr-boot-manager is installed: /boot is the ESP there, with no
/// vmlinuz-V of its own.
fn with_solus_kernels(
    mut kernels: Value,
    sys: &Sys,
    packages: &[Package],
    running: Option<&str>,
) -> Value {
    if !has_package(packages, CBM) {
        return kernels;
    }
    let (list, links) = solus_kernels(sys, running);
    if let Value::Obj(o) = &mut kernels {
        for (k, v) in o.iter_mut() {
            match (k.as_str(), v) {
                ("installed", Value::Arr(a)) => a.extend(list.iter().cloned()),
                ("symlinks", Value::Obj(l)) => l.extend(
                    links
                        .iter()
                        .map(|(p, t)| (p.clone(), Value::from(t.as_str()))),
                ),
                _ => {}
            }
        }
    }
    kernels
}

/// Everything in this module, for the report's "boot" section.  `esps` are
/// the mounted ESPs (device, mount point); `ostree` is boot.ostree on an
/// ostree system (`crate::ostree::json`); `transactional` is whether the
/// system has boot.transactional (`crate::transactional`); `xbootldr` is
/// whether an XBOOTLDR partition is mounted at /boot; `proxmox` is
/// `boot.proxmox_boot` (`proxmox_boot_json`), whose ESPs that aren't mounted
/// join boot.esps with `mounted_at` null; `unmounted` are other ESPs nothing mounts, read
/// elsewhere (device, where the backup's tree has it, contents: `TrueNAS`'s,
/// `crate::truenas`, at none; those `bko-holt source open` mounted under
/// `TREE_ESP_DIR`, at theirs), which join it the same way after them; `zfs_tools` is storage.zfs.tools, whose boot
/// environments boot.zfsbootmenu lists when a mounted ESP holds a
/// `ZFSBootMenu` image (`crate::zfsbootmenu`).
/// `PACKAGES_ERROR`: why the package list couldn't be read (`Unread`), and
/// PACKAGES is then only what the initramfs generator is found by.
#[allow(clippy::too_many_arguments)]
pub(crate) fn boot_json(
    sys: &Sys,
    packages: &[Package],
    packages_error: Option<&str>,
    esps: &[(String, String)],
    efi_boot: Value,
    mbr_codes: Vec<(String, String)>,
    boot_disks: Vec<String>,
    ostree: Option<Value>,
    transactional: bool,
    xbootldr: bool,
    proxmox: Option<ProxmoxBoot>,
    unmounted: &[(String, Option<String>, Value)],
    zfs_tools: &Value,
) -> Value {
    let running = sys.read_trim("/proc/sys/kernel/osrelease");
    let mut esp_list = Vec::new();
    let mut esp_files = Vec::new();
    let mut fallback_copy_of = None;
    // The machine's boot names (crate::arch): BOOTX64.EFI or BOOTAA64.EFI.
    let names = crate::arch::names_of(sys);
    let mut sd_boot = None;
    // Where sd_boot's entries were read (an unmounted ESP's: none).
    let mut sd_boot_at: Option<String> = None;
    // (device, mount point, contents, systemd-boot's files)
    let mut read: Vec<(String, Option<String>, Value, Option<Value>)> = esps
        .iter()
        .map(|(dev, mnt)| {
            (
                dev.clone(),
                Some(mnt.clone()),
                esp_inventory(sys, mnt),
                systemd_boot_json(sys, mnt),
            )
        })
        .collect();
    for e in proxmox
        .iter()
        .flat_map(|p| &p.esps)
        .filter(|e| e.mounted_at.is_none())
    {
        if let Some(dev) = &e.device {
            read.push((
                dev.clone(),
                None,
                e.contents.clone(),
                e.systemd_boot.clone(),
            ));
        }
    }
    // ZFSBootMenu's images, on the mounted ESPs.
    let mounted_esps: Vec<(String, String, Value)> = read
        .iter()
        .filter_map(|(d, m, inv, _)| m.as_ref().map(|m| (d.clone(), m.clone(), inv.clone())))
        .collect();
    read.extend(
        unmounted
            .iter()
            .map(|(dev, at, inv)| (dev.clone(), at.clone(), inv.clone(), None)),
    );
    let zbm_images = crate::zfsbootmenu::find_images(
        sys,
        &mounted_esps,
        crate::zfsbootmenu::root_is_be(&crate::zfs_be::list(zfs_tools)),
    );
    for (dev, mnt, inv, sd) in read {
        if let Some(files) = inv.get("files").and_then(Value::as_array) {
            esp_files.extend(
                files
                    .iter()
                    .filter_map(|f| f.get("path").and_then(Value::as_str))
                    .map(str::to_string),
            );
            fallback_copy_of = fallback_copy_of.or_else(|| {
                files
                    .iter()
                    .find(|f| {
                        f.get("path")
                            .and_then(Value::as_str)
                            .is_some_and(|p| p.eq_ignore_ascii_case(names.fallback))
                    })
                    .and_then(|f| f.get("same_as"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        }
        if sd_boot.is_none() {
            sd_boot_at = mnt.clone().filter(|_| sd.is_some());
            sd_boot = sd;
        }
        esp_list.push(
            Obj::new()
                .set("device", dev)
                .set("mounted_at", mnt)
                .set("contents", inv)
                .build(),
        );
    }
    // systemd-boot can also keep its entries on an XBOOTLDR at /boot; the ESP
    // may then have only its loader.conf, which `bootctl install` writes, and
    // that stays.  Not on ostree: those are ostree's own entries, which GRUB's
    // blscfg reads (boot.ostree.entries).  Nor, beside an ESP's loader.conf,
    // on a transactional system: load takes its entries to be on the ESP
    // (docs/design/aeon.md); nor from a /boot of another kind (the directory
    // under an XBOOTLDR that isn't mounted), which systemd-boot doesn't read.
    let has_entry = |sd: &Value| !sd.arr_at(&["entries"]).is_empty();
    let look_on_boot = match &sd_boot {
        None => true,
        Some(sd) => !has_entry(sd) && !transactional && xbootldr,
    };
    if look_on_boot
        && ostree.is_none()
        && let Some(on_boot) = systemd_boot_json(sys, "/boot")
    {
        match &mut sd_boot {
            None => {
                sd_boot = Some(on_boot);
                sd_boot_at = Some("/boot".to_string());
            }
            Some(sd) if has_entry(&on_boot) => {
                sd.put("entries", on_boot.arr_at(&["entries"]).to_vec());
                sd_boot_at = Some("/boot".to_string());
            }
            Some(_) => {}
        }
    }
    let current_file = efi_boot
        .get("boot_current")
        .and_then(Value::as_str)
        .and_then(|cur| {
            efi_boot
                .get("entries")
                .and_then(Value::as_array)?
                .iter()
                .find(|e| e.get("number").and_then(Value::as_str) == Some(cur))
                .and_then(|e| e.get("file").and_then(Value::as_str).map(str::to_string))
        });
    // In a source the stick opened, the firmware booted the stick: what
    // its boot left (BootCurrent, LoaderInfo, shim's MOK variables) isn't
    // the system's.  NVRAM's boot entries for the system's own ESPs are.
    let offline = sys.offline_source();
    let esp_devs: Vec<String> = esps.iter().map(|(d, _)| d.clone()).collect();
    let current_file = if offline {
        offline_boot_file(&efi_boot, &esp_devs)
    } else {
        current_file
    };
    let ev = Evidence {
        uefi: crate::efi::machine_is_uefi(sys, &efi_boot, &mbr_codes, &esp_devs),
        current_file,
        loader_info: efi_boot
            .at(&["loader_interface", "loader_info"])
            .and_then(Value::as_str)
            .filter(|_| !offline)
            .map(str::to_string),
        shim_variables: !offline
            && efi_boot
                .get("shim_variables")
                .and_then(Value::as_array)
                .is_some_and(|a| {
                    a.iter()
                        .any(|v| v.as_str().is_some_and(|s| s.starts_with("Mok")))
                }),
        mbr_codes,
        boot_disks,
        packages,
        esp_files,
        fallback_copy_of,
        zbm_images: zbm_images.iter().map(|i| i.path.clone()).collect(),
        offline,
    };
    let mut loader = detect_loader_on(&ev, names);
    if let (Some(m), Value::Obj(o)) = (mok_json(sys, packages), &mut loader) {
        o.push(("mok".into(), m));
    }
    let mut pk = Obj::new();
    for p in PACKAGES {
        if let Some(found) = find_package(packages, p) {
            pk.put(p, found.version.as_str());
        }
    }
    let is_ostree = ostree.is_some();
    let initramfs = initramfs_json_esps(sys, packages, is_ostree, esps);
    if let Some(why) = packages_error {
        sys.warn(format!("{why}: the package list isn't recorded"));
        if initramfs.get("generator").is_none_or(Value::is_null)
            && initramfs.get("update_initramfs").is_none()
        {
            sys.warn_refused("no initramfs generator's program was found, and the package list couldn't be read: bko-holt load refuses this dump; repair the package database and dump again", None);
        }
    }
    // Gentoo's: on Gentoo only, so no other system's dump changes; its
    // bls and generic_uki (boot/gentoo_bls.rs, GF5 and GF8) only where
    // there is one.
    let gentoo = (is_gentoo(sys) && !is_ostree).then(|| {
        let mut g = gentoo_json(sys, packages);
        if let Value::Obj(go) = &mut g {
            if let Some(b) = sd_boot_at
                .as_deref()
                .zip(sd_boot.as_ref())
                .and_then(|(at, sd)| gentoo_bls::bls_json(sys, at, sd))
            {
                go.push(("bls".into(), b));
            }
            if gentoo_bls::generic_uki(sys) {
                go.push(("generic_uki".into(), Value::from(true)));
            }
        }
        g
    });
    let mut o = Obj::new()
        .set("loader", loader)
        .set("efi", efi_boot)
        .set("esps", esp_list)
        .set("grub", grub_json(sys))
        .set("systemd_boot", sd_boot)
        .set(
            "kernels",
            with_solus_kernels(
                kernels_json(sys, running.as_deref()),
                sys,
                packages,
                running.as_deref(),
            ),
        )
        .set(
            "cmdline",
            sys.read("/proc/cmdline").map(|c| cmdline_json(&c)),
        )
        .set("kernel_cmdline_file", sys.read_trim("/etc/kernel/cmdline"))
        .set("initramfs", initramfs);
    // Not an empty list, nor null, which load's --reformat takes for one:
    // no list, and why.
    match packages_error {
        Some(why) => o.put("packages_error", why),
        None => o.put("packages", pk),
    }
    o.put_some("ostree", ostree);
    o.put_some("refind", refind_json(sys));
    o.put_some("store", crate::store::guix_json(sys));
    o.put_some("proxmox_boot", proxmox.map(|p| p.json));
    if !zbm_images.is_empty() {
        o.put(
            "zfsbootmenu",
            crate::zfsbootmenu::json(sys, &zbm_images, zfs_tools),
        );
    }
    // Slackware's LILO, ELILO and rc.d: on Slackware only, so no other
    // system's dump changes.
    let slackware = is_slackware(sys);
    let lilo = slackware.then(|| lilo_json(sys)).flatten();
    warn_other_mbr(sys, &ev, lilo.is_some());
    if slackware {
        o.put_some("lilo", lilo);
        o.put_some("elilo", elilo_json(sys, esps));
        o.put_some("slackware", slackware_json(sys, packages));
    }
    o.put_some("gentoo", gentoo);
    o.build()
}

/// boot.gentoo, on Gentoo only (docs/design/gentoo-finish.md, GF1 and D4):
/// `chost`, the CHOST most of Portage's installed packages were built for
/// (their /var/db/pkg CHOST files; null with none), whose musl (`-linux-musl...`) load
/// notes as untested; and `split_usr`, whether /bin is a directory rather
/// than a link into /usr (merged-usr, the 23.0 profiles'), which load
/// refuses.
pub(crate) fn gentoo_json(sys: &Sys, packages: &[Package]) -> Value {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for p in packages.iter().filter(|p| !p.arch.is_empty()) {
        match counts.iter_mut().find(|(a, _)| *a == p.arch) {
            Some((_, n)) => *n += 1,
            None => counts.push((&p.arch, 1)),
        }
    }
    // The most packages' CHOST; of two as many, the first seen.
    let chost = counts
        .iter()
        .fold(None::<(&str, usize)>, |best, &(a, n)| match best {
            Some((_, m)) if m >= n => best,
            _ => Some((a, n)),
        })
        .map(|(a, _)| a);
    let split_usr = match sys.readlink("/bin") {
        Some(t) => !t.trim_start_matches('/').starts_with("usr/"),
        None => sys.is_dir("/bin"),
    };
    Obj::new()
        .set("chost", chost)
        .set("split_usr", split_usr)
        .build()
}

/// `AnduinOS`'s Machine Owner Key: anduinos-secureboot-toolkit makes it at
/// install and signs `AnduinOS`'s GRUB with it (MOK.priv beside it stays
/// root's alone).
pub(crate) const ANDUINOS_MOK: &str = "/var/lib/shim-signed/mok/MOK.der";

/// boot.loader.mok: on `AnduinOS`'s own GRUB (anduinos-grub installed and
/// its MOK certificate there), the certificate and its SHA-256 fingerprint
/// (of the DER file, as `openssl x509 -fingerprint -sha256` prints it), so
/// a restore can say which key the firmware must hold.  None otherwise.
pub(crate) fn mok_json(sys: &Sys, packages: &[Package]) -> Option<Value> {
    if !has_package(packages, "anduinos-grub") {
        return None;
    }
    let der = sys.read_bytes(ANDUINOS_MOK)?;
    Some(
        Obj::new()
            .set("cert", ANDUINOS_MOK)
            .set("sha256", crate::bytes::sha256_hex(&der))
            .build(),
    )
}

/// rEFInd's kernel options file, which it reads beside the kernels it
/// finds (/boot here): each line a quoted title and the quoted options.
pub(crate) const REFIND_LINUX_CONF: &str = "/boot/refind_linux.conf";

/// boot.refind: `refind_linux.conf`'s path and its lines, each {title,
/// options}; None when there is no such file.
pub(crate) fn refind_json(sys: &Sys) -> Option<Value> {
    let text = sys.read(REFIND_LINUX_CONF)?;
    let lines: Vec<Value> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut w = shell_words(l).into_iter();
            let title = w.next().unwrap_or_default();
            let options = w.collect::<Vec<_>>().join(" ");
            Obj::new()
                .set("title", title)
                .set("options", options)
                .build()
        })
        .collect();
    Some(
        Obj::new()
            .set(
                "linux_conf",
                Obj::new()
                    .set("path", REFIND_LINUX_CONF)
                    .set("lines", lines),
            )
            .build(),
    )
}

// --- Slackware: LILO, ELILO, mkinitrd, rc.d (boot/slackware.rs) -------------------

mod mkinitrd_rh;
mod slackware;
mod ugrd;
pub(crate) use mkinitrd_rh::*;
pub(crate) use slackware::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    #[test]
    fn shell_word_splitting() {
        assert_eq!(
            shell_words("a 'b c' \"d \\\" e\" f\\ g"),
            vec!["a", "b c", "d \" e", "f g"]
        );
        assert_eq!(shell_words("'it'\\''s' x"), vec!["it's", "x"]);
        assert_eq!(shell_words("x # comment"), vec!["x"]);
        assert_eq!(shell_words("a#b"), vec!["a#b"]);
        assert_eq!(shell_words("''"), vec![""]);
        assert!(shell_words("   ").is_empty());
        assert_eq!(shell_words("'unterminated"), vec!["unterminated"]);
        assert_eq!(shell_words("trailing\\"), vec!["trailing"]);
    }

    #[test]
    fn default_grub() {
        let a = parse_shell_assignments(
            "# If you change this file...\nGRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=`lsb_release -i -s 2> /dev/null || echo Debian`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet\"\nGRUB_CMDLINE_LINUX=\"\"\n#GRUB_DISABLE_OS_PROBER=false\nexport GRUB_ENABLE_CRYPTODISK=y\nGRUB_TIMEOUT=1\nnot an assignment\n=x\n",
        );
        let get = |k: &str| a.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
        assert_eq!(get("GRUB_DEFAULT"), Some("0"));
        assert_eq!(get("GRUB_TIMEOUT"), Some("1"));
        assert_eq!(
            get("GRUB_DISTRIBUTOR"),
            Some("`lsb_release -i -s 2> /dev/null || echo Debian`")
        );
        assert_eq!(get("GRUB_CMDLINE_LINUX_DEFAULT"), Some("quiet"));
        assert_eq!(get("GRUB_CMDLINE_LINUX"), Some(""));
        assert_eq!(get("GRUB_ENABLE_CRYPTODISK"), Some("y"));
        assert_eq!(get("GRUB_DISABLE_OS_PROBER"), None);
        assert_eq!(a.iter().filter(|(k, _)| k == "GRUB_TIMEOUT").count(), 1);
    }

    /// Shaped like Chopin's real /boot/grub/grub.cfg (Debian 13, UEFI, ext4).
    const GRUB_CFG: &str = "#
# DO NOT EDIT THIS FILE
#
if [ -s $prefix/grubenv ]; then
  set have_grubenv=true
  load_env
fi
function load_video {
  if [ x$feature_all_video_module = xy ]; then
    insmod all_video
  else
    insmod efi_gop
  fi
}
insmod part_gpt
insmod ext2
search --no-floppy --fs-uuid --set=root f2438bf3-6107-49a3-a57c-ba1bee4aebcb
menuentry 'Debian GNU/Linux' --class debian --class gnu-linux --class gnu --class os $menuentry_id_option 'gnulinux-simple-f2438bf3' {
\tload_video
\tinsmod gzio
\tif [ x$grub_platform = xxen ]; then insmod xzio; insmod lzopio; fi
\tinsmod part_gpt
\tinsmod ext2
\tsearch --no-floppy --fs-uuid --set=root f2438bf3-6107-49a3-a57c-ba1bee4aebcb
\techo\t'Loading Linux 6.12.115+deb13.1-amd64 ...'
\tlinux\t/boot/vmlinuz-6.12.115+deb13.1-amd64 root=UUID=f2438bf3-6107-49a3-a57c-ba1bee4aebcb ro  quiet
\techo\t'Loading initial ramdisk ...'
\tinitrd\t/boot/initrd.img-6.12.115+deb13.1-amd64
}
submenu 'Advanced options for Debian GNU/Linux' $menuentry_id_option 'gnulinux-advanced-f2438bf3' {
\tmenuentry 'Debian GNU/Linux, with Linux 6.12.115+deb13.1-amd64' --class debian $menuentry_id_option 'x' {
\t\tlinux\t/boot/vmlinuz-6.12.115+deb13.1-amd64 root=UUID=f2438bf3 ro quiet
\t}
\tmenuentry 'Debian GNU/Linux, with Linux 6.12.115+deb13.1-amd64 (recovery mode)' --class debian $menuentry_id_option 'y' {
\t\tlinux\t/boot/vmlinuz-6.12.115+deb13.1-amd64 root=UUID=f2438bf3 ro single dis_ucode_ldr
\t}
}
menuentry 'UEFI Firmware Settings' $menuentry_id_option 'uefi-firmware' {
\tfwsetup
}
search --fs-uuid --set=boot --hint hd0,gpt2 1111-2222
";

    #[test]
    fn grub_cfg_parse() {
        let g = parse_grub_cfg(GRUB_CFG);
        assert_eq!(
            g.entries,
            vec![
                "Debian GNU/Linux",
                "Advanced options for Debian GNU/Linux>Debian GNU/Linux, with Linux 6.12.115+deb13.1-amd64",
                "Advanced options for Debian GNU/Linux>Debian GNU/Linux, with Linux 6.12.115+deb13.1-amd64 (recovery mode)",
                "UEFI Firmware Settings"
            ]
        );
        assert_eq!(
            g.search_uuids,
            vec!["f2438bf3-6107-49a3-a57c-ba1bee4aebcb", "1111-2222"]
        );
        // Only commands at the start of a line count: "if ...; then insmod xzio" is skipped.
        assert_eq!(
            g.modules,
            vec!["all_video", "efi_gop", "part_gpt", "ext2", "gzio"]
        );
        assert_eq!(
            g.default_linux.as_deref(),
            Some(
                "/boot/vmlinuz-6.12.115+deb13.1-amd64 root=UUID=f2438bf3-6107-49a3-a57c-ba1bee4aebcb ro quiet"
            )
        );
        assert_eq!(
            g.default_initrd.as_deref(),
            Some("/boot/initrd.img-6.12.115+deb13.1-amd64")
        );
        assert_eq!(g.lang, None);
        assert_eq!(
            parse_grub_cfg("set locale_dir=$prefix/locale\nset lang=en_US\ninsmod gettext\n")
                .lang
                .as_deref(),
            Some("en_US")
        );
    }

    #[test]
    fn grub_stub_and_env() {
        let g = parse_grub_cfg(
            "search.fs_uuid f2438bf3-6107-49a3-a57c-ba1bee4aebcb root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n",
        );
        assert_eq!(g.search_uuids, vec!["f2438bf3-6107-49a3-a57c-ba1bee4aebcb"]);
        assert_eq!(g.prefix.as_deref(), Some("($root)/boot/grub"));
        assert_eq!(g.configfile.as_deref(), Some("$prefix/grub.cfg"));
        let env = parse_grubenv(
            "# GRUB Environment Block\n# WARNING: Do not edit\nsaved_entry=gnulinux-x\nrecordfail=1\n##########",
        );
        assert_eq!(
            env,
            vec![
                ("saved_entry".into(), "gnulinux-x".into()),
                ("recordfail".into(), "1".into())
            ]
        );
    }

    #[test]
    fn cmdline() {
        let c = cmdline_json(
            "BOOT_IMAGE=/boot/vmlinuz-6.12 root=UUID=abc ro quiet rootflags=subvol=@rootfs resume=UUID=def\n",
        );
        assert_eq!(
            c.at(&["storage", "root"]).and_then(Value::as_str),
            Some("UUID=abc")
        );
        assert_eq!(
            c.at(&["storage", "rootflags"]).and_then(Value::as_str),
            Some("subvol=@rootfs")
        );
        assert_eq!(c.at(&["storage", "ro"]).and_then(Value::as_str), Some(""));
        assert!(c.at(&["storage", "quiet"]).is_none());
        assert_eq!(
            c.get("words").and_then(Value::as_array).map(Vec::len),
            Some(6)
        );
        let z = cmdline_json("root=ZFS=rpool/ROOT/debian boot=zfs");
        assert_eq!(
            z.at(&["storage", "root"]).and_then(Value::as_str),
            Some("ZFS=rpool/ROOT/debian")
        );
    }

    /// /proc/cmdline ends in a newline; no word, picked value or raw keeps it.
    #[test]
    fn cmdline_trailing_newline() {
        for end in ["\n", "\r\n"] {
            let c = cmdline_json(&format!(
                "BOOT_IMAGE=/vmlinuz-linux root=UUID=abc rw resume=UUID=def resume_offset=1625636{end}"
            ));
            let words: Vec<&str> = c
                .get("words")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(words.last(), Some(&"resume_offset=1625636"), "{end:?}");
            assert!(words.iter().all(|w| !w.contains(['\n', '\r'])), "{end:?}");
            assert_eq!(
                c.at(&["storage", "resume_offset"]).and_then(Value::as_str),
                Some("1625636"),
                "{end:?}"
            );
            assert_eq!(
                c.get("raw").and_then(Value::as_str),
                Some("BOOT_IMAGE=/vmlinuz-linux root=UUID=abc rw resume=UUID=def resume_offset=1625636"),
                "{end:?}"
            );
        }
        // A bare word last: its storage value is "" (not "\n").
        let c = cmdline_json("root=/dev/vda2 ro\n");
        assert_eq!(c.at(&["storage", "ro"]).and_then(Value::as_str), Some(""));
    }

    fn pk(names: &[&str]) -> Vec<Package> {
        names
            .iter()
            .map(|n| Package::new(*n, "1", "amd64"))
            .collect()
    }

    #[test]
    fn loader_uefi_shim_grub() {
        let p = pk(&["grub-efi-amd64-signed", "shim-signed"]);
        let v = detect_loader(&Evidence {
            uefi: true,
            current_file: Some("\\EFI\\DEBIAN\\SHIMX64.EFI".into()),
            loader_info: Some("GRUB 2.12-9+deb13u2".into()),
            shim_variables: true,
            mbr_codes: vec![],
            boot_disks: vec![],
            packages: &p,
            esp_files: vec![],
            fallback_copy_of: None,
            zbm_images: vec![],
            offline: false,
        });
        assert_eq!(v.get("name").and_then(Value::as_str), Some("grub"));
        assert_eq!(v.get("via_shim"), Some(&Value::Bool(true)));
        assert_eq!(
            v.get("package").and_then(Value::as_str),
            Some("grub-efi-amd64-signed")
        );
        assert_eq!(
            v.get("evidence").and_then(Value::as_array).map(Vec::len),
            Some(4)
        );
    }

    #[test]
    fn offline_loader_past_a_shared_esps_other_entries() {
        // autorewritten
        // NVRAM's first entry for the system's ESP is Windows Boot
        // Manager's: passed over for the system's own.
        let nv = crate::json::parse(
            r#"{"entries": [
                {"in_boot_order": 0, "partition": {"device": "nvme0n1p1"},
                 "file": "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"},
                {"in_boot_order": 1, "partition": {"device": "sdz1"},
                 "file": "\\EFI\\stick\\BOOTX64.EFI"},
                {"in_boot_order": 2, "partition": {"device": "nvme0n1p1"},
                 "file": "\\EFI\\ubuntu\\shimx64.efi"}]}"#,
        )
        .unwrap();
        assert_eq!(
            offline_boot_file(&nv, &["nvme0n1p1".into()]).as_deref(),
            Some("\\EFI\\ubuntu\\shimx64.efi")
        );
        let packages = pk(&["grub-efi-amd64-signed", "shim-signed"]);
        let grub_via_shim = |offline: bool, current_file: Option<&str>, esp_files: &[&str]| {
            let v = detect_loader(&Evidence {
                uefi: true,
                current_file: current_file.map(str::to_string),
                loader_info: None,
                shim_variables: false,
                mbr_codes: vec![],
                boot_disks: vec![],
                packages: &packages,
                esp_files: esp_files.iter().map(ToString::to_string).collect(),
                fallback_copy_of: None,
                zbm_images: vec![],
                offline,
            });
            assert_eq!(v.get_str("name"), Some("grub"), "{esp_files:?}");
            v.get_bool("via_shim")
        };
        // An entry that names nothing known (the fallback path, not a copy
        // of shim): shim beside grubx64.efi on the ESP still tells.
        let fallback = Some("\\EFI\\BOOT\\BOOTX64.EFI");
        let ubuntu = [
            "EFI/BOOT/BOOTX64.EFI",
            "EFI/ubuntu/grubx64.efi",
            "EFI/ubuntu/shimx64.efi",
        ];
        assert_eq!(grub_via_shim(true, fallback, &ubuntu), Some(true));
        // The running system: as before (its MOK variables tell).
        assert_eq!(grub_via_shim(false, fallback, &ubuntu), Some(false));
        // SUSE's shim.efi beside grubx64.efi (leap16), with no entry.
        let suse = [
            "EFI/opensuse/grub.efi",
            "EFI/opensuse/grubx64.efi",
            "EFI/opensuse/shim.efi",
        ];
        assert_eq!(grub_via_shim(true, None, &suse), Some(true));
        assert_eq!(grub_via_shim(true, None, &suse[..2]), Some(false));
    }

    /// openSUSE's sdbootutil: shim in EFI/systemd, which loads systemd-boot.
    /// In a source the stick opened no LoaderInfo says so.
    #[test]
    fn loader_shim_in_systemd_boots_directory() {
        let packages = pk(&["shim", "systemd-boot"]);
        for offline in [true, false] {
            let v = detect_loader(&Evidence {
                uefi: true,
                current_file: Some("\\EFI\\systemd\\shim.efi".into()),
                loader_info: None,
                shim_variables: false,
                mbr_codes: vec![],
                boot_disks: vec![],
                packages: &packages,
                esp_files: vec!["EFI/systemd/grub.efi".into(), "EFI/systemd/shim.efi".into()],
                fallback_copy_of: None,
                zbm_images: vec![],
                offline,
            });
            assert_eq!(v.get_str("name"), Some("systemd-boot"), "{offline}");
            assert_eq!(v.get_bool("via_shim"), Some(true), "{offline}");
            let evidence = v.get("evidence").unwrap().compact();
            let why = "shim in systemd-boot's own directory, which loads systemd-boot";
            assert!(evidence.contains(why), "{evidence}");
        }
    }

    /// An ESP at /efi with loader.conf alone and the entries on an XBOOTLDR
    /// /boot: those are taken, with the ESP's loader.conf.  Not where the
    /// ESP has an entry, no XBOOTLDR is mounted at /boot, or the system is
    /// transactional or an ostree one.
    #[test]
    fn systemd_boot_entries_on_an_xbootldr() {
        let t = Tree::new("boot-xbootldr");
        t.file("/efi/loader/loader.conf", "timeout 3\n")
            .file("/boot/loader/loader.conf", "timeout 9\n")
            .file("/boot/loader/entries/b.conf", "linux /t/6.2/linux\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let esps = [("vda1".to_string(), "/efi".to_string())];
        let read = |xbootldr: bool, transactional: bool, ostree: bool| {
            let b = boot_json(
                &s,
                &[],
                None,
                &esps,
                Value::Null,
                vec![],
                vec![],
                ostree.then(|| Obj::new().build()),
                transactional,
                xbootldr,
                None,
                &[],
                &Value::Null,
            );
            let sd = b.get("systemd_boot").unwrap();
            let files = sd.arr_at(&["entries"]).iter();
            (
                sd.str_at(&["loader_conf", "timeout"]).map(str::to_string),
                files
                    .filter_map(|e| Some(e.get_str("file")?.to_string()))
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        };
        let said = |timeout: &str, files: &str| (Some(timeout.to_string()), files.to_string());
        assert_eq!(read(true, false, false), said("3", "b.conf"));
        assert_eq!(read(true, true, false), said("3", ""));
        assert_eq!(read(true, false, true), said("3", ""));
        assert_eq!(read(false, false, false), said("3", ""));
        t.file("/efi/loader/entries/e.conf", "linux /t/6.1/linux\n");
        assert_eq!(read(true, false, false), said("3", "e.conf"));
        // No entry anywhere: the ESP's loader.conf still.
        for entry in ["/efi/loader/entries/e.conf", "/boot/loader/entries/b.conf"] {
            std::fs::remove_file(t.p(entry)).unwrap();
        }
        assert_eq!(read(true, false, false), said("3", ""));
    }

    #[test]
    fn loader_other_cases() {
        let none: Vec<Package> = vec![];
        let base = |uefi: bool| Evidence {
            uefi,
            current_file: None,
            loader_info: None,
            shim_variables: false,
            mbr_codes: vec![],
            boot_disks: vec![],
            packages: &none,
            esp_files: vec![],
            fallback_copy_of: None,
            zbm_images: vec![],
            offline: false,
        };
        // systemd-boot by its path, then by LoaderInfo.
        let mut e = base(true);
        e.current_file = Some("\\EFI\\systemd\\systemd-bootx64.efi".into());
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("systemd-boot")
        );
        let mut e = base(true);
        e.loader_info = Some("systemd-boot 257.8-1~deb13u2".into());
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("systemd-boot")
        );
        // The removable path alone says nothing; the ESP's files decide.
        let mut e = base(true);
        e.current_file = Some("\\EFI\\BOOT\\BOOTX64.EFI".into());
        e.esp_files = vec!["EFI/debian/grubx64.efi".into()];
        let v = detect_loader(&e);
        assert_eq!(v.get("name").and_then(Value::as_str), Some("grub"));
        assert!(v.get("evidence").unwrap().compact().contains("fallback"));
        assert_eq!(v.get("via_shim"), Some(&Value::Bool(false)));
        // Limine booted at the fallback path (no NVRAM entry): LoaderInfo
        // names it, and so do the ESP's files without it (cachyos-zfs).
        let mut e = base(true);
        e.current_file = Some("\\EFI\\BOOT\\BOOTX64.EFI".into());
        e.loader_info = Some("Limine 12.9.6".into());
        e.esp_files = vec![
            "EFI/BOOT/BOOTX64.EFI".into(),
            "EFI/limine/limine_x64.efi".into(),
        ];
        let p = pk(&["limine"]);
        e.packages = &p;
        let v = detect_loader(&e);
        assert_eq!(v.get("name").and_then(Value::as_str), Some("limine"));
        assert_eq!(v.get("package").and_then(Value::as_str), Some("limine"));
        assert!(
            v.get("evidence")
                .unwrap()
                .compact()
                .contains("Limine 12.9.6")
        );
        e.loader_info = None;
        let v = detect_loader(&e);
        assert_eq!(v.get("name").and_then(Value::as_str), Some("limine"));
        assert!(
            v.get("evidence")
                .unwrap()
                .compact()
                .contains("an ESP holds Limine's")
        );
        // Through its own NVRAM entry, the path decides.
        let mut e = base(true);
        e.current_file = Some("\\EFI\\limine\\limine_x64.efi".into());
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("limine")
        );
        // KaOS's entry ("KaOS with Limine Bootloader") names
        // \limine\BOOTX64.EFI, at the ESP's top, not under EFI/
        // (docs/design/kaos.md).
        let mut e = base(true);
        e.current_file = Some("\\limine\\BOOTX64.EFI".into());
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("limine")
        );
        let mut e = base(true);
        e.current_file = Some("\\EFI\\refind\\refind_x64.efi".into());
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("refind")
        );
        // rEFInd through shim (refind-install --shim: shim in EFI/refind,
        // rEFInd as grubx64.efi beside it), with GRUB's signed package
        // installed too: rEFInd, via shim, not GRUB (RustAudit1 H4-01).
        let mut e = base(true);
        e.current_file = Some("\\EFI\\refind\\shimx64.efi".into());
        e.esp_files = vec![
            "EFI/refind/shimx64.efi".into(),
            "EFI/refind/grubx64.efi".into(),
            "EFI/refind/refind.conf".into(),
        ];
        let p = pk(&["refind", "shim-signed", "grub-efi-amd64-signed"]);
        e.packages = &p;
        let v = detect_loader(&e);
        assert_eq!(v.get("name").and_then(Value::as_str), Some("refind"));
        assert_eq!(v.get("via_shim"), Some(&Value::Bool(true)));
        assert_eq!(v.get("package").and_then(Value::as_str), Some("refind"));
        assert_eq!(
            v.get("shim_package").and_then(Value::as_str),
            Some("shim-signed")
        );
        assert!(
            v.get("evidence")
                .unwrap()
                .compact()
                .contains("shim in refind's own directory")
        );
        // Limine's the same; shim anywhere else still loads GRUB.
        e.current_file = Some("\\EFI\\limine\\shimx64.efi".into());
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("limine")
        );
        e.current_file = Some("\\EFI\\ubuntu\\shimx64.efi".into());
        let v = detect_loader(&e);
        assert_eq!(v.get("name").and_then(Value::as_str), Some("grub"));
        assert!(
            !v.get("evidence")
                .unwrap()
                .compact()
                .contains("own directory")
        );
        // BIOS: the MBR decides.
        let mut e = base(false);
        e.mbr_codes = vec![
            ("vda".into(), "grub2".into()),
            ("vdb".into(), "none".into()),
        ];
        let p = pk(&["grub-pc"]);
        e.packages = &p;
        let v = detect_loader(&e);
        assert_eq!(v.get("name").and_then(Value::as_str), Some("grub"));
        assert_eq!(v.get("firmware").and_then(Value::as_str), Some("bios"));
        assert_eq!(v.get("package").and_then(Value::as_str), Some("grub-pc"));
        let mut e = base(false);
        e.mbr_codes = vec![("sda".into(), "syslinux".into())];
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("syslinux")
        );
        let mut e = base(false);
        e.mbr_codes = vec![("sda".into(), "grub-legacy".into())];
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("grub-legacy")
        );
        // Nothing at all but a package.
        let mut e = base(false);
        let p = pk(&["grub-pc"]);
        e.packages = &p;
        let v = detect_loader(&e);
        assert_eq!(v.get("name").and_then(Value::as_str), Some("grub"));
        assert!(
            v.get("evidence")
                .unwrap()
                .compact()
                .contains("only evidence")
        );
        assert_eq!(
            detect_loader(&base(false))
                .get("name")
                .and_then(Value::as_str),
            Some("unknown")
        );
    }

    /// `PikaOS`'s rEFInd booted at the fallback path: the ESP's files name it,
    /// in EFI/refind or only beside EFI/BOOT/bootx64.efi.
    #[test]
    fn refind_from_the_esp() {
        let p = pk(&["refind"]);
        let e = |files: &[&str]| Evidence {
            uefi: true,
            current_file: Some("\\EFI\\BOOT\\BOOTX64.EFI".into()),
            loader_info: None,
            shim_variables: false,
            mbr_codes: vec![],
            boot_disks: vec![],
            packages: &p,
            esp_files: files.iter().map(ToString::to_string).collect(),
            fallback_copy_of: None,
            zbm_images: vec![],
            offline: false,
        };
        let v = detect_loader(&e(&[
            "EFI/BOOT/bootx64.efi",
            "EFI/refind/refind_x64.efi",
            "EFI/refind/drivers_x64/ext4_x64.efi",
        ]));
        assert_eq!(v.get("name").and_then(Value::as_str), Some("refind"));
        assert_eq!(v.get("package").and_then(Value::as_str), Some("refind"));
        assert!(
            v.get("evidence")
                .unwrap()
                .compact()
                .contains("an ESP holds rEFInd's"),
            "{}",
            v.compact()
        );
        assert_eq!(
            detect_loader(&e(&["EFI/BOOT/bootx64.efi", "EFI/BOOT/refind.conf"]))
                .get("name")
                .and_then(Value::as_str),
            Some("refind")
        );
        assert_eq!(
            detect_loader(&e(&["EFI/BOOT/bootx64.efi"]))
                .get("name")
                .and_then(Value::as_str),
            Some("unknown")
        );
    }

    /// booster's images and configuration (PikaOS): booster.img-K is K's
    /// initramfs, its .dpkg-bak and .bak copies are set aside; booster wins
    /// over initramfs-tools; booster.yaml's keys, null when absent; and
    /// `refind_linux.conf`'s lines.
    #[test]
    fn booster_and_refind_linux_conf() {
        let t = Tree::new("boot-booster");
        let k = "7.3.3-pikaos";
        t.file(&format!("/boot/vmlinuz-{k}"), "kk")
            .file(&format!("/boot/booster.img-{k}"), "iii")
            .file(&format!("/boot/booster.img-{k}.dpkg-bak"), "o")
            .file(&format!("/boot/booster.img-{k}.bak"), "o")
            .dir(&format!("/lib/modules/{k}/kernel"));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let v = kernels_json(&s, Some(k));
        let inst = v.get("installed").and_then(Value::as_array).unwrap();
        assert_eq!(inst.len(), 1, "{}", v.compact());
        assert_eq!(inst[0].get("initrd_bytes").and_then(Value::as_u64), Some(3));
        assert_eq!(
            v.get("old_copies").unwrap().compact(),
            format!(r#"["booster.img-{k}.bak","booster.img-{k}.dpkg-bak"]"#)
        );
        let p = pk(&["booster", "initramfs-tools", "dracut"]);
        let i = initramfs_json(&s, &p, false);
        assert_eq!(i.get("generator").and_then(Value::as_str), Some("booster"));
        assert_eq!(
            i.get("booster").unwrap().compact(),
            r#"{"conf":null,"universal":null,"enable_lvm":null,"modules":null,"modules_force_load":null,"compression":null}"#
        );
        t.file("/etc/booster.yaml", "universal: true  # all modules\nenable_lvm: false\nmodules: 'usbhid,hid_generic'\nnetwork:\n  dhcp: on\n- stray\ncompression: \"zstd\"\n");
        let i = initramfs_json(&s, &p, false);
        assert_eq!(
            i.get("booster").unwrap().compact(),
            r#"{"conf":"/etc/booster.yaml","universal":true,"enable_lvm":false,"modules":"usbhid,hid_generic","modules_force_load":null,"compression":"zstd"}"#
        );
        // Without booster, no booster object.
        let i = initramfs_json(&s, &pk(&["initramfs-tools"]), false);
        assert_eq!(
            i.get("generator").and_then(Value::as_str),
            Some("initramfs-tools")
        );
        assert!(i.get("booster").is_none());
        assert!(refind_json(&s).is_none());
        t.file("/boot/refind_linux.conf", "# rEFInd\n\"Boot with standard options\"  \"rd.luks.name=1111aaaa-2222-4333-8444-555566667777=crypt_root rd.luks.options=discard nowatchdog root=UUID=a0a1 quiet splash ---\"\n\n\"Boot with logging\" \"root=UUID=a0a1 ---\"\n");
        assert_eq!(
            refind_json(&s).unwrap().compact(),
            r#"{"linux_conf":{"path":"/boot/refind_linux.conf","lines":[{"title":"Boot with standard options","options":"rd.luks.name=1111aaaa-2222-4333-8444-555566667777=crypt_root rd.luks.options=discard nowatchdog root=UUID=a0a1 quiet splash ---"},{"title":"Boot with logging","options":"root=UUID=a0a1 ---"}]}}"#
        );
    }

    #[test]
    fn kernel_record_keys() {
        let t = Tree::new("kobj");
        t.dir("/usr/lib/modules/6.12");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let keys = |v: &Value| match v {
            Value::Obj(o) => o.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let boot = kernel_obj(&s, "6.12", None, Some(9), None, true, Some("6.12"));
        assert_eq!(
            keys(&boot),
            [
                "version",
                "vmlinuz_bytes",
                "initrd_bytes",
                "config",
                "running",
                "modules_installed"
            ]
        );
        assert_eq!(boot.get("initrd_bytes"), Some(&Value::Null));
        assert_eq!(boot.get("running"), Some(&Value::Bool(true)));
        assert_eq!(boot.get("modules_installed"), Some(&Value::Bool(true)));
        let ostree = kernel_obj(
            &s,
            "6.13",
            Some("/boot/ostree/x"),
            None,
            Some(3),
            false,
            Some("6.12"),
        );
        assert_eq!(
            keys(&ostree),
            [
                "version",
                "dir",
                "vmlinuz_bytes",
                "initrd_bytes",
                "config",
                "running",
                "modules_installed"
            ]
        );
        assert_eq!(ostree.get("running"), Some(&Value::Bool(false)));
        assert_eq!(ostree.get("modules_installed"), Some(&Value::Bool(false)));
    }

    #[test]
    fn byte_copies() {
        let t = Tree::new("bytecopy");
        t.file("/esp/a.efi", "same")
            .file("/esp/b.efi", "diff")
            .file("/esp/c.efi", "same")
            .file("/esp/d.efi", "same")
            .file("/esp/big.efi", "same!");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        // Same size first: d.efi's bytes match but its (claimed) size
        // doesn't, so it is never compared; then the first match wins.
        let c = [
            ("d.efi", 5),
            ("gone.efi", 4),
            ("b.efi", 4),
            ("c.efi", 4),
            ("a.efi", 4),
        ];
        assert_eq!(byte_copy_of(&s, "/esp/a.efi", 4, c, "/esp"), Some("c.efi"));
        assert_eq!(
            byte_copy_of(&s, "/esp/a.efi", 4, [("d.efi", 5), ("b.efi", 4)], "/esp"),
            None
        );
        assert_eq!(
            byte_copy_of(
                &s,
                "/esp/big.efi",
                5,
                [("/esp/a.efi", 5), ("/esp/big.efi", 5)],
                ""
            ),
            Some("/esp/big.efi")
        );
        assert_eq!(
            byte_copy_of(&s, "/esp/gone.efi", 4, [("a.efi", 4)], "/esp"),
            None
        );
        assert!(s.warnings().is_empty());
    }

    #[test]
    fn esp_and_systemd_boot() {
        let t = Tree::new("esp");
        let shim = vec![7u8; 1000];
        t.file("/boot/efi/EFI/debian/shimx64.efi", &shim)
            .file("/boot/efi/EFI/debian/grubx64.efi", vec![8u8; 1000])
            .file("/boot/efi/EFI/debian/grub.cfg", "search.fs_uuid f2438bf3 root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n")
            .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
            .file("/boot/efi/loader/loader.conf", "#timeout 3\ntimeout 5\ndefault debian-*\n")
            .file("/boot/efi/loader/entries/debian-6.12.conf", "title Debian\nversion 6.12\nlinux /vmlinuz\ninitrd /initrd\noptions root=UUID=x ro\n")
            .file("/boot/efi/loader/entries/readme.txt", "x")
            .file("/boot/efi/System Volume Information/x", "y");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let inv = esp_inventory(&s, "/boot/efi");
        let files = inv.get("files").unwrap().as_array().unwrap();
        let paths: Vec<&str> = files
            .iter()
            .filter_map(|f| f.get("path").and_then(Value::as_str))
            .collect();
        assert_eq!(
            paths,
            vec![
                "EFI/BOOT/BOOTX64.EFI",
                "EFI/debian/grub.cfg",
                "EFI/debian/grubx64.efi",
                "EFI/debian/shimx64.efi",
                "loader/entries/debian-6.12.conf",
                "loader/entries/readme.txt",
                "loader/loader.conf"
            ]
        );
        assert_eq!(
            files[0].get("same_as").and_then(Value::as_str),
            Some("EFI/debian/shimx64.efi")
        );
        assert!(files[2].get("same_as").is_none());
        assert_eq!(
            inv.at(&["debian_grub_stub", "search_uuids", "0"])
                .and_then(Value::as_str),
            Some("f2438bf3")
        );
        let sd = systemd_boot_json(&s, "/boot/efi").unwrap();
        assert_eq!(
            sd.at(&["loader_conf", "timeout"]).and_then(Value::as_str),
            Some("5")
        );
        assert_eq!(
            sd.at(&["entries", "0", "file"]).and_then(Value::as_str),
            Some("debian-6.12.conf")
        );
        assert_eq!(
            sd.at(&["entries", "0", "options"]).and_then(Value::as_str),
            Some("root=UUID=x ro")
        );
        assert_eq!(
            sd.get("entries").and_then(Value::as_array).map(Vec::len),
            Some(1)
        );
        assert!(systemd_boot_json(&s, "/nowhere").is_none());
        // RustAudit1 H4-03: an entry's repeated initrd lines are all in
        // initrds (initrd stays the last one's), its repeated options lines
        // one line joined with spaces; any other repeated key keeps its
        // first place and its last value.
        t.file("/boot/efi/loader/entries/arch.conf", "title Arch\nlinux /vmlinuz-linux\ninitrd /intel-ucode.img\ninitrd  /initramfs-linux.img \noptions root=x\noptions\noptions  rw quiet\ntitle Arch Linux\n");
        let sd = systemd_boot_json(&s, "/boot/efi").unwrap();
        let arch = sd.at(&["entries", "0"]).unwrap();
        assert_eq!(arch.get("file").and_then(Value::as_str), Some("arch.conf"));
        assert_eq!(
            arch.get("title").and_then(Value::as_str),
            Some("Arch Linux")
        );
        assert_eq!(
            arch.get("initrd").and_then(Value::as_str),
            Some("/initramfs-linux.img")
        );
        assert_eq!(
            arch.get("initrds"),
            Some(&Value::from(vec![
                "/intel-ucode.img",
                "/initramfs-linux.img"
            ]))
        );
        assert_eq!(
            arch.get("options").and_then(Value::as_str),
            Some("root=x rw quiet")
        );
        let Value::Obj(keys) = arch else {
            panic!("entry not an object")
        };
        assert_eq!(
            keys.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            vec!["file", "title", "linux", "initrd", "initrds", "options"]
        );
        // One initrd line: no initrds; debian's entry is as it was.
        let debian = sd.at(&["entries", "1"]).unwrap();
        assert_eq!(
            debian.get("initrd").and_then(Value::as_str),
            Some("/initrd")
        );
        assert!(debian.get("initrds").is_none());
        assert_eq!(
            debian.get("options").and_then(Value::as_str),
            Some("root=UUID=x ro")
        );
        // loader.conf isn't an entry: its keys are only ever the last line's.
        t.file(
            "/boot/efi/loader/loader.conf",
            "options a\noptions b\ninitrd c\ninitrd d\n",
        );
        let sd = systemd_boot_json(&s, "/boot/efi").unwrap();
        let lc = sd.get("loader_conf").unwrap();
        assert_eq!(
            (
                lc.get_str("options"),
                lc.get_str("initrd"),
                lc.get("initrds")
            ),
            (Some("b"), Some("d"), None)
        );
        t.file(
            "/boot/efi/loader/loader.conf",
            "#timeout 3\ntimeout 5\ndefault debian-*\n",
        );
        std::fs::remove_file(t.p("/boot/efi/loader/entries/arch.conf")).unwrap();
        // The kernel and initrd an entry names in another directory
        // (sdbootutil's, on Aeon), once each, after the rest; nothing for
        // a name that isn't there, one outside the ESP or at its top
        // (debian-6.12.conf's /vmlinuz).
        t.file("/boot/efi/aeon/7.3.3-1-default/linux-1fe2", vec![1u8; 30])
            .file("/boot/efi/aeon/7.3.3-1-default/initrd-7d97", vec![2u8; 20])
            .file("/boot/efi/aeon/other", "x")
            .file("/boot/efi/vmlinuz", "k");
        let e = "title Aeon\nlinux /aeon/7.3.3-1-default/linux-1fe2\ninitrd /aeon/7.3.3-1-default/initrd-7d97\ninitrd /aeon/gone\noptions x\n";
        t.file("/boot/efi/loader/entries/aeon-7.3.3-1-default-1+3.conf", e)
            .file(
                "/boot/efi/loader/entries/aeon-7.3.3-1-default-2.conf",
                e.replace("linux /aeon", "linux /../aeon"),
            );
        let inv = esp_inventory(&s, "/boot/efi");
        let files = inv.get("files").unwrap().as_array().unwrap();
        let tail: Vec<(&str, u64)> = files
            .iter()
            .skip(9)
            .filter_map(|f| Some((f.get("path")?.as_str()?, f.get("size")?.as_u64()?)))
            .collect();
        assert_eq!(
            tail,
            vec![
                ("aeon/7.3.3-1-default/linux-1fe2", 30),
                ("aeon/7.3.3-1-default/initrd-7d97", 20)
            ],
            "{}",
            inv.pretty()
        );
        assert_eq!(files.len(), 11);
    }

    /// esp_inventory's walk before list A item 13 (the cap checked only
    /// where a directory's walk starts, EFI/BOOT before EFI/refind), kept
    /// here to hold the new one to it: its paths and sizes.
    fn old_esp_inventory(sys: &Sys, mount: &str) -> Vec<(String, u64)> {
        let mut files: Vec<(String, u64)> = Vec::new();
        fn walk(sys: &Sys, base: &str, rel: &str, depth: usize, out: &mut Vec<(String, u64)>) {
            if depth > 4 || out.len() >= 500 {
                return;
            }
            for e in sys.list(&format!("{base}/{rel}")) {
                let r = format!("{rel}/{e}");
                let p = format!("{base}/{r}");
                if sys.is_dir(&p) {
                    walk(sys, base, &r, depth + 1, out);
                } else if let Some(sz) = sys.file_size(&p) {
                    out.push((r, sz));
                }
            }
        }
        for top in sys.list(mount) {
            if top.eq_ignore_ascii_case("EFI") || top.eq_ignore_ascii_case("loader") {
                walk(sys, mount, &top, 0, &mut files);
            }
        }
        let entries = format!("{mount}/loader/entries");
        for f in sys.list(&entries).into_iter().filter(|f| f.ends_with(".conf")) {
            for l in sys.read(&format!("{entries}/{f}")).unwrap_or_default().lines() {
                let mut w = l.split_whitespace();
                let (Some("linux" | "initrd"), Some(p)) = (w.next(), w.next()) else {
                    continue;
                };
                let r = p.trim_start_matches('/').to_string();
                if !r.contains('/')
                    || r.split('/').any(|c| c.is_empty() || c == "..")
                    || files.iter().any(|(x, _)| x.eq_ignore_ascii_case(&r))
                    || files.len() >= 500
                {
                    continue;
                }
                if let Some(sz) = sys.file_size(&format!("{mount}/{r}")) {
                    files.push((r, sz));
                }
            }
        }
        files
    }

    /// The paths and sizes of an inventory.
    fn inv_files(inv: &Value) -> Vec<(String, u64)> {
        inv.get("files")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|f| {
                (
                    f.get("path").and_then(Value::as_str).unwrap().to_string(),
                    f.get("size").and_then(Value::as_u64).unwrap(),
                )
            })
            .collect()
    }

    /// A rEFInd ESP as PikaOS installs it (rEFInd in EFI/refind and again
    /// in EFI/BOOT, an ext4 driver in each drivers_x64), with N theme icons
    /// in EFI/BOOT/THEME/icons.
    fn refind_esp(t: &Tree, theme: &str, n: usize) {
        for d in ["/esp/EFI/BOOT", "/esp/EFI/refind"] {
            t.file(&format!("{d}/refind.conf"), "timeout 5\n")
                .file(&format!("{d}/drivers_x64/ext4_x64.efi"), vec![4u8; 40])
                .file(&format!("{d}/icons/os_linux.png"), "p")
                .file(&format!("{d}/keys/refind.cer"), "c");
        }
        t.file("/esp/EFI/BOOT/BOOTX64.EFI", vec![1u8; 30])
            .file("/esp/EFI/refind/refind_x64.efi", vec![1u8; 30]);
        for i in 0..n {
            t.file(&format!("/esp/EFI/BOOT/{theme}/icons/os_{i:04}.png"), "i");
        }
    }

    /// Under the cap (list A item 13), the inventory is the one the old
    /// walk made, in its order, with no `truncated` or `truncated_drivers`:
    /// stock PikaOS (its ESP close to the cap), an entry's kernels outside
    /// EFI/ and loader/.  At the cap itself, `truncated` false.
    #[test]
    fn esp_inventory_under_the_cap_is_unchanged() {
        let shapes: [(&str, usize); 3] = [("themes/a", 10), ("themes/a", 486), ("0big", 485)];
        for (theme, n) in shapes {
            let t = Tree::new("esp-cap-under");
            refind_esp(&t, theme, n);
            t.file("/esp/loader/entries/a.conf", "linux /k/vmlinuz\ninitrd /k/initrd\n")
                .file("/esp/k/vmlinuz", vec![9u8; 12])
                .file("/esp/k/initrd", vec![8u8; 13]);
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
            let inv = esp_inventory(&s, "/esp");
            let old = old_esp_inventory(&s, "/esp");
            assert!(old.len() <= ESP_INVENTORY_CAP, "{theme} {n}: {}", old.len());
            assert_eq!(inv_files(&inv), old, "{theme} {n}");
            // The same keys as before: no `truncated` under 500 files.
            let keys: Vec<&str> = match &inv {
                Value::Obj(o) => o.iter().map(|(k, _)| k.as_str()).collect(),
                _ => vec![],
            };
            assert_eq!(keys, ["files", "debian_grub_stub"], "{theme} {n}");
            // The same_as and debian_grub_stub fields as before.
            let f = inv.get("files").and_then(Value::as_array).unwrap();
            let boot = f
                .iter()
                .find(|x| x.get("path").and_then(Value::as_str) == Some("EFI/BOOT/BOOTX64.EFI"))
                .unwrap();
            assert_eq!(
                boot.get("same_as").and_then(Value::as_str),
                Some("EFI/refind/refind_x64.efi")
            );
            assert!(inv.get("debian_grub_stub").is_some_and(Value::is_null));
        }
        // 500 files exactly (10 + 490): all of them, not truncated.
        let t = Tree::new("esp-cap-500");
        refind_esp(&t, "themes/a", 490);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let inv = esp_inventory(&s, "/esp");
        assert_eq!(inv_files(&inv), old_esp_inventory(&s, "/esp"));
        assert_eq!(inv_files(&inv).len(), ESP_INVENTORY_CAP);
        assert_eq!(inv.get("truncated").and_then(Value::as_bool), Some(false));
        assert!(inv.get("truncated_drivers").is_none());
    }

    /// Over the cap (list A item 13, the audit's D1 and D2 shapes): a large
    /// theme in EFI/BOOT, walked first, filled the old list, which then
    /// left out EFI/refind (and, with the theme named to sort first,
    /// EFI/BOOT's drivers too) without a word.  Now every drivers_x64 file
    /// and loader entry is listed on top of the old list, which is kept
    /// whole (the D2 VM run: a list of 500 cut from the theme's icons lost
    /// EFI/BOOT/refind.conf and BOOTX64.EFI, and the loader detection with
    /// them), in walk order, `truncated` true and no drivers directory cut.
    #[test]
    fn esp_inventory_over_the_cap_lists_the_drivers_first() {
        // D1: themes/big in EFI/BOOT (after drivers_x64). D2: a btrfs
        // driver in EFI/refind only. D2b: the theme ahead of drivers_x64.
        for (theme, btrfs_in_refind) in [("themes/big", false), ("themes/big", true), ("0big", false)] {
            let t = Tree::new("esp-cap-over");
            refind_esp(&t, theme, 900);
            if btrfs_in_refind {
                t.file("/esp/EFI/refind/drivers_x64/btrfs_x64.efi", vec![5u8; 50]);
            }
            t.file("/esp/loader/entries/a.conf", "linux /k/vmlinuz\n")
                .file("/esp/k/vmlinuz", vec![9u8; 12]);
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
            let old = old_esp_inventory(&s, "/esp");
            let old_drivers: Vec<&str> = old
                .iter()
                .map(|(p, _)| p.as_str())
                .filter(|p| p.contains("/drivers_x64/"))
                .collect();
            assert!(!old_drivers.contains(&"EFI/refind/drivers_x64/ext4_x64.efi"));
            assert_eq!(old_drivers.is_empty(), theme == "0big", "{old_drivers:?}");
            let inv = esp_inventory(&s, "/esp");
            let files = inv_files(&inv);
            let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
            // Every file the old walk listed, and the priority ones it missed.
            for o in &old {
                assert!(files.contains(o), "{theme}: {} of the old list left out", o.0);
            }
            let added: Vec<&str> = paths
                .iter()
                .copied()
                .filter(|p| !old.iter().any(|(o, _)| o == p))
                .collect();
            assert!(
                added.iter().all(|p| p.contains("/drivers_x64/")
                    || p.starts_with("loader/entries/")
                    || *p == "k/vmlinuz"),
                "{theme}: {added:?}"
            );
            for want in ["EFI/BOOT/refind.conf", "EFI/BOOT/BOOTX64.EFI"] {
                assert!(paths.contains(&want), "{theme}: {want} not listed");
            }
            assert_eq!(inv.get("truncated").and_then(Value::as_bool), Some(true));
            assert_eq!(
                inv.get("truncated_drivers")
                    .and_then(Value::as_array)
                    .map(Vec::len),
                Some(0)
            );
            for want in [
                "EFI/BOOT/drivers_x64/ext4_x64.efi",
                "EFI/refind/drivers_x64/ext4_x64.efi",
                "loader/entries/a.conf",
                "k/vmlinuz",
            ] {
                assert!(paths.contains(&want), "{theme}: {want} not listed");
            }
            assert_eq!(
                paths.contains(&"EFI/refind/drivers_x64/btrfs_x64.efi"),
                btrfs_in_refind
            );
            // In walk order: the full walk's order, with files left out.
            let mut it = paths.iter();
            let mut walked: Vec<String> = Vec::new();
            fn all(sys: &Sys, base: &str, rel: &str, out: &mut Vec<String>) {
                for e in sys.list(&format!("{base}/{rel}")) {
                    let r = format!("{rel}/{e}");
                    if sys.is_dir(&format!("{base}/{r}")) {
                        all(sys, base, &r, out);
                    } else {
                        out.push(r);
                    }
                }
            }
            all(&s, "/esp", "EFI", &mut walked);
            all(&s, "/esp", "loader", &mut walked);
            walked.push("k/vmlinuz".into());
            let mut next = it.next();
            for w in &walked {
                if next.is_some_and(|p| *p == w) {
                    next = it.next();
                }
            }
            assert!(next.is_none(), "{theme}: not in walk order at {next:?}");
            // EFI/refind's rEFInd itself, past the old list, is left out.
            assert!(!paths.contains(&"EFI/refind/refind_x64.efi"), "{theme}");
        }
    }

    /// The ESP's own kernels past the old list (vmlinuz*, EFI/Linux/'s
    /// unified images) are listed on top of it too: load's `--reformat`
    /// check notes them where a cut list with only the drivers listed
    /// would have refused (a large theme in EFI/BOOT ahead of EFI/Linux).
    #[test]
    fn esp_inventory_over_the_cap_lists_the_esps_kernels() {
        let t = Tree::new("esp-cap-kernels");
        refind_esp(&t, "0big", 900);
        t.file("/esp/EFI/Linux/arch-linux.efi", vec![7u8; 20])
            .file("/esp/EFI/zz/vmlinuz-6.1", vec![6u8; 20])
            .file("/esp/EFI/zz/other.png", "o");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let old = old_esp_inventory(&s, "/esp");
        assert!(!old.iter().any(|(p, _)| p.starts_with("EFI/Linux/")));
        let inv = esp_inventory(&s, "/esp");
        let paths: Vec<String> = inv_files(&inv).into_iter().map(|(p, _)| p).collect();
        for want in ["EFI/Linux/arch-linux.efi", "EFI/zz/vmlinuz-6.1"] {
            assert!(paths.iter().any(|p| p == want), "{want} not listed");
        }
        assert!(!paths.iter().any(|p| p == "EFI/zz/other.png"));
        assert!(is_esp_kernel("EFI/BOOT/VMLINUZ.EFI") && is_esp_kernel("EFI/Linux/a/b.efi"));
        assert!(!is_esp_kernel("EFI/LinuxX/a.efi") && !is_esp_kernel("EFI/refind/refind_x64.efi"));
    }

    /// A drivers directory itself cut (list A item 13): one past the old
    /// walk with more files than the cap, and one deeper than the walk
    /// goes, are named in `truncated_drivers`; a deeper directory of other
    /// files makes the list `truncated` without one, and leaves the files as
    /// they were.  One the old walk started is listed whole, as it was, and
    /// a list that leaves nothing out says `truncated` false.
    #[test]
    fn esp_inventory_names_the_drivers_directories_it_cuts() {
        let t = Tree::new("esp-cap-drivers");
        for i in 0..520 {
            t.file(&format!("/esp/EFI/refind/drivers_x64/d{i:03}_x64.efi"), vec![1u8; i + 1]);
        }
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let inv = esp_inventory(&s, "/esp");
        assert_eq!(inv_files(&inv), old_esp_inventory(&s, "/esp"));
        assert_eq!(inv_files(&inv).len(), 520);
        assert_eq!(inv.get("truncated").and_then(Value::as_bool), Some(false));
        assert!(inv.get("truncated_drivers").is_none());
        // Behind a theme the old walk listed first: 500 of the drivers.
        for i in 0..600 {
            t.file(&format!("/esp/EFI/BOOT/0big/i{i:03}.png"), "i");
        }
        let inv = esp_inventory(&s, "/esp");
        let files = inv_files(&inv);
        assert_eq!(files.len(), 600 + ESP_INVENTORY_CAP);
        assert!(files.iter().any(|(p, _)| p == "EFI/refind/drivers_x64/d499_x64.efi"));
        assert!(!files.iter().any(|(p, _)| p == "EFI/refind/drivers_x64/d500_x64.efi"));
        assert_eq!(inv.get("truncated").and_then(Value::as_bool), Some(true));
        assert_eq!(
            inv.at(&["truncated_drivers", "0"]).and_then(Value::as_str),
            Some("EFI/refind/drivers_x64")
        );

        let t = Tree::new("esp-cap-deep");
        t.file("/esp/EFI/a/b/c/d/x.efi", "x")
            .file("/esp/EFI/a/b/c/d/e/f.png", "f");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let inv = esp_inventory(&s, "/esp");
        assert_eq!(inv_files(&inv), old_esp_inventory(&s, "/esp"));
        assert_eq!(inv.get("truncated").and_then(Value::as_bool), Some(true));
        assert_eq!(
            inv.get("truncated_drivers").and_then(Value::as_array).map(Vec::len),
            Some(0)
        );
        t.file("/esp/EFI/a/b/c/d/drivers_x64/ext4_x64.efi", "e");
        let inv = esp_inventory(&s, "/esp");
        assert_eq!(
            inv.at(&["truncated_drivers", "0"]).and_then(Value::as_str),
            Some("EFI/a/b/c/d/drivers_x64")
        );
        // An empty directory down there cuts nothing.
        let t = Tree::new("esp-cap-deep-empty");
        t.file("/esp/EFI/a/b/c/d/x.efi", "x").dir("/esp/EFI/a/b/c/d/e");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let inv = esp_inventory(&s, "/esp");
        assert!(inv.get("truncated").is_none());
    }

    /// MODULES (and COMPRESS) as mkinitramfs has them: initramfs.conf,
    /// then /usr/share's conf.d (one /etc's names masks it, by `[ -e ]`:
    /// not a dangling link), then /etc's, then conf-hooks.d, in name
    /// order, the last assignment winning; a conf.d file overrides
    /// initramfs.conf both ways (dep to most, most to dep), a name
    /// mkinitramfs skips (`.dpkg-old`, a leading dot or `~`) or a
    /// directory doesn't.  The same through ostree's running /etc.
    #[test]
    fn initramfs_tools_conf_d_overrides() {
        let modules = |files: &[(&str, &str)]| {
            let t = Tree::new("itconf");
            t.file(
                "/etc/initramfs-tools/initramfs.conf",
                "MODULES=dep\nCOMPRESS=zstd\n",
            );
            for (f, c) in files {
                t.file(f, c);
            }
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
            let i = initramfs_json(&s, &pk(&["initramfs-tools"]), false);
            (
                i.get("modules").and_then(Value::as_str).map(str::to_string),
                i.get("compress").and_then(Value::as_str).map(str::to_string),
            )
        };
        let m = |x: &str, c: &str| (Some(x.to_string()), Some(c.to_string()));
        assert_eq!(modules(&[]), m("dep", "zstd"));
        let most = "/etc/initramfs-tools/conf.d/modules";
        assert_eq!(modules(&[(most, "MODULES=most\n")]), m("most", "zstd"));
        // Later in name order wins; a file's own last assignment too.
        assert_eq!(
            modules(&[
                ("/etc/initramfs-tools/conf.d/10a", "MODULES=most\n"),
                ("/etc/initramfs-tools/conf.d/20b", "MODULES=list\nMODULES=dep\nCOMPRESS=gzip\n"),
            ]),
            m("dep", "gzip")
        );
        assert_eq!(
            modules(&[
                ("/etc/initramfs-tools/conf.d/20b", "MODULES=dep\n"),
                ("/etc/initramfs-tools/conf.d/10a", "MODULES=most\n"),
            ]),
            m("dep", "zstd")
        );
        // Skipped as mkinitramfs skips them.
        for f in [
            "/etc/initramfs-tools/conf.d/x.dpkg-old",
            "/etc/initramfs-tools/conf.d/.hidden",
            "/etc/initramfs-tools/conf.d/x~",
            "/etc/initramfs-tools/conf.d/dir/f",
        ] {
            assert_eq!(modules(&[(f, "MODULES=most\n")]), m("dep", "zstd"), "{f}");
        }
        // /usr/share's, before /etc's, and masked by an /etc file of its name.
        let share = "/usr/share/initramfs-tools/conf.d/";
        assert_eq!(
            modules(&[(&format!("{share}zz"), "MODULES=most\n")]),
            m("most", "zstd")
        );
        assert_eq!(
            modules(&[
                (&format!("{share}zz"), "MODULES=most\n"),
                ("/etc/initramfs-tools/conf.d/aa", "MODULES=dep\n"),
            ]),
            m("dep", "zstd")
        );
        assert_eq!(
            modules(&[
                (&format!("{share}zz"), "MODULES=most\n"),
                ("/etc/initramfs-tools/conf.d/zz", "COMPRESS=lz4\n"),
            ]),
            m("dep", "lz4")
        );
        // conf-hooks.d (any name but a dot's, not a directory), after
        // /etc's conf.d, in name order.
        let hooks = "/usr/share/initramfs-tools/conf-hooks.d/";
        assert_eq!(
            modules(&[
                ("/etc/initramfs-tools/conf.d/zz", "MODULES=most\nCOMPRESS=lz4\n"),
                (&format!("{hooks}a~"), "MODULES=list\n"),
                (&format!("{hooks}b.dpkg-old"), "COMPRESS=xz\n"),
            ]),
            m("list", "xz")
        );
        for f in [format!("{hooks}.hidden"), format!("{hooks}dir/f")] {
            assert_eq!(modules(&[(&f, "MODULES=most\n")]), m("dep", "zstd"), "{f}");
        }
        // The name filter, as `maybe_add_conf`'s two greps have it.
        for (n, want) in [
            ("modules", true),
            ("10-a_b.c", true),
            ("a\\b", true),
            ("x.dpkg-old", false),
            ("x~", false),
            ("_x", false),
            (".x", false),
            ("a b", false),
            ("", false),
            ("é", false),
            ("bad~\ngood", true),
            ("a.dpkg-x\nb.dpkg-y", false),
        ] {
            assert_eq!(initramfs_conf_name_taken(n), want, "{n:?}");
        }
        // Existence follows links, as `[ -e ]`: a dangling link in /etc
        // masks nothing and is sourced as nothing; a link to a file is read.
        let t = Tree::new("itconf-links");
        t.file("/etc/initramfs-tools/initramfs.conf", "MODULES=dep\n")
            .file("/usr/share/initramfs-tools/conf.d/m", "MODULES=most\n")
            .file("/usr/share/initramfs-tools/conf.d/l", "COMPRESS=lz4\n")
            .file("/x/c", "COMPRESS=gzip\n");
        t.symlink("/etc/initramfs-tools/conf.d/m", "nowhere");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let i = initramfs_json(&s, &pk(&["initramfs-tools"]), false);
        assert_eq!(
            (i.get("modules").and_then(Value::as_str), i.get("compress").and_then(Value::as_str)),
            (Some("most"), Some("lz4"))
        );
        t.symlink("/etc/initramfs-tools/conf.d/z", &t.p("/x/c").to_string_lossy());
        let i = initramfs_json(&s, &pk(&["initramfs-tools"]), false);
        assert_eq!(i.get("compress").and_then(Value::as_str), Some("gzip"));
        // And most to dep.
        let t = Tree::new("itconf-most");
        t.file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\n")
            .file("/etc/initramfs-tools/conf.d/dep", "MODULES=dep\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(
            initramfs_json(&s, &pk(&["initramfs-tools"]), true)
                .get("modules")
                .and_then(Value::as_str),
            Some("dep")
        );
    }

    #[test]
    fn kernels_and_initramfs() {
        let t = Tree::new("kernels");
        t.file("/boot/vmlinuz-6.12.74+deb13+1-amd64", vec![0u8; 10])
            .file("/boot/vmlinuz-6.12.115+deb13.1-amd64", vec![0u8; 20])
            .file("/boot/initrd.img-6.12.115+deb13.1-amd64", vec![0u8; 30])
            .file("/boot/config-6.12.115+deb13.1-amd64", "")
            .file("/boot/System.map-6.1.0-44-amd64", "")
            .dir("/usr/lib/modules/6.12.115+deb13.1-amd64")
            .symlink("/vmlinuz", "boot/vmlinuz-6.12.115+deb13.1-amd64")
            .file(
                "/etc/initramfs-tools/initramfs.conf",
                "MODULES=most\nBUSYBOX=auto\nCOMPRESS=zstd\n",
            )
            .file("/etc/initramfs-tools/conf.d/resume", "RESUME=UUID=abc\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let k = kernels_json(&s, Some("6.12.115+deb13.1-amd64"));
        let list = k.get("installed").unwrap().as_array().unwrap();
        let vers: Vec<&str> = list
            .iter()
            .filter_map(|x| x.get("version").and_then(Value::as_str))
            .collect();
        assert_eq!(
            vers,
            vec![
                "6.1.0-44-amd64",
                "6.12.74+deb13+1-amd64",
                "6.12.115+deb13.1-amd64"
            ]
        );
        assert_eq!(list[2].get("running"), Some(&Value::Bool(true)));
        assert_eq!(
            list[2].get("initrd_bytes").and_then(Value::as_u64),
            Some(30)
        );
        assert_eq!(list[2].get("modules_installed"), Some(&Value::Bool(true)));
        assert!(list[1].get("initrd_bytes").unwrap().is_null());
        assert!(list[0].get("vmlinuz_bytes").unwrap().is_null());
        assert_eq!(
            k.at(&["symlinks", "/vmlinuz"]).and_then(Value::as_str),
            Some("boot/vmlinuz-6.12.115+deb13.1-amd64")
        );
        let i = initramfs_json(&s, &pk(&["initramfs-tools"]), false);
        assert_eq!(
            i.get("generator").and_then(Value::as_str),
            Some("initramfs-tools")
        );
        assert_eq!(i.get("compress").and_then(Value::as_str), Some("zstd"));
        assert_eq!(i.get("resume").and_then(Value::as_str), Some("UUID=abc"));
        assert_eq!(
            initramfs_json(&s, &pk(&["dracut", "initramfs-tools"]), false)
                .get("generator")
                .and_then(Value::as_str),
            Some("dracut")
        );
        assert_eq!(
            initramfs_json(&s, &pk(&["mkinitfs"]), false)
                .get("generator")
                .and_then(Value::as_str),
            Some("mkinitfs")
        );
    }

    /// Mageia's /boot (docs/design/mageia.md, "What M2 found"): dracut's
    /// initrd-K.img, the flavour-less vmlinuz and initrd.img links, and a
    /// flavour link (vmlinuz-desktop, as kernel-desktop's older %post made
    /// it), which names a kernel and isn't one; Slackware's vmlinuz-huge
    /// likewise.  A link to a file that isn't a listed kernel's stays.
    #[test]
    fn mageia_kernels_and_flavour_links() {
        let (k, old) = ("6.18.60-desktop-1.mga10", "6.18.35-desktop-1.mga10");
        let t = Tree::new("kernels-mageia");
        for (v, n) in [(old, 10), (k, 20)] {
            t.file(&format!("/boot/vmlinuz-{v}"), vec![0u8; n])
                .file(&format!("/boot/initrd-{v}.img"), vec![0u8; n + 1])
                .file(&format!("/boot/config-{v}"), "")
                .file(&format!("/boot/System.map-{v}"), "")
                .dir(&format!("/lib/modules/{v}"));
        }
        t.symlink("/boot/vmlinuz", &format!("vmlinuz-{k}"))
            .symlink("/boot/initrd.img", &format!("initrd-{k}.img"))
            .symlink("/boot/vmlinuz-desktop", &format!("vmlinuz-{k}"))
            .symlink("/boot/initrd-desktop.img", &format!("initrd-{k}.img"))
            .symlink("/boot/vmlinuz-huge", "/boot/vmlinuz-huge-7.3.5")
            .file("/boot/vmlinuz-huge-7.3.5", "huge")
            .symlink("/boot/vmlinuz-stray", "/opt/vmlinuz-9.9");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let kj = kernels_json(&s, Some(k));
        let list = kj.get("installed").unwrap().as_array().unwrap();
        let got: Vec<(&str, Option<u64>, Option<u64>, bool)> = list
            .iter()
            .map(|x| {
                (
                    x.get("version").and_then(Value::as_str).unwrap(),
                    x.get("vmlinuz_bytes").and_then(Value::as_u64),
                    x.get("initrd_bytes").and_then(Value::as_u64),
                    x.get("running") == Some(&Value::Bool(true)),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (old, Some(10), Some(11), false),
                (k, Some(20), Some(21), true),
                ("huge-7.3.5", Some(4), None, false),
                ("stray", None, None, false),
            ]
        );
        assert_eq!(
            kj.at(&["symlinks", "/boot/initrd.img"])
                .and_then(Value::as_str),
            Some(format!("initrd-{k}.img").as_str())
        );
    }

    #[test]
    fn alpine_and_aerynos() {
        let apk = "C:Q1abc=\nP:mkinitfs\nV:3.12.0-r0\nA:x86_64\nS:1\n\nC:Q2\nP:grub-bios\nV:2.12-r9\nA:x86_64\n\n";
        assert_eq!(
            parse_apk_installed(apk),
            vec![
                Package::new("grub-bios", "2.12-r9", "x86_64"),
                Package::new("mkinitfs", "3.12.0-r0", "x86_64")
            ]
        );
        let t = Tree::new("alpine-kernels");
        t.file("/boot/vmlinuz-lts", vec![0u8; 10])
            .file("/boot/initramfs-lts", vec![0u8; 7])
            .file("/lib/apk/db/installed", apk);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(installed_packages(&s).unwrap().len(), 2);
        let k = kernels_json(&s, None);
        let list = k.get("installed").unwrap().as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].get("version").and_then(Value::as_str), Some("lts"));
        assert_eq!(list[0].get("initrd_bytes").and_then(Value::as_u64), Some(7));
        let a = Tree::new("aerynos-kernels");
        a.file("/usr/lib/kernel/current.stable.initrd", "")
            .file("/usr/lib/kernel/current.stable.kernel", "");
        let s = Sys::new(a.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(
            initramfs_json(&s, &pk(&["dracut"]), false)
                .get("generator")
                .and_then(Value::as_str),
            Some("prebuilt")
        );
    }

    /// Fedora through shim (fedora44-uefi, kinoite44): GRUB's package is
    /// grub2-efi-x64 and shim's shim-x64.  On ostree the kernels are in
    /// /boot/ostree, the initramfs comes with the image though dracut is
    /// installed, and /boot's loader entries aren't systemd-boot's.
    #[test]
    fn fedora_shim_and_ostree_kernels() {
        let p = pk(&["grub2-efi-x64", "shim-x64", "dracut", "grub2-tools"]);
        let l = detect_loader(&Evidence {
            uefi: true,
            current_file: Some("\\EFI\\fedora\\shimx64.efi".into()),
            loader_info: None,
            shim_variables: false,
            mbr_codes: vec![],
            boot_disks: vec![],
            packages: &p,
            esp_files: vec![],
            fallback_copy_of: None,
            zbm_images: vec![],
            offline: false,
        });
        assert_eq!(l.get("name").and_then(Value::as_str), Some("grub"));
        assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
        assert_eq!(
            l.get("package").and_then(Value::as_str),
            Some("grub2-efi-x64")
        );
        assert_eq!(
            l.get("shim_package").and_then(Value::as_str),
            Some("shim-x64")
        );
        // No shim, no shim_package.
        let l = detect_loader(&Evidence {
            uefi: true,
            current_file: Some("\\EFI\\fedora\\grubx64.efi".into()),
            loader_info: None,
            shim_variables: false,
            mbr_codes: vec![],
            boot_disks: vec![],
            packages: &p,
            esp_files: vec![],
            fallback_copy_of: None,
            zbm_images: vec![],
            offline: false,
        });
        assert!(l.get("shim_package").is_none());
        let v = "7.3.3-200.fc44.x86_64";
        let d =
            "/boot/ostree/default-1cc099369334fad8952283b3221e6d78fd79263e6dedc35ce40302458681d413";
        let t = Tree::new("ostree-kernels");
        t.file(&format!("{d}/vmlinuz-{v}"), vec![0u8; 10])
            .file(&format!("{d}/initramfs-{v}.img"), vec![0u8; 7])
            .file(&format!("{d}/.vmlinuz-{v}.hmac"), "x")
            .file("/boot/ostree/stray", "x")
            .dir(&format!("/usr/lib/modules/{v}/kernel"))
            .file(
                "/boot/loader.1/entries/ostree-1.conf",
                "title Fedora\nversion 1\noptions ostree=/ostree/boot.1/default/x/1 rw\n",
            )
            .symlink("/boot/loader", "loader.1")
            .file("/proc/sys/kernel/osrelease", format!("{v}\n"));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let k = kernels_json(&s, Some(v));
        let list = k.get("installed").and_then(Value::as_array).unwrap();
        assert_eq!(list.len(), 1, "{}", k.compact());
        assert_eq!(list[0].get("version").and_then(Value::as_str), Some(v));
        assert_eq!(list[0].get("dir").and_then(Value::as_str), Some(d));
        assert_eq!(
            list[0].get("vmlinuz_bytes").and_then(Value::as_u64),
            Some(10)
        );
        assert_eq!(list[0].get("initrd_bytes").and_then(Value::as_u64), Some(7));
        assert_eq!(list[0].get("running"), Some(&Value::Bool(true)));
        assert_eq!(list[0].get("modules_installed"), Some(&Value::Bool(true)));
        assert_eq!(
            initramfs_json(&s, &p, true)
                .get("generator")
                .and_then(Value::as_str),
            Some("prebuilt")
        );
        assert_eq!(
            initramfs_json(&s, &p, false)
                .get("generator")
                .and_then(Value::as_str),
            Some("dracut")
        );
        let b = boot_json(
            &s,
            &p,
            None,
            &[],
            Value::Null,
            vec![],
            vec![],
            Some(Obj::new().set("booted", true).build()),
            false,
            false,
            None,
            &[],
            &Value::Null,
        );
        assert!(b.get("systemd_boot").unwrap().is_null(), "{}", b.compact());
        assert_eq!(b.at(&["ostree", "booted"]), Some(&Value::Bool(true)));
        // Without ostree, the same entries read as systemd-boot's on an XBOOTLDR.
        let b = boot_json(
            &s,
            &p,
            None,
            &[],
            Value::Null,
            vec![],
            vec![],
            None,
            false,
            false,
            None,
            &[],
            &Value::Null,
        );
        assert_eq!(
            b.at(&["systemd_boot", "entries", "0", "file"])
                .and_then(Value::as_str),
            Some("ostree-1.conf")
        );
        assert!(b.get("ostree").is_none());
    }

    /// Portage's PF: the name keeps its dashes and digits; the version is
    /// read from the end (revision, suffixes, then N(.N)*[a-z]?).
    /// Shaped like the chimera guest (BIOS, GRUB in the MBR): apk-tools 3
    /// still writes v2's installed database, reached through /lib ->
    /// usr/lib; initramfs-tools names the kernel's files as Debian's does.
    #[test]
    fn chimera() {
        let apk = "C:Q1aaa=\nP:linux-lts\nV:6.18.62-r0\nA:x86_64\no:linux-lts\n\nC:Q1bbb=\nP:grub\nV:2.14-r1\nA:x86_64\n\nC:Q1ccc=\nP:grub-i386-pc\nV:2.14-r1\nA:x86_64\n\nC:Q1ddd=\nP:initramfs-tools\nV:0.148.3-r2\nA:noarch\n\n";
        let v = "6.18.62-0-generic";
        let t = Tree::new("chimera-boot");
        t.symlink("/lib", "usr/lib")
            .file("/usr/lib/apk/db/installed", apk)
            .file(&format!("/boot/vmlinuz-{v}"), vec![0u8; 10])
            .file(&format!("/boot/initrd.img-{v}"), vec![0u8; 7])
            .file(&format!("/boot/config-{v}"), "")
            .dir(&format!("/usr/lib/modules/{v}/kernel"))
            .file("/boot/grub/i386-pc/normal.mod", "x")
            .file("/boot/grub/i386-pc/core.img", "x")
            .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\n")
            .file(
                "/etc/initramfs-tools/initramfs.conf",
                "MODULES=most\nBUSYBOX=auto\nCOMPRESS=zstd\n",
            )
            .file("/proc/sys/kernel/osrelease", format!("{v}\n"));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let p = installed_packages(&s).unwrap();
        let names: Vec<&str> = p.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["grub", "grub-i386-pc", "initramfs-tools", "linux-lts"]
        );
        let b = boot_json(
            &s,
            &p,
            None,
            &[],
            Value::Null,
            vec![("vda".into(), "grub2".into())],
            vec![],
            None,
            false,
            false,
            None,
            &[],
            &Value::Null,
        );
        assert_eq!(
            b.at(&["loader", "name"]).and_then(Value::as_str),
            Some("grub")
        );
        assert_eq!(
            b.at(&["loader", "firmware"]).and_then(Value::as_str),
            Some("bios")
        );
        assert_eq!(
            b.at(&["loader", "package"]).and_then(Value::as_str),
            Some("grub-i386-pc")
        );
        assert_eq!(
            b.at(&["grub", "dir"]).and_then(Value::as_str),
            Some("/boot/grub")
        );
        assert_eq!(
            b.at(&["grub", "installed_platforms", "0"])
                .and_then(Value::as_str),
            Some("i386-pc")
        );
        assert!(b.at(&["grub", "debconf"]).unwrap().is_null());
        assert_eq!(
            b.at(&["initramfs", "generator"]).and_then(Value::as_str),
            Some("initramfs-tools")
        );
        assert_eq!(
            b.at(&["initramfs", "modules"]).and_then(Value::as_str),
            Some("most")
        );
        assert_eq!(
            b.at(&["initramfs", "compress"]).and_then(Value::as_str),
            Some("zstd")
        );
        let k = b
            .at(&["kernels", "installed"])
            .and_then(Value::as_array)
            .unwrap();
        assert_eq!(k.len(), 1, "{}", b.get("kernels").unwrap().compact());
        assert_eq!(k[0].get("version").and_then(Value::as_str), Some(v));
        assert_eq!(k[0].get("vmlinuz_bytes").and_then(Value::as_u64), Some(10));
        assert_eq!(k[0].get("initrd_bytes").and_then(Value::as_u64), Some(7));
        assert_eq!(k[0].get("config"), Some(&Value::Bool(true)));
        assert_eq!(k[0].get("running"), Some(&Value::Bool(true)));
        assert_eq!(k[0].get("modules_installed"), Some(&Value::Bool(true)));
        assert_eq!(
            b.at(&["packages", "grub-i386-pc"]).and_then(Value::as_str),
            Some("2.14-r1")
        );
        assert_eq!(
            b.at(&["packages", "linux-lts"]).and_then(Value::as_str),
            Some("6.18.62-r0")
        );
        // chimera-zfs: UEFI GRUB from grub-x86_64-efi, found on the ESP.
        let p = pk(&[
            "grub",
            "grub-x86_64-efi",
            "initramfs-tools",
            "linux-lts-zfs-bin",
            "zfs",
        ]);
        let l = detect_loader(&Evidence {
            uefi: true,
            current_file: Some("\\EFI\\chimera\\grubx64.efi".into()),
            loader_info: None,
            shim_variables: false,
            mbr_codes: vec![],
            boot_disks: vec![],
            packages: &p,
            esp_files: vec!["EFI/chimera/grubx64.efi".into()],
            fallback_copy_of: None,
            zbm_images: vec![],
            offline: false,
        });
        assert_eq!(l.get("name").and_then(Value::as_str), Some("grub"));
        assert_eq!(
            l.get("package").and_then(Value::as_str),
            Some("grub-x86_64-efi")
        );
        assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    }

    /// `AnduinOS` (docs/design/anduinos.md): shim from `BootCurrent` in
    /// EFI/AnduinOS, or from the fallback path when BOOTX64.EFI is a copy of
    /// shim; anduinos-grub and anduinos-shim-signed as the packages; and
    /// boot.loader.mok from MOK.der, only beside anduinos-grub.
    #[test]
    fn anduinos_loader_and_mok() {
        let p = pk(&["anduinos-grub", "anduinos-shim-signed", "mokutil", "dracut"]);
        let files = || {
            vec![
                "EFI/AnduinOS/grubx64.efi".to_string(),
                "EFI/AnduinOS/mmx64.efi".into(),
                "EFI/AnduinOS/shimx64.efi".into(),
                "EFI/BOOT/BOOTX64.EFI".into(),
                "EFI/BOOT/grubx64.efi".into(),
            ]
        };
        let ev = |current: &str, copy: Option<&str>| Evidence {
            uefi: true,
            current_file: Some(current.into()),
            loader_info: None,
            shim_variables: false,
            mbr_codes: vec![],
            boot_disks: vec![],
            packages: &p,
            esp_files: files(),
            fallback_copy_of: copy.map(str::to_string),
            zbm_images: vec![],
            offline: false,
        };
        let l = detect_loader(&ev("\\EFI\\AnduinOS\\shimx64.efi", None));
        assert_eq!(l.get("name").and_then(Value::as_str), Some("grub"));
        assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
        assert_eq!(
            l.get("package").and_then(Value::as_str),
            Some("anduinos-grub")
        );
        assert_eq!(
            l.get("shim_package").and_then(Value::as_str),
            Some("anduinos-shim-signed")
        );
        // The fallback path, a copy of shim: through shim, said why.
        let l = detect_loader(&ev(
            "\\EFI\\BOOT\\BOOTX64.EFI",
            Some("EFI/AnduinOS/shimx64.efi"),
        ));
        assert_eq!(l.get("name").and_then(Value::as_str), Some("grub"));
        assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
        assert!(
            l.get("evidence")
                .unwrap()
                .compact()
                .contains("EFI/BOOT/BOOTX64.EFI is a copy of EFI/AnduinOS/shimx64.efi"),
            "{}",
            l.compact()
        );
        // A fallback that's a copy of GRUB itself, or of nothing: not shim.
        for copy in [Some("EFI/AnduinOS/grubx64.efi"), None] {
            let l = detect_loader(&ev("\\EFI\\BOOT\\BOOTX64.EFI", copy));
            assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)), "{copy:?}");
            assert!(l.get("shim_package").is_none(), "{copy:?}");
        }

        // The MOK: its certificate's SHA-256, read through Sys.
        let t = Tree::new("mok");
        let der = b"0\x82\x03\x1fnot really DER";
        t.file(ANDUINOS_MOK, &der[..])
            .file("/var/lib/shim-signed/mok/MOK.priv", "secret");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let m = mok_json(&s, &p).unwrap();
        assert_eq!(
            m.compact(),
            format!(
                r#"{{"cert":"/var/lib/shim-signed/mok/MOK.der","sha256":"{}"}}"#,
                crate::bytes::sha256_hex(der)
            )
        );
        assert_eq!(
            m.get("sha256").and_then(Value::as_str).map(str::len),
            Some(64)
        );
        // Not without anduinos-grub (a MOK of DKMS's, Ubuntu's signed GRUB),
        // nor without the certificate.
        assert!(
            mok_json(
                &s,
                &pk(&["grub-efi-amd64-signed", "shim-signed", "mokutil"])
            )
            .is_none()
        );
        let none = Tree::new("mok-none");
        assert!(
            mok_json(
                &Sys::new(none.root(), Box::new(FakeRunner::default()), false),
                &p
            )
            .is_none()
        );
    }

    /// Another disk's MBR hides no loader of the disks under / and /boot; it
    /// counts where those hold none.
    #[test]
    fn the_loader_is_that_of_the_disks_under_root_and_boot() {
        let (none, syslinux) = (pk(&["lilo", "grub"]), pk(&["extlinux"]));
        let found = |codes: &[(&str, &str)], boot_disks: &[&str], packages: &[Package]| {
            let owned = |(d, k): &(&str, &str)| ((*d).to_string(), (*k).to_string());
            let v = detect_loader(&Evidence {
                uefi: false,
                current_file: None,
                loader_info: None,
                shim_variables: false,
                mbr_codes: codes.iter().map(owned).collect(),
                boot_disks: boot_disks.iter().map(|d| (*d).to_string()).collect(),
                packages,
                esp_files: vec![],
                fallback_copy_of: None,
                zbm_images: vec![],
                offline: false,
            });
            let said = v.get("evidence").unwrap().compact();
            let is_own = said.contains("counts before another disk's");
            (v.get_str("name").unwrap().to_string(), is_own)
        };
        for (codes, boot_disks, packages, loader, is_own) in [
            // GRUB on a data disk, after and before the system's.
            (vec![("sda", "lilo"), ("sdb", "grub2")], vec!["sda"], &none, "lilo", true),
            (vec![("sda", "grub2"), ("sdb", "lilo")], vec!["sdb"], &none, "lilo", true),
            (vec![("sda", "grub-legacy"), ("sdb", "grub2")], vec!["sda"], &none, "grub-legacy", true),
            (vec![("sda", "syslinux"), ("sdb", "grub2")], vec!["sda"], &syslinux, "syslinux", true),
            // Another disk's that isn't GRUB 2, and comes first.
            (vec![("sda", "lilo"), ("sdb", "grub-legacy")], vec!["sdb"], &none, "grub-legacy", true),
            (vec![("sda", "lilo"), ("sdb", "grub2")], vec!["sdb"], &none, "grub", false),
            // Two disks under / and /boot: GRUB 2 first, as before.
            (vec![("sda", "lilo"), ("sdb", "grub2")], vec!["sda", "sdb"], &none, "grub", false),
            // No loader's code there, or not known where / is: every disk's.
            (vec![("sda", "unknown"), ("sdb", "grub2")], vec!["sda"], &none, "grub", false),
            (vec![("sda", "none"), ("sdb", "lilo")], vec!["sda"], &none, "lilo", false),
            (vec![("sda", "syslinux"), ("sdb", "grub2")], vec!["sda"], &none, "grub", false),
            (vec![("sda", "syslinux")], vec!["sda"], &none, "syslinux", false),
            (vec![("sda", "lilo"), ("sdb", "grub2")], vec![], &none, "grub", false),
        ] {
            let got = found(&codes, &boot_disks, packages);
            assert_eq!(got, (loader.to_string(), is_own), "{codes:?} {boot_disks:?}");
        }
    }

    #[test]
    fn loader_lilo_and_elilo() {
        let p = pk(&["lilo", "elilo"]);
        let base = |uefi: bool| Evidence {
            uefi,
            current_file: None,
            loader_info: None,
            shim_variables: false,
            mbr_codes: vec![],
            boot_disks: vec![],
            packages: &p,
            esp_files: vec![],
            fallback_copy_of: None,
            zbm_images: vec![],
            offline: false,
        };
        let mut e = base(false);
        e.mbr_codes = vec![("vda".into(), "lilo".into())];
        let v = detect_loader(&e);
        assert_eq!(v.get("name").and_then(Value::as_str), Some("lilo"));
        assert_eq!(v.get("package").and_then(Value::as_str), Some("lilo"));
        assert!(
            v.get("evidence")
                .unwrap()
                .compact()
                .contains("vda's MBR holds LILO's first stage"),
            "{}",
            v.compact()
        );
        // GRUB in the MBR wins over LILO installed.
        e.mbr_codes = vec![("vda".into(), "grub2".into())];
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("grub")
        );
        // ELILO from NVRAM's entry, or from the ESP's files at the fallback path.
        let mut e = base(true);
        e.current_file = Some("\\EFI\\Slackware\\elilo.efi".into());
        let v = detect_loader(&e);
        assert_eq!(v.get("name").and_then(Value::as_str), Some("elilo"));
        assert_eq!(v.get("package").and_then(Value::as_str), Some("elilo"));
        let mut e = base(true);
        e.current_file = Some("\\EFI\\BOOT\\BOOTX64.EFI".into());
        e.esp_files = vec!["EFI/BOOT/BOOTX64.EFI".into(), "EFI/BOOT/elilo.conf".into()];
        assert_eq!(
            detect_loader(&e).get("name").and_then(Value::as_str),
            Some("elilo")
        );
        // LILO's package alone (every Slackware has it) says nothing on UEFI.
        assert_eq!(
            detect_loader(&base(true))
                .get("name")
                .and_then(Value::as_str),
            Some("unknown")
        );
    }

    /// Solus's initrds ship in the kernel package (/usr/lib64/kernel, which
    /// /usr/lib/kernel is the same directory as): prebuilt, though dracut
    /// is installed.  The kernel alone isn't.
    #[test]
    fn solus_initrd_prebuilt() {
        let t = Tree::new("solus-kernels");
        t.file(
            "/usr/lib64/kernel/com.solus-project.current.6.18.21-333",
            "k",
        )
        .file("/usr/lib64/kernel/cmdline-6.18.21-333.current", "");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(
            initramfs_json(&s, &pk(&["dracut"]), false)
                .get("generator")
                .and_then(Value::as_str),
            Some("dracut")
        );
        t.file(
            "/usr/lib64/kernel/initrd-com.solus-project.current.6.18.21-333",
            "i",
        );
        assert_eq!(
            initramfs_json(&s, &pk(&["dracut"]), false)
                .get("generator")
                .and_then(Value::as_str),
            Some("prebuilt")
        );
        let u = Tree::new("solus-kernels-usr-lib");
        u.file(
            "/usr/lib/kernel/initrd-com.solus-project.lts.6.12.80-300",
            "i",
        );
        let s = Sys::new(u.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(
            initramfs_json(&s, &pk(&["dracut"]), false)
                .get("generator")
                .and_then(Value::as_str),
            Some("prebuilt")
        );
    }

    /// Solus's kernels from /usr/lib64/kernel, named as uname -r names
    /// them (the solus49 guest's two), the default-current link beside
    /// them; only with clr-boot-manager installed.
    #[test]
    fn solus_kernel_list() {
        assert_eq!(
            solus_kernel_version("com.solus-project.current.7.3.4-373").as_deref(),
            Some("7.3.4-373.current")
        );
        assert_eq!(
            solus_kernel_version("com.solus-project.lts.6.18.63-322").as_deref(),
            Some("6.18.63-322.lts")
        );
        for f in [
            "initrd-com.solus-project.current.7.3.4-373",
            "com.solus-project.current",
            "com.solus-project.current.7.3.4",
            "com.solus-project.current.7.3.4-r1",
            "cmdline-7.3.4-373.current",
        ] {
            assert_eq!(solus_kernel_version(f), None, "{f}");
        }
        let t = Tree::new("solus-kernel-list");
        for v in ["6.18.21-333", "7.3.4-373"] {
            t.file(
                &format!("/usr/lib64/kernel/com.solus-project.current.{v}"),
                vec![0u8; 10],
            )
            .file(
                &format!("/usr/lib64/kernel/initrd-com.solus-project.current.{v}"),
                vec![0u8; 20],
            )
            .file(&format!("/usr/lib64/kernel/config-{v}.current"), "")
            .file(&format!("/usr/lib64/kernel/System.map-{v}.current"), "");
        }
        t.symlink(
            "/usr/lib64/kernel/default-current",
            "com.solus-project.current.7.3.4-373",
        )
        .symlink(
            "/usr/lib64/kernel/current-initrd",
            "initrd-com.solus-project.current.7.3.4-373",
        )
        .dir("/usr/lib64/kernel/cmdline.d")
        .dir("/usr/lib/modules/7.3.4-373.current/kernel");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let (list, links) = solus_kernels(&s, Some("7.3.4-373.current"));
        let got: Vec<(&str, bool, bool, Option<u64>)> = list
            .iter()
            .map(|k| {
                (
                    k.get("version").and_then(Value::as_str).unwrap(),
                    k.get("running") == Some(&Value::Bool(true)),
                    k.get("modules_installed") == Some(&Value::Bool(true)),
                    k.get("initrd_bytes").and_then(Value::as_u64),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("6.18.21-333.current", false, false, Some(20)),
                ("7.3.4-373.current", true, true, Some(20))
            ]
        );
        assert!(
            list.iter()
                .all(|k| k.get("config") == Some(&Value::Bool(true))
                    && k.get("dir").and_then(Value::as_str) == Some("/usr/lib64/kernel"))
        );
        assert_eq!(
            links,
            vec![(
                "/usr/lib64/kernel/default-current".to_string(),
                "com.solus-project.current.7.3.4-373".to_string()
            )]
        );
        let empty = kernels_json(&s, Some("7.3.4-373.current"));
        let with = with_solus_kernels(
            empty.clone(),
            &s,
            &pk(&["clr-boot-manager"]),
            Some("7.3.4-373.current"),
        );
        assert_eq!(
            with.get("installed")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );
        assert_eq!(
            with.at(&["symlinks", "/usr/lib64/kernel/default-current"])
                .and_then(Value::as_str),
            Some("com.solus-project.current.7.3.4-373")
        );
        assert_eq!(
            with_solus_kernels(empty.clone(), &s, &pk(&["dracut"]), None).compact(),
            empty.compact()
        );
    }

    /// clr-boot-manager's shim and systemd-boot by their fixed names
    /// (Solus): from NVRAM's entry, from the fallback copy of the shim,
    /// from `LoaderInfo`, or from the ESP's files alone; not without
    /// clr-boot-manager installed.
    #[test]
    fn loader_clr_boot_manager() {
        fn base(p: &[Package]) -> Evidence<'_> {
            let esp = [
                "EFI/BOOT/BOOTX64.EFI",
                "EFI/BOOT/fbx64.efi",
                "EFI/com.solus-project/bootloaderx64.efi",
                "EFI/com.solus-project/grubx64.efi",
                "EFI/com.solus-project/mmx64.efi",
                "loader/loader.conf",
            ];
            Evidence {
                uefi: true,
                current_file: None,
                loader_info: None,
                shim_variables: false,
                mbr_codes: vec![],
                boot_disks: vec![],
                packages: p,
                esp_files: esp.iter().map(ToString::to_string).collect(),
                fallback_copy_of: None,
                zbm_images: vec![],
                offline: false,
            }
        }
        let p = &pk(&["clr-boot-manager", "shim-signed", "dracut"]);
        let check = |e: &Evidence<'_>, why: &str| {
            let v = detect_loader(e);
            assert_eq!(
                v.get("name").and_then(Value::as_str),
                Some("systemd-boot"),
                "{}",
                v.compact()
            );
            assert_eq!(
                v.get("via_shim"),
                Some(&Value::Bool(true)),
                "{}",
                v.compact()
            );
            assert_eq!(
                v.get("manager").and_then(Value::as_str),
                Some("clr-boot-manager")
            );
            assert_eq!(
                v.get("shim_package").and_then(Value::as_str),
                Some("shim-signed")
            );
            assert!(
                v.get("evidence").unwrap().compact().contains(why),
                "{}",
                v.compact()
            );
        };
        let mut e = base(p);
        e.current_file = Some("\\EFI\\com.solus-project\\bootloaderx64.efi".into());
        check(
            &e,
            "that is clr-boot-manager's shim (EFI/com.solus-project/bootloaderx64.efi), which loads systemd-boot as EFI/com.solus-project/grubx64.efi",
        );
        // A fresh OVMF store: the removable path, a copy of the shim.
        let mut e = base(p);
        e.current_file = Some("\\EFI\\BOOT\\BOOTX64.EFI".into());
        e.fallback_copy_of = Some("EFI/com.solus-project/bootloaderx64.efi".into());
        check(
            &e,
            "EFI/BOOT/BOOTX64.EFI is a copy of EFI/com.solus-project/bootloaderx64.efi, clr-boot-manager's shim",
        );
        e.loader_info = Some("systemd-boot 257.10".into());
        check(&e, "LoaderInfo says \\\"systemd-boot 257.10\\\"");
        // No BootCurrent: the ESP's files.
        check(
            &base(p),
            "an ESP holds clr-boot-manager's EFI/com.solus-project/grubx64.efi, which is systemd-boot",
        );
        // Without clr-boot-manager, grubx64.efi is GRUB's, and no manager.
        let v = detect_loader(&base(&pk(&["shim-signed"])));
        assert_eq!(v.get("name").and_then(Value::as_str), Some("grub"));
        assert!(v.get("manager").is_none());
    }
}
