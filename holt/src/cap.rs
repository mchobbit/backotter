//! Not for the repository: writes what load, dump and the probes gave each test.
use std::cell::Cell;
thread_local!(static N: Cell<u32> = const { Cell::new(0) }; static D: Cell<u32> = const { Cell::new(0) });
fn fnv(s: &str) -> u64 { s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)) }
pub fn cap(kind: &str, input: &str, f: impl FnOnce() -> String) {
    let Ok(dir) = std::env::var("BKO_CAP") else { return };
    if std::env::args().next().is_some_and(|a| a.contains("/zz_")) { return }
    let text = f();
    let exe = std::env::current_exe().unwrap();
    let exe = exe.file_name().unwrap().to_string_lossy().into_owned();
    let exe = exe.rsplit_once('-').filter(|(_, h)| h.len() == 16).map_or(exe.clone(), |(a, _)| a.to_string());
    let t = std::thread::current();
    let name = t.name().unwrap_or("anon").replace("::", ".");
    let d = format!("{dir}/{exe}/{name}");
    std::fs::create_dir_all(&d).unwrap();
    let file = if name == "main" || name == "anon" {
        format!("{d}/{kind}-{:016x}-{:016x}", fnv(input), fnv(&text))
    } else {
        let n = N.with(|n| { let v = n.get(); n.set(v + 1); v });
        format!("{d}/{n:05}-{kind}")
    };
    std::fs::write(file, text).unwrap();
}
