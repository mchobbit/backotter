//! Helpers for the tests (unit and integration): a temporary directory that
//! cleans itself up, and a builder for fake system trees (a root with its own
//! /sys, /proc, /dev, /etc and /run) that `Sys` reads instead of the host's.

// Test-only code, public for the integration tests (so not cfg(test)): a
// failure to set up a fixture should panic the test there and then.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test fixtures: a setup failure fails the test"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let base =
            std::env::var_os("BKO_HOLT_TEST_TMP").map_or_else(std::env::temp_dir, PathBuf::from);
        let p = base.join(format!("bko-holt-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("create temp dir");
        // 0755 whatever the umask: under a group-writable root a tree's
        // LUKS2 header directory would be refused (luksheader's
        // StrictModes check stops at the Sys root, the tree's).
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))
            .expect("chmod temp dir");
        Self(p)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Makes P, a script a test has written, a program to run: mode 0755, and a
/// new file at P that a child process wrote.  A test that writes a script
/// itself has it open for writing for a moment; another test's thread that
/// forks in that moment gives its child the descriptor until the child's
/// exec, and running the script meanwhile fails with ETXTBSY ("Text file
/// busy"; exit status 126 from sh).  No process but the child ever has the
/// new file open for writing.  Call it after every write of a script that is
/// executed, a second one's too; a script read by sh (`sh P`) needs none.
pub fn executable(p: impl AsRef<Path>) {
    let st = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            "cp \"$1\" \"$1.new\" && chmod 755 \"$1.new\" && mv -f \"$1.new\" \"$1\"",
            "sh",
        ])
        .arg(p.as_ref())
        .status()
        .unwrap();
    assert!(st.success(), "{}: {st}", p.as_ref().display());
}

/// Writes `data` to `p`, leaving its all-zero 4 KiB blocks as holes.  The
/// scenario disk images are mostly zeros (tens of MiB each, and each
/// partition's slice again under /dev): written whole they filled the tmpfs
/// the tests run in by gigabytes.  Reads see the same bytes.
fn write_sparse(p: &Path, data: &[u8]) {
    use std::os::unix::fs::FileExt;
    const BLOCK: usize = 4096;
    if data.len() < 16 * BLOCK {
        std::fs::write(p, data).unwrap();
        return;
    }
    let f = std::fs::File::create(p).unwrap();
    let mut i = 0;
    while i < data.len() {
        let end = (i + BLOCK).min(data.len());
        if data[i..end].iter().all(|&b| b == 0) {
            i = end;
            continue;
        }
        // A run of blocks that hold data, written at once.
        let mut j = end;
        while j < data.len() {
            let e = (j + BLOCK).min(data.len());
            if data[j..e].iter().all(|&b| b == 0) {
                break;
            }
            j = e;
        }
        f.write_all_at(&data[i..j], i as u64).unwrap();
        i = j;
    }
    f.set_len(data.len() as u64).unwrap();
}

/// A loop device of an image file, its partitions' nodes made, for the
/// root-only tests; detached when dropped.
pub struct Loop(pub String);

impl Loop {
    pub fn new(img: &Path) -> Self {
        let o = std::process::Command::new("losetup")
            .args(["-f", "--show", "-P"])
            .arg(img)
            .output()
            .expect("run losetup");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let l = Self(String::from_utf8(o.stdout).unwrap().trim().to_string());
        let _ = std::process::Command::new("udevadm").arg("settle").status();
        l
    }
}

impl Drop for Loop {
    fn drop(&mut self) {
        let _ = std::process::Command::new("losetup")
            .args(["-d", &self.0])
            .status();
    }
}

/// A fake root directory.  Paths are given absolute ("/sys/block/sda/size")
/// and land under the tree's own directory.
pub struct Tree {
    dir: TempDir,
    root: PathBuf,
    hidden: bool,
}

impl Tree {
    pub fn new(tag: &str) -> Self {
        let dir = TempDir::new(tag);
        let root = dir.path().to_path_buf();
        Self {
            dir,
            root,
            hidden: false,
        }
    }
    /// A tree no other walker of the temporary directory comes into: its
    /// root is DIR/t, and DIR is 0300 (passed through, not listed) until the
    /// tree is dropped.  For a test of directory atimes: a `du` or `find`
    /// over the temporary directory (HoltTest2's gate:holt samples its RAM
    /// directory with du -sk every 0.2 s) reads every directory it comes to,
    /// and the read moves its atime (relatime: an atime older than the
    /// ctime).  Not from root, which lists DIR all the same.
    pub fn hidden(tag: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new(tag);
        let root = dir.path().join("t");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o300)).unwrap();
        Self {
            dir,
            root,
            hidden: true,
        }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn p(&self, abs: &str) -> PathBuf {
        self.root.join(abs.trim_start_matches('/'))
    }
    pub fn file(&self, abs: &str, content: impl AsRef<[u8]>) -> &Self {
        let p = self.p(abs);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        write_sparse(&p, content.as_ref());
        self
    }
    pub fn dir(&self, abs: &str) -> &Self {
        std::fs::create_dir_all(self.p(abs)).unwrap();
        self
    }
    /// This test's binary at its own path: load runs itself (a hidden
    /// helper such as the boot stage's `log-copy`) as
    /// `std::env::current_exe()`, which a rescue system has installed.  With
    /// it the tools load's scripts run, those the test hasn't put in
    /// /usr/sbin already.
    pub fn bko_holt(&self) -> &Self {
        for p in crate::load::shtools::TOOLS {
            if p.starts_with('/') {
                self.file(p, "");
            } else if !self.p(&format!("/usr/sbin/{p}")).exists() {
                self.file(&format!("/usr/bin/{p}"), "");
            }
        }
        let exe = std::env::current_exe().unwrap();
        self.file(&exe.to_string_lossy(), "")
    }
    pub fn symlink(&self, abs: &str, target: &str) -> &Self {
        let p = self.p(abs);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&p);
        std::os::unix::fs::symlink(target, p).unwrap();
        self
    }

    /// /etc/os-release of Debian 13.
    pub fn debian13(&self) -> &Self {
        self.file(
            "/etc/os-release",
            "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=trixie\nDEBIAN_VERSION_FULL=13.1\nID=debian\nHOME_URL=\"https://www.debian.org/\"\n",
        )
        .file("/etc/debian_version", "13.1\n")
    }

    /// A whole disk in /sys/block and /dev, `image` its contents.  An LVM
    /// physical volume's device is as big as its metadata says, however small
    /// the image: load refuses a physical volume bigger than its device.
    pub fn disk(&self, name: &str, devno: &str, image: &[u8], sector: u32) -> &Self {
        let b = format!("/sys/block/{name}");
        let held = pv_sectors(image).unwrap_or(0);
        let sectors = held.max(image.len() as u64 / 512);
        self.file(&format!("{b}/dev"), format!("{devno}\n"))
            .file(&format!("{b}/size"), format!("{sectors}\n"))
            .file(
                &format!("{b}/queue/logical_block_size"),
                format!("{sector}\n"),
            )
            .file(
                &format!("{b}/queue/physical_block_size"),
                format!("{sector}\n"),
            )
            .file(&format!("{b}/queue/rotational"), "0\n")
            .file(&format!("{b}/removable"), "0\n")
            .file(&format!("{b}/ro"), "0\n")
            .dir(&format!("{b}/holders"))
            .dir(&format!("{b}/slaves"))
            .file(&format!("/dev/{name}"), image)
    }

    /// A partition of `disk`: sysfs entry (start and size in 512-byte units)
    /// and /dev node with the matching slice of `image`.
    #[allow(clippy::too_many_arguments)]
    pub fn partition(
        &self,
        disk: &str,
        name: &str,
        devno: &str,
        number: u32,
        start: u64,
        size: u64,
        image: &[u8],
    ) -> &Self {
        let b = format!("/sys/block/{disk}/{name}");
        let s = (start * 512) as usize;
        let e = ((start + size) * 512) as usize;
        let slice = image.get(s..e.min(image.len())).unwrap_or(&[]);
        self.file(&format!("{b}/dev"), format!("{devno}\n"))
            .file(&format!("{b}/partition"), format!("{number}\n"))
            .file(&format!("{b}/start"), format!("{start}\n"))
            .file(&format!("{b}/size"), format!("{size}\n"))
            .dir(&format!("{b}/holders"))
            .file(&format!("/dev/{name}"), slice)
    }
}

/// The sectors that the physical volume IMAGE takes by the first one of
/// its metadata; None: it is none, or has no metadata.
fn pv_sectors(image: &[u8]) -> Option<u64> {
    if image.get(512..520) != Some(b"LABELONE") {
        return None;
    }
    let text = String::from_utf8_lossy(&image[..image.len().min(2 << 20)]);
    let of = |key: &str| -> Option<u64> {
        let value = text.split(key).nth(1)?;
        value.split_whitespace().next()?.parse().ok()
    };
    Some(of("pe_start = ")? + of("pe_count = ")? * of("extent_size = ")?)
}

impl Drop for Tree {
    /// `Tree::hidden`'s DIR listed again, so that its TempDir removes it.
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        if self.hidden {
            let _ =
                std::fs::set_permissions(self.dir.path(), std::fs::Permissions::from_mode(0o755));
        }
    }
}

/// A document kept as holt/tests/fixtures/DIR/NAME.json: pretty, its
/// `generated` and `version` replaced (GENERATED, VERSION), as `holt_schema.py`
/// takes a golden; checked against the file, or written again with
/// `BKO_HOLT_JSON_GOLDEN=bless`.
pub fn golden_json(dir: &str, name: &str, v: &crate::json::Value) {
    let mut v = v.clone();
    if let crate::json::Value::Obj(kv) = &mut v {
        for (k, x) in kv.iter_mut() {
            match k.as_str() {
                "generated" => *x = crate::json::Value::from("GENERATED"),
                "version" => *x = crate::json::Value::from("VERSION"),
                _ => {}
            }
        }
    }
    let text = v.pretty() + "\n";
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(dir)
        .join(format!("{name}.json"));
    if std::env::var("BKO_HOLT_JSON_GOLDEN").as_deref() == Ok("bless") {
        std::fs::create_dir_all(path.parent().expect("a fixtures directory"))
            .expect("make the fixtures directory");
        std::fs::write(&path, &text).expect("write the golden");
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (BKO_HOLT_JSON_GOLDEN=bless writes it)",
            path.display()
        )
    });
    assert_eq!(
        text,
        want,
        "{}: the document changed (BKO_HOLT_JSON_GOLDEN=bless writes it again)",
        path.display()
    );
}
