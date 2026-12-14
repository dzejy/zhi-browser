//! Included only by the two isolated, non-browser fixture binaries.
use std::{fs, path::PathBuf, time::Duration};
use zhi_data::{Kind, Record, Scope, Store};
pub fn boot(build: &str) {
    let exe = std::env::current_exe().unwrap();
    let dir = exe.parent().unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("runtime/engine.pak")).unwrap(),
        build
    );
    let slot = dir.parent().unwrap();
    assert_eq!(slot.parent().unwrap().file_name().unwrap(), "slots");
    assert_eq!(slot.file_name().unwrap().len(), 32);
    let profile = slot.join("profile/Default");
    assert_eq!(
        PathBuf::from(std::env::args_os().nth(1).unwrap())
            .canonicalize()
            .unwrap(),
        profile.canonicalize().unwrap()
    );
    assert_eq!(
        fs::read(profile.join("attachments/报价.csv")).unwrap(),
        b"v1,qa"
    );
    let scope = Scope {
        workspace: 7,
        environment: 31,
    };
    let mut db = Store::open(&profile).unwrap();
    assert_eq!(
        db.search(scope, Some(Kind::Note), "旧资料", 10)
            .unwrap()
            .len(),
        1
    );
    db.save(&Record {
        scope,
        title: build.into(),
        body: format!("试启动写入 {build}"),
        ..Default::default()
    })
    .unwrap();
    fs::write(profile.join("fixture-ready"), build).unwrap();
    match std::env::args().nth(2).as_deref() {
        Some("bad") => std::process::exit(71),
        Some("hold") => std::thread::sleep(Duration::from_secs(30)),
        _ => {}
    }
}
