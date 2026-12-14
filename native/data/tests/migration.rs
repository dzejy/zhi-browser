use rusqlite::Connection;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};
use zhi_data::{Error, ImportFormat, ImportPlan, Kind, Record, Scope, Store};

const S: Scope = Scope {
    workspace: 123,
    environment: 456,
};
const OTHER: Scope = Scope {
    workspace: 123,
    environment: 457,
};
fn store() -> (TempDir, Store) {
    let dir = tempdir().unwrap();
    let db = Store::open(dir.path()).unwrap();
    (dir, db)
}
fn write(path: &Path, name: &str, value: Value) {
    let f = path.join(name);
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(f, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

#[test]
fn arc_warnings_and_review_issue_list_have_no_sample_gap() {
    use zhi_data::{ImportIssueKind, ImportReview};
    let source = tempdir().unwrap();
    let file = source.path().join("Arc Data Export.md");
    let mut input = String::from("# Arc Data Export\n## 甲\n### Favorites\n");
    for i in 0..145 {
        input.push_str(&format!("- [拒绝 {i}](file:///private-{i})\n"));
    }
    for i in 0..318 {
        let n = i % 159;
        input.push_str(&format!("- [合成资料 {n}](https://page.test/{n})\n"));
    }
    fs::write(&file, input).unwrap();
    let plan = ImportPlan::preview(file).unwrap();
    assert_eq!(plan.warnings().len(), 145);
    assert_eq!(plan.skipped(), 145);
    assert!(plan.warnings()[144].starts_with("第 148 行"));
    assert!(plan.warnings().iter().all(|s| !s.contains("private")));
    let (_dir, mut dest) = store();
    let mut selected = (0..318).rev().collect::<Vec<_>>();
    selected.extend(0..16);
    let review = dest.review_import(S, &plan, &selected).unwrap();
    assert_eq!(review.eligible, 159);
    assert_eq!(review.duplicates, 159);
    let encoded = serde_json::to_string(&review).unwrap();
    assert!(!encoded.contains("page.test") && !encoded.contains("合成资料"));
    let row: ImportReview = serde_json::from_str(&encoded).unwrap();
    assert_eq!(row, review);
    assert!(
        row.issues()
            .eq((159..318).map(|i| (i, ImportIssueKind::Duplicate)))
    );
    let result = dest.import_approved(S, &plan, &selected, &row).unwrap();
    assert_eq!(result.inserted, 159);
    let subset = dest.review_import(S, &plan, &[317, 1, 1, 0]).unwrap();
    assert!(
        subset
            .issues()
            .eq([0, 1, 317].map(|i| (i, ImportIssueKind::Duplicate)))
    );
    assert_eq!(dest.undo_import(S, &result.batch).unwrap(), 159);
}

#[test]
fn batch_pages_keep_the_oldest_explicitly_undoable_after_one_hundred_imports() {
    let source = tempdir().unwrap();
    let file = source.path().join("Arc Data Export.md");
    let mut input = String::from("# Arc Data Export\n## 历史迁移\n### Favorites\n");
    for i in 0..103 {
        input.push_str(&format!("- [资料 {i}](https://page.test/{i})\n"));
    }
    fs::write(&file, input).unwrap();
    let plan = ImportPlan::preview(file).unwrap();
    let (_dir, mut dest) = store();
    let mut expected = vec![];
    for i in 0..103 {
        let result = dest.import(S, &plan, &[i]).unwrap();
        assert_eq!(result.inserted, 1);
        expected.push(result.batch);
    }
    let mut found = vec![];
    for start in (0..104).step_by(8) {
        let page = dest.import_batch_page(S, start, 8).unwrap();
        found.extend(page.into_iter().map(|row| row.batch));
    }
    assert_eq!(found, expected.into_iter().rev().collect::<Vec<_>>());
    assert!(dest.import_batch_page(S, 0, 0).is_err());
    assert!(dest.import_batch_page(S, 0, 101).is_err());
    assert!(dest.import_batch_page(OTHER, 0, 8).unwrap().is_empty());
    assert_eq!(dest.undo_import(S, found.last().unwrap()).unwrap(), 1);
    assert_eq!(dest.totals(S).unwrap().records, 102);
}

#[test]
fn arc_offline_structured_selection_duplicate_undo_empty_and_late_delete() {
    let src = tempdir().unwrap();
    let file = src.path().join("Arc Data Export.md");
    let raw = r#"# Arc Data Export
## 个人
### Favorites
- [同名](https://alpha.test/)
- [同名](https://beta.test)
### Pinned Tabs
- 文献
  - **物理**
    - [历史](https://papers.test/path_(one))
    - [重复](https://alpha.test/)
### Other Tabs
* <https://other.test/>
- [不确定](https://e.test/private?token=redact)
- [格式错误](https://nan.test/
- [不能启动](javascript:x())
![](https://img.test/)
~~~text
- [示例](https://sample.test)
~~~
## 另一空间
[未分类](https://outside.test/)
"#;
    fs::write(&file, raw).unwrap();
    let p = ImportPlan::preview(&file).unwrap();
    assert_eq!(p.format(), ImportFormat::Arc);
    assert!(p.legacy().is_none());
    assert_eq!(p.skipped(), 4);
    assert_eq!(p.records().len(), 6);
    assert_eq!(p.arc_entries().len(), 6);
    assert_eq!(p.arc_entries()[0].section, "Favorites");
    let entry = &p.arc_entries()[2];
    assert_eq!(entry.line, 9);
    assert_eq!(entry.space, "个人");
    assert_eq!(entry.record, 2);
    assert_eq!(entry.folders, ["文献", "物理"]);
    assert_eq!(p.records()[2].url, "https://papers.test/path_(one)");
    assert_eq!(p.records()[2].folder, "个人 / Pinned Tabs / 文献 / 物理");
    assert!(p.arc_entries()[5].section.is_empty());
    assert!(p.records().iter().all(|r| !r.url.contains("redact")));
    let (_dir, mut db) = store();
    assert!(db.import(S, &p, &[9]).is_err());
    assert_eq!(db.import(S, &p, &[]).unwrap().inserted, 0);
    let result = db.import(S, &p, &[3, 0, 1, 2, 2]).unwrap();
    assert_eq!((result.inserted, result.duplicates), (3, 1));
    assert_eq!(db.search(S, None, "同名", 12).unwrap().len(), 2);
    assert_eq!(db.search(S, None, "outside.test", 12).unwrap().len(), 0);
    assert_eq!(db.import(S, &p, &[0, 1, 2, 3]).unwrap().duplicates, 4);
    let foreign = db.import(OTHER, &p, &[0]).unwrap();
    assert_eq!(foreign.inserted, 1);
    assert!(matches!(
        db.undo_import(OTHER, &result.batch),
        Err(Error::Conflict)
    ));
    let mut before = db
        .search(S, None, "", 50)
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect::<Vec<_>>();
    before.sort_unstable();
    let removed = db.undo_import_detailed(S, &result.batch).unwrap();
    assert_eq!(removed.len(), 3);
    assert_eq!(removed, before);
    assert!(db.import_batches(S).unwrap().is_empty());
    assert_eq!(db.totals(OTHER).unwrap().records, 1);
    let restored = db.import(S, &p, &[0, 1]).unwrap();
    let mut updated = db.search(S, None, "beta.test", 1).unwrap().remove(0);
    updated.title = "之后修改".into();
    db.save(&updated).unwrap();
    assert!(matches!(
        db.undo_import(S, &restored.batch),
        Err(Error::Conflict)
    ));
    let first = db.search(S, None, "alpha.test", 1).unwrap().remove(0);
    db.delete(S, first.id, first.version).unwrap();
    assert_eq!(db.import(S, &p, &[0, 3]).unwrap().removed, 2);
    // A URL deleted in 5.0 before the first migration is covered too.
    let old = db
        .save(&Record {
            scope: S,
            kind: Kind::Bookmark,
            url: p.records()[4].url.clone(),
            ..Default::default()
        })
        .unwrap();
    db.delete(S, old.id, old.version).unwrap();
    assert_eq!(db.import(S, &p, &[4]).unwrap().removed, 1);
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    fs::write(&file, "").unwrap();
    assert!(matches!(db.import(S, &p, &[0]), Err(Error::Changed)));
    let empty = ImportPlan::preview(&file).unwrap();
    assert_eq!(empty.records().len(), 0);
    assert!(!empty.warnings().is_empty());
    fs::remove_file(&file).unwrap();
    assert!(matches!(empty.verify(), Err(Error::Changed)));
}

#[test]
fn arc_equal_names_keep_independent_heading_ids_and_do_not_parse_hidden_examples() {
    let d = tempdir().unwrap();
    let source = d.path().join("Arc Data Export.md");
    let md = "# Arc Data Export\n## 同名\n### Favorites\n1. [重复标题](https://one.test/a_(b))\n\
            <!--\n- [注释](https://comment.test/)\n-->\n\
            ~~~~样例\n~~~\n- [示例](https://also-hidden.test/)\n~~~~\n\
            ## 同名\n### Favorites\n- [重复标题](https://two.test/)\n\
            ### Favorites\n- [文件夹里的链接](https://two.test/p)\n\
            - [多余括号](https://bad.test/))\n\
            - [另一个链接](https://never.test/)";
    fs::write(&source, md).unwrap();
    let plan = ImportPlan::preview(&source).unwrap();
    let entries = plan.arc_entries();
    assert_eq!(entries.len(), 4);
    assert_eq!(plan.skipped(), 1);
    assert_eq!(entries[0].space, entries[1].space);
    assert_eq!(entries[0].space_line, 2);
    assert_eq!(entries[1].space_line, 12);
    assert_ne!(entries[1].section_line, entries[2].section_line);
    assert_eq!(entries[2].section_line, entries[3].section_line);
    assert_eq!(entries[2].record, 2);
    let (_dir, mut db) = store();
    let approved = db.review_import(S, &plan, &[1, 2]).unwrap();
    assert!(matches!(
        db.import_approved(S, &plan, &[0, 3], &approved),
        Err(Error::Changed)
    ));
    let report = db.import_approved(S, &plan, &[1, 2], &approved).unwrap();
    assert_eq!(report.inserted, 2);
    assert_eq!(db.search(S, None, "two.test", 4).unwrap().len(), 2);
    assert!(db.search(S, None, "one.test", 1).unwrap().is_empty());
    assert!(db.search(S, None, "never.test", 1).unwrap().is_empty());
    assert_eq!(db.undo_import(S, &report.batch).unwrap(), 2);
    assert_eq!(fs::read_to_string(source).unwrap(), md);
}

#[test]
fn legacy_preview_never_inherits_permissions_credentials_or_default_docking() {
    let src = tempdir().unwrap();
    let dir = src.path();
    write(
        dir,
        "workspaces.json",
        json!({"workspaces":[{"id":"w1","name":"同名","icon":"山","tabIds":["tab1"],"pinnedTabIds":["tab1"]},{"id":"w2","name":"同名"}],"activeWorkspaceId":"w1","tabLayout":"vertical"}),
    );
    write(
        dir,
        "browser-data/session.json",
        json!({"version":4,"activeIndex":1,"tabs":[
            {"url":"https://never.invalid","private":true},
            {"id":"tab1","title":"页1","url":"https://example.test/","scrollY":963},
            {"workspaceId":"missing","url":"https://example.test/3"},
            {"workspaceId":"w2","url":"zhi://settings"},
            {"url":"https://example.test/?token=DO_NOT_COPY"},
            {"url":"file:///unsafe"}
        ]}),
    );
    write(
        dir,
        "browser-data/preferences.json",
        json!({
            "_schemaVersion":2,"showBookmarkBar":true,
            "personal":{"layout":{"pins":["note"],"hidden":["note"],"panelSide":"right","aiDock":false},"aliases":[{"word":"gh","template":"https://x.test/?q=%s"}]},
            "search":{"defaultEngine":"custom","customEngine":{"name":"本机搜索","urlTemplate":"https://t.test/address?q=%s"}},
            "proxy":{"enabled":true,"secret":"DO_NOT_COPY","subscriptionUrl":"https://private.test/?secret=DO_NOT_COPY"},
            "_encryptedAiKey":"DO_NOT_COPY"
        }),
    );
    write(
        dir,
        "zhi-home-export.json",
        json!({
            "zhi.ui.visualMode":"elegant","zhi-snow-mode":"off","zhi-nav-selected-engine":"旧",
            "zhi-nav-links":[{"name":"空组","links":[]},{"name":"组2","links":[
                {"name":"第二项","icon":"山","url":"https://t.test/2"},
                {"name":"第一项","url":"https://t.test/1","icon":"https://t.test/DO_NOT_COPY"},
                {"name":"标记","url":"https://t.test/3","icon":"Icon:Book-Open"}
            ]}],
            "zhi-nav-engines":[{"name":"新","url":"https://t.test/q?query="}]
        }),
    );
    write(
        dir,
        "browser-data/bookmarks.json",
        json!([
            {"url":"zhi://downloads","title":"下载"},
            {"url":"https://private.test","isIncognito":true}
        ]),
    );
    write(
        dir,
        "browser-data/personal-rules.json",
        json!({"items":[{"id":"r","kind":"layout","enabled":true}]}),
    );
    write(
        dir,
        "custom-commands.json",
        json!([
            {"id":"c","label":"本机命令","type":"launch-app","payload":"DO_NOT_COPY"},
            {"id":"d","label":"执行代码","type":"run-js","payload":"DO_NOT_COPY"},
            {"id":"e","label":"打开","type":"open-url","payload":"https://example.test/"}
        ]),
    );
    write(
        dir,
        "extension-registry.json",
        json!([{"id":"example","path":"DO_NOT_COPY","enabled":true}]),
    );
    write(
        dir,
        "userscripts/scripts.json",
        json!({"script-1":{"enabled":true}}),
    );
    write(
        dir,
        "browser-data/ai-profiles.json",
        json!({"secret":"DO_NOT_COPY"}),
    );
    write(
        dir,
        "shortcuts.json",
        json!({"shortcuts":[
            {"id":"browser:shortcuts","currentKey":"Ctrl+Shift+/","enabled":true,"payload":"DO_NOT_COPY"},
            {"id":"browser:downloads","currentKey":"Ctrl+J","enabled":false},
            {"id":"tab:switch:2","currentKey":"Ctrl+2","enabled":true},
            {"id":"browser:downloads","currentKey":"","enabled":false},
            {"id":"tab:restore","currentKey":"Ctrl+Shift+\\","enabled":true},
            {"id":"tab:close","currentKey":"https://DO_NOT_COPY"},
            {"id":"tab:new","currentKey":"DO_NOT_COPY","private":true}
        ]}),
    );
    write(
        dir,
        "browser-data/downloads.json",
        json!([{
            "id":"mirror","url":"https://files.test/?auth=DO_NOT_COPY","filename":"report.xlsx","savePath":"DO_NOT_COPY","state":"completed"
        }]),
    );
    write(
        dir,
        "downloads.json",
        json!([{
            "id":"mirror","url":"https://files.test/public","filename":"project.csv","savePath":"DO_NOT_COPY","status":"paused","referer":"DO_NOT_COPY"
        }]),
    );
    let plan = ImportPlan::preview(dir).unwrap();
    assert_eq!(plan.records().len(), 3);
    let layout = plan.legacy().unwrap();
    assert_eq!(layout.workspaces.len(), 2);
    assert_eq!(layout.tabs.len(), 2);
    assert_eq!(layout.active_tab, Some(0));
    assert_eq!(layout.tabs[0].scroll_y, 963);
    assert!(layout.tabs[0].pinned);
    assert_eq!(layout.tabs[0].workspace, "w1");
    assert_eq!(layout.tabs[1].workspace, "w2");
    assert!(layout.navigation[0].links.is_empty());
    assert_eq!(layout.navigation[1].links[0].name, "第二项");
    assert_eq!(layout.navigation[1].links[0].icon, "山");
    assert!(layout.navigation[1].links[1].icon.is_empty());
    assert_eq!(layout.navigation[1].links[2].icon, "Icon:Book-Open");
    assert_eq!(layout.settings["search"]["defaultEngine"], "custom");
    assert_eq!(
        layout.address_custom.as_ref().unwrap().url,
        "https://t.test/address?q=%s"
    );
    assert_eq!(layout.aliases[0].name, "gh");
    assert_eq!(layout.settings["workspace"]["tabLayout"], "vertical");
    assert_eq!(layout.layout["aiDock"], false);
    assert_eq!(layout.commands.len(), 3);
    assert!(layout.commands[0].target.is_empty() && layout.commands[1].target.is_empty());
    assert_eq!(layout.commands[2].target, "https://example.test/");
    assert_eq!(layout.extension_ids, ["example"]);
    assert_eq!(layout.script_ids, ["script-1"]);
    assert!(layout.needs_authorization);
    assert!(layout.has_sealed_profiles);
    assert_eq!(layout.shortcuts.len(), 5);
    assert_eq!(layout.shortcuts[0]["id"], "browser:shortcuts");
    assert_eq!(layout.shortcuts[0]["currentKey"], "Ctrl+Shift+/");
    assert_eq!(layout.shortcuts[1]["enabled"], false);
    assert_eq!(layout.shortcuts[2]["id"], "tab:switch:2");
    assert_eq!(layout.shortcuts[3]["currentKey"], "");
    assert_eq!(layout.shortcuts[4]["currentKey"], "Ctrl+Shift+\\");
    assert!(layout.rules[0].get("enabled").is_none());
    assert!(
        !plan
            .manifest()
            .iter()
            .any(|v| v.relative.contains("ai-profiles"))
    );
    let visible = json!([layout, plan.records(), plan.warnings()]).to_string();
    assert!(!visible.contains("DO_NOT_COPY"));
    assert!(plan.warnings().iter().any(|w| w.contains("固定与隐藏")));
    let (_dir, mut db) = store();
    fs::remove_file(dir.join("downloads.json")).unwrap();
    assert!(matches!(db.import(S, &plan, &[0, 1]), Err(Error::Changed)));
    assert_eq!(db.totals(S).unwrap().records, 0);
    write(dir, "browser-data/session.json", json!({"version":99}));
    assert!(matches!(ImportPlan::preview(dir), Err(Error::Future)));
}

#[test]
fn old_search_sources_are_separate_and_never_accept_private_or_unsafe_targets() {
    let src = tempdir().unwrap();
    let dir = src.path();
    write(
        dir,
        "zhi-home-export.json",
        json!({
            "zhi-nav-selected-engine":"秘塔AI",
            "zhi-nav-links":[{"name":"主页","links":[
                {"name":"标记","url":"https://safe.invalid/","icon":"Icon:https://DO_NOT_COPY"},
                {"name":"过长","url":"https://safe.invalid/long","icon":"山".repeat(17)},
                {"name":"私密","url":"https://safe.invalid/DO_NOT_COPY","excluded":true}
            ]}],
            "zhi-commands":{"custom":[
                {"name":"/h","type":"quick","target":"zhi://HISTORY/"},
                {"name":"不可用","type":"search","target":"zhi://downloads"},
                {"name":"未知","type":"quick","target":"zhi://DO_NOT_COPY"},
                {"name":"不可用","type":"quick","target":"file:///DO_NOT_COPY"}
            ]}
        }),
    );
    for template in [
        "https://DO_NOT_COPY.test/?token=abc&q=%s",
        "https://DO_NOT_COPY.test/?q=%s&n=%s",
        "https://DO_NOT_COPY.test/#%s",
        "https://DO_NOT_COPY.test/empty",
        "https://%s.DO_NOT_COPY.test/",
        "javascript:DO_NOT_COPY(%s)",
    ] {
        write(
            dir,
            "browser-data/preferences.json",
            json!({
                "_schemaVersion":2,
                "personal":{"aliases":[
                    {"word":"hg","template":"zhi://all/"},
                    {"word":"priv","template":"https://DO_NOT_COPY.invalid/?q=%s","private":true},
                    {"word":"other","template":"zhi://other/DO_NOT_COPY"},
                    {"word":"secret","template":"https://site.invalid/?key=DO_NOT_COPY"}
                ]},
                "search":{"defaultEngine":"custom","customEngine":{"name":"DO_NOT_COPY","urlTemplate":template}}
            }),
        );
        let plan = ImportPlan::preview(dir).unwrap();
        let old = plan.legacy().unwrap();
        assert!(old.address_custom.is_none());
        assert!(old.workspaces.is_empty() && old.tabs.is_empty());
        assert_eq!(old.engines.len(), 1);
        assert_eq!(old.engines[0].url, "https://metaso.cn/?q=");
        assert_eq!(old.commands[0].target, "zhi://history");
        assert!(old.commands[1..].iter().all(|e| e.target.is_empty()));
        assert_eq!(old.aliases.len(), 1);
        assert_eq!(old.aliases[0].url, "zhi://all");
        assert_eq!(old.navigation[0].links.len(), 2);
        assert!(old.navigation[0].links.iter().all(|l| l.icon.is_empty()));
        assert!(
            !json!([old, plan.warnings()])
                .to_string()
                .contains("DO_NOT_COPY")
        );
    }
    write(
        dir,
        "zhi-home-export.json",
        json!({
            "zhi-nav-selected-engine":"秘塔AI",
            "zhi-nav-engines":[{"name":"秘塔AI","url":"https://DO_NOT_COPY.test/","private":true}]
        }),
    );
    let plan = ImportPlan::preview(dir).unwrap();
    assert!(plan.legacy().unwrap().engines.is_empty());
}

#[test]
fn legacy_profile_refs_are_ordered_redacted_and_invalidate_the_whole_preview() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let first = "00000001-0001-4000-90af-bb080000000a";
    let second = "00000002-0002-4000-80af-bb080000000b";
    let index = |seal: &str| {
        json!({"version":1,"items":[
            {"id":first,"sealed":seal},{"id":second,"sealed":"SECOND_PROTECTED_ENTRY"}
        ]})
    };
    const NAME: &str = "browser-data/ai-profiles.json";
    write(root, NAME, index("FIRST_PROTECTED_ENTRY"));
    let plan = ImportPlan::preview(root).unwrap();
    let layout = plan.legacy().unwrap();
    assert!(layout.needs_authorization && layout.has_sealed_profiles);
    assert!(plan.records().is_empty() && plan.manifest().is_empty());
    let refs = layout.account_refs.as_ref().unwrap();
    assert_eq!(refs.len(), 2);
    assert_ne!(refs[0], refs[1]);
    assert!(
        refs.iter()
            .all(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    );
    let visible = json!([layout, plan.warnings(), plan.manifest(), plan.records()]).to_string();
    for forbidden in [first, second, "PROTECTED_ENTRY", "ai-profiles.json"] {
        assert!(!visible.contains(forbidden));
    }
    write(root, NAME, index("REPLACED_PROTECTED_ENTRY"));
    assert!(matches!(plan.verify(), Err(Error::Changed)));
    let newer = ImportPlan::preview(root).unwrap();
    assert_eq!(newer.legacy().unwrap().account_refs, layout.account_refs);
    let mut reversed = index("REPLACED_PROTECTED_ENTRY");
    reversed["items"].as_array_mut().unwrap().reverse();
    write(root, NAME, reversed);
    let reversed = ImportPlan::preview(root).unwrap();
    assert_eq!(
        reversed.legacy().unwrap().account_refs.as_ref().unwrap()[0],
        refs[1]
    );
    fs::remove_file(root.join(NAME)).unwrap();
    assert!(matches!(reversed.verify(), Err(Error::Changed)));
    for bad in [
        json!({"version":2,"items":[]}),
        json!({"version":1,"items":[{"id":first,"sealed":"X","private":true}]}),
        json!({"version":1,"items":[{"id":first,"sealed":"X"},{"id":first,"sealed":"Y"}]}),
        json!({"version":1,"items":[{"id":"DO_NOT_COPY","sealed":"X"}]}),
        json!({"version":1,"items":[{"id":first,"sealed":""}]}),
        json!({"version":1,"items":[{"id":first,"apiKey":"DO_NOT_COPY"}]}),
    ] {
        write(root, NAME, bad);
        let plan = ImportPlan::preview(root).unwrap();
        let layout = plan.legacy().unwrap();
        assert!(layout.account_refs.is_none() && layout.needs_authorization);
        assert!(
            !json!([layout, plan.warnings()])
                .to_string()
                .contains("DO_NOT_COPY")
        );
    }
}

#[test]
fn legacy_theme_colors_are_never_resolved_as_css_paths_or_urls() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    const REGISTRY: &str = "themes/_registry.json";
    let current = json!({
        "id":"current", "name":"青山",
        "path":"DO_NOT_COPY",
        "colors":{"frame":"rgb(27, 0, 89)", "toolbar":"#ffffff", "ntpLink":"rgb(3, 204, 255)"},
        "images":{"ntpBackground":"https://DO_NOT_COPY.test/1.jpg"}
    });
    let registry = |rows: Value| json!({"activeThemeId":"current", "themes":rows});
    write(root, REGISTRY, registry(json!([current])));
    write(
        root,
        "themes/_active.json",
        json!({"colors":{"frame":"#ffffff"}}),
    );
    let plan = ImportPlan::preview(root).unwrap();
    let layout = plan.legacy().unwrap();
    let palette = &layout.settings["themes"];
    assert_eq!(palette["current"], "青山");
    assert_eq!(palette["base_rgb"], 0x1b0059);
    assert_eq!(palette["accent_rgb"], 0x03ccff);
    assert!(
        !json!([layout, plan.warnings()])
            .to_string()
            .contains("DO_NOT_COPY")
    );
    let mut fallback = current.clone();
    fallback["colors"]["frame"] = json!("rgb(999,1,2)");
    fallback["colors"]["ntpLink"] = json!("rgb(1,2,3);url(https://DO_NOT_COPY.test/)");
    write(root, REGISTRY, registry(json!([fallback])));
    assert!(matches!(plan.verify(), Err(Error::Changed)));
    let plan = ImportPlan::preview(root).unwrap();
    let palette = &plan.legacy().unwrap().settings["themes"];
    assert_eq!(palette["base_rgb"], 0xffffff);
    assert!(palette["accent_rgb"].is_null());
    fallback["private"] = json!(true);
    for rows in [json!([current, current]), json!([fallback])] {
        write(root, REGISTRY, registry(rows));
        let plan = ImportPlan::preview(root).unwrap();
        let palette = &plan.legacy().unwrap().settings["themes"];
        assert!(palette["accent_rgb"].is_null() && palette["base_rgb"].is_null());
        assert_eq!(palette["current"], "");
    }
}

#[test]
fn legacy_theme_and_sleep_precedence_do_not_import_paths_or_private_tab_owners() {
    let src = tempdir().unwrap();
    let dir = src.path();
    let normal = "https://public.test/";
    write(
        dir,
        "browser-data/passwords.json",
        json!([{"url":"DO_NOT_COPY","encryptedPassword":"DO_NOT_COPY"}]),
    );
    write(
        dir,
        "themes/_registry.json",
        json!({"activeThemeId":"a","themes":[
            {"id":"a","name":"青山","path":"DO_NOT_COPY","images":{"themeFrame":"DO_NOT_COPY"}}
        ]}),
    );
    write(dir, "themes/_active.json", json!({"name":"DO_NOT_COPY"}));
    write(
        dir,
        "hibernation.json",
        json!({"enabled":true,"timeoutMinutes":45,"whitelist":["DO_NOT_COPY"]}),
    );
    write(
        dir,
        "browser-data/preferences.json",
        json!({"hibernation":{"enabled":false,"timeoutMinutes":90}}),
    );
    write(
        dir,
        "workspaces.json",
        json!({"workspaces":[
            {"id":"public","name":"可见","tabIds":["valid","duplicate","conflict"]},
            {"id":"second","name":"次要","tabIds":["duplicate"]},
            {"id":"hidden","name":"DO_NOT_COPY","incognito":true,"tabIds":["secret"]}
        ]}),
    );
    write(
        dir,
        "browser-data/session.json",
        json!({"version":4,"activeIndex":4,"tabs":[
            {"id":"secret","title":"DO_NOT_COPY","url":normal},
            {"id":"duplicate","title":"DO_NOT_COPY","url":normal},
            {"id":"conflict","workspaceId":"second","title":"DO_NOT_COPY","url":normal},
            {"id":"unknown","title":"DO_NOT_COPY","url":normal},
            {"id":"valid","title":"可见","url":normal}
        ]}),
    );
    let plan = ImportPlan::preview(dir).unwrap();
    let layout = plan.legacy().unwrap();
    assert!(layout.has_sealed_passwords && layout.needs_authorization);
    assert!(
        !plan
            .manifest()
            .iter()
            .any(|i| i.relative.contains("passwords") || i.relative.ends_with("_active.json"))
    );
    assert_eq!(layout.tabs.len(), 1);
    assert_eq!(layout.tabs[0].workspace, "public");
    assert_eq!(layout.active_tab, Some(0));
    assert_eq!(layout.settings["themes"]["current"], "青山");
    assert_eq!(layout.settings["hibernation"]["timeoutMinutes"], 45);
    assert_eq!(layout.settings["hibernation"]["exceptions"], 1);
    assert!(
        !json!([layout, plan.records(), plan.warnings()])
            .to_string()
            .contains("DO_NOT_COPY")
    );
    write(
        dir,
        "browser-data/preferences.json",
        json!({
            "_legacyHibernationMigrated":true, "hibernation":{"enabled":false,"timeoutMinutes":90}
        }),
    );
    assert!(matches!(plan.verify(), Err(Error::Changed)));
    let current = ImportPlan::preview(dir).unwrap();
    assert_eq!(
        current.legacy().unwrap().settings["hibernation"]["timeoutMinutes"],
        90
    );
    write(
        dir,
        "themes/_registry.json",
        json!({"activeThemeId":"b","themes":[]}),
    );
    assert!(matches!(current.verify(), Err(Error::Changed)));
}

#[test]
fn completed_download_never_trusts_legacy_paths_or_weak_metadata() {
    use sha2::{Digest, Sha256};
    let source = tempdir().unwrap();
    let files = tempdir().unwrap();
    let expected = format!("{:x}", Sha256::digest(b"correct"));
    let target = files.path().join("changed.bin");
    write(
        source.path(),
        "downloads.json",
        json!([
            {"id":"dl_123_1","status":"completed","filename":"first.bin","totalSize":7,
            "downloadedSize":7,"savePath":"NEVER_READ","validator":"NEVER_READ",
            "url":"https://files.test/complete"},
            {"id":"dl_123_2","status":"completed","filename":"changed.bin","totalSize":3,
             "downloadedSize":7,"url":"https://files.test/conflict"},
            {"id":"dl_123_3","status":"paused","filename":"partial.bin","totalSize":10,
             "downloadedSize":7,"url":"https://files.test/incomplete"}
        ]),
    );
    write(
        source.path(),
        "browser-data/downloads.json",
        json!([
            {"id":"missing","state":"completed","filename":"unknown.bin","totalBytes":0,
             "receivedBytes":0,"savePath":"NEVER_READ","url":"https://files.test/unknown"}
        ]),
    );
    let plan = ImportPlan::preview(source.path()).unwrap();
    assert_eq!(plan.completed_sizes(0), Some((0, 0)));
    assert_eq!(plan.completed_sizes(1), Some((7, 7)));
    assert_eq!(plan.completed_sizes(2), Some((3, 7)));
    assert_eq!(plan.completed_sizes(3), None);
    assert!(plan.check_completed_file(S, 1, &target, None).is_err());
    fs::write(&target, b"too short").unwrap();
    let check = |index, digest| plan.check_completed_file(S, index, &target, digest);
    assert!(check(3, None).is_err());
    assert!(check(1, Some("not sha256")).is_err());
    let short = check(1, Some(&expected)).unwrap();
    assert_eq!(short.size_matches, Some(false));
    assert_eq!(short.digest_matches, Some(false));
    fs::write(&target, b"invalid").unwrap();
    let wrong = check(1, Some(&expected)).unwrap();
    assert_eq!(wrong.size_matches, Some(true));
    assert_eq!(wrong.digest_matches, Some(false));
    assert!(wrong.filename_changed);
    fs::write(&target, b"correct").unwrap();
    assert_eq!(check(1, None).unwrap().digest_matches, None);
    assert_eq!(check(0, Some(&expected)).unwrap().size_matches, None);
    assert!(check(2, Some(&expected)).unwrap().inconsistent);
    let upper = expected.to_ascii_uppercase();
    let ok = check(1, Some(&upper)).unwrap();
    assert_eq!(ok.size_matches, Some(true));
    assert_eq!(ok.digest_matches, Some(true));
    assert_eq!(ok.sha256, expected);
    let json = serde_json::to_string(&ok).unwrap();
    assert!(!json.contains("NEVER_READ") && !json.contains(&files.path().display().to_string()));
    write(source.path(), "downloads.json", json!([]));
    assert!(matches!(check(1, None), Err(Error::Changed)));
    assert_eq!(fs::read(&target).unwrap(), b"correct");
}

#[test]
fn migration_services_are_bounded_metadata_and_private_sections_remain_hidden() {
    let origin = tempdir().unwrap();
    let d = origin.path();
    write(
        d,
        "browser-data/preferences.json",
        json!({
            "_encryptedAiKey":"DO_NOT_COPY","_encryptedSubscription":"DO_NOT_COPY",
            "proxy":{"mixedPort":17890,"apiPort":19090,"enabled":true,"autoStart":false,"secret":"DO_NOT_COPY"},
            "ai":{"enabled":true,"model":"DO_NOT_COPY","baseUrl":"https://DO_NOT_COPY","temperature":0.5,
                "stream":true,"searchMode":"none","maxInputChars":12000},
            "personal":{"layouts":[{"private":true,"name":"DO_NOT_COPY"},{"name":"工作"}],
                "layout":{"private":true,"name":"DO_NOT_COPY"},
                "gestures":{"excluded":true,"R":"DO_NOT_COPY"}},
            "workspace":{"private":true,"tabLayout":"DO_NOT_COPY"},
            "hibernation":{"temporary":true,"enabled":true,"whitelist":["DO_NOT_COPY"]},
            "downloader":{"private":true,"type":"DO_NOT_COPY"},
            "toolbar":{"excluded":true,"downloadsButton":true}
        }),
    );
    write(
        d,
        "web-panels.json",
        json!({"private":true,"panels":[{"name":"DO_NOT_COPY","url":"https://e.test"}]}),
    );
    write(
        d,
        "extension-registry.json",
        json!([{"id":"DO_NOT_COPY","incognito":true},{"id":"normally-visible"}]),
    );
    write(
        d,
        "userscripts/scripts.json",
        json!({"DO_NOT_COPY":{"temporary":true},"public":{}}),
    );
    write(
        d,
        "zhi-home-export.json",
        json!({"zhi-commands":{"private":true,"custom":[{"name":"DO_NOT_COPY","type":"quick","target":"https://e.test"}]}}),
    );
    let plan = ImportPlan::preview(d).unwrap();
    let layout = plan.legacy().unwrap();
    assert!(
        !serde_json::to_string(layout)
            .unwrap()
            .contains("DO_NOT_COPY")
    );
    assert_eq!(layout.other_layouts.len(), 1);
    assert!(layout.panels.is_empty() && layout.commands.is_empty());
    assert_eq!(layout.script_ids, ["public"]);
    assert_eq!(layout.extension_ids, ["normally-visible"]);
    assert!(layout.settings["toolbar"]["downloadsButton"].is_null());
    assert!(layout.settings["hibernation"].is_null());
    assert!(layout.needs_authorization);
    let proxy = &layout.settings["proxy"];
    assert_eq!(proxy["mixedPort"], 17890);
    assert_eq!(proxy["apiPort"], 19090);
    assert_eq!(proxy["enabled"], true);
    assert_eq!(proxy["autoStart"], false);
    assert_eq!(proxy["subscription"], true);
    assert_eq!(proxy["controller"], true);
    let ai = &layout.settings["ai"];
    assert_eq!(ai["key"], true);
    assert_eq!(ai["endpoint"], true);
    assert_eq!(ai["model"], true);
    assert_eq!(ai["temperature"], 0.5);
    assert_eq!(ai["maxInputChars"], 12000);
    assert_eq!(ai["searchMode"], "none");
    write(
        d,
        "browser-data/preferences.json",
        json!({
            "proxy":{"apiPort":"DO_NOT_COPY","mixedPort":0,"enabled":"DO_NOT_COPY","autoStart":"DO_NOT_COPY"},
            "ai":{"temperature":999,"maxInputChars":99999999,"searchMode":"DO_NOT_COPY"}
        }),
    );
    let invalid = ImportPlan::preview(d).unwrap();
    let prefs = &invalid.legacy().unwrap().settings;
    assert!(prefs["proxy"]["apiPort"].is_null() && prefs["proxy"]["mixedPort"].is_null());
    assert!(prefs["ai"]["temperature"].is_null() && prefs["ai"]["maxInputChars"].is_null());
    assert!(!prefs.to_string().contains("DO_NOT_COPY"));
    write(
        d,
        "browser-data/preferences.json",
        json!({
            "_encryptedAiKey":"DO_NOT_COPY","_encryptedProxy":"DO_NOT_COPY",
            "proxy":{"private":true,"apiPort":19090},"ai":{"private":true,"temperature":0.4}
        }),
    );
    let private = ImportPlan::preview(d).unwrap();
    let prefs = &private.legacy().unwrap().settings;
    assert!(prefs["ai"].is_null() && prefs["proxy"].is_null());
    assert!(!private.legacy().unwrap().needs_authorization);
}

#[test]
fn rules_preserve_only_explicit_v1_candidates_and_never_prior_authority() {
    let source = tempdir().unwrap();
    let file = "browser-data/personal-rules.json";
    let mut v = json!({"version":1,"paused":false,"items":[
        {"id":"a","kind":"zoom","enabled":true,"match":"one.test","value":"110"},
        {"id":"b","kind":"completed","enabled":false,"match":"bin,zip","value":"notify"},
        {"id":"c","kind":"script","enabled":true,"match":"one.test","value":"DO_NOT_COPY"},
        {"id":"d","kind":"folder","enabled":true,"match":"bin","value":"C:\\DO_NOT_COPY"},
        {"id":"e","kind":"route","enabled":true,"match":"two.test","value":"DO_NOT_COPY"},
        {"id":"f","kind":"chain","enabled":true,"match":"*","value":"DO_NOT_COPY"},
        {"id":"g","kind":"zoom","enabled":true,"match":"https://DO_NOT_COPY","value":"110"}
    ]});
    let read = |v: &serde_json::Value| {
        write(source.path(), file, v.clone());
        let plan = ImportPlan::preview(source.path()).unwrap();
        let items = &plan.legacy().unwrap().rules;
        assert!(
            !serde_json::to_string(items)
                .unwrap()
                .contains("DO_NOT_COPY")
        );
        assert!(
            items
                .iter()
                .all(|r| r.get("enabled").is_none() && r.get("id").is_none())
        );
        items.clone()
    };
    let rules = read(&v);
    assert_eq!(rules.len(), 7);
    assert_eq!(rules[0]["was_active"], true);
    assert_eq!(rules[1]["was_active"], false);
    assert_eq!(rules[0]["kind"], "zoom");
    assert!(rules[2..].iter().all(|item| item["blocked"].is_string()));
    v["paused"] = json!(true);
    assert_eq!(read(&v)[0]["was_active"], false);
    v["items"][0]["private"] = json!(true);
    assert!(read(&v).iter().all(|row| row["blocked"].is_string()));
    v["items"][0].as_object_mut().unwrap().remove("private");
    v["version"] = json!(2);
    assert!(read(&v).is_empty());
    v["version"] = json!(1);
    v["items"][1]["id"] = json!("a");
    assert!(read(&v).is_empty());
}

#[test]
fn legacy_parts_use_only_reconstructed_relative_paths_and_recheck_missing_files() {
    let src = tempdir().unwrap();
    let root = src.path();
    let dir = root.join("download_temp/dl_123_abc-4");
    fs::create_dir_all(&dir).unwrap();
    let a = dir.join("chunk_0.tmp");
    let b = dir.join("chunk_1.tmp");
    fs::write(&a, b"abc").unwrap();
    write(
        root,
        "downloads.json",
        json!([
            {"id":"dl_123_abc-4","status":"paused","filename":"file.bin","url":"https://files.test/item",
             "threads":2,"supportsRange":true,"totalSize":6,"downloadedSize":3,"savePath":"DO_NOT_COPY",
             "validator":"DO_NOT_COPY","chunks":[{"index":0,"tempPath":"DO_NOT_COPY"}]},
            {"id":"dl_1_../outside","filename":"legacy.bin","status":"paused","totalSize":3},
            {"id":"dl_2_private","private":true,"filename":"private.bin","status":"paused","totalSize":3}
        ]),
    );
    write(
        root,
        "browser-data/download-sites.json",
        json!([
            ["SITE.test", "DO_NOT_COPY"],
            ["https://example.test/?auth=DO_NOT_COPY", "DO_NOT_COPY"]
        ]),
    );
    let old = ImportPlan::preview(root).unwrap();
    assert_eq!(old.legacy().unwrap().download_sites, ["site.test"]);
    assert_eq!(old.legacy_parts().len(), 2);
    assert_eq!(old.legacy_parts()[0].status, zhi_data::PartStatus::Checked);
    assert_eq!(old.legacy_parts()[0].sha256.as_ref().unwrap().len(), 64);
    assert_eq!(old.legacy_parts()[1].status, zhi_data::PartStatus::Missing);
    let visible = json!([
        old.legacy_parts(),
        old.records(),
        old.legacy(),
        old.warnings()
    ])
    .to_string();
    assert!(!visible.contains("DO_NOT_COPY"));
    fs::write(&b, b"hi").unwrap();
    assert!(matches!(old.verify(), Err(Error::Changed)));
    let current = ImportPlan::preview(root).unwrap();
    assert_eq!(
        current.legacy_parts()[1].status,
        zhi_data::PartStatus::Partial
    );
    fs::write(&a, b"xyz").unwrap();
    let (_dir, mut db) = store();
    assert!(matches!(db.import(S, &current, &[0]), Err(Error::Changed)));
    assert_eq!(db.totals(S).unwrap().records, 0);
    let updated = ImportPlan::preview(root).unwrap();
    assert_eq!(db.import(S, &updated, &[0]).unwrap().inserted, 1);
    assert_eq!(fs::read(a).unwrap(), b"xyz");
    assert_eq!(fs::read(b).unwrap(), b"hi");
}

#[test]
fn approved_selection_rechecks_both_directions_and_keeps_manually_edited_copy() {
    let src = tempdir().unwrap();
    let root = src.path();
    let notes = |body: &str| json!([{"id":"note-1","content":body,"title":"真实标题","updatedAt":1700000000123i64}]);
    write(root, "quick-notes.json", notes("旧版一"));
    write(
        root,
        "browser-data/bookmarks.json",
        json!([{"title":"站点","url":"https://site.test"}]),
    );
    let (_dir, mut db) = store();
    let plan = ImportPlan::preview(root).unwrap();
    let review = db.review_import(S, &plan, &[1, 0, 1]).unwrap();
    assert_eq!((review.selected, review.eligible), (2, 2));
    assert!(matches!(
        db.import_approved(OTHER, &plan, &[0, 1], &review),
        Err(Error::Changed)
    ));
    assert!(matches!(
        db.import_approved(S, &plan, &[1], &review),
        Err(Error::Changed)
    ));
    db.exclude_site(S, "site.test", true).unwrap();
    assert!(matches!(
        db.import_approved(S, &plan, &[0, 1], &review),
        Err(Error::Changed)
    ));
    let review = db.review_import(S, &plan, &[0, 1]).unwrap();
    assert_eq!((review.eligible, review.excluded), (1, 1));
    let report = db.import_approved(S, &plan, &[1, 0], &review).unwrap();
    assert_eq!(report.seal, review.seal);
    assert_eq!((report.inserted, report.excluded), (1, 1));
    let mut note = db
        .search(S, Some(Kind::Note), "旧版一", 1)
        .unwrap()
        .remove(0);
    note.body = "在 5.0 的修改".into();
    db.save(&note).unwrap();
    write(root, "quick-notes.json", notes("旧版二"));
    assert!(matches!(plan.verify(), Err(Error::Changed)));
    let current = ImportPlan::preview(root).unwrap();
    let preview = db.review_import(S, &current, &[0, 1]).unwrap();
    assert_eq!(
        (preview.eligible, preview.duplicates, preview.different),
        (0, 1, 1)
    );
    assert_eq!(
        db.import_approved(S, &current, &[0, 1], &preview)
            .unwrap()
            .inserted,
        0
    );
    assert_eq!(db.get(S, note.id).unwrap().unwrap().body, "在 5.0 的修改");
    assert_eq!(db.import(OTHER, &current, &[1]).unwrap().inserted, 1);
}

fn history(dir: &Path) -> Connection {
    let base = dir.join("browser-data");
    fs::create_dir(&base).unwrap();
    let db = Connection::open(base.join("history.sqlite")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL;PRAGMA wal_autocheckpoint=0; PRAGMA user_version=1;
        CREATE TABLE visits(seq INTEGER PRIMARY KEY, id TEXT UNIQUE NOT NULL,url TEXT NOT NULL,title TEXT NOT NULL,visitedAt INTEGER NOT NULL,favicon TEXT NOT NULL);
        CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
        INSERT INTO meta VALUES('clean','no');
        INSERT INTO visits VALUES(1,'a','https://a.test/1','已确认',19,'');
        PRAGMA wal_checkpoint(TRUNCATE);
        INSERT INTO visits VALUES(2,'b','https://b.test/2','在 WAL 中',26,'');").unwrap();
    db
}

#[test]
fn committed_wal_only_refuses_downgrade_fallback_future_and_double_damage() {
    let src = tempdir().unwrap();
    let dir = src.path();
    let old = history(dir);
    old.execute_batch("BEGIN;INSERT INTO visits VALUES(3,'c','https://c.test/3','未提交',40,'');")
        .unwrap();
    write(
        dir,
        "browser-data/history.json",
        json!([{"id":"d","url":"https://deleted.test/","visitedAt":30}]),
    );
    let plan = ImportPlan::preview(dir).unwrap();
    assert_eq!(plan.records().len(), 2);
    assert_eq!(plan.records()[0].title, "在 WAL 中");
    assert!(plan.records().iter().all(|v| v.kind == Kind::History));
    let (_dst, mut db) = store();
    let all = [0, 1];
    assert_eq!(db.import(S, &plan, &all).unwrap().inserted, 2);
    assert_eq!(db.clear_history(S).unwrap(), 2);
    assert_eq!(db.import(S, &plan, &all).unwrap().removed, 2);
    old.execute_batch("COMMIT;").unwrap();
    assert!(matches!(db.import(S, &plan, &all), Err(Error::Changed)));
    let newer = ImportPlan::preview(dir).unwrap();
    assert_eq!(newer.records().len(), 3);
    assert_eq!(db.import(S, &newer, &[0, 1, 2]).unwrap().inserted, 1);
    old.execute_batch("UPDATE meta SET value='yes' WHERE key='clean';")
        .unwrap();
    let conflict = ImportPlan::preview(dir).unwrap();
    assert_eq!(conflict.records().len(), 0);
    assert_eq!(conflict.skipped(), 1);
    old.execute_batch("PRAGMA user_version=999").unwrap();
    assert!(matches!(ImportPlan::preview(dir), Err(Error::Future)));
    drop(old);
    let damaged = dir.join("browser-data/history.sqlite");
    fs::write(&damaged, b"corrupt").unwrap();
    assert!(matches!(ImportPlan::preview(dir), Err(Error::Damaged)));
    fs::write(dir.join("browser-data/history.json"), b"invalid json").unwrap();
    assert!(matches!(ImportPlan::preview(dir), Err(Error::Damaged)));
    assert_eq!(fs::read(&damaged).unwrap(), b"corrupt");
}

#[test]
fn corrupt_home_segment_does_not_enable_fallback_or_default_overrides() {
    let dir = tempdir().unwrap();
    write(dir.path(), "browser-data/bookmarks.json", json!([]));
    write(
        dir.path(),
        "zhi-home-export.json",
        json!({"zhi.ui.visualMode":"elegant"}),
    );
    let db = dir.path().join("Local Storage/leveldb");
    fs::create_dir_all(&db).unwrap();
    fs::write(db.join("CURRENT"), b"..\\not-the-database\n").unwrap();
    fs::write(
        dir.path().join("browser-data/preferences.json"),
        b"malformed",
    )
    .unwrap();
    let plan = ImportPlan::preview(dir.path()).unwrap();
    assert_eq!(plan.skipped(), 2);
    assert!(plan.legacy().unwrap().previous_style.is_empty());
    assert!(plan.legacy().unwrap().layout.is_null());
}
