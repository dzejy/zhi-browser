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
