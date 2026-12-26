use super::{
    QUBES_LUKS, arr, ext4_with, qubes_lvs, qubes_lvs_out, qubes_plan, qubes_plan_with, qubes_tree,
    qubes_tree_without, run, s, set_at, set_in, u, warning_texts, zfs_root_tree,
};
use crate::json::Value;
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// R with lvs listing the LVs of these names (thin ones, but for swap) as
/// inactive, and lvchange taking each of them.
fn qubes_inactive_runner(mut r: FakeRunner, names: &[&str]) -> FakeRunner {
    let rows: Vec<(&str, &str, &str)> = names
        .iter()
        .map(|n| match *n {
            "swap" => (*n, "-wi-------", "linear"),
            n => (n, "Vwi---tz--", "thin,sparse"),
        })
        .collect();
    r = r.with(crate::qubes::sample::LVS, &qubes_lvs_out(&rows));
    for n in names {
        let full = format!("qubes_dom0/{n}");
        r = r.with(&format!("lvchange --activate n {full}"), "");
        r = if *n == "swap" {
            r.with(&format!("lvchange --activate y --config activation {{ read_only_volume_list = [ \"{full}\" ] }} {full}"), "")
        } else {
            let node = format!("/dev/mapper/qubes_dom0-{}", n.replace('-', "--"));
            r.with(&format!("lvchange --activate y {full}"), "")
                .with(&format!("blockdev --setro {node}"), "")
        };
    }
    r
}

/// The pools' use from one bare `dmsetup status` (ext-audit 014): the same
/// numbers as `dmsetup status NAME` for each gives `qubes_guest`, with
/// another device (a LUKS one) among them and no name asked on its own.
#[test]
fn qubes_thin_usage_from_one_dmsetup() {
    let (t, mut r) = qubes_tree();
    let mut all = String::from("luks-bc000000-0000-4000-8000-000000000003: 0 8388608 crypt\n");
    for n in [
        "qubes_dom0-root--pool-tpool",
        "qubes_dom0-vm--pool-tpool",
        "qubes_dom0-vm--work--private",
    ] {
        let one = r.answers.remove(&format!("dmsetup status {n}")).unwrap();
        all.extend([n, ": ", one.as_str()]);
    }
    let r = r.with("dmsetup status", &all);
    let calls = r.calls.clone();
    let v = run(&t, true, r);
    let lvs = arr(
        &v,
        &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
    );
    let lv = |n: &str| {
        lvs.iter()
            .find(|l| l.get("name").and_then(Value::as_str) == Some(n))
            .unwrap()
    };
    assert_eq!(u(lv("root-pool"), &["data_used_bytes"]), 89_000 * 65536);
    assert_eq!(u(lv("vm-pool"), &["data_used_bytes"]), 190_000 * 65536);
    assert_eq!(u(lv("vm-pool"), &["metadata_used_bytes"]), 4100 * 4096);
    assert_eq!(u(lv("vm-work-private"), &["mapped_bytes"]), 524_288 * 512);
    let dmsetup: Vec<String> = calls
        .borrow()
        .iter()
        .filter(|c| c.starts_with("dmsetup status"))
        .cloned()
        .collect();
    assert_eq!(dmsetup, vec!["dmsetup status"]);
}

/// Qubes OS 4.3 (docs/design/qubes.md, Q2-Q4): dump records qubes.xml, Xen,
/// the pools' use and the raw volumes; load makes both pools and their
/// thin LVs without an origin in assemble, leaves the raw volumes
/// unformatted, and in the restore stage writes each base image, then
/// makes each snapshot from its origin (with its own size, activation skip
/// as the source had it) and writes its changed chunks; the boot stage
/// remakes Xen's GRUB menu and checks it.
#[test]
fn qubes_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (t, r) = qubes_tree();
    let v = run(&t, true, r);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(s(&v, &["os", "product"]), "Qubes OS 4.3");
    let x = v.at(&["boot", "xen"]).unwrap();
    assert_eq!(s(x, &["version"]), "4.19.5");
    assert!(s(x, &["cmdline_xen_default"]).starts_with("console=com1 "));
    assert_eq!(arr(x, &["entries"]).len(), 1);
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(
        v.at(&["boot", "loader", "via_shim"]),
        Some(&Value::Bool(false))
    );
    // qubes.xml: 10 qubes, 3 volumes each in vm-pool (kernel in its own).
    let vols = arr(&v, &["storage", "qubes", "volumes"]);
    assert_eq!(
        vols.iter()
            .filter(|x| x.get("pool").and_then(Value::as_str) == Some("vm-pool"))
            .count(),
        30
    );
    // Thin usage from dmsetup status: 64 KiB chunks, 4 KiB metadata blocks.
    let lvs = arr(
        &v,
        &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
    );
    let lv = |n: &str| {
        lvs.iter()
            .find(|l| l.get("name").and_then(Value::as_str) == Some(n))
            .unwrap()
    };
    assert_eq!(u(lv("vm-pool"), &["data_used_bytes"]), 190_000 * 65536);
    assert_eq!(u(lv("vm-pool"), &["metadata_used_bytes"]), 4100 * 4096);
    assert_eq!(u(lv("vm-work-private"), &["mapped_bytes"]), 524_288 * 512);
    // The raw volumes: every vm-* LV but the volatile one; backup sources
    // with fstype raw at their image paths.
    let dms = arr(&v, &["storage", "dm_devices"]);
    let raw: Vec<&Value> = dms
        .iter()
        .filter(|d| d.get("raw_volume").is_some())
        .collect();
    assert_eq!(raw.len(), 25);
    assert!(
        dms.iter().any(
            |d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("vm-work-volatile")
                && d.get("raw_volume").is_none()
        )
    );
    assert!(dms.iter().all(
        |d| d.at(&["dm", "lv"]).and_then(Value::as_str) != Some("root")
            || d.get("raw_volume").is_none()
    ));
    let w = raw
        .iter()
        .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("vm-work-private"))
        .unwrap();
    assert_eq!(
        s(w, &["raw_volume", "image"]),
        "/.bko-holt/raw/qubes_dom0/vm-work-private.img"
    );
    assert_eq!(s(w, &["raw_volume", "qube"]), "work");
    let srcs = arr(&v, &["storage", "backup_sources"]);
    assert_eq!(
        srcs.iter()
            .filter(|b| b.get("fstype").and_then(Value::as_str) == Some("raw"))
            .count(),
        25
    );
    assert_eq!(s(&srcs[0], &["path"]), "/");
    assert!(srcs.iter().any(|b| s(b, &["path"])
        == "/.bko-holt/raw/qubes_dom0/vm-work-private-1794670270-back.img"
        && s(b, &["note"]).contains("`lvchange -ay -K` it first")));
    // fstab's UUID= finds the mounted root, not vault's private with the same UUID.
    let root_dm = dms
        .iter()
        .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("root"))
        .and_then(|d| d.get("name"))
        .and_then(Value::as_str)
        .unwrap();
    assert_eq!(s(&v, &["storage", "fstab", "0", "resolves_to"]), root_dm);

    let b = qubes_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    for p in ["root-pool", "vm-pool"] {
        assert!(asm.contains(&format!("--type thin-pool -n {p} ")), "{asm}");
    }
    let roots = 1 + qubes_lvs().iter().filter(|l| l.origin.is_none()).count();
    assert_eq!(
        asm.lines().filter(|l| l.contains("--type thin ")).count(),
        roots,
        "{asm}"
    );
    assert!(!asm.contains("--snapshot"), "{asm}");
    assert!(asm.contains("# thin pool qubes_dom0/vm-pool: made with 34.5 GiB of data and 36 MiB of metadata; the source used 11.6 GiB of its data and 16 MiB of its metadata; its 26 thin LVs (13 of them snapshots) add up to 176 GiB virtual"), "{asm}");
    let fmt: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(
        fmt.contains("/dev/mapper/qubes_dom0-root\n") && !fmt.contains("vm--"),
        "{fmt}"
    );
    // The restore's commands as their words (the scripts unquoted).
    let rs: String = b
        .stage(Stage::Restore)
        .iter()
        .map(|c| format!("{}\n", c.argv.join(" ")))
        .collect();
    assert!(
        b.stage(Stage::Restore).iter().any(|c| c
            .stdin
            .as_deref()
            .is_some_and(|g| g.contains("!/.bko-holt/raw/**\n"))),
        "{rs}"
    );
    // /.bko-holt is restored (raw volumes are under it), less the backup
    // tool's own records: system.json and the opener's document a stick
    // backup of stacked disks keeps (stick-stacks.md E3); neither it nor
    // what is under it is left out whole (stick-backup.md B6).
    let globs = b
        .stage(Stage::Restore)
        .iter()
        .find_map(|c| c.stdin.as_deref().filter(|g| g.contains("!/.bko-holt/raw/**\n")))
        .unwrap_or_default();
    assert!(
        globs.lines().any(|l| l == "!/.bko-holt/system.json")
            && globs.lines().any(|l| l == "!/.bko-holt/source-open.json")
            && !globs.lines().any(|l| l == "!/.bko-holt")
            && !globs.lines().any(|l| l == "!/.bko-holt/**"),
        "{globs}"
    );
    // Each raw write runs the archiver's dump: tagged (holt-json.md).
    let writes: Vec<&Cmd> = b
        .stage(Stage::Restore)
        .iter()
        .filter(|c| c.argv.iter().any(|a| a.contains("raw-write --size")))
        .collect();
    assert!(
        writes.len() == 25 && writes.iter().all(|c| c.archiver),
        "{rs}"
    );
    assert_eq!(rs.matches("raw-write --size").count(), 25, "{rs}");
    assert_eq!(rs.matches(&format!("lvcreate --devicesfile '' --devices /dev/mapper/luks-{QUBES_LUKS} --snapshot qubes_dom0/")).count(), 13, "{rs}");
    // Each snapshot after its origin's image is written, and before its own.
    let at = |needle: &str| rs.find(needle).unwrap_or_else(|| panic!("{needle}: {rs}"));
    for l in qubes_lvs().iter().filter(|l| l.origin.is_some()) {
        let o = l.origin.unwrap();
        let snap = at(&format!(
            "--snapshot qubes_dom0/{o} -n {} --setactivationskip {}",
            l.name,
            if l.skip { "y" } else { "n" }
        ));
        let mapper = |n: &str| format!("/dev/mapper/qubes_dom0-{};", n.replace('-', "--"));
        assert!(
            at(&format!("--chunk 65536 {}", mapper(o))) < snap
                && snap < at(&format!("--chunk 65536 {}", mapper(l.name))),
            "{}: {rs}",
            l.name
        );
    }
    // The 20 GiB revision of a 10 GiB one gets its own size; activation
    // skip on, then activated to be written.
    assert!(
        rs.contains(
            "--yes --fs ignore -L 20480m qubes_dom0/vm-fedora-44-xfce-root-1794670062-back"
        ),
        "{rs}"
    );
    assert_eq!(rs.matches("lvresize").count(), 1, "{rs}");
    assert!(
        rs.contains("--ignoreactivationskip qubes_dom0/vm-work-private-1794670270-back"),
        "{rs}"
    );
    assert!(rs.contains(&format!("rustic-bko -P {} --repository /srv/bko-repo --no-progress dump latest:/.bko-holt/raw/qubes_dom0/vm-work-private.img", crate::load::archprofile::path())), "{rs}");
    assert!(b.stage(Stage::Restore).iter().any(|c| c.why.as_deref().is_some_and(|w| w.starts_with("thin snapshot qubes_dom0/vm-sys-net-root-snap: lvcreate -s of qubes_dom0/vm-fedora-44-xfce-root") && w.contains("a leftover -snap"))), "{rs}");
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let d = bt.find("dracut --force").expect(&bt);
    let mk = bt
        .find("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n")
        .expect(&bt);
    let chk = bt.find("multiboot2").expect(&bt);
    let nv = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Qubes OS' --loader '\\EFI\\qubes\\grubx64.efi'\n").expect(&bt);
    assert!(d < mk && mk < chk && chk < nv, "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub2-install") && !bt.contains("grub-install"),
        "{bt}"
    );
    for n in [
        "Qubes: 25 volumes of 10 qubes come back as raw images",
        "qubes_dom0/vm-work-volatile: Qubes's volatile volume, made empty",
        "Qubes OS: GRUB 2 without shim (Secure Boot off)",
    ] {
        assert!(
            b.notes.iter().any(|x| x.starts_with(n)),
            "{n}: {:?}",
            b.notes
        );
    }

    // One the backup hasn't, accepted empty: not counted among the images,
    // and an fstab line of its own says what is left to do.
    let mut v = v;
    let work = arr(&v, &["storage", "dm_devices"])
        .iter()
        .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("vm-work-private"))
        .map(|d| s(d, &["name"]).to_string())
        .unwrap();
    let mut line = v.at(&["storage", "fstab", "0"]).unwrap().clone();
    for (k, x) in [
        ("spec", "/dev/qubes_dom0/vm-work-private"),
        ("file", "/work"),
        ("resolves_to", work.as_str()),
    ] {
        line.put(k, x);
    }
    let Some(Value::Arr(fstab)) = v.at_mut(&["storage", "fstab"]) else {
        unreachable!()
    };
    fstab.push(line);
    let stored = qubes_plan(&v).notes;
    let empty = qubes_plan_with(&v, &["--accept-empty", "qubes_dom0/vm-work-private"]).notes;
    for (notes, count, fstab) in [
        (
            &stored,
            "Qubes: 25 volumes of 10 qubes ",
            "a raw volume: written from its image",
        ),
        (
            &empty,
            "Qubes: 24 volumes of ",
            "the restored fstab still names it",
        ),
    ] {
        assert!(notes.iter().any(|x| x.starts_with(count)), "{notes:?}");
        let work: Vec<&String> = notes
            .iter()
            .filter(|x| x.starts_with("fstab's /work "))
            .collect();
        assert!(work.len() == 1 && work[0].contains(fstab), "{work:?}");
    }
}

/// LVs nothing read: inactive, and not among those lvs lists (as another
/// system's are not).  dump warns of them and load refuses to make them
/// without their content, the thin ones without an origin and the linear
/// ones; a volatile volume, meant to be empty, is neither.  `qubes_guest`
/// is the same tree with every LV active.
#[test]
fn qubes_inactive_lvs() {
    let (t, r) = qubes_tree_without(&["swap", "vm-vault-private", "vm-work-volatile"]);
    let calls = r.calls.clone();
    let v = run(&t, true, r);
    let w = warning_texts(&v);
    assert_eq!(
        w.iter()
            .filter(|x| x.starts_with("LVM: not active"))
            .collect::<Vec<_>>(),
        vec![
            "LVM: not active, so their content wasn't read and bko-holt load refuses this layout: qubes_dom0/swap (3.9 GiB), qubes_dom0/vm-vault-private (2 GiB, thin); activate them (lvchange -ay, with -K for activation skip) and dump again, remove what isn't needed, or give load --accept-empty VG/LV for what may come back empty"
        ],
        "{w:?}"
    );
    assert!(
        !calls
            .borrow()
            .iter()
            .any(|c| c.contains("vault") || c.contains("qubes_dom0/swap"))
    );
    let p = qubes_plan(&v).problems;
    let want = [
        "thin LV qubes_dom0/vm-vault-private (2 GiB) wasn't active when the dump was made, so the dump has no device for it and its content wasn't read: load would make it empty; activate it (lvchange -ay qubes_dom0/vm-vault-private), then dump and back up again, remove it if nothing needs it, or give --accept-empty qubes_dom0/vm-vault-private if it may come back empty",
        "LV qubes_dom0/swap (3.9 GiB) wasn't active when the dump was made, so the dump has no device for it and its content wasn't read: load would make it with whatever its place on the target disks holds; activate it (lvchange -ay qubes_dom0/swap), then dump and back up again, remove it if nothing needs it, or give --accept-empty qubes_dom0/swap if it may come back empty",
    ];
    for want in want {
        assert!(p.iter().any(|x| x == want), "{want}: {p:?}");
    }
    assert_eq!(
        p.iter().filter(|x| x.contains("wasn't active")).count(),
        2,
        "{p:?}"
    );

    // --accept-empty: notes instead, one LV each; the linear one's
    // signatures cleared once vgcfgrestore has made it.
    use crate::load::{Stage, commands::Cmd};
    let one = qubes_plan_with(&v, &["--accept-empty", "qubes_dom0/swap"]);
    assert_eq!(one.problems, vec![want[0].to_string()]);
    let args = [
        "--accept-empty",
        "qubes_dom0/swap",
        "--accept-empty",
        "qubes_dom0/vm-vault-private",
    ];
    let b = qubes_plan_with(&v, &args);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    for n in [
        "--accept-empty: LV qubes_dom0/swap (3.9 GiB) comes back without its content: its signatures and its first 4 MiB and last 1 MiB are cleared, and the rest holds whatever its place on the target disks held",
        "--accept-empty: thin LV qubes_dom0/vm-vault-private (2 GiB) comes back empty",
    ] {
        assert!(b.notes.iter().any(|x| x == n), "{n}: {:?}", b.notes);
    }
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    let up = asm.find("vgchange ").expect(&asm);
    let wipe = asm
        .find("wipefs --all /dev/mapper/qubes_dom0-swap\n")
        .expect(&asm);
    let zero = asm
        .find("dd if=/dev/zero of=/dev/mapper/qubes_dom0-swap bs=1M count=4 conv=fsync")
        .expect(&asm);
    let pool = asm.find("--type thin-pool").expect(&asm);
    assert!(up < wipe && wipe < zero && zero < pool, "{asm}");
    assert!(
        asm.contains("--type thin -V 2048m -n vm-vault-private"),
        "{asm}"
    );
    assert!(!asm.contains("qubes_dom0-vm--vault"), "{asm}");
    // A name that isn't such an LV: one that was read, one that isn't there.
    for (bad, why) in [
        (
            "qubes_dom0/vm-work-private",
            "a raw volume, which comes back from its image /.bko-holt/raw/qubes_dom0/vm-work-private.img where the backup has it, and this run couldn't look whether it does: that takes --repo, --password-file and a listing that works",
        ),
        (
            "qubes_dom0/vm-nope",
            "not an LV whose content the dump couldn't read; those are qubes_dom0/swap, qubes_dom0/vm-vault-private",
        ),
    ] {
        let mut a = args.to_vec();
        a.extend(["--accept-empty", bad]);
        assert_eq!(
            qubes_plan_with(&v, &a).problems,
            vec![format!("--accept-empty {bad}: {why}")]
        );
    }

    // A skip-flagged LV that couldn't be activated: its own warning alone.
    // Where lvs doesn't run, it's named like any other.
    let skip = "vm-work-private-1794670270-back";
    let (t, mut r) = qubes_tree_without(&[skip]);
    r.answers.retain(|k, _| !k.starts_with("lvchange "));
    let w = warning_texts(&run(&t, true, r));
    assert!(
        w.len() == 1 && w[0].contains("couldn't be activated read-only"),
        "{w:?}"
    );
    let (t, mut r) = qubes_tree_without(&[skip]);
    r.answers.retain(|k, _| !k.starts_with("lvs "));
    let v = run(&t, true, r);
    let w = warning_texts(&v);
    assert!(
        w.len() == 1 && w[0].contains(&format!("qubes_dom0/{skip} (2 GiB, thin, activation skip)")),
        "{w:?}"
    );

    // That snapshot accepted: an empty thin LV of its own, made with the
    // others before its place in the forest, never a snapshot; what is a
    // snapshot of it is still made from it.
    let full = format!("qubes_dom0/{skip}");
    let p = qubes_plan(&v).problems;
    assert!(
        p.len() == 1
            && p[0].starts_with(&format!("thin snapshot {full} "))
            && p[0].contains(&format!("--accept-empty {full} ")),
        "{p:?}"
    );
    let b = qubes_plan_with(&v, &["--accept-empty", &full]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(
            |n| n.starts_with(&format!("--accept-empty: thin snapshot {full} of "))
                && n.contains("comes back as an empty thin LV of its own")
        ),
        "{:?}",
        b.notes
    );
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    assert!(
        asm.contains(&format!(
            "--type thin -V 2048m -n {skip} --thinpool vm-pool"
        )),
        "{asm}"
    );
    let rs: String = b
        .stage(Stage::Restore)
        .iter()
        .map(|c| format!("{}\n", c.argv.join(" ")))
        .collect();
    assert!(!rs.contains(&format!("-n {skip} ")), "{rs}");
    assert_eq!(rs.matches("--snapshot qubes_dom0/").count(), 12, "{rs}");
}

/// Inactive LVs lvs lists: activated read-only for the dump and let go, so
/// read, and raw volumes whatever they hold (a container's ext4 on a thin
/// LV, an ext4 on a linear one; `qubes_tree` without Qubes: no qubes.xml).
/// load writes their images and makes no filesystem on them.  Swap is made.
/// One whose activation fails is warned of and refused; a volume group
/// Proxmox shares is left alone.
#[test]
fn inactive_lvs_read() {
    use crate::load::{Stage, commands::Cmd};
    let names = ["swap", "vm-vault-private"];
    let debian = |t: &Tree| {
        t.file(
            "/etc/os-release",
            "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n",
        );
    };
    let (t, r) = qubes_tree();
    debian(&t);
    let r = qubes_inactive_runner(r, &names);
    let calls = r.calls.clone();
    let v = run(&t, true, r);
    let dm = |v: &Value, lv: &str| {
        arr(v, &["storage", "dm_devices"])
            .iter()
            .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some(lv))
            .unwrap()
            .clone()
    };
    assert!(dm(&v, "swap").get("raw_volume").is_none());
    let vault = dm(&v, "vm-vault-private");
    assert_eq!(s(&vault, &["content", "type"]), "ext4");
    assert_eq!(
        s(&vault, &["raw_volume", "why"]),
        "it wasn't active, so no backup of files has its ext4"
    );
    assert_eq!(
        vault.at(&["raw_volume", "activated"]),
        Some(&Value::Bool(true))
    );
    let w = warning_texts(&v);
    assert!(
        w.iter().any(|x| x.starts_with("LVM: not active, so activated read-only for the dump and let go after it: qubes_dom0/vm-vault-private (")),
        "{w:?}"
    );
    assert!(
        !w.iter().any(|x| x.contains("refuses this layout")),
        "{w:?}"
    );
    // The thin one's device set read-only right after its lvchange, and a
    // look whether something has it open.
    let all = calls.borrow().clone();
    let ro = all
        .iter()
        .position(|c| c == "blockdev --setro /dev/mapper/qubes_dom0-vm--vault--private")
        .unwrap();
    assert_eq!(
        all[ro - 2..ro],
        [
            "lvchange --activate y qubes_dom0/vm-vault-private",
            "dmsetup info -c --noheadings --separator : -o name,open"
        ]
    );
    // Activated before anything is read, let go at the end, in order.
    let changes: Vec<String> = calls
        .borrow()
        .iter()
        .filter(|c| c.starts_with("lvchange "))
        .map(|c| {
            let mut w = c.split(' ');
            let (on, name) = (w.nth(2).unwrap().to_string(), c.rsplit('/').next().unwrap());
            format!("{on} {name}")
        })
        .collect();
    assert_eq!(
        changes,
        vec![
            "y swap",
            "y vm-vault-private",
            "n swap",
            "n vm-vault-private"
        ]
    );
    assert!(
        calls
            .borrow()
            .iter()
            .position(|c| c.starts_with("dmsetup status"))
            .unwrap()
            > calls
                .borrow()
                .iter()
                .position(|c| c.starts_with("lvchange"))
                .unwrap()
    );
    let b = qubes_plan(&v);
    let fmt: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(
        fmt.contains("mkswap") && !fmt.contains("vm--vault"),
        "{fmt}"
    );
    let rs: String = b
        .stage(Stage::Restore)
        .iter()
        .map(|c| format!("{}\n", c.argv.join(" ")))
        .collect();
    assert!(
        rs.contains("dump latest:/.bko-holt/raw/qubes_dom0/vm-vault-private.img")
            && rs.contains("--chunk 65536 /dev/mapper/qubes_dom0-vm--vault--private;"),
        "{rs}"
    );
    // The dump activated it, so it is a raw volume: --accept-empty's only
    // where the backup hasn't its image, which this plan didn't look for.
    assert!(
        qubes_plan_with(&v, &["--accept-empty", "qubes_dom0/vm-vault-private"])
            .problems
            .iter()
            .any(|p| p.contains("this run couldn't look whether it does"))
    );

    // The linear one holding ext4: raw, written with the linear ones.
    let (t, r) = qubes_tree();
    debian(&t);
    t.file(
        "/dev/dm-1",
        ext4_with("", "9b0e5c11-0000-4000-8000-0000000000aa"),
    );
    let v = run(&t, true, qubes_inactive_runner(r, &names));
    assert_eq!(
        s(&dm(&v, "swap"), &["raw_volume", "why"]),
        "it wasn't active, so no backup of files has its ext4"
    );
    let b = qubes_plan(&v);
    let fmt: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(!fmt.contains("qubes_dom0-swap"), "{fmt}");
    assert!(
        b.stage(Stage::Restore).iter().any(|c| c
            .argv
            .iter()
            .any(|a| a.contains("raw-write --size")
                && a.contains("--chunk 65536 /dev/mapper/qubes_dom0-swap;"))),
        "{:?}",
        b.notes
    );

    // Activation fails for one: its own warning, and load's refusal.
    let (t, r) = qubes_tree_without(&["vm-vault-private"]);
    debian(&t);
    let mut r = qubes_inactive_runner(r, &names);
    r.answers
        .retain(|k, _| !(k.starts_with("lvchange --activate y ") && k.contains("vault")));
    let v = run(&t, true, r);
    let w = warning_texts(&v);
    assert_eq!(
        w.iter().filter(|x| x.contains("vault")).collect::<Vec<_>>(),
        vec![
            "qubes_dom0/vm-vault-private isn't active and couldn't be activated read-only for the dump (lvchange -ay failed): its content wasn't read, and bko-holt load refuses this layout without --accept-empty qubes_dom0/vm-vault-private"
        ],
        "{w:?}"
    );
    assert!(
        qubes_plan(&v)
            .problems
            .iter()
            .any(|p| p.starts_with("thin LV qubes_dom0/vm-vault-private "))
    );

    // Proxmox's shared group: nothing of it activated, a warning says why.
    let (t, r) = qubes_tree_without(&["vm-vault-private"]);
    debian(&t);
    t.file(
        "/etc/pve/storage.cfg",
        "lvm: san\n\tvgname qubes_dom0\n\tshared 1\n",
    );
    let r = qubes_inactive_runner(r, &["vm-vault-private"]);
    let calls = r.calls.clone();
    let w = warning_texts(&run(&t, true, r));
    assert!(
        !calls.borrow().iter().any(|c| c.starts_with("lvchange ")),
        "{:?}",
        calls.borrow()
    );
    assert!(
        w.iter().any(|x| x.contains("qubes_dom0/vm-vault-private (2 GiB, thin); the dump left them alone, as volume group qubes_dom0 is Proxmox's shared storage san (/etc/pve/storage.cfg), so they may be in use on another machine; activate them")),
        "{w:?}"
    );
}

/// A stopped container's LV that a killed dump left active: the next dump
/// lets it go by that one's record, so it is a raw volume again, not a
/// filesystem that a restore makes empty.  A Ctrl-C while it is active
/// gives no dump, and leaves it as it was, once the step it came in is done.
#[test]
fn a_killed_dumps_volume_is_read() {
    use crate::qubes::sample::{LVS, Lvm};
    use crate::sys::Sys;
    let vault = "qubes_dom0/vm-vault-private";
    let dump = |stop_at: Option<&str>| {
        let (t, mut r) = qubes_tree();
        r.answers.remove(LVS);
        r.stop_at = stop_at.map(str::to_string);
        t.file(
            "/etc/os-release",
            "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n",
        )
        .file(
            "/run/bko-holt/dump-lvs.7",
            format!(r#"{{"boot":null,"pid":7,"start":"x","lvs":["{vault}"],"pools":[]}}"#),
        );
        let lvm = Lvm {
            fake: r,
            ..Default::default()
        };
        lvm.lvs.borrow_mut().extend(
            [
                ("qubes_dom0/root", "Vwi-aotz--", false),
                ("qubes_dom0/vm-pool", "twi-aotz--", false),
                (vault, "Vwi-a-tz--", true),
            ]
            .map(|(n, a, ro)| (n.to_string(), a.to_string(), ro)),
        );
        let after = Lvm {
            lvs: lvm.lvs.clone(),
            ..Default::default()
        };
        let calls = lvm.fake.calls.clone();
        let sys = Sys::new(t.root(), Box::new(lvm), true);
        let os = crate::osrel::read(&sys);
        let v = crate::report::build_with(
            &sys,
            os.as_ref(),
            "2026-12-22T00:00:00Z",
            &[],
            &[],
            &crate::luksheader::Options::default(),
        );
        assert_eq!(after.active(), ["qubes_dom0/root", "qubes_dom0/vm-pool"]);
        assert_eq!(sys.list("/run/bko-holt"), Vec::<String>::new());
        let calls = calls.borrow().clone();
        (v, move |what: &str| {
            calls.iter().any(|c| c.starts_with(what))
        })
    };
    let (rpm, last) = ("rpm -qa", "systemd-detect-virt");
    let (v, ran) = dump(None);
    let v = v.unwrap();
    assert!(ran(rpm) && ran(last));
    let lv = arr(&v, &["storage", "dm_devices"])
        .iter()
        .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("vm-vault-private"))
        .unwrap();
    assert_eq!(
        s(lv, &["raw_volume", "why"]),
        "it wasn't active, so no backup of files has its ext4"
    );
    assert_eq!(
        lv.at(&["raw_volume", "activated"]),
        Some(&Value::Bool(true))
    );
    let w = warning_texts(&v);
    assert!(
        w.iter().any(|x| x.starts_with("LVM: not active, so activated read-only for the dump and let go after it: qubes_dom0/vm-vault-private (")),
        "{w:?}"
    );
    let left_out = |x: &&String| x.contains("mounted nowhere") && x.contains(vault);
    assert_eq!(w.iter().find(left_out), None);
    // Stopped as it is activated, and in the middle of the dump: no later
    // step is begun.
    for (at, later) in [
        (
            "blockdev --setro /dev/mapper/qubes_dom0-vm--vault--private",
            rpm,
        ),
        (
            "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
            last,
        ),
    ] {
        let (v, ran) = dump(Some(at));
        assert_eq!(
            v.unwrap_err(),
            "stopped by SIGINT: the logical volumes activated for the dump were let go",
            "{at}"
        );
        assert!(ran(at) && !ran(later), "{at}");
    }
}

/// A volume that a guest's start activates just before the dump would have,
/// and that has no image so, is named in one warning, among those mounted
/// nowhere: with a filesystem, and with a closed LUKS container (`unopened`).
#[test]
fn a_volume_a_guest_took_is_named_once() {
    use crate::qubes::sample::{LVS, Lvm};
    let vault = "qubes_dom0/vm-vault-private";
    for (luks, ty) in [(false, "ext4"), (true, "crypto_LUKS")] {
        let (t, mut r) = qubes_tree();
        r.answers.remove(LVS);
        t.file(
            "/etc/os-release",
            "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n",
        );
        if luks {
            let uuid = "9b0e5c11-0000-4000-8000-0000000000aa";
            t.file(
                "/dev/mapper/qubes_dom0-vm--vault--private",
                crate::probe::luks::sample::luks2(uuid, ""),
            );
        }
        let lvm = Lvm {
            fake: r,
            ..Default::default()
        };
        lvm.lvs.borrow_mut().extend(
            [
                ("qubes_dom0/root", "Vwi-aotz--"),
                ("qubes_dom0/vm-pool", "twi-aotz--"),
                (vault, "Vwi---tz--"),
            ]
            .map(|(n, a)| (n.to_string(), a.to_string(), false)),
        );
        let then = ("signals held".to_string(), vault.to_string(), true, false);
        lvm.meanwhile.borrow_mut().push(then);
        let sys = crate::sys::Sys::new(t.root(), Box::new(lvm), true);
        let v = crate::report::build_with(
            &sys,
            crate::osrel::read(&sys).as_ref(),
            "2026-12-22T00:00:00Z",
            &[],
            &[],
            &crate::luksheader::Options::default(),
        )
        .unwrap();
        let w = warning_texts(&v);
        let w: Vec<&String> = w.iter().filter(|x| x.contains(vault)).collect();
        assert_eq!(w.len(), 1, "{luks}: {w:?}");
        assert!(
            w[0].starts_with("LVM: active, but mounted nowhere here: "),
            "{luks}: {w:?}"
        );
        assert!(w[0].contains(&format!("{vault} (")), "{luks}: {w:?}");
        assert!(w[0].contains(&format!(", {ty})")), "{luks}: {w:?}");
    }
}

/// An LV that was active and mounted nowhere, holding a filesystem load
/// makes: made, and said to stay empty (a running container's); not swap,
/// nor the mounted root.
#[test]
fn unmounted_lv_is_said_to_stay_empty() {
    let (t, r) = qubes_tree();
    t.file(
        "/etc/os-release",
        "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n",
    );
    let v = run(&t, true, r);
    let b = qubes_plan(&v);
    let n: Vec<&String> = b
        .notes
        .iter()
        .filter(|n| n.contains("is made anew and stays empty"))
        .map(|n| n as &String)
        .collect();
    assert!(
        n.iter().any(|x| x.starts_with("qubes_dom0/vm-vault-private: its ext4 is made anew and stays empty: it was mounted nowhere when the dump was made")),
        "{n:?}"
    );
    assert!(
        !n.iter()
            .any(|x| x.starts_with("qubes_dom0/root:") || x.starts_with("qubes_dom0/swap:")),
        "{n:?}"
    );
    // The dump said so already, of each of them, in one warning.
    let w = warning_texts(&v);
    let w: Vec<&String> = w
        .iter()
        .filter(|x| x.starts_with("LVM: active, but mounted nowhere here: qubes_dom0/"))
        .collect();
    assert_eq!(w.len(), 1, "{w:?}");
    for x in &n {
        let lv = x.split(':').next().unwrap();
        assert!(
            w[0].contains(&format!("{lv} (64 KiB, ext4)")),
            "{lv}: {w:?}"
        );
    }
    assert_eq!(w[0].matches(", ext4)").count(), n.len(), "{w:?}");
}

/// LVs that were active and hold what nothing had open, straight on the LV
/// (a running virtual machine's disk): a closed LUKS container, and a ZFS
/// pool that isn't imported.  The dump names the first in the same warning, and
/// the pool in one of its own, and load says so too, or refuses.  Not this system's own: a device of its
/// imported pool, and a member of its md array.
#[test]
fn unopened_lvs_are_said_by_the_dump_as_by_load() {
    use crate::probe::{luks, md, zfs};
    let (t, mut r) = qubes_tree();
    r.answers.extend(zfs_root_tree().1.answers);
    let at = |lv: &str| format!("/dev/mapper/qubes_dom0-{}", lv.replace('-', "--"));
    let label = |pool: &str, guid: u32| {
        let cfg = format!(
            r#"{{"version": 5000, "name": "{pool}", "state": 0, "txg": 4, "pool_guid": {guid}, "top_guid": 1, "guid": 1, "vdev_children": 1,
                "vdev_tree": {{"type": "disk", "id": 0, "guid": 1, "path": "/dev/ada0", "whole_disk": 0, "ashift": 12}}}}"#
        );
        zfs::pack::vdev(4 << 20, &crate::json::parse(&cfg).unwrap())
    };
    let (vault, member) = ("vm-vault-private", at("vm-default-mgmt-dvm-private"));
    let uuid = "9b0e5c11-0000-4000-8000-0000000000aa";
    t.file(
        "/etc/os-release",
        "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n",
    )
    .file(&at(vault), luks::sample::luks2(uuid, ""))
    .file(&at("vm-untrusted-private"), label("guest", 999))
    .file(&at("vm-default-dvm-private"), label("rpool", 777))
    .file(&member, md::sample::v1(1 << 20, 4096, "host:0", 1, 0, 0))
    .disk("md0", "9:0", &[0u8; 4096], 512);
    let dm = std::fs::read_link(t.p(&member)).unwrap();
    let dm = dm.file_name().unwrap().to_str().unwrap();
    t.file(&format!("/sys/block/md0/slaves/{dm}"), "")
        .file(&format!("/sys/block/{dm}/holders/md0"), "");
    let v = run(&t, true, r);
    let w = warning_texts(&v);
    let w: Vec<&String> = w.iter().filter(|x| x.contains(vault)).collect();
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].starts_with("LVM: active, but mounted nowhere here: qubes_dom0/vm-sys-firewall-private (64 KiB, ext4), qubes_dom0/vm-vault-private (64 KiB, crypto_LUKS): "), "{w:?}");
    // The refusal in a warning of its own, for the pool that isn't imported.
    let z = warning_texts(&v);
    let z: Vec<&String> = z
        .iter()
        .filter(|x| x.contains("qubes_dom0/vm-untrusted-private"))
        .collect();
    assert_eq!(z.len(), 1, "{z:?}");
    assert!(
z[0].starts_with("ZFS: the ZFS pool guest (GUID 999) on ")
            && z[0].contains(" isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump")
            && z[0].contains("if a virtual machine uses qubes_dom0/vm-untrusted-private, don't import the pool here"),
        "{z:?}"
    );
    let b = qubes_plan(&v);
    let closed = format!("qubes_dom0/{vault}: it holds a LUKS container that was closed");
    assert!(
        b.notes.iter().any(|x| x.starts_with(&closed)),
        "{:?}",
        b.notes
    );
    let pools: Vec<&String> = b
        .problems
        .iter()
        .filter(|x| x.contains("wasn't imported when the dump was made"))
        .collect();
    assert_eq!(pools.len(), 1, "{pools:?}");
    assert!(
        pools[0].starts_with("ZFS pool guest has labels on disk"),
        "{pools:?}"
    );
}

/// A volume group that lies in a raw volume (a virtual machine's, its PV
/// straight on the LV): load makes nothing of it, as its bytes come back
/// with the volume's.
#[test]
fn inner_volume_group_comes_with_its_raw_volume() {
    use crate::load::{Stage, commands::Cmd};
    let (t, r) = qubes_tree();
    let v = run(&t, true, r);
    let mut w = v.clone();
    let vault = arr(&v, &["storage", "dm_devices"])
        .iter()
        .find(|d| d.at(&["dm", "lv"]).and_then(Value::as_str) == Some("vm-vault-private"))
        .map(|d| s(d, &["name"]))
        .unwrap();
    let inner = crate::json::parse(&format!(
        r#"{{"name": "guest", "id": "gggggg-gggg-gggg-gggg-gggg-gggg-gggggg", "extent_size_bytes": 4194304, "status": [], "flags": [],
            "physical_volumes": [{{"name": "pv0", "id": "hhhhhh-hhhh-hhhh-hhhh-hhhh-hhhh-hhhhhh", "device": "{vault}", "status": ["ALLOCATABLE"]}}],
            "logical_volumes": [{{"name": "r", "id": "x", "status": ["VISIBLE"], "flags": [], "segments": [{{"type": "raid1"}}]}},
             {{"name": "t", "id": "y", "status": ["VISIBLE"], "flags": [], "segments": [{{"type": "thin", "thin_pool": "p", "origin": "u"}}]}}]}}"#
    ))
    .unwrap();
    let mut vgs = arr(&v, &["storage", "lvm", "volume_groups"]).clone();
    vgs.push(inner);
    set_at(
        &mut w,
        &["storage", "lvm", "volume_groups"],
        Value::Arr(vgs),
    );
    let b = qubes_plan(&w);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    assert!(!asm.contains("guest"), "{asm}");
}

/// The inactive LVs load makes empty: a volatile volume (no warning, no
/// problem, its note as ever; by its name when the dump has no
/// storage.qubes, but not on another system), and a thin LV the dump shows
/// to hold nothing, by its own mapped bytes or its pool's use.
#[test]
fn qubes_inactive_meant_empty() {
    let (t, r) = qubes_tree_without(&["vm-work-volatile"]);
    let v = run(&t, true, r);
    assert_eq!(warning_texts(&v), Vec::<String>::new());
    let volatile = |w: &Value| {
        let b = qubes_plan(w);
        (
            b.problems
                .iter()
                .filter(|x| x.contains("vm-work-volatile"))
                .count(),
            b.notes
                .iter()
                .filter(|x| x.starts_with("qubes_dom0/vm-work-volatile: Qubes's volatile volume"))
                .count(),
        )
    };
    assert!(qubes_plan(&v).problems.is_empty());
    assert_eq!(volatile(&v), (0, 1));
    let mut w = v.clone();
    set_at(&mut w, &["storage", "qubes"], Value::Null);
    assert_eq!(volatile(&w), (0, 1));
    set_at(&mut w, &["os", "id"], Value::from("fedora"));
    set_at(&mut w, &["os", "version_id"], Value::from("44"));
    assert_eq!(volatile(&w), (1, 0));

    let (t, r) = qubes_tree_without(&["vm-vault-private"]);
    let v = run(&t, true, r);
    let at = |n: &str, k: &str| {
        let i = arr(
            &v,
            &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
        )
        .iter()
        .position(|l| l.get("name").and_then(Value::as_str) == Some(n))
        .unwrap()
        .to_string();
        let mut w = v.clone();
        set_in(
            &mut w,
            &[
                "storage",
                "lvm",
                "volume_groups",
                "0",
                "logical_volumes",
                &i,
                k,
            ],
            Value::from(0u64),
        );
        qubes_plan(&w).problems
    };
    assert_eq!(qubes_plan(&v).problems.len(), 1);
    assert!(at("vm-vault-private", "mapped_bytes").is_empty());
    assert!(at("vm-pool", "data_used_bytes").is_empty());
}

/// What load refuses on a Qubes dump: a thin LV with an external origin;
/// a pool whose source used more data than it is made with; a snapshot
/// whose origin isn't in the dump; Qubes's btrfs layout; Qubes 4.2.
#[test]
fn qubes_refusals() {
    let (t, r) = qubes_tree();
    let v = run(&t, true, r);
    let lvs = || {
        arr(
            &v,
            &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
        )
        .clone()
    };
    let idx = |n: &str| {
        lvs()
            .iter()
            .position(|l| l.get("name").and_then(Value::as_str) == Some(n))
            .unwrap()
            .to_string()
    };
    let check = |w: Value, want: &str| {
        let p = qubes_plan(&w).problems;
        assert!(p.iter().any(|x| x.contains(want)), "{want}: {p:?}");
    };
    let mut w = v.clone();
    let i = idx("vm-vault-private");
    set_in(
        &mut w,
        &[
            "storage",
            "lvm",
            "volume_groups",
            "0",
            "logical_volumes",
            &i,
            "segments",
            "0",
            "external_origin",
        ],
        Value::from("ext"),
    );
    check(w, "has the external origin ext");
    let mut w = v.clone();
    set_in(
        &mut w,
        &[
            "storage",
            "lvm",
            "volume_groups",
            "0",
            "logical_volumes",
            &idx("vm-pool"),
            "data_used_bytes",
        ],
        Value::from(40u64 << 30),
    );
    check(
        w,
        "thin pool qubes_dom0/vm-pool: the source had 40 GiB of data in use, more than the 34.5 GiB",
    );
    let mut w = v.clone();
    let mut all = lvs();
    all.retain(|l| {
        l.get("name").and_then(Value::as_str) != Some("vm-fedora-44-xfce-root-1794670030-back")
    });
    set_in(
        &mut w,
        &["storage", "lvm", "volume_groups", "0", "logical_volumes"],
        Value::Arr(all),
    );
    check(
        w,
        "is a thin snapshot of vm-fedora-44-xfce-root-1794670030-back, which isn't a thin LV of pool vm-pool in the dump",
    );
    let mut w = v.clone();
    set_in(
        &mut w,
        &["storage", "fstab", "0", "type"],
        Value::from("btrfs"),
    );
    check(w, "Qubes OS on btrfs");
    let mut w = v.clone();
    let root = w.str_at(&["storage", "fstab", "0", "resolves_to"]);
    let root = root.unwrap().to_string();
    let dms = w.at_mut(&["storage", "dm_devices"]).unwrap();
    let mut dms = dms.as_array_mut().unwrap().iter_mut();
    let dm = dms.find(|d| d.get_str("name") == Some(&root)).unwrap();
    dm.get_mut("content").unwrap().put("type", "btrfs");
    set_in(
        &mut w,
        &["storage", "fstab", "0", "type"],
        Value::from("auto"),
    );
    check(w, "Qubes OS on btrfs");
    let mut w = v.clone();
    set_at(&mut w, &["os", "version_id"], Value::from("4.2"));
    check(w, "restores Qubes OS 4.3 and later only");
}
