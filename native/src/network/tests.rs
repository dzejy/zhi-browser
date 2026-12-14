use super::*;

#[test]
fn domain_labels_are_boundaries_and_rules_are_ordered() {
    let suffix = Pattern::new("*.Example.org").unwrap();
    assert!(suffix.applies("example.org."));
    assert!(suffix.applies("www.Example.Org"));
    assert!(!suffix.applies("notexample.org"));
    assert!(!suffix.applies("x.example.org.cn"));
    assert!(Pattern::new("*.org").is_err());
    assert!(Pattern::new("localhost,REJECT").is_err());
    assert!(Pattern::new("*.127.0.0.1").is_err());
    let mut plan = Binding::from_address("http://127.0.0.1:8976");
    plan.rules.push(NetworkRule {
        pattern: suffix,
        output: RouteRule::Block,
    });
    plan.rules.push(NetworkRule {
        pattern: Pattern::new("one.example.org").unwrap(),
        output: RouteRule::Direct,
    });
    assert_eq!(plan.estimate("one.example.org"), "经所选线路");
    plan.use_rules = true;
    assert!(plan.managed());
    assert_eq!(plan.estimate("one.example.org"), "阻断");
    plan.rules.swap(0, 1);
    assert_eq!(plan.estimate("one.example.org"), "直连例外");
    plan.choice = Choice::Pause;
    assert_eq!(plan.estimate("one.example.org"), "暂停联网");
}
#[test]
fn generated_local_address_is_not_a_configuration() {
    let mut b = Browser::default();
    let e = b.env_mut(1).unwrap();
    e.binding.choice = Choice::Node(76);
    let rev = e.select("http://127.0.0.1:33331".into()).unwrap();
    assert!(e.confirm(rev, "http://127.0.0.1:33331", true, "ok".into()));
    let private = b
        .open(1, "https://site.invalid", Some(1), true, true)
        .unwrap();
    let temp = b.env(b.tab(private).unwrap().environment).unwrap();
    assert_eq!(temp.binding.choice, Choice::Node(76));
    assert_eq!(temp.proxy, "pause");
    let serialized = serde_json::to_string(&b.snapshot()).unwrap();
    assert!(!serialized.contains("33331"));
    let restored = Browser::parse(&serialized).unwrap();
    let e = restored.env(1).unwrap();
    assert_eq!(e.proxy, "pause");
    assert_eq!(e.binding.choice, Choice::Node(76));
    assert!(!e.ready() && restored.network.source(&e.binding.choice).is_none());
}
#[test]
fn shared_visibility_survives_default_change_and_recycle() {
    let mut b = Browser::default();
    let old = b
        .open(1, "https://page.invalid", None, false, true)
        .unwrap();
    let share = b
        .space_create("共享", NewIdentity::Share(1), "".into())
        .unwrap();
    let isolated = b
        .space_create("独立", NewIdentity::Independent, "".into())
        .unwrap();
    let independent = b.space(isolated).unwrap().environment;
    b.space_mut(1).unwrap().environment = independent;
    let new = b
        .open(1, "https://page.invalid", None, false, true)
        .unwrap();
    let derived = b
        .open(1, "https://next.invalid", Some(old), false, false)
        .unwrap();
    assert_eq!(b.tab(new).unwrap().environment, independent);
    assert_eq!(b.tab(derived).unwrap().environment, 1);
    assert_eq!(affected(&b, 1), [1, share]);
    let backup = b.prepare_removal(1, 1).unwrap();
    b.finish_removal(1, backup);
    let mut b = Browser::parse(&serde_json::to_string(&b.snapshot()).unwrap()).unwrap();
    b.restore_space(1, 1).unwrap();
    assert_eq!(b.tab(old).unwrap().environment, 1);
    assert_eq!(b.tab(new).unwrap().environment, independent);
}
#[test]
fn external_links_never_fall_through_a_changed_identity() {
    let mut b = Browser::default();
    let other = b
        .space_create("项目", NewIdentity::Independent, "".into())
        .unwrap();
    let e = b.space(other).unwrap().environment;
    b.network.external.push(ExternalRule {
        pattern: Pattern::new("*.project.org").unwrap(),
        workspace: other,
        environment: e,
    });
    assert_eq!(
        b.network
            .external(&b, "www.project.org")
            .unwrap()
            .1
            .environment,
        e
    );
    b.space_mut(other).unwrap().environment = 1;
    assert!(b.network.external(&b, "www.project.org").is_none());
    assert!(b.snapshot().network.external.is_empty());
}
#[test]
fn health_endpoints_are_deliberate() {
    assert!(probe_url("https://check.example/ready"));
    assert!(probe_url("http://127.0.0.1:1122/check"));
    for url in [
        "https://user@invalid.test",
        "https://example.com/?secret=true",
        "http://example.com",
        "file:///test",
        "javascript:1",
    ] {
        assert!(!probe_url(url))
    }
    let mut binding = Binding::from_address("http://127.0.0.1:2111");
    binding.temporary_until = 1;
    binding.previous = Some(Choice::Node(42));
    binding.restore("pause").unwrap();
    assert_eq!(binding.choice, Choice::Node(42));
    assert_eq!(binding.offline_address(), "pause");
}

#[test]
fn paused_lease_is_restored_before_resume_even_at_the_boundary() {
    let mut lease = Binding {
        choice: Choice::Direct,
        temporary_until: 117,
        previous: Some(Choice::Pause),
        ..Binding::default()
    };
    assert!(!lease.expire_if_due(116));
    assert!(lease.expire_if_due(117));
    assert_eq!(lease.choice, Choice::Pause);
    assert_eq!(lease.temporary_until, 0);
    assert_eq!(lease.previous, None);
    assert!(!lease.expire_if_due(118));
    lease.choice = Choice::Direct;
    lease.temporary_until = 99;
    assert!(lease.expire_if_due(118));
    assert_eq!(lease.choice, Choice::Pause);
    lease.temporary_until = 221;
    lease.previous = Some(Choice::Node(34));
    assert!(lease.expire_if_due(1000));
    assert_eq!(lease.choice, Choice::Node(34));
    assert_eq!(lease.offline_address(), "pause")
}

#[test]
fn ordinary_profiles_follow_windows_without_storing_the_endpoint() {
    let mut b = Browser::default();
    let e = b.env_mut(1).unwrap();
    assert_eq!(e.binding.choice, Choice::System);
    let address = "http://127.0.0.1:31851";
    let rev = e.select(address.into()).unwrap();
    assert!(e.confirm(rev, address, true, "ok".into()));
    let snapshot = serde_json::to_string(&b.snapshot()).unwrap();
    assert!(!snapshot.contains(address));
    let restored = Browser::parse(&snapshot).unwrap();
    let env = restored.env(1).unwrap();
    assert_eq!(env.binding.choice, Choice::System);
    assert!(!env.ready());
    assert_eq!(env.proxy, "pause");
    assert_eq!(
        Environment::new(2, "空白".into(), false, String::new())
            .binding
            .choice,
        Choice::System
    );
    assert_eq!(
        Environment::new(3, "固定".into(), false, address.into())
            .binding
            .choice,
        Choice::Local(address.into())
    );
}

#[test]
fn only_old_unconfigured_daily_direct_is_migrated() {
    let mut old = serde_json::to_value(Browser::default()).unwrap();
    let binding = &mut old["environments"][0]["binding"];
    binding["choice"] = "Direct".into();
    binding.as_object_mut().unwrap().remove("direct_selected");
    let choice = |state: &serde_json::Value| {
        Browser::parse(&state.to_string())
            .unwrap()
            .env(1)
            .unwrap()
            .binding
            .choice
            .clone()
    };
    assert_eq!(choice(&old), Choice::System);
    let mut custom = old.clone();
    custom["environments"][0]["name"] = "隔离".into();
    assert_eq!(choice(&custom), Choice::Direct);
    custom = old.clone();
    custom["environments"][0]["binding"]["recent"] = serde_json::json!(["node/9"]);
    assert_eq!(choice(&custom), Choice::Direct);
    for selected in [Choice::Pause, Choice::Local("http://127.0.0.1:8123".into())] {
        let mut state = old.clone();
        state["environments"][0]["binding"]["choice"] = serde_json::to_value(&selected).unwrap();
        assert_eq!(choice(&state), selected);
    }
    old["environments"][0]["binding"]["direct_selected"] = true.into();
    assert_eq!(choice(&old), Choice::Direct);
}

#[test]
fn explicit_direct_and_temporary_windows_never_borrow_each_others_line() {
    let mut binding = Binding::from_address("");
    assert_eq!(binding.choice, Choice::Direct);
    binding.previous = Some(Choice::Direct);
    binding.choice = Choice::System;
    binding.temporary_until = 100;
    assert!(binding.expire_if_due(100));
    binding.restore_default("", true).unwrap();
    assert_eq!(binding.choice, Choice::Direct);
    assert!(binding.offline_address().is_empty());
    binding.previous = Some(Choice::System);
    binding.choice = Choice::Pause;
    binding.temporary_until = 200;
    assert!(binding.expire_if_due(200));
    assert_eq!(binding.choice, Choice::System);
    assert_eq!(binding.offline_address(), "pause");
}
