use super::*;
use crate::prefs::Layout;
#[test]
fn global_side_and_pinning_do_not_create_exceptions() {
    let migrated: Layout = serde_json::from_str(
        r#"{"panelSide":"right","aiSide":"right","pinned":["Proxy","Downloads"]}"#,
    )
    .unwrap();
    assert!(migrated.docks.is_empty());
    let mut p = migrated.clone();
    p.docks.insert(Tool::Ai, Side::Right);
    p.place(Tool::Ai, Some(Side::Left), true, false);
    assert_eq!(p.docks.get(&Tool::Ai), Some(&Side::Right));
    p.docks.remove(&Tool::Ai);
    assert!(p.left.contains(&Tool::Ai) && p.pinned.contains(&Tool::Ai));
    let restored: Layout = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
    assert_eq!(p, restored)
}
#[test]
fn pane_moves_do_not_duplicate_the_query() {
    let mut data = Draft {
        token: 471,
        query: "慢速".into(),
        loading: true,
        ..Draft::default()
    };
    let mut window = Query {
        token: 1 << 42,
        ..Default::default()
    };
    window.switch(&mut data);
    assert_eq!(data.query, "");
    assert_ne!(data.token, window.token);
    window.text.push_str("线路");
    window.loading = false;
    window.switch(&mut data);
    assert_eq!(
        (data.query.as_str(), data.token, data.loading),
        ("慢速线路", 471, false)
    );
    assert!(
        !moves(Group::Notes, Field::Secret)
            && !moves(
                Group::Research,
                Field::Memo(Target {
                    workspace: 1,
                    environment: 1,
                    tab: 2,
                    document: 3
                })
            )
    );
    assert!(moves(Group::Research, Field::Question) && moves(Group::Transfer, Field::Transfer(1)))
}
#[test]
fn locked_tool_matches_only_the_original_document() {
    let t = Target {
        workspace: 1,
        environment: 3,
        tab: 4,
        document: 5,
    };
    let mut l = Layer::new(
        Sheet::Tool(Tool::Downloads),
        Intent::Tool(Tool::Downloads),
        Rect::default(),
        t,
        None,
    );
    let attach = Request {
        surface: 2,
        tool: Tool::Downloads,
        target: t,
        side: Some(Side::Left),
        focus: None,
        from: Presentation::Side,
        anchor: Rect::default(),
    };
    assert!(matching(attach, &l));
    l.target.document += 1;
    assert!(!matching(attach, &l));
    l.target = t;
    l.target.environment += 1;
    assert!(!matching(attach, &l))
}
