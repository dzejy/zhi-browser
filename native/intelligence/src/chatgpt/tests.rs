use super::*;

pub(super) fn fake_record(host: &str, id: u64) -> Record {
    Record {
        version: 1,
        host: host.into(),
        id,
        client_id: "oaiapp_fixture".into(),
        identity: Identity {
            subject: "synthetic".into(),
            email: None,
        },
        session: Some(Session {
            access: "fake-access-token".into(),
            refresh: "fake-refresh-token".into(),
            id_token: "fake-id-token".into(),
            scopes: vec!["resource.invoke".into(), "chatgpt.tokens.use.direct".into()],
            expires: unix().unwrap() + 900,
            nonce: "synthetic".into(),
        }),
    }
}

#[test]
fn scope_rotation_and_model_visibility() {
    assert!(!valid_client("dynamic_agent_client"));
    let host = new_chat_host_id().unwrap();
    assert!(login::valid_host(&host));
    assert_ne!(host, new_chat_host_id().unwrap());
    let models=visible_models(br#"{"models":[{"slug":"second","display_name":"Second","visibility":"list"},
        {"slug":"secret","visibility":"hidden"},{"slug":"undisclosed"},{"slug":"first","visibility":"list"}]}"#).unwrap();
    assert_eq!(
        models.iter().map(|m| m.slug.as_str()).collect::<Vec<_>>(),
        ["second", "first"]
    );
    assert!(visible_models(br#"{"data":[{"id":"not-a-plan-model"}]}"#).is_err());
    let old = fake_record(&host, 99);
    let session = old.session.as_ref().unwrap();
    let reply: TokenReply = serde_json::from_str(
        r#"{"access_token":"new-synthetic","refresh_token":"rotated","expires_in":900}"#,
    )
    .unwrap();
    let next = reply.session(Some(session), &session.nonce, 200).unwrap();
    assert_eq!(next.refresh, "rotated");
    assert_eq!(next.scopes, session.scopes);
    assert_eq!(next.expires, 1100);
    assert!(reply.session(None, "n", 200).is_err());
    assert!(invalid_refresh(br#"{"error":"refresh_token_reused"}"#));
    assert!(!invalid_refresh(br#"{"error":"server_error"}"#));
}

#[cfg(windows)]
#[test]
fn plan_credential_separate_and_revocable() {
    let host = new_chat_host_id().unwrap();
    let mut account = ChatAccount::from_record(fake_record(&host, 88), None).unwrap();
    assert!(account.can_infer() && account.signed_in() && !account.needs_refresh());
    assert!(account.connection("x").is_err());
    account.models.push(PlanModel {
        slug: "x".into(),
        display_name: "Fixture X".into(),
    });
    account.model_route = Some(Route::Direct);
    let c = account.connection("x").unwrap();
    assert!(Credential::new(&c, "fake".into()).is_err());
    let key = account.credential(&c, &Route::Direct).unwrap();
    assert!(key.seal().is_err());
    assert!(key.plan.as_ref().unwrap().valid(&c, &Route::Direct));
    assert!(account.credential(&c, &Route::Blocked).is_err());
    let mut invalid = c.clone();
    invalid.base = "https://fixture.invalid/v1".into();
    assert!(account.credential(&invalid, &Route::Direct).is_err());
    invalid = c.clone();
    invalid.stream = false;
    assert!(invalid.validate(false).is_err());
    invalid = c.clone();
    invalid.temperature_milli = Some(50);
    assert!(invalid.validate(false).is_err());

    let cipher = account.seal().unwrap();
    assert!(!cipher.contains("fake-access-token"));
    assert!(ChatAccount::open(&host, 88, &cipher).is_err()); // other owner
    assert!(ChatAccount::open(&host, 89, &cipher).is_err());
    assert!(ChatAccount::open(&new_chat_host_id().unwrap(), 88, &cipher).is_err());
    let mut ai = Research::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let outcome = runtime.block_on(account.sign_out(&mut ai, &Route::Blocked));
    assert_eq!(outcome, Logout::LocalOnly);
    assert!(!key.plan.as_ref().unwrap().valid(&c, &Route::Direct));
    assert!(!account.signed_in() && !account.can_infer());
    assert_ne!(account.seal().unwrap(), cipher);
    drop(account);
    let mut restored = ChatAccount::open(&host, 88, &cipher).unwrap();
    assert!(restored.models().is_empty() && restored.can_infer());
    restored
        .record
        .session
        .as_mut()
        .unwrap()
        .scopes
        .retain(|s| s != "chatgpt.tokens.use.direct");
    assert!(restored.signed_in() && !restored.can_infer());
}

#[cfg(windows)]
#[test]
fn no_direct_use_after_expiry_or_logout() {
    let host = new_chat_host_id().unwrap();
    let mut profile = fake_record(&host, 89);
    profile.session.as_mut().unwrap().expires = unix().unwrap() - 1;
    let mut account = ChatAccount::from_record(profile, None).unwrap();
    assert!(account.signed_in() && !account.can_infer() && account.needs_refresh());
    account.record.session = None;
    assert!(!account.signed_in());
    let cipher = account.seal().unwrap();
    drop(account);
    let out = ChatAccount::open(&host, 89, &cipher).unwrap();
    assert!(!out.signed_in());
    assert!(out.record.client_id == "oaiapp_fixture" && out.record.identity.subject == "synthetic");
}
