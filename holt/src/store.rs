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

    /// A boolean, number or symbol: all up to white space, a bracket, a
    /// string or a comment.  None when that is nothing.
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
            let mut generation = Obj::new()
                .set("number", number)
                .set("system", sys.readlink(&link));
            let parameters = resolve(sys, &link)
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

    #[test]
    fn reader() {
        let d = parse_sexps(
            "; a comment\n(a \"b\\\"c\\x41;\" 12 -3 #t #f #vu8(1 255) #(x y) 'q [z]) #| block |# #;(skipped) last",
        );
        assert_eq!(
            d,
            vec![
                Sx::List(vec![
                    Sx::Sym("a".into()),
                    Sx::Str("b\"cA".into()),
                    Sx::Num("12".into()),
                    Sx::Num("-3".into()),
                    Sx::Bool(true),
                    Sx::Bool(false),
                    Sx::Bytes(vec![1, 255]),
                    Sx::List(vec![Sx::Sym("x".into()), Sx::Sym("y".into())]),
                    Sx::List(vec![Sx::Sym("quote".into()), Sx::Sym("q".into())]),
                    Sx::List(vec![Sx::Sym("z".into())]),
                ]),
                Sx::Sym("last".into()),
            ]
        );
        // What doesn't read ends the list; what came before stays.
        assert_eq!(
            parse_sexps("(a) (b"),
            vec![Sx::List(vec![Sx::Sym("a".into())])]
        );
        assert_eq!(
            parse_sexps("(a) )"),
            vec![Sx::List(vec![Sx::Sym("a".into())])]
        );
        assert_eq!(parse_sexps("#vu8(1 300)"), vec![]);
        assert!(parse_sexps("").is_empty());
    }

    #[test]
    fn sexps_nesting_is_bounded() {
        // RustAudit1 H1-05: deep nesting ends the read instead of the stack.
        assert!(parse_sexps(&"(".repeat(1 << 20)).is_empty());
        assert!(parse_sexps(&"[".repeat(1 << 20)).is_empty());
        assert!(parse_sexps(&"#(".repeat(1 << 19)).is_empty());
        assert!(parse_sexps(&"'".repeat(1 << 20)).is_empty());
        assert_eq!(parse_sexps(&format!("{}x", "#;".repeat(1 << 19))), vec![]);
        let deep = |n: usize| format!("{}x{}", "(".repeat(n), ")".repeat(n));
        assert_eq!(parse_sexps(&deep(MAX_DEPTH - 1)).len(), 1);
        assert!(parse_sexps(&deep(MAX_DEPTH)).is_empty());
        assert_eq!(
            parse_sexps(&format!("(a) {}", deep(1 << 16))),
            vec![Sx::List(vec![Sx::Sym("a".into())])]
        );
        // A `#;` whose datum would be the one too deep (after a quote, the
        // datum's own skip_space meets it) ends the read too: it doesn't
        // read the commented-out `a` as the quoted datum.
        let commented = |n: usize| format!("{}'#;a b{}", "(".repeat(n), ")".repeat(n));
        assert!(parse_sexps(&commented(MAX_DEPTH - 2)).is_empty());
        // Nor when nothing reads after it: `'#;a)` quotes nothing.
        assert!(
            parse_sexps(&format!(
                "{}'#;a{}",
                "(".repeat(MAX_DEPTH - 2),
                ")".repeat(MAX_DEPTH - 2)
            ))
            .is_empty()
        );
        let mut want = Sx::List(vec![Sx::Sym("quote".into()), Sx::Sym("b".into())]);
        for _ in 0..MAX_DEPTH - 3 {
            want = Sx::List(vec![want]);
        }
        assert_eq!(parse_sexps(&commented(MAX_DEPTH - 3)), vec![want]);
    }

    pub(crate) const MANIFEST: &str = r#";; This file was automatically generated.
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

    #[test]
    fn manifest() {
        let m = parse_manifest(MANIFEST);
        assert_eq!(m.len(), 4, "{m:?}");
        assert_eq!(
            m[0],
            (
                "grub".into(),
                "2.12".into(),
                "out".into(),
                "/gnu/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-grub-2.12".into()
            )
        );
        assert_eq!(m[3].2, "debug");
        // Version 3 is positional too; an entry that isn't is skipped.
        let v3 = "(manifest (version 3) (packages ((\"e2fsprogs\" \"1.47.2\" \"out\" \"/gnu/store/x-e2fsprogs-1.47.2\" (propagated-inputs ()) (search-paths ())) (broken))))";
        assert_eq!(
            parse_manifest(v3),
            vec![(
                "e2fsprogs".into(),
                "1.47.2".into(),
                "out".into(),
                "/gnu/store/x-e2fsprogs-1.47.2".into()
            )]
        );
        assert!(parse_manifest("(not-a-manifest)").is_empty());
        assert!(parse_manifest("(manifest (version 4))").is_empty());
    }

    pub(crate) const PARAMETERS: &str = r#"(boot-parameters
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
        let p = parameters_json(PARAMETERS).unwrap().build();
        assert_eq!(
            p.at(&["title"]).and_then(Value::as_str),
            Some("GNU with Linux-Libre 6.17.7")
        );
        assert_eq!(
            p.at(&["root_device", "kind"]).and_then(Value::as_str),
            Some("uuid")
        );
        assert_eq!(
            p.at(&["root_device", "value"]).and_then(Value::as_str),
            Some("10111213-1415-1617-1819-1a1b1c1d1e1f")
        );
        assert!(
            p.at(&["kernel"])
                .and_then(Value::as_str)
                .unwrap()
                .ends_with("-linux-libre-6.17.7/bzImage")
        );
        assert_eq!(
            p.at(&["kernel_arguments"])
                .and_then(Value::as_array)
                .unwrap()
                .len(),
            4
        );
        assert_eq!(
            p.at(&["bootloader_name"]).and_then(Value::as_str),
            Some("grub-efi")
        );
        assert!(p.at(&["store_device"]).unwrap().is_null());
        assert_eq!(
            p.at(&["store_mount_point"]).and_then(Value::as_str),
            Some("/")
        );
        assert!(p.at(&["store_directory_prefix"]).unwrap().is_null());
        // A label, an older initrd spelled with string-append, a FAT UUID.
        let old = "(boot-parameters (label \"x\") (root-device (file-system-label \"my-root\")) (initrd (string-append \"/gnu/store/i-initrd\" \"/initrd.cpio.gz\")) (store (device (uuid fat #vu8(171 205 18 52)))))";
        let p = parameters_json(old).unwrap().build();
        assert_eq!(
            p.at(&["root_device", "kind"]).and_then(Value::as_str),
            Some("label")
        );
        assert_eq!(
            p.at(&["root_device", "value"]).and_then(Value::as_str),
            Some("my-root")
        );
        assert_eq!(
            p.at(&["initrd"]).and_then(Value::as_str),
            Some("/gnu/store/i-initrd/initrd.cpio.gz")
        );
        assert_eq!(
            p.at(&["store_device", "value"]).and_then(Value::as_str),
            Some("3412-CDAB")
        );
        assert!(p.at(&["kernel"]).unwrap().is_null());
        assert_eq!(
            device_of(&Sx::Str("/dev/vda2".into())),
            Some(("device", "/dev/vda2".into()))
        );
        assert!(parameters_json("(manifest)").is_none());
    }

    /// Guix 1.5.0's (the installation ISO's, read on Chopin): version 1,
    /// the configuration's own kernel arguments only, an iso9660 UUID.
    #[test]
    fn parameters_1_5() {
        let iso = "#vu8(49 57 55 48 48 49 48 49 49 57 49 49 51 51 56 51)";
        let t = format!(
            "(boot-parameters (version 1) (label \"GNU with Linux-Libre 6.17.12\") (root-device (uuid iso9660 {iso})) (kernel \"/gnu/store/p-linux-libre-6.17.12/bzImage\") (kernel-arguments (\"quiet\" \"modprobe.blacklist=radeon,amdgpu\")) (initrd \"/gnu/store/i-raw-initrd/initrd.cpio.gz\") (bootloader-name grub-efi) (bootloader-menu-entries ()) (locale \"en_US.utf8\") (store (device (uuid iso9660 {iso})) (mount-point \"/\") (directory-prefix #f) (crypto-devices ())))"
        );
        let p = parameters_json(&t).unwrap().build();
        assert_eq!(p.at(&["version"]).and_then(Value::as_str), Some("1"));
        assert_eq!(
            p.at(&["root_device", "kind"]).and_then(Value::as_str),
            Some("uuid")
        );
        assert_eq!(
            p.at(&["root_device", "value"]).and_then(Value::as_str),
            Some("1970-01-01-19-11-33-83")
        );
        assert_eq!(
            p.at(&["store_device", "value"]).and_then(Value::as_str),
            Some("1970-01-01-19-11-33-83")
        );
        let a: Vec<&str> = p
            .at(&["kernel_arguments"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(a, vec!["quiet", "modprobe.blacklist=radeon,amdgpu"]);
        assert_eq!(
            p.at(&["bootloader_name"]).and_then(Value::as_str),
            Some("grub-efi")
        );
        // An iso9660 UUID that isn't digits is DCE hex: unknown, not a failure.
        assert_eq!(
            uuid_text(&[0xffu8; 16], "iso9660"),
            "ffffffff-ffff-ffff-ffff-ffffffffffff"
        );
    }

    /// The ISO's grub.cfg, in small: a top-level search outside any entry,
    /// a commented-out search for the locales, then 1.5.0's root=,
    /// gnu.system= and gnu.load=.
    #[test]
    fn grub_cfg_1_5() {
        let u = "31393730-3031-3031-3139-313133333833";
        let cfg = format!(
            "# This file was generated from your Guix configuration.\nsearch --fs-uuid --set {u}\n# search --file --set /gnu/store/l-grub-locales/en@quot.mo\n  # search --label --set commented\nmenuentry \"GNU with Linux-Libre 6.17.12\" {{\n  search --fs-uuid --set {u}\n  linux /gnu/store/p-linux-libre-6.17.12/bzImage root={u} gnu.system=/gnu/store/s-system gnu.load=/gnu/store/s-system/boot quiet modprobe.blacklist=radeon,amdgpu\n  initrd /gnu/store/i/initrd.cpio.gz\n}}\n"
        );
        let (s, r) = grub_cfg_searches(&cfg);
        assert_eq!(s, vec![("fs-uuid".to_string(), u.to_string())]);
        assert_eq!(r, vec![u.to_string()]);
        assert_eq!(root_arg("root=UUID=abc"), Some("abc"));
        assert_eq!(root_arg("--root=LABEL=x"), Some("x"));
        assert_eq!(root_arg("root="), None);
        assert_eq!(root_arg("rootflags=subvol=@"), None);
        assert_eq!(root_arg("gnu.system=/gnu/store/s"), None);
    }

    /// Older Guix's --root=, --system= and --load=.
    #[test]
    fn grub_cfg() {
        let cfg = "# Generated\nsearch --fs-uuid --set 10111213-1415-1617-1819-1a1b1c1d1e1f\nmenuentry \"GNU with Linux-Libre 6.17.7\" {\n  search --fs-uuid --set 10111213-1415-1617-1819-1a1b1c1d1e1f\n  linux /gnu/store/k-linux-libre-6.17.7/bzImage --root=10111213-1415-1617-1819-1a1b1c1d1e1f --system=/gnu/store/s-system console=ttyS0\n  initrd /gnu/store/i/initrd.cpio.gz\n}\nsubmenu \"GNU system, old configurations...\" {\n  menuentry \"x\" {\n    search --label --set my-root\n    search --file --set /gnu/store/k/bzImage\n    linux /@/gnu/store/k/bzImage --root=my-root\n  }\n}\nsearch.fs_uuid ABCD-1234 root\n";
        let (s, r) = grub_cfg_searches(cfg);
        let s: Vec<(&str, &str)> = s.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(
            s,
            vec![
                ("fs-uuid", "10111213-1415-1617-1819-1a1b1c1d1e1f"),
                ("label", "my-root"),
                ("file", "/gnu/store/k/bzImage"),
                ("fs-uuid", "ABCD-1234")
            ]
        );
        assert_eq!(r, vec!["10111213-1415-1617-1819-1a1b1c1d1e1f", "my-root"]);
    }

    #[test]
    fn table() {
        assert_eq!(system(Some("nixos")).unwrap().store, "/nix/store");
        assert!(system(Some("guix")).unwrap().grub_install.is_none());
        assert_eq!(
            system(Some("nixos")).unwrap().grub_install,
            Some("bin/grub-install")
        );
        assert!(system(Some("debian")).is_none() && system(None).is_none());
        for s in SYSTEMS {
            for d in s.profile_bins {
                assert!(
                    crate::sys::SYSTEM_PATH.split(':').any(|p| p == *d),
                    "{d} isn't on the dump's PATH"
                );
            }
        }
        let nix = system(Some("nixos")).unwrap();
        let plain = nix.bios_grub_pick("/mnt/bko-target");
        assert!(
            plain.starts_with("g=$(for d in /mnt/bko-target/nix/store/"),
            "{plain}"
        );
        let hostile = "/mnt/new d'isk\"$HOME`id`\nz";
        let quoted = nix.bios_grub_pick(hostile);
        assert!(!quoted.contains(hostile), "{quoted}");
        assert!(
            std::process::Command::new("sh")
                .args(["-n", "-c", &quoted])
                .status()
                .unwrap()
                .success(),
            "{quoted}"
        );
    }

    /// The profile chain resolved under the dump's root (absolute links
    /// into the store), the manifest's packages, and boot.store.
    #[test]
    fn guix_tree() {
        let t = Tree::new("guix-store");
        let sys1 = "/gnu/store/ssssssssssssssssssssssssssssssss-system";
        let sys2 = "/gnu/store/tttttttttttttttttttttttttttttttt-system";
        let prof = "/gnu/store/pppppppppppppppppppppppppppppppp-profile";
        t.file(&format!("{prof}/manifest"), MANIFEST)
            .dir("/gnu/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-grub-2.12/lib/grub/i386-pc")
            .file(&format!("{sys1}/parameters"), PARAMETERS)
            .symlink(&format!("{sys1}/profile"), prof)
            .file(
                &format!("{sys2}/parameters"),
                PARAMETERS.replace("6.17.7", "6.17.9"),
            )
            .symlink(&format!("{sys2}/profile"), prof)
            .symlink("/var/guix/profiles/system-1-link", sys1)
            .symlink("/var/guix/profiles/system-2-link", sys2)
            .symlink("/var/guix/profiles/system", "system-2-link")
            .file(
                "/boot/grub/grub.cfg",
                "search --fs-uuid --set 10111213-1415-1617-1819-1a1b1c1d1e1f\n",
            );
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert!(is_guix(&sys));
        let p = guix_packages(&sys);
        assert_eq!(p.len(), 4);
        assert!(p.contains(&crate::boot::Package::new("glibc:debug", "2.41", "")));
        assert!(p.contains(&crate::boot::Package::new("grub", "2.12", "")));
        let v = guix_json(&sys).unwrap();
        assert_eq!(v.at(&["current"]).and_then(Value::as_u64), Some(2));
        let g = v.at(&["generations"]).and_then(Value::as_array).unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!(g[1].at(&["system"]).and_then(Value::as_str), Some(sys2));
        assert_eq!(
            g[1].at(&["title"]).and_then(Value::as_str),
            Some("GNU with Linux-Libre 6.17.9")
        );
        assert_eq!(
            v.at(&["grub"]).and_then(Value::as_str),
            Some("/gnu/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-grub-2.12")
        );
        assert_eq!(
            v.at(&["grub_cfg", "searches", "0", "kind"])
                .and_then(Value::as_str),
            Some("fs-uuid")
        );
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // Not Guix: no store, no packages from it.
        let t = Tree::new("guix-none");
        t.dir("/gnu/store").dir("/var/guix");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert!(!is_guix(&sys) && guix_json(&sys).is_none() && guix_packages(&sys).is_empty());
    }
}
