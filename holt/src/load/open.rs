//! The `open` stage (holt-json.md, "Resume after a reboot: the `open`
//! stage", J14; RT10o): what assemble made, opened again without making
//! anything.  `--only open --commit` is a resume's way on after a reboot
//! (or after `--only close`) once status finds the containers there, closed.
//!
//! Each builder of assemble's (md, LUKS, LVM and ZFS in commands.rs, GELI,
//! UFS and softraid in other/) calls its `open_*` here as it plans what it
//! makes.  That pushes the opening's steps onto `Builder::openers` in
//! assemble's order, so what sits on something is opened after it.  The
//! steps of an opening:
//!
//! 1. A read-back (`open_check`): the member devices still hold what the
//!    layout says they held, by type and identifier, read by bko-holt's own
//!    probe (readback.rs, `identity`).  A device that doesn't stops the
//!    stage there, named, before anything is opened on it.  Besides a
//!    member whose container the layout doesn't record, two have none:
//!    softraid, whose script looks for the metadata itself (the probe
//!    doesn't know it), and UFS, which is no container.
//! 2. The opening command, guarded so that what is open already is left as
//!    it is: `mdadm --assemble`, `cryptsetup open`, `vgchange --activate y`
//!    with `--devices`, `zpool import -N` (and `zfs load-key`), `geli
//!    attach`, `bioctl -c C` on a chunk with softraid metadata.
//! 3. For md and LUKS, after the opening or its skip: the node is open on
//!    the members just read back (`on_members`), never another disk's.
//!
//! An md array that can do without a member (a mirror, RAID 4, 5, 6 or 10)
//! is the exception to 1 and 3: it is opened without a member that isn't
//! its own any more, or that missed something (it dropped out), and that is
//! said (`without_some`).
//!
//! Nothing is created, formatted or wiped: no step here has a `create`, a
//! `-C force` or an `init`, and mdadm's `--uuid` only picks the array to
//! assemble.  What a step does change, a resume needs so: an LV that close
//! made read-only is writable again, a renamed pool's mountpoint is set, and
//! a FreeBSD UFS that a power cut stopped is put right (`open_ufs`).
//!
//! After its commands the stage's read-back is assemble's status row
//! (exec.rs): every node assemble makes is there, and every pool imported.
//!
//! The stage isn't in the text plan or `plan_sha256` (both are the
//! `WRITING` stages'): its commands follow from the same layout, mapping and
//! keys as assemble's.  `--only open` prints them without `--commit`.

use super::commands::{Builder, Cmd, dq_escape, echo_for, lvm_argv, zvol_wait};
use super::{RUN_DIR, shell_quote};
use crate::json::Value;

/// WORDS as a shell command line: each quoted where it needs to be.
fn quoted<S: AsRef<str>>(words: &[S]) -> String {
    let words: Vec<String> = words.iter().map(|w| shell_quote(w.as_ref())).collect();
    words.join(" ")
}

/// What `open`'s read-back of a member compares: the source's content as
/// the layout has it, its `uuid` cleared where load couldn't give the made
/// one the source's (illumos' pools, a pool whose GUID the dump lacks).
pub(crate) fn identity_of(content: &Value, keep_uuid: bool) -> Value {
    let mut want = content.clone();
    if !keep_uuid {
        want.put("uuid", Value::Null);
    }
    want
}

/// The types `open` reads back before opening (readback.rs, `identity`).
pub(crate) fn is_container(ty: &str) -> bool {
    matches!(
        ty,
        "crypto_LUKS" | "linux_raid_member" | "LVM2_member" | "zfs_member" | "geli"
    )
}

/// The check after an md or LUKS opening (sh): NODE is open on each of
/// MEMBERS, by sysfs: each member's `holders` names NODE's device.
///
/// A node of the layout's name may be there already, not opened by this
/// stage: an old disk's array that udev assembled at the same node (load
/// keeps the md UUID), or a container the user opened by hand under the
/// crypttab name.  The stages after open would then write into it, so it
/// stops here, named.
pub(crate) fn on_members(node: &str, members: &[&str]) -> String {
    // autorewritten
    // $n is NODE's kernel name (md127, dm-0), $b the member's.
    format!(
        "n=$(basename \"$(readlink -f {node_word})\"); \
         for m in {member_words}; do \
             b=$(basename \"$(readlink -f \"$m\")\"); \
             [ -e /sys/class/block/\"$b\"/holders/\"$n\" ] || {{ \
                 {echo} \"{node_text} is open, but not on $m \
                 (another disk's, or opened without it): \
                 left alone; close it, then run open again\" >&2; \
                 exit 1; \
             }}; \
         done",
        node_word = shell_quote(node),
        member_words = quoted(members),
        // The message has NODE in it, and each member by way of $m.
        echo = echo_for(&[&[node], members].concat()),
        node_text = dq_escape(node),
    )
}

impl Builder<'_> {
    /// The read-back before an opening: DEV, made for the layout's SRC,
    /// still holds what SRC held (its type and identifier).  Nothing when the
    /// layout records no container there (the opening command checks it
    /// itself, as `geli attach` and `mdadm --assemble --uuid` do).
    pub(crate) fn open_check(&mut self, src: &str, dev: &str, keep_uuid: bool) {
        let content = self.layout.content(src);
        if let Some(c) = content.filter(|c| c.get_str("type").is_some_and(is_container)) {
            let want = identity_of(c, keep_uuid);
            self.openers.push(Cmd::read_back(dev, &want));
        }
    }
}

/// How many of its MEMBERS an md array of LEVEL runs without for sure.
pub(crate) fn can_miss(level: &str, members: usize) -> usize {
    let all_but_one = members.saturating_sub(1);
    match level {
        "raid1" => all_but_one,
        "raid4" | "raid5" | "raid10" => all_but_one.min(1),
        "raid6" => all_but_one.min(2),
        _ => 0,
    }
}

/// The opening (sh) of an array that can do without some of MEMBERS: those
/// that are there with its UUID (as mdadm prints it) are put together, by
/// ASSEMBLE and their names, and mdadm leaves out what missed something of
/// the others'.  One that is there already without one of them is stopped
/// first, for mdadm to choose: somebody may have started the wrong half.
/// Never another disk's (`on_members`), nor one that has another disk's
/// member too.
fn without_some(node: &str, uuid: &str, members: &[&str], assemble: &str) -> String {
    // autorewritten
    let (node_word, member_words) = (shell_quote(node), quoted(members));
    let stop = stop_holders("\"$@\"");
    // For the messages' "...": without what sh would read there.
    let named = node.replace(['"', '\\', '$', '`'], "");
    [
        // held looks at the array as it is now: $n its kernel name, $k how
        // many of MEMBERS it is on, $out the others.  (Where NODE's directory
        // isn't there either, readlink says nothing and $n is empty: the -
        // then keeps `holders/` itself from counting.)
        format!(
            "held() {{ \
                 n=$(basename \"$(readlink -f {node_word})\"); k=0; out=; \
                 for m in {member_words}; do \
                     b=$(basename \"$(readlink -f \"$m\")\"); \
                     if [ -e /sys/class/block/\"$b\"/holders/\"${{n:--}}\" ]; \
                     then k=$((k + 1)); \
                     else out=\"$out $m\"; \
                     fi; \
                 done; \
             }}"
        ),
        // "$@": those of MEMBERS that are there with the array's UUID.
        format!(
            "set --; \
             for m in {member_words}; do \
                 mdadm --examine --export \"$m\" 2>/dev/null | grep -qx MD_UUID={uuid} \
                 && set -- \"$@\" \"$m\"; \
             done"
        ),
        format!(
            "[ $# -gt 0 ] || {{ \
                 echo \"{named}: none of its members is there: nothing opened\" >&2; exit 1; \
             }}"
        ),
        // Assembled where it isn't there, or is there on only some of "$@".
        // (On none of them, it is another disk's: the next step ends there.)
        format!(
            "held; \
             if [ ! -e {node_word} ] || {{ [ $k -gt 0 ] && [ $k -lt $# ]; }}; then \
                 {stop}; \
                 {assemble} \"$@\" || exit; \
                 held; \
             fi"
        ),
        // It is on some of MEMBERS now, and if not on all, on nothing else.
        format!(
            "[ $k -gt 0 ] && {{ \
                 [ -z \"$out\" ] || [ \"$(ls /sys/class/block/\"$n\"/slaves | wc -l)\" -eq $k ]; \
             }} || {{ \
                 echo \"{named} is open, but not on$out (another disk's): \
                 left alone; close it, then run open again\" >&2; exit 1; \
             }}"
        ),
        format!(
            "for m in $out; do \
                 echo \"warning: {named} runs without $m, \
                 which isn't one of its members any more, \
                 or missed what was written to the others: \
                 mdadm --zero-superblock $m, then mdadm {named} --add $m, \
                 copies it all there again\" >&2; \
             done"
        ),
    ]
    .join("; ")
}

/// Stops (sh) the arrays that MEMBERS, words of a shell, are in.
fn stop_holders(members: &str) -> String {
    // autorewritten
    format!(
        "for m in {members}; do \
             b=$(basename \"$(readlink -f \"$m\")\"); \
             for h in /sys/class/block/\"$b\"/holders/md*; do \
                 [ -e \"$h\" ] || continue; \
                 mdadm --stop \"/dev/${{h##*/}}\" || {{ \
                     echo \"close what is on /dev/${{h##*/}}, then run open again\" >&2; exit 1; \
                 }}; \
             done; \
         done"
    )
}

/// The md UUID as mdadm prints it: four colon-separated groups of eight
/// lower-case digits, however UUID groups its 32.  None where UUID hasn't 32.
fn mdadm_uuid(uuid: &str) -> Option<String> {
    let hex = uuid.replace(|c: char| !c.is_ascii_hexdigit(), "");
    let hex = hex.to_ascii_lowercase();
    (hex.len() == 32).then(|| [&hex[..8], &hex[8..16], &hex[16..24], &hex[24..]].join(":"))
}

impl Builder<'_> {
    /// md: the members read back, then `mdadm --assemble` by the array's
    /// UUID onto its node, unless the node is there.  An array the rescue
    /// system assembled by itself from these members (udev's incremental
    /// assembly, under another name, `/dev/md127`) is stopped first: it's
    /// this array, its members just read back as the layout's.
    ///
    /// One of a LEVEL that can do without a member goes without one that
    /// isn't its own any more, or that is behind the others
    /// (`without_some`): there a failed read-back is only a warning.
    pub(crate) fn open_md(
        &mut self,
        name: &str,
        node: &str,
        uuid: Option<&str>,
        level: &str,
        members: &[(String, String)],
    ) {
        // autorewritten
        let first_check = self.openers.len();
        for (src, dev) in members {
            self.open_check(src, dev, true);
        }
        let devs: Vec<&str> = members.iter().map(|(_, dev)| dev.as_str()).collect();
        let uuid_option = uuid.map(|u| format!("--uuid={u}"));
        let mut assemble = vec!["mdadm", "--assemble", node, "--run"];
        assemble.extend(uuid_option.as_deref());

        let step = if can_miss(level, members.len()) > 0
            && let Some(uuid) = uuid.and_then(mdadm_uuid)
        {
            // The script looks at each member's UUID itself, and says which
            // it leaves out: no read-back of one ends the stage.
            for check in &mut self.openers[first_check..] {
                check.warns = true;
            }
            let script = without_some(node, &uuid, &devs, &quoted(&assemble));
            Cmd::new(&["sh", "-c", &script]).warns().why(format!(
                "md array {name}: assembled from its members as they are, nothing made \
                 (unless {node} is there already, on all of them); \
                 one that is behind the others, or isn't its own any more, is left out and named"
            ))
        } else {
            assemble.extend(&devs);
            let script = format!(
                "[ -e {node_word} ] || {{ {stop}; {assemble} || exit; }}; {check}",
                node_word = shell_quote(node),
                stop = stop_holders(&quoted(&devs)),
                assemble = quoted(&assemble),
                check = on_members(node, &devs),
            );
            Cmd::new(&["sh", "-c", &script]).why(format!(
                "md array {name}: assembled from its members as they are, nothing made \
                 (unless {node} is there already); then each member must be in it"
            ))
        };
        self.openers.push(step);
    }
}

impl Builder<'_> {
    /// LUKS: the container read back, then `cryptsetup open` with the key
    /// it was made or written back with (KEY: --key-file's, or load's
    /// temporary key; None asks on the terminal, text mode only), unless
    /// /dev/mapper/OPEN_AS (as `dm_escaped` has it) is there.
    pub(crate) fn open_luks(&mut self, under: &str, dev: &str, open_as: &str, key: Option<&str>) {
        self.open_check(under, dev, true);
        self.opened.push(super::vgname::Opened {
            name: crate::sys::dm_escaped(open_as),
            uuid: self.layout.content(under).and_then(|c| c.get_str("uuid")).map(str::to_string),
        });
        let mut o = vec!["cryptsetup".to_string(), "open".into()];
        if let Some(k) = key {
            o.push(format!("--key-file={k}"));
        }
        o.push(dev.to_string());
        o.push(open_as.to_string());
        let open = o.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
        let mapper = format!("/dev/mapper/{}", crate::sys::dm_escaped(open_as));
        let node = shell_quote(&mapper);
        self.openers.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!("[ -e {node} ] || {open} || exit; {}", on_members(&mapper, &[dev])),
            ])
            .why(format!(
                "LUKS on {dev}: opened as {open_as}, nothing made (unless it is open already); then it must be open on {dev}"
            )),
        );
    }

    /// LVM: each physical volume read back, the LVs the source had
    /// read-only made writable again (close made them read-only; the
    /// restore writes into them, and close sets it back), then the group
    /// activated with `--devices`, its ACTIVATION_SKIP LVs too (close
    /// set those flags; assemble's run had them active).  `vgchange -ay` of
    /// an active group changes nothing.
    pub(crate) fn open_vg(&mut self, vg: &str, devices: &str, pvs: &[(String, String)], read_only: &[String]) {
        for (src, dev) in pvs {
            self.open_check(src, dev, true);
        }
        for full in read_only {
            let lvs = lvm_argv("lvs", devices, &["--noheadings", "-o", "lv_permissions", full])
                .iter()
                .map(|w| shell_quote(w))
                .collect::<Vec<_>>()
                .join(" ");
            let rw = lvm_argv("lvchange", devices, &["--permission", "rw", full])
                .iter()
                .map(|w| shell_quote(w))
                .collect::<Vec<_>>()
                .join(" ");
            self.openers.push(
                Cmd::new(&["sh", "-c", &format!("p=$({lvs}) || exit; case $p in *read-only*) {rw} ;; esac")])
                    .why(format!("{full}: writable while the stages write (read-only on the source: close sets it back)")),
            );
        }
        self.open_lv_size(vg, devices);
        self.openers.push(
            Cmd::new(&lvm_argv(
                "vgchange",
                devices,
                &["--activate", "y", "--ignoreactivationskip", vg],
            ))
            .why(format!("volume group {vg}: activated as it is, nothing made")),
        );
    }

    /// The gate before group VG is activated, where a disk of it is fitted
    /// with `--fit SRC=fill` or `fill-lv` (holt-json.md, "Fill that grows
    /// one LV too"): the one LV fill-lv grows must be this plan's size, by
    /// LVM's metadata on DEVICES (after the unlock, for a PV inside LUKS,
    /// which status can't read before).  Both write the same table, so
    /// after a reboot lost the record nothing else tells them apart.
    fn open_lv_size(&mut self, vg: &str, devices: &str) {
        let fitted: Vec<(String, super::fit::By)> = self
            .names
            .mapping
            .pairs
            .iter()
            .filter_map(|(src, _)| Some((src.clone(), self.opts.fit_by(src)?)))
            .collect();
        for (src, by) in fitted {
            if !matches!(by, super::fit::By::Fill | super::fit::By::FillLv) {
                continue;
            }
            let Some(at) = super::fit::fill_lv_at(&self.layout.v, &src).filter(|a| a.vg == vg) else {
                continue;
            };
            let other = if by == super::fit::By::Fill {
                super::fit::By::FillLv
            } else {
                super::fit::By::Fill
            };
            let full = at.full();
            let tgt = self.names.mapping.target_of(&src).unwrap_or_default().to_string();
            let lvs = lvm_argv(
                "lvs",
                devices,
                &["--noheadings", "--nosuffix", "--units", "b", "-o", "lv_size", &full],
            )
            .iter()
            .map(|w| shell_quote(w))
            .collect::<Vec<_>>()
            .join(" ");
            // $s is the script's: each value is escaped, not the message.
            let (esrc, etgt) = (dq_escape(&src), dq_escape(&tgt));
            let msg = format!(
                "{esrc} -> /dev/{etgt}: the table there is this layout's, and {} is $s bytes there, this plan makes it {} bytes ({}): {} made it; run the stages with the fit that wrote it, or --erase /dev/{etgt} to start again",
                dq_escape(&full),
                at.bytes,
                crate::report::human(at.bytes),
                other.flag(&esrc)
            );
            self.openers.push(
                Cmd::new(&[
                    "sh",
                    "-c",
                    &format!(
                        "s=$({lvs}) || exit; s=$(echo $s); [ \"$s\" = {} ] || {{ {} \"{msg}\" >&2; exit 1; }}",
                        at.bytes,
                        echo_for(&[&src, &tgt, &full])
                    ),
                ])
                .why(format!(
                    "{full}: this plan's size ({}) before the group is activated; {} writes the same table with {full} another size",
                    crate::report::human(at.bytes),
                    other.flag(&src)
                )),
            );
        }
    }

    /// ZFS: each leaf read back (its pool GUID too, where load gave the
    /// pool the source's: `keep_guid`), then the pool imported by that GUID
    /// (else by name) from these devices alone, without mounting (`-N`;
    /// mount mounts), under --target, unless a pool of its name here is
    /// imported already; its encryption roots' keys loaded (--key-file's,
    /// or load's temporary key: boot points keylocation back at the
    /// source's), its renamed pool's mountpoint as assemble set it, and its
    /// zvols waited for.  `-f`: a pool a reboot left imported (never
    /// exported) names the rescue system's earlier hostid.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_pool(
        &mut self,
        name: &str,
        here: &str,
        guid: Option<&str>,
        leaves: &[(String, String)],
        keys: &[(String, String)],
        mountpoint: bool,
        zvols: &[String],
    ) {
        let keep_guid = guid.is_some() && self.fam != Some(crate::other::Family::Illumos);
        for (src, dev) in leaves {
            self.open_check(src, dev, keep_guid);
        }
        let (c, hostid) = self.pool_import(name, here, guid, leaves);
        let c = c.why(format!(
            "ZFS pool {name}: imported from its own disks, nothing made or mounted (unless {here} is imported already){}",
            hostid.map_or_else(String::new, |h| format!(", {}", super::commands::hostid_words(h)))
        ));
        self.openers.push(c);
        for (ds, key) in keys {
            self.openers.push(zfs_load_key(ds, key));
        }
        if mountpoint {
            self.openers.push(
                Cmd::new(&["zfs", "set", &format!("mountpoint=/{name}"), here])
                    .why(format!("{here} mounts where {name} does, as assemble set it")),
            );
        }
        let on_linux = self.fam.is_none_or(crate::other::Family::on_linux);
        for zv in zvols.iter().filter(|_| on_linux) {
            self.openers.push(zvol_wait(zv));
        }
    }

    /// The import of pool NAME (HERE on this system) from its LEAVES'
    /// devices alone, by its GUID where load gave the pool the source's
    /// (else by name), without mounting, under --target, unless a pool
    /// named HERE is imported already: a `sh -c`, under the source's hostid
    /// where the dump has one (F6; that hostid given back), with no why.
    /// The open stage's, and assemble's import again of a pool whose
    /// source's vdevs record a `devid` or `phys_path` (`pool_rescan`).
    pub(crate) fn pool_import(
        &self,
        name: &str,
        here: &str,
        guid: Option<&str>,
        leaves: &[(String, String)],
    ) -> (Cmd, Option<u64>) {
        let illumos = self.fam == Some(crate::other::Family::Illumos);
        let keep_guid = guid.is_some() && !illumos;
        let mut a: Vec<String> = ["zpool", "import", "-f", "-N", "-o", "cachefile=none", "-R"]
            .iter()
            .map(ToString::to_string)
            .collect();
        a.push(self.opts.target.clone());
        if illumos {
            // illumos' -d takes a directory only.
            a.extend(["-d".into(), "/dev/dsk".into()]);
        } else {
            for (_, d) in leaves {
                a.extend(["-d".into(), d.clone()]);
            }
        }
        let id = match guid {
            Some(g) if keep_guid => g.to_string(),
            _ => name.to_string(),
        };
        if here == name {
            a.push(id);
        } else {
            a.extend(["-t".into(), id, here.to_string()]);
        }
        let import = a.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
        let qh = shell_quote(here);
        // Under the source's hostid, as assemble made it (F6): the labels
        // it writes from here on, the export's too, carry the source's.
        let hostid = self.source_hostid(name);
        let script = match hostid {
            Some(h) => format!(
                "zpool list -H -o name {qh} >/dev/null 2>&1 && exit 0; {}",
                super::commands::under_hostid(h, &[], &import, &[])
            ),
            None => format!("zpool list -H -o name {qh} >/dev/null 2>&1 || {import}"),
        };
        let mut c = Cmd::new(&["sh", "-c", &script]);
        if hostid.is_some() {
            c = c.warns().may_lack(super::commands::HOSTID_MAY_LACK);
        }
        (c, hostid)
    }
}

/// ZFS encryption root DS's key loaded from the file KEY (the one
/// assemble made it with), unless it is loaded already.
pub(crate) fn zfs_load_key(ds: &str, key: &str) -> Cmd {
    let q = shell_quote(ds);
    let loc = shell_quote(&format!("file://{key}"));
    Cmd::new(&[
        "sh",
        "-c",
        &format!("[ \"$(zfs get -H -o value keystatus {q})\" = available ] || zfs load-key -L {loc} {q}"),
    ])
    .why(format!("ZFS encryption root {ds}: its key, the one assemble made it with"))
}

impl Builder<'_> {
    /// GELI: the provider read back, then `geli attach` with the key it was
    /// made with (ATTACH: assemble's own key arguments; empty asks on the
    /// terminal, text mode only), unless its .eli node is there.
    pub(crate) fn open_geli(&mut self, src: &str, dev: &str, eli: &str, attach: &[String]) {
        self.open_check(src, dev, true);
        let mut a = vec!["geli".to_string(), "attach".into()];
        a.extend(attach.iter().cloned());
        a.push(dev.to_string());
        let at = a.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
        self.openers.push(
            Cmd::new(&["sh", "-c", &format!("[ -e {} ] || {at}", shell_quote(eli))])
                .why(format!("GELI on {dev}: attached, nothing made (unless {eli} is there already)")),
        );
    }

    /// A UFS of a run that a power cut stopped: FreeBSD's kernel mounts none
    /// that wasn't unmounted (no journal is played back by mount, as ext4's
    /// is), so `fsck_ffs -fp` puts it right first.  -f: a whole check; one by
    /// the soft updates journal alone left files that no directory names.
    /// Again until there are none: clearing such a directory leaves its files
    /// so (15.1, 2026-12-28: 5472 files after the first, 36 after the next).
    /// What -p won't do unasked (`fsck_ffs -y`) may lose files and leaves
    /// others in lost+found, which the source hadn't: the stage ends there
    /// and says to start again.
    pub(crate) fn open_ufs(&mut self, src: &str, dev: &str) {
        self.openers.push(
            Cmd::script(
                "[ -e \"$1\" ] || { echo \"$1 isn't there: the restore was to another disk, or that disk has another name now (disks are numbered anew at each start)\" >&2; exit 1; }; ! mount -p | awk '{ print $1 }' | grep -qxF \"$1\" || exit 0; n=0; while [ $n -lt 20 ] && fsck_ffs -fp \"$1\"; do fsck_ffs -fn \"$1\" | grep -q '^UNREF' || exit 0; n=$((n + 1)); done; echo \"$1: its file system was cut off in the middle of a write, and fsck_ffs -fp can't put it right: start again (bko-rescue's Start again, or --only partition with --erase and the disk's name)\" >&2; exit 1",
                &[dev],
            )
            .why(format!(
                "{src}: UFS on {dev} put right, if it wasn't unmounted (unless it is mounted already)"
            )),
        );
    }

    /// OpenBSD softraid CRYPTO: unless a volume on the chunk is attached
    /// already, `bioctl -c C` on it, only when the chunk holds softraid
    /// metadata (its magic at block 16): on a chunk without, bioctl would
    /// make a new volume.  PASS: the passphrase file bioctl -p takes (the
    /// copy of --key-file's that assemble makes the same way), or None
    /// (bioctl asks, text mode only).
    pub(crate) fn open_softraid(&mut self, name: &str, chunk: &str, pass: Option<(&str, &str)>) {
        let at = chunk.trim_start_matches("/dev/");
        let raw = shell_quote(&format!("/dev/r{at}"));
        let tag = shell_quote(&format!("<{at}>"));
        let mut cmd = format!(
            "[ \"$(dd if={raw} bs=512 skip=16 count=1 2>/dev/null | dd bs=8 count=1 2>/dev/null)\" = marcCRAM ] || {{ echo {} >&2; exit 1; }}; ",
            shell_quote(&format!(
                "{chunk}: no softraid metadata on it, so there is no volume to attach; left alone"
            ))
        );
        let mut b = vec!["bioctl".to_string(), "-c".into(), "C".into(), "-l".into(), chunk.to_string()];
        let mut after = String::new();
        if let Some((from, p)) = pass {
            self.openers.push(Cmd::new(&[
                "mkdir",
                "-p",
                "-m",
                "700",
                &format!("{RUN_DIR}/keys"),
            ]));
            cmd += &format!("{} && ", crate::other::softraid::pass_copy(from, p));
            b.extend(["-p".into(), p.to_string()]);
            after = format!("; s=$?; rm -f {}; exit $s", shell_quote(p));
        }
        b.push("softraid0".into());
        cmd += &b.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
        cmd += &after;
        self.openers.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!("if bioctl softraid0 2>/dev/null | grep -qF {tag}; then :; else {cmd}; fi"),
            ])
            .why(format!(
                "{name}: the softraid CRYPTO volume on {chunk} attached, nothing made (unless it is attached already)"
            )),
        );
    }
}

/// Stops (sh) ARRAY, a node of an md array, and waits until it is gone: the
/// kernel takes its device away a moment after `mdadm --stop`, and until then
/// `udevadm settle` has nothing to wait for and the node's link stays.  (One
/// that udev put together again meanwhile has members, and stays too.)
/// Here, not in testutil.rs, which is in the program: a change there makes
/// every cell of HoltTest2 due.
#[cfg(test)]
pub(super) fn stop_md(array: &str) -> String {
    format!(
        "udevadm settle; d=/sys/devices/virtual/block/$(basename $(readlink -f {array})); mdadm --stop {array} || exit; for i in $(seq 100); do [ -e $d ] && [ -z \"$(ls $d/slaves)\" ] || break; sleep 0.1; done; udevadm settle"
    )
}

#[cfg(test)]
mod tests {
    use super::{on_members, without_some};
    use std::path::Path;
    use std::process::Command;

    /// `on_members` run by sh over a tree standing for /dev and sysfs:
    /// whether it passes, and what it says.
    fn check(root: &Path, node: &str, members: &[&str]) -> (bool, String) {
        let node = format!("{}{node}", root.display());
        let ms: Vec<String> = members.iter().map(|m| format!("{}{m}", root.display())).collect();
        let refs: Vec<&str> = ms.iter().map(String::as_str).collect();
        let script = on_members(&node, &refs).replace(
            "/sys/class/block/",
            &format!("{}/sys/class/block/", root.display()),
        );
        let out = Command::new("sh").args(["-c", &script]).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    /// An md node that is there already must be the array on the members
    /// open just read back: another disk's array at the same node (udev's
    /// assembly of an old disk, same md UUID) stops open, named; and so
    /// does an array started without one of them.  The same for LUKS.
    #[test]
    fn a_node_there_already_must_be_on_the_members() {
        let root = std::env::temp_dir().join(format!("bko-open-members-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mk = |p: &str| {
            let f = root.join(p.trim_start_matches('/'));
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "").unwrap();
        };
        for d in ["/dev/md127", "/dev/vdb1", "/dev/vdc1", "/dev/sda1", "/dev/vdb3", "/dev/dm-0"] {
            mk(d);
        }
        std::fs::create_dir_all(root.join("dev/md")).unwrap();
        std::os::unix::fs::symlink("../md127", root.join("dev/md/root")).unwrap();
        std::fs::create_dir_all(root.join("dev/mapper")).unwrap();
        std::os::unix::fs::symlink("../dm-0", root.join("dev/mapper/cryptroot")).unwrap();
        // The old disk's array at the layout's node: on sda1, not on the targets.
        mk("/sys/class/block/sda1/holders/md127");
        let (ok, err) = check(&root, "/dev/md/root", &["/dev/vdb1", "/dev/vdc1"]);
        assert!(!ok && err.contains("/dev/md/root is open, but not on ") && err.contains("/dev/vdb1"), "{err}");
        // One member in it, the other not.
        mk("/sys/class/block/vdb1/holders/md127");
        let (ok, err) = check(&root, "/dev/md/root", &["/dev/vdb1", "/dev/vdc1"]);
        assert!(!ok && err.contains("/dev/vdc1"), "{err}");
        mk("/sys/class/block/vdc1/holders/md127");
        assert_eq!(check(&root, "/dev/md/root", &["/dev/vdb1", "/dev/vdc1"]), (true, String::new()));
        // LUKS: /dev/mapper/NAME open on another device, then on the target's.
        let (ok, err) = check(&root, "/dev/mapper/cryptroot", &["/dev/vdb3"]);
        assert!(!ok && err.contains("not on ") && err.contains("/dev/vdb3"), "{err}");
        mk("/sys/class/block/vdb3/holders/dm-0");
        assert_eq!(check(&root, "/dev/mapper/cryptroot", &["/dev/vdb3"]), (true, String::new()));
        // A name device-mapper escapes is named as its node is.
        std::os::unix::fs::symlink("../dm-1", root.join(r"dev/mapper/data\x281\x29")).unwrap();
        let (ok, err) = check(&root, r"/dev/mapper/data\x281\x29", &["/dev/vdb3"]);
        assert!(
            !ok && err.contains(r"/dev/mapper/data\x281\x29 is open, but not on "),
            "{err}"
        );
        // Named as it is, whatever sh reads into its name.
        let odd = "/dev/mapper/o'd \"$x`y\\cz";
        let (ok, err) = check(&root, odd, &["/dev/vdb3"]);
        assert!(!ok && err.contains(&format!("{odd} is open, but not on ")), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    const U: &str = "a1a1a1a1:00004000:80000000:0000beef";

    /// mdadm, of members that are files in DEV: the array's UUID and how many
    /// changes they were told of.  It takes those told of the most.
    const MDADM: &str = r#"mdadm() { case $1 in
        --examine) set -- $(cat "$3"); echo "MD_UUID=$1" ;;
        --stop) [ ! -e "$R/busy" ] || { echo "mdadm: Cannot get exclusive access to $2" >&2; return 1; }
            rm -f "$R"/sys/class/block/*/holders/"${2##*/}" "$R"/dev/md/0; rm -rf "$R/sys/class/block/${2##*/}" ;;
        --assemble) shift 4; most=$(cat "$@" | cut -d' ' -f2 | sort -n | tail -n1)
            ln -s ../md127 "$R/dev/md/0"
            for x; do set -- $(cat "$x"); [ "$2" -ne "$most" ] || holds "${x##*/}"; done ;;
        esac; }
        holds() { mkdir -p "$R/sys/class/block/$1/holders" "$R/sys/class/block/md127/slaves"; : >"$R/sys/class/block/$1/holders/md127"; : >"$R/sys/class/block/md127/slaves/$1"; }"#;

    /// An array of vdb3 and vdc3 is opened from the members that have it all.
    /// So is one that is there already without one of them, as somebody may
    /// have started the wrong one; but not while it's in use, nor another
    /// disk's of that name.
    #[test]
    fn an_array_opens_without_a_member_that_is_behind() {
        let t = crate::testutil::TempDir::new("open-without");
        let root = t.path().to_str().unwrap();
        for d in ["dev/md", "sys/class/block"] {
            std::fs::create_dir_all(t.path().join(d)).unwrap();
        }
        std::fs::write(t.path().join("dev/md127"), "").unwrap();
        let node = format!("{root}/dev/md/0");
        let ms = ["vdb3", "vdc3"].map(|x| format!("{root}/dev/{x}"));
        let script = without_some(
            &node,
            U,
            &ms.each_ref().map(String::as_str),
            &format!("mdadm --assemble {node} --run --uuid={U}"),
        )
        .replace("/sys/class/block/", &format!("{root}/sys/class/block/"));
        let sh = |script: &str| {
            let all = format!("R={root}\n{MDADM}\n{script}");
            let o = Command::new("sh").args(["-c", &all]).output().unwrap();
            let err = String::from_utf8(o.stderr).unwrap().replace(root, "");
            (o.status.code().unwrap(), err)
        };
        let holds = || {
            ["sda3", "vdb3", "vdc3"]
                .into_iter()
                .filter(|m| {
                    t.path()
                        .join(format!("sys/class/block/{m}/holders/md127"))
                        .exists()
                })
                .collect::<Vec<_>>()
        };
        let member = |m: &str, says: &str| {
            std::fs::write(t.path().join("dev").join(m), format!("{says}\n")).unwrap()
        };
        let without = |m: &str| {
            format!(
                "warning: /dev/md/0 runs without /dev/{m}, which isn't one of its members any more, or missed what was written to the others: mdadm --zero-superblock /dev/{m}, then mdadm /dev/md/0 --add /dev/{m}, copies it all there again\n"
            )
        };
        let stop = "mdadm --stop /dev/md127";
        member("vdb3", &format!("{U} 17"));
        for (second, holding, said) in [
            (format!("{U} 17"), &["vdb3", "vdc3"][..], String::new()),
            (format!("{U} 9"), &["vdb3"], without("vdc3")),
            (format!("{U} 21"), &["vdc3"], without("vdb3")),
            ("0:0:0:0 40".into(), &["vdb3"], without("vdc3")),
            (String::new(), &["vdb3"], without("vdc3")),
        ] {
            member("vdc3", &second);
            // Not there yet; there as it left it; then by hand, from vdc3 alone.
            assert_eq!(sh(&script), (0, said.clone()), "{second}");
            assert_eq!(sh(&script), (0, said.clone()), "{second}: again");
            assert_eq!(holds(), holding, "{second}");
            sh(&format!("{stop}; ln -s ../md127 {node}; holds vdc3"));
            if second.starts_with(U) {
                assert_eq!(sh(&script), (0, said), "{second}: by hand");
                assert_eq!(holds(), holding, "{second}: by hand");
            }
            sh(stop);
        }
        // In use, it is as it was.
        member("vdc3", &format!("{U} 21"));
        sh(&format!(
            "ln -s ../md127 {node}; holds vdb3; : >{root}/busy"
        ));
        let (code, err) = sh(&script);
        assert!(
            code == 1 && err.ends_with("close what is on /dev/md127, then run open again\n"),
            "{err}"
        );
        assert_eq!(holds(), ["vdb3"]);
        // On an old disk, alone or with one of ours.
        for (ours, said) in [
            (
                "true",
                "/dev/md/0 is open, but not on /dev/vdb3 /dev/vdc3 (another disk's)",
            ),
            ("holds vdc3", "close what is on /dev/md127"),
        ] {
            sh(&format!(
                "rm -f {root}/busy; {stop}; ln -s ../md127 {node}; holds sda3; {ours}; : >{root}/busy"
            ));
            let (code, err) = sh(&script);
            assert!(code == 1 && err.contains(said), "{err}");
        }
        // Neither is there.
        sh(&format!("rm -f {root}/busy; {stop}"));
        member("vdb3", "");
        member("vdc3", "");
        assert_eq!(
            sh(&script),
            (
                1,
                "/dev/md/0: none of its members is there: nothing opened\n".into()
            )
        );
    }

    /// The same with mdadm's own arrays, of each kind that can do without a
    /// member; and what their members say of one another (`State::agree`) as
    /// they are stopped, once one dropped out, and copied there again.
    #[test]
    #[ignore = "root only: loop devices and mdadm"]
    fn a_real_array_opens_without_a_member_that_is_behind() {
        use crate::bytes::FileSource;
        use crate::probe::md::{State, state};
        let run = |a: &str| {
            let o = Command::new("sh").args(["-c", a]).output().unwrap();
            let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            (o.status.success(), text(&o.stdout), text(&o.stderr))
        };
        let ok = |a: &str| {
            let (ok, out, err) = run(a);
            assert!(ok, "{a}: {out}{err}");
            out
        };
        let node = format!("/dev/md/bkotest{}", std::process::id());
        for (level, n, more) in [
            (
                "raid1",
                2,
                "--metadata=1.2 --bitmap=internal --data-offset=3072K",
            ),
            ("raid1", 2, "--metadata=1.2 --bitmap=none"),
            ("raid1", 2, "--metadata=1.0 --bitmap=none"),
            ("raid1", 2, "--metadata=0.90"),
            ("raid1", 3, "--metadata=1.2 --spare-devices=1"),
            ("raid4", 3, "--metadata=1.2 --chunk=64K"),
            ("raid5", 3, "--metadata=1.2 --chunk=64K"),
            ("raid6", 4, "--metadata=1.2 --chunk=64K"),
            ("raid10", 4, "--metadata=1.2 --chunk=64K"),
        ] {
            let what = format!("{level} {more}");
            let dir = crate::testutil::TempDir::new("open-real");
            let loops: Vec<_> = (0..n)
                .map(|i| {
                    let img = dir.path().join(format!("{i}.img"));
                    std::fs::File::create(&img)
                        .unwrap()
                        .set_len(96 << 20)
                        .unwrap();
                    crate::testutil::Loop::new(&img)
                })
                .collect();
            let devs: Vec<&str> = loops.iter().map(|l| l.0.as_str()).collect();
            let all = devs.join(" ");
            let holders = format!(
                "for d in {all}; do ls /sys/class/block/${{d##*/}}/holders; done | sort -u"
            );
            // (udev may put one together too.)
            let stop = || {
                ok("udevadm settle");
                for h in ok(&holders).split_whitespace() {
                    ok(&super::stop_md(&format!("/dev/{h}")));
                }
            };
            let agree = |of: &[&str]| {
                let read = |d: &&str| state(&FileSource::open_direct(Path::new(d)).unwrap());
                let all: Option<Vec<State>> = of.iter().map(read).collect();
                all.is_some_and(|x| State::agree(&x.iter().collect::<Vec<_>>()))
            };
            let write = |byte: &str| {
                ok(&format!(
                    "head -c 40M /dev/zero | tr '\\0' '{byte}' | dd of={node} bs=1M oflag=direct status=none"
                ));
            };
            let holds = |byte: &str| {
                ok(&format!("blockdev --flushbufs {node}"));
                let got = ok(&format!("head -c 40M {node} | tr -d '{byte}' | wc -c"));
                assert_eq!(got.trim(), "0", "{what}: not all of it {byte}");
            };
            let script = without_some(
                &node,
                U,
                &devs,
                &format!("mdadm --assemble {node} --run --uuid={U}"),
            );
            let open = |without: &[&str]| {
                let (is_ok, out, err) = run(&script);
                assert!(is_ok, "{what}: {out}{err}");
                let said: Vec<&str> = err.lines().filter(|l| l.contains("warning:")).collect();
                assert_eq!(said.len(), without.len(), "{what}: {err}");
                assert!(
                    without
                        .iter()
                        .all(|d| err.contains(&format!("runs without {d}, "))),
                    "{what}: {err}"
                );
            };
            let raid = if more.contains("spare") { n - 1 } else { n };
            ok(&format!(
                "mdadm --create {node} --run --assume-clean --level={level} --raid-devices={raid} --uuid={U} {more} {all}"
            ));
            stop();
            assert!(agree(&devs), "{what}: as made");
            open(&[]);
            write("a");
            // While it's written to, one may say so and be behind for a moment.
            stop();
            assert!(agree(&devs), "{what}: written");
            open(&[]);
            open(&[]);
            holds("a");
            if more.contains("spare") {
                stop();
                continue;
            }
            let (last, others) = devs.split_last().unwrap();
            ok(&format!("mdadm {node} --fail {last} --remove {last}"));
            write("b");
            stop();
            assert!(!agree(&devs) && !agree(&[last]), "{what}: one dropped out");
            assert!(agree(others), "{what}: the others");
            open(&[last]);
            holds("b");
            open(&[last]);
            holds("b");
            // In use, it stays as it is.
            let on_it = format!("bkotest{}", std::process::id());
            ok(&format!(
                "dmsetup create {on_it} --table \"0 8 linear {node} 0\""
            ));
            let (is_ok, _, err) = run(&script);
            ok(&format!("udevadm settle; dmsetup remove {on_it}"));
            assert!(
                !is_ok && err.contains("close what is on /dev/md"),
                "{what}: {err}"
            );
            holds("b");
            stop();
            // Nothing of it is there any more.
            ok(&format!("mdadm --zero-superblock {last}"));
            open(&[last]);
            holds("b");
            // As the warning says.
            ok(&format!("mdadm {node} --add {last}"));
            ok(&format!(
                "while [ \"$(cat /sys/class/block/$(basename $(readlink -f {node}))/md/sync_action)\" != idle ]; do sleep 0.2; done"
            ));
            stop();
            assert!(agree(&devs), "{what}: whole again");
            open(&[]);
            holds("b");
            stop();
            // Started by hand from a half that is behind.
            if level == "raid1" {
                open(&[]);
                ok(&format!("mdadm {node} --fail {last} --remove {last}"));
                write("c");
                stop();
                ok(&format!("mdadm --assemble {node} --run {last}"));
                holds("b");
                open(&[last]);
                holds("c");
                stop();
            }
            ok(&format!("mdadm --zero-superblock {all}"));
        }
    }
}
