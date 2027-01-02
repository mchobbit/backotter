// A computer that is offered r10.json (make.sh) and its image, for the tests of
// `bko-backup stick write`.  (Used with #[path]: each test program is its own.)

use bko_backup::exit::{Exit, Stop};
use bko_backup::release::Here;
use bko_backup::run::Host;
use bko_backup::run::report::Report;
use bko_backup::stick::image::{Ask, write};
use bko_holt::testutil::TempDir;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub(crate) struct Offer {
    _tmp: TempDir,
    /// The list is beside it, as `latest.json`.
    pub(crate) image: PathBuf,
    state: PathBuf,
    lock: PathBuf,
    keys: String,
    /// This program's version.
    pub(crate) version: &'static str,
}

/// The image's bytes, as make.sh has them.
pub(crate) fn image() -> Vec<u8> {
    (1..=3 << 17)
        .flat_map(|i: u64| i.wrapping_mul(0x9e37_79b9_7f4a_7c15).to_le_bytes())
        .collect()
}

/// This computer's architecture, as a release names it.
pub(crate) fn arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "amd64"
    } else {
        "arm64"
    }
}

impl Offer {
    pub(crate) fn new() -> Self {
        let tmp = TempDir::new("bkob-offer");
        let top = std::fs::canonicalize(tmp.path()).unwrap();
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/release");
        let read = |name: &str| std::fs::read(data.join(name)).unwrap();
        let key = |who: &str| {
            let text = String::from_utf8(read(&format!("TEST-ONLY-{who}.pub"))).unwrap();
            format!("{who} {}\n", text.lines().nth(1).unwrap())
        };
        let offer = Offer {
            image: top.join(format!("backotter-live-linux-0.4.0-{}.img", arch())),
            state: top.join("state"),
            lock: top.join("lock"),
            keys: key("main") + &key("spare"),
            version: "0.4.0",
            _tmp: tmp,
        };
        let mode = |p: &Path, m| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode(&top, 0o755);
        for (name, bytes) in [
            ("latest.json", read("r10.json")),
            ("latest.json.minisig", read("r10.json.minisig")),
            (offer.image.file_name().unwrap().to_str().unwrap(), image()),
        ] {
            std::fs::write(top.join(name), bytes).unwrap();
            mode(&top.join(name), 0o644);
        }
        offer
    }

    /// This computer, with its keys.
    pub(crate) fn here(&self) -> Here<'_> {
        Here {
            state: &self.state,
            lock: &self.lock,
            keys: &self.keys,
            version: self.version,
        }
    }

    /// `stick write` of FILE, with this computer's keys: how it ended, and what
    /// it said.
    pub(crate) fn write_file(
        &self,
        h: &mut dyn Host,
        file: &Path,
    ) -> (Result<Exit, Stop>, Vec<String>) {
        let here = || Ok(self.here());
        let ask = Ask {
            image: file.into(),
            manifest: Some(self.image.with_file_name("latest.json")),
            device: None,
        };
        let log = self.state.with_file_name("run.log");
        let mut rep = Report::default();
        rep.log_to(std::fs::File::create(&log).unwrap(), PathBuf::new());
        let done = write(h, &here, &ask, &mut rep);
        let said = std::fs::read_to_string(log).unwrap();
        // (Each line has the time before it.)
        let said = said.lines().map(|l| l.split_once(' ').unwrap().1.into());
        (done, said.collect())
    }
}
