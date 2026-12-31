//! Tests of commands/lilo.rs: the copy of lilo.conf that the boot stage has
//! lilo run on.

use super::{at_mut, boot_text, built_from, built_on, corpus, disk_mut, json, set};
use crate::boot::{Evidence, LiloConf, LiloItem, detect_loader, lilo_get};
use crate::json::{Obj, Value};
use crate::load::commands::lilo::{LiloCopy, lilo_hex_is, lilo_root_copy};

/// The copy that lilo runs on is written, and removed, at
/// `{t}{conf}.bko-holt` from outside the chroot, while the host's /run and
/// /dev are bound in: any boot.lilo.conf but /etc/lilo.conf (relative, with a
/// `..`, or in /run) is a plan problem, and no LILO step is built (ext-audit
/// 001).
#[test]
fn a_lilo_conf_outside_the_target_is_a_problem() {
    // autorewritten
    let mut v = corpus("slackware15");
    let good = built_from(&v, &[]);
    assert_has!(boot_text(&good), " lilo ");
    assert_lacks!(good.problems, "boot.lilo.conf");
    for conf in [
        "/etc/../../../root/x",
        "etc/lilo.conf",
        "../x",
        "/run/a/b",
        "/dev/lilo-x",
        "/etc/lilo.conf/",
    ] {
        set(&mut v, "boot.lilo.conf", conf);
        let b = built_from(&v, &[]);
        let problem = format!(
            "LILO: the dump's boot.lilo.conf {conf:?} isn't /etc/lilo.conf, the only one bko-holt dump keeps, so bko-holt won't write a copy of it in the restored system"
        );
        assert_one_is!(b.problems, problem);
        let boot = boot_text(&b);
        assert_lacks!(boot, " lilo ", "{conf}");
        assert_lacks!(boot, conf);
    }
}

// `lilo_root_copy`: root= by name in the kernel's command line, and the
// devices that lilo opens by the rescue's names.

/// boot.lilo as the dump keeps the lilo.conf TEXT (`lilo_conf_json`).
fn lilo_dump(text: &str) -> Value {
    // autorewritten
    let conf = LiloConf::parse(text);
    let options = |items: &[LiloItem]| -> Vec<String> {
        let words = items.iter().map(|(key, value)| match value {
            Some(value) => format!("{key}={value}"),
            None => key.clone(),
        });
        words.collect()
    };
    let sections = conf.sections.iter().map(|(kind, path, items)| {
        Obj::new()
            .set("kind", kind.as_str())
            .set("path", path.as_str())
            .set("options", options(items))
            .build()
    });
    Obj::new()
        .set("conf", "/etc/lilo.conf")
        .set("options", options(&conf.global))
        .set("images", sections.collect::<Vec<Value>>())
        .build()
}

/// What the rescue calls the source's device P, if it calls it otherwise.
fn vdb_for_vda(p: &str) -> Option<String> {
    let rest = p.strip_prefix("/dev/vda")?;
    Some(format!("/dev/vdb{rest}"))
}

fn as_the_source(_: &str) -> Option<String> {
    None
}

/// The source's number of a root= (`lilo_root_number`).
fn vda2_is_fe02(p: &str) -> Option<String> {
    (p == "/dev/vda2").then(|| "0xfe02".to_string())
}

fn no_number(_: &str) -> Option<String> {
    None
}

/// The rescue's names and the source's numbers of the devices.
type Names = fn(&str) -> Option<String>;

/// The copy of the lilo.conf TEXT; None where lilo can run on the file
/// itself.
fn copy_of(text: &str, rescue: Names, number: Names) -> Result<Option<LiloCopy>, String> {
    lilo_root_copy(&lilo_dump(text), &rescue, &number, None)
}

/// A copy, and it parsed as the dump parses lilo.conf.
struct Copied {
    copy: LiloCopy,
    conf: LiloConf,
}

impl Copied {
    #[track_caller]
    fn of(text: &str, rescue: Names, number: Names) -> Self {
        Self::new(copy_of(text, rescue, number).unwrap().expect(text))
    }

    fn new(copy: LiloCopy) -> Self {
        let conf = LiloConf::parse(&copy.text);
        Self { copy, conf }
    }

    fn global(&self, key: &str) -> Option<&str> {
        lilo_get(&self.conf.global, key)
    }

    /// The value of KEY in the section I.
    fn section(&self, i: usize, key: &str) -> Option<&str> {
        lilo_get(&self.conf.sections[i].2, key)
    }
}

/// At the end of the image's append=: its own copy of the global one, which
/// stays as it was; every other item is kept.
#[test]
fn root_by_name_is_added_to_the_append_that_an_image_inherits() {
    // autorewritten
    let conf = r#"append=" vt.default_utf8=0"
boot = /dev/vda
prompt
timeout = 50
change-rules
  reset
vga = normal
image = /boot/vmlinuz
  root = /dev/vda2
  label = Linux
  read-only
image = /boot/vmlinuz-old
  root = UUID=1234
  label = Old
other = /dev/vda3
  label = Other
"#;
    let c = Copied::of(conf, as_the_source, no_number);
    assert_eq!(c.conf.global, LiloConf::parse(conf).global);
    assert_eq!(c.global("append"), Some(" vt.default_utf8=0"));
    let append = Some(" vt.default_utf8=0 root=/dev/vda2");
    assert_eq!(c.section(0, "append"), append);
    assert_eq!(c.section(0, "root"), Some("/dev/vda2"));
    let read_only = ("read-only".to_string(), None);
    assert!(c.conf.sections[0].2.contains(&read_only));
    // root=UUID= goes through as text.
    assert_eq!(c.section(1, "append"), None);
    let (kind, path, _) = &c.conf.sections[2];
    assert_eq!((&**kind, &**path), ("other", "/dev/vda3"));
    assert_eq!(c.conf.sections.len(), 3);
}

#[test]
fn root_by_name_is_added_to_an_images_own_append() {
    // autorewritten
    let conf = r#"boot=/dev/vda
append="quiet"
image=/boot/vmlinuz
  root=/dev/vda2
  append="vga=normal ro"
"#;
    let c = Copied::of(conf, as_the_source, no_number);
    assert_eq!(c.global("append"), Some("quiet"));
    let append = "vga=normal ro root=/dev/vda2";
    assert_eq!(c.section(0, "append"), Some(append));
    let items = c.conf.sections[0].2.iter();
    assert_eq!(items.filter(|(key, _)| key == "append").count(), 1);
}

/// The root= is the global one.
#[test]
fn root_by_name_makes_an_append_where_there_is_none() {
    let conf = "boot=/dev/vda\nroot=/dev/vda2\nimage=/boot/vmlinuz\n  label=Linux\n";
    let c = Copied::of(conf, as_the_source, no_number);
    assert_eq!(c.section(0, "append"), Some("root=/dev/vda2"));
    assert_eq!(c.global("append"), None);
    let head = "# bko-holt load: /etc/lilo.conf with root= by name added to append= (Linux: root=/dev/vda2)";
    assert!(c.copy.text.starts_with(head), "{}", c.copy.text);
}

/// The kernel has /dev/md/N as /dev/mdN.
#[test]
fn a_raid_root_is_named_as_the_kernel_names_it() {
    let conf = "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/md/0\n  label=Linux\n";
    let c = Copied::of(conf, as_the_source, no_number);
    assert_eq!(c.section(0, "append"), Some("root=/dev/md0"));
}

/// Nor a copy made: a root= that goes through as text, none, literal=, or one
/// already in append= or addappend=.
#[test]
fn no_root_by_name_is_added_where_none_is_needed() {
    // autorewritten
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
        assert_eq!(copy_of(conf, as_the_source, no_number), Ok(None), "{conf}");
    }
}

#[track_caller]
fn assert_refused(copy: Result<Option<LiloCopy>, String>, start: &str) {
    let why = copy.unwrap_err();
    assert!(why.starts_with(start), "{why}");
}

/// Lilo refuses a kernel command line over 511 characters.
#[test]
fn a_command_line_too_long_for_lilo_is_refused() {
    // autorewritten
    let with_append = |label: &str, n: usize| {
        let append = "x".repeat(n);
        let conf = format!(
            "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n{label}  read-only\n  append=\"{append}\"\n"
        );
        copy_of(&conf, as_the_source, no_number)
    };
    assert_refused(
        with_append("  label=Linux\n", 490),
        "/etc/lilo.conf's image Linux would have a kernel command line of up to 522 characters with root=/dev/vda2 added to its append=, over lilo's 511",
    );
    // Just under: ro (3) root=ffffffff (14) the append, less its space.
    let fits = 511 - 3 - 14 - " root=/dev/vda2".len();
    assert!(with_append("", fits).unwrap().is_some());
    assert!(with_append("", fits + 1).is_err());
}

/// What the copy couldn't say as lilo reads it, one made for the rescue's names
/// alone too.
#[test]
fn an_item_that_a_copy_cant_say_is_refused() {
    // autorewritten
    let password = "boot=/dev/vda\npassword=\"\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n";
    let copy = copy_of(password, as_the_source, no_number);
    assert_refused(copy, "/etc/lilo.conf has password=\"\"");
    for (root, rescue) in [
        ("/dev/vda2", as_the_source as Names),
        ("UUID=1234", vdb_for_vda),
    ] {
        let conf = format!("boot=/dev/vda\nmessage=$HOME/m\nimage=/boot/vmlinuz\n  root={root}\n");
        assert_refused(
            copy_of(&conf, rescue, no_number),
            "/etc/lilo.conf's message=$HOME/m has a quote, backslash or $",
        );
    }
}

#[test]
fn a_dump_without_lilo_confs_items_is_refused() {
    let bare = Obj::new().set("conf", "/etc/lilo.conf").build();
    assert_refused(
        lilo_root_copy(&bare, &as_the_source, &no_number, None),
        "the dump's boot.lilo doesn't keep /etc/lilo.conf's items",
    );
}

/// Where the rescue names the target otherwise, boot=, disk= and root= are the
/// rescue's names; the root= by name stays the source's.
#[test]
fn a_copy_has_the_rescues_names() {
    // autorewritten
    let conf = "boot=/dev/vda\ndisk=/dev/vda\n  bios=0x80\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\n";
    let c = Copied::of(conf, vdb_for_vda, no_number);
    assert_eq!(c.global("boot"), Some("/dev/vdb"));
    assert_eq!(c.global("disk"), Some("/dev/vdb"));
    assert_eq!(c.section(0, "root"), Some("/dev/vdb2"));
    assert_eq!(c.section(0, "append"), Some("root=/dev/vda2"));
    assert_eq!(c.copy.added, ["Linux: root=/dev/vda2"]);
    assert_eq!(
        c.copy.renamed,
        [
            "Linux's root=/dev/vda2 as /dev/vdb2",
            "boot=/dev/vda as /dev/vdb",
            "disk=/dev/vda as /dev/vdb",
        ]
    );
    let head = "# bko-holt load: /etc/lilo.conf with root= by name added to append= (Linux: root=/dev/vda2) and with the devices lilo opens named as the rescue names the target's (Linux's root=/dev/vda2 as /dev/vdb2, boot=/dev/vda as /dev/vdb, disk=/dev/vda as /dev/vdb);";
    assert!(c.copy.text.starts_with(head), "{}", c.copy.text);
}

/// root=UUID= needs no root= by name, but boot= is still the rescue's.
#[test]
fn a_copy_is_made_for_the_names_alone() {
    let conf = "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=\"UUID=1234\"\n  label=Linux\n";
    let c = Copied::of(conf, vdb_for_vda, no_number);
    assert_empty!(c.copy.added);
    assert_eq!(c.copy.renamed, ["boot=/dev/vda as /dev/vdb"]);
    assert_eq!(c.section(0, "root"), Some("UUID=1234"));

    assert_eq!(copy_of(conf, as_the_source, no_number), Ok(None));
}

/// The root= of an image whose append= has root= already, the global root= an
/// image inherits, an other= section's device and its table=,
/// raid-extra-boot='s disks.
#[test]
fn every_device_that_lilo_opens_is_renamed() {
    // autorewritten
    let conf = r#"boot=/dev/vda
root=/dev/vda2
raid-extra-boot=/dev/vda,/dev/sdc
image=/boot/vmlinuz
  label=Linux
  append="root=/dev/vda5 ro"
  root=/dev/vda5
image=/boot/vmlinuz-old
  label=Old
  addappend="root=/dev/vda2"
other=/dev/vda1
  label=Windows
  table=/dev/vda
"#;
    let c = Copied::of(conf, vdb_for_vda, no_number);
    assert_empty!(c.copy.added);
    assert_eq!(
        c.copy.renamed,
        [
            "Linux's root=/dev/vda5 as /dev/vdb5",
            "Windows's other=/dev/vda1 as /dev/vdb1",
            "Windows's table=/dev/vda as /dev/vdb",
            "boot=/dev/vda as /dev/vdb",
            "root=/dev/vda2 as /dev/vdb2",
            "raid-extra-boot=/dev/vda,/dev/sdc as /dev/vdb,/dev/sdc",
        ]
    );
    assert_eq!(c.global("boot"), Some("/dev/vdb"));
    assert_eq!(c.global("root"), Some("/dev/vdb2"));
    assert_eq!(c.global("raid-extra-boot"), Some("/dev/vdb,/dev/sdc"));
    assert_eq!(c.section(0, "root"), Some("/dev/vdb5"));
    assert_eq!(c.section(0, "append"), Some("root=/dev/vda5 ro"));
    assert_eq!(c.section(1, "addappend"), Some("root=/dev/vda2"));
    let (kind, path, _) = &c.conf.sections[2];
    assert_eq!((&**kind, &**path), ("other", "/dev/vdb1"));
    assert_eq!(c.section(2, "table"), Some("/dev/vdb"));
}

/// An image's literal= with no root= in it: its kernel takes lilo's number for
/// root=, which a renamed root= would make the rescue's, so it is refused,
/// unless root= has the source's number.  With root= in it, the number doesn't
/// matter.
#[test]
fn a_literal_command_line_without_root_needs_the_sources_number() {
    // autorewritten
    let with_literal = |literal: &str| {
        format!(
            "boot=/dev/vda\nimage=/boot/vmlinuz\n  label=Linux\n  root=/dev/vda2\n  literal=\"{literal}\"\n"
        )
    };
    let rootless = with_literal("ro quiet");
    assert_refused(
        copy_of(&rootless, vdb_for_vda, no_number),
        "/etc/lilo.conf's image Linux has literal= with no root= in it, so its kernel finds / by the device number lilo writes for root=/dev/vda2",
    );
    assert_eq!(copy_of(&rootless, as_the_source, no_number), Ok(None));
    let c = Copied::of(&rootless, vdb_for_vda, vda2_is_fe02);
    assert_eq!(c.section(0, "root"), Some("0xfe02"));

    let c = Copied::of(&with_literal("root=/dev/vda2 ro"), vdb_for_vda, no_number);
    assert_eq!(
        c.copy.renamed,
        [
            "Linux's root=/dev/vda2 as /dev/vdb2",
            "boot=/dev/vda as /dev/vdb",
        ]
    );
}

/// Global or an image's; the root= by name in append= is still the source's
/// name, and boot= the rescue's.
#[test]
fn a_root_of_known_number_is_that_number() {
    // autorewritten
    let conf = "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\n";
    let c = Copied::of(conf, vdb_for_vda, vda2_is_fe02);
    assert_eq!(c.section(0, "root"), Some("0xfe02"));
    assert_eq!(c.section(0, "append"), Some("root=/dev/vda2"));
    assert_eq!(c.copy.renamed, ["boot=/dev/vda as /dev/vdb"]);
    assert_eq!(c.copy.numbered, ["Linux's root=/dev/vda2 as 0xfe02"]);
    let says = " and with root= as the device number the source's map has (Linux's root=/dev/vda2 as 0xfe02);";
    assert_has!(c.copy.text, says);

    let global = "boot=/dev/vda\nroot=/dev/vda2\nimage=/boot/vmlinuz\n  label=Linux\n  append=\"root=/dev/vda2\"\n";
    let c = Copied::of(global, as_the_source, vda2_is_fe02);
    assert_eq!(c.global("root"), Some("0xfe02"));
    assert_empty!(c.copy.added);
    assert_empty!(c.copy.renamed);
    assert_eq!(c.copy.numbered, ["root=/dev/vda2 as 0xfe02"]);

    // Another device, with no number.
    let vda5 = "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda5\n  label=Linux\n";
    let c = Copied::of(vda5, vdb_for_vda, vda2_is_fe02);
    assert_empty!(c.copy.numbered);
    assert_has!(c.copy.renamed, "Linux's root=/dev/vda5 as /dev/vdb5");
}

// With the image that the source booted with lilo's line from a stock
// lilo.conf (`lilo_stock_image`): the map gets the source's line.

/// The copy of TEXT, its first image being that one.
#[track_caller]
fn stock_copy(text: &str, number: Names) -> Copied {
    let lilo = lilo_dump(text);
    let stock = lilo.at(&["images", "0"]);
    let copy = lilo_root_copy(&lilo, &as_the_source, &number, stock);
    Copied::new(copy.unwrap().expect(text))
}

const STOCK: &str = r#"boot=/dev/vda
append=" console=ttyS0"
image=/boot/vmlinuz
  root=/dev/vda2
  label=Linux
  read-only
image=/boot/vmlinuz-old
  root=/dev/vda2
  label=Old
  read-only
"#;

/// Its root= has the source's number.  Every other image gets root= by name.
#[test]
fn a_stock_image_gets_no_root_by_name() {
    // autorewritten
    let c = stock_copy(STOCK, vda2_is_fe02);
    assert_eq!(c.section(0, "root"), Some("0xfe02"));
    assert_eq!(c.section(0, "append"), None);
    assert_eq!(c.global("append"), Some(" console=ttyS0"));
    let append = Some(" console=ttyS0 root=/dev/vda2");
    assert_eq!(c.section(1, "append"), append);
    assert_eq!(c.copy.added, ["Old: root=/dev/vda2"]);
    assert_eq!(c.copy.unnamed, ["Linux: root=/dev/vda2"]);
    assert_eq!(
        c.copy.numbered,
        [
            "Linux's root=/dev/vda2 as 0xfe02",
            "Old's root=/dev/vda2 as 0xfe02",
        ]
    );
    let says = " and with no root= by name added to append= where the source's command line has none (Linux: root=/dev/vda2);";
    assert_has!(c.copy.text, says);
}

/// With no number, lilo would write the rescue's.
#[test]
fn a_stock_image_with_no_number_gets_root_by_name() {
    let c = stock_copy(STOCK, no_number);
    assert_empty!(c.copy.unnamed);
    let both = ["Linux: root=/dev/vda2", "Old: root=/dev/vda2"];
    assert_eq!(c.copy.added, both);
}

/// Nothing added, nothing to say.
#[test]
fn a_stock_image_with_root_in_its_append_keeps_it() {
    let conf = "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  append=\"root=/dev/vda2\"\n";
    let c = stock_copy(conf, vda2_is_fe02);
    assert_empty!(c.copy.added);
    assert_empty!(c.copy.unnamed);
    assert_eq!(c.copy.numbered, ["Linux's root=/dev/vda2 as 0xfe02"]);
}

/// Lilo's root=HEX against the dump's major:minor: the minor exactly, the
/// major exactly or both dynamic (`virtio_blk`'s 254 where Slackware's installer
/// ran lilo, 253 under the huge kernel); never in major 259.
#[test]
fn lilo_hex_is_the_devices_number() {
    // autorewritten
    for (hex, device, is) in [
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
        assert_eq!(lilo_hex_is(hex, device, &[]), is, "{hex} {device:?}");
    }
}

/// Another dynamic-major driver's: it may be that one.
#[test]
fn lilo_hex_that_is_another_device_of_the_dump_is_not_the_roots() {
    let own_disks = [(253, 0), (253, 1), (253, 2)];
    assert!(lilo_hex_is("fd02", (253, 2), &own_disks));
    assert!(lilo_hex_is("fe02", (253, 2), &own_disks));
    let with_254 = [(253, 2), (254, 0), (254, 2)];
    assert!(!lilo_hex_is("fe02", (253, 2), &with_254));
    assert!(lilo_hex_is("fd02", (253, 2), &with_254));
}

/// lilo is run for the MBR of one of the layout's disks only.
#[test]
fn a_lilo_that_isnt_in_a_disks_mbr_is_refused() {
    // autorewritten
    for (boot, refused) in [
        (
            Value::from("/dev/vda1"),
            "LILO: /etc/lilo.conf has boot=/dev/vda1, partition vda1: LILO in a partition's boot sector (with another loader in the MBR) isn't supported in this release, only boot= a whole disk",
        ),
        (
            Value::from("/dev/vdx"),
            "LILO: /etc/lilo.conf has boot=/dev/vdx, which isn't one of the layout's disks",
        ),
        (
            Value::Null,
            "LILO: /etc/lilo.conf has no boot=, so lilo would write to the root partition's boot sector; bko-holt load supports LILO in a disk's MBR only (boot=/dev/DISK)",
        ),
    ] {
        let mut v = corpus("slackware15");
        set(&mut v, "boot.lilo.boot", boot);
        assert_one_is!(built_from(&v, &[]).problems, refused);
    }
}

/// The slackware15 dump with a second disk, vdb, whose MBR holds KIND.
fn slackware_and_a_disk_with(kind: &str) -> Value {
    let mut v = corpus("slackware15");
    let vdb = disk_mut(&mut v, "vda")
        .compact()
        .replace("vda", "vdb")
        .replace("bc000000-", "bd000000-")
        .replace("bc000001", "bd000001")
        .replace("\"253:", "\"254:");
    let mut vdb = json(&vdb);
    set(&mut vdb, "boot_code.kind", kind);
    let disks = at_mut(&mut v, "storage.disks").as_array_mut().unwrap();
    disks.push(vdb);
    v
}

/// The loader that the dump finds from the MBRs of V, with / on vda.
fn found_loader(v: &Value) -> Value {
    let code = |d: &Value| {
        let kind = d.str_at(&["boot_code", "kind"])?;
        Some((d.get_str("name")?.to_string(), kind.to_string()))
    };
    detect_loader(&Evidence {
        uefi: false,
        current_file: None,
        loader_info: None,
        shim_variables: false,
        mbr_codes: v
            .arr_at(&["storage", "disks"])
            .iter()
            .filter_map(code)
            .collect(),
        boot_disks: vec!["vda".into()],
        packages: &[],
        esp_files: vec![],
        fallback_copy_of: None,
        zbm_images: vec![],
        offline: false,
    })
}

/// Slackware on vda by LILO, with another loader in a second disk's MBR: lilo
/// runs, GRUB doesn't, and the second disk is told of.
#[test]
fn lilo_runs_with_another_loader_on_a_second_disk() {
    for (kind, name) in [
        ("grub2", "GRUB 2"),
        ("grub-legacy", "GRUB Legacy"),
        ("lilo", "LILO"),
    ] {
        let mut v = slackware_and_a_disk_with(kind);
        let loader = found_loader(&v);
        assert_eq!(loader.get_str("name"), Some("lilo"), "{kind}");
        set(&mut v, "boot.loader", loader);
        let b = built_on(&v, &[("vda", "vdc"), ("vdb", "vdd")], &[]);
        assert_empty!(b.problems, "{kind}");
        assert_has!(boot_text(&b), " lilo ", "{kind}");
        assert_lacks!(boot_text(&b), "grub-install", "{kind}");
        let told: Vec<&String> = b
            .notes
            .iter()
            .filter(|n| n.contains("'s MBR held"))
            .collect();
        let want = format!(
            "WARNING: vdb's MBR held {name}'s boot code on the source, but this restore installs LILO elsewhere and writes no boot code to /dev/vdd's MBR, so /dev/vdd won't start by BIOS; if this system, or another one on vdb, starts from there, install {name} on /dev/vdd by hand after the restore"
        );
        assert_eq!(told, [&want], "{kind}");
    }
}

/// A dump whose loader is GRUB for the second disk's MBR, as an older
/// bko-holt made it: LILO's disk is told of.
#[test]
fn a_lilo_disk_that_gets_no_boot_code_is_told_of() {
    let mut v = slackware_and_a_disk_with("grub2");
    set(&mut v, "boot.loader.name", "grub");
    let onto = [("vda", "vdc"), ("vdb", "vdd")];
    let b = built_on(&v, &onto, &[]);
    assert_has!(boot_text(&b), "grub-install --target=i386-pc /dev/vdd");
    let told: Vec<&String> = b
        .notes
        .iter()
        .filter(|n| n.contains("'s MBR held"))
        .collect();
    let [told] = told[..] else {
        panic!("{told:#?}")
    };
    assert!(told.starts_with("WARNING: vda's MBR held LILO's boot code on the source, but this restore installs GRUB 2 elsewhere and writes no boot code to /dev/vdc's MBR,"), "{told}");
    // Not where each disk gets its loader's.
    let one = built_from(&corpus("slackware15"), &[]);
    assert_lacks!(one.notes.join("\n"), "'s MBR held");
}
