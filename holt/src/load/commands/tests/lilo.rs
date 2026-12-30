//! Tests of commands/lilo.rs.

use super::{built_from, text};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::lilo::{LiloCopy, lilo_hex_is, lilo_root_copy};

/// boot.lilo.conf must be /etc/lilo.conf, the dump's: the copy lilo
/// runs on is written, and removed, at `{t}{conf}.bko-holt` from
/// outside the chroot, while the host's /run and /dev are bound in.
/// Any other (relative, with a `..`, or in /run) is a plan problem, and
/// no LILO step is built (ext-audit 001).
#[test]
fn a_lilo_conf_outside_the_target_is_a_problem() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/slackware15/src.json"
    ))
    .unwrap();
    let from = "\"conf\": \"/etc/lilo.conf\"";
    let good = built_from(&j, &[]);
    let t = text(good.stage(Stage::Boot));
    assert!(t.contains(" lilo "), "{t}");
    assert!(
        !good.problems.iter().any(|p| p.contains("boot.lilo.conf")),
        "{:?}",
        good.problems
    );
    for conf in [
        "/etc/../../../root/x",
        "etc/lilo.conf",
        "../x",
        "/run/a/b",
        "/dev/lilo-x",
        "/etc/lilo.conf/",
    ] {
        let changed = j.replacen(from, &format!("\"conf\": \"{conf}\""), 1);
        assert_ne!(changed, j, "{from}");
        let b = built_from(&changed, &[]);
        let want = format!(
            "LILO: the dump's boot.lilo.conf {conf:?} isn't /etc/lilo.conf, the only one bko-holt dump keeps, so bko-holt won't write a copy of it in the restored system"
        );
        assert!(b.problems.contains(&want), "{conf}: {:?}", b.problems);
        let t = text(b.stage(Stage::Boot));
        assert!(!t.contains(" lilo ") && !t.contains(conf), "{conf}: {t}");
    }
}

/// boot.lilo as the dump keeps a lilo.conf's items (`lilo_conf_json`'s
/// options, and each section's kind, path and options).
fn lilo_dump(text: &str) -> Value {
    use crate::json::Obj;
    let c = crate::boot::LiloConf::parse(text);
    let list = |its: &[crate::boot::LiloItem]| -> Vec<String> {
        its.iter()
            .map(|(k, v)| v.as_ref().map_or_else(|| k.clone(), |v| format!("{k}={v}")))
            .collect()
    };
    let images: Vec<Value> = c
        .sections
        .iter()
        .map(|(k, p, its)| {
            Obj::new()
                .set("kind", k.as_str())
                .set("path", p.as_str())
                .set("options", list(its))
                .build()
        })
        .collect();
    Obj::new()
        .set("conf", "/etc/lilo.conf")
        .set("options", list(&c.global))
        .set("images", images)
        .build()
}

/// `lilo_root_copy` where the rescue names every device as the source did.
fn copy_of(lilo: &Value) -> Result<Option<LiloCopy>, String> {
    lilo_root_copy(lilo, &|_| None, &|_| None, None)
}

/// The copy's sections, parsed as the dump parses lilo.conf.
fn lilo_copy(text: &str) -> (String, crate::boot::LiloConf) {
    let copy = copy_of(&lilo_dump(text)).unwrap().expect(text).text;
    let c = crate::boot::LiloConf::parse(&copy);
    (copy, c)
}

/// `lilo_root_copy`: root=/dev/NAME by name at the end of the image's
/// effective append= (the global one it inherits made its own; its own;
/// a new one), nothing for root=UUID= or a root= already in append=,
/// /dev/md/N as the kernel's /dev/mdN, and every other item kept.
#[test]
fn lilo_root_copies() {
    use crate::boot::lilo_get;
    // The global append=, inherited: the image's own copy of it.  A
    // second image on another root keeps the global one unchanged.
    let conf = "append=\" vt.default_utf8=0\"\nboot = /dev/vda\nprompt\ntimeout = 50\nchange-rules\n  reset\nvga = normal\nimage = /boot/vmlinuz\n  root = /dev/vda2\n  label = Linux\n  read-only\nimage = /boot/vmlinuz-old\n  root = UUID=1234\n  label = Old\nother = /dev/vda3\n  label = Other\n";
    let (copy, c) = lilo_copy(conf);
    assert_eq!(
        lilo_get(&c.global, "append"),
        Some(" vt.default_utf8=0"),
        "{copy}"
    );
    assert_eq!(
        c.global,
        crate::boot::LiloConf::parse(conf).global,
        "{copy}"
    );
    assert_eq!(
        lilo_get(&c.sections[0].2, "append"),
        Some(" vt.default_utf8=0 root=/dev/vda2"),
        "{copy}"
    );
    assert_eq!(lilo_get(&c.sections[0].2, "root"), Some("/dev/vda2"));
    assert!(
        c.sections[0]
            .2
            .iter()
            .any(|(k, v)| k == "read-only" && v.is_none())
    );
    // root=UUID= goes through as text: left alone.
    assert_eq!(lilo_get(&c.sections[1].2, "append"), None, "{copy}");
    assert_eq!(
        (c.sections[2].0.as_str(), c.sections[2].1.as_str()),
        ("other", "/dev/vda3")
    );
    assert_eq!(c.sections.len(), 3);

    // The image's own append=: there.
    let (copy, c) = lilo_copy(
        "boot=/dev/vda\nappend=\"quiet\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  append=\"vga=normal ro\"\n",
    );
    assert_eq!(lilo_get(&c.global, "append"), Some("quiet"), "{copy}");
    assert_eq!(
        lilo_get(&c.sections[0].2, "append"),
        Some("vga=normal ro root=/dev/vda2"),
        "{copy}"
    );
    assert_eq!(
        c.sections[0]
            .2
            .iter()
            .filter(|(k, _)| k == "append")
            .count(),
        1
    );

    // No append= at all, the root= global: a new append= on the image.
    let (copy, c) =
        lilo_copy("boot=/dev/vda\nroot=/dev/vda2\nimage=/boot/vmlinuz\n  label=Linux\n");
    assert_eq!(
        lilo_get(&c.sections[0].2, "append"),
        Some("root=/dev/vda2"),
        "{copy}"
    );
    assert_eq!(lilo_get(&c.global, "append"), None);
    assert!(copy.starts_with("# bko-holt load: /etc/lilo.conf with root= by name added to append= (Linux: root=/dev/vda2)"), "{copy}");

    // A /dev/md/N root, by the kernel's name.
    let (copy, c) =
        lilo_copy("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/md/0\n  label=Linux\n");
    assert_eq!(
        lilo_get(&c.sections[0].2, "append"),
        Some("root=/dev/md0"),
        "{copy}"
    );

    // Nothing to add: root=UUID=, LABEL=, current, /dev/mapper/, no
    // root=, literal=, or a root= already in append= or addappend=.
    for conf in [
        "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=UUID=1234\n",
        "boot=/dev/vda\nroot=LABEL=root\nimage=/boot/vmlinuz\n",
        "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=current\n",
        "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/mapper/root\n",
        "boot=/dev/vda\nimage=/boot/vmlinuz\n",
        "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  literal=\"root=/dev/vda2 ro\"\n",
        "boot=/dev/vda\nappend=\"root=/dev/vda2 ro\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n",
        "boot=/dev/vda\nappend=\"ro\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  addappend=\"root=/dev/vda3\"\n",
    ] {
        assert_eq!(copy_of(&lilo_dump(conf)), Ok(None), "{conf}");
    }
}

/// `lilo_root_copy` refuses what lilo would refuse (a command line over
/// 511 characters) and what the copy couldn't say as lilo reads it.
#[test]
fn lilo_root_copy_refusals() {
    let long = "x".repeat(490);
    let e = copy_of(&lilo_dump(&format!("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\n  append=\"{long}\"\n"))).unwrap_err();
    assert!(e.starts_with("/etc/lilo.conf's image Linux would have a kernel command line of up to 522 characters with root=/dev/vda2 added to its append=, over lilo's 511"), "{e}");
    // Just under: ro (3) root=ffffffff (14) the append, less its space.
    let fits = "x".repeat(511 - 3 - 14 - " root=/dev/vda2".len());
    assert!(copy_of(&lilo_dump(&format!("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  read-only\n  append=\"{fits}\"\n"))).unwrap().is_some());
    let e = copy_of(&lilo_dump(
        "boot=/dev/vda\npassword=\"\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n",
    ))
    .unwrap_err();
    assert!(e.starts_with("/etc/lilo.conf has password=\"\""), "{e}");
    let e = copy_of(&lilo_dump(
        "boot=/dev/vda\nmessage=$HOME/m\nimage=/boot/vmlinuz\n  root=/dev/vda2\n",
    ))
    .unwrap_err();
    assert!(
        e.starts_with("/etc/lilo.conf's message=$HOME/m has a quote, backslash or $"),
        "{e}"
    );
    let e = copy_of(
        &crate::json::Obj::new()
            .set("conf", "/etc/lilo.conf")
            .build(),
    )
    .unwrap_err();
    assert!(
        e.starts_with("the dump's boot.lilo doesn't keep /etc/lilo.conf's items"),
        "{e}"
    );
}

/// `lilo_root_copy` with the rescue naming the target otherwise: boot=
/// and disk= (global and a section's) and the root= of an image given
/// root= by name are the rescue's names; the root= by name stays the
/// source's.  A copy is made for the names alone, too.
#[test]
fn lilo_copy_renames_for_the_rescue() {
    use crate::boot::lilo_get;
    let rescue = |p: &str| p.strip_prefix("/dev/vda").map(|n| format!("/dev/vdb{n}"));
    let conf = "boot=/dev/vda\ndisk=/dev/vda\n  bios=0x80\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\n";
    let c = lilo_root_copy(&lilo_dump(conf), &rescue, &|_| None, None)
        .unwrap()
        .unwrap();
    let p = crate::boot::LiloConf::parse(&c.text);
    assert_eq!(lilo_get(&p.global, "boot"), Some("/dev/vdb"), "{}", c.text);
    assert_eq!(lilo_get(&p.global, "disk"), Some("/dev/vdb"), "{}", c.text);
    assert_eq!(
        lilo_get(&p.sections[0].2, "root"),
        Some("/dev/vdb2"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[0].2, "append"),
        Some("root=/dev/vda2"),
        "{}",
        c.text
    );
    assert_eq!(c.added, ["Linux: root=/dev/vda2"]);
    assert_eq!(
        c.renamed,
        [
            "Linux's root=/dev/vda2 as /dev/vdb2",
            "boot=/dev/vda as /dev/vdb",
            "disk=/dev/vda as /dev/vdb"
        ]
    );
    assert!(c.text.starts_with("# bko-holt load: /etc/lilo.conf with root= by name added to append= (Linux: root=/dev/vda2) and with the devices lilo opens named as the rescue names the target's (Linux's root=/dev/vda2 as /dev/vdb2, boot=/dev/vda as /dev/vdb, disk=/dev/vda as /dev/vdb);"), "{}", c.text);
    // root=UUID= needs no root= by name, but boot= is still the rescue's.
    let c = lilo_root_copy(
        &lilo_dump("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=\"UUID=1234\"\n  label=Linux\n"),
        &rescue,
        &|_| None,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(
        c.added.is_empty() && c.renamed == ["boot=/dev/vda as /dev/vdb"],
        "{c:?}"
    );
    assert_eq!(
        lilo_get(&crate::boot::LiloConf::parse(&c.text).sections[0].2, "root"),
        Some("UUID=1234")
    );
    // The refusals hold for a copy made for the names alone.
    let e = lilo_root_copy(
        &lilo_dump("boot=/dev/vda\nmessage=$HOME/m\nimage=/boot/vmlinuz\n  root=UUID=1234\n"),
        &rescue,
        &|_| None,
        None,
    )
    .unwrap_err();
    assert!(
        e.starts_with("/etc/lilo.conf's message=$HOME/m has a quote, backslash or $"),
        "{e}"
    );
    // The same names in the rescue: nothing to change.
    assert_eq!(
        lilo_root_copy(
            &lilo_dump("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=UUID=1234\n"),
            &|_| None,
            &|_| None,
            None
        ),
        Ok(None)
    );

    // Every device lilo opens: the root= of an image whose append= has
    // root= already, the global root= an image inherits, an other=
    // section's device and its table=, raid-extra-boot='s disks.
    let conf = "boot=/dev/vda\nroot=/dev/vda2\nraid-extra-boot=/dev/vda,/dev/sdc\nimage=/boot/vmlinuz\n  label=Linux\n  append=\"root=/dev/vda5 ro\"\n  root=/dev/vda5\nimage=/boot/vmlinuz-old\n  label=Old\n  addappend=\"root=/dev/vda2\"\nother=/dev/vda1\n  label=Windows\n  table=/dev/vda\n";
    let c = lilo_root_copy(&lilo_dump(conf), &rescue, &|_| None, None)
        .unwrap()
        .unwrap();
    assert!(c.added.is_empty(), "{c:?}");
    assert_eq!(
        c.renamed,
        [
            "Linux's root=/dev/vda5 as /dev/vdb5",
            "Windows's other=/dev/vda1 as /dev/vdb1",
            "Windows's table=/dev/vda as /dev/vdb",
            "boot=/dev/vda as /dev/vdb",
            "root=/dev/vda2 as /dev/vdb2",
            "raid-extra-boot=/dev/vda,/dev/sdc as /dev/vdb,/dev/sdc"
        ]
    );
    let p = crate::boot::LiloConf::parse(&c.text);
    assert_eq!(lilo_get(&p.global, "root"), Some("/dev/vdb2"), "{}", c.text);
    assert_eq!(
        lilo_get(&p.sections[0].2, "root"),
        Some("/dev/vdb5"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[0].2, "append"),
        Some("root=/dev/vda5 ro"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[1].2, "addappend"),
        Some("root=/dev/vda2"),
        "{}",
        c.text
    );
    assert_eq!(
        (p.sections[2].0.as_str(), p.sections[2].1.as_str()),
        ("other", "/dev/vdb1"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[2].2, "table"),
        Some("/dev/vdb"),
        "{}",
        c.text
    );
    // literal= with no root= in it: its kernel takes lilo's number for
    // root=, which a renamed root= would make the rescue's; refused.
    // With root= in it, the number doesn't matter: renamed.
    let lit = |l: &str| {
        lilo_dump(&format!(
            "boot=/dev/vda\nimage=/boot/vmlinuz\n  label=Linux\n  root=/dev/vda2\n  literal=\"{l}\"\n"
        ))
    };
    let e = lilo_root_copy(&lit("ro quiet"), &rescue, &|_| None, None).unwrap_err();
    assert!(e.starts_with("/etc/lilo.conf's image Linux has literal= with no root= in it, so its kernel finds / by the device number lilo writes for root=/dev/vda2"), "{e}");
    assert_eq!(copy_of(&lit("ro quiet")), Ok(None));
    let c = lilo_root_copy(&lit("root=/dev/vda2 ro"), &rescue, &|_| None, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        c.renamed,
        [
            "Linux's root=/dev/vda2 as /dev/vdb2",
            "boot=/dev/vda as /dev/vdb"
        ]
    );

    // With the source's number for a root= (lilo_root_number): root= is
    // that number, global or an image's, the root= by name in append=
    // still the source's name; boot= the rescue's.  A literal= image
    // then keeps the source's number, so it isn't refused.
    let number = |p: &str| (p == "/dev/vda2").then(|| "0xfe02".to_string());
    let conf = "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\n";
    let c = lilo_root_copy(&lilo_dump(conf), &rescue, &number, None)
        .unwrap()
        .unwrap();
    let p = crate::boot::LiloConf::parse(&c.text);
    assert_eq!(
        lilo_get(&p.sections[0].2, "root"),
        Some("0xfe02"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[0].2, "append"),
        Some("root=/dev/vda2"),
        "{}",
        c.text
    );
    assert_eq!(
        (c.renamed.as_slice(), c.numbered.as_slice()),
        (
            &["boot=/dev/vda as /dev/vdb".to_string()][..],
            &["Linux's root=/dev/vda2 as 0xfe02".to_string()][..]
        )
    );
    assert!(c.text.contains(" and with root= as the device number the source's map has (Linux's root=/dev/vda2 as 0xfe02);"), "{}", c.text);
    let c = lilo_root_copy(&lilo_dump("boot=/dev/vda\nroot=/dev/vda2\nimage=/boot/vmlinuz\n  label=Linux\n  append=\"root=/dev/vda2\"\n"), &|_| None, &number, None).unwrap().unwrap();
    assert_eq!(
        lilo_get(&crate::boot::LiloConf::parse(&c.text).global, "root"),
        Some("0xfe02"),
        "{}",
        c.text
    );
    assert!(
        c.added.is_empty() && c.renamed.is_empty() && c.numbered == ["root=/dev/vda2 as 0xfe02"],
        "{c:?}"
    );
    let c = lilo_root_copy(&lit("ro quiet"), &rescue, &number, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        lilo_get(&crate::boot::LiloConf::parse(&c.text).sections[0].2, "root"),
        Some("0xfe02"),
        "{}",
        c.text
    );
    // Another device, with no number: renamed as before.
    let c = lilo_root_copy(
        &lilo_dump("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda5\n  label=Linux\n"),
        &rescue,
        &number,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(
        c.numbered.is_empty()
            && c.renamed
                .contains(&"Linux's root=/dev/vda5 as /dev/vdb5".to_string()),
        "{c:?}"
    );
}

/// `lilo_root_copy` with STOCK, the image the source booted with lilo's
/// line from a stock lilo.conf (`lilo_stock_image`): no root= by name is
/// added to its append= when its root= has the source's number, so the
/// map gets the source's line; every other image, and STOCK with no
/// number, gets root= by name as before.
#[test]
fn lilo_root_copy_stock_image() {
    use crate::boot::lilo_get;
    let number = |p: &str| (p == "/dev/vda2").then(|| "0xfd02".to_string());
    let conf = "boot=/dev/vda\nappend=\" console=ttyS0\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\nimage=/boot/vmlinuz-old\n  root=/dev/vda2\n  label=Old\n  read-only\n";
    let lilo = lilo_dump(conf);
    let img = |n: &str| lilo.at(&["images", n]).unwrap();
    let c = lilo_root_copy(&lilo, &|_| None, &number, Some(img("0")))
        .unwrap()
        .unwrap();
    let p = crate::boot::LiloConf::parse(&c.text);
    // Linux: the source's number, and the global append= it inherits.
    assert_eq!(
        lilo_get(&p.sections[0].2, "root"),
        Some("0xfd02"),
        "{}",
        c.text
    );
    assert_eq!(lilo_get(&p.sections[0].2, "append"), None, "{}", c.text);
    assert_eq!(
        lilo_get(&p.global, "append"),
        Some(" console=ttyS0"),
        "{}",
        c.text
    );
    // Old, not the booted image: root= by name as before.
    assert_eq!(
        lilo_get(&p.sections[1].2, "append"),
        Some(" console=ttyS0 root=/dev/vda2"),
        "{}",
        c.text
    );
    assert_eq!(c.added, ["Old: root=/dev/vda2"]);
    assert_eq!(c.unnamed, ["Linux: root=/dev/vda2"]);
    assert_eq!(
        c.numbered,
        [
            "Linux's root=/dev/vda2 as 0xfd02",
            "Old's root=/dev/vda2 as 0xfd02"
        ]
    );
    assert!(c.text.contains(" and with no root= by name added to append= where the source's command line has none (Linux: root=/dev/vda2);"), "{}", c.text);
    // With no number for its root=, lilo would write the rescue's: root=
    // by name, as before.
    let c = lilo_root_copy(&lilo, &|_| None, &|_| None, Some(img("0")))
        .unwrap()
        .unwrap();
    assert!(
        c.unnamed.is_empty() && c.added == ["Linux: root=/dev/vda2", "Old: root=/dev/vda2"],
        "{c:?}"
    );
    // A root= already in its append=: nothing added, nothing to say.
    let lilo = lilo_dump(
        "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  append=\"root=/dev/vda2\"\n",
    );
    let c = lilo_root_copy(&lilo, &|_| None, &number, lilo.at(&["images", "0"]))
        .unwrap()
        .unwrap();
    assert!(
        c.added.is_empty()
            && c.unnamed.is_empty()
            && c.numbered == ["Linux's root=/dev/vda2 as 0xfd02"],
        "{c:?}"
    );
}

/// `lilo_hex_is`: lilo's root=HEX against the dump's major:minor, the
/// minor exactly, the major exactly or both dynamic (virtio_blk's 254
/// where Slackware's installer ran lilo, 253 under the huge kernel) when
/// no other device of the dump is HEX's own; never in major 259.
#[test]
fn lilo_hex_is_the_devices_number() {
    let none: &[(u64, u64)] = &[];
    for (h, d, want) in [
        ("fd02", (253, 2), true),
        ("fe02", (253, 2), true),
        ("FD02", (253, 2), true),
        ("802", (8, 2), true),
        ("fd12", (253, 18), true),
        ("11032c", (259, 300), false),
        ("10302", (259, 2), false),
        ("fd02", (259, 2), false),
        ("10302", (253, 2), false),
        ("fd02", (253, 3), false),
        ("fe01", (253, 2), false),
        ("fd02", (8, 2), false),
        ("802", (253, 2), false),
        ("fd12", (253, 2), false),
        ("/dev/vda2", (253, 2), false),
        ("", (253, 2), false),
    ] {
        assert_eq!(lilo_hex_is(h, d, none), want, "{h} {d:?}");
    }
    // The dump's devices: the root's own, and another's.
    let vda = [(253, 0), (253, 1), (253, 2)];
    assert!(lilo_hex_is("fd02", (253, 2), &vda));
    assert!(lilo_hex_is("fe02", (253, 2), &vda));
    // fe02 is a device of the dump too (another dynamic-major driver's):
    // it may be that one.
    assert!(!lilo_hex_is(
        "fe02",
        (253, 2),
        &[(253, 2), (254, 0), (254, 2)]
    ));
    assert!(lilo_hex_is("fd02", (253, 2), &[(253, 2), (254, 2)]));
}
