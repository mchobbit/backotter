//! Store systems: NixOS and GNU Guix System, whose whole system is a store
//! of immutable items (/nix/store, /gnu/store), with generations as
//! profiles, the current one at /run/current-system, and the tools only in
//! that profile (docs/design/guix.md, decision 8).  load treats them alike:
//! nothing is rebuilt (each generation's kernel and initrd are store items
//! or copies the restore brings back), nothing runs in the chroot on UEFI
//! (its tools are on PATH only through /run/current-system, which the
//! chroot hasn't), and BIOS GRUB's boot code comes from the store's own
//! GRUB.  A third such system is a row in `SYSTEMS`.
//!
//! The dump side here is Guix's: its packages from the current
//! generation's profile manifest (there is no package database), and
//! boot.store, with each generation's boot parameters and grub.cfg's
//! searches, for load's check that the restored grub.cfg still finds its
//! file systems.  Both are S-expressions, read by `parse_sexps`.  NixOS's
//! dump records neither (its golden plan stays as it is).

use crate::json::{Obj, Value};
use crate::sys::Sys;

/// One store system, as load names and boots it.
#[derive(Debug)]
pub(crate) struct StoreSystem {
    /// os-release's ID.
    pub id: &'static str,
    /// How the plan's notes and problems name it.
    pub name: &'static str,
    /// The store.
    pub store: &'static str,
    /// What the plan calls the store.
    pub store_name: &'static str,
    /// The current system's tool directories (sys.rs's `SYSTEM_PATH` holds
    /// them, so the dump runs btrfs, cryptsetup and efibootmgr from there;
    /// the test that says so is what reads this).
    #[cfg(test)]
    pub profile_bins: &'static [&'static str],
    /// BIOS GRUB: grub-install's path in a GRUB store item (NixOS's store
    /// keeps the GRUB it installed with), or None, where the store has no
    /// GRUB and the source's own boot.img and core.img in
    /// /boot/grub/i386-pc are written by the rescue's grub-bios-setup
    /// (Guix: `guix system init` ran the installer's grub-install, and a
    /// reconfigure's GRUB is garbage-collectable).
    pub grub_install: Option<&'static str>,
    /// The initramfs step's note, on UEFI and on BIOS.
    pub initramfs_uefi: &'static str,
    pub initramfs_bios: &'static str,
    /// UEFI GRUB's note: nothing installed, only the boot entry made.
    pub uefi_grub: &'static str,
    /// BIOS GRUB's note (NixOS's plan has none).
    pub bios_grub: Option<&'static str>,
    /// systemd-boot's note, for a system that can boot by it.
    pub systemd_boot: Option<&'static str>,
    /// Whether load sets the restored UEFI GRUB image's prefix to /boot's
    /// partition number (load/grubprefix.rs): the source's grub-install,
    /// with the ESP on /boot's disk, named that partition by its number in
    /// it ("(,gpt3)/boot/grub", Guix 1.5.0's), and load installs no GRUB
    /// of its own here.  NixOS: not checked on a NixOS image; its plan stays
    /// as its golden has it.
    pub efi_prefix_by_number: bool,
    /// How to have the restored system start without a disk that its initrd
    /// mounts (load/unmakeable.rs): the initrd and /etc/fstab are both built
    /// from its configuration.
    pub without_a_disk: &'static str,
}

pub(crate) const SYSTEMS: &[StoreSystem] = &[
    StoreSystem {
        id: "nixos",
        name: "NixOS",
        store: "/nix/store",
        store_name: "the Nix store",
        #[cfg(test)]
        profile_bins: &["/run/current-system/sw/sbin", "/run/current-system/sw/bin"],
        grub_install: Some("bin/grub-install"),
        initramfs_uefi: "NixOS: each generation's kernel and initrd came back with the restore, where its boot loader's entries name them; nothing to rebuild",
        initramfs_bios: "NixOS: each generation's kernel and initrd are in /boot/kernels, restored with /boot; nothing to rebuild",
        uefi_grub: "NixOS: UEFI GRUB's EFI image and grub.cfg came back with the ESP and /boot; only the boot entry is made",
        bios_grub: None,
        systemd_boot: Some(
            "NixOS: systemd-boot, its loader entries and every generation's kernel and initrd came back with the ESP; only the boot entry is made",
        ),
        efi_prefix_by_number: false,
        without_a_disk: "start a NixOS installer with a network, mount the restored root on /mnt and its /boot (and ESP) below it, take the disk out of its configuration inside `nixos-enter`, and run `nixos-rebuild boot` there (with a flake: `--flake DIR#NAME`)",
    },
    StoreSystem {
        id: "guix",
        name: "Guix System",
        store: "/gnu/store",
        store_name: "the Guix store",
        #[cfg(test)]
        profile_bins: &[
            "/run/current-system/profile/sbin",
            "/run/current-system/profile/bin",
        ],
        grub_install: None,
        initramfs_uefi: GUIX_INITRAMFS,
        initramfs_bios: GUIX_INITRAMFS,
        uefi_grub: "Guix System: UEFI GRUB's EFI image came back with the ESP, and grub.cfg (which names each generation's kernel and initrd in the store) with /; only the boot entry is made, and the image's prefix set to /boot's partition number where it names one",
        bios_grub: Some(
            "Guix System: its store holds no GRUB to install with (guix system init ran the installer's); the source's own boot.img and core.img came back in /boot/grub/i386-pc, and the rescue system's grub-bios-setup writes them to each disk; grub.cfg, which names each generation's kernel and initrd in the store, stays as restored",
        ),
        systemd_boot: None,
        efi_prefix_by_number: true,
        without_a_disk: "start a Guix System installer with a network, mount the restored root on /mnt and its /boot (and ESP) below it, go into it with `chroot` (its manual's \"Chrooting into an existing system\"), take the disk out of its configuration, and run `guix system reconfigure` on that there",
    },
];

const GUIX_INITRAMFS: &str = "Guix System: each generation's kernel and initrd are store items, restored with /, where grub.cfg names them; nothing to rebuild";

/// The store system os-release's ID names, if it is one.
pub(crate) fn system(id: Option<&str>) -> Option<&'static StoreSystem> {
    SYSTEMS.iter().find(|s| Some(s.id) == id)
}

impl StoreSystem {
    /// The shell that sets `g` to the GRUB (a store path, as the chroot
    /// sees it) whose grub-install writes BIOS boot code, or fails saying
    /// there is none: the newest GRUB in the store with an i386-pc
    /// platform, for a system whose store keeps its GRUB (`grub_install`).
    /// NixOS's, kept as its golden plan has it (it sorts by what follows
    /// the first '-' of the whole path, which is in the target's own name:
    /// harmless with one GRUB).
    pub(crate) fn bios_grub_pick(&self, t: &str) -> String {
        // autoreviewed: original kept
        let (st, name) = (self.store, self.store_name);
        let qt = crate::load::shell_quote(t);
        if qt == t {
            format!(
                "g=$(for d in {t}{st}/*-grub-2.*/lib/grub/i386-pc; do d=${{d%/lib/grub/i386-pc}}; echo \"${{d#*-}} ${{d#{t}}}\"; done | sort -V | tail -n 1 | cut -d' ' -f2); [ -n \"$g\" ] || {{ echo 'no BIOS GRUB in {name}' >&2; exit 1; }}"
            )
        } else {
            format!(
                "t={qt}; g=$(for d in \"$t\"{st}/*-grub-2.*/lib/grub/i386-pc; do d=${{d%/lib/grub/i386-pc}}; echo \"${{d#*-}} ${{d#\"$t\"}}\"; done | sort -V | tail -n 1 | cut -d' ' -f2); [ -n \"$g\" ] || {{ echo 'no BIOS GRUB in {name}' >&2; exit 1; }}"
            )
        }
    }
}

// --- S-expressions -------------------------------------------------------------------

/// A datum as Guile writes it, as far as Guix's manifest and boot
/// parameters use them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Sx {
    Str(String),
    Sym(String),
    Num(String),
    Bool(bool),
    List(Vec<Self>),
    /// `#vu8(1 2 3)`: a bytevector (a UUID in boot parameters).
    Bytes(Vec<u8>),
}

impl Sx {
    pub(crate) fn list(&self) -> Option<&[Self]> {
        match self {
            Self::List(items) => Some(items),
            _ => None,
        }
    }

    pub(crate) fn sym(&self) -> Option<&str> {
        match self {
            Self::Sym(name) => Some(name),
            _ => None,
        }
    }

    /// In a list of `(KEY VALUE...)` fields, the values of the first field
    /// named `key`.
    pub(crate) fn field(&self, key: &str) -> Option<&[Self]> {
        self.list()?.iter().find_map(|field| match field.list()? {
            [Self::Sym(name), values @ ..] if name == key => Some(values),
            _ => None,
        })
    }

    /// The text a string, symbol or number stands for, or a
    /// `(string-append ...)` of such (older boot parameters).
    pub(crate) fn text(&self) -> Option<String> {
        // autorewritten
        match self {
            Self::Str(s) | Self::Sym(s) | Self::Num(s) => Some(s.clone()),
            Self::List(items) => match items.split_first()? {
                (Self::Sym(head), parts) if head == "string-append" => {
                    parts.iter().map(Self::text).collect()
                }
                _ => None,
            },
            Self::Bool(_) | Self::Bytes(_) => None,
        }
    }
}

/// Every datum in `text`, until the first that doesn't read (what came
/// before it is kept).  `;` and `#|...|#` comments and `#;DATUM` are
/// skipped; `'X` reads as (quote X); `#(...)` as a list.  A datum nested
/// deeper than 256 (`MAX_DEPTH`) doesn't read either, so a crafted or damaged
/// file can't overflow the stack.
pub(crate) fn parse_sexps(text: &str) -> Vec<Sx> {
    let mut reader = Reader {
        rest: text,
        depth: 0,
    };
    std::iter::from_fn(|| reader.datum()).collect()
}

/// How deeply data may nest (lists, vectors, quotes, `#;`), as in the JSON
/// reader: Guix's manifests and boot parameters stay far below it.
const MAX_DEPTH: usize = 256;

/// What a datum may start with that makes it `(NAME DATUM)`.  `,@` comes
/// before `,`, which would leave the `@` to the datum.
const QUOTES: [(&str, &str); 4] = [
    ("'", "quote"),
    ("`", "quasiquote"),
    (",@", "unquote"),
    (",", "unquote"),
];

struct Reader<'a> {
    /// What is still to be read.  A datum that fails leaves it where the
    /// failure was seen: a `#;` before that datum reads on from there.
    rest: &'a str,
    /// The `datum` calls open now.
    depth: usize,
}

impl<'a> Reader<'a> {
    /// Takes `token` if it comes next, and says whether it did.
    fn eat(&mut self, token: &str) -> bool {
        let after = self.rest.strip_prefix(token);
        self.rest = after.unwrap_or(self.rest);
        after.is_some()
    }

    /// Takes the text up to the first character that is an `end`, or all.
    fn take_until(&mut self, end: impl Fn(char) -> bool) -> &'a str {
        let len = self.rest.find(end).unwrap_or(self.rest.len());
        let (taken, rest) = self.rest.split_at(len);
        self.rest = rest;
        taken
    }

    fn next_char(&mut self) -> Option<char> {
        let mut chars = self.rest.chars();
        let c = chars.next();
        self.rest = chars.as_str();
        c
    }

    /// Skips white space and comments.
    fn skip_space(&mut self) {
        // autorewritten
        loop {
            self.take_until(|c| !c.is_ascii_whitespace());
            if self.eat(";") {
                self.rest = self.rest.split_once('\n').map_or("", |(_, after)| after);
            } else if self.eat("#|") {
                self.rest = self.rest.split_once("|#").map_or("", |(_, after)| after);
            } else if self.eat("#;") {
                self.datum();
            } else {
                return;
            }
        }
    }

    /// The next datum, or None at the end, at a closing bracket (which
    /// stays), at what doesn't read, or past [`MAX_DEPTH`].  Every recursion
    /// in the reader (lists, quotes, `#;`) comes back through here, so the
    /// count holds.
    fn datum(&mut self) -> Option<Sx> {
        // autorewritten
        if self.depth == MAX_DEPTH {
            // The read ends here for good.  None alone wouldn't do that:
            // `#;` drops its datum whether it read or not, and would go on
            // with the commented-out text as the next datum.
            self.rest = "";
            return None;
        }
        self.depth += 1;
        let datum = self.datum_at_depth();
        self.depth -= 1;
        datum
    }

    fn datum_at_depth(&mut self) -> Option<Sx> {
        // autorewritten
        self.skip_space();
        if self.eat("\"") {
            return self.string().map(Sx::Str);
        }
        if self.eat("(") || self.eat("[") || self.eat("#(") {
            return self.items().map(Sx::List);
        }
        if self.eat("#vu8(") {
            let items = self.items()?;
            let byte = |item: &Sx| match item {
                Sx::Num(n) => n.parse().ok(),
                _ => None,
            };
            return items.iter().map(byte).collect::<Option<_>>().map(Sx::Bytes);
        }
        for (mark, name) in QUOTES {
            if self.eat(mark) {
                return Some(Sx::List(vec![Sx::Sym(name.into()), self.datum()?]));
            }
        }
        self.atom()
    }

    /// The items up to the closing bracket, which is taken.  Either kind
    /// closes a list, whichever opened it.
    fn items(&mut self) -> Option<Vec<Sx>> {
        let mut items = Vec::new();
        loop {
            self.skip_space();
            if self.eat(")") || self.eat("]") {
                return Some(items);
            }
            items.push(self.datum()?);
        }
    }

    /// A string, from after its opening quote.
    fn string(&mut self) -> Option<String> {
        // autorewritten
        let mut s = String::new();
        loop {
            s.push_str(self.take_until(|c| c == '"' || c == '\\'));
            if self.next_char()? == '"' {
                return Some(s);
            }
            match self.next_char()? {
                'n' => s.push('\n'),
                't' => s.push('\t'),
                'r' => s.push('\r'),
                'a' => s.push('\x07'),
                '0' => s.push('\0'),
                'x' => s.push(self.hex_escape()?),
                // The string goes on in the next line, after its indent.
                '\n' => {
                    self.take_until(|c| c != ' ' && c != '\t');
                }
                itself => s.push(itself),
            }
        }
    }

    /// The character of a `\xHH;` (R6RS, Guile's write), from after the `x`.
    /// The `;` may be missing.
    fn hex_escape(&mut self) -> Option<char> {
        let digits = self.take_until(|c| !c.is_ascii_hexdigit());
        self.eat(";");
        char::from_u32(u32::from_str_radix(digits, 16).ok()?)
    }

    /// A boolean, number or symbol: all up to white space, a bracket, a `"`
    /// or a `;`.  A `#` ends none: `a#|b|#` is one symbol, without a comment.
    /// None when that is nothing.
    fn atom(&mut self) -> Option<Sx> {
        // autorewritten
        let atom = self.take_until(|c| {
            c.is_ascii_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '"' | ';')
        });
        let unsigned = atom.strip_prefix(['-', '+']).unwrap_or(atom);
        Some(match atom {
            "" => return None,
            "#t" | "#true" => Sx::Bool(true),
            "#f" | "#false" => Sx::Bool(false),
            _ if unsigned.starts_with(|c: char| c.is_ascii_digit()) => Sx::Num(atom.into()),
            _ => Sx::Sym(atom.into()),
        })
    }
}

// --- Guix: the profile manifest ---------------------------------------------------------

/// A manifest's packages (name, version, output, store path), from
/// `(manifest (version 3|4) (packages ((NAME VERSION OUTPUT PATH ...) ...)))`:
/// entries are positional, and whatever follows the path (propagated
/// inputs, search paths, properties) is left alone.  Unknown versions are
/// read the same way.
pub(crate) fn parse_manifest(text: &str) -> Vec<(String, String, String, String)> {
    // autorewritten
    let manifest = parse_sexps(text)
        .into_iter()
        .find(|datum| matches!(datum.list(), Some([Sx::Sym(head), ..]) if head == "manifest"));
    let Some([Sx::List(packages), ..]) = manifest.as_ref().and_then(|m| m.field("packages")) else {
        return Vec::new();
    };
    packages
        .iter()
        .filter_map(|entry| match entry.list()? {
            [
                Sx::Str(name),
                Sx::Str(version),
                Sx::Str(output),
                Sx::Str(path),
                ..,
            ] => Some((name.clone(), version.clone(), output.clone(), path.clone())),
            _ => None,
        })
        .collect()
}

/// Whether the dump's root is a Guix System: a store, Guix's state
/// directory, and a system profile.
pub(crate) fn is_guix(sys: &Sys) -> bool {
    sys.is_dir("/gnu/store") && sys.is_dir("/var/guix") && sys.exists(GUIX_SYSTEM_PROFILE)
}

/// The system profile: a link to system-N-link, itself a link into the store.
pub(crate) const GUIX_SYSTEM_PROFILE: &str = "/var/guix/profiles/system";

/// `abs` with every link followed under the dump's root (a link into the
/// store is absolute, and the dump may run on another system's root).
fn resolve(sys: &Sys, abs: &str) -> Option<String> {
    crate::ostree::resolve(sys, "", abs)
}

/// The current generation's manifest (/var/guix/profiles/system/profile/manifest,
/// resolved under the dump's root, never through /run), as `parse_manifest`
/// has it; empty when it can't be read.
fn system_manifest(sys: &Sys) -> Vec<(String, String, String, String)> {
    resolve(sys, &format!("{GUIX_SYSTEM_PROFILE}/profile/manifest"))
        .and_then(|path| sys.read(&path))
        .map(|text| parse_manifest(&text))
        .unwrap_or_default()
}

/// The current generation's packages, from its profile's manifest.  Each
/// with arch "": the profile has no architecture; an output other than
/// "out" is NAME:OUTPUT, as `guix package -I` prints it.
pub(crate) fn guix_packages(sys: &Sys) -> Vec<crate::boot::Package> {
    // autorewritten
    let mut packages: Vec<_> = system_manifest(sys)
        .into_iter()
        .map(|(name, version, output, _)| {
            let name = match output.as_str() {
                "out" => name,
                _ => format!("{name}:{output}"),
            };
            crate::boot::Package::new(name, version, "")
        })
        .collect();
    packages.sort();
    packages.dedup();
    packages
}

// --- Guix: generations and their boot parameters ------------------------------------------

/// A device as boot parameters write it: a string (a device path or, in
/// --root=, a UUID or label), `(uuid TYPE #vu8(...))`, `(file-system-label
/// "L")`, or #f.  (kind, value): kind "uuid", "label", "device" (a path)
/// or "name" (another string: --root='s UUID or label).
pub(crate) fn device_of(d: &Sx) -> Option<(&'static str, String)> {
    // autorewritten
    if let Sx::Str(s) = d {
        let kind = if s.starts_with('/') { "device" } else { "name" };
        return Some((kind, s.clone()));
    }
    match d.list()? {
        [Sx::Sym(head), args @ ..] if head == "uuid" => {
            let ty = args.first().and_then(Sx::sym).unwrap_or("");
            let uuid = args.iter().find_map(|arg| match arg {
                Sx::Bytes(b) => Some(uuid_text(b, ty)),
                Sx::Str(s) => Some(s.clone()),
                _ => None,
            })?;
            Some(("uuid", uuid))
        }
        [Sx::Sym(head), label, ..] if head == "file-system-label" => Some(("label", label.text()?)),
        _ => None,
    }
}

/// A UUID's bytes as Guix's uuid->string prints them: an iso9660 one (16
/// ASCII digits, its creation time) as 1970-01-01-19-11-33-83, as the
/// ISO's fstab has it; other 16 bytes in DCE form (lower case); 4 bytes,
/// FAT's serial, as fat-uuid->string does (two little-endian halves, high
/// first, upper case: #vu8(171 205 18 52) is 3412-CDAB); anything else as
/// hex.
fn uuid_text(b: &[u8], ty: &str) -> String {
    // autorewritten
    match b.len() {
        16 if ty == "iso9660" && b.iter().all(u8::is_ascii_digit) => {
            let digits = String::from_utf8_lossy(b);
            let (year, rest) = digits.split_at(4);
            let pairs = (0..rest.len()).step_by(2).map(|i| &rest[i..i + 2]);
            let parts: Vec<&str> = std::iter::once(year).chain(pairs).collect();
            parts.join("-")
        }
        16 => crate::bytes::uuid(b),
        4 if matches!(ty, "fat" | "fat32" | "fat16" | "vfat" | "") => {
            format!("{:02X}{:02X}-{:02X}{:02X}", b[3], b[2], b[1], b[0])
        }
        _ => crate::bytes::hex(b),
    }
}

/// The text of the field `key` in `fields`, or null.
fn text_json(fields: &Sx, key: &str) -> Value {
    let text = fields.field(key).and_then(|v| v.first()?.text());
    text.into()
}

/// The device in the field `key` of `fields`, or null.
fn device_json(fields: &Sx, key: &str) -> Value {
    let device = fields.field(key).and_then(|v| device_of(v.first()?));
    device
        .map(|(kind, value)| Obj::new().set("kind", kind).set("value", value))
        .into()
}

/// One generation's boot parameters (its `parameters` file):
/// `(boot-parameters (version 1) (label L) (root-device D) (kernel K)
/// (kernel-arguments (A ...)) (initrd I) (bootloader-name B) (store (device
/// D) (mount-point M) (directory-prefix P) ...) ...)`, version 0 or 1 (or
/// any: the fields are read by name).  In 1.5.0's (version 1) the kernel
/// arguments are only the configuration's own: the root is root-device,
/// and grub.cfg adds root=, gnu.system= and gnu.load=; older ones held
/// --root=, --system= and --load= here.  Fields it lacks are
/// null; the label is `title` here (redaction takes `label` keys for file
/// system labels).
pub(crate) fn parameters_json(text: &str) -> Option<Obj> {
    // autorewritten
    let params = parse_sexps(text)
        .into_iter()
        .find(|d| matches!(d.list(), Some([Sx::Sym(head), ..]) if head == "boot-parameters"))?;
    let store = Sx::List(params.field("store").unwrap_or_default().to_vec());
    let kernel_arguments: Vec<String> = match params.field("kernel-arguments") {
        Some([Sx::List(arguments), ..]) => arguments.iter().filter_map(Sx::text).collect(),
        _ => Vec::new(),
    };
    Some(
        Obj::new()
            .set("version", text_json(&params, "version"))
            .set("title", text_json(&params, "label"))
            .set("root_device", device_json(&params, "root-device"))
            .set("kernel", text_json(&params, "kernel"))
            .set("kernel_arguments", kernel_arguments)
            .set("initrd", text_json(&params, "initrd"))
            .set("bootloader_name", text_json(&params, "bootloader-name"))
            .set("store_device", device_json(&store, "device"))
            .set("store_mount_point", text_json(&store, "mount-point"))
            .set(
                "store_directory_prefix",
                text_json(&store, "directory-prefix"),
            ),
    )
}

/// What grub.cfg's `search` commands look for ({kind: fs-uuid, label or
/// file; value}), and the root every `linux` line names (Guix 1.5.0's
/// `root=`, older Guix's `--root=`; a `UUID=` or `LABEL=` before it is
/// dropped), each once.  Comment lines (`# search --file ...` for the
/// locales) are skipped.
pub(crate) fn grub_cfg_searches(text: &str) -> (Vec<(String, String)>, Vec<String>) {
    // autorewritten
    let mut searches: Vec<(String, String)> = Vec::new();
    let mut roots: Vec<String> = Vec::new();
    for line in text.lines() {
        let words = crate::boot::shell_words(line.trim());
        let Some((command, args)) = words.split_first() else {
            continue;
        };
        if let Some((kind, value)) = searched_for(command, args) {
            if !searches.iter().any(|(k, v)| k == kind && v == value) {
                searches.push((kind.to_string(), value.to_string()));
            }
        }
        if matches!(command.as_str(), "linux" | "linuxefi") {
            for root in args.iter().filter_map(|a| root_arg(a)) {
                if !roots.iter().any(|r| r == root) {
                    roots.push(root.to_string());
                }
            }
        }
    }
    (searches, roots)
}

/// The kind and the value a grub.cfg command searches by, if it is a search.
fn searched_for<'a>(command: &str, args: &'a [String]) -> Option<(&'static str, &'a str)> {
    // autorewritten
    match command {
        "search.fs_uuid" => Some(("fs-uuid", args.first()?)),
        "search.fs_label" => Some(("label", args.first()?)),
        "search.file" => Some(("file", args.first()?)),
        "search" => {
            let has = |long: &str, short: &str| args.iter().any(|a| a == long || a == short);
            let kind = if has("--fs-uuid", "-u") {
                "fs-uuid"
            } else if has("--label", "-l") {
                "label"
            } else {
                "file"
            };
            Some((kind, args.iter().rfind(|a| !a.starts_with('-'))?))
        }
        _ => None,
    }
}

/// The root a kernel argument names: `root=R` (Guix 1.5.0) or `--root=R`
/// (older), R without a `UUID=` or `LABEL=` prefix.
pub(crate) fn root_arg(a: &str) -> Option<&str> {
    let root = a.strip_prefix("--").unwrap_or(a).strip_prefix("root=")?;
    let name = root
        .strip_prefix("UUID=")
        .or_else(|| root.strip_prefix("LABEL="))
        .unwrap_or(root);
    (!name.is_empty()).then_some(name)
}

/// The partition grub-install's BIOS core.img (/boot/grub/i386-pc/core.img)
/// names by number in its prefix ("gpt3" of "(,gpt3)/@/boot/grub",
/// load/grubprefix.rs `core_prefix`): load writes that core.img back as it
/// is (the store holds no GRUB), so a layout that numbers /boot/grub's
/// partition otherwise would stop in grub rescue, and load refuses it
/// (load/commands.rs, the store BIOS arm).  None without a core.img, or
/// when its prefix names no partition by number ("($root)/...", after a
/// search); one that can't be read, or not as GRUB's, is a warning.
fn core_img_part(sys: &Sys) -> Option<String> {
    // autorewritten
    let path = "/boot/grub/i386-pc/core.img";
    let image = sys.read_or_why(path).unwrap_or_else(|why| {
        sys.warn(format!("Guix: {path} can't be read ({why}), so the partition number GRUB finds /boot/grub by can't be told: load can't refuse a layout that numbers that partition otherwise, where GRUB would stop in grub rescue"));
        None
    })?;
    let prefix = crate::load::grubprefix::core_prefix(&image).unwrap_or_else(|e| {
        sys.warn(format!("Guix: {path}: {e}"));
        None
    })?;
    crate::load::grubprefix::numbered_partition(&prefix)
}

/// N in `system-N-link`.
fn generation_number(name: &str) -> Option<u64> {
    name.strip_prefix("system-")?
        .strip_suffix("-link")?
        .parse()
        .ok()
}

/// boot.store on Guix System (None elsewhere): the store, the system
/// profile, the current generation's number, each generation's boot
/// parameters, the current generation's GRUB, whether /boot/grub/i386-pc
/// holds the boot.img and core.img grub-install wrote there (what load's
/// grub-bios-setup writes to the new disk), and /boot/grub/grub.cfg's
/// searches and the roots its `linux` lines name.
pub(crate) fn guix_json(sys: &Sys) -> Option<Value> {
    // autorewritten
    if !is_guix(sys) {
        return None;
    }
    // The profile's own link, not what it leads to in the end: that is in
    // the store, and has no number.
    let current = sys
        .readlink(GUIX_SYSTEM_PROFILE)
        .and_then(|link| generation_number(link.rsplit('/').next()?));
    let generations = generations_json(sys);
    let grub = bios_grub(sys);
    // Before core_img_part, whose warnings are the last.
    let grub_cfg = grub_cfg_json(sys);
    Some(
        Obj::new()
            .set("system", "guix")
            .set("store", "/gnu/store")
            .set("profile", GUIX_SYSTEM_PROFILE)
            .set("current", current)
            .set("generations", generations)
            .set("grub", grub)
            .set("boot_img", sys.is_file("/boot/grub/i386-pc/boot.img"))
            .set("core_img", sys.is_file("/boot/grub/i386-pc/core.img"))
            .set("core_img_part", core_img_part(sys))
            .set("grub_cfg", grub_cfg)
            .build(),
    )
}

/// Each generation, by number: the store item its link names, and its boot
/// parameters.  A warning for one whose parameters can't be read.
fn generations_json(sys: &Sys) -> Vec<Value> {
    // autorewritten
    let mut links: Vec<(u64, String)> = sys
        .list("/var/guix/profiles")
        .into_iter()
        .filter_map(|name| Some((generation_number(&name)?, name)))
        .collect();
    links.sort();
    links
        .into_iter()
        .map(|(number, name)| {
            let link = format!("/var/guix/profiles/{name}");
            // Followed first, then read: the order in which the dump looks at
            // the system is fixed.
            let dir = resolve(sys, &link);
            let mut generation = Obj::new()
                .set("number", number)
                .set("system", sys.readlink(&link));
            let parameters = dir
                .and_then(|dir| sys.read(&format!("{dir}/parameters")))
                .and_then(|text| parameters_json(&text));
            if let Some(parameters) = parameters {
                generation.0.extend(parameters.0);
            } else {
                sys.warn(format!("Guix: {link}'s boot parameters can't be read"));
                generation.put("parameters", Value::Null);
            }
            generation.build()
        })
        .collect()
}

/// The current generation's GRUB: the store path of its manifest's
/// `grub-pc`, `grub` or `grub-efi`, when that has an i386-pc platform (an
/// installed system's profile may list none, nor its store hold one).
fn bios_grub(sys: &Sys) -> Option<String> {
    system_manifest(sys)
        .into_iter()
        .find(|(name, _, output, path)| {
            matches!(name.as_str(), "grub-pc" | "grub" | "grub-efi")
                && output == "out"
                && sys.is_dir(&format!("{path}/lib/grub/i386-pc"))
        })
        .map(|(_, _, _, path)| path)
}

fn grub_cfg_json(sys: &Sys) -> Option<Value> {
    // autorewritten
    let path = "/boot/grub/grub.cfg";
    let text = sys.read(&resolve(sys, path)?)?;
    let (searches, roots) = grub_cfg_searches(&text);
    let searches: Vec<Obj> = searches
        .into_iter()
        .map(|(kind, value)| Obj::new().set("kind", kind).set("value", value))
        .collect();
    Some(
        Obj::new()
            .set("path", path)
            .set("searches", searches)
            .set("roots", roots)
            .build(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    fn sym(s: &str) -> Sx {
        Sx::Sym(s.into())
    }
    fn string(s: &str) -> Sx {
        Sx::Str(s.into())
    }
    fn num(s: &str) -> Sx {
        Sx::Num(s.into())
    }
    fn list<const N: usize>(items: [Sx; N]) -> Sx {
        Sx::List(items.into())
    }

    #[test]
    fn table() {
        // autorewritten
        let nix = system(Some("nixos")).unwrap();
        let guix = system(Some("guix")).unwrap();
        assert_eq!((nix.store, guix.store), ("/nix/store", "/gnu/store"));
        assert_eq!(nix.grub_install, Some("bin/grub-install"));
        assert!(guix.grub_install.is_none());
        assert!(guix.efi_prefix_by_number && !nix.efi_prefix_by_number);
        for id in [None, Some(""), Some("debian"), Some("NixOS")] {
            assert!(system(id).is_none(), "{id:?}");
        }
        for d in SYSTEMS.iter().flat_map(|s| s.profile_bins) {
            assert!(
                crate::sys::SYSTEM_PATH.split(':').any(|p| p == *d),
                "{d} isn't on the dump's PATH"
            );
        }
    }

    /// A target the shell takes as it is stands bare in the command; any
    /// other is quoted once, and the rest names it "$t".
    #[test]
    fn bios_grub_pick_quotes_the_target() {
        // autorewritten
        let nix = system(Some("nixos")).unwrap();
        let bare = nix.bios_grub_pick("/mnt/bko-target");
        assert_eq!(
            bare,
            r#"g=$(for d in /mnt/bko-target/nix/store/*-grub-2.*/lib/grub/i386-pc; do d=${d%/lib/grub/i386-pc}; echo "${d#*-} ${d#/mnt/bko-target}"; done | sort -V | tail -n 1 | cut -d' ' -f2); [ -n "$g" ] || { echo 'no BIOS GRUB in the Nix store' >&2; exit 1; }"#
        );
        let hostile = "/mnt/new d'isk\"$HOME`id`\nz";
        for t in ["", hostile] {
            let quoted = crate::load::shell_quote(t);
            assert_eq!(
                nix.bios_grub_pick(t),
                format!("t={quoted}; {}", bare.replace("/mnt/bko-target", "\"$t\""))
            );
        }
        let shell = nix.bios_grub_pick(hostile);
        assert!(!shell.contains(hostile), "{shell}");
        let sh = std::process::Command::new("sh")
            .args(["-n", "-c", &shell])
            .status();
        assert!(sh.unwrap().success(), "{shell}");
    }

    #[test]
    fn reader() {
        // autorewritten
        assert_eq!(
            parse_sexps(
                "; a comment\n(a \"b\\\"c\\x41;\" 12 -3 #t #f #vu8(1 255) #(x y) 'q [z]) #| block |# #;(skipped) last",
            ),
            [
                list([
                    sym("a"),
                    string("b\"cA"),
                    num("12"),
                    num("-3"),
                    Sx::Bool(true),
                    Sx::Bool(false),
                    Sx::Bytes(vec![1, 255]),
                    list([sym("x"), sym("y")]),
                    list([sym("quote"), sym("q")]),
                    list([sym("z")]),
                ]),
                sym("last"),
            ]
        );
        // What doesn't read ends the list; what came before stays.
        for broken in ["(b", ")", "]", "'", "\"b", "#(b", "(b \"c)", "#vu8(1"] {
            let text = format!("(a) {broken}");
            assert_eq!(parse_sexps(&text), [list([sym("a")])], "{text}");
        }
        assert!(parse_sexps("").is_empty());
    }

    #[test]
    fn atoms() {
        // autorewritten
        for t in [
            "+", "-", "--5", ".5", ".", "#", "#:key", "a'b", "a,b", "a#", "a|b",
        ] {
            assert_eq!(parse_sexps(t), [sym(t)]);
        }
        // White space is ASCII's: a vertical tab or no-break space isn't.
        for t in ["\u{b}a", "a\u{b}b", "a\u{a0}b"] {
            assert_eq!(parse_sexps(t), [sym(t)]);
        }
        assert_eq!(
            parse_sexps("a\tb\u{c}c\r\nd"),
            ["a", "b", "c", "d"].map(sym)
        );
        for t in ["0", "+5", "1.5.0", "-3x", "1+"] {
            assert_eq!(parse_sexps(t), [num(t)]);
        }
        assert_eq!(parse_sexps("#true #false"), [true, false].map(Sx::Bool));
        // What ends an atom without a space.
        assert_eq!(parse_sexps("\"a\"b;c"), [string("a"), sym("b")]);
        assert_eq!(parse_sexps("a\"b\""), [sym("a"), string("b")]);
        assert_eq!(parse_sexps("a(b)c"), [sym("a"), list([sym("b")]), sym("c")]);
        assert_eq!(parse_sexps("#[a]"), [sym("#"), list([sym("a")])]);
        assert_eq!(parse_sexps("#u8(1)"), [sym("#u8"), list([num("1")])]);
        // Either bracket closes either kind.
        assert_eq!(parse_sexps("[a) (b]"), [list([sym("a")]), list([sym("b")])]);
        for (mark, name) in [
            ("'", "quote"),
            ("`", "quasiquote"),
            (",", "unquote"),
            (",@", "unquote"),
        ] {
            let want = [list([sym(name), sym("x")]), sym("y")];
            assert_eq!(parse_sexps(&format!("{mark}x y")), want, "{mark}");
        }
    }

    #[test]
    fn strings() {
        // autorewritten
        for (written, text) in [
            (r"\n\t\r\a\0", "\n\t\r\u{7}\0"),
            (r"\\ \X \é", "\\ X é"),
            // Every hex digit is the character's; its `;` may be missing.
            (r"\x41;B", "AB"),
            (r"\x41BC-", "\u{41bc}-"),
            // A line continued, less the next one's indent.
            ("a\\\n \t b", "ab"),
            ("a\\\n\nb", "a\nb"),
            ("a\\\r\n b", "a\r\n b"),
            ("(a) ; #| é", "(a) ; #| é"),
        ] {
            let quoted = format!("\"{written}\"");
            assert_eq!(parse_sexps(&quoted), [string(text)], "{written:?}");
        }
        for bad in [r"\x;", r"\xg", r"\xD800;", r"\x110000;", r"\x100000041;"] {
            assert!(parse_sexps(&format!("\"{bad}\"")).is_empty(), "{bad}");
        }
        assert!(parse_sexps("\"a\\").is_empty());
    }

    #[test]
    fn bytevectors() {
        // autorewritten
        let bytes = |b: &[u8]| [Sx::Bytes(b.into())];
        assert_eq!(parse_sexps("#vu8()"), bytes(&[]));
        assert_eq!(
            parse_sexps("#vu8(0 +5 007 #;x 255]"),
            bytes(&[0, 5, 7, 255])
        );
        for item in ["300", "256", "-1", "1.0", "a", "\"1\"", "(1)"] {
            assert!(parse_sexps(&format!("#vu8(1 {item})")).is_empty(), "{item}");
        }
    }

    #[test]
    fn comments() {
        // autorewritten
        for (text, want) in [
            // Block comments don't nest, and an open one runs to the end.
            ("#| a #| b |# c", vec!["c"]),
            ("#||#a", vec!["a"]),
            ("a #|# b", vec!["a"]),
            ("a #| b |", vec!["a"]),
            ("a ;b\nc ;d", vec!["a", "c"]),
            ("#;a b", vec!["b"]),
            ("#;#;a b c", vec!["c"]),
            ("a #;", vec!["a"]),
            // Of a datum that doesn't read, `#;` drops what was looked at.
            ("#;#vu8(1 300) x", vec!["x"]),
            (r#"#;"\xZZ" x"#, vec!["ZZ"]),
            (r#"#;"\xD800; b" c"#, vec!["b"]),
        ] {
            let want: Vec<Sx> = want.into_iter().map(sym).collect();
            assert_eq!(parse_sexps(text), want, "{text}");
        }
        // A closing bracket is seen there, but not taken.
        assert_eq!(parse_sexps("(a #;) b"), [list([sym("a")]), sym("b")]);
        assert_eq!(parse_sexps("(#;' ) c"), [list([]), sym("c")]);
    }

    #[test]
    fn sexps_nesting_is_bounded() {
        // autorewritten
        // RustAudit1 H1-05: deep nesting ends the read instead of the stack.
        for open in ["(", "[", "#(", "'", "#;", "#vu8("] {
            let text = format!("{}x", open.repeat(1 << 19));
            assert!(parse_sexps(&text).is_empty(), "{open}");
        }
        let nested = |n: usize, inner: &str| format!("{}{inner}{}", "(".repeat(n), ")".repeat(n));
        // Data beside each other don't nest.
        assert_eq!(parse_sexps(&"(x) ".repeat(300)).len(), 300);
        assert_eq!(MAX_DEPTH, 256);
        // (what the innermost list holds, how many levels it adds)
        for (inner, levels) in [
            ("", 0),
            (";c\n", 0),
            ("x", 1),
            ("#;x", 1),
            ("'x", 2),
            ("#(x)", 2),
            ("#vu8(1)", 2),
            ("#;'x", 2),
            ("'#;a b", 3),
        ] {
            let reads = |n: usize| !parse_sexps(&nested(n, inner)).is_empty();
            assert!(reads(MAX_DEPTH - levels), "{inner:?}");
            assert!(!reads(MAX_DEPTH - levels + 1), "{inner:?}");
        }
        // A `#;` whose datum would be the one too deep ends the read too: it
        // doesn't read the commented-out `a` as the quoted datum.
        let mut want = list([sym("quote"), sym("b")]);
        for _ in 0..MAX_DEPTH - 3 {
            want = list([want]);
        }
        assert_eq!(parse_sexps(&nested(MAX_DEPTH - 3, "'#;a b")), [want]);
        // Nor when nothing reads after it: `'#;a)` quotes nothing.
        assert!(parse_sexps(&nested(MAX_DEPTH - 2, "'#;a")).is_empty());
        // What came before stays; what follows doesn't read, not even where
        // the datum too deep is itself commented out.
        let deep = nested(1 << 16, "x");
        for text in [format!("(a) {deep} b"), format!("(a) #;{deep} b")] {
            assert_eq!(parse_sexps(&text), [list([sym("a")])]);
        }
    }

    #[test]
    fn fields_and_text() {
        // autorewritten
        let d = &parse_sexps("(x (a) b (a 1) (b 2 3) (\"c\" 4))")[0];
        // The first of that name counts, with a value or without.
        assert_eq!(d.field("a"), Some(&[][..]));
        assert_eq!(d.field("b"), Some(&[num("2"), num("3")][..]));
        assert_eq!((d.field("c"), d.field("x")), (None, None));
        assert_eq!(sym("a").field("a"), None);
        for (datum, text) in [
            ("\"a b\"", Some("a b")),
            ("a", Some("a")),
            ("1.5", Some("1.5")),
            (
                "(string-append \"/a\" (string-append b 1) \"c\")",
                Some("/ab1c"),
            ),
            ("(string-append)", Some("")),
            ("(string-append \"a\" #f)", None),
            ("(string-append \"a\" (b))", None),
            ("(a \"b\")", None),
            ("()", None),
            ("#t", None),
            ("#vu8(97)", None),
        ] {
            assert_eq!(parse_sexps(datum)[0].text().as_deref(), text, "{datum}");
        }
    }

    const MANIFEST: &str = r#";; This file was automatically generated.
(manifest
  (version 4)
  (packages
    (("grub" "2.12" "out" "/gnu/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-grub-2.12"
      (propagated-inputs
        (("gettext-minimal" "0.23" "out" "/gnu/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-gettext-minimal-0.23" (propagated-inputs ()) (search-paths ()))))
      (search-paths ())
      (properties (provenance . "x")))
     ("btrfs-progs" "6.17" "out" "/gnu/store/cccccccccccccccccccccccccccccccc-btrfs-progs-6.17" (propagated-inputs ()) (search-paths ()))
     ("shepherd" "1.0.9" "out" "/gnu/store/dddddddddddddddddddddddddddddddd-shepherd-1.0.9" (propagated-inputs ()) (search-paths ()))
     ("glibc" "2.41" "debug" "/gnu/store/eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee-glibc-2.41-debug" (propagated-inputs ()) (search-paths ())))))
"#;

    /// A `parse_manifest` row.
    fn row(name: &str, version: &str, out: &str, path: &str) -> (String, String, String, String) {
        (name.into(), version.into(), out.into(), path.into())
    }

    #[test]
    fn manifest() {
        // autorewritten
        // Propagated inputs aren't packages of the profile.
        assert_eq!(
            parse_manifest(MANIFEST),
            [
                row(
                    "grub",
                    "2.12",
                    "out",
                    "/gnu/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-grub-2.12"
                ),
                row(
                    "btrfs-progs",
                    "6.17",
                    "out",
                    "/gnu/store/cccccccccccccccccccccccccccccccc-btrfs-progs-6.17"
                ),
                row(
                    "shepherd",
                    "1.0.9",
                    "out",
                    "/gnu/store/dddddddddddddddddddddddddddddddd-shepherd-1.0.9"
                ),
                row(
                    "glibc",
                    "2.41",
                    "debug",
                    "/gnu/store/eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee-glibc-2.41-debug"
                ),
            ]
        );
        // Version 3 is positional too; an entry that isn't is skipped.
        assert_eq!(
            parse_manifest(
                r#"(manifest (version 3) (packages (("a" "1" "out" "/a" (search-paths ())) (broken) ("b" "1" "out") ("b" 1 "out" "/b") b ("c" "2" "lib" "/c"))))"#
            ),
            [row("a", "1", "out", "/a"), row("c", "2", "lib", "/c")]
        );
        // The first manifest counts, whatever stands around it.
        let one = r#"(manifest (packages (("a" "1" "out" "/a"))))"#;
        let other = r#"(manifest (packages (("b" "1" "out" "/b"))))"#;
        assert_eq!(
            parse_manifest(&format!("x (other) {one} {other} )")),
            [row("a", "1", "out", "/a")]
        );
        assert!(parse_manifest(&format!("(manifest) {one}")).is_empty());
        for none in [
            "",
            "(not-a-manifest)",
            "(manifest (version 4))",
            "(manifest (packages))",
        ] {
            assert!(parse_manifest(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn devices() {
        // autorewritten
        for (datum, want) in [
            ("\"/dev/vda2\"", Some(("device", "/dev/vda2"))),
            ("\"my-root\"", Some(("name", "my-root"))),
            ("\"\"", Some(("name", ""))),
            (
                "(uuid fat #vu8(171 205 18 52))",
                Some(("uuid", "3412-CDAB")),
            ),
            // Without a type, and a UUID kept as text: the first of either.
            ("(uuid #vu8(171 205 18 52))", Some(("uuid", "3412-CDAB"))),
            ("(uuid \"AB-CD\" #vu8(1))", Some(("uuid", "AB-CD"))),
            (
                "(uuid ext4 #vu8(171 205 18 52))",
                Some(("uuid", "abcd1234")),
            ),
            ("(uuid ext4)", None),
            (
                "(file-system-label \"my-root\")",
                Some(("label", "my-root")),
            ),
            ("(file-system-label root 2)", Some(("label", "root"))),
            ("(file-system-label #f \"x\")", None),
            ("(file-system-label)", None),
            ("(other \"x\")", None),
            ("()", None),
            ("#f", None),
            ("vda", None),
        ] {
            let device = device_of(&parse_sexps(datum)[0]);
            let device = device.as_ref().map(|(kind, value)| (*kind, value.as_str()));
            assert_eq!(device, want, "{datum}");
        }
    }

    #[test]
    fn uuids() {
        // autorewritten
        let date = b"1970010119113383";
        assert_eq!(uuid_text(date, "iso9660"), "1970-01-01-19-11-33-83");
        let dce = "31393730-3031-3031-3139-313133333833";
        assert_eq!(uuid_text(date, "ext4"), dce);
        // An iso9660 UUID that isn't digits is DCE hex: unknown, not a failure.
        assert_eq!(
            uuid_text(&[0xff; 16], "iso9660"),
            "ffffffff-ffff-ffff-ffff-ffffffffffff"
        );
        for ty in ["fat", "fat32", "fat16", "vfat", ""] {
            assert_eq!(uuid_text(&[171, 205, 18, 52], ty), "3412-CDAB", "{ty}");
        }
        assert_eq!(uuid_text(&[171, 205, 18, 52], "ntfs"), "abcd1234");
        assert_eq!(
            uuid_text(&[1, 2, 3, 4, 5, 6, 7, 255], "ntfs"),
            "01020304050607ff"
        );
        assert_eq!(uuid_text(&[], "fat"), "");
    }

    const PARAMETERS: &str = r#"(boot-parameters
  (version 0)
  (label "GNU with Linux-Libre 6.17.7")
  (root-device (uuid ext4 #vu8(16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31)))
  (kernel "/gnu/store/kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk-linux-libre-6.17.7/bzImage")
  (kernel-arguments ("--root=10111213-1415-1617-1819-1a1b1c1d1e1f" "--system=/gnu/store/ssssssssssssssssssssssssssssssss-system" "--load=/gnu/store/ssssssssssssssssssssssssssssssss-system/boot" "console=ttyS0,115200n8"))
  (initrd "/gnu/store/iiiiiiiiiiiiiiiiiiiiiiiiiiiiiiii-raw-initrd/initrd.cpio.gz")
  (multiboot-modules ())
  (locale "en_US.utf8")
  (store (device #f) (mount-point "/") (directory-prefix #f) (crypto-devices ()))
  (bootloader-name grub-efi)
  (bootloader-menu-entries ()))
"#;

    #[test]
    fn parameters() {
        // autorewritten
        let json = |text: &str| parameters_json(text).map(|p| p.build().compact());
        assert_eq!(
            json(PARAMETERS).unwrap(),
            concat!(
                r#"{"version":"0","title":"GNU with Linux-Libre 6.17.7","#,
                r#""root_device":{"kind":"uuid","value":"10111213-1415-1617-1819-1a1b1c1d1e1f"},"#,
                r#""kernel":"/gnu/store/kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk-linux-libre-6.17.7/bzImage","#,
                r#""kernel_arguments":["--root=10111213-1415-1617-1819-1a1b1c1d1e1f","--system=/gnu/store/ssssssssssssssssssssssssssssssss-system","--load=/gnu/store/ssssssssssssssssssssssssssssssss-system/boot","console=ttyS0,115200n8"],"#,
                r#""initrd":"/gnu/store/iiiiiiiiiiiiiiiiiiiiiiiiiiiiiiii-raw-initrd/initrd.cpio.gz","#,
                r#""bootloader_name":"grub-efi","#,
                r#""store_device":null,"store_mount_point":"/","store_directory_prefix":null}"#,
            )
        );
        // A label, an older initrd spelled with string-append, a FAT UUID,
        // an argument that isn't text; what isn't there is null.
        assert_eq!(
            json(r#"x (boot-parameters (label "x") (root-device (file-system-label "my-root")) (kernel-arguments ("a" #f b)) (initrd (string-append "/gnu/store/i-initrd" "/initrd.cpio.gz")) (store (device (uuid fat #vu8(171 205 18 52))) (directory-prefix "/@"))) (boot-parameters (label "y"))"#).unwrap(),
            concat!(
                r#"{"version":null,"title":"x","root_device":{"kind":"label","value":"my-root"},"#,
                r#""kernel":null,"kernel_arguments":["a","b"],"#,
                r#""initrd":"/gnu/store/i-initrd/initrd.cpio.gz","bootloader_name":null,"#,
                r#""store_device":{"kind":"uuid","value":"3412-CDAB"},"#,
                r#""store_mount_point":null,"store_directory_prefix":"/@"}"#,
            )
        );
        // The store's fields are its own: not the generation's.
        let p = parameters_json("(boot-parameters (device \"/dev/a\") (kernel-arguments \"a\"))");
        let p = p.unwrap().build();
        assert!(p.at(&["store_device"]).unwrap().is_null());
        assert!(p.arr_at(&["kernel_arguments"]).is_empty());
        assert!(json("(manifest)").is_none() && json("(boot-parameters").is_none());
    }

    /// Guix 1.5.0's (the installation ISO's, read on Chopin): version 1,
    /// the configuration's own kernel arguments only, an iso9660 UUID.
    #[test]
    fn parameters_1_5() {
        // autorewritten
        let iso = "(device (uuid iso9660 #vu8(49 57 55 48 48 49 48 49 49 57 49 49 51 51 56 51)))";
        let root = iso.replace("(device", "(root-device");
        let p = parameters_json(&format!(
            "(boot-parameters (version 1) (label \"GNU with Linux-Libre 6.17.12\") {root} (kernel \"/gnu/store/p-linux-libre-6.17.12/bzImage\") (kernel-arguments (\"quiet\" \"modprobe.blacklist=radeon,amdgpu\")) (initrd \"/gnu/store/i-raw-initrd/initrd.cpio.gz\") (bootloader-name grub-efi) (bootloader-menu-entries ()) (locale \"en_US.utf8\") (store {iso} (mount-point \"/\") (directory-prefix #f) (crypto-devices ())))"
        ));
        let p = p.unwrap().build();
        assert_eq!(p.str_at(&["version"]), Some("1"));
        for device in ["root_device", "store_device"] {
            assert_eq!(p.str_at(&[device, "kind"]), Some("uuid"));
            assert_eq!(p.str_at(&[device, "value"]), Some("1970-01-01-19-11-33-83"));
        }
        assert_eq!(
            p.at(&["kernel_arguments"]),
            Some(&vec!["quiet", "modprobe.blacklist=radeon,amdgpu"].into())
        );
        assert_eq!(p.str_at(&["bootloader_name"]), Some("grub-efi"));
    }

    /// `grub_cfg_searches`, each search as KIND VALUE.
    fn searches(cfg: &str) -> (Vec<String>, Vec<String>) {
        let (searches, roots) = grub_cfg_searches(cfg);
        let searches = searches
            .iter()
            .map(|(kind, value)| format!("{kind} {value}"));
        (searches.collect(), roots)
    }

    /// Older Guix's --root=, --system= and --load=.
    #[test]
    fn grub_cfg() {
        // autorewritten
        let (s, r) = searches(
            r#"# Generated
search --fs-uuid --set 10111213-1415-1617-1819-1a1b1c1d1e1f
menuentry "GNU with Linux-Libre 6.17.7" {
  search --fs-uuid --set 10111213-1415-1617-1819-1a1b1c1d1e1f
  linux /gnu/store/k-linux-libre-6.17.7/bzImage --root=10111213-1415-1617-1819-1a1b1c1d1e1f --system=/gnu/store/s-system console=ttyS0
  initrd /gnu/store/i/initrd.cpio.gz
}
submenu "GNU system, old configurations..." {
  menuentry "x" {
    search --label --set my-root
    search --file --set /gnu/store/k/bzImage
    linux /@/gnu/store/k/bzImage --root=my-root
  }
}
search.fs_uuid ABCD-1234 root
"#,
        );
        assert_eq!(
            s,
            [
                "fs-uuid 10111213-1415-1617-1819-1a1b1c1d1e1f",
                "label my-root",
                "file /gnu/store/k/bzImage",
                "fs-uuid ABCD-1234",
            ]
        );
        assert_eq!(r, ["10111213-1415-1617-1819-1a1b1c1d1e1f", "my-root"]);
    }

    /// The ISO's grub.cfg, in small: a top-level search outside any entry,
    /// a commented-out search for the locales, then 1.5.0's root=,
    /// gnu.system= and gnu.load=.
    #[test]
    fn grub_cfg_1_5() {
        // autorewritten
        let u = "31393730-3031-3031-3139-313133333833";
        let (s, r) = searches(&format!(
            r#"# This file was generated from your Guix configuration.
search --fs-uuid --set {u}
# search --file --set /gnu/store/l-grub-locales/en@quot.mo
  # search --label --set commented
menuentry "GNU with Linux-Libre 6.17.12" {{
  search --fs-uuid --set {u}
  linux /gnu/store/p-linux-libre-6.17.12/bzImage root={u} gnu.system=/gnu/store/s-system gnu.load=/gnu/store/s-system/boot quiet modprobe.blacklist=radeon,amdgpu
  initrd /gnu/store/i/initrd.cpio.gz
}}
"#
        ));
        assert_eq!(s, [format!("fs-uuid {u}")]);
        assert_eq!(r, [u]);
    }

    #[test]
    fn grub_searches() {
        // autorewritten
        for (line, want) in [
            ("search -u U", Some("fs-uuid U")),
            ("search -l L", Some("label L")),
            ("search -f F", Some("file F")),
            ("search F", Some("file F")),
            // The kind may stand anywhere, a UUID before a label.
            ("search L --label", Some("label L")),
            ("search -l X -u", Some("fs-uuid X")),
            // The last word that is no option is the value.
            ("search --fs-uuid U --set root", Some("fs-uuid root")),
            ("search --fs-uuid 'a b' --set=root", Some("fs-uuid a b")),
            ("search --fs-uuid --set", None),
            ("search.fs_uuid -u root", Some("fs-uuid -u")),
            ("search.fs_label L root", Some("label L")),
            ("search.file F root", Some("file F")),
            ("search.file", None),
            ("searching -u U", None),
            ("\u{a0}search -u U # V", Some("fs-uuid U")),
        ] {
            let (s, r) = searches(line);
            assert_eq!(s, Vec::from_iter(want), "{line}");
            assert!(r.is_empty(), "{line}");
        }
        // One value under two kinds is two searches.
        let (s, _) = searches("search -u X\nsearch -l X\nsearch -u X\n");
        assert_eq!(s, ["fs-uuid X", "label X"]);
        let (_, r) = searches(
            "linuxefi /k root=b root=a\r\nlinux root=c --root=b\nlinux16 /k root=d\nlinux\n",
        );
        assert_eq!(r, ["b", "a", "c"]);
    }

    #[test]
    fn root_args() {
        // autorewritten
        for (arg, root) in [
            ("root=abc", Some("abc")),
            ("--root=/dev/vda2", Some("/dev/vda2")),
            ("root=UUID=abc", Some("abc")),
            ("--root=LABEL=x", Some("x")),
            // One prefix, and only these two.
            ("root=UUID=LABEL=x", Some("LABEL=x")),
            ("root=LABEL=UUID=x", Some("UUID=x")),
            ("root=PARTUUID=x", Some("PARTUUID=x")),
            ("root=uuid=x", Some("uuid=x")),
            ("root=", None),
            ("--root=UUID=", None),
            ("-root=x", None),
            ("----root=x", None),
            ("ROOT=x", None),
            ("rootflags=subvol=@", None),
            ("gnu.system=/gnu/store/s", None),
        ] {
            assert_eq!(root_arg(arg), root, "{arg}");
        }
    }

    fn sys_of(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), true)
    }

    const PROFILE: &str = "/gnu/store/pppppppppppppppppppppppppppppppp-profile";
    const SYS1: &str = "/gnu/store/ssssssssssssssssssssssssssssssss-system";
    const SYS2: &str = "/gnu/store/tttttttttttttttttttttttttttttttt-system";

    /// A Guix System of two generations with one profile, the second current.
    fn guix(tag: &str) -> Tree {
        // autorewritten
        let t = Tree::new(tag);
        t.file(&format!("{PROFILE}/manifest"), MANIFEST)
            .file(&format!("{SYS1}/parameters"), PARAMETERS)
            .symlink(&format!("{SYS1}/profile"), PROFILE)
            .file(
                &format!("{SYS2}/parameters"),
                PARAMETERS.replace("6.17.7", "6.17.9"),
            )
            .symlink(&format!("{SYS2}/profile"), PROFILE)
            .symlink("/var/guix/profiles/system-1-link", SYS1)
            .symlink("/var/guix/profiles/system-2-link", SYS2)
            .symlink("/var/guix/profiles/system", "system-2-link");
        t
    }

    /// The profile chain resolved under the dump's root (absolute links
    /// into the store), the manifest's packages, and boot.store.
    #[test]
    fn guix_tree() {
        // autorewritten
        let t = guix("guix-store");
        let grub = "/gnu/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-grub-2.12";
        t.dir(&format!("{grub}/lib/grub/i386-pc"))
            .file("/boot/grub/i386-pc/boot.img", "")
            .file(
                "/boot/grub/i386-pc/core.img",
                include_bytes!("../tests/fixtures/lzma/core-gpt3.img"),
            )
            // A link's target is named under the dump's root as well.
            .file("/gnu/store/cfg", "search -u U\nlinux /k root=/dev/vda2\n")
            .symlink("/boot/grub/grub.cfg", "/gnu/store/cfg");
        let sys = sys_of(&t);
        assert!(is_guix(&sys));
        let packages = [
            ("btrfs-progs", "6.17"),
            ("glibc:debug", "2.41"),
            ("grub", "2.12"),
            ("shepherd", "1.0.9"),
        ];
        assert_eq!(
            guix_packages(&sys),
            packages.map(|(name, version)| crate::boot::Package::new(name, version, ""))
        );
        let mut v = guix_json(&sys).unwrap();
        for (i, system, title) in [
            ("0", SYS1, "GNU with Linux-Libre 6.17.7"),
            ("1", SYS2, "GNU with Linux-Libre 6.17.9"),
        ] {
            assert_eq!(v.str_at(&["generations", i, "system"]), Some(system));
            assert_eq!(v.str_at(&["generations", i, "title"]), Some(title));
        }
        assert_eq!(v.arr_at(&["generations"]).len(), 2);
        v.put("generations", "as above");
        assert_eq!(
            v.compact(),
            format!(
                r#"{{"system":"guix","store":"/gnu/store","profile":"/var/guix/profiles/system","current":2,"generations":"as above","grub":"{grub}","boot_img":true,"core_img":true,"core_img_part":"gpt3","grub_cfg":{{"path":"/boot/grub/grub.cfg","searches":[{{"kind":"fs-uuid","value":"U"}}],"roots":["/dev/vda2"]}}}}"#
            )
        );
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
    }

    /// Only a store, Guix's state and a system profile together are a Guix
    /// System, and one with nothing more has every key all the same.
    #[test]
    fn guix_or_not() {
        // autorewritten
        let profile = "/var/guix/profiles/system";
        let t = Tree::new("guix-none");
        t.dir("/gnu/store").dir("/var/guix");
        let sys = sys_of(&t);
        assert!(!is_guix(&sys) && guix_json(&sys).is_none() && guix_packages(&sys).is_empty());
        t.symlink(profile, "/var/guix/profiles/system-7-link");
        assert!(is_guix(&sys) && guix_packages(&sys).is_empty());
        assert_eq!(
            guix_json(&sys).unwrap().compact(),
            r#"{"system":"guix","store":"/gnu/store","profile":"/var/guix/profiles/system","current":7,"generations":[],"grub":null,"boot_img":false,"core_img":false,"core_img_part":null,"grub_cfg":null}"#
        );
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // A link straight into the store names no generation.
        t.symlink(profile, SYS1);
        assert!(guix_json(&sys).unwrap().at(&["current"]).unwrap().is_null());
        let t = Tree::new("guix-no-store");
        t.dir("/gnu").symlink(profile, "system-7-link");
        assert!(!is_guix(&sys_of(&t)));
    }

    /// Generations by number, and a warning for each whose parameters can't
    /// be read.
    #[test]
    fn guix_generations() {
        // autorewritten
        let t = guix("guix-generations");
        t.file("/gnu/store/bad/parameters", "(boot-parameters")
            .symlink("/var/guix/profiles/system-10-link", "/gnu/store/gone")
            .symlink("/var/guix/profiles/system-3-link", "/gnu/store/bad")
            .dir("/var/guix/profiles/system-+4-link");
        for other in [
            "system-1-link-link",
            "system-x-link",
            "system-5",
            "guix-6-link",
        ] {
            t.symlink(&format!("/var/guix/profiles/{other}"), SYS1);
        }
        let sys = sys_of(&t);
        let v = guix_json(&sys).unwrap();
        let generations = v.arr_at(&["generations"]);
        let numbers: Vec<_> = generations.iter().map(|g| g.get_u64("number")).collect();
        assert_eq!(numbers, [1, 2, 3, 4, 10].map(Some));
        let compact: Vec<_> = generations[2..].iter().map(Value::compact).collect();
        assert_eq!(
            compact,
            [
                r#"{"number":3,"system":"/gnu/store/bad","parameters":null}"#,
                r#"{"number":4,"system":null,"parameters":null}"#,
                r#"{"number":10,"system":"/gnu/store/gone","parameters":null}"#,
            ]
        );
        assert_eq!(
            sys.warnings(),
            ["3", "+4", "10"].map(|n| format!(
                "Guix: /var/guix/profiles/system-{n}-link's boot parameters can't be read"
            ))
        );
    }

    /// The profile's first GRUB (its main output) that has an i386-pc
    /// platform; a package listed twice counts once.
    #[test]
    fn guix_grub() {
        // autorewritten
        let t = guix("guix-grub");
        t.file(
            &format!("{PROFILE}/manifest"),
            r#"(manifest (packages (("grub-efi" "2" "out" "/gnu/store/efi") ("grub" "2" "debug" "/gnu/store/debug") ("grub2" "2" "out" "/gnu/store/grub2") ("grub-pc" "2" "out" "/gnu/store/pc") ("grub" "2" "out" "/gnu/store/grub") ("grub" "2" "out" "/gnu/store/grub"))))"#,
        );
        for (path, grub) in [
            ("debug", None),
            ("grub2", None),
            ("grub", Some("/gnu/store/grub")),
            ("pc", Some("/gnu/store/pc")),
            ("efi", Some("/gnu/store/efi")),
        ] {
            t.dir(&format!("/gnu/store/{path}/lib/grub/i386-pc"));
            assert_eq!(guix_json(&sys_of(&t)).unwrap().get_str("grub"), grub);
        }
        let packages = guix_packages(&sys_of(&t));
        let names: Vec<&str> = packages.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            ["grub", "grub-efi", "grub-pc", "grub2", "grub:debug"]
        );
    }

    /// A prefix by search names no partition; an image that can't be read,
    /// or isn't GRUB's, is a warning.
    #[test]
    fn guix_core_img() {
        // autorewritten
        let t = guix("guix-core-img");
        let img = "/boot/grub/i386-pc/core.img";
        let part_and_warnings = || {
            let sys = sys_of(&t);
            let v = guix_json(&sys).unwrap();
            assert_eq!(v.get_bool("boot_img"), Some(false));
            assert_eq!(v.get_bool("core_img"), Some(t.p(img).is_file()));
            assert!(v.get("core_img_part").unwrap().is_null());
            sys.warnings()
        };
        assert!(part_and_warnings().is_empty());
        t.file(img, include_bytes!("../tests/fixtures/lzma/core-root.img"));
        assert!(part_and_warnings().is_empty());
        t.file(img, "short");
        assert_eq!(
            part_and_warnings(),
            [format!(
                "Guix: {img}: 5 bytes: too short for a GRUB i386-pc core.img"
            )]
        );
        std::fs::remove_file(t.p(img)).unwrap();
        t.dir(img);
        let w = part_and_warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with(&format!("Guix: {img} can't be read (")));
        assert!(w[0].ends_with("), so the partition number GRUB finds /boot/grub by can't be told: load can't refuse a layout that numbers that partition otherwise, where GRUB would stop in grub rescue"));
    }
}
