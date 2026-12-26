//! Gentoo's systemd-boot layouts in load's initramfs step
//! (docs/design/gentoo-finish.md GF5 and GF8; the dump's side is
//! boot/gentoo_bls.rs).
//!
//! installkernel's `bls` layout: each kernel's dracut image is remade where
//! the systemd-boot entry names it, ESP/TOKEN/KVER/initrd, by the same
//! `DRACUT_ONE_IMAGE` as the compat layout's (not its `_KEEP_MODE`: the
//! ESP is vfat, whose files have the mount's mode and owner), or its `_TAB`
//! for a source with a crypttab, as everywhere.  Only the
//! entries under the token kernel-install names the directory by on the
//! restored system (its entry token, else /etc/machine-id) are remade;
//! another system's or a hand-written entry is kept as it was.  A source
//! with none under it but others there (a reinstalled ESP) is refused, not
//! given a new directory.
//!
//! installkernel's `uki` layout, only with the dist-kernel's prebuilt
//! `generic-uki` and nothing made on the machine (D7): the restored
//! ESP/EFI/Linux/*.efi are kept as they were, checked for their sizes (a
//! missing or short one fails the step: it is what boots), and systemd-boot
//! finds them there.  UKIs dracut or ukify make stay refused.  The
//! package's install also leaves the UKI's initramfs at
//! /lib/modules/KVER/initrd: it comes back from the backup, and only an
//! image there that the dump can't tie to a kept generic UKI is refused
//! (`gentoo_uki_initrd_kept`).
//!
//! The boot stage's systemd-boot arm and the NVRAM entry follow, as for any
//! systemd-boot, except that for these two layouts bootctl install runs in
//! `BOOTCTL_KEEP_ETC`, which keeps /etc/kernel/entry-token as the source
//! had it.

use super::commands::{Builder, Cmd, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_TAB};
use crate::boot::split_pf;
use crate::json::Value;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// A path from the ESP's root as the dump has it: absolute, with no empty,
/// `.` or `..` component.
fn plain(p: &str) -> bool {
    p.strip_prefix('/')
        .is_some_and(|r| r.split('/').all(|c| !c.is_empty() && c != "." && c != ".."))
}

/// Whether the distribution kernel package `pf` (gentoo-kernel-bin-6.18.70_p1-r1)
/// is kernel `k`'s: the ebuilds' KV_FULL is the version without its
/// revision, `_p` as `-p`, then -gentoo-dist (and -bin, or what the owner's
/// configuration adds).
fn dist_kernel_is(pf: &str, k: &str) -> bool {
    split_pf(pf).is_some_and(|(_, v)| {
        let pv = match v.rsplit_once("-r") {
            Some((pv, r)) if !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()) => pv,
            _ => v,
        };
        k.strip_prefix(&pv.replacen("_p", "-p", 1))
            .and_then(|r| r.strip_prefix("-gentoo-dist"))
            .is_some_and(|r| r.is_empty() || r.starts_with(['-', '+']))
    })
}

/// Whether the UKI at `path` is kernel `k`'s by its name, as kernel-install
/// gives it: TOKEN-K.efi, or TOKEN-K+LEFT[-DONE].efi with boot counting
/// (90-uki-copy.install, systemd-boot).  vfat keeps no case.
fn uki_is_for(path: &str, k: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    let k = format!("-{}", k.to_ascii_lowercase());
    let Some(stem) = name.strip_suffix(".efi") else { return false };
    let uncounted = stem.rsplit_once('+').filter(|(_, c)| {
        c.splitn(2, '-').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    stem.ends_with(&k) || uncounted.is_some_and(|(s, _)| s.ends_with(&k))
}

/// The restored UKIs' check: each `PATH SIZE` pair's file there with that
/// many bytes (ls, so no image is read).  Run outside the chroot, on the
/// target's paths; a mismatch fails it, after naming every one.
pub(crate) const UKI_SIZES: &str = "r=0; while [ $# -ge 2 ]; do \
n=$(set -- $(ls -ln \"$1\" 2>/dev/null); echo \"${5:-}\"); \
[ \"$n\" = \"$2\" ] || { echo \"gentoo: $1 is ${n:-missing}, the dump's UKI had $2 bytes\" >&2; r=1; }; \
shift 2; done; exit \"$r\"";

/// `bootctl install --no-variables` in the target (`sh -c BOOTCTL_KEEP_ETC
/// sh TARGET`), with /etc/kernel/entry-token as the source had it.
/// bootctl (systemd's bootctl-install.c, install_entry_token) writes the
/// entry token there whenever it isn't the machine ID or the entry
/// directory is made: with installkernel's bls layout (BLS type #1) the
/// automatic --make-entry-directory is on whenever /etc/machine-id isn't on
/// a tmpfs, so a source without the file would gain one; and a token read
/// from the file (or /usr/lib/kernel's) is written again, atomically, as a
/// new inode.  So: the source's file is kept by a hard link and renamed
/// back (its inode, mode, owner, times and xattrs), one the source lacked
/// is removed, /etc/kernel made by bootctl removed, and the mtime of the
/// directory touched (/etc/kernel, else /etc) put back.  bootctl's status
/// is the step's.
///
/// That directory's mtime is kept in it, as `.bko-entry-token.ref` (made in
/// /tmp, then renamed in, after the link), and taken out again last: a step
/// stopped while bootctl runs (no trap here) or a power cut leaves the link
/// and the .ref (audit mut-8).  With a .ref there (/etc/kernel's first,
/// /etc's) a run again is a rerun: the first run's link (or none, for a
/// source without the file) and mtime are the source's, and nothing is
/// kept again.
pub(crate) const BOOTCTL_KEEP_ETC: &str = "t=$1; d=$t/etc/kernel; f=$d/entry-token; k=$d/.bko-entry-token; n=.bko-entry-token.ref; \
if [ -e \"$d/$n\" ]; then p=$d; elif [ -e \"$t/etc/$n\" ]; then p=$t/etc; else \
p=$d; [ -d \"$d\" ] || p=$t/etc; ref=$(mktemp) || exit 1; touch -r \"$p\" \"$ref\" || { rm -f \"$ref\"; exit 1; }; \
rm -f \"$k\"; if [ -e \"$f\" ] || [ -L \"$f\" ]; then ln \"$f\" \"$k\" || { rm -f \"$ref\"; exit 1; }; fi; \
mv -f \"$ref\" \"$p/$n\" || { rm -f \"$ref\"; exit 1; }; fi; \
had=0; [ ! -e \"$k\" ] && [ ! -L \"$k\" ] || had=1; \
chroot \"$t\" bootctl install --no-variables; r=$?; \
if [ \"$had\" = 1 ]; then if [ \"$f\" -ef \"$k\" ]; then rm -f \"$k\"; else mv -f \"$k\" \"$f\" || r=1; fi; \
else rm -f \"$f\"; [ \"$p\" = \"$d\" ] || rmdir \"$d\" 2>/dev/null; fi; \
ref=$(mktemp) && mv -f \"$p/$n\" \"$ref\" && touch -r \"$ref\" \"$p\"; rm -f \"$ref\"; exit \"$r\"";

impl Builder<'_> {
    /// The boot stage's systemd-boot install for Gentoo's bls and uki
    /// layouts (`BOOTCTL_KEEP_ETC`): None for any other system, whose
    /// plain `bootctl install --no-variables` stays as it is.
    pub(super) fn gentoo_bootctl(&self, t: &str) -> Option<Cmd> {
        if self.layout.str_at(&["os", "id"]) != Some("gentoo")
            || !matches!(
                self.layout.str_at(&["boot", "initramfs", "installkernel", "layout"]),
                Some("bls" | "uki")
            )
        {
            return None;
        }
        Some(
            Cmd::script(BOOTCTL_KEEP_ETC, &[t])
                .why("bootctl install, with /etc/kernel/entry-token as the source had it (bootctl writes the entry token there)"),
        )
    }

    /// installkernel's `bls` or `uki` layout (`layout`), with the dump's
    /// generator (boot.initramfs.generator).
    pub(super) fn gentoo_sd_layouts(&mut self, t: &str, layout: &str) -> Vec<Cmd> {
        let loader = self
            .layout
            .str_at(&["boot", "loader", "name"])
            .unwrap_or("unknown")
            .to_string();
        if loader != "systemd-boot" || !self.layout.uefi() {
            self.problems.push(format!("Gentoo: installkernel's layout={layout} with boot loader {loader}: bko-holt load supports that layout only with systemd-boot on UEFI"));
            return Vec::new();
        }
        if layout == "uki" {
            self.gentoo_generic_uki(t)
        } else {
            self.gentoo_bls(t)
        }
    }

    /// `layout=bls`: boot.gentoo.bls's kernels.
    fn gentoo_bls(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        let Some(bls) = self
            .layout
            .v
            .at(&["boot", "gentoo", "bls"])
            .filter(|v| !v.is_null())
            .cloned()
        else {
            self.problems.push("Gentoo: installkernel's layout=bls, but the dump found no systemd-boot entry naming a kernel under /TOKEN/KVER/ on the ESP (no boot.gentoo.bls): bko-holt load can't tell which images to remake; dump the source again with this bko-holt".into());
            return out;
        };
        let esp = s(&bls, "esp").unwrap_or_default();
        let esp = esp.trim_end_matches('/');
        if !esp.is_empty() && !plain(esp) {
            self.problems.push(format!("Gentoo: the dump's systemd-boot ESP {esp:?} isn't a plain path"));
            return out;
        }
        // What kernel-install names the directory by on the restored
        // system: its entry token, else its machine ID.
        let (want, by) = match (s(&bls, "entry_token"), s(&bls, "machine_id")) {
            (Some(e), _) if !e.is_empty() => (e, "entry token"),
            (_, Some(m)) if !m.is_empty() => (m, "/etc/machine-id"),
            _ => {
                self.problems.push("Gentoo: installkernel's layout=bls, but the source has no /etc/machine-id (nor an entry token in /etc/kernel or /usr/lib/kernel): kernel-install on the restored system couldn't name the ESP's kernel directories; bko-holt load refuses it".into());
                return out;
            }
        };
        let generator = self
            .layout
            .str_at(&["boot", "initramfs", "generator"])
            .map(str::to_string);
        // Only the entries under this machine's own directory are its
        // kernels: another system's on a shared ESP (its kernel-install's
        // /OTHER-TOKEN/KVER/linux) or a hand-written one (/EFI/gentoo/
        // vmlinuz) come back with the ESP as they were.  None under it
        // while others are there is a reinstalled ESP (or machine ID): refused.
        let all = bls.get("kernels").and_then(Value::as_array).cloned().unwrap_or_default();
        let (own, other): (Vec<Value>, Vec<Value>) =
            all.into_iter().partition(|k| s(k, "token").as_deref() == Some(want.as_str()));
        if own.is_empty() {
            let mut dirs: Vec<String> = other
                .iter()
                .map(|k| format!("{esp}/{}/", s(k, "token").unwrap_or_default()))
                .collect();
            dirs.sort();
            dirs.dedup();
            self.problems.push(format!("Gentoo: no systemd-boot entry keeps a kernel under {esp}/{want}/, the directory the source's {by} ({want}) names; the entries' kernels are under {}: kernel-install would put the next kernel in another directory (a reinstalled ESP?); bko-holt load refuses an ESP whose kernel directory isn't the machine's", dirs.join(", ")));
            return out;
        }
        for k in &other {
            let entry = s(k, "entry").unwrap_or_else(|| "?".into());
            let linux = s(k, "linux").unwrap_or_default();
            self.notes.push(format!("Gentoo: systemd-boot's entry {entry} (linux {linux}) isn't under this machine's {esp}/{want}/ (another system's, or hand-written): it comes back with the ESP as it was, and nothing of it is remade"));
        }
        let mut with_image = 0;
        let mut refused = false;
        for k in own {
            let v = s(&k, "version").unwrap_or_default();
            let entry = s(&k, "entry").unwrap_or_else(|| "?".into());
            let Some(initrd) = s(&k, "initrd") else {
                continue;
            };
            if !plain(&initrd) {
                self.problems.push(format!("Gentoo: systemd-boot's entry {entry} names initrd {initrd:?}, not a plain path on the ESP"));
                refused = true;
                continue;
            }
            with_image += 1;
            if generator.as_deref() != Some("dracut") {
                continue;
            }
            if k.get("modules_installed").and_then(Value::as_bool) != Some(true) {
                self.notes.push(format!("Gentoo: kernel {v} has no /lib/modules/{v}, so dracut can't remake its initramfs; the restored {esp}{initrd} stays"));
                continue;
            }
            let image = format!("{esp}{initrd}");
            out.push(
                self.dracut_one(t, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_TAB, &v, &image)
                    .why(format!("kernel {v}'s initramfs on the ESP, where installkernel's bls layout put it and systemd-boot's entry {entry} names it, with the restored image's modules and resume")),
            );
        }
        if refused {
            return Vec::new();
        }
        match generator.as_deref() {
            Some("dracut") if with_image == 0 => self.problems.push("Gentoo: the initramfs generator is dracut, but no systemd-boot entry names an initramfs on the ESP to remake".into()),
            Some("dracut") => {}
            Some("none") if with_image == 0 => self.notes.push("Gentoo: no initramfs generator (installkernel's initrd_generator=none): nothing is made, and the kernels boot from the ESP without one, as on the source".into()),
            Some("none") => self.notes.push("Gentoo: installkernel's initrd_generator=none, but systemd-boot's entries still name an initramfs on the ESP: nothing is made, and the restored images stay as they were".into()),
            None => self.problems.push("Gentoo: the dump records no initramfs generator (no boot.initramfs.generator); dump the source again with this bko-holt".into()),
            Some(g) => self.problems.push(format!("Gentoo: with installkernel's bls layout, bko-holt load remakes only dracut's initramfs (or none), not {g}'s")),
        }
        if !out.is_empty() {
            self.notes.push(format!("Gentoo: installkernel's bls layout: the kernels and their entries on the ESP ({esp}/{want}/) came back as they were; dracut remakes each initramfs there"));
        }
        out
    }

    /// The UKIs in the mounted ESPs' EFI/Linux, as the dump lists them:
    /// each path in the restored system and size.  Err is the refusal of an
    /// ESP whose mount point isn't a plain path.
    fn esp_ukis(&self) -> Result<Vec<(String, u64)>, String> {
        let mut out = Vec::new();
        for e in self.layout.arr(&["boot", "esps"]) {
            let Some(m) = s(e, "mounted_at") else { continue };
            let m = m.trim_end_matches('/');
            if !m.is_empty() && !plain(m) {
                return Err(format!("Gentoo: the dump's ESP mount point {m:?} isn't a plain path"));
            }
            for f in e.at(&["contents", "files"]).and_then(Value::as_array).into_iter().flatten() {
                let Some(p) = s(f, "path") else { continue };
                let l = p.to_ascii_lowercase();
                let Some(name) = l.strip_prefix("efi/linux/") else { continue };
                if name.contains('/') || !name.ends_with(".efi") || !plain(&format!("/{p}")) {
                    continue;
                }
                let Some(size) = f.get("size").and_then(Value::as_u64) else { continue };
                out.push((format!("{m}/{p}"), size));
            }
        }
        Ok(out)
    }

    /// Whether /lib/modules/`k`/initrd is the initramfs of `k`'s prebuilt
    /// generic UKI, and that UKI is one `gentoo_generic_uki` keeps.
    /// Portage's kernel-install.eclass (kernel-install_install_all, on
    /// every install and `emerge --config`) takes the UKI's .initrd section
    /// out into /usr/src/linux-K and links /lib/modules/K/initrd to it, so
    /// the file in the backup is right as it is and nothing makes it.
    ///
    /// `boot.gentoo.generic_uki` says only that some distribution kernel
    /// is built so.  It is `k`'s when just one is installed (each has its
    /// USE=initramfs line in `boot.initramfs.evidence`) and `k` is its
    /// version.  With several, the dump can't tell whose it is: false.
    pub(super) fn gentoo_uki_initrd_kept(&self, k: &str) -> bool {
        let [pf] = self.gentoo_dist_kernels()[..] else { return false };
        self.gentoo_keeps_ukis() && dist_kernel_is(pf, k) && self.esp_has_uki_for(k)
    }

    /// The refusal of /lib/modules/`k`/initrd when it stands only because
    /// several distribution kernels are installed: `k` is one of them, with
    /// its UKI on the ESP, but the dump doesn't say which has the generic
    /// UKI.  None: refused for another reason.
    pub(super) fn gentoo_uki_initrd_unclear(&self, k: &str) -> Option<String> {
        let dist = self.gentoo_dist_kernels();
        (dist.len() > 1
            && self.gentoo_keeps_ukis()
            && dist.iter().any(|pf| dist_kernel_is(pf, k))
            && self.esp_has_uki_for(k))
        .then(|| format!("Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, and {} distribution kernels are installed ({}): the dump doesn't say which of them has the prebuilt generic UKI, so bko-holt load can't tell whether that initramfs belongs to it; remove the older kernel on the source (emerge --depclean) and dump again, or dump again with a bko-holt whose dump tells them apart (this one's doesn't)", dist.len(), dist.join(", ")))
    }

    fn esp_has_uki_for(&self, k: &str) -> bool {
        self.esp_ukis().is_ok_and(|u| u.iter().any(|(p, _)| uki_is_for(p, k)))
    }

    /// The installed distribution kernels' packages (PF), from their
    /// USE=initramfs lines in the dump's evidence.
    fn gentoo_dist_kernels(&self) -> Vec<&str> {
        self.layout
            .arr(&["boot", "initramfs", "evidence"])
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|e| {
                e.strip_suffix(" is built with USE=initramfs")
                    .or_else(|| e.strip_suffix(" is built without USE=initramfs"))
            })
            .collect()
    }

    /// Whether the source is one whose UKIs `gentoo_generic_uki` keeps.
    fn gentoo_keeps_ukis(&self) -> bool {
        let at = |p: &[&str]| self.layout.str_at(p);
        at(&["boot", "initramfs", "installkernel", "layout"]) == Some("uki")
            && matches!(at(&["boot", "initramfs", "installkernel", "uki_generator"]), None | Some("" | "none"))
            && at(&["boot", "initramfs", "generator"]) == Some("none")
            && self.layout.v.at(&["boot", "gentoo", "generic_uki"]).and_then(Value::as_bool) == Some(true)
            && at(&["boot", "loader", "name"]) == Some("systemd-boot")
            && self.layout.uefi()
    }

    /// Whether the UKI at `path` is the one installed distribution
    /// kernel's, by a kernel the dump names (with an initramfs in
    /// /lib/modules, or running).
    fn is_the_generic_uki(&self, path: &str) -> bool {
        let [pf] = self.gentoo_dist_kernels()[..] else { return false };
        self.layout
            .arr(&["boot", "initramfs", "lib_modules_initrd"])
            .iter()
            .filter_map(Value::as_str)
            .chain(self.layout.str_at(&["os", "kernel_release"]))
            .any(|k| dist_kernel_is(pf, k) && uki_is_for(path, k))
    }

    /// The notes on what the uki layout keeps (`ukis`: all of EFI/Linux's):
    /// the generic UKI, if just one is named for the one installed
    /// distribution kernel; then every other UKI and the kernels an earlier
    /// bls layout left on the ESP, whose maker the dump doesn't tell.
    fn gentoo_kept_notes(&mut self, ukis: &[&str]) {
        let (mut generic, mut other): (Vec<&str>, Vec<&str>) = ukis.iter().partition(|p| self.is_the_generic_uki(p));
        if generic.len() > 1 {
            generic.clear();
            other = ukis.to_vec();
        }
        let bls = self.layout.v.at(&["boot", "gentoo", "bls"]);
        let esp = bls.and_then(|b| s(b, "esp")).unwrap_or_default();
        let left: Vec<String> = bls
            .and_then(|b| b.get("kernels"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|k| s(k, "linux"))
            .map(|l| format!("{}{l}", esp.trim_end_matches('/')))
            .collect();
        let mut notes = Vec::new();
        if let [p] = generic[..] {
            notes.push(format!("Gentoo: the prebuilt generic UKI ({p}) came back with the ESP as it was; nothing is remade, and systemd-boot finds it in EFI/Linux"));
        }
        let unknown = "came back with the ESP as they were, and nothing is remade; bko-holt can't tell what made them, and one made on the source machine may hold only that machine's drivers, so it may not boot on other hardware";
        if !other.is_empty() {
            let the = if generic.is_empty() { "the UKIs" } else { "the other UKIs" };
            notes.push(format!("Gentoo: {the} in EFI/Linux ({}) {unknown}", other.join(", ")));
        }
        if !left.is_empty() {
            notes.push(format!("Gentoo: the kernels systemd-boot's own entries name ({}), with any initramfs of theirs, {unknown}", left.join(", ")));
        }
        self.notes.extend(notes);
    }

    /// `layout=uki` with the prebuilt `generic-uki` (D7).
    fn gentoo_generic_uki(&mut self, t: &str) -> Vec<Cmd> {
        let generator = self.layout.str_at(&["boot", "initramfs", "generator"]).unwrap_or("");
        if generator != "none" {
            self.problems.push(format!("Gentoo: installkernel's uki layout with initrd_generator={generator}: a UKI made on the machine is host-only, and bko-holt load keeps only the dist-kernel's prebuilt generic-uki"));
            return Vec::new();
        }
        if self.layout.v.at(&["boot", "gentoo", "generic_uki"]).and_then(Value::as_bool) != Some(true) {
            self.problems.push("Gentoo: installkernel's uki layout, but no distribution kernel is built with USE=generic-uki: bko-holt load keeps only the prebuilt generic UKI".into());
            return Vec::new();
        }
        let ukis = match self.esp_ukis() {
            Ok(u) => u,
            Err(p) => {
                self.problems.push(p);
                return Vec::new();
            }
        };
        let names: Vec<&str> = ukis.iter().map(|(p, _)| p.as_str()).collect();
        let args: Vec<String> = ukis.iter().flat_map(|(p, size)| [format!("{t}{p}"), size.to_string()]).collect();
        if names.is_empty() {
            self.problems.push("Gentoo: installkernel's uki layout, but the dump found no UKI in an ESP's EFI/Linux".into());
            return Vec::new();
        }
        self.gentoo_kept_notes(&names);
        let mut argv: Vec<&str> = vec!["sh", "-c", UKI_SIZES, "sh"];
        argv.extend(args.iter().map(String::as_str));
        vec![Cmd::new(&argv).why("the restored UKIs, each with the dump's size")]
    }
}
