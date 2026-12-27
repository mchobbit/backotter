//! Not for the repository: corpus and large dumps planned in several ways, for before/after.
mod common;
fn names(d: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()).collect();
    v.sort();
    v
}
fn plan_all(files: Vec<(String, std::path::PathBuf)>) {
    let out = std::path::PathBuf::from(std::env::var("BKO_CAP").unwrap()).join("plans");
    std::fs::create_dir_all(&out).unwrap();
    let files = std::sync::Mutex::new(files);
    std::thread::scope(|sc| for _ in 0..5 { sc.spawn(|| loop {
        let Some((name, f)) = files.lock().unwrap().pop() else { return };
        let text = std::fs::read_to_string(&f).unwrap();
        let v = bko_holt::json::parse(&text).unwrap();
        let disks: Vec<String> = common::dumped_disks(&v).into_iter().map(|d| d.0).collect();
        let fill: Vec<String> = disks.iter().flat_map(|d| ["--fit".to_string(), format!("{d}=fill")]).collect();
        let json = vec!["--json".to_string()];
        for (how, grow, less, extra) in [
            ("same", 0u64, 0u64, vec![]),
            ("json", 0, 0, json.clone()),
            ("bigger", 1 << 30, 0, vec![]),
            ("bigger-json", 1 << 30, 0, json.clone()),
            ("bigger-fill", 1 << 40, 0, fill.clone()),
            ("smaller", 0, 1 << 28, json),
            ("smaller-fill", 0, 1 << 28, fill),
        ] {
            let r = match common::plan_onto(&text, &|_, s| s.saturating_add(grow).saturating_sub(less), &extra) {
                Ok(p) => format!("exit {}\n{}\n==err\n{}", p.code, p.out, p.err),
                Err(e) => format!("not planned: {e}"),
            };
            std::fs::write(out.join(format!("{name}.{how}")), r).unwrap();
        }
    }); });
}
#[test]
fn corpus() {
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    plan_all(names(&d).into_iter().filter(|p| p.join("src.json").exists()).map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), p.join("src.json"))).collect());
}
#[test]
fn large() {
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/zz-big");
    plan_all(names(&d).into_iter().map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), p)).collect());
}
