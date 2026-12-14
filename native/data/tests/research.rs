use rusqlite::Connection;
use serde_json::json;
use tempfile::tempdir;
use zhi_data::{Capture, CitationState, Error, Kind, Record, Reference, Result, Scope, Store};

const A: Scope = Scope {
    workspace: 12,
    environment: 1,
};
const B: Scope = Scope {
    workspace: 23,
    environment: 2,
};

fn capture() -> Capture {
    Capture::from_event(
        A,
        22,
        39,
        &json!({
            "ok":true,"title":"甲 & <b>标题</b>","url":"https://docs.example.test/info",
            "selection":"80 元","scroll":381,"text":"旧款 80 元\r\n\n🌨️ 新款 90 元\n不应跨环境复制",
            "links":[{"title":"说明","url":"https://docs.example.test/"},
                     {"title":"机密","url":"https://private.test/?signature=hidden"}],
            "tables":[[["甲|乙","丙"],["=1+1","89"]]]
        }),
    )
    .unwrap()
}
fn reference(src: &Record, line: usize, text: &str) -> Reference {
    Reference {
        source: src.id,
        version: src.version,
        line,
        quote: text.into(),
        occurrence: 0,
    }
}

#[test]
fn markdown_is_scoped_current_inert_and_no_clobber_after_deletion() -> Result<()> {
    let dir = tempdir()?;
    let mut db = Store::open(dir.path())?;
    let src = db.save(&capture().source()?)?;
    let mut note = db.compose_note(
        A,
        "标题\n# <script>正文</script>",
        "结论\n![x](file:///unsafe)",
        &[reference(&src, 0, "80 元")],
    )?;
    let path = dir.path().join("核对.md");
    assert!(db.export_markdown(B, note.id, note.version, &path).is_err());
    assert!(
        db.export_markdown(A, note.id, note.version, &path.with_extension("html"))
            .is_err()
    );
    assert!(!path.exists());
    db.export_markdown(A, note.id, note.version, &path)?;
    let text = std::fs::read_to_string(&path)?;
    assert!(text.contains("结论") && text.contains("> 80 元") && text.contains("原文一致"));
    assert!(text.contains("https://docs.example.test/info"));
    assert!(!text.contains("新款") && !text.contains("<script>") && !text.contains("\n# "));
    assert!(!text.contains("![x]") && text.contains(r"\!\[x\]"));
    assert!(db.export_markdown(A, note.id, note.version, &path).is_err());
    assert_eq!(std::fs::read_to_string(&path)?, text);
    let next = dir.path().join("新资料.MD");
    let prev = note.version;
    note.body = "变更".into();
    let note = db.save(&note)?;
    assert!(db.export_markdown(A, note.id, prev, &next).is_err());
    assert!(!next.exists());
    db.delete(A, src.id, src.version)?;
    db.export_markdown(A, note.id, note.version, &next)?;
    let text = std::fs::read_to_string(&next)?;
    assert!(text.contains("原资料已移除") && text.contains("变更"));
    assert!(!text.contains("80 元") && !text.contains("结论") && !text.contains("example.test"));
    db.delete(A, note.id, note.version)?;
    let dead = dir.path().join("dead.md");
    assert!(db.export_markdown(A, note.id, note.version, &dead).is_err());
    assert!(!dead.exists());
    Ok(())
}

#[test]
fn capture_binding_privacy_truncation_and_non_network_formats() -> Result<()> {
    let mut data =
        json!({"ok":true,"title":"网页","text":"字".repeat(360000),"url":"https://e.test/"});
    let mut page = Capture::from_event(A, 1, 2, &data)?;
    assert!(page.truncated);
    assert!(page.text.len() <= 1024 * 1024);
    assert!(page.verify(A, 1, 3).is_err());
    assert!(page.verify(B, 1, 2).is_err());
    page.text.push_str("changed");
    assert!(matches!(page.source(), Err(Error::Changed)));
    data["text"] = "".into();
    assert!(Capture::from_event(A, 1, 2, &data).is_err());
    data["text"] = "allowed".into();
    data["sensitive"] = true.into();
    assert!(matches!(
        Capture::from_event(A, 1, 2, &data),
        Err(Error::Denied)
    ));
    data["sensitive"] = false.into();
    data["url"] = "https://e.test/?token=fake".into();
    assert!(matches!(
        Capture::from_event(A, 1, 2, &data),
        Err(Error::Denied)
    ));
    let page = capture();
    assert!(page.truncated);
    assert_eq!(page.links.len(), 1);
    assert!(page.csv(0)?.contains("\"'=1+1\""));
    assert!(page.markdown().contains("甲\\|乙"));
    assert!(!page.markdown().contains("<b>"));
    assert!(!page.markdown().contains("signature"));
    let excerpt = page.excerpt()?;
    assert_eq!(excerpt.body, "80 元");
    assert!(!serde_json::to_string(&excerpt)?.contains("新款"));
    Ok(())
}

#[test]
fn page_attribution_is_inert_bounded_and_bound_to_the_body() -> Result<()> {
    let mut event = json!({"ok":true,"url":"https://docs.test/source","text":"原文第一段",
        "selection":"第一段","author":"  文  雪\n\u{202e}<script>[x](y)\t "});
    let mut page = Capture::from_event(A, 2, 3, &event)?;
    assert_eq!(page.author, "文 雪 <script>[x](y)");
    assert!(
        page.markdown()
            .contains("作者 · 文 雪 &lt;script&gt;\\[x\\]\\(y\\)")
    );
    assert!(!page.markdown().contains("<script>"));
    let dir = tempdir()?;
    let mut store = Store::open(dir.path())?;
    let source = store.save(&page.source()?)?;
    let excerpt = store.save(&page.excerpt()?)?;
    assert_eq!(source.body, "原文第一段");
    assert_eq!(excerpt.body, "第一段");
    assert_eq!(excerpt.captured_author(), page.author);
    drop(store);
    let mut store = Store::open(dir.path())?;
    assert_eq!(
        store.get(A, source.id)?.unwrap().captured_author(),
        page.author
    );
    let edited = store.save(&Record {
        body: "修改了正文".into(),
        ..source
    })?;
    assert!(edited.captured_author().is_empty());
    assert!(capture().source()?.captured_author().is_empty());
    page.author.push('字');
    assert!(matches!(page.verify(A, 2, 3), Err(Error::Changed)));
    event["author"] = "原文".repeat(200).into();
    let clipped = Capture::from_event(A, 2, 3, &event)?;
    assert!(clipped.truncated && clipped.author.len() <= 512);
    event["text"] = "".into();
    assert!(Capture::from_event(A, 2, 3, &event)?.author.is_empty());
    Ok(())
}

#[test]
fn versions_move_change_cite_recover_and_remove_source() -> Result<()> {
    let dir = tempdir()?;
    let mut db = Store::open(dir.path())?;
    let original = db.save(&capture().source()?)?;
    let text = original.passages();
    assert_eq!(text[1].line, 2);
    assert_eq!(&original.body[text[1].start..text[1].end], "🌨️ 新款 90 元");
    let a = reference(&original, 0, "80 元");
    let b = reference(&original, 1, "90 元");
    assert!(
        db.compose_note(
            A,
            "断言",
            "甲\n乙",
            &[a.clone(), reference(&original, 1, "没有原文")]
        )
        .is_err()
    );
    assert_eq!(db.totals(A)?.notes, 0);
    let mut note = db.compose_note(A, "价格对照", "甲\n乙", &[a.clone(), b])?;
    let id = db.cite(A, note.id, note.version, &a)?;
    let cites = db.citations(A, note.id)?;
    assert_eq!(cites.len(), 2);
    assert_eq!(cites[0].id, id);
    assert!(db.citations(B, note.id).is_err());
    let mut other = db.save(&Record {
        scope: B,
        kind: Kind::Note,
        body: "丙".into(),
        ..Default::default()
    })?;
    assert!(db.cite(B, other.id, other.version, &a).is_err());
    let mut updated = original.clone();
    updated.body = "新增一段\n旧款 80 元\n\n🌨️ 新款 100 元\n不应跨环境复制".into();
    updated = db.save(&updated)?;
    assert_ne!(updated.digest(), original.digest());
    let delta = db.compare(A, updated.id, 1, 2)?;
    assert_eq!(delta.removed.len(), 1);
    assert_eq!(delta.removed[0].line, 2);
    assert_eq!(delta.added.len(), 2);
    let cites = db.citations(A, note.id)?;
    assert_eq!(cites[0].state, CitationState::Moved);
    assert_eq!(cites[0].new_line, Some(1));
    assert_eq!(cites[1].state, CitationState::Changed);
    assert_eq!(cites[1].quote, "90 元");
    assert_eq!(cites[1].conclusion, "乙");
    note.body = "引言\n甲\n乙（待复核）".into();
    note = db.save(&note)?;
    drop(db);
    let mut db = Store::open(dir.path())?;
    db.rebuild_index()?;
    let cites = db.citations(A, note.id)?;
    assert_eq!(cites[0].line, 1);
    assert!(!cites[0].conclusion_changed);
    assert!(cites[1].conclusion_changed);
    assert_eq!(db.prior_matches(A, "90 元", 100)?, [(updated.id, 1)]);
    assert!(db.prior_matches(B, "90 元", 100)?.is_empty());
    assert_eq!(db.version(A, updated.id, 1)?, Some(original));
    db.begin_delete(A, updated.id, updated.version)?;
    assert!(db.version(A, updated.id, 1)?.is_none());
    assert!(db.prior_matches(A, "90 元", 100)?.is_empty());
    for c in db.citations(A, note.id)? {
        assert_eq!(c.state, CitationState::Missing);
        assert!(c.quote.is_empty() && c.url.is_empty() && c.source.is_none());
    }
    db.finish_cleanup()?;
    other.body = "未受影响".into();
    db.save(&other)?;
    Ok(())
}

#[test]
fn preview_cannot_be_replayed_across_an_edit_exclusion_profile_or_permission_cycle() -> Result<()> {
    let data = tempdir()?;
    let other = tempdir()?;
    let mut db = Store::open(data.path())?;
    let mut unconnected = Store::open(other.path())?;
    let mut source = capture().source()?;
    source
        .body
        .push_str("\nhttps://research.test/item?token=omitted");
    let src = db.save(&source)?;
    let target = unconnected.save(&source)?;
    assert_eq!((src.id, src.version), (target.id, target.version));
    let quote = reference(&src, 0, "旧款 80 元");
    let preview = db.preview_share(A, B, &quote, true)?;
    assert!(preview.matches(&src, "旧款 80 元"));
    assert!(!preview.matches(&src, "80 元"));
    assert!(!preview.matches(
        &Record {
            scope: B,
            ..src.clone()
        },
        "旧款 80 元"
    ));
    assert!(matches!(
        unconnected.confirm_share(preview, B, true, true),
        Err(Error::Changed)
    ));
    let url = "https://research.test/item?token=omitted";
    let signed = db.preview_share(A, B, &reference(&src, 0, url), true)?;
    assert!(signed.matches(&src, url));
    assert!(!signed.matches(&src, "https://research.test/item"));
    let old = db.preview_share(A, B, &quote, true)?;
    db.exclude_site(A, "docs.example.test", true)?;
    assert!(matches!(
        db.preview_share(A, B, &quote, true),
        Err(Error::Denied)
    ));
    assert!(matches!(
        db.confirm_share(signed, B, true, true),
        Err(Error::Denied)
    ));
    db.exclude_site(A, "docs.example.test", false)?;
    assert!(matches!(
        db.confirm_share(old, B, true, true),
        Err(Error::Changed)
    ));
    let stale = db.preview_share(A, B, &quote, true)?;
    let review = db.history_review(A, "", 0)?;
    assert!(review.share_allowed && db.share_allowed(A)?);
    db.set_share_allowed_at(A, false, review.share_revision)?;
    assert!(!db.share_allowed(A)? && db.share_allowed(B)?);
    assert!(matches!(
        db.preview_share(A, B, &quote, true),
        Err(Error::Denied)
    ));
    assert!(matches!(
        db.set_share_allowed_at(A, true, review.share_revision),
        Err(Error::Conflict)
    ));
    let copy = other.path().join("checks");
    std::fs::create_dir(&copy)?;
    db.backup(copy.join("library.sqlite3"))?;
    assert!(!Store::read_only(&copy)?.share_allowed(A)?);
    drop(db);
    let mut db = Store::open(data.path())?;
    assert!(!db.share_allowed(A)?);
    db.set_share_allowed(A, true)?;
    assert!(db.share_allowed(A)?);
    assert!(matches!(
        db.confirm_share(stale, B, true, true),
        Err(Error::Changed)
    ));
    assert_eq!(db.totals(B)?.records, 0);
    let outgoing = db.preview_share(A, B, &quote, true)?;
    let suspended = db.preview_share(A, B, &quote, true)?;
    db.set_share_allowed(B, false)?;
    assert!(db.share_allowed(A)? && !db.share_allowed(B)?);
    assert!(matches!(
        db.preview_share(A, B, &quote, true),
        Err(Error::Denied)
    ));
    assert!(matches!(
        db.confirm_share(outgoing, B, true, true),
        Err(Error::Denied)
    ));
    db.set_share_allowed(B, true)?;
    assert!(matches!(
        db.confirm_share(suspended, B, true, true),
        Err(Error::Changed)
    ));
    assert_eq!(db.totals(B)?.records, 0);
    let current = db.preview_share(A, B, &reference(&src, 0, "80 元"), true)?;
    let excerpt = db.confirm_share(current, B, true, true)?;
    assert_eq!(excerpt.body, "80 元");
    assert!(excerpt.url.is_empty());
    db.set_share_allowed(A, false)?;
    assert_eq!(db.get(B, excerpt.id)?.unwrap().body, "80 元");
    assert!(
        db.set_share_allowed(
            Scope {
                workspace: 0,
                environment: 1
            },
            false
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn explicit_readonly_transfer_is_single_use_and_selectively_removable() -> Result<()> {
    let dir = tempdir()?;
    let mut db = Store::open(dir.path())?;
    let mut src = capture().source()?;
    src.body
        .push_str("\nhttps://research.test/item?token=hidden#private");
    let mut src = db.save(&src)?;
    let quote = reference(&src, 0, "80 元");
    assert!(db.preview_share(A, B, &quote, false).is_err());
    let p = db.preview_share(A, B, &quote, true)?;
    assert!(db.confirm_share(p, B, false, true).is_err());
    let p = db.preview_share(A, B, &quote, true)?;
    assert!(db.confirm_share(p, A, true, true).is_err());
    let stale = db.preview_share(A, B, &quote, true)?;
    src.title = "修订".into();
    src = db.save(&src)?;
    assert!(db.confirm_share(stale, B, true, true).is_err());
    let p = db.preview_share(
        A,
        B,
        &reference(&src, 0, "https://research.test/item?token=hidden#private"),
        true,
    )?;
    assert_eq!(p.text(), "https://research.test/item");
    let first = db.confirm_share(p, B, true, true)?;
    let p = db.preview_share(A, B, &reference(&src, 0, "80 元"), true)?;
    let mut keep = db.confirm_share(p, B, true, true)?;
    assert!(keep.url.is_empty() && keep.anchor.is_empty());
    assert_eq!((keep.tab, keep.document), (0, 0));
    keep.body = "修改".into();
    assert!(matches!(db.save(&keep), Err(Error::Denied)));
    let deletion = db.deletion_preview(A, src.id, src.version)?;
    assert_eq!(deletion.copies().len(), 2);
    assert_eq!(deletion.revisions(), 1);
    let approved = deletion.copies()[0].clone();
    assert_eq!(db.apply_deletion(deletion, &[approved])?, 2);
    assert!(db.get(B, first.id)?.is_none());
    assert_eq!(db.get(B, keep.id)?.unwrap().body, "80 元");
    assert!(db.search(B, None, "不应跨环境复制", 10)?.is_empty());
    assert!(db.search(B, None, "hidden", 10)?.is_empty());
    Ok(())
}

#[test]
fn v1_schema_addition_is_atomic_and_backward_baseline_is_intact() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("library.sqlite3");
    let db = Connection::open(&path)?;
    db.execute_batch(include_str!("../src/schema.sql"))?;
    drop(db);
    let mut store = Store::open(dir.path())?;
    store.save(&capture().source()?)?;
    drop(store);
    let db = Connection::open(&path)?;
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))?,
        2
    );
    Ok(())
}
