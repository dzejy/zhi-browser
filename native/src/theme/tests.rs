use super::*;
use crate::geometry::Grid;
use crate::paint::{BLACK, WHITE, contrast};
#[test]
fn independent_edits_and_conflicts_remain_distinct() {
    let b = Browser::default();
    let base = State::read(&b, b.active).unwrap();
    let mut a = Edit::new(base.clone());
    let mut b = Edit::new(base.clone());
    a.trial.layout.rail = 256;
    b.trial.look.style = Style::Elegant;
    let first = a.change(&base).unwrap();
    let second = b.change(&first.after).unwrap();
    assert_eq!(second.after.design().layout.rail, 256);
    assert_eq!(second.after.design().look.style, Style::Elegant);
    let undo = first.reverse().rebase(&second.after).unwrap();
    assert_eq!(undo.after.design().layout.rail, base.layout().rail);
    assert_eq!(undo.after.design().look.style, Style::Elegant);
    b.trial.layout.rail = 189;
    let conflict = b.change(&first.after).unwrap_err();
    assert!(conflict.contains("竖栏宽度") && conflict.contains("189") && conflict.contains("256"));
    let newer = b.change(&base).unwrap();
    assert!(first.reverse().rebase(&newer.after).is_err())
}
#[test]
fn scope_promotion_and_pin_are_orthogonal() {
    let mut b = Browser::default();
    let ws = b.active;
    let base = State::read(&b, ws).unwrap();
    let mut d = Edit::new(base.clone());
    d.goal = Goal::Workspace;
    assert!(
        edit::adjust(
            &mut d.trial,
            &Intent::Customize(Tool::Ai, Some(Side::Left), true, false)
        )
        .unwrap()
    );
    d.trial.look.density = 2;
    let delta = d.change(&base).unwrap();
    delta.after.apply(&mut b).unwrap();
    assert_eq!(b.prefs.layout(), base.profile());
    assert_eq!(b.prefs.density, base.global.density);
    assert!(b.layout(ws).pinned.contains(&Tool::Ai));
    assert!(b.layout(ws).docks.is_empty());
    assert_eq!(b.look(ws).density, 2);
    let after = State::read(&b, ws).unwrap();
    let mut copy = Edit::new(after.clone());
    copy.goal = Goal::Copy("研究日".into());
    copy.change(&after).unwrap().after.apply(&mut b).unwrap();
    assert!(b.space(ws).unwrap().layout.is_none());
    assert_eq!(b.prefs.layout().name, "研究日");
    assert_eq!(b.look(ws).density, 2);
    assert_eq!(b.prefs.layouts[base.index], *base.profile());
    let narrow = Grid::new(
        552.,
        600.,
        2,
        Style::Lumen,
        b.layout(ws),
        None,
        false,
        false,
    );
    let large = Grid::new(
        1856.,
        940.,
        2,
        Style::Lumen,
        b.layout(ws),
        None,
        false,
        false,
    );
    assert!(narrow.tools.iter().any(|(k, _)| *k == Tool::Ai) || narrow.hidden.contains(&Tool::Ai));
    assert!(large.tools.iter().any(|(k, _)| *k == Tool::Ai));
    assert!(large.tools.iter().all(|(_, r)| r.w >= 24. && r.h >= 24.));
    let snapshot = serde_json::to_string(&b.snapshot()).unwrap();
    let reloaded = Browser::parse(&snapshot).unwrap();
    assert_eq!(b.layout(ws), reloaded.layout(ws))
}
#[test]
fn profile_reordering_does_not_clobber_new_edits() {
    let b = Browser::default();
    let first = State::read(&b, b.active).unwrap();
    let mut a = Edit::new(first.clone());
    a.goal = Goal::Remove(1);
    let mut b = Edit::new(first.clone());
    b.goal = Goal::Switch(1);
    b.trial = Design::from(&first.personal[1], &first.global);
    b.trial.layout.rail = 261;
    let second = b.change(&first).unwrap().after;
    assert!(a.change(&second).is_err());
    a.goal = Goal::Copy("带权限的名字也只是文字".into());
    let copy = a.change(&second).unwrap().after;
    assert_eq!(copy.personal[1].rail, 261)
}
#[test]
fn local_overrides_merge_without_altering_sibling_layout() {
    let b = Browser::default();
    let start = State::read(&b, b.active).unwrap();
    let mut a = Edit::new(start.clone());
    let mut b = Edit::new(start.clone());
    a.goal = Goal::Workspace;
    b.goal = Goal::Workspace;
    a.trial.layout.docks.insert(Tool::Downloads, Side::Left);
    b.trial.layout.docks.insert(Tool::Ai, Side::Right);
    let x = a.change(&start).unwrap().after;
    let y = b.change(&x).unwrap().after;
    assert_eq!(y.layout().docks.len(), 2);
    assert_eq!(start.personal, y.personal)
}
#[test]
fn only_design_fields_are_portable() {
    let b = Browser::default();
    let mut design = State::read(&b, b.active).unwrap().design();
    design.look.wallpaper = Some("a".repeat(64));
    let exported = files::serialize(design.clone()).unwrap();
    assert!(exported.len() < 32_000);
    let text = String::from_utf8(exported.clone()).unwrap();
    for needle in [
        "https://",
        "ENV",
        "Host",
        "DPAPI",
        "Environment",
        "AgentGrant",
        "aaaaaaaaaa",
        "file:",
    ] {
        assert!(!text.contains(needle))
    }
    design.look.wallpaper = None;
    let decoded = files::parse(&exported).unwrap();
    assert_eq!(decoded, design);
    for (path, src) in [
        ("/plan/look/wallpaper", serde_json::json!("../../anything")),
        ("/plan/layout/rail", serde_json::json!(1)),
        ("/plan/look/accent_rgb", serde_json::json!(0x01000000u32)),
        (
            "/plan/layout/left",
            serde_json::json!(["Menu", "Back", "Back"]),
        ),
        ("/format", serde_json::json!("other")),
    ] {
        let mut v: serde_json::Value = serde_json::from_slice(&exported).unwrap();
        *v.pointer_mut(path).unwrap() = src;
        assert!(files::parse(&serde_json::to_vec(&v).unwrap()).is_err());
    }
    let mut v: serde_json::Value = serde_json::from_slice(&exported).unwrap();
    v["plan"]["layout"]["proxy"] = serde_json::json!("test");
    assert!(files::parse(&serde_json::to_vec(&v).unwrap()).is_err());
}
#[test]
fn system_accessibility_is_only_a_projection() {
    let original = Look::default();
    let system = effective::System {
        high: Some(false),
        reduce: true,
    };
    let high = system.resolve(original.clone(), true);
    assert!(high.solid && high.contrast && high.reduced && !high.dark);
    assert_eq!(
        effective::System::default().resolve(original.clone(), false),
        original
    );
    for value in [
        0x000000, 0x666666, 0xaaaaaa, 0xeeeeee, 0xff0000, 0x00ff00, 0x0000ff, 0xffffff,
    ] {
        for accent in [0x000000, 0x888888, 0xff00ff, 0x00ff00, 0xFFFF00, 0xFFFFFF] {
            for dark in [false, true] {
                let look = Look {
                    base_rgb: Some(value),
                    accent_rgb: Some(accent),
                    dark,
                    ..Look::default()
                };
                let p = Palette::from_look(&look);
                for bg in [p.raised, p.key, p.base, p.panel] {
                    assert!(
                        contrast(p.text, bg) >= 4.5,
                        "{value:x} {accent:x} {dark} {bg:x} {}",
                        contrast(p.text, bg)
                    );
                    assert!(contrast(p.focus, bg) >= 3.);
                    assert!(contrast(p.accent, bg) >= 4.5)
                }
                assert!(contrast(p.on, p.selected) >= 4.5);
                assert_eq!(look.base(), value);
                assert_ne!(p.text, if dark { BLACK } else { WHITE })
            }
        }
    }
    assert!(edit::rgb("5E7Fe1").is_ok());
    assert_eq!(edit::rgb("#123456").unwrap(), 0x123456);
    assert!(edit::rgb("#EF4").is_err());
    assert!(edit::rgb("#ffedff00").is_err())
}
#[test]
fn corrupt_wallpaper_never_changes_account_or_layout() {
    assert!(files::wallpaper(b"Not an image".to_vec()).is_err());
    assert!(files::wallpaper(vec![0; 21 * 1024 * 1024]).is_err());
    for input in ["https://site.test/x.jpg", r"C:\bad\wallpaper.jpg", "..", ""] {
        assert!(!files::valid_key(input))
    }
}
