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

use super::commands::{Builder, Cmd, dq_escape, echo_for, lvm_argv, num, zvol_wait};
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

/// The members of the md array A that aren't there, where it can run without
/// them: each one's node here, and what status's close row says of it.  BLANK
/// has the devices of the layout that lack what the source's had, each with
/// its node; LEFT_OUT those that load didn't put in an array
/// (`Built::md_left_out`).  None where more are missing than A can do without.
/// A place that was empty at the dump counts for that, but isn't named.
pub(crate) fn runs_without(
    a: &Value,
    left_out: &[String],
    blank: &[(String, String)],
) -> Option<Vec<(String, String)>> {
    let md = a.get("md").unwrap_or(&Value::Null);
    let level = md.get_str("level").unwrap_or_default();
    let raid_disks = num(md, "raid_disks");
    let is_left_out = |m: &&Value| {
        let dev = m.get_str("device");
        left_out.iter().any(|d| Some(d.as_str()) == dev)
    };
    let members = md.arr_at(&["members"]).iter();
    let members: Vec<&Value> = members.filter(|m| !is_left_out(m)).collect();
    let slot = |m: &Value| m.get_str("slot").unwrap_or_default().to_string();
    // (What is in no place is a spare or the journal: commands/md.rs, `md_members`.)
    let in_place = |m: &Value| {
        let n = slot(m).parse::<u64>();
        n.is_ok_and(|n| raid_disks.is_none_or(|all| n < all))
    };
    let gone: Vec<(&Value, &str, &str)> = blank
        .iter()
        .filter_map(|(dev, node)| {
            let m = members.iter().find(|m| m.get_str("device") == Some(dev))?;
            Some((*m, dev.as_str(), node.as_str()))
        })
        .collect();
    let had = members.iter().filter(|m| in_place(m)).count();
    let all = raid_disks.map_or(had, |n| n as usize);
    let out_of_place = gone.iter().filter(|(m, ..)| in_place(m)).count();
    let left = had - out_of_place;
    if gone.len() > can_miss(level, members.len())
        || out_of_place > 0 && all.saturating_sub(left) > can_miss(level, all)
    {
        return None;
    }

    let name = a.get_str("name").unwrap_or_default();
    let as_dumped = if had < all {
        format!(" (it had {had} when the dump was made)")
    } else {
        String::new()
    };
    let say = |(m, dev, node): (&Value, &str, &str)| {
        let state = m.get_str("state").unwrap_or_default();
        let put_back = format!(
            "on the restored system, with the name that {node} has there; that overwrites what is on it"
        );
        let (was, rest) = if in_place(m) {
            (
                "a member of it",
                format!(
                    "{name} ({level}) can run without it, with {left} of its {all} devices{as_dumped}, but is less protected if a disk fails. To put it back, run mdadm /dev/{name} --add DEVICE {put_back}"
                ),
            )
        } else if slot(m) == "journal" || state.split(',').any(|x| x.trim() == "journal") {
            (
                "its write journal",
                format!(
                    "{name} ({level}) may not start by itself without it. To give it a journal again, start it with mdadm --assemble --force, which makes it read-only, then run mdadm /dev/{name} --add-journal DEVICE {put_back}"
                ),
            )
        } else {
            (
                "a spare of it",
                format!(
                    "{name} ({level}) can run without it, but has one spare fewer if a disk fails. To put it back, run mdadm /dev/{name} --add DEVICE {put_back}"
                ),
            )
        };
        let said = format!(
            "{node} is missing from the md array {name}: {dev} was {was} when the dump was made, but {node} doesn't show as one now. {rest}"
        );
        (node.to_string(), said)
    };
    Some(gone.into_iter().map(say).collect())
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
    /// its node is there: `/dev/mapper/OPEN_AS`, as device-mapper escapes
    /// that name (`dm_escaped`).
    pub(crate) fn open_luks(&mut self, under: &str, dev: &str, open_as: &str, key: Option<&str>) {
        // autorewritten
        self.open_check(under, dev, true);
        let name = crate::sys::dm_escaped(open_as);
        let node = format!("/dev/mapper/{name}");
        let uuid = self.layout.content(under).and_then(|c| c.get_str("uuid"));
        // (For assemble's vgcfgrestore: LVM can take the mapping's name for an
        // LV's, load/vgname.rs.)
        self.opened.push(super::vgname::Opened {
            name,
            uuid: uuid.map(str::to_string),
        });

        let key_option = key.map(|k| format!("--key-file={k}"));
        let mut open = vec!["cryptsetup", "open"];
        open.extend(key_option.as_deref());
        open.extend([dev, open_as]);
        let script = format!(
            "[ -e {node_word} ] || {open} || exit; {check}",
            node_word = shell_quote(&node),
            open = quoted(&open),
            check = on_members(&node, &[dev]),
        );
        let why = format!(
            "LUKS on {dev}: opened as {open_as}, nothing made (unless it is open already); \
             then it must be open on {dev}"
        );
        self.openers.push(Cmd::new(&["sh", "-c", &script]).why(why));
    }

    /// LVM: each physical volume read back, the LVs the source had
    /// read-only made writable again (close made them read-only; the
    /// restore writes into them, and close sets it back), then the group
    /// activated with `--devices`, its `ACTIVATION_SKIP` LVs too (close
    /// set those flags; assemble's run had them active).  `vgchange` of
    /// an active group changes nothing.
    pub(crate) fn open_vg(
        &mut self,
        vg: &str,
        devices: &str,
        pvs: &[(String, String)],
        read_only: &[String],
    ) {
        // autorewritten
        for (src, dev) in pvs {
            self.open_check(src, dev, true);
        }
        for lv in read_only {
            let permissions = ["--noheadings", "-o", "lv_permissions", lv];
            let script = format!(
                "p=$({lvs}) || exit; case $p in *read-only*) {lvchange} ;; esac",
                lvs = quoted(&lvm_argv("lvs", devices, &permissions)),
                lvchange = quoted(&lvm_argv("lvchange", devices, &["--permission", "rw", lv])),
            );
            let why = format!(
                "{lv}: writable while the stages write \
                 (read-only on the source: close sets it back)"
            );
            self.openers.push(Cmd::new(&["sh", "-c", &script]).why(why));
        }
        self.open_lv_size(vg, devices);
        let activate = ["--activate", "y", "--ignoreactivationskip", vg];
        let why = format!("volume group {vg}: activated as it is, nothing made");
        self.openers
            .push(Cmd::new(&lvm_argv("vgchange", devices, &activate)).why(why));
    }

    /// The gate before group VG is activated, where a disk of it is fitted
    /// with `--fit SRC=fill` or `fill-lv` (holt-json.md, "Fill that grows
    /// one LV too"): the one LV fill-lv grows must be this plan's size, by
    /// LVM's metadata on DEVICES (after the unlock, for a PV inside LUKS,
    /// which status can't read before).  Both write the same table, so
    /// once a reboot has lost the record nothing else tells them apart.
    fn open_lv_size(&mut self, vg: &str, devices: &str) {
        // autorewritten
        use super::fit::{By, fill_lv_at};
        let mapping = self.names.mapping;
        for (src, _) in &mapping.pairs {
            // The fit that wrote the table, where this run's didn't.
            let other = match self.opts.fit_by(src) {
                Some(By::Fill) => By::FillLv,
                Some(By::FillLv) => By::Fill,
                _ => continue,
            };
            let Some(at) = fill_lv_at(&self.layout.v, src).filter(|at| at.vg == vg) else {
                continue;
            };
            let tgt = mapping.target_of(src).unwrap_or_default();
            let (lv, bytes) = (at.full(), at.bytes);
            let size = crate::report::human(bytes);

            let units = ["--noheadings", "--nosuffix", "--units", "b"];
            let of_lv = [&units[..], &["-o", "lv_size", &lv]].concat();
            // The message stands in "...", where $s is the script's: each
            // value in it is escaped, not the whole.
            let [src_text, tgt_text, lv_text] = [src, tgt, &lv].map(dq_escape);
            // (`echo $s`, unquoted, takes off the blanks lvs puts before it.)
            let script = format!(
                "s=$({lvs}) || exit; s=$(echo $s); \
                 [ \"$s\" = {bytes} ] || {{ \
                     {echo} \"{src_text} -> /dev/{tgt_text}: the table there is this layout's, \
                     and {lv_text} is $s bytes there, this plan makes it {bytes} bytes ({size}): \
                     {flag} made it; run the stages with the fit that wrote it, \
                     or --erase /dev/{tgt_text} to start again\" >&2; \
                     exit 1; \
                 }}",
                lvs = quoted(&lvm_argv("lvs", devices, &of_lv)),
                echo = echo_for(&[src, tgt, &lv]),
                flag = other.flag(&src_text),
            );
            let why = format!(
                "{lv}: this plan's size ({size}) before the group is activated; \
                 {flag} writes the same table with {lv} another size",
                flag = other.flag(src),
            );
            self.openers.push(Cmd::new(&["sh", "-c", &script]).why(why));
        }
    }
}

impl Builder<'_> {
    /// ZFS, the steps in their order:
    ///
    /// - each leaf read back, its pool GUID too where load gave the pool the
    ///   source's (illumos can't);
    /// - the pool imported (`pool_import`), unless one of its name here is;
    /// - its encryption roots' keys loaded (KEYS: --key-file's, or load's
    ///   temporary key: boot points keylocation back at the source's);
    /// - with MOUNTPOINT, a renamed pool's mountpoint as assemble set it;
    /// - on Linux, its ZVOLS waited for, whose nodes udev links a moment
    ///   after.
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
        // autorewritten
        let keep_guid = guid.is_some() && self.fam != Some(crate::other::Family::Illumos);
        for (src, dev) in leaves {
            self.open_check(src, dev, keep_guid);
        }

        let (import, hostid) = self.pool_import(name, here, guid, leaves);
        let under_hostid = hostid.map_or_else(String::new, |h| {
            format!(", {}", super::commands::hostid_words(h))
        });
        self.openers.push(import.why(format!(
            "ZFS pool {name}: imported from its own disks, nothing made or mounted \
             (unless {here} is imported already){under_hostid}"
        )));

        self.openers
            .extend(keys.iter().map(|(ds, key)| zfs_load_key(ds, key)));
        if mountpoint {
            self.openers.push(
                Cmd::new(&["zfs", "set", &format!("mountpoint=/{name}"), here]).why(format!(
                    "{here} mounts where {name} does, as assemble set it"
                )),
            );
        }
        if self.fam.is_none_or(crate::other::Family::on_linux) {
            self.openers.extend(zvols.iter().map(|zv| zvol_wait(zv)));
        }
    }

    /// The import of pool NAME (HERE on this system) from its LEAVES'
    /// devices alone, by its GUID where load gave the pool the source's
    /// (else by name), without mounting (`-N`: the mount stage mounts),
    /// under --target, unless a pool named HERE is imported already.  `-f`:
    /// a pool a reboot left imported (never exported) names the rescue
    /// system's earlier hostid.
    ///
    /// A `sh -c` with no why, under the source's hostid where the dump has
    /// one (F6; that hostid given back): the labels it writes from here on,
    /// the export's too, carry the source's, as assemble made it.
    ///
    /// The open stage's, and assemble's import again of a pool whose
    /// source's vdevs record a `devid` or `phys_path` (`pool_rescan`).
    pub(crate) fn pool_import(
        &self,
        name: &str,
        here: &str,
        guid: Option<&str>,
        leaves: &[(String, String)],
    ) -> (Cmd, Option<u64>) {
        // autorewritten
        use super::commands::{HOSTID_MAY_LACK, under_hostid};
        let illumos = self.fam == Some(crate::other::Family::Illumos);
        let mut import = vec!["zpool", "import", "-f", "-N", "-o", "cachefile=none"];
        import.extend(["-R", &self.opts.target]);
        if illumos {
            // Its -d takes a directory only.
            import.extend(["-d", "/dev/dsk"]);
        } else {
            import.extend(leaves.iter().flat_map(|(_, dev)| ["-d", dev]));
        }
        // illumos' zpool can't set a GUID: the made pool has another.
        let id = guid.filter(|_| !illumos).unwrap_or(name);
        if here == name {
            import.push(id);
        } else {
            import.extend(["-t", id, here]);
        }

        let import = quoted(&import);
        let listed = format!(
            "zpool list -H -o name {} >/dev/null 2>&1",
            shell_quote(here)
        );
        let hostid = self.source_hostid(name);
        let script = match hostid {
            Some(h) => format!("{listed} && exit 0; {}", under_hostid(h, &[], &import, &[])),
            None => format!("{listed} || {import}"),
        };
        let mut cmd = Cmd::new(&["sh", "-c", &script]);
        if hostid.is_some() {
            cmd = cmd.warns().may_lack(HOSTID_MAY_LACK);
        }
        (cmd, hostid)
    }
}

/// ZFS encryption root DS's key loaded from the file KEY (the one
/// assemble made it with), unless it is loaded already.
pub(crate) fn zfs_load_key(ds: &str, key: &str) -> Cmd {
    // autorewritten
    let root = shell_quote(ds);
    let location = shell_quote(&format!("file://{key}"));
    let script = format!(
        "[ \"$(zfs get -H -o value keystatus {root})\" = available ] \
         || zfs load-key -L {location} {root}"
    );
    Cmd::new(&["sh", "-c", &script]).why(format!(
        "ZFS encryption root {ds}: its key, the one assemble made it with"
    ))
}

/// `open_ufs`'s script; $1 is the device.
const REPAIR_UFS: &str = concat!(
    r#"[ -e "$1" ] || { "#,
    r#"echo "$1 isn't there: the restore was to another disk, "#,
    r#"or that disk has another name now (disks are numbered anew at each start)" >&2; "#,
    r#"exit 1; }; "#,
    // Mounted already, it needs nothing.
    r#"! mount -p | awk '{ print $1 }' | grep -qxF "$1" || exit 0; "#,
    // Repaired until a look (-n changes nothing) finds no file that no
    // directory names; 20 times at most.
    r#"n=0; while [ $n -lt 20 ] && fsck_ffs -fp "$1"; do "#,
    r#"fsck_ffs -fn "$1" | grep -q '^UNREF' || exit 0; "#,
    r#"n=$((n + 1)); done; "#,
    r#"echo "$1: its file system was cut off in the middle of a write, "#,
    r#"and fsck_ffs -fp can't put it right: start again "#,
    r#"(bko-rescue's Start again, or --only partition with --erase and the disk's name)" >&2; "#,
    r#"exit 1"#,
);

impl Builder<'_> {
    /// GELI: the provider read back, then `geli attach` with the key it was
    /// made with (ATTACH: assemble's own key arguments; empty asks on the
    /// terminal, text mode only), unless its .eli node is there.
    pub(crate) fn open_geli(&mut self, src: &str, dev: &str, eli: &str, attach: &[String]) {
        self.open_check(src, dev, true);
        let mut geli = vec!["geli", "attach"];
        geli.extend(attach.iter().map(String::as_str));
        geli.push(dev);
        let script = format!("[ -e {} ] || {}", shell_quote(eli), quoted(&geli));
        let why = format!("GELI on {dev}: attached, nothing made (unless {eli} is there already)");
        self.openers.push(Cmd::new(&["sh", "-c", &script]).why(why));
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
        let why = format!(
            "{src}: UFS on {dev} put right, if it wasn't unmounted (unless it is mounted already)"
        );
        self.openers.push(Cmd::script(REPAIR_UFS, &[dev]).why(why));
    }

    /// OpenBSD softraid CRYPTO: unless a volume on the chunk is attached
    /// already, `bioctl -c C` on it, only when the chunk holds softraid
    /// metadata (its magic at block 16): on a chunk without, bioctl would
    /// make a new volume.  PASS: --key-file's file, and the copy of it that
    /// bioctl -p takes, made here as assemble makes it and removed again
    /// whether bioctl took it or not; or None (bioctl asks, text mode only).
    pub(crate) fn open_softraid(&mut self, name: &str, chunk: &str, pass: Option<(&str, &str)>) {
        // autorewritten
        let attach = if let Some((from, copy)) = pass {
            let keys = format!("{RUN_DIR}/keys");
            self.openers
                .push(Cmd::new(&["mkdir", "-p", "-m", "700", &keys]));
            format!(
                "{copied} && {bioctl}; s=$?; rm -f {copy}; exit $s",
                copied = crate::other::softraid::pass_copy(from, copy),
                bioctl = quoted(&["bioctl", "-c", "C", "-l", chunk, "-p", copy, "softraid0"]),
                copy = shell_quote(copy),
            )
        } else {
            quoted(&["bioctl", "-c", "C", "-l", chunk, "softraid0"])
        };

        // bioctl lists a volume's chunk as <sd0a>; dd reads its raw device.
        let at = chunk.trim_start_matches("/dev/");
        let script = format!(
            "if bioctl softraid0 2>/dev/null | grep -qF {listed}; then :; else \
                 [ \"$(dd if={raw} bs=512 skip=16 count=1 2>/dev/null \
                 | dd bs=8 count=1 2>/dev/null)\" = marcCRAM ] || {{ \
                     echo {no_metadata} >&2; exit 1; \
                 }}; \
                 {attach}; \
             fi",
            listed = shell_quote(&format!("<{at}>")),
            raw = shell_quote(&format!("/dev/r{at}")),
            no_metadata = shell_quote(&format!(
                "{chunk}: no softraid metadata on it, \
                 so there is no volume to attach; left alone"
            )),
        );
        let why = format!(
            "{name}: the softraid CRYPTO volume on {chunk} attached, nothing made \
             (unless it is attached already)"
        );
        self.openers.push(Cmd::new(&["sh", "-c", &script]).why(why));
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
    use super::{can_miss, identity_of, mdadm_uuid, on_members, runs_without, without_some};
    use crate::json::{Value, parse};
    use crate::load::commands::tests::fakes;
    use crate::load::commands::{Built, Cmd, build};
    use crate::load::layout::{Layout, sample};
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args, shell_quote};
    use std::path::Path;
    use std::process::Command;

    /// A name with all that sh reads something into, bare, in '...' or in
    /// "...", and `\c`, which ends what dash's echo says.
    const ODD: &str = "o'd \"$x`y\\cz";

    /// The changes to a dump that make its LVs read-only or its mirrors
    /// stripes, or take out its pool's GUID or its array md0's UUID.
    const READ_ONLY: (&str, &str) = (r#""READ", "WRITE", "VISIBLE""#, r#""READ", "VISIBLE""#);
    const STRIPED: (&str, &str) = ("raid1", "raid0");
    const NO_GUID: (&str, &str) = (r#""pool_guid""#, r#""no_guid""#);
    const NO_UUID: (&str, &str) = (
        r#""uuid": "bc000000:00004000:80000000:00000004""#,
        r#""uuid": null"#,
    );

    /// The dump TEXT with each OLD in it made NEW.
    fn changed(text: &str, changes: &[(&str, &str)]) -> String {
        changes.iter().fold(text.to_string(), |text, (old, new)| {
            assert!(text.contains(old), "{old}");
            text.replace(old, new)
        })
    }

    /// The corpus's dump of GUEST, changed.
    fn dump(guest: &str, changes: &[(&str, &str)]) -> String {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
        let text = std::fs::read_to_string(format!("{corpus}/{guest}/src.json")).unwrap();
        changed(&text, changes)
    }

    /// TEXT with OLD, a name in it, made ODD.
    fn odd(text: &str, old: &str) -> String {
        let odd = ODD.replace('\\', "\\\\").replace('"', "\\\"");
        changed(text, &[(old, &odd)])
    }

    /// openbsd8's dump with softraid CRYPTO volumes: sd2 on its sd0b, then
    /// sd1 on its sd0a.
    fn softraid() -> String {
        let mounts = r#""mounts": ["#;
        let sd1 = r#"{"name": "sd1", "duid": "739d98841b65e745", "disklabel": "",
            "softraid": {"level": "CRYPTO", "key": "passphrase", "chunks": ["sd0a"]}}"#;
        let sd2 = sd1.replace("sd1", "sd2").replace("sd0a", "sd0b");
        let volumes = format!(r#""softraid_volumes": [{sd2}, {sd1}], {mounts}"#);
        dump("openbsd8", &[(mounts, &volumes)])
    }

    /// The plan of DUMP with load's ARGS, its first disk going to DISK and
    /// its second to sdr, its pool rpool named HERE meanwhile.
    fn plan(dump: &str, args: &[&str], disk: &str, here: &str) -> Built {
        let layout = Layout::from_json(parse(dump).unwrap()).unwrap();
        let mut words = vec!["l.json".to_string()];
        words.extend(args.iter().map(ToString::to_string));
        let Parsed::Run(opts) = parse_args(&words).unwrap() else {
            unreachable!()
        };
        let disks = layout.disks.iter().map(|d| d.name.clone());
        let mapping = Mapping {
            pairs: disks.zip([disk.to_string(), "sdr".into()]).collect(),
            pool_names: vec![("rpool".into(), here.into())],
            ..Mapping::default()
        };
        build(&layout, &opts, &mapping)
    }

    /// Its open stage.
    fn open(dump: &str, args: &[&str], disk: &str) -> Vec<Cmd> {
        plan(dump, args, disk, "rpool").open
    }

    /// The one of STEPS whose reason begins with WHY.
    #[track_caller]
    fn step<'a>(steps: &'a [Cmd], why: &str) -> &'a Cmd {
        let says = |c: &&Cmd| c.why.as_ref().is_some_and(|w| w.starts_with(why));
        let found: Vec<&Cmd> = steps.iter().filter(says).collect();
        assert_eq!(found.len(), 1, "{why}");
        found[0]
    }

    /// The tools that the stage's scripts run: none of this system's own is.
    const TOOLS: &str = "bioctl cryptsetup flock fsck_ffs geli lvchange lvs mdadm modprobe mount udevadm vgchange zfs zpool";

    /// What the stand-ins for them and a story read first (sh; $R is the
    /// rescue system's root).  A device's node is a directory here, as its
    /// `holders` are: like a block device, it is there but no file (-f).
    const STAND_IN: &str = r#"
        # did TEXT: a line of what was done.
        did() { printf '%s\n' "$*" >>"$R/did"; }
        # does TOOL SCRIPT: what that tool does from here on, with its arguments.
        does() { printf '%s\n' "$2" >"$R/does-$1"; }
        # opened KERNEL NODE MEMBER...: NODE is open now, as KERNEL on the MEMBERs.
        opened() {
            k=$1; mkdir -p "$R/dev/$k" "$R/sys/class/block/$k/slaves"
            ln -sfn "$R/dev/$k" "$2"; shift 2
            for m; do
                m=${m##*/}
                mkdir -p "$R/sys/class/block/$m/holders/$k" "$R/sys/class/block/$k/slaves/$m"
            done
        }
        # closed: nothing is open any more.
        closed() { rm -rf "$R"/sys/class/block/* "$R"/dev/md/* "$R"/dev/mapper/*; }"#;

    /// A rescue system: its /dev, /sys and /run are in a folder of the
    /// test's, and its tools only tell how they were run, and do as told.
    struct Rescue {
        dir: crate::testutil::TempDir,
        bin: String,
    }

    impl Rescue {
        fn new() -> Self {
            let dir = crate::testutil::TempDir::new("open");
            std::fs::write(dir.path().join("stand-in"), STAND_IN).unwrap();
            let tool = r#". "$R/stand-in"; t=${0##*/}; did "$(IFS='|'; printf %s "$t|$*")"
                [ ! -e "$R/does-$t" ] || . "$R/does-$t""#;
            let bin = fakes(dir.path(), &[("tool", tool.into())]);
            for tool in TOOLS.split(' ') {
                std::os::unix::fs::symlink("tool", format!("{bin}/{tool}")).unwrap();
            }
            for d in ["dev/md", "dev/mapper", "sys/class/block", "run"] {
                std::fs::create_dir_all(dir.path().join(d)).unwrap();
            }
            Self { dir, bin }
        }

        /// What ARGV does here, a line each, in order: the tools it runs, as
        /// `mdadm|--stop|/dev/md127`; what it and they say on standard
        /// error (and never on the other); and its exit code, if not 0.
        fn did(&self, argv: &[String]) -> String {
            let root = self.dir.path().to_str().unwrap();
            let here = |word: &String| {
                let dirs = ["/dev/", "/sys/", "/run/"].iter();
                let marked = dirs.fold(word.clone(), |w, d| w.replace(d, &format!("\0{d}")));
                marked.replace('\0', root)
            };
            let file = self.dir.path().join("did");
            std::fs::write(&file, "").unwrap();
            let said = std::fs::File::options().append(true).open(&file).unwrap();
            let mut run = Command::new(&argv[0]);
            run.args(argv[1..].iter().map(here));
            run.env("PATH", format!("{}:/usr/bin:/bin", self.bin))
                .env("R", root);
            let ran = run.stderr(said).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&ran.stdout), "", "{argv:?}");
            let did = std::fs::read_to_string(&file).unwrap().replace(root, "");
            match ran.status.code().unwrap() {
                0 => did,
                code => format!("{did}exit {code}\n"),
            }
        }

        fn sh(&self, text: &str) -> String {
            let script = format!(". \"$R/stand-in\"; {text}");
            self.did(&["sh", "-c", &script].map(String::from))
        }

        /// STEP run again and again: each `$ ` line of STORY makes the system
        /// so (sh), and the lines after it are what the step does then.
        #[track_caller]
        fn story(&self, step: &Cmd, story: &str) {
            let lines = story.lines().map(str::trim_start).filter(|l| !l.is_empty());
            let mut told = String::new();
            for line in lines.clone().filter(|l| l.starts_with("$ ")) {
                told.extend([line, "\n", &self.sh(&line[2..]), &self.did(&step.argv)]);
            }
            let story = lines.collect::<Vec<_>>().join("\n") + "\n";
            assert!(told == story, "it did\n{told}\nnot\n{story}");
        }
    }

    /// Each container's members are read back before it is opened (here a
    /// device, its type and its identifier or name), and what sits on it
    /// comes after.  A `~` is before each step that may only warn, and a
    /// reason that ends in ... goes on as the one above it.
    #[test]
    fn the_steps_of_the_stage() {
        for (dump, args, want) in [
            (dump("debian13-stack", &[]), &[][..], "\
~/dev/sdq2 linux_raid_member bc000000-0000-4000-8000-000000000004
~/dev/sdr2 linux_raid_member bc000000-0000-4000-8000-000000000004
~md array md0: assembled from its members as they are, nothing made (unless /dev/md/0 is there already, on all of them); one that is behind the others, or isn't its own any more, is left out and named
~/dev/sdq3 linux_raid_member bc000000-0000-4000-8000-000000000007
~/dev/sdr3 linux_raid_member bc000000-0000-4000-8000-000000000007
~md array md1: ...
/dev/md/1 crypto_LUKS bc000000-0000-4000-8000-000000000011
LUKS on /dev/md/1: opened as md1_crypt, nothing made (unless it is open already); then it must be open on /dev/md/1
/dev/mapper/md1_crypt LVM2_member bkoLVM-0000-0000-0000-0000-0000-000001
volume group host-1-vg: activated as it is, nothing made"),
            // No container there by the layout: opened all the same.
            (dump("debian13-stack", &[STRIPED, ("\"linux_raid_member\"", "\"x\""), ("\"LVM2_member\"", "null")]), &[], "\
md array md0: assembled from its members as they are, nothing made (unless /dev/md/0 is there already); then each member must be in it
md array md1: ...
/dev/md/1 crypto_LUKS bc000000-0000-4000-8000-000000000011
LUKS on /dev/md/1: ...
volume group host-1-vg: ..."),
            (changed(&sample::fittable_lvm(false), &[READ_ONLY]), &["--fit", "vda=fill"], "\
/dev/sdq3 LVM2_member bkoLVM-0000-0000-0000-0000-0000-000001
vg0/root: writable while the stages write (read-only on the source: close sets it back)
vg0/swap: writable while the stages write (read-only on the source: close sets it back)
vg0/root: this plan's size (12.7 GiB) before the group is activated; --fit vda=fill-lv writes the same table with vg0/root another size
volume group vg0: activated as it is, nothing made"),
            (dump("ubuntu26-zfsmirror", &[]), &[], "\
~/dev/sdq1 linux_raid_member bc000000-0000-4000-8000-000000000001
~/dev/sdr1 linux_raid_member bc000000-0000-4000-8000-000000000001
~md array md0: ...
/dev/sdq3 zfs_member 10000000000000000001
/dev/sdr3 zfs_member 10000000000000000001
~ZFS pool rpool: imported from its own disks, nothing made or mounted (unless rpool is imported already), under the source's hostid 0x05f5e104 (its pool label's), so that the labels carry it, as the source's did, not this system's
ZFS encryption root rpool: its key, the one assemble made it with
udev links /dev/zvol/rpool/keystore a moment after zfs create
/dev/zvol/rpool/keystore crypto_LUKS bc000000-0000-4000-8000-000000000006
LUKS on /dev/zvol/rpool/keystore: ..."),
            // illumos gives its pools GUIDs of their own: known by name.
            (dump("omnios58-mirror", &[]), &[], "\
/dev/dsk/sdqs1 zfs_member rpool
/dev/dsk/sdrs1 zfs_member rpool
ZFS pool rpool: imported from its own disks, nothing made or mounted (unless rpool is imported already)"),
            (dump("freebsd15-geli-ufs", &[(r#""type": "geli""#, r#""type": "geli", "uuid": "g""#)]), &[], "\
/dev/sdqp4 geli g
GELI on /dev/sdqp4: attached, nothing made (unless /dev/sdqp4.eli is there already)
vtbd0p3.eli: UFS on /dev/sdqp3.eli put right, if it wasn't unmounted (unless it is mounted already)
vtbd0p4.eli: UFS on /dev/sdqp4.eli put right, if it wasn't unmounted (unless it is mounted already)"),
            (softraid(), &[], "\
sd2: the softraid CRYPTO volume on /dev/sdqb attached, nothing made (unless it is attached already)
sd1: the softraid CRYPTO volume on /dev/sdqa ..."),
        ] {
            let line = |c: &Cmd| {
                let read_back = c.check.as_ref().map(|(dev, content)| {
                    let is = |key| content.get_str(key);
                    let id = is("uuid").or(is("label")).unwrap_or("-");
                    format!("{dev} {} {id}", is("type").unwrap())
                });
                let text = read_back.or_else(|| c.why.clone()).unwrap();
                format!("{}{text}", if c.warns { "~" } else { "" })
            };
            let steps: Vec<String> = open(&dump, args, "sdq").iter().map(line).collect();
            assert_eq!(steps.len(), want.lines().count(), "{steps:#?}");
            for (step, want) in steps.iter().zip(want.lines()) {
                match want.strip_suffix("...") {
                    Some(begins) => assert!(step.starts_with(begins), "{step}\n{want}"),
                    None => assert_eq!(step, want),
                }
            }
        }
    }

    /// All that the source held but an identifier that load can't give the
    /// made one, as the GUID of a pool whose dump lacks it.
    #[test]
    fn what_a_read_back_compares() {
        let pool = parse(r#"{"type":"zfs_member","uuid":"17","label":"tank"}"#).unwrap();
        assert_eq!(identity_of(&pool, true), pool);
        let named = r#"{"type":"zfs_member","uuid":null,"label":"tank"}"#;
        assert_eq!(identity_of(&pool, false).compact(), named);

        let steps = open(&dump("ubuntu26-zfsmirror", &[NO_GUID]), &[], "sdq");
        let checks = steps.iter().filter_map(|c| c.check.as_ref());
        let leaves = checks.filter(|(dev, _)| dev.ends_with('3'));
        let uuids = leaves.map(|(_, content)| content.get("uuid"));
        assert!(uuids.eq([Some(&Value::Null); 2]));
    }

    /// What a script says of NODE, open but not on MEMBER.
    fn not_on(node: &str, member: &str) -> String {
        format!(
            "{node} is open, but not on {member} (another disk's, or opened without it): left alone; close it, then run open again\nexit 1"
        )
    }

    /// A node that is there already must be on the members just read back:
    /// another disk's array at the same node (udev's assembly of an old
    /// disk, same md UUID) stops open, named; and so does an array started
    /// without one of them.  (LUKS has the same check: below.)
    #[test]
    fn a_node_there_already_must_be_on_the_members() {
        let sys = Rescue::new();
        let story = |node: &str, members: &[&str], story: &str| {
            sys.story(&Cmd::new(&["sh", "-c", &on_members(node, members)]), story);
        };
        let (md, vdb1, vdc1) = ("/dev/md/root", "/dev/vdb1", "/dev/vdc1");
        let (not_b, not_c) = (not_on(md, vdb1), not_on(md, vdc1));
        let both = format!(
            "$ opened md127 {md} /dev/sda1 # the old disk's\n{not_b}
             $ opened md127 {md} {vdb1}\n{not_c}
             $ opened md127 {md} {vdc1}"
        );
        story(md, &[vdb1, vdc1], &both);
        // A member by a link to it, a node by its kernel's name.
        let by_link = "$ mkdir /dev/vg; ln -s ../vdb3 /dev/vg/lv; opened dm-0 /dev/x /dev/vdb3";
        story("/dev/dm-0", &["/dev/vg/lv"], by_link);
        // Named as its node is, whatever sh or its echo reads into that.
        for node in [r"/dev/mapper/a\x28b\x29", &format!("/dev/mapper/{ODD}")] {
            let said = not_on(node, "/dev/vdb3");
            story(node, &["/dev/vdb3"], &format!("$ :\n{said}"));
        }
    }

    /// Which members status names as missing, and with how many an array of a
    /// level is taken to have failed: the places empty at the dump count too.
    #[test]
    fn what_an_array_runs_without() {
        // The nodes named of an array of ALL places whose members are in
        // SLOTS, with those at GONE not there.
        let named = |level: &str, all: u64, slots: &[&str], gone: &[usize]| {
            let members: Vec<String> = slots
                .iter()
                .enumerate()
                .map(|(i, slot)| format!(r#"{{"device": "s{i}", "slot": "{slot}", "state": "x"}}"#))
                .collect();
            let a = parse(&format!(
                r#"{{"name": "md0", "md": {{"level": "{level}", "raid_disks": {all}, "members": [{}]}}}}"#,
                members.join(", ")
            ));
            let mut blank = vec![("other".to_string(), "/dev/other".to_string())];
            blank.extend(gone.iter().map(|i| (format!("s{i}"), format!("/dev/t{i}"))));
            runs_without(&a.unwrap(), &[], &blank)
        };
        let whole = ["0", "1", "2", "3"];
        for (level, all, slots, gone, runs) in [
            ("raid1", 4, &whole[..], &[0, 1, 2][..], true),
            ("raid1", 4, &whole, &[0, 1, 2, 3], false),
            ("raid5", 4, &whole, &[1], true),
            ("raid5", 4, &whole, &[1, 2], false),
            ("raid6", 4, &whole, &[1, 2], true),
            ("raid6", 4, &whole, &[1, 2, 3], false),
            ("raid10", 4, &whole, &[1], true),
            ("raid10", 4, &whole, &[1, 2], false),
            ("raid0", 4, &whole, &[1], false),
            // Lacking one already, or two.
            ("raid1", 4, &whole[1..], &[0, 1], true),
            ("raid5", 4, &whole[1..], &[1], false),
            ("raid6", 4, &whole[1..], &[1], true),
            ("raid6", 4, &whole[1..], &[1, 2], false),
            ("raid6", 4, &whole[2..], &[1], false),
            // A spare fills no place: a mirror of two without both is gone.
            ("raid1", 2, &["0", "1", "none"], &[0, 1], false),
            ("raid1", 2, &["0", "1", "none"], &[1, 2], true),
            ("raid5", 4, &["1", "2", "3", "none"], &[3], true),
            // Nothing is missing, whatever it lacked.
            ("raid0", 4, &whole, &[], true),
            ("raid5", 4, &whole[2..], &[], true),
        ] {
            let called = format!("{level} {all} {slots:?} {gone:?}");
            let said = named(level, all, slots, gone);
            assert_eq!(said.is_some(), runs, "{called}");
            let nodes: Vec<String> = said.into_iter().flatten().map(|(node, _)| node).collect();
            let want = gone.iter().filter(|_| runs).map(|i| format!("/dev/t{i}"));
            assert_eq!(nodes, want.collect::<Vec<_>>(), "{called}");
        }

        // A spare and a journal are missing in their own way.
        let slots = ["0", "1", "2", "none", "journal"];
        for (i, want) in [
            (
                3,
                "/dev/t3 is missing from the md array md0: s3 was a spare of it when the dump was made, but /dev/t3 doesn't show as one now. md0 (raid5) can run without it, but has one spare fewer if a disk fails. To put it back, run mdadm /dev/md0 --add DEVICE on the restored system, with the name that /dev/t3 has there; that overwrites what is on it",
            ),
            (
                4,
                "/dev/t4 is missing from the md array md0: s4 was its write journal when the dump was made, but /dev/t4 doesn't show as one now. md0 (raid5) may not start by itself without it. To give it a journal again, start it with mdadm --assemble --force, which makes it read-only, then run mdadm /dev/md0 --add-journal DEVICE on the restored system, with the name that /dev/t4 has there; that overwrites what is on it",
            ),
        ] {
            let said = named("raid5", 3, &slots, &[i]).unwrap();
            assert_eq!(said, [(format!("/dev/t{i}"), want.to_string())]);
        }
    }

    /// One that the kernel had marked faulty, and load left out, isn't missing.
    #[test]
    fn a_member_left_out_is_not_missing() {
        let a = r#"{"name": "md0", "md": {"level": "raid1", "raid_disks": 2, "members": [
            {"device": "a", "slot": "0", "state": "in_sync"},
            {"device": "b", "slot": "none", "state": "faulty"}]}}"#;
        let a = parse(a).unwrap();
        let out = ["b".to_string()];
        let blank = |dev: &str| [(dev.to_string(), format!("/dev/{dev}"))];
        assert_eq!(runs_without(&a, &out, &blank("b")), Some(vec![]));
        assert_eq!(runs_without(&a, &out, &blank("a")), None);
    }

    /// Which arrays go without a member: those whose level can, with a UUID
    /// that each member can be asked for.  Their read-backs only warn.
    #[test]
    fn arrays_that_go_without_a_member() {
        for (levels, of_0_to_5) in [
            ("raid1", [0, 0, 1, 2, 3, 4]),
            ("raid4 raid5 raid10", [0, 0, 1, 1, 1, 1]),
            ("raid6", [0, 0, 1, 2, 2, 2]),
            ("raid0 linear ", [0; 6]),
        ] {
            for level in levels.split(' ') {
                let miss = [0, 1, 2, 3, 4, 5].map(|members| can_miss(level, members));
                assert_eq!(miss, of_0_to_5, "{level}");
            }
        }
        let mdadms = "bc000000:00004000:80000000:0000000a";
        let dashed = "BC000000-0000-4000-8000-00000000000A";
        assert_eq!(mdadm_uuid(dashed).as_deref(), Some(mdadms));
        for uuid in ["", &mdadms[1..], &format!("{mdadms}0")] {
            assert_eq!(mdadm_uuid(uuid), None, "{uuid}");
        }
        // (The UUID is md0's: md1 after it can go without one all the same.)
        for (change, md0, md1) in [
            (("raid1", "raid5"), true, true),
            (STRIPED, false, false),
            (NO_UUID, false, true),
            ((NO_UUID.0, r#""uuid": "4""#), false, true),
        ] {
            let steps = open(&dump("debian13-stack", &[change]), &[], "sdq");
            let warns = [0, 1, 2, 3, 4, 5].map(|i| steps[i].warns);
            assert_eq!(warns, [md0, md0, md0, md1, md1, md1], "{change:?}");
        }
    }

    const U: &str = "a1a1a1a1:00004000:80000000:0000beef";

    /// mdadm, of members that are files in /dev: the array's UUID, and how
    /// many changes they were told of.  It takes those told of the most.
    const MDADM: &str = r#"case $1 in
        --examine) read -r uuid _ <"$3"
            [ "$uuid" ] && echo "MD_UUID=$uuid" || echo "mdadm: No md superblock detected on $3." >&2 ;;
        --stop) [ ! -e /dev/busy ] || { echo "mdadm: $2 is busy" >&2; exit 1; }; closed ;;
        --assemble)
            node=$2; shift 4; most=$(cat "$@" | cut -d' ' -f2 | sort -n | tail -n1)
            for m; do shift; read -r _ told <"$m"; [ "$told" != "$most" ] || set -- "$@" "$m"; done
            opened md127 "$node" "$@"; did "from" $(ls /sys/class/block/md127/slaves) ;;
        esac"#;

    /// An array of sdq2 and sdr2 is opened from the members that have it
    /// all.  So is one that is there already without one of them, as
    /// somebody may have started the wrong one; but not while it's in use,
    /// nor another disk's of that name.
    #[test]
    fn an_array_opens_without_a_member_that_is_behind() {
        let node = (r#""devname": "0""#, r#""devname": "a'b $x""#);
        let uuid = ("bc000000:00004000:80000000:00000004", U);
        let dump = dump("debian13-stack", &[uuid, node]);
        let steps = open(&dump, &[], "sdq");
        // The node's name: to sh, to mdadm, and in the messages, without the $.
        let (word, md, named) = (r"'/dev/md/a'\''b $x'", "/dev/md/a'b $x", "/dev/md/a'b x");
        let looks = "mdadm|--examine|--export|/dev/sdq2\nmdadm|--examine|--export|/dev/sdr2";
        let alone = format!("{looks}\nmdadm|--assemble|{md}|--run|--uuid={U}|/dev/sdq2");
        let again = format!("{looks}\nmdadm|--stop|/dev/md127");
        let both = format!("mdadm|--assemble|{md}|--run|--uuid={U}|/dev/sdq2|/dev/sdr2");
        let without = |m: &str| {
            format!(
                "warning: {named} runs without /dev/{m}, which isn't one of its members any more, or missed what was written to the others: mdadm --zero-superblock /dev/{m}, then mdadm {named} --add /dev/{m}, copies it all there again"
            )
        };
        let (no_q, no_r) = (without("sdq2"), without("sdr2"));
        let old = "(another disk's): left alone; close it, then run open again\nexit 1";
        let in_use = "mdadm: /dev/md127 is busy
            close what is on /dev/md127, then run open again\nexit 1";
        let sys = Rescue::new();
        assert_eq!(sys.sh(&format!("does mdadm {}", shell_quote(MDADM))), "");
        // A member's name that sh reads something into.
        let member = format!("/dev/{ODD}2");
        let [odd_looks, odd_both] = [looks, &both].map(|did| did.replace("/dev/sdq2", &member));
        let member = shell_quote(&member);
        let story = format!(
            "$ echo {U} 17 >{member}; echo {U} 17 >/dev/sdr2\n{odd_looks}\n{odd_both}\nfrom {ODD}2 sdr2
             $ :\n{odd_looks}"
        );
        sys.story(step(&open(&dump, &[], ODD), "md array md0"), &story);
        let story = format!(
            "$ closed; echo {U} 17 >/dev/sdq2; echo {U} 17 >/dev/sdr2\n{looks}\n{both}\nfrom sdq2 sdr2
             $ : # there, whole\n{looks}
             $ closed; opened md127 {word} /dev/sdr2 # by hand\n{again}\n{both}\nfrom sdq2 sdr2
             $ closed; opened md127 /dev/md127_0 /dev/sdq2 # by udev\n{again}\n{both}\nfrom sdq2 sdr2
             $ closed; echo {U} 9 >/dev/sdr2 # behind\n{looks}\n{both}\nfrom sdq2\n{no_r}
             $ : # there without it: mdadm chooses again\n{again}\n{both}\nfrom sdq2\n{no_r}
             $ closed; opened md127 {word} /dev/sdr2 # the wrong half\n{again}\n{both}\nfrom sdq2\n{no_r}
             $ closed; echo {U} 21 >/dev/sdr2 # sdq2 is behind\n{looks}\n{both}\nfrom sdr2\n{no_q}
             $ closed; opened md127 {word} /dev/sdq2\n{again}\n{both}\nfrom sdr2\n{no_q}
             $ closed; echo {U}0 40 >/dev/sdr2 # another array's\n{alone}\nfrom sdq2\n{no_r}
             $ : # there, on all that are its own\n{looks}\n{no_r}
             $ closed; echo >/dev/sdr2 # blank\n{alone}\nfrom sdq2\n{no_r}
             $ closed; opened md127 {word} /dev/sdq2 /dev/sda2 # sda2: an old disk's\n{looks}\n{named} is open, but not on /dev/sdr2 {old}
             $ echo {U} 17 >/dev/sdr2; closed; opened md127 {word} /dev/sda2\n{looks}\n{named} is open, but not on /dev/sdq2 /dev/sdr2 {old}
             $ closed; opened md127 {word} /dev/sda2 /dev/sdq2 /dev/sdr2 # one was added since\n{looks}
             $ closed; opened md127 {word} /dev/sdr2; : >/dev/busy\n{again}\n{in_use}
             $ closed; echo >/dev/sdq2; echo >/dev/sdr2\n{looks}\n{named}: none of its members is there: nothing opened\nexit 1
             $ echo {U} 17 >/dev/sdr2; does mdadm 'case $1 in --examine) echo MD_UUID={U} ;; *) exit 3 ;; esac'\n{looks}\n{both}\nexit 3
             $ mkdir -p /sys/class/block/sdq2/holders; rmdir /dev/md; does mdadm '[ $1 != --examine ] || echo MD_UUID={U}' # no node, though it ends well\n{looks}\n{both}\n{named} is open, but not on /dev/sdq2 /dev/sdr2 {old}"
        );
        sys.story(step(&steps, "md array md0"), &story);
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

    /// Any other array is assembled from all its members, after what holds
    /// one of them is stopped, unless its node is there; then it must be on
    /// all of them.
    #[test]
    fn an_array_opens_with_all_its_members() {
        let node = (r#""devname": "0""#, r#""devname": "@""#);
        let dump = odd(&dump("debian13-stack", &[STRIPED, node]), "@");
        let steps = open(&dump, &[], ODD);
        let (md, member) = (format!("/dev/md/{ODD}"), format!("/dev/{ODD}2"));
        let assemble = format!(
            "mdadm|--assemble|{md}|--run|--uuid=bc000000:00004000:80000000:00000004|{member}|/dev/sdr2"
        );
        let (no_first, no_second) = (not_on(&md, &member), not_on(&md, "/dev/sdr2"));
        // Its UUID unknown, by its members alone.
        let steps_by_members = open(&changed(&dump, &[NO_UUID]), &[], ODD);
        let story = format!("$ :\nmdadm|--assemble|{md}|--run|{member}|/dev/sdr2\n{no_first}");
        Rescue::new().story(step(&steps_by_members, "md array md0"), &story);
        let (md, member) = (shell_quote(&md), shell_quote(&member));
        let story = format!(
            "$ does mdadm '[ $1 = --stop ] || opened md127 \"$2\" \"$5\" \"$6\"'\n{assemble}
             $ : # there
             $ closed; opened md126 /dev/x {member}; opened md125 /dev/y /dev/sdr2; opened dm-3 /dev/z /dev/sdr2; ln -s gone /sys/class/block/sdr2/holders/md1 # by udev; an LV; one just gone\nmdadm|--stop|/dev/md126\nmdadm|--stop|/dev/md125\n{assemble}
             $ closed; opened md127 {md} {member} /dev/sda2\n{no_second}
             $ closed; opened md127 {md} /dev/sda2 /dev/sdr2\n{no_first}
             $ closed; does mdadm 'opened md127 \"$2\" \"$5\"' # it leaves one out\n{assemble}\n{no_second}
             $ closed; does mdadm 'exit 2'\n{assemble}\nexit 2
             $ opened md126 /dev/x /dev/sdr2 # in use\nmdadm|--stop|/dev/md126\nclose what is on /dev/md126, then run open again\nexit 1"
        );
        Rescue::new().story(step(&steps, "md array md0"), &story);
    }

    /// cryptsetup is given the key load has, or asks; an open mapping is
    /// left as it is, if it is on this container.
    #[test]
    fn a_container_is_opened_unless_it_is_open() {
        let dump = odd(&sample::fittable_lvm(true), "cryptroot");
        let asked = changed(&dump, &[(r#""/etc/keys/root.key""#, "null")]);
        let node = r"/dev/mapper/o\x27d\x20\x22\x24x\x60y\x5ccz";
        let part = format!("/dev/{ODD}3");
        let (no, word) = (not_on(node, &part), shell_quote(&part));
        let given = format!("{ODD}=/k/{ODD}");
        let given = &["--key-file", &given][..];
        for (dump, args, key) in [
            (&dump, given, &*format!("--key-file=/k/{ODD}|")),
            (&dump, &[], &format!("--key-file=/run/bko-holt/keys/{ODD}|")),
            (&asked, &[], ""),
        ] {
            let opens = format!("cryptsetup|open|{key}{part}|{ODD}");
            // (Its exit code stays its own: 2 is a wrong key, to exec.rs.)
            let story = format!(
                "$ does cryptsetup 'exit 2'\n{opens}\nexit 2
                 $ does cryptsetup '' # it opens nothing, and doesn't say so\n{opens}\n{no}
                 $ opened dm-0 '{node}' {word}
                 $ closed; opened dm-0 '{node}' /dev/sda3\n{no}"
            );
            Rescue::new().story(step(&open(dump, args, ODD), "LUKS on "), &story);
        }
    }

    /// Assemble's vgcfgrestore of a group that an open mapping is called
    /// like knows it by its name, as device-mapper has it, and its
    /// container's UUID (load/vgname.rs).
    #[test]
    fn an_opened_container_is_on_record() {
        // A second one beside it, on what is the swap partition.
        let swap = r#""swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002""#;
        let luks = swap.replace("swap", "crypto_LUKS");
        let dms = r#""dm_devices": ["#;
        let two = r#""dm_devices": [{"name": "dm-3", "kind": "dm", "slaves": ["vda2"], "dm": {"dm_name": "vg0-b", "target": "crypt"}}, "#;
        let changes = [(swap, &*luks), (dms, two), ("cryptroot", "vg0-(1)")];
        let dump = changed(&sample::fittable_lvm(true), &changes);
        let built = plan(&dump, &[], "sdq", "rpool");
        let words = built.stage(Stage::Assemble).iter().flat_map(|c| &c.argv);
        let mappings: Vec<&String> = words.filter(|w| w.contains("/CRYPT-LUKS2-")).collect();
        let want = [
            "vg0-b/CRYPT-LUKS2-5e5e5e5e000040008000000000000002-",
            r"vg0-\x281\x29/CRYPT-LUKS2-a3a3a3a3000040008000000000000003-",
        ];
        assert_eq!(mappings, want);
    }

    /// The group is activated on its own devices alone, its skipped LVs too,
    /// after each LV that close made read-only is writable again.
    #[test]
    fn a_group_is_activated_with_its_lvs_writable() {
        let dump = changed(&sample::fittable_lvm(false), &[READ_ONLY]);
        let steps = open(&dump, &[], ODD);
        let only = format!("--devicesfile||--devices|/dev/{ODD}3");
        let asks = format!("lvs|{only}|--noheadings|-o|lv_permissions|vg0/root");
        let sets = format!("{asks}\nlvchange|{only}|--permission|rw|vg0/root");
        let story = format!(
            "$ does lvs 'echo \"  writeable\"'\n{asks}
             $ does lvs 'echo \"  read-only\"'\n{sets}
             $ does lvchange 'exit 5'\n{sets}\nexit 5
             $ does lvs 'echo \"  read-only\"; exit 4'\n{asks}\nexit 4"
        );
        Rescue::new().story(step(&steps, "vg0/root: writable"), &story);
        let activate = step(&steps, "volume group vg0").argv.join("|");
        let words = format!("vgchange|{only}|--activate|y|--ignoreactivationskip|vg0");
        assert_eq!(activate, words);
    }

    /// Where the fit is fill or fill-lv, the LV that only one of them grows
    /// must be this plan's size, or its group isn't activated.
    #[test]
    fn a_group_of_the_other_fit_is_not_activated() {
        let two_groups = dump("vanilla3", &[]);
        let dump = odd(&sample::fittable_lvm(false), "vda");
        let disk = format!("b{ODD}");
        let asks = format!(
            "lvs|--devicesfile||--devices|/dev/{disk}3|--noheadings|--nosuffix|--units|b|-o|lv_size|vg0/root"
        );
        for (fit, other) in [("fill", "fill-lv"), ("fill-lv", "fill")] {
            let steps = open(&dump, &["--fit", &format!("{ODD}={fit}")], &disk);
            let [five, none] = ["5", ""].map(|bytes| format!(
                "{asks}\n{ODD} -> /dev/{disk}: the table there is this layout's, and vg0/root is {bytes} bytes there, this plan makes it 13639876608 bytes (12.7 GiB): --fit {ODD}={other} made it; run the stages with the fit that wrote it, or --erase /dev/{disk} to start again\nexit 1"
            ));
            let story = format!(
                "$ does lvs 'echo \"  13639876608\"'\n{asks}
                 $ does lvs 'echo \"  13639876608\"; exit 5'\n{asks}\nexit 5
                 $ does lvs 'echo \"  5\"'\n{five}
                 $ does lvs '' # it says nothing\n{none}"
            );
            Rescue::new().story(step(&steps, "vg0/root: this plan's size"), &story);
        }
        // Any other fit writes a table of its own; another group has no such LV.
        for (fit, gates) in [("vda=50", 0), ("vda=fill", 1)] {
            let steps = open(&two_groups, &["--fit", fit], "sdq");
            let words = steps.iter().flat_map(|c| &c.argv);
            let asks = words.filter(|w| w.contains("lv_size")).count();
            assert_eq!(asks, gates, "{fit}");
        }
    }

    /// The pool comes from its own devices alone, by its GUID where it has
    /// the source's, else by name, under the name it has here; and with the
    /// source's hostid in spl meanwhile, one load at a time.
    #[test]
    fn a_pool_is_imported_unless_it_is() {
        let linux = dump("ubuntu26-zfsmirror", &[]);
        let no_hostid = changed(&linux, &[(r#""hostid": 100000004"#, r#""hostid": null"#)]);
        let no_guid = changed(&no_hostid, &[NO_GUID]);
        let illumos = dump("omnios58-mirror", &[]);
        let sys = Rescue::new();
        let spl = "/sys/module/spl/parameters/spl_hostid";
        let none = "{ echo no such pool >&2; exit 1; }";
        let finds = format!("does zpool '[ $1 = import ] || {none}; did finds $(cat {spl})'");
        let loaded = format!("mkdir -p $(dirname {spl}); echo 7 >{spl}; {finds}");
        assert_eq!(sys.sh(&loaded), "");
        let import = |dump: &str, here: &str| {
            let steps = plan(dump, &["--target", &format!("/t/{ODD}")], ODD, here).open;
            let pool = step(&steps, "ZFS pool rpool");
            (pool.clone(), sys.did(&pool.argv))
        };
        let asks = "zpool|list|-H|-o|name|";
        let words = format!("zpool|import|-f|-N|-o|cachefile=none|-R|/t/{ODD}|-d|");
        let devs = format!("{words}/dev/{ODD}3|-d|/dev/sdr3");
        let dsk = format!("{words}/dev/dsk");
        let id = "10000000000000000001";
        for (dump, here, want) in [
            (&no_hostid, "rpool", format!("rpool\n{devs}|{id}")),
            (&no_hostid, ODD, format!("{ODD}\n{devs}|-t|{id}|{ODD}")),
            (&no_guid, "rpool", format!("rpool\n{devs}|rpool")),
            // Its -d takes a directory only.
            (&illumos, "rpool", format!("rpool\n{dsk}|rpool")),
            (&illumos, ODD, format!("{ODD}\n{dsk}|-t|rpool|{ODD}")),
        ] {
            let (pool, did) = import(dump, here);
            assert_eq!(did, format!("{asks}{want}\nfinds 7\n"));
            assert_eq!((pool.warns, pool.may_lack), (false, &[][..]));
        }
        let (pool, did) = import(&linux, "rpool");
        assert!(pool.warns && pool.may_lack == ["flock", "modprobe", "cat"]);
        let imports = format!("{asks}rpool\nflock|9\n{devs}|{id}\n");
        assert_eq!(did, format!("{imports}finds 100000004\n"));
        let kept = format!("$ grep -qx 7 {spl} || did it is not given back; does zpool");
        let story = format!("{kept} 'exit 6'\n{imports}exit 6\n{kept} 'echo rpool'\n{asks}rpool");
        sys.story(&pool, &story);
    }

    /// What comes after the import: each encryption root's key, the
    /// mountpoint of a pool that has another name here, and the zvols'
    /// nodes, which are udev's.
    #[test]
    fn a_pools_keys_mountpoint_and_volumes() {
        let by_default = (r#""source": "local""#, r#""source": "default""#);
        let zvol = r#""/dev/zvol/rpool/keystore""#;
        let two = format!("{zvol}, \"/dev/zvol/rpool/a\"");
        let linux = dump("ubuntu26-zfsmirror", &[by_default, (zvol, &two)]);
        let freebsd = changed(&linux, &[(r#""os": {"#, r#""os": { "family": "freebsd","#)]);
        let key = format!("rpool=/k/{ODD}");
        let after_import = |dump: &str, here: &str| {
            let mut steps = plan(dump, &["--key-file", &key], "sdq", here).open;
            let imports = |c: &Cmd| c.argv.concat().contains("zpool import");
            steps.split_off(steps.iter().position(imports).unwrap() + 1)
        };
        let renamed = after_import(&linux, ODD);
        let asks = format!("zfs|get|-H|-o|value|keystatus|{ODD}");
        let loads = format!("{asks}\nzfs|load-key|-L|file:///k/{ODD}|{ODD}");
        let story = format!(
            "$ does zfs '[ $1 != get ] || echo unavailable'\n{loads}
             $ does zfs 'exit 255'\n{loads}\nexit 255
             $ does zfs 'echo available'\n{asks}"
        );
        Rescue::new().story(&renamed[0], &story);
        assert_eq!(renamed[1].argv, ["zfs", "set", "mountpoint=/rpool", ODD]);
        let why = format!("{ODD} mounts where rpool does, as assemble set it");
        assert_eq!(renamed[1].why, Some(why));
        // Not set where the pool has its own name, not waited for off Linux.
        assert_eq!(renamed[2].may_lack, ["udevadm"]);
        let own_name = after_import(&linux, "rpool");
        step(&own_name[1..2], "udev links /dev/zvol/rpool/keystore ");
        step(&own_name[2..3], "udev links /dev/zvol/rpool/a ");
        let freebsd = after_import(&freebsd, "rpool");
        assert!(freebsd.iter().all(|c| c.may_lack.is_empty()));
    }

    /// A disk's name that sh and grep read something into, but its echo
    /// nothing and `mount -p` as one word.
    const DISK: &str = "a\"b$x'*";

    /// `geli attach` with assemble's key, or asking, unless it's attached.
    #[test]
    fn a_provider_is_attached_unless_it_is() {
        let dump = dump("freebsd15-geli", &[]);
        let file = format!("vtbd0p3=/k/{ODD}");
        let eli = shell_quote(&format!("/dev/{DISK}p3.eli"));
        for (args, key) in [
            (&[][..], String::new()),
            (&["--key-file", &file], format!("-j|/k/{ODD}|")),
        ] {
            let attach = format!("geli|attach|{key}/dev/{DISK}p3");
            let fails = format!("$ does geli 'exit 1'\n{attach}\nexit 1");
            let story = format!("$ :\n{attach}\n{fails}\n$ mkdir {eli}");
            Rescue::new().story(step(&open(&dump, args, DISK), "GELI on "), &story);
        }
    }

    /// A UFS is checked whole, again until no file is without a name.
    #[test]
    fn a_ufs_cut_off_is_put_right() {
        let steps = open(&dump("freebsd15-geli-ufs", &[]), &[], DISK);
        let dev = format!("/dev/{DISK}p3.eli");
        // (There is another node that its name, bare, means too.)
        let (word, like) = (shell_quote(&dev), shell_quote(&dev.replace('*', "_")));
        let repair = format!("fsck_ffs|-fp|{dev}");
        let round = format!("{repair}\nfsck_ffs|-fn|{dev}\n");
        let (three, twenty) = (round.repeat(3), round.repeat(20));
        let bad = format!(
            "{dev}: its file system was cut off in the middle of a write, and fsck_ffs -fp can't put it right: start again (bko-rescue's Start again, or --only partition with --erase and the disk's name)\nexit 1"
        );
        // -fn finds such a file until -fp ($n times by now) has run $last times.
        let fsck = "n=$(grep -c -e -fp \"$R/did\"); [ $1 = -fp ] || [ $n -ge $last ] || echo UNREF FILE I=5";
        let story = format!(
            "$ : # it isn't there
             {dev} isn't there: the restore was to another disk, or that disk has another name now (disks are numbered anew at each start)\nexit 1
             $ mkdir {word} {like}; does fsck_ffs 'last=1; {fsck}'\nmount|-p\n{round}
             $ does fsck_ffs 'last=3; {fsck}'\nmount|-p\n{three}
             $ does fsck_ffs 'last=21; {fsck}'\nmount|-p\n{twenty}{bad}
             $ does fsck_ffs 'last=9; {fsck}; [ $1$n != -fp2 ] || exit 8'\nmount|-p\n{round}{repair}\n{bad}
             $ does fsck_ffs ''; does mount 'cat /run/mounts'; echo {word}s /x ufs rw >/run/mounts\nmount|-p\n{round}
             $ echo {word} / ufs rw 1 1 >>/run/mounts\nmount|-p"
        );
        Rescue::new().story(step(&steps, "vtbd0p3.eli: UFS on "), &story);
    }

    /// bioctl attaches the volume, unless it's attached, and only on a chunk
    /// with softraid metadata: on any other it would make a new one.  It
    /// gets the passphrase as assemble's did: in a copy, mode 600 and with a
    /// newline, gone however bioctl ends.
    #[test]
    fn a_softraid_volume_is_attached_unless_it_is() {
        let file = format!("sd1=/run/{ODD}");
        let asked = open(&softraid(), &[], DISK);
        let given = open(&softraid(), &["--key-file", &file], DISK);
        assert_eq!((asked.len(), given.len()), (2, 3));
        let keys = "/run/bko-holt/keys";
        assert_eq!(given[1].argv.join("|"), format!("mkdir|-p|-m|700|{keys}"));

        let bioctl = format!("bioctl|softraid0\nbioctl|-c|C|-l|/dev/{DISK}a");
        let with_copy = format!("{bioctl}|-p|{keys}/sd1.pass|softraid0");
        let none = format!(
            "bioctl|softraid0\n/dev/{DISK}a: no softraid metadata on it, so there is no volume to attach; left alone\nexit 1"
        );
        let raw = shell_quote(&format!("/dev/r{DISK}a"));
        let file = shell_quote(&format!("/run/{ODD}"));
        let sys = Rescue::new();
        let story = format!(
            "$ : # there is no such chunk\n{none}
             $ echo marcCRAM >{raw} # not at block 16\n{none}
             $ printf '%08192dmarcCRAMx' 0 >{raw}\n{bioctl}|softraid0
             $ does bioctl 'exit 7'\n{bioctl}|softraid0\nexit 7
             $ printf '0:0.0 noencl <%s0>' {raw} | sed 's|/dev/r||' >/run/listed; does bioctl '[ $# != 1 ] || cat /run/listed'\n{bioctl}|softraid0
             $ printf '0:1.0 noencl <%s>' {raw} | sed 's|/dev/r||' >>/run/listed\nbioctl|softraid0"
        );
        sys.story(&asked[1], &story);
        let story = format!(
            "$ mkdir -p {keys}; printf 'a pass' >{file}; does bioctl ''\n{with_copy}
             $ does bioctl '[ $# = 1 ] || {{ did $(stat -c %a $6; wc -l <$6; cat $6); exit 9; }}'\n{with_copy}\n600 1 a pass\nexit 9
             $ [ -z \"$(ls {keys})\" ] || did the copy is there; does bioctl '[ $# = 1 ] || rm \"$6\"' # so bioctl did\n{with_copy}"
        );
        sys.story(&given[2], &story);
        // Without the passphrase's file bioctl isn't asked.  (What cat says of
        // it is cat's own.)
        let quiet = format!("({}) 2>/dev/null", given[2].argv[2]);
        let story = format!("$ rm {file}\nbioctl|softraid0\nexit 1");
        sys.story(&Cmd::new(&["sh", "-c", &quiet]), &story);
    }
}
