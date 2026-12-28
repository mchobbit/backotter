//! `load` for KDE Linux (docs/design/kde-linux.md, K3).  The backup's tree
//! is the btrfs top level at `/` and the ESP at `/@system/boot` (dump's
//! `storage.backup_sources`, `crate::sysupdate`); there is no fstab, so the
//! mount stage builds that tree from the layout: the top level (`subvol=/`)
//! at the target, the ESP at `@system/boot` in it.  Format makes every
//! subvolume (each `etc_V.mstack`, `@system`, `@system/etc`,
//! `@system/.etc.<epoch>`, each home and snapper's snapshots) as on the
//! source; simple quotas come from `mkfs -O squota` alone
//! (`Builder::btrfs_quota`).
//!
//! The boot stage regenerates nothing: the ESP, the UKIs, `loader.conf`,
//! the image files and the `/etc` layers come back as they were; no
//! initramfs, no `bootctl install`, no chroot (the restored `@system/usr` is
//! an empty mount point).  It checks the restored tree (`check_script`),
//! makes the UEFI entries, writes its log, and ends as every Linux boot
//! stage does.

use super::commands::{Builder, Cmd, log_copy};
use super::shared::{Mount, Sub};
use crate::json::Value;

/// What a restored KDE Linux tree has once the restore is done
/// (`checks::RESTORED_MARKER`): a regular file only the restore writes.
/// Not `etc.mstack.v`, which format makes (`mkdir -p` before the
/// `etc_V.mstack` subvolumes it creates), so it is there before any
/// restore.  Nor the booted version's image file: `restored_marker` returns
/// a `&'static str`, which can't name it; the boot stage's check tests that.
/// Dump records whether the source has it (`restored_marker_present`);
/// a source without it is a plan problem.
pub const MARKER: &str = checks::RESTORED_MARKER;
/// Where the boot stage's log goes in the restored tree (`@system`'s /var).
pub const LOG: &str = "@system/var/log/bko-holt";
/// Where the ESP is in the backup's tree.
pub const ESP_AT: &str = "/@system/boot";
/// The one layout version 1 restores (`boot.sysupdate.kdelinux.layout`).
pub const LAYOUT_V1: &str = "rootfsv3-etc-mstack";
/// The `/etc` overlay's lower layer, `etc_V.mstack/layer@0`'s target.
pub const LAYER0: &str = "/sysusr/usr/share/factory/etc";

/// The choices that rest on facts K1 hasn't settled yet (the spec's
/// *check*s), in one place.
pub mod checks {
    /// The restore gate's file (`super::MARKER`): the machine ID in the
    /// installer's /etc subvolume (Calamares' `machineid` module, install.sh's
    /// `systemd-machine-id-setup --root`), kept after etc-mstack's first
    /// migration.  Format never makes it: it makes only subvolumes and their
    /// parent directories.  Whether every install has it there is *check*
    /// (K1); dump records its presence, so a source without it is refused at
    /// plan time.
    pub const RESTORED_MARKER: &str = "@system/etc/machine-id";
    /// gpt-auto opens the root's LUKS volume as `root`
    /// (`systemd-gpt-auto-generator`), and nothing else names it: no
    /// crypttab.  The restore opens it under the dump's own mapper name,
    /// which is this on a source booted by gpt-auto; another is said in a
    /// note.
    pub const GPT_AUTO_LUKS_NAME: &str = "root";
    /// An active systemd-homed home is recognised by its mount:
    /// homed's LUKS image mapped as `/dev/mapper/home-USER` and mounted at
    /// /home/USER (homed is enabled by preset; whether plasma-setup makes
    /// homed users is a *check*).
    pub const HOMED_MAPPER_PREFIX: &str = "/dev/mapper/home-";
    /// The ESP is mounted inside a subvolume's path (`@system/boot` under
    /// the top level): the mount stage mounts it there once the top level
    /// is up (*check* on K1's rehearsal; `ABRoot`'s `part-future` was the
    /// same shape).
    pub const ESP_INSIDE_TOP: bool = true;
}

/// The layout's `boot.sysupdate.kdelinux`, when the source is KDE Linux.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "sysupdate", "kdelinux"])
        .filter(|k| k.as_object().is_some())
}

/// Why load doesn't take FLAG, which fits the largest partition to its disk.
pub(crate) fn not_fitted(flag: &str) -> String {
    format!(
        "KDE Linux with {flag} isn't restored in version 1: no test has tried a grown btrfs top level yet"
    )
}

/// The text at KEY; an empty one is a value too.
fn s(v: &Value, key: &str) -> Option<String> {
    v.get_str(key).map(str::to_string)
}

/// The strings of the array V.
fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// An array's elements, whatever they are.
fn objs(v: Option<&Value>) -> Vec<&Value> {
    v.and_then(Value::as_array).into_iter().flatten().collect()
}

/// A UKI's version, from its file name: `kde-linux_V+L-D.efi`,
/// `kde-linux_V+L.efi` or `kde-linux_V.efi` (the counter as
/// `transactional::bls_counter` splits it).
pub fn uki_version(name: &str) -> Option<String> {
    // autorewritten
    let file = name.rsplit('/').next().unwrap_or(name);
    // bls_counter would take a `.conf` too.
    if !file.ends_with(".efi") {
        return None;
    }
    let (id, _) = super::transactional::bls_counter(file);
    id.strip_prefix("kde-linux_")
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// What the boot stage's check wants of the restored tree, from the dump.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Want {
    /// (version, image file, its size): each image file the dump had.
    pub images: Vec<(String, String, Option<u64>)>,
    /// The booted version.
    pub booted: String,
    /// Versions that were half there (a UKI with no image, or the reverse)
    /// and not the booted one: kept as they were, a warning.
    pub halves: Vec<String>,
    /// (`etc_V.mstack`, whether the dump found its `rw/data`).
    pub mstacks: Vec<(String, bool)>,
    /// Each `@system/.etc.<epoch>` the dump had.
    pub etc_snapshots: Vec<String>,
    /// `etc_<booted>.mstack/layer@0`'s target, when the dump read it.
    pub layer0: Option<String>,
}

/// The consistency check of a restored tree at T, as a shell script (spec,
/// "load", boot stage step 3): each `@system/boot/EFI/Linux/kde-linux_*.efi`
/// names a version, whose `kde-linux_V.erofs` is at the top with the
/// dump's size; the booted version's UKI and image are both there; each
/// `etc_V.mstack` is, with its `rw/data` where the dump had one; each
/// `@system/.etc.<epoch>` is a subvolume (its root's inode is 256); the
/// booted version's `layer@0` is the symlink to the image's factory /etc;
/// systemd-boot is on the ESP.  A mismatch fails the stage; a half version
/// the dump had (not the booted one) is a warning.
///
/// The `CHECK_*` texts are fixed.  Before them go the variables, T and the
/// dump's values; between them, a call of `img`, `ms` or `snap` for each
/// image, `/etc` layer and snapshot.  T and the dump's strings go through
/// `shell_quote`; an image's size (a number or `-`) and a layer's `rw/data`
/// flag (0 or 1) need no quoting.
pub fn check_script(t: &str, w: &Want) -> String {
    // autorewritten
    let q = super::shell_quote;
    let mut script = format!(
        "t=$(readlink -f {}) || exit 1; booted={}; halves={}; layer0={}; errs=; nbad=0; known=\n",
        q(t),
        q(&w.booted),
        q(&w.halves.join(" ")),
        q(w.layer0.as_deref().unwrap_or_default()),
    );
    script += CHECK_IMAGES;
    for (version, file, size) in &w.images {
        let size = size.map_or_else(|| "-".to_string(), |n| n.to_string());
        script += &format!("img {} {} {size}\n", q(version), q(file));
    }
    script += CHECK_UKIS_AND_LAYERS;
    for (mstack, rw_data) in &w.mstacks {
        script += &format!("ms {} {}\n", q(mstack), u8::from(*rw_data));
    }
    script += CHECK_SNAPSHOTS;
    for snapshot in &w.etc_snapshots {
        script += &format!("snap {}\n", q(snapshot));
    }
    script + CHECK_REST
}

/// The helpers, and `img VERSION FILE SIZE` (`-` for a size the dump hasn't).
/// Sizes and inodes are by `ls`, which reads no 8 GB image.
const CHECK_IMAGES: &str = r#"sv=256
err() { errs="${errs}kdelinux: $*
"; nbad=$((nbad + 1)); }
# ls, not stat -c or wc: POSIX, and no 8 GB image is read.
size() { set -- $(ls -ln "$1" 2>/dev/null); echo "${5:-}"; }
ino() { set -- $(ls -di "$1" 2>/dev/null); echo "${1:-}"; }
esp=$t/@system/boot
[ -d "$t/etc.mstack.v" ] || { echo "kdelinux: etc.mstack.v isn't at the restored btrfs top level" >&2; exit 1; }
[ -d "$esp/EFI" ] || { echo "kdelinux: the restored ESP (@system/boot) has no EFI directory" >&2; exit 1; }
# The dump's image files: there, with their sizes.
img() {
  known="$known $1 "
  f=$t/$2
  if [ ! -f "$f" ]; then err "$2 (version $1) isn't at the restored top level"; return 0; fi
  [ "$3" = - ] || { n=$(size "$f"); [ "$n" = "$3" ] || err "$2 is ${n:-?} bytes, the dump's $3"; }
}
"#;

/// Each UKI against the images, and `ms NAME RW`: RW is 1 where the dump
/// found the layer's `rw/data`.
const CHECK_UKIS_AND_LAYERS: &str = r#"# Each UKI's version has its image file.
nuki=0; buki=
for u in "$esp"/EFI/Linux/kde-linux_*.efi; do
  [ -f "$u" ] || continue
  nuki=$((nuki + 1))
  n=${u##*/}; n=${n%.efi}; n=${n#kde-linux_}; v=${n%%+*}
  [ "$v" != "$booted" ] || buki=$u
  if [ -f "$t/kde-linux_$v.erofs" ]; then
    case $known in *" $v "*) ;; *) err "${u##*/}: version $v's image is here, but the dump hadn't it" ;; esac
  else
    case " $halves " in
      *" $v "*) echo "kdelinux: warning: ${u##*/}: version $v has no kde-linux_$v.erofs, as on the source (an interrupted update): it boots nothing" >&2 ;;
      *) err "${u##*/}: kde-linux_$v.erofs isn't at the restored top level: version $v boots nothing" ;;
    esac
  fi
done
[ "$nuki" -gt 0 ] || err "no EFI/Linux/kde-linux_*.efi on the restored ESP"
[ -n "$buki" ] || err "the booted version $booted has no UKI on the restored ESP"
[ -f "$t/kde-linux_$booted.erofs" ] || err "the booted version's kde-linux_$booted.erofs isn't at the restored top level"
# The /etc layers.
ms() {
  d=$t/etc.mstack.v/$1
  if [ ! -d "$d" ]; then err "etc.mstack.v/$1 isn't restored"; return 0; fi
  [ "$2" = 0 ] || [ -d "$d/rw/data" ] || err "etc.mstack.v/$1 has no rw/data (the /etc upper)"
}
"#;

/// `snap NAME`, a snapshot of /etc in `@system`.
const CHECK_SNAPSHOTS: &str = r#"snap() {
  d=$t/@system/$1
  [ -d "$d" ] || { err "@system/$1 isn't restored"; return 0; }
  [ "$(ino "$d")" = "$sv" ] || err "@system/$1 isn't a subvolume (its root's inode isn't $sv)"
}
"#;

/// The booted version's lower /etc layer, systemd-boot, and the verdict.
const CHECK_REST: &str = r#"if [ -n "$layer0" ]; then
  l=$(readlink "$t/etc.mstack.v/etc_$booted.mstack/layer@0") || l=
  [ "$l" = "$layer0" ] || err "etc.mstack.v/etc_$booted.mstack/layer@0 is ${l:-not a symlink}, not $layer0"
fi
for f in EFI/BOOT/BOOTX64.EFI EFI/systemd/systemd-bootx64.efi; do
  [ -f "$esp/$f" ] || err "$f isn't on the restored ESP"
done
[ -z "$errs" ] || { printf %s "$errs" >&2; echo "kdelinux: $nbad mismatches between the UKIs, the image files and the /etc layers in the restored tree" >&2; exit 1; }
echo "kdelinux: $nuki UKIs, each with its image file; the booted version $booted's UKI, image and /etc layers are there"
"#;

impl Builder<'_> {
    /// The dump's KDE Linux btrfs: the one on the top level's device.
    fn kdelinux_fs(&self, k: &Value) -> Option<Value> {
        let top = self.kname(k.get_str("top_device")?);
        self.layout
            .arr(&["storage", "btrfs"])
            .iter()
            .find(|fs| strs(fs.get("devices")).iter().any(|d| self.kname(d) == top))
            .cloned()
    }

    /// A device's kernel name, however the dump spells it: `dm-0` for
    /// `dm-0`, `/dev/dm-0`, `/dev/mapper/root` or `mapper/root` (a
    /// device-mapper device by its name), so the top level's device and the
    /// btrfs's devices compare equal (a mismatch would drop the shared
    /// snapshots silently: full copies, no error).
    pub(crate) fn kname(&self, d: &str) -> String {
        // autorewritten
        let d = d.strip_prefix("/dev/").unwrap_or(d);
        let mapped = d.strip_prefix("mapper/").and_then(|name| {
            self.layout
                .arr(&["storage", "dm_devices"])
                .iter()
                .find(|x| x.str_at(&["dm", "dm_name"]) == Some(name))?
                .get_str("name")
        });
        mapped.unwrap_or(d).to_string()
    }

    /// The mounts `btrfs_plans` plans shared snapshots by, for the btrfs
    /// whose devices are DEVS and subvolumes SUBS: on KDE Linux's, which no
    /// fstab names, the backup's tree, the top level at `/`, with each
    /// subvolume that isn't a snapshot of another listed one (nor a snapper
    /// slot) where the top level holds it.  So `@system/.etc.<epoch>`, each
    /// `etc_V.mstack` made from its origin's, and snapper's snapshots of a
    /// home are made after the restore as snapshots sharing their extents
    /// (Decision 6), from those restored before them.
    pub(crate) fn kdelinux_btrfs_mounts(&self, devs: &[String], subs: &[Sub]) -> Vec<Mount> {
        // autorewritten
        let top = of(&self.layout.v)
            .and_then(|k| k.get_str("top_device"))
            .map(|d| self.kname(d));
        if !top.is_some_and(|top| devs.iter().any(|d| self.kname(d) == top)) {
            return Vec::new();
        }
        let uuids: Vec<&str> = subs.iter().filter_map(|x| x.uuid.as_deref()).collect();
        let is_snapshot = |x: &Sub| x.parent_uuid.as_deref().is_some_and(|p| uuids.contains(&p));
        let in_slot = |path: &str| {
            super::shared::snapper_slot(path).is_some() || super::shared::slot_child(path).is_some()
        };
        let mut mounts = vec![Mount {
            target: "/".into(),
            subvol: String::new(),
        }];
        mounts.extend(
            subs.iter()
                .filter(|x| !is_snapshot(x) && !in_slot(&x.path))
                .map(|x| Mount {
                    target: format!("/{}", x.path),
                    subvol: x.path.clone(),
                }),
        );
        mounts
    }

    /// Where the source had mounted what the tree has at AT: the ESP's
    /// `/boot` for `/@system/boot` (`fat_time`'s options are the source
    /// mount's).
    pub(crate) fn kdelinux_source_at(&self, at: &str) -> Option<String> {
        let k = of(&self.layout.v)?;
        let source = match at {
            ESP_AT => k.str_at(&["esp", "mounted_at"]),
            "/" => k.get_str("top"),
            _ => None,
        };
        source.map(str::to_string)
    }

    /// The mount stage's tree on KDE Linux: the btrfs top level at the
    /// target (`subvol=/`, compressed as the source's was), then the ESP
    /// at `@system/boot`.
    pub(crate) fn kdelinux_mounts(&mut self, k: &Value) -> Vec<(String, Cmd)> {
        // autorewritten
        let t = &self.opts.target;
        let mut mounts = Vec::new();

        let top = k.get_str("top").unwrap_or("/system");
        let mut opts = "subvol=/".to_string();
        if let Some(compress) = self.kdelinux_compress(top) {
            opts = format!("{opts},{compress}");
        }
        let top_device = k.get_str("top_device");
        let restored = top_device.and_then(|d| {
            let d = self.kname(d);
            Some((self.names.dev(&d)?, d))
        });
        match restored {
            Some((node, d)) => mounts.push((
                "/".to_string(),
                Cmd::new(&["mount", "-t", "btrfs", "-o", &opts, &node, t]).why(format!(
                    "KDE Linux: the btrfs top level ({d}, the source's {top}), / of the backup's tree: the image files, etc.mstack.v and @system"
                )),
            )),
            None => self.problems.push(format!(
                "KDE Linux: the btrfs top level is on {}, which isn't restored",
                top_device.unwrap_or("a device the dump doesn't name")
            )),
        }

        let esp = k.str_at(&["esp", "device"]);
        let fstype = esp
            .and_then(|d| self.layout.content(d))
            .and_then(|c| c.get_str("type"))
            .unwrap_or("vfat");
        match esp.and_then(|d| Some((self.names.dev(d)?, d))) {
            Some((node, d)) if checks::ESP_INSIDE_TOP => mounts.push((
                ESP_AT.to_string(),
                Cmd::new(&["mount", "-t", fstype, "-o", "defaults", &node, &format!("{t}{ESP_AT}")])
                    .why(format!("KDE Linux: the ESP ({d}), @system/boot in the backup's tree (gpt-auto mounts it at /boot)")),
            )),
            _ => self.problems.push("KDE Linux: the dump names no ESP that's restored, and the UKIs are on it".into()),
        }
        mounts
    }

    /// The compress option the source had its btrfs mounted with at TOP,
    /// by the last mount there: the one on top.
    fn kdelinux_compress(&self, top: &str) -> Option<&str> {
        // autorewritten
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let mount = mounts
            .iter()
            .rfind(|m| m.get_str("target") == Some(top) && m.get_str("fstype") == Some("btrfs"))?;
        ["options", "super_options"]
            .into_iter()
            .filter_map(|key| mount.get_str(key))
            .flat_map(|options| options.split(','))
            .find(|o| o.starts_with("compress=") || o.starts_with("compress-force="))
    }

    /// What version 1 doesn't restore on KDE Linux (plan problems), and
    /// what the plan should say (notes).
    fn kdelinux_problems(&mut self, k: &Value) {
        self.kdelinux_unknown_source(k);
        self.kdelinux_half_versions(k);
        self.kdelinux_untried();
        self.kdelinux_fit(k);
        self.kdelinux_full_qgroups(k);
        self.kdelinux_luks_name();
        self.kdelinux_loader_variables();
    }

    /// A source that isn't the one version 1 knows.
    fn kdelinux_unknown_source(&mut self, k: &Value) {
        // autorewritten
        for refusal in strs(k.get("refusals")) {
            self.problems
                .push(format!("the dump refused this system: {refusal}"));
        }
        // Only a plain `false` counts: a dump that doesn't say is taken.
        if k.get_bool("restored_marker_present") == Some(false) {
            self.problems.push(format!(
                "KDE Linux: the source has no {MARKER}, the file the boot stage's gate and \
                 `load status` take to mean the restore is done: a layout bko-holt hasn't seen"
            ));
        }
        let layout = k.get_str("layout");
        if layout != Some(LAYOUT_V1) {
            self.problems.push(format!(
                "KDE Linux: version 1 restores the RootFSv3 layout with etc-mstack only (a btrfs \
                 top level holding @system, etc.mstack.v and the image files); the dump's layout \
                 is {}",
                layout.unwrap_or("not one it recognised")
            ));
        }
        let editions = crate::sysupdate::checks::KDE_VARIANTS;
        let variant = k.get_str("variant_id").unwrap_or_default();
        if !editions.contains(&variant) {
            self.problems.push(format!(
                "KDE Linux: version 1 restores the {} edition only; this is {variant:?} \
                 (VARIANT_ID)",
                editions.join(", ")
            ));
        }
    }

    /// The versions with a UKI and no image, or the reverse: a problem only
    /// when it is the one the system boots.
    fn kdelinux_half_versions(&mut self, k: &Value) {
        // autorewritten
        for half in objs(k.get("half_versions")) {
            let version = half.get_str("version").unwrap_or_default();
            let missing = half.get_str("missing").unwrap_or_default();
            if half.get_bool("booted") == Some(true) {
                self.problems.push(format!(
                    "KDE Linux: the booted version {version} was half there on the source (no \
                     {missing}): the restored system would boot nothing; back up again once it \
                     boots whole"
                ));
            } else {
                self.notes.push(format!(
                    "KDE Linux: version {version} was half there on the source (no {missing}: an \
                     interrupted update), restored as it was; the next `updatectl update` \
                     finishes or replaces it"
                ));
            }
        }
    }

    /// What the machine, the flags or the homes ask for that version 1
    /// doesn't do.
    fn kdelinux_untried(&mut self) {
        // autorewritten
        if !self.layout.uefi() {
            self.problems
                .push("KDE Linux with BIOS boot isn't restored: it boots UEFI only".into());
        }
        if self.opts.new_uuids {
            self.problems.push(
                "KDE Linux with --new-uuids isn't restored in version 1: nothing names a UUID \
                 (gpt-auto finds the root and the ESP by partition type), but no test has tried \
                 it yet"
                    .into(),
            );
        }
        if self.opts.fitting() {
            self.problems.push(not_fitted(self.opts.fit_flags()));
        }
        let homed: Vec<&str> = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .filter(|m| {
                m.get_str("source")
                    .is_some_and(|x| x.starts_with(checks::HOMED_MAPPER_PREFIX))
            })
            .filter_map(|m| m.get_str("target"))
            .collect();
        if !homed.is_empty() {
            self.problems.push(format!(
                "KDE Linux: {} {} an active systemd-homed home (its LUKS image mapped and \
                 mounted), which version 1 doesn't restore",
                homed.join(", "),
                if homed.len() == 1 { "is" } else { "are" }
            ));
        }
    }

    /// The image files against the btrfs's partition: an image that
    /// can't fit is a problem (the generic fit check counts bytes used).
    /// Sizes past 2^64 bytes (a crafted dump's) are the most there is, not
    /// wrapped round.
    fn kdelinux_fit(&mut self, k: &Value) {
        // autorewritten
        let images: u64 = objs(k.get("images"))
            .iter()
            .filter_map(|i| i.get_u64("size"))
            .fold(0, u64::saturating_add);
        let layout = self.layout;
        let partition_bytes = |name: &str| {
            layout.disks.iter().find_map(|disk| {
                let part = disk.parts.iter().find(|p| p.name == name)?;
                Some(part.sectors.saturating_mul(disk.sector_size.max(512)))
            })
        };
        // From the top level's device (LUKS's, say) down to the partition it
        // is on, four steps at most: a crafted dump's may go round.
        let top = k.get_str("top_device").map(|d| self.kname(d));
        let partition = std::iter::successors(top, |d| layout.slaves(d).into_iter().next())
            .take(5)
            .find_map(|d| partition_bytes(&d).map(|bytes| (d, bytes)));
        let Some((partition, bytes)) = partition else {
            return;
        };
        if images > bytes {
            self.problems.push(format!(
                "KDE Linux: the image files take {} ({images} bytes), more than the btrfs's \
                 partition {partition} holds here ({})",
                crate::report::human(images),
                crate::report::human(bytes)
            ));
        }
    }

    fn kdelinux_full_qgroups(&mut self, k: &Value) {
        // autorewritten
        let Some(fs) = self.kdelinux_fs(k) else {
            return;
        };
        if fs.get_bool("quota_enabled") == Some(true) && !self.btrfs_squota(&fs) {
            self.notes.push(
                "KDE Linux: the source's btrfs has full qgroups, not simple quotas \
                 (kde-linux-btrfs.service turns simple quotas on at every boot): restored as the \
                 source had them"
                    .into(),
            );
        }
    }

    /// LUKS without crypttab: gpt-auto names the volume; the restore
    /// opens it by the dump's name (`luks()`, the dm device's own).
    fn kdelinux_luks_name(&mut self) {
        // autorewritten
        if !self.layout.arr(&["storage", "crypttab"]).is_empty() {
            return;
        }
        let gpt_auto = checks::GPT_AUTO_LUKS_NAME;
        for d in self.layout.arr(&["storage", "dm_devices"]) {
            if d.str_at(&["dm", "target"]) != Some("crypt") {
                continue;
            }
            let name = d.str_at(&["dm", "dm_name"]).unwrap_or_default();
            self.notes.push(if name == gpt_auto {
                format!(
                    "KDE Linux: the LUKS volume (gpt-auto's {name}, no crypttab) gets a new \
                     header with the source's UUID, label and parameters, and is opened as {name} \
                     for the restore; its passphrase is asked for anew (no TPM2 or FIDO2 token is \
                     lost: the installer enrols none)"
                )
            } else {
                format!(
                    "KDE Linux: the LUKS volume was open as {name}, not gpt-auto's {gpt_auto}: \
                     the restore opens it as {name}; the restored system's gpt-auto opens it as \
                     {gpt_auto}"
                )
            });
        }
    }

    /// The loader's variables load doesn't restore (efi.rs records them).
    fn kdelinux_loader_variables(&mut self) {
        // autorewritten
        let Some(vars) = self.layout.v.at(&["boot", "efi", "loader_interface"]) else {
            return;
        };
        let default = vars.get_str("loader_entry_default").unwrap_or_default();
        if !default.is_empty() {
            self.notes.push(format!(
                "KDE Linux: the source's systemd-boot default was set to {default} \
                 (LoaderEntryDefault, `bootctl set-default`), which isn't restored: the restored \
                 machine boots the newest version until it's set again"
            ));
        }
        if vars.get_str("loader_config_timeout").is_some() {
            self.notes.push(
                "KDE Linux: LoaderConfigTimeout (the hidden boot menu) isn't restored: the \
                 restored machine shows the menu for loader.conf's timeout until its first clean \
                 shutdown after a blessed boot hides it again"
                    .into(),
            );
        }
        if vars.get_bool("loader_system_token") == Some(true) {
            self.notes.push(
                "KDE Linux: LoaderSystemToken isn't restored: systemd-boot doesn't credit the \
                 restored loader/random-seed until the restored system sets a token of its own \
                 (harmless)"
                    .into(),
            );
        }
    }

    /// The check's expectations, from boot.sysupdate.kdelinux.
    fn kdelinux_want(k: &Value) -> Want {
        // autorewritten
        let images = objs(k.get("images"));
        // The dump notes an mstack's `rw/data` with the image of its version.
        let had_rw_data = |mstack: &str| {
            images
                .iter()
                .filter(|i| i.get_bool("etc_mstack_rw_data") == Some(true))
                .filter_map(|i| i.get_str("version"))
                .any(|version| mstack == format!("etc_{version}.mstack"))
        };
        Want {
            images: images
                .iter()
                .map(|i| {
                    (
                        s(i, "version").unwrap_or_default(),
                        s(i, "file").unwrap_or_default(),
                        i.get_u64("size"),
                    )
                })
                .collect(),
            booted: s(k, "booted_version").unwrap_or_default(),
            halves: objs(k.get("half_versions"))
                .iter()
                .filter(|half| half.get_bool("booted") != Some(true))
                .filter_map(|half| s(half, "version"))
                .collect(),
            mstacks: strs(k.get("mstacks"))
                .into_iter()
                .map(|mstack| {
                    let rw_data = had_rw_data(&mstack);
                    (mstack, rw_data)
                })
                .collect(),
            etc_snapshots: strs(k.get("etc_snapshots")),
            layer0: s(k, "layer0"),
        }
    }

    /// The boot stage on KDE Linux (docs/design/kde-linux.md, "load").
    pub(crate) fn kdelinux_boot(&mut self, k: &Value) -> Vec<Cmd> {
        // autorewritten
        self.kdelinux_problems(k);
        let t = self.opts.target.clone();
        let as_they_were = "KDE Linux: the ESP, the UKIs, loader.conf, the image files and the \
                            /etc layers are restored as they were; no initramfs, no bootctl \
                            install, no chroot";
        let mut out = vec![
            Cmd::note(format!(
                "refuses to start unless {t}/{MARKER} is there: the restored btrfs top level (a \
                 file only the restore writes)"
            )),
            self.atimes_cmd(&t, "if-missing"),
            Cmd::note(as_they_were),
        ];
        self.notes.push(as_they_were.into());

        let want = Self::kdelinux_want(k);
        // Boot counting: names kept as they were.
        for uki in self.layout.arr(&["boot", "sysupdate", "ukis"]) {
            let is_booted = uki.get_str("version") == Some(&want.booted);
            let is_counted = uki.get_u64("tries_left").is_some();
            if let Some(name) = uki.get_str("name").filter(|_| is_booted && is_counted) {
                self.notes.push(format!(
                    "KDE Linux: the booted version's UKI is still {name}, with a boot counter \
                     (backed up before its boot was blessed): kept as it was, so the restored \
                     machine's first boot counts it down again"
                ));
            }
        }
        out.push(
            Cmd::new(&["sh", "-c", &check_script(&t, &want)])
                .why(
                    "each UKI has its image file with the dump's size, the booted version's UKI, \
                     image and /etc layers are there, and systemd-boot is on the ESP, in the \
                     restored tree",
                )
                .warns(),
        );

        if self.layout.uefi() && !self.opts.no_nvram {
            out.extend(self.efi_entries());
        }
        out.push(
            log_copy(&format!("{t}/@system"), &format!("{t}/{LOG}"))
                .why("this restore's log, on the restored system (@system's /var/log)"),
        );
        out.extend(self.boot_tail(&t));
        out
    }
}

#[cfg(test)]
mod tests;
