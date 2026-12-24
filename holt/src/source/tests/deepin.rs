//! An installed deepin 25 opened from the stick (`open`'s `deepin`,
//! docs/design/deepin.md): Roota told by its deployments, `/persistent`
//! mounted at once, the installed system's names and os-release read
//! through its layers, and those kept in the state file for the dump.

use super::super::state::{State, View, view_of};
use super::*;

const LUKS: &str = "1926f05f-34ad-427b-b78e-fbd1734eb93c";
const VG: &str = "vg1797195891";
const ID0: &str = "09d731ac2630ab9a03bc35dc245413e639c5b4db38e75457255ed8e732e5f53d.0";
const BASE: &str = "8ce136004ec55186c3da1bf2122cbdc81e97b91a28f663656604a59565338bcb.1";
const LAYER: &str = "a769c2cac15c142a";
const FSTAB: &str = "UUID=RA / ext4 rw,relatime,x-systemd.device-timeout=0 0 1\nUUID=DD /persistent ext4 rw,relatime,x-systemd.device-timeout=0 0 2\nUUID=B1 /boot ext4 rw,relatime 0 2\nUUID=E1 /boot/efi vfat rw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro,noauto,x-systemd.automount 0 2\nUUID=SW none swap defaults,pri=-2 0 0\n/persistent/home /home none defaults,bind 0 0\n/persistent/root /root none defaults,bind 0 0\n";

/// Roota as it is on disk: no os-release, an empty /usr, the deployment's
/// base under ostree.
fn roota() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = [
        ("etc/fstab", FSTAB),
        ("etc/lsb-release", ""),
        ("boot/.k", ""),
        ("persistent/.k", ""),
    ]
    .iter()
    .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
    .collect();
    let base = format!("ostree/deploy/deepin/deploy/{BASE}");
    v.push((
        format!("{base}/usr/lib/os-release"),
        "ID=deepin\nVERSION_ID=\"23\"\n".into(),
    ));
    v.push((format!("{base}/etc/hostname"), "old\n".into()));
    v.push((format!("{base}/opt/.k"), String::new()));
    v
}

/// `_dde_data`: the default deployment on the layer its first merge made,
/// crypttab in the checkout's etc, os-release in its usr.
fn dde_data() -> Vec<(String, String)> {
    let c = format!("ostree/data/{ID0}");
    let o = "overlay/data";
    let mut v = vec![
        (
            "ostree/data/status.list".to_string(),
            format!("{ID0}\nexpired:x\n"),
        ),
        (
            format!("{c}/config"),
            format!("upper={LAYER}\nlower=default\n"),
        ),
        (
            format!("{c}/checkout/usr/share/deepin-immutable-ctl/state/ostree-parent"),
            format!("{BASE}\n"),
        ),
        (
            format!("{c}/checkout/usr/lib/os-release"),
            "PRETTY_NAME=\"Deepin 25\"\nID=deepin\nVERSION_ID=\"25\"\n".into(),
        ),
        // The live /etc's own, the same as Roota's.
        (format!("{c}/checkout/etc/fstab"), FSTAB.to_string()),
        (
            format!("{c}/checkout/etc/crypttab"),
            format!(
                "luks_crypt0 UUID={LUKS}  none luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass\n"
            ),
        ),
        (format!("{o}/layer-{LAYER}/usr/.k"), String::new()),
        (format!("{o}/layer-{LAYER}/etc/.k"), String::new()),
        (format!("{o}/{ID0}/usr-upper/.k"), String::new()),
        ("var/log/.k".to_string(), String::new()),
        ("home/u/.k".to_string(), String::new()),
    ];
    v.push((format!("{o}/layer-{LAYER}/opt/.k"), String::new()));
    v
}

fn fake_content(f: Fake, dev: &str, files: &[(String, String)]) -> Fake {
    let v: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    f.content(dev, &v)
}

/// The encrypted install: LUKS2 on p3, the VG in it.
fn lsblk(map: Option<&str>, lvs: bool) -> String {
    let mut p3 = n("/dev/vda3", "part", "crypto_LUKS")
        .uuid(LUKS)
        .set("fsver", "2")
        .set("label", "System");
    if let Some(m) = map {
        let mut c = n(&format!("/dev/mapper/{m}"), "crypt", "LVM2_member").kname("dm-0");
        if lvs {
            for (i, (lv, ty, uuid)) in [
                ("SWAP", "swap", "SW"),
                ("Roota", "ext4", "RA"),
                ("_dde_data", "ext4", "DD"),
            ]
            .iter()
            .enumerate()
            {
                c = c.kid(
                    n(&format!("/dev/mapper/{VG}-{lv}"), "lvm", ty)
                        .kname(&format!("dm-{}", i + 1))
                        .uuid(uuid)
                        .set("maj:min", format!("253:{}", i + 1)),
                );
            }
        }
        p3 = p3.kid(c);
    }
    tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "vfat").uuid("E1"))
        .kid(n("/dev/vda2", "part", "ext4").uuid("B1"))
        .kid(p3)])
}

fn under(f: Fake, devs: &[&str]) -> Fake {
    devs.iter().fold(f, |f, d| {
        f.text(
            &["lsblk", "-J", "-s", "-p", "-o", "NAME,KNAME,TYPE", d],
            &tree(&[n(d, "part", "").kid(n("/dev/vda", "disk", ""))]),
        )
    })
}

fn encrypted(data: &[(String, String)]) -> Fake {
    let vda = lsblk_key(&["/dev/vda"]);
    let (root, dde) = (
        format!("/dev/mapper/{VG}-Roota"),
        format!("/dev/mapper/{VG}-_dde_data"),
    );
    let lv = |n: &str| {
        format!(
            r#"{{"vg_name":"{VG}","lv_name":"{n}","segtype":"linear","lv_attr":"-wi-------","lv_uuid":"{n}","pool_lv":"","thin_id":"","lv_size":"100","chunk_size":"0","lv_health_status":""}}"#
        )
    };
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&tree(&[stick(), n("/dev/vda", "disk", "")])))
        .exact(&vda, Out::text(&lsblk(None, false)))
        .text(
            &["cryptsetup", "luksDump", "--dump-json-metadata", "/dev/vda3"],
            r#"{"keyslots":{"0":{"type":"luks2"}},"tokens":{"0":{"type":"usec-full-crypt","keyslots":["0"]}},"segments":{}}"#,
        )
        .words(
            &["vgs", "--reportformat"],
            Out::text(&format!(
                r#"{{"report":[{{"vg":[{{"vg_name":"{VG}","vg_uuid":"AAAA-BBBB","vg_attr":"wz--n-"}}]}}]}}"#
            )),
        )
        .words(
            &["lvs", "--reportformat"],
            Out::text(&format!(
                r#"{{"report":[{{"lv":[{},{},{}]}}]}}"#,
                lv("SWAP"),
                lv("Roota"),
                lv("_dde_data")
            )),
        )
        .words(&["vgchange", "-ay"], Out::text(""))
        .words(
            &["cryptsetup", "open", "--readonly", "--key-file", "/run/k", "/dev/vda3"],
            Out::text(""),
        )
        .content("/dev/vda2", &[("grub/grub.cfg", ""), ("efi/.keep", "")])
        .content("/dev/vda1", &[("EFI/x", "")])
        .on(
            &["cryptsetup", "close"],
            vec![Effect::Answer(vda.clone(), Out::text(&lsblk(None, false)))],
        );
    f = fake_content(f, &root, &roota());
    f = fake_content(f, &dde, data);
    for name in [format!("luks-{LUKS}"), "luks_crypt0".to_string()] {
        f = f
            .on(
                &["cryptsetup", "open", &name],
                vec![Effect::Answer(
                    vda.clone(),
                    Out::text(&lsblk(Some(&name), false)),
                )],
            )
            .on(
                &["vgchange", "-ay", &format!("/dev/mapper/{name}$")],
                vec![
                    Effect::Answer(vda.clone(), Out::text(&lsblk(Some(&name), true))),
                    Effect::Node(root.clone()),
                    Effect::Node(dde.clone()),
                ],
            );
    }
    f = under(f, &["/dev/vda1", "/dev/vda2", &root, &dde]);
    clean_ext(f, &["/dev/vda2", &root, &dde])
}

/// The views the default deployment has: the layer of its merge over its
/// own uppers (no etc or opt one here), the checkout, the base.
fn want_view() -> Vec<View> {
    let c = format!("persistent/ostree/data/{ID0}/checkout");
    let b = format!("ostree/deploy/deepin/deploy/{BASE}");
    let o = "persistent/overlay/data";
    let v = |at: &str, dirs: &[String]| View {
        at: at.into(),
        dirs: dirs.to_vec(),
    };
    vec![
        v(
            "usr",
            &[
                format!("{o}/layer-{LAYER}/usr"),
                format!("{o}/{ID0}/usr-upper"),
                format!("{c}/usr"),
                format!("{b}/usr"),
            ],
        ),
        v(
            "etc",
            &[
                format!("{o}/layer-{LAYER}/etc"),
                format!("{c}/etc"),
                format!("{b}/etc"),
            ],
        ),
        v(
            "opt",
            &[format!("{o}/layer-{LAYER}/opt"), format!("{b}/opt")],
        ),
        v("var", &["persistent/var".into()]),
        v("home", &["persistent/home".into()]),
    ]
}

#[test]
fn deepin_opens_under_its_own_names_with_its_layers_recorded() {
    let f = encrypted(&dde_data());
    let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
    ok_or_show(c, &v, &f);
    // crypttab, which no raw /etc has, gave the mapping its name.
    let first = f.index(&format!("/dev/vda3 luks-{LUKS}"));
    assert!(first < f.index("/dev/vda3 luks_crypt0"));
    assert_eq!(
        v.str_at(&["root", "dev"]),
        Some(format!("/dev/mapper/{VG}-Roota").as_str())
    );
    // The checkout's os-release, not the base's under it.
    assert_eq!(v.str_at(&["root", "os", "id"]), Some("deepin"));
    assert_eq!(v.str_at(&["root", "os", "version_id"]), Some("25"));
    assert_eq!(v.str_at(&["root", "os", "pretty_name"]), Some("Deepin 25"));
    // The four filesystems, and nothing over the tree.
    assert_eq!(
        f.mounted(),
        [
            ALT.to_string(),
            format!("{ALT}/persistent"),
            format!("{ALT}/boot"),
            format!("{ALT}/boot/efi"),
        ]
    );
    let un: Vec<&str> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter_map(|u| u.get_str("kind"))
        .collect();
    assert_eq!(un, ["swap"]);
    let st = State::load(&f, STATE).unwrap().unwrap();
    assert_eq!(st.view, want_view());
    let (c, d) = super::super::close(&f, STATE);
    assert_eq!(c, 0, "{}", d.pretty());
    all_closed(&f, &["/dev/vda"]);
}

/// An unencrypted install: the partitions themselves; one whose deployment
/// isn't whole, and a fstab without /persistent, are refused and closed.
#[test]
fn deepin_unencrypted_and_broken() {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "vfat").uuid("E1"))
        .kid(n("/dev/vda2", "part", "ext4").uuid("B1"))
        .kid(n("/dev/vda3", "part", "swap").uuid("SW"))
        .kid(n("/dev/vda4", "part", "ext4").uuid("RA"))
        .kid(n("/dev/vda5", "part", "ext4").uuid("DD"))]);
    let plain = |root: &[(String, String)], data: &[(String, String)]| {
        let f = Fake::new()
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
            .content("/dev/vda2", &[("grub/grub.cfg", ""), ("efi/.keep", "")])
            .content("/dev/vda1", &[("EFI/x", "")]);
        let f = fake_content(f, "/dev/vda4", root);
        let f = fake_content(f, "/dev/vda5", data);
        let all = ["/dev/vda1", "/dev/vda2", "/dev/vda4", "/dev/vda5"];
        clean_ext(under(f, &all), &all[1..])
    };
    let f = plain(&roota(), &dde_data());
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda4"));
    assert_eq!(State::load(&f, STATE).unwrap().unwrap().view, want_view());
    assert_eq!(super::super::close(&f, STATE).0, 0);
    all_closed(&f, &["/dev/vda"]);

    let without = |mut v: Vec<(String, String)>, part: &str| {
        v.retain(|(p, _)| !p.contains(part));
        v
    };
    // Deployed and never started: its start makes the layer, so the view is
    // what is there, and it's said.
    let f = plain(&roota(), &without(dde_data(), &format!("layer-{LAYER}")));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    let gone = format!("/layer-{LAYER}/");
    let mut want = want_view();
    for w in &mut want {
        w.dirs.retain(|d| !d.contains(&gone));
    }
    assert_eq!(State::load(&f, STATE).unwrap().unwrap().view, want);
    assert!(
        v.pretty().contains("its first start makes it"),
        "{}",
        v.pretty()
    );
    assert_eq!(super::super::close(&f, STATE).0, 0);
    all_closed(&f, &["/dev/vda"]);

    for (root, data, want) in [
        (
            roota(),
            without(dde_data(), "status.list"),
            "names no deployment",
        ),
        (
            roota(),
            without(dde_data(), "/config"),
            "config can't be read",
        ),
    ] {
        let f = plain(&root, &data);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        assert_eq!(c, 1);
        let (code, text) = refusal(&v);
        assert!(code == "no_root" && text.contains(want), "{code}: {text}");
        all_closed(&f, &["/dev/vda"]);
    }
    // A slash at the mount point's end is nothing to mount, nor here.
    let mut root = roota();
    root[0].1 = FSTAB.replace("UUID=DD /persistent", "UUID=DD /persistent/");
    let f = plain(&root, &dde_data());
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(State::load(&f, STATE).unwrap().unwrap().view, want_view());

    let mut root = roota();
    root[0].1 = FSTAB.replace("UUID=DD /persistent", "UUID=DD /data");
    let f = plain(&root, &dde_data());
    let (code, text) = refusal(&open(&f, &opts(&["vda"], &[])).1);
    assert!(
        code == "no_root" && text.contains("has no /persistent"),
        "{code}: {text}"
    );
    // A file that is there and can't be read: Roota's fstab stops it either
    // way, a layer's crypttab unless --allow-uncovered.
    let layer = format!("persistent/ostree/data/{ID0}/checkout/etc/crypttab");
    for (rel, allow, want) in [
        ("etc/fstab", false, Some("/etc/fstab of the")),
        ("etc/fstab", true, Some("/etc/fstab of the")),
        (layer.as_str(), false, Some("/etc/crypttab of the")),
        (layer.as_str(), true, None),
    ] {
        let mut f = plain(&roota(), &dde_data());
        f.bad
            .insert(format!("{ALT}/{rel}"), "Input/output error".into());
        let mut o = opts(&["vda"], &[]);
        o.allow_uncovered = allow;
        let (c, v) = open(&f, &o);
        let Some(want) = want else {
            ok_or_show(c, &v, &f);
            assert!(v.pretty().contains("WARNING: /etc/crypttab of the"));
            continue;
        };
        let (code, text) = refusal(&v);
        assert!(
            code == "config_unreadable" && text.starts_with(want),
            "{code}: {text}"
        );
        all_closed(&f, &["/dev/vda"]);
    }
}

/// Every other system's state has no view, and one with a path that isn't
/// plain is none at all.
#[test]
fn views_are_checked_when_read() {
    let of = |t: &str| view_of(&crate::json::parse(t).unwrap());
    assert!(of("{}").is_empty());
    assert_eq!(
        of(r#"{"view": [{"at": "usr", "dirs": ["a/b", "c"]}]}"#),
        [View {
            at: "usr".into(),
            dirs: vec!["a/b".into(), "c".into()]
        }]
    );
    for bad in [
        r#"{"view": [{"at": "../usr", "dirs": ["a"]}]}"#,
        r#"{"view": [{"at": "usr", "dirs": []}]}"#,
        r#"{"view": [{"at": "usr", "dirs": ["/a"]}]}"#,
        r#"{"view": [{"at": "usr", "dirs": ["a,upperdir=b"]}]}"#,
        r#"{"view": [{"at": "usr", "dirs": ["a:b"]}]}"#,
        r#"{"view": [{"at": "usr", "dirs": ["a"]}, {"at": "etc", "dirs": ["a/../b"]}]}"#,
    ] {
        assert!(of(bad).is_empty(), "{bad}");
    }
}
