// Standalone local receiver for handoff tests. No network and no shell.
fn main() {
    let path = std::env::current_exe().unwrap();
    let dir = path.parent().unwrap();
    assert!(dir.file_name().unwrap().to_string_lossy().starts_with("zhi-qa-handoff-"));
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    std::fs::write(path.with_extension("args"),args.join("\n")).unwrap();
    if args.iter().any(|v|v.contains("/reject")) {std::process::exit(9)}
}
