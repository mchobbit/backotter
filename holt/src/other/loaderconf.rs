//! What FreeBSD's loader reads before it starts a system: /boot/lua/config.lua's
//! `config.load` over again, on the files of a mounted tree.  Which files
//! those are is itself set in them (`loader_conf_files`, `loader_conf_dirs`,
//! `product_vars`, `local_loader_conf_files`), and the last one to set a
//! variable counts.  /boot may be a file system of its own: read it once all
//! are mounted.

use crate::sys::Sys;
use std::collections::{BTreeMap, BTreeSet};

type Env = BTreeMap<String, String>;

const DEFAULTS: &str = "/boot/defaults/loader.conf";
/// What `DEFAULTS` sets, for a system without that file.
const USUAL: [(&str, &str); 4] = [
    ("loader_conf_files", "/boot/device.hints /boot/loader.conf"),
    ("loader_conf_dirs", "/boot/loader.conf.d"),
    ("local_loader_conf_files", "/boot/loader.conf.local"),
    ("nextboot_conf", "/boot/nextboot.conf"),
];
/// The variables that name more to read.
const LISTS: [&str; 5] = [
    "loader_conf_files",
    "loader_conf_dirs",
    "local_loader_conf_files",
    "nextboot_conf",
    "product_vars",
];
/// The variables that say where the root is.
pub(crate) const ROOTS: [&str; 4] = ["vfs.root.mountfrom", "rootdev", "currdev", "uefi_rootdev"];
/// The loader's commands that neither change its variables nor choose what
/// starts (loader.efi(8), loader_simp(8)); `set` and `unset` are told apart.
const HARMLESS: [&str; 33] = [
    "?",
    "autoboot",
    "bcachestat",
    "biosmem",
    "crc",
    "disable-module",
    "echo",
    "efi-autoresizecons",
    "enable-module",
    "gop",
    "heap",
    "help",
    "load",
    "ls",
    "lsdev",
    "lsefi",
    "lsmod",
    "lszfs",
    "map-vdisk",
    "memmap",
    "mode",
    "more",
    "pcibios",
    "pciroots",
    "pnpautoload",
    "pnpload",
    "pnpmatch",
    "pnpscan",
    "show",
    "smap",
    "staging_slop",
    "toggle-module",
    "unload",
];

/// The loader's variables after its files are read.
pub(crate) struct Loader {
    /// One for each order that a directory's files can be read in, as far as
    /// it matters: each of them the last.
    ends: Vec<Env>,
    /// What this can't follow, in words.
    pub unsure: BTreeSet<String>,
}

/// One reading of the files.
struct Reading<'a> {
    sys: &'a Sys,
    env: Env,
    done: BTreeSet<String>,
    unsure: BTreeSet<String>,
    /// The file that is read last in its directory.
    last: Option<&'a str>,
    /// Those of the directories.
    in_dirs: Vec<String>,
    /// The variables when `autoboot` started the PC, and what said so.
    started: Option<(String, Env)>,
}

/// L as config.lua's patterns take it: `name="value"` or `name=word`, and
/// maybe a comment; it skips any other line.
fn assignment(l: &str) -> Option<(&str, &str)> {
    let word = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    let (k, v) = l.split_once('=')?;
    let (k, v) = (k.trim(), v.trim_start());
    if !k.starts_with(|c: char| c.is_ascii_alphanumeric()) || !k.chars().all(word) {
        return None;
    }
    let (v, rest) = match v.strip_prefix('"') {
        Some(r) => r.split_once('"')?,
        None => v.split_at(v.find(|c| !word(c)).filter(|n| *n > 0).or_else(|| {
            let all = !v.is_empty() && v.chars().all(word);
            all.then_some(v.len())
        })?),
    };
    let rest = rest.trim();
    (rest.is_empty() || rest.starts_with('#')).then_some((k, v))
}

/// Whether the loaders don't agree on L, a line that matters here: up to
/// FreeBSD 14.3, and `MidnightBSD`'s, a value goes on to the line's last quote,
/// since 15.0 to the next one.
fn two_ways(l: &str) -> bool {
    let k = l.split_once('=').map_or("", |(k, _)| k.trim());
    let command = ["_before", "_after", "_error"];
    l.matches('"').count() > 2
        && (k == "exec"
            || ROOTS.contains(&k)
            || LISTS.contains(&k)
            || command.iter().any(|c| k.ends_with(c)) && !k.starts_with('#'))
}

/// The words of a list: its names are printable ASCII.
fn names(list: &str) -> impl Iterator<Item = &str> {
    list.split(|c: char| !c.is_ascii_graphic())
        .filter(|n| !n.is_empty())
}

impl Reading<'_> {
    /// V with its `\x`, `$name` and `${name}`; None: it has a variable that
    /// no file sets.
    fn value(&self, v: &str) -> Option<String> {
        let mut out = String::new();
        let mut rest = v;
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            match c {
                '\\' => {
                    let c = rest.chars().next()?;
                    out.push(c);
                    rest = &rest[c.len_utf8()..];
                }
                '$' => {
                    let name;
                    if let Some(r) = rest.strip_prefix('{') {
                        (name, rest) = r.split_once('}')?;
                    } else {
                        let word = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
                        let n = rest.find(|c| !word(c)).unwrap_or(rest.len());
                        (name, rest) = rest.split_at(n);
                    }
                    out += self.env.get(name)?;
                }
                c => out.push(c),
            }
        }
        Some(out)
    }

    fn parse(&mut self, file: &str, text: &str) {
        for l in text.lines().filter(|l| two_ways(l)) {
            self.unsure.insert(format!(
                "{file} has a line with more than two quotes, which not every version of the loader reads alike ({})",
                l.trim()
            ));
        }
        for (k, v) in text.lines().filter_map(assignment) {
            if k == "exec" {
                self.command(file, v);
                continue;
            }
            let set = self.value(v);
            if set.is_none() && LISTS.contains(&k) {
                self.unsure.insert(format!(
                    "{file} sets {k} to {v}, by a variable of the loader"
                ));
            }
            self.env
                .insert(k.to_string(), set.unwrap_or_else(|| v.to_string()));
        }
    }

    /// The command C of the loader, which BY has.
    fn command(&mut self, by: &str, c: &str) {
        let mut words = c.split_whitespace();
        let cmd = words.next().unwrap_or("");
        let (k, v) = words
            .next()
            .map_or(("", ""), |w| w.split_once('=').unwrap_or((w, "")));
        let sure = match cmd {
            // (`"` and `'` can make one word of several.)
            "set" | "unset" => {
                let plain = !k.contains(['$', '\\', '\'', '"']);
                plain && !ROOTS.contains(&k) && !LISTS.contains(&k)
            }
            _ => cmd.is_empty() || HARMLESS.contains(&cmd),
        };
        if !sure {
            self.unsure
                .insert(format!("{by} runs a command of the loader ({c})"));
        } else if cmd.ends_with("set") {
            let v = self.value(v).unwrap_or_else(|| v.to_string());
            self.env.insert(k.to_string(), v);
        } else if cmd == "autoboot" && self.started.is_none() {
            self.started = Some((by.to_string(), self.env.clone()));
        }
    }

    /// The commands that go with the loading of a module, NAME_before,
    /// NAME_after and NAME_error: run once all files are read, if
    /// NAME_load is yes.
    fn modules(&mut self) {
        let on = |(k, v): (&String, &String)| {
            let name = k.strip_suffix("_load")?;
            v.eq_ignore_ascii_case("yes").then(|| name.to_string())
        };
        let names: Vec<String> = self.env.iter().filter_map(on).collect();
        for name in names {
            for when in ["before", "error", "after"] {
                let k = format!("{name}_{when}");
                if let Some(c) = self.env.get(&k).cloned() {
                    self.command(&k, &c);
                }
            }
        }
        if let Some((by, then)) = &self.started
            && ROOTS.iter().any(|k| then.get(*k) != self.env.get(*k))
        {
            self.unsure.insert(format!(
                "{by} starts it (autoboot) before all of the loader's files are read"
            ));
        }
    }

    /// The files that the variable K lists.
    fn listed(&mut self, k: &str) {
        for f in names(&self.env.get(k).cloned().unwrap_or_default()) {
            self.file(f);
        }
    }

    /// config.lua's `readConf`, but for what only the first file does.
    fn file(&mut self, file: &str) {
        let file = &format!("/{}", file.trim_start_matches('/'))[..];
        if self.done.contains(file) {
            return;
        }
        self.env.remove("loader_conf_files");
        if file.ends_with(".lua") && self.sys.is_file(file) {
            self.unsure
                .insert(format!("{file} is a program of the loader's"));
        } else if let Some(text) = self.sys.read(file) {
            self.parse(file, &text);
        }
        self.done.insert(file.to_string());
        self.listed("loader_conf_files");
    }

    fn all(&mut self) {
        if self.sys.is_file(DEFAULTS) {
            self.file(DEFAULTS);
        } else {
            for (k, v) in USUAL {
                self.env.insert(k.into(), v.into());
            }
            self.listed("loader_conf_files");
        }
        let mut dirs = self
            .env
            .get("loader_conf_dirs")
            .cloned()
            .unwrap_or_default();
        dirs += &self.product_dirs();
        for dir in names(&dirs) {
            let mut files: Vec<String> = self
                .sys
                .list(dir)
                .iter()
                .filter(|f| f.ends_with(".conf"))
                .map(|f| format!("{dir}/{f}"))
                .filter(|f| self.sys.is_file(f))
                .collect();
            files.sort_by_key(|f| (self.last == Some(f), f.clone()));
            for f in &files {
                self.file(f);
            }
            self.in_dirs.append(&mut files);
        }
        self.listed("local_loader_conf_files");
        self.modules();
    }

    /// The directories of this PC's model: `product_vars` names variables
    /// such as smbios.system.product, which the loader of the running system,
    /// on the same PC, has set too.
    fn product_dirs(&mut self) -> String {
        let vars = self.env.get("product_vars").cloned().unwrap_or_default();
        if vars.trim().is_empty() {
            return String::new();
        }
        let Some(kenv) = self.sys.run("kenv", &[]) else {
            self.unsure
                .insert("which files are for this model of PC (product_vars) isn't known".into());
            return String::new();
        };
        let of = |var: &str| {
            let here = || {
                let l = kenv
                    .lines()
                    .find_map(|l| l.strip_prefix(var)?.strip_prefix("=\""));
                l.and_then(|v| v.strip_suffix('"')).map(str::to_string)
            };
            self.env.get(var).cloned().or_else(here)
        };
        let dirs = vars.split_whitespace().filter_map(of);
        dirs.map(|p| format!(" /boot/loader.conf.d/{p}")).collect()
    }
}

/// Reads all, from the variables FIRST that the loader has before.
pub(crate) fn read(sys: &Sys, first: &[(String, String)]) -> Loader {
    let one = |last: Option<&str>| {
        let mut r = Reading {
            sys,
            env: first.iter().cloned().collect(),
            done: BTreeSet::new(),
            unsure: BTreeSet::new(),
            last,
            in_dirs: Vec::new(),
            started: None,
        };
        r.all();
        (r.env, r.unsure, r.in_dirs)
    };
    let (env, mut unsure, files) = one(None);
    let mut ends = vec![env];
    for f in files.iter().filter(|_| files.len() > 1) {
        let (env, more, _) = one(Some(f));
        ends.push(env);
        unsure.extend(more);
    }
    Loader { ends, unsure }
}

impl Loader {
    /// What the variable K is set to; None too when that is nothing.
    ///
    /// # Errors
    ///
    /// When it depends on the order of a directory's files, in words: the
    /// loader reads them in the order the directory has them.
    pub fn get(&self, k: &str) -> Result<Option<String>, String> {
        let all: BTreeSet<&str> = self
            .ends
            .iter()
            .map(|e| e.get(k).map_or("", String::as_str))
            .collect();
        if all.len() > 1 {
            let words = all.iter().map(|v| if v.is_empty() { "nothing" } else { v });
            return Err(format!(
                "the files of /boot/loader.conf.d (or of another loader_conf_dirs) set {k} to {}, and the loader reads them in no fixed order",
                words.collect::<Vec<_>>().join(" and ")
            ));
        }
        let v = all.into_iter().next().unwrap_or("");
        Ok((!v.is_empty()).then(|| v.to_string()))
    }

    /// The variables of the next start alone: with /boot/nextboot.conf
    /// (nextboot(8)), unless that has had its turn.
    pub fn next(&self, sys: &Sys) -> Option<Self> {
        let get = |k: &str| self.get(k).ok().flatten();
        let enable = get("nextboot_enable");
        if enable.as_deref() == Some("NO") {
            return None;
        }
        let file = get("nextboot_conf")?;
        let text = sys.read(&file)?;
        if enable.is_none() && text.starts_with("nextboot_enable=\"NO\"") {
            return None;
        }
        let mut r = Reading {
            sys,
            env: self.ends[0].clone(),
            done: BTreeSet::new(),
            unsure: BTreeSet::new(),
            last: None,
            in_dirs: Vec::new(),
            started: None,
        };
        r.parse(&file, &text);
        r.modules();
        Some(Self {
            ends: vec![r.env],
            unsure: r.unsure,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const FROM: &str = "vfs.root.mountfrom";
    /// FreeBSD 15.1's own, its lines that matter here.
    const REAL: &str = "exec=\"echo Loading /boot/defaults/loader.conf\"\nkernel=\"kernel\"\t\t# /boot sub-directory containing kernel and modules\nkernel_options=\"\"\t# Flags to be passed to the kernel\nloader_conf_files=\"/boot/device.hints /boot/loader.conf\"\nloader_conf_dirs=\"/boot/loader.conf.d\"\nlocal_loader_conf_files=\"/boot/loader.conf.local\"\nnextboot_conf=\"/boot/nextboot.conf\"\n#rootdev=\"disk1s1a\"\t\t# Set the root filesystem\n";

    /// The loader's variables with FILES, the kernel's environment KENV.
    fn with(name: &str, kenv: &str, files: &[(&str, &str)]) -> (Tree, Sys) {
        let t = Tree::new(name);
        for (f, text) in files {
            t.file(f, text);
        }
        let run = FakeRunner::default().with("kenv", kenv);
        let sys = Sys::new(t.root(), Box::new(run), true);
        (t, sys)
    }

    #[test]
    fn a_line_is_taken_as_the_loader_does() {
        for (l, is) in [
            ("a.b-c_d=\"x y\" # why", Some(("a.b-c_d", "x y"))),
            ("  a = word", Some(("a", "word"))),
            ("a=\"\"", Some(("a", ""))),
            // Malformed: the loader says so and goes on.
            ("vfs.root.mountfrom=zfs:tank/x", None),
            ("a=\"x\" y", None),
            ("a=", None),
            ("#a=\"x\"", None),
            ("a b=\"x\"", None),
        ] {
            assert_eq!(assignment(l), is, "{l}");
        }
    }

    /// Every way that a file names another one.
    #[test]
    fn all_files_are_followed_in_order() {
        let set = |v: &str| format!("{FROM}=\"{v}\"\n");
        let kenv = "smbios.system.product=\"ThinkPad X13\"\nsmbios.system.maker=\"Y\"\n";
        let mut files: Vec<(&str, String)> = vec![
            (DEFAULTS, REAL.into()),
            (
                "/boot/loader.conf",
                format!(
                    "loader_conf_files=\"/boot/mine.conf\"\nlocal_loader_conf_files=\"/etc/last.conf\"\nproduct_vars=\"smbios.system.product none\"\n{}",
                    set("1")
                ),
            ),
        ];
        // Each is read after the ones before it.
        for (f, v) in [
            ("/boot/mine.conf", "2"),
            ("/boot/loader.conf.d/a.conf", "3"),
            ("/boot/loader.conf.d/ThinkPad/b.conf", "4"),
            ("/etc/last.conf", "5"),
        ] {
            let on = |files: &[(&str, String)]| {
                let files: Vec<(&str, &str)> = files.iter().map(|(f, t)| (*f, &t[..])).collect();
                let (_t, sys) = with("loader-order", kenv, &files);
                let l = read(&sys, &[]);
                assert_eq!(l.unsure.len(), 0, "{:?}", l.unsure);
                l.get(FROM).unwrap().unwrap()
            };
            files.push((f, set(v)));
            assert_eq!(on(&files), v, "{f}");
        }
    }

    #[test]
    fn what_cannot_be_followed_is_said() {
        for (text, what) in [
            ("exec=\"set rootdev=disk1p2\"\n", "set rootdev=disk1p2"),
            (
                "exec=\"set loader_conf_files=/boot/x\"\n",
                "set loader_conf_files=/boot/x",
            ),
            ("exec=\"include /boot/x\"\n", "include /boot/x"),
            // One value up to FreeBSD 14.3, a malformed line since.
            (
                "exec=\"set vfs.root.mountfrom=\\\"zfs:a\\\"\"\n",
                "more than two quotes",
            ),
            (" rootdev = \"disk1p2\" # \"b\"\n", "more than two quotes"),
            (
                "loader_conf_files=\"/boot/a\" \"/boot/b\"\n",
                "more than two quotes",
            ),
            ("a_before=\"set b=\\\"c\\\"\"\n", "more than two quotes"),
            ("a_after=\"set b=\\\"c\\\"\"\n", "more than two quotes"),
            ("a_error=\"set b=\\\"c\\\"\"\n", "more than two quotes"),
            (
                "exec=\"autoboot 3\"\nvfs.root.mountfrom=\"zfs:a\"\n",
                "/boot/loader.conf starts it (autoboot)",
            ),
            (
                "a_before=\"set currdev=disk1p2\"\na_load=\"YES\"\n",
                "a_before runs a command of the loader (set currdev=disk1p2)",
            ),
            (
                "a_load=\"yes\"\na_after=\"set currdev=disk1p2\"\n",
                "a_after runs",
            ),
            (
                "a_load=\"YES\"\na_error=\"boot other\"\n",
                "a_error runs a command of the loader (boot other)",
            ),
            (
                "loader_conf_files=\"/boot/x.lua\"\n",
                "/boot/x.lua is a program",
            ),
            (
                "loader_conf_files=\"/boot/${mine}.conf\"\n",
                "/boot/${mine}.conf",
            ),
        ] {
            let (_t, sys) = with(
                "loader-unsure",
                "",
                &[
                    (DEFAULTS, REAL),
                    ("/boot/loader.conf", text),
                    ("/boot/x.lua", "x"),
                ],
            );
            let l = read(&sys, &[]);
            assert_eq!(l.unsure.len(), 1, "{:?}", l.unsure);
            assert!(l.unsure.iter().all(|u| u.contains(what)), "{:?}", l.unsure);
        }
        // Commands that choose nothing, and those of a module that stays out.
        let text = "exec=\"set hw.foo=1\"\nexec=\"autoboot 3\"\nexec=\"lsdev\"\nexec=\"unset hw.bar\"\na_load=\"YES\"\na_before=\"set b=2\"\nc_load=\"NO\"\nc_before=\"set currdev=disk1p2\"\nd=\"\\\"e\\\"\"\n#exec=\"set \\\"f\\\"\"\n# a_before=\"\" \"\"\n";
        let (_t, sys) = with(
            "loader-exec",
            "",
            &[(DEFAULTS, REAL), ("/boot/loader.conf", text)],
        );
        let l = read(&sys, &[]);
        assert_eq!(l.unsure.len(), 0, "{:?}", l.unsure);
        assert_eq!(l.get("hw.foo").unwrap().as_deref(), Some("1"));
        assert_eq!(l.get("b").unwrap().as_deref(), Some("2"));
        // Three files, of which the middle one differs.
        let d = |n: u8| format!("/boot/loader.conf.d/{n}.conf");
        let (a, b, c) = (d(1), d(2), d(3));
        let (x, y) = ("a=\"x\"\n", "a=\"y\"\n");
        let (_t, sys) = with(
            "loader-dirs",
            "",
            &[(DEFAULTS, REAL), (&a, x), (&b, y), (&c, x)],
        );
        let why = read(&sys, &[]).get("a").unwrap_err();
        assert!(why.contains("set a to x and y"), "{why}");
        // The loader's own variables: a file's count more; a `$` finds them.
        let first = [
            ("a".to_string(), "1".to_string()),
            ("b".to_string(), "2".to_string()),
        ];
        let (_t, sys) = with(
            "loader-first",
            "",
            &[("/boot/loader.conf", "a=\"${b}\\$3\"\n")],
        );
        let l = read(&sys, &first);
        assert_eq!(l.get("a").unwrap().as_deref(), Some("2$3"));
        assert_eq!(l.get("b").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn nextboot_counts_once() {
        let next = |first: Option<&str>, text: &str| {
            let (_t, sys) = with(
                "loader-next",
                "",
                &[(DEFAULTS, REAL), ("/boot/nextboot.conf", text)],
            );
            let first: Vec<_> = first
                .iter()
                .map(|v| ("nextboot_enable".to_string(), (*v).to_string()))
                .collect();
            let l = read(&sys, &first);
            assert_eq!(l.get("a"), Ok(None));
            l.next(&sys).and_then(|n| n.get("a").unwrap())
        };
        // As nextboot(8) writes it on UFS, and the loader when it was read.
        assert_eq!(
            next(None, "nextboot_enable=\"YES\"\na=\"x\"\n").as_deref(),
            Some("x")
        );
        assert_eq!(next(None, "nextboot_enable=\"NO\" \na=\"x\"\n"), None);
        // On ZFS the pool has the switch.
        assert_eq!(next(Some("YES"), "a=\"x\"\n").as_deref(), Some("x"));
        assert_eq!(next(Some("NO"), "a=\"x\"\n"), None);
    }
}
