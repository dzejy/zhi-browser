//! All file fixtures live under the isolated QA tree and contain invented data.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{collections::BTreeMap, fs, path::PathBuf};

pub(super) fn fixture() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("tmp/v5/cef/site-unit");
    fs::create_dir_all(&root).unwrap();
    let mut salt = [0; 8];
    getrandom::fill(&mut salt).unwrap();
    let path = root.join(format!("{:016x}", u64::from_le_bytes(salt)));
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn pending_vault_removal_hides_only_the_selected_record_and_rolls_back_on_error() {
    let mut sites = Sites::default();
    for (env, id) in [(1, 7), (1, 8), (2, 9)] {
        sites.book.policy_mut(env).credentials.push(vault::Entry {
            id,
            origin: "https://fixture.example".into(),
            label: format!("entry-{id}"),
            sealed: String::new(),
        });
    }
    let ids = |sites: &Sites, env| sites.vault_entries(env).map(|v| v.id).collect::<Vec<_>>();
    sites.saving = Some(Saving {
        job: std::thread::spawn(|| Err("simulated write failure".into())),
        window: 1,
        env: 1,
        after: Saved::RemoveAccount(7),
        message: String::new(),
    });
    assert_eq!(ids(&sites, 1), [8]);
    assert_eq!(ids(&sites, 2), [9]);
    assert!(sites.saving.take().unwrap().job.join().unwrap().is_err());
    assert_eq!(ids(&sites, 1), [7, 8]);
}

#[test]
fn web_colors_follow_exact_origin_without_affecting_shell_or_neighbor() {
    let mut book = Book::default();
    let a = "https://reading.example";
    let b = "https://reading.example:8443";
    assert!(!book.dark(1, a));
    book.policy_mut(1).dark = true;
    assert!(book.dark(1, a));
    book.site_mut(1, a).dark = Some(false);
    assert!(!book.dark(1, a) && book.dark(1, b) && !book.dark(2, b));
    book.site_mut(2, b).dark = Some(true);
    assert!(!book.dark(2, a) && book.dark(2, b));
    book.site_mut(1, a).dark = None;
    assert!(book.dark(1, a));
    let mut old = serde_json::to_value(&book).unwrap();
    let policy = &mut old["environments"]["2"];
    policy.as_object_mut().unwrap().remove("dark");
    policy["origins"][b].as_object_mut().unwrap().remove("dark");
    let old: Book = serde_json::from_value(old).unwrap();
    assert!(!old.dark(2, b));
    assert!(!Task::DarkDefault.lookup_allowed(Tool::Scripts));
    assert!(!Task::DarkSite(Some(false)).lookup_allowed(Tool::Scripts));
}

#[test]
fn unpromoted_lookup_keeps_playback_and_read_only_permissions() {
    assert!(Task::Playback(Player::Inspect).lookup_allowed(Tool::Media));
    assert!(Task::CheckPermissions.lookup_allowed(Tool::Privacy));
    assert!(!Task::CheckPermissions.lookup_allowed(Tool::Extensions));
    assert!(!Task::MarkMedia.lookup_allowed(Tool::Media));
    assert!(!Task::BlockPrompts.lookup_allowed(Tool::Privacy));
    assert!(!Task::Seal.lookup_allowed(Tool::Passwords));
    assert!(!Task::Ask(Critical::OpenAddon(4, false)).lookup_allowed(Tool::Extensions));
    assert!(
        !Task::Ask(Critical::Authorize {
            item: 7,
            script: true,
            always: true
        })
        .lookup_allowed(Tool::Scripts)
    );
}

#[test]
fn exact_origin_and_host_filter() {
    assert_eq!(
        rules::origin("https://News.Example:443/story?q=test").as_deref(),
        Some("https://news.example")
    );
    assert_eq!(
        rules::origin("https://news.example:444/test").as_deref(),
        Some("https://news.example:444")
    );
    for value in [
        "https://a:b@example.test",
        "file:///C:/fixture",
        "javascript:void(0)",
    ] {
        assert!(rules::origin(value).is_none());
    }
    let rules = Filter::parse(
        "0.0.0.0\tads.example # annotation\n||tracker.example^\n@@||safe.example^\n@@||page.example^$document",
        "news.example",
    )
    .unwrap();
    assert!(rules.valid() && rules.on);
    assert_eq!(rules.blocked, ["ads.example", "tracker.example"]);
    assert_eq!(rules.exceptions, ["news.example", "page.example"]);
    assert_eq!(rules.resource_exceptions, ["safe.example"]);
    let round_trip = Filter::parse(&rules.edit_text(), &rules.exceptions.join(" ")).unwrap();
    assert!(round_trip == rules);
    let old: Filter = serde_json::from_str(
        r#"{"on":true,"blocked":["tracker.example"],"exceptions":["page.example"]}"#,
    )
    .unwrap();
    assert!(old.valid() && old.resource_exceptions.is_empty());
    assert_eq!(old.exceptions, ["page.example"]);
    assert!(rules::matches_host("ads.example", "shop.ads.example"));
    for host in ["badads.example", "ads.example.invalid"] {
        assert!(!rules::matches_host("ads.example", host));
    }
    for value in [
        "https://a.example",
        "a.example/doc",
        "a.example##div",
        "||ads.example^$script",
    ] {
        assert!(Filter::parse(value, "").is_err());
    }
}

#[test]
fn permission_readback_validates_origin_kind_and_final_state() {
    const SITE: &str = "https://example.test";
    let readback = serde_json::json!({"origin":SITE,"settings":{
        "pan_tilt":{"value":"ask","reset":false},
        "notifications":{"value":"block","reset":true}
    }});
    let block = SiteSettingChange {
        kind: SiteSetting::Notifications,
        previous: SiteSettingValue::Ask,
        block: true,
    };
    let reset = SiteSettingChange {
        kind: SiteSetting::Notifications,
        previous: SiteSettingValue::Block,
        block: false,
    };
    assert!(privacy::Snapshot::read(readback.clone(), SITE, Some(block)).is_ok());
    assert!(privacy::Snapshot::read(readback.clone(), SITE, Some(reset)).is_err());
    assert!(privacy::Snapshot::read(readback.clone(), "https://other.example.test", None).is_err());
    let mut unknown = readback;
    unknown["settings"]["other"] = serde_json::json!({"value":"allow","reset":true});
    assert!(privacy::Snapshot::read(unknown, SITE, None).is_err());
}

#[test]
fn site_layout_requires_the_latest_complete_acknowledgement() {
    let draft = Look {
        size: 18,
        width: 880,
        hidden: vec!["#guide".into()],
        ..Default::default()
    };
    let mut live = Live {
        applied: Some(draft.clone()),
        look_ticket: Some(23),
        ..Default::default()
    };
    assert!(!live.verified_look(&draft));
    assert!(!live.acknowledge_look(22, Some(0)));
    assert!(!live.acknowledge_look(23, None));
    assert!(!live.acknowledge_look(23, Some(1)));
    assert!(!live.verified_look(&draft));
    live.look_ticket = Some(24);
    assert!(!live.acknowledge_look(23, Some(0)));
    assert!(live.acknowledge_look(24, Some(0)));
    assert!(live.verified_look(&draft));
    assert!(!live.verified_look(&Look::default()));
    assert!(!live.acknowledge_look(24, Some(0)));
}

#[test]
fn script_metadata_and_paths() {
    for part in [
        "..",
        "AUX.js",
        "lpt².txt",
        "prn .css",
        "com1.js",
        "x:meta.json",
        "foo\u{202e}js",
        "a.",
    ] {
        assert!(!rules::ordinary_name(part), "{part}");
    }
    for part in ["普通.js", "_locales", "COM12.css", "comics.js", ".theme"] {
        assert!(rules::ordinary_name(part), "{part}");
    }
    let source = "// ==UserScript==\n// @name 本地阅读\n// @match https://*.example.test/*\n// @exclude https://*.example.test/account/*\n// @grant GM_getValue\n// ==/UserScript==\nvoid 0";
    let mut item = Bundle::inline("fixture", source, false).unwrap();
    assert!(item.verify() && item.blocked.is_empty());
    assert_eq!(item.title, "本地阅读");
    assert!(item.matches_url("https://reader.example.test/story?id=3"));
    for url in [
        "http://reader.example.test/story",
        "https://reader.example.test/account/1?id=3",
        "https://falseexample.test/story",
        "https://example.test.bad.test/page",
    ] {
        assert!(!item.matches_url(url));
    }
    item.js.push(' ');
    assert!(!item.verify());
    for grant in [
        "GM_xmlhttpRequest",
        "GM.xmlHttpRequest",
        "GM.xmlhttpRequest",
        "GM_cookie",
        "GM.cookie",
    ] {
        let script = format!(
            "// ==UserScript==\n// @grant {grant}\n// @connect self\n// ==/UserScript==\nvoid 0"
        );
        let limited = Bundle::inline("fixture", &script, false).unwrap();
        assert!(limited.verify() && limited.blocked.is_empty(), "{grant}");
        assert_eq!(limited.grants, [grant]);
    }
    for key in [
        "grant GM_download.resume",
        "grant GM_cookie.get",
        "grant GM_unsafeWindow",
        "connect *",
        "connect reader.example",
        "run-at document-start",
        "require https://assets.example.test/a.js",
        "resource fake ../neighbor.txt",
        "resource code data:text/html,unsafe",
        "grant none\n// @grant GM_getValue",
    ] {
        let script = format!("// ==UserScript==\n// @{key}\n// ==/UserScript==\nvoid 0");
        assert!(
            !Bundle::inline("fixture", &script, false)
                .unwrap()
                .blocked
                .is_empty()
        );
    }
}

#[test]
fn script_replacement_checks_declared_identity_and_scoped_resources() {
    let source = "// ==UserScript==\n// @name 枝叶\n// @namespace fixture\n// @version 1\n// @grant GM.getValues\n// @grant GM.getResourceText\n// @resource words data:text/plain,%E9%9B%AA\n// ==/UserScript==\nvoid 0";
    let v1 = Bundle::inline("fixture", source, false).unwrap();
    assert!(v1.blocked.is_empty());
    assert!(v1.can_replace(&v1).is_err());
    for (from, to) in [("fixture", "changed"), ("枝叶", "别名")] {
        let change = Bundle::inline("fixture", &source.replace(from, to), false).unwrap();
        assert!(change.can_replace(&v1).is_err());
    }
    let v2 = Bundle::inline(
        "fixture",
        &source.replace("@version 1", "@version 2"),
        false,
    )
    .unwrap();
    assert!(v2.can_replace(&v1).is_ok());
    assert!(
        Bundle::inline(
            "fixture",
            &source.replace("// @name", "// @name a\n// @name"),
            false
        )
        .is_err()
    );
}

#[test]
fn unpacked_manifest_has_no_implicit_privileges_or_external_assets() {
    let dir = fixture();
    let local = dir.join("_locales/zh_CN");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("messages.json"), r#"{"title":{"message":"阅读助手"},"greeting":{"message":"你好 $USER$","placeholders":{"user":{"content":"$1"}}}}"#).unwrap();
    fs::write(dir.join("reader.js"), "void 0").unwrap();
    fs::write(dir.join("reader.css"), "p { color: #234 }").unwrap();
    let manifest = dir.join("manifest.json");
    let mut input = serde_json::json!({
        "manifest_version":3, "name":"__MSG_title__", "default_locale":"zh_CN", "version":"1.0",
        "permissions":["storage"],"content_scripts":[{"matches":["https://*.example.test/*"],
        "js":["reader.js"],"css":["reader.css"]}]
    });
    fs::write(&manifest, input.to_string()).unwrap();
    let source = dir.to_str().unwrap();
    let item = rules::import(source, true).unwrap();
    assert!(item.verify() && item.blocked.is_empty());
    assert_eq!(item.title, "阅读助手");
    assert_eq!(item.messages["greeting"], "你好 $1");
    let mut updated = input.clone();
    updated["version"] = serde_json::json!("1.1");
    updated["content_scripts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"matches":["https://*.example.test/*"],"css":["reader.css"]}));
    fs::write(&manifest, updated.to_string()).unwrap();
    let next = rules::import(source, true).unwrap();
    assert!(next.can_replace(&item).is_ok());
    assert!(item.can_replace(&next).is_err());
    assert_eq!(next.css.matches("#234").count(), 2);
    updated["name"] = serde_json::json!("changed");
    fs::write(&manifest, updated.to_string()).unwrap();
    assert!(
        rules::import(source, true)
            .unwrap()
            .can_replace(&item)
            .is_err()
    );
    updated["content_scripts"][1]["matches"][0] = serde_json::json!("https://other.example.test/*");
    fs::write(&manifest, updated.to_string()).unwrap();
    assert!(!rules::import(source, true).unwrap().blocked.is_empty());
    for invalid in ["0", "1..3", "1.0.0.1.0", "1.0.65536", "2beta", "01.0"] {
        updated["version"] = serde_json::json!(invalid);
        fs::write(&manifest, updated.to_string()).unwrap();
        assert!(rules::import(source, true).is_err());
    }
    input["background"] = serde_json::json!({"service_worker":"reader.js"});
    fs::write(&manifest, input.to_string()).unwrap();
    assert!(!rules::import(source, true).unwrap().blocked.is_empty());
    input["content_scripts"][0]["js"][0] = Value::String("../outside.js".into());
    fs::write(&manifest, input.to_string()).unwrap();
    assert!(rules::import(source, true).is_err());
    let crx = dir.join("reader.crx");
    fs::write(&crx, b"Cr24").unwrap();
    assert!(rules::import(crx.to_str().unwrap(), true).is_err());
    assert_eq!(fs::read_to_string(dir.join("reader.js")).unwrap(), "void 0");
}

#[test]
fn legacy_theme_is_an_explicit_palette_offer_without_extension_installation() {
    use image::ImageEncoder;
    let dir = fixture();
    let source = dir.to_str().unwrap();
    let manifest = dir.join("manifest.json");
    fs::create_dir(dir.join("images")).unwrap();
    let mut png = vec![];
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &[0x55, 0x78, 0xa4, 0x1c, 0x32, 0x88],
            2,
            1,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    let picture = dir.join("images/back.png");
    fs::write(&picture, &png).unwrap();
    let mut source_json = serde_json::json!({
        "manifest_version":2,"name":"旧主题","version":"3.2.1",
        "theme":{
            "colors":{"frame":[10,20,30],"toolbar":[44,52,66],"ntp_link":[88,114,193],
                "tab_text":[256,255,255],"ntp_background":[240,245,250]},
            "images":{"theme_ntp_background":"images/back.png",
                "theme_toolbar":"../external.png","theme_frame":"https://example.test/a.png"}
        }
    });
    fs::write(&manifest, source_json.to_string()).unwrap();
    assert!(rules::import(source, true).is_err());
    let rules::Selection::Theme(offer) = rules::select(source, true).unwrap() else {
        panic!()
    };
    fs::write(&picture, b"bad").unwrap();
    assert_eq!(
        (*offer).take(),
        ("旧主题".into(), Some(0x0a141e), Some(0x5872c1), Some(png))
    );
    let rules::Selection::Theme(mut partial) = rules::select(source, true).unwrap() else {
        panic!()
    };
    assert!(partial.image(Some(0)).is_err());
    assert!(partial.color(true, Some(4)).is_err());
    partial.color(false, None).unwrap();
    partial.color(true, Some(1)).unwrap();
    assert_eq!(
        (*partial).take(),
        ("旧主题".into(), None, Some(0x2c3442), None)
    );
    source_json["background"] = serde_json::json!({"service_worker":"worker.js"});
    fs::write(&manifest, source_json.to_string()).unwrap();
    assert!(rules::select(source, true).is_err());
    assert_eq!(fs::read(&picture).unwrap(), b"bad");
}

#[test]
fn popup_and_options_assets_are_snapshot_only_and_workers_require_a_panel() {
    let dir = fixture();
    fs::create_dir(dir.join("ui")).unwrap();
    let script = dir.join("ui/panel.js");
    let html = dir.join("ui/panel.html");
    fs::write(&script, "void 1").unwrap();
    fs::write(dir.join("ui/style.css"), "b { color: navy }").unwrap();
    fs::write(dir.join("worker.js"), "void 2").unwrap();
    fs::write(
        &html,
        "<link rel='stylesheet' href='./style.css'><script defer src=\"panel.js\"></script>",
    )
    .unwrap();
    let manifest = dir.join("manifest.json");
    let mut input = serde_json::json!({"manifest_version":3,"name":"合成选项","version":"1.0","permissions":["storage"],
        "background":{"service_worker":"worker.js"},
        "action":{"default_popup":"ui/panel.html"},"options_ui":{"page":"ui/panel.html"}});
    fs::write(&manifest, input.to_string()).unwrap();
    let source = dir.to_str().unwrap();
    let item = rules::import(source, true).unwrap();
    assert!(item.verify() && item.blocked.is_empty() && item.matches.is_empty());
    assert!(!item.matches_url("https://example.test/"));
    let addon = item.addon.as_ref().unwrap();
    assert_eq!(addon.worker.as_deref(), Some("void 2"));
    assert_eq!(addon.popup.as_ref().unwrap().files["panel.js"], "void 1");
    assert!(
        addon
            .options
            .as_ref()
            .unwrap()
            .files
            .contains_key("style.css")
    );
    fs::write(&script, "void 3").unwrap();
    assert!(item.verify());
    assert_ne!(item.digest, rules::import(source, true).unwrap().digest);
    for bad in [
        "../worker.js",
        "/outside.js",
        "https://example.test/view.js",
        "not-present.js",
    ] {
        fs::write(&html, format!("<script src='{bad}'></script>")).unwrap();
        assert!(rules::import(source, true).is_err());
    }
    input.as_object_mut().unwrap().remove("action");
    input.as_object_mut().unwrap().remove("options_ui");
    fs::write(&manifest, input.to_string()).unwrap();
    assert!(!rules::import(source, true).unwrap().blocked.is_empty());
    assert_eq!(fs::read_to_string(&script).unwrap(), "void 3");
}

#[test]
fn static_block_rules_never_grant_scripts_or_broaden_an_unrecognized_condition() {
    let dir = fixture();
    let source = dir.to_str().unwrap();
    let file = dir.join("rules.json");
    let manifest = dir.join("manifest.json");
    let mut spec = serde_json::json!({"manifest_version":3,"version":"1","name":"本地拦截",
        "permissions":["declarativeNetRequest"],"declarative_net_request":{
            "rule_resources":[{"id":"local","enabled":true,"path":"rules.json"}]}});
    let entries = serde_json::json!([
        {"id":1,"action":{"type":"block"},"condition":{"requestDomains":["ads.example.test"]}},
        {"id":2,"priority":2,"action":{"type":"block"},"condition":{"urlFilter":"||cdn.example.test^"}}
    ]);
    fs::write(&file, entries.to_string()).unwrap();
    fs::write(&manifest, spec.to_string()).unwrap();
    let item = rules::import(source, true).unwrap();
    assert!(item.verify() && item.blocked.is_empty());
    assert_eq!(item.network, ["ads.example.test", "cdn.example.test"]);
    assert!(!item.matches_url("https://example.test/"));
    for (key, value) in [
        (
            "condition",
            serde_json::json!({"requestDomains":["ads.example.test"],"resourceTypes":["image"]}),
        ),
        (
            "condition",
            serde_json::json!({"urlFilter":"||example.test/page"}),
        ),
        ("action", serde_json::json!({"type":"redirect"})),
        ("priority", serde_json::json!(0)),
        ("id", serde_json::json!(2)),
    ] {
        let mut changed = entries.clone();
        changed[0][key] = value;
        fs::write(&file, changed.to_string()).unwrap();
        let blocked = rules::import(source, true).unwrap();
        assert!(!blocked.blocked.is_empty() && blocked.network.is_empty());
    }
    fs::write(&file, entries.to_string()).unwrap();
    spec["declarative_net_request"]["rule_resources"][0]["path"] =
        serde_json::json!("../outside.json");
    fs::write(manifest, spec.to_string()).unwrap();
    assert!(!rules::import(source, true).unwrap().blocked.is_empty());
    let mut consent = rules::Consent::default();
    consent.network(300);
    assert_eq!((consent.expiry(true), consent.expiry(false)), (0, 0));
    consent.grant(true, 100);
    assert_eq!(consent.network_expiry, 300);
    assert_eq!(consent.describe(200), "拦截剩余约 1 天");
    consent.network(0);
    assert_eq!((consent.expiry(true), consent.until), (100, 100));
}

#[test]
fn upgrade_separates_code_and_data_and_requires_new_consent() {
    const SITE: &str = "https://example.test";
    let mut consent = rules::Consent::default();
    consent.grant(true, 100);
    consent.grant(false, 200);
    assert_eq!((consent.expiry(true), consent.expiry(false)), (100, 200));
    consent.grant(true, 0);
    assert_eq!((consent.expiry(true), consent.expiry(false)), (0, 200));
    let mut item = Installed {
        id: 1,
        generation: 0,
        active: Bundle::inline("v1", "void 0", false).unwrap(),
        previous: None,
        grants: BTreeMap::from([(SITE.to_owned(), consent)]),
        store: BTreeMap::from([(SITE.to_owned(), serde_json::json!({"k":"old"}))]),
        previous_store: BTreeMap::new(),
    };
    let previous_key = item.storage_key(SITE);
    assert!(
        item.replace(Bundle::inline("v2", ".x{}", true).unwrap())
            .is_err()
    );
    assert_eq!(previous_key, item.storage_key(SITE));
    assert_eq!(item.active.title, "v1");
    assert!(item.previous.is_none() && item.grants.contains_key(SITE));
    item.replace(Bundle::inline("v2", "void 1", false).unwrap())
        .unwrap();
    assert!(item.grants.is_empty() && item.store.is_empty());
    let pending = item.storage_key(SITE);
    item.cancel_writes();
    assert_ne!(pending, item.storage_key(SITE));
    item.store
        .insert(SITE.into(), serde_json::json!({"k":"new"}));
    item.rollback().unwrap();
    assert_eq!(item.active.title, "v1");
    assert_eq!(item.store[SITE]["k"], "old");
    assert!(item.grants.is_empty());
}

#[test]
fn appearance_is_restricted_to_simple_ordinary_content() {
    assert!(store::selector("main > p:nth-of-type(2)"));
    for rejected in ["body", " HTML ", " :ROOT", "*", "form {display:none}", ""] {
        assert!(!store::selector(rejected));
    }
    assert!(store::font_name("微软雅黑") && store::font_name("Noto Sans"));
    assert!(!store::font_name("X; color:red"));
}

#[test]
fn fixture_envelope_rejects_other_origins_and_environments() {
    const SITE: &str = "https://example.test";
    let encrypted = vault::seal(7, SITE, "fixture-name", "fixture-only").unwrap();
    let bytes = STANDARD.decode(encrypted).unwrap();
    for scope in [
        "zhi.vault/1/8/https://example.test",
        "zhi.vault/1/7/https://a.example.test",
    ] {
        assert!(store::protect_scoped(&bytes, scope, false).is_err());
    }
    let mut plain = store::protect_scoped(&bytes, &format!("zhi.vault/1/7/{SITE}"), false).unwrap();
    assert_eq!(&plain[..], br#"["fixture-name","fixture-only"]"#);
    store::wipe(&mut plain);
    assert!(plain.iter().all(|v| *v == 0));
    assert!(vault::seal(7, "http://example.test", "fixture-name", "x").is_err());
    assert!(vault::seal(7, SITE, "fixture-name", "fixture\nbad").is_err());
}

#[test]
fn policy_is_protected_and_never_overwrites_unreadable_or_changed_data() {
    let dir = fixture();
    let path = dir.join("sites-v1.json");
    let site = "https://fixture.example.test";
    let (dest, mut book) = Destination::load(&dir).unwrap();
    book.site_mut(1, site).deny = true;
    dest.commit(book).unwrap();
    assert!(!fs::read_to_string(&path).unwrap().contains(site));
    let (first, mut newer) = Destination::load(&dir).unwrap();
    let (second, stale) = Destination::load(&dir).unwrap();
    assert!(newer.site(1, site).unwrap().deny);
    assert!(newer.site(2, site).is_none());
    newer.site_mut(1, site).deny = false;
    first.commit(newer).unwrap();
    let saved = fs::read(&path).unwrap();
    assert!(second.commit(stale).is_err());
    assert_eq!(fs::read(&path).unwrap(), saved);
    let future = r#"{"schema":999,"dpapi_user":"dummy"}"#;
    let future_dir = fixture();
    let future_path = future_dir.join("sites-v1.json");
    fs::write(&future_path, future).unwrap();
    assert!(Destination::load(&future_dir).is_err());
    assert_eq!(fs::read_to_string(&future_path).unwrap(), future);
}
