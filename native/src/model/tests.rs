use super::*;

fn round_trip(b: &Browser) -> Browser {
    let encoded = serde_json::to_string(&b.snapshot()).unwrap();
    let next = Browser::parse(&encoded).expect("every committed state is readable");
    assert_eq!(
        next.tabs.iter().map(|t| t.id).collect::<HashSet<_>>().len(),
        next.tabs.len()
    );
    for w in &next.workspaces {
        let t = next.current(w.id).unwrap();
        assert!(w.split.contains(&w.active) || t.workspace == w.id);
        assert!(w.split.is_empty() || (w.split.len() >= 2 && w.split.contains(&w.active)));
        assert!(!next.env(t.environment).unwrap().private);
    }
    next
}

#[test]
fn committed_trail_never_replays_runtime_caps() {
    let mut b = Browser::default();
    let root = b
        .open(1, "https://notes.invalid/start", None, false, true)
        .unwrap();
    b.tab_mut(root).unwrap().scroll = 930;
    let old = b
        .open(1, "https://notes.invalid/old", Some(root), false, false)
        .unwrap();
    let start = b.trail(1).unwrap();
    let first = b
        .open(1, "https://notes.invalid/book", Some(root), false, true)
        .unwrap();
    let second = b
        .open(1, "https://notes.invalid/book", Some(first), false, true)
        .unwrap();
    let dirty = b
        .open(1, "https://notes.invalid/input", Some(root), false, false)
        .unwrap();
    let playing = b
        .open(1, "https://notes.invalid/video", Some(root), false, false)
        .unwrap();
    let writing = b
        .open(1, "https://notes.invalid/agent", Some(second), false, false)
        .unwrap();
    b.tab_mut(dirty).unwrap().act.dirty = true;
    b.tab_mut(playing).unwrap().act.playing = true;
    b.tab_mut(writing).unwrap().act.controlled = true;
    let request = b.park_request(&start).unwrap();
    let pages = b.ready_to_park(&request, 1).unwrap();
    assert_eq!(pages, [first, second]);
    b.tab_mut(first).unwrap().act.transferring = true;
    assert_eq!(b.ready_to_park(&request, 1).unwrap(), [second]);
    b.tab_mut(first).unwrap().act.transferring = false;
    b.focus_in(1, old).unwrap();
    assert!(b.ready_to_park(&request, 1).is_err());
    b.focus_in(1, second).unwrap();
    assert!(b.tab(root).is_some());
    for p in pages {
        b.close(p, false).unwrap();
    }
    b.focus_in(1, root).unwrap();
    let mut b = round_trip(&b);
    assert_eq!(b.sessions[0].entries[0].scroll, 930);
    for id in [root, old, dirty, playing, writing] {
        assert!(b.tab(id).is_some());
    }
    let n = b.tabs.len();
    b.resume(request.session, false).unwrap();
    let active = b.current(1).unwrap().clone();
    assert_eq!(b.tabs.len(), n + 2);
    assert_eq!(b.tab(active.source.unwrap()).unwrap().source, Some(root));
    for _ in 0..3 {
        b = round_trip(&b);
        b.resume(request.session, false).unwrap();
        assert_eq!(b.tabs.len(), n + 2)
    }
    let copy = b.resume(request.session, true).unwrap();
    assert_ne!(copy, 1);
    assert!(
        b.in_space(copy)
            .all(|t| !t.act.controlled && !t.act.playing && !t.act.transferring && !t.act.dirty)
    );
    assert_eq!(b.in_space(copy).count(), 3);
}
#[test]
fn no_transient_credential_or_post_in_any_snapshot() {
    let mut b = Browser::default();
    let private = b
        .space_create("NO_TRACE_TEMP", NewIdentity::Temporary, "".into())
        .unwrap();
    b.open(
        private,
        "https://a.invalid/NO_TRACE_PRIVATE",
        None,
        false,
        true,
    )
    .unwrap();
    let tab = b
        .open(1, "https://a.invalid/NO_TRACE_INCOGNITO", None, true, true)
        .unwrap();
    let child = b
        .open(
            1,
            "https://a.invalid/NO_TRACE_CHILD",
            Some(tab),
            false,
            true,
        )
        .unwrap();
    assert_eq!(
        b.tab(child).unwrap().environment,
        b.tab(tab).unwrap().environment
    );
    b.close(child, true).unwrap();
    b.close(tab, true).unwrap();
    for url in [
        "https://site.invalid/?%54oken=NO_TRACE_KEY",
        "https://site.invalid/#login?code=NO_TRACE_HASH",
        "https://site.invalid/?sig=NO_TRACE_URL",
    ] {
        let id = b.open(1, url, None, false, true).unwrap();
        assert!(!b.tab(id).unwrap().durable());
        b.close(id, true).unwrap();
    }
    let post = b
        .open(1, "https://a.invalid/NO_TRACE_POST", None, false, true)
        .unwrap();
    b.tab_mut(post).unwrap().act.non_replayable = true;
    assert!(b.duplicate(post).is_err());
    b.checkpoint(1, "测验", None, &HashSet::new()).unwrap();
    let json = serde_json::to_string(&b.snapshot()).unwrap();
    assert!(!json.contains("NO_TRACE"));
    assert_eq!(round_trip(&b).workspaces.len(), 1);
}
#[test]
fn late_policy_and_identity_boundaries() {
    let mut b = Browser::default();
    let w2 = b
        .space_create(
            "大学",
            NewIdentity::Independent,
            "http://127.0.0.1:6789".into(),
        )
        .unwrap();
    let env = b.space(w2).unwrap().environment;
    let w3 = b
        .space_create("共享", NewIdentity::Share(env), String::new())
        .unwrap();
    let e = b.env_mut(env).unwrap();
    let orig = e.proxy.clone();
    assert!(e.confirm(1, &orig, true, "ready".into()));
    let revision = e.select("pause".into()).unwrap();
    assert!(!e.ready() && !e.confirm(1, &orig, true, "stale".into()));
    assert!(e.confirm(revision, "pause", true, "paused".into()));
    assert!(!e.ready());
    let socks = "socks5://127.0.0.1:7890";
    let revision = e.select(socks.into()).unwrap();
    assert!(!e.confirm(revision, &orig, true, "wrong route".into()));
    assert!(e.confirm(revision, socks, true, "ready".into()));
    assert_eq!(
        b.env(b.space(w3).unwrap().environment).unwrap().proxy,
        socks
    );
    let one = b
        .open(1, "https://same.invalid/", None, false, true)
        .unwrap();
    let two = b
        .open(w2, "https://same.invalid/", None, false, true)
        .unwrap();
    assert!(b.focus_in(1, two).is_err());
    assert!(
        b.open(w2, "https://same.invalid/", Some(one), false, true)
            .is_err()
    );
    b.pair(1, vec![one, two], false).unwrap();
    b.focus_in(1, two).unwrap();
    assert_eq!(b.current(1).unwrap().target().workspace, w2);
    assert_eq!(b.current(1).unwrap().scope().environment, env);
    let mut b = round_trip(&b);
    assert!(!b.env(env).unwrap().ready());
    b.close(one, false).unwrap();
    assert_eq!(b.current(1).unwrap().workspace, 1);
    assert!(b.space(1).unwrap().split.is_empty());
}
#[test]
fn removed_workspace_can_recover_original_record_keys() {
    let mut b = Browser::default();
    let ws = b
        .space_create("归档", NewIdentity::Independent, "".into())
        .unwrap();
    let id = b
        .open(ws, "https://doc.invalid/notes", None, false, true)
        .unwrap();
    let scope = b.tab(id).unwrap().scope();
    b.checkpoint(ws, "当前项目", None, &HashSet::new()).unwrap();
    let backup = b.prepare_removal(ws, 1).unwrap();
    b.finish_removal(ws, backup);
    let mut b = round_trip(&b);
    assert!(b.space(ws).is_none());
    b.restore_space(ws, 1).unwrap();
    assert_eq!(b.current(ws).unwrap().scope(), scope);
    assert_eq!(b.sessions[0].workspace, ws);
    assert!(b.recycled.is_empty());
    round_trip(&b);
}
#[test]
fn silent_archive_off_and_media_forms_and_splits_are_protected() {
    let mut b = Browser::default();
    let ids = (0..9)
        .map(|i| {
            b.open(1, &format!("https://doc.invalid/{i}"), None, false, false)
                .unwrap()
        })
        .collect::<Vec<_>>();
    for id in &ids {
        let t = b.tab_mut(*id).unwrap();
        t.last_used = 0;
        t.act.life = Life::Live;
        t.act.activity_seen = true
    }
    assert!(b.to_archive(now()).is_empty());
    b.prefs.archive_hours = 24;
    b.tab_mut(ids[0]).unwrap().act.dirty = true;
    b.tab_mut(ids[1]).unwrap().act.playing = true;
    b.tab_mut(ids[2]).unwrap().tier = Tier::Pinned;
    b.tab_mut(ids[3]).unwrap().act.controlled = true;
    b.tab_mut(ids[4]).unwrap().act.transferring = true;
    b.tab_mut(ids[5]).unwrap().act.captures = 1;
    b.pair(1, vec![ids[6], ids[7]], true).unwrap();
    for k in &ids[..8] {
        assert!(b.safe_to_sleep(*k).is_err())
    }
    assert_eq!(b.to_archive(now()), [ids[8]]);
    assert!(b.safe_to_sleep(ids[8]).is_ok())
}
#[test]
fn interleaved_mutations_and_round_trips() {
    let mut seed = 0x54e9d916u64;
    let mut b = Browser::default();
    for i in 0..4 {
        b.space_create(
            &format!("实验室 {i}"),
            NewIdentity::Independent,
            String::new(),
        )
        .unwrap();
    }
    for i in 0..1100 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let ws = b.workspaces[((seed >> 24) as usize) % b.workspaces.len()].id;
        let id = b.tabs[((seed >> 16) as usize) % b.tabs.len()].id;
        match seed % 11 {
            0 => b.switch(ws).unwrap(),
            1 | 2 => {
                b.open(ws, "https://local.invalid/test", None, false, true)
                    .unwrap();
            }
            3 => {
                b.open(ws, "https://local.invalid/private", None, true, true)
                    .unwrap();
            }
            4 | 5 => {
                b.close(id, true).unwrap();
            }
            6 => {
                let _ = b.restore_closed(0);
            }
            7 => {
                let _ = b.duplicate(id);
            }
            8 => {
                b.unpair(ws).unwrap();
            }
            9 => {
                let mut ids = b
                    .tabs
                    .iter()
                    .filter(|t| !t.internal() && !b.private(t.id))
                    .map(|t| t.id)
                    .take(4)
                    .collect::<Vec<_>>();
                if ids.len() > 1 {
                    if seed & 32 == 0 {
                        ids.reverse()
                    }
                    b.pair(ws, ids, false).unwrap()
                }
            }
            _ => b.activate(id).unwrap(),
        }
        if i % 13 == 0 {
            b = round_trip(&b)
        }
    }
}
