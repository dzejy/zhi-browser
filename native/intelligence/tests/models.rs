//! Loopback integration tests. No external credentials, account or network.
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use zhi_intelligence::*;

const TARGET: Target = Target {
    workspace: 8,
    environment: 5,
    tab: 13,
    document: 7,
};
const KEY: &str = "synthetic-test-secret-A";
const ANSWER: &str = "雪山与晨光";
const TIMEOUT: Duration = Duration::from_secs(8);
#[test]
fn explicit_service_routing_and_no_implicit_session_switch() {
    let mock = Mock::text(
        200,
        "application/json",
        r#"{"choices":[{"message":{"content":"ok"}}]}"#,
    );
    let ai = Research::default();
    let current = mock.conn(Protocol::Chat);
    let mut alt = current.clone();
    alt.id += 1;
    alt.local_only = true;
    let direct = Route::Direct;
    let choices = [
        Candidate {
            connection: &current,
            route: &direct,
            authorized: true,
            available: true,
            proofs: &[],
        },
        Candidate {
            connection: &alt,
            route: &direct,
            authorized: true,
            available: true,
            proofs: &[],
        },
    ];
    let mut pref = Preferences {
        workspace_action: Some(7),
        action: Some(8),
        workspace: Some(7),
        personal: Some(7),
        selected: None,
    };
    assert_eq!(
        pref.select(&ai, TARGET, &choices, None, false, &[])
            .unwrap()
            .reason,
        ChoiceReason::WorkspaceAction
    );
    assert_eq!(
        pref.select(&ai, TARGET, &choices, None, true, &[])
            .unwrap()
            .reason,
        ChoiceReason::Action
    );
    assert_eq!(
        pref.select(&ai, TARGET, &choices, Some(&alt), false, &[])
            .unwrap()
            .reason,
        ChoiceReason::Session
    );
    assert!(
        pref.select(&ai, TARGET, &choices, Some(&current), true, &[])
            .is_err()
    );
    assert!(
        pref.select(&ai, TARGET, &choices, None, false, &[Capability::Vision])
            .is_err()
    );
    pref.selected = Some(8);
    let choice = pref
        .select(&ai, TARGET, &choices, Some(&current), false, &[])
        .unwrap();
    assert!(choice.fork_required && choice.reason == ChoiceReason::ThisTime);
    pref.selected = Some(99);
    assert!(
        pref.select(&ai, TARGET, &choices, None, false, &[])
            .is_err()
    );
    assert_eq!(mock.count(), 0);
}

#[test]
fn presets_do_not_implicitly_gain_data_or_network_and_proofs_expire() {
    let service = Mock::text(
        200,
        "application/json",
        r#"{"choices":[{"message":{"content":"{\"answer\":\"7295\"}"}}]}"#,
    );
    let mut ai = Research::default();
    let c = service.conn(Protocol::Chat);
    let r = Route::Direct;
    let candidate = Candidate {
        connection: &c,
        route: &r,
        authorized: true,
        available: true,
        proofs: &[],
    };
    let actions = ActionTemplate::presets();
    for a in &actions {
        a.validate().unwrap();
    }
    assert_eq!(
        actions
            .iter()
            .take(5)
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>(),
        ["省流版本", "丁真一下", "全网通缉", "大司马模式", "你问我答"]
    );
    let page = pages(1);
    assert!(
        actions[0]
            .preview(&mut ai, TARGET, &candidate, "", &page)
            .is_ok()
    );
    assert!(
        actions[2]
            .preview(&mut ai, TARGET, &candidate, "", &page)
            .is_err()
    );
    assert!(
        actions[6]
            .preview(&mut ai, TARGET, &candidate, "", &page)
            .is_err()
    );
    let mut custom = actions[0].clone();
    custom.output = Output::Json;
    let edited = actions[0].edit(custom).unwrap();
    assert_eq!(edited.version, 2);
    assert!(
        edited
            .preview(&mut ai, TARGET, &candidate, "", &page)
            .is_err()
    );
    let probe = ai.probe(&c, TARGET, &r, Capability::Json).unwrap();
    assert!(probe.preview().structured_output());
    assert_eq!(service.count(), 0);
    let active = ai.start_probe(probe, &c, &r, None).unwrap();
    let e = wait(&mut ai, active.request());
    let proof = active.verify(&e).unwrap();
    let list = [proof];
    let confirmed = Candidate {
        proofs: &list,
        ..candidate
    };
    let p = edited
        .preview(&mut ai, TARGET, &confirmed, "", &page)
        .unwrap();
    let id = ai.send(p, &c, &r, None).unwrap();
    assert_eq!(wait(&mut ai, id).state, AiState::Completed);
    assert_eq!(
        service.observed.lock().unwrap()[1].1["response_format"]["type"],
        "json_object"
    );
    ai.revoke_connection(c.id);
    assert!(
        edited
            .preview(&mut ai, TARGET, &confirmed, "", &page)
            .is_err()
    );
    assert_eq!(service.count(), 2);
}
fn collect_round(ai: &mut Research, study: &mut Study) {
    let until = Instant::now() + TIMEOUT;
    while !study.done() {
        assert!(Instant::now() < until);
        if let Some(e) = ai.poll() {
            let mut wrong = e.clone();
            wrong.target.workspace += 1;
            assert!(!study.accept(&wrong));
            assert!(study.accept(&e));
            if e.state.is_terminal() {
                assert!(!study.accept(&e));
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn same_thirty_sources_parallel_failure_review_and_expiry() {
    let ok = Mock::text(
        200,
        "application/json",
        r#"{"choices":[{"message":{"content":"“晨光、海拔”[1]\n“资料中不存在”[2] [31]"},"finish_reason":"stop"}]}"#,
    );
    let broken = Mock::text(503, "application/json", "{}");
    let third = Mock::text(
        200,
        "application/json",
        r#"{"choices":[{"message":{"content":"未验证的总结"},"finish_reason":"stop"}]}"#,
    );
    let a = ok.conn(Protocol::Chat);
    let mut b = broken.conn(Protocol::Chat);
    b.id = 8;
    b.max_chars = 630;
    let mut c = third.conn(Protocol::Chat);
    c.id = 9;
    let route = Route::Direct;
    let mut ai = Research::default();
    let budget = ai.budget(5).unwrap();
    let recips = [(a.clone(), route.clone()), (b.clone(), route.clone())];
    let mut all = pages(30);
    all[0].body = format!("{}{}", all[0].body, "雪".repeat(300));
    let p = ai.round(TARGET, "对照原文", &all, &recips, budget).unwrap();
    assert!(p.previews()[0].materials()[0].truncated);
    assert_eq!(
        p.previews()[0].materials()[0].body,
        p.previews()[1].materials()[0].body
    );
    let mut settings = [
        (a.clone(), route.clone(), None),
        (b.clone(), Route::Blocked, None),
    ];
    assert!(ai.start_round(p, &settings).is_err());
    assert_eq!(ai.remaining(budget), 5);
    assert_eq!(ok.count(), 0);
    settings[1].1 = route.clone();
    let p = ai.round(TARGET, "对照原文", &all, &recips, budget).unwrap();
    let mut study = ai.start_round(p, &settings).unwrap();
    thread::sleep(Duration::from_millis(25)); // view closed while the service runs
    collect_round(&mut ai, &mut study);
    assert_eq!(study.columns()[0].state(), AiState::Completed);
    assert_eq!(study.columns()[1].state(), AiState::Paused);
    assert!(study.columns()[1].uncertain());
    assert!(study.retry(&mut ai, 1, false).is_err());
    assert!(study.retry(&mut ai, 1, true).is_ok());
    assert_eq!(
        ok.observed.lock().unwrap()[0].1["messages"],
        broken.observed.lock().unwrap()[0].1["messages"]
    );
    let refs = study.citations(0);
    assert_eq!(refs.len(), 3);
    assert_eq!(refs[0].location, Location::Exact);
    assert_eq!(refs[0].verdict, Verdict::Unverified);
    assert_eq!(
        &all[0].body[refs[0].start.unwrap()..refs[0].end.unwrap()],
        "晨光、海拔"
    );
    assert_eq!(refs[1].location, Location::MissingExcerpt);
    assert_eq!(refs[1].conclusion_line, 1);
    assert_eq!(refs[2].location, Location::UnknownSource);
    let dest = [(c.clone(), route.clone())];
    let current = [(c.clone(), route.clone(), None)];
    assert!(
        study
            .follow_up(&mut ai, RoundKind::Review, "复核", &[1], &[], &dest)
            .is_err()
    );
    let p = study
        .follow_up(&mut ai, RoundKind::Review, "复核", &[0], &[1], &dest)
        .unwrap();
    assert!(p.summary().contains("原始回答") && p.parent() == Some(study.id()));
    assert_eq!(p.previews()[0].materials().len(), 2);
    let mut review = ai.start_round(p, &current).unwrap();
    collect_round(&mut ai, &mut review);
    let body = third.observed.lock().unwrap()[0].1.to_string();
    assert!(body.contains("原始回答") && !body.contains("山脉调查 2"));
    let p = review
        .follow_up(&mut ai, RoundKind::Synthesis, "汇总", &[0], &[], &dest)
        .unwrap();
    // A dependency on the entire original batch survives two handoffs.
    ai.forget_source(30);
    assert!(ai.start_round(p, &current).is_err());
    assert!(
        study
            .follow_up(&mut ai, RoundKind::Review, "复核", &[0], &[], &dest)
            .is_err()
    );
    assert!(ai.preview(&a, TARGET, &route, "旧资料", &all).is_err());
    assert_eq!(ai.remaining(budget), 2);
    assert_eq!((ok.count(), broken.count(), third.count()), (1, 1, 1));
    println!(
        "T13/T31 thirty identical excerpts in two requests, 503 alone paused, explicit review sent one answer, deletion blocked all descendants, requests=3"
    );
}

#[test]
fn local_task_cannot_branch_to_cloud_or_retain_access_after_stop() {
    let ok = Mock::text(
        200,
        "application/json",
        r#"{"choices":[{"message":{"content":"本地结果"}}]}"#,
    );
    let mut c = ok.conn(Protocol::Chat);
    c.local_only = true;
    let remote = Connection::new(
        9,
        "remote",
        Protocol::Chat,
        "https://fixture.invalid/v1",
        "never",
    );
    let r = Route::Direct;
    let mut ai = Research::default();
    let budget = ai.budget(4).unwrap();
    let local = [(c.clone(), r.clone())];
    let cloud = [(remote, r.clone())];
    let p = ai.round(TARGET, "试验", &pages(2), &local, budget).unwrap();
    let mut study = ai.start_round(p, &[(c.clone(), r, None)]).unwrap();
    collect_round(&mut ai, &mut study);
    assert!(
        study
            .follow_up(&mut ai, RoundKind::Branch, "换服务", &[], &[1], &cloud)
            .is_err()
    );
    assert!(
        study
            .follow_up(&mut ai, RoundKind::Review, "互审", &[0], &[], &cloud)
            .is_err()
    );
    assert!(
        study
            .follow_up(&mut ai, RoundKind::Synthesis, "汇总", &[0], &[], &local)
            .is_ok()
    );
    ai.revoke_connection(c.id);
    assert!(
        study
            .follow_up(&mut ai, RoundKind::Synthesis, "汇总", &[0], &[], &local)
            .is_err()
    );
    assert_eq!(ok.count(), 1);
}

fn wait(ai: &mut Research, id: u64) -> AiEvent {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if let Some(event) = ai.poll() {
            assert!(!event.text.contains(KEY));
            assert!(!event.error.clone().unwrap_or_default().contains(KEY));
            assert_eq!(event.id, id);
            if event.state.is_terminal() {
                return event;
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    panic!("no terminal event for {id}")
}

fn read_request(stream: &mut TcpStream) -> (String, Value) {
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut data = vec![];
    let mut buf = [0; 4096];
    loop {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0);
        data.extend_from_slice(&buf[..n]);
        if let Some(end) = data.windows(4).position(|s| s == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&data[..end]);
            let len = headers
                .lines()
                .find_map(|s| {
                    s.to_lowercase()
                        .strip_prefix("content-length: ")
                        .and_then(|l| l.parse::<usize>().ok())
                })
                .unwrap_or_default();
            if data.len() >= end + 4 + len {
                let body = if len > 0 {
                    serde_json::from_slice(&data[end + 4..end + 4 + len]).unwrap()
                } else {
                    Value::Null
                };
                return (headers.into_owned(), body);
            }
        }
    }
}

struct Mock {
    base: String,
    observed: Arc<Mutex<Vec<(String, Value)>>>,
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Mock {
    fn new(respond: impl Fn(TcpStream) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        let observed = Arc::new(Mutex::new(vec![]));
        let calls = observed.clone();
        let reply = Arc::new(respond);
        let worker = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let mut children = Vec::new();
            while rx.try_recv().is_err() {
                match listener.accept() {
                    Ok((mut conn, _)) => {
                        let reply = reply.clone();
                        let calls = calls.clone();
                        children.push(thread::spawn(move || {
                            conn.set_nonblocking(false).unwrap();
                            let data = read_request(&mut conn);
                            calls.lock().unwrap().push(data);
                            reply(conn);
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1))
                    }
                    Err(e) => panic!("{e}"),
                }
            }
            for h in children {
                h.join().unwrap();
            }
        });
        Self {
            base,
            observed,
            stop: tx,
            worker: Some(worker),
        }
    }
    fn text(status: u16, mime: &str, body: &str) -> Self {
        let bytes = format!(
            "HTTP/1.1 {status} Synthetic\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        Self::new(move |mut conn| {
            for chunk in bytes.as_bytes().chunks(5) {
                if conn.write_all(chunk).is_err() {
                    break;
                }
            }
        })
    }
    fn conn(&self, protocol: Protocol) -> Connection {
        Connection::new(7, "测试连接", protocol, &self.base, "local-test")
    }
    fn count(&self) -> usize {
        self.observed.lock().unwrap().len()
    }
}
impl Drop for Mock {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

fn pages(n: u64) -> Vec<Material> {
    (1..=n)
        .map(|i| {
            Material::text(
                i,
                Target {
                    tab: 100 + i,
                    ..TARGET
                },
                &format!("山脉调查 {i}"),
                &format!("https://library.invalid/{i}?personal=private#private"),
                &format!("测试第 {i} 篇。晨光、海拔和日期。"),
            )
            .version(i)
        })
        .collect()
}

#[test]
fn five_protocols_frozen_input_and_stream() {
    for (protocol, path, body) in [
        (
            Protocol::Chat,
            "/v1/chat/completions",
            "data: {\"choices\":[{\"delta\":{\"content\":\"雪山与晨光\"}}],\"usage\":{\"prompt_tokens\":8}}\n\ndata: [DONE]\n\n",
        ),
        (
            Protocol::Responses,
            "/v1/responses",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"雪山与晨光\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":8}}}\n\n",
        ),
        (
            Protocol::Anthropic,
            "/v1/messages",
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":8}}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"雪山与晨光\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        ),
        (
            Protocol::Gemini,
            "/v1beta/models/local-test:streamGenerateContent?alt=sse",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"雪山与晨光\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":8}}\n\n",
        ),
        (
            Protocol::Ollama,
            "/api/chat",
            "{\"message\":{\"content\":\"雪山与晨光\"},\"done\":false}\n{\"message\":{\"content\":\"\"},\"prompt_eval_count\":8,\"done\":true}\n",
        ),
    ] {
        let mock = Mock::text(
            200,
            if protocol == Protocol::Ollama {
                "application/x-ndjson"
            } else {
                "text/event-stream"
            },
            body,
        );
        let c = mock.conn(protocol);
        let mut ai = Research::default();
        let mut material = pages(2);
        let p = ai
            .preview(&c, TARGET, &Route::Direct, "对照", &material)
            .unwrap();
        assert_eq!(mock.count(), 0);
        assert!(p.summary().contains("2 项资料"));
        material[0].body = "changed".into();
        let key = Credential::new(&c, KEY.to_owned()).unwrap();
        let job = ai.send(p, &c, &Route::Direct, Some(&key)).unwrap();
        let e = wait(&mut ai, job);
        assert_eq!(e.state, AiState::Completed, "{e:?}");
        assert_eq!(e.text, ANSWER);
        assert_eq!(e.usage.input, Some(8));
        assert_eq!(e.delivery, Delivery::Acknowledged);
        assert_eq!(mock.count(), 1);
        let items = mock.observed.lock().unwrap();
        let (headers, v) = &items[0];
        assert!(headers.starts_with(&format!("POST {path} ")), "{headers}");
        let expected = match protocol {
            Protocol::Anthropic => "x-api-key: ",
            Protocol::Gemini => "x-goog-api-key: ",
            _ => "authorization: Bearer ",
        };
        assert!(headers.contains(&format!("{expected}{KEY}")));
        assert!(!headers.contains("cookie:"));
        let body = v.to_string();
        assert!(
            body.contains("晨光") && body.contains("山脉调查 1") && body.contains("山脉调查 2")
        );
        assert!(!body.contains("private") && !body.contains(KEY) && !body.contains("changed"));
        if protocol == Protocol::Responses {
            assert!(v["input"].is_array());
            assert_eq!(v["store"], false);
            assert!(v.get("temperature").is_none());
        }
        println!("R5 {protocol:?} {path} stream ok, requests=1, UTF-8 and input count verified");
    }
}

#[test]
fn protocols_without_stream_and_model_discovery() {
    for (protocol, path, response) in [
        (
            Protocol::Chat,
            "/v1/models",
            json!({"choices":[{"message":{"content":"雪"}}]}),
        ),
        (
            Protocol::Responses,
            "/v1/models",
            json!({"output":[{"content":[{"type":"output_text","text":"雪"}]}]}),
        ),
        (
            Protocol::Anthropic,
            "/v1/models",
            json!({"content":[{"type":"text","text":"雪"}]}),
        ),
        (
            Protocol::Gemini,
            "/v1beta/models",
            json!({"candidates":[{"content":{"parts":[{"text":"雪"}]}}]}),
        ),
        (
            Protocol::Ollama,
            "/api/tags",
            json!({"message":{"content":"雪"},"done":true}),
        ),
    ] {
        let service = Mock::text(200, "application/json", &response.to_string());
        let mut c = service.conn(protocol);
        c.stream = false;
        let mut ai = Research::default();
        let p = ai.preview(&c, TARGET, &Route::Direct, "提问", &[]).unwrap();
        let id = ai.send(p, &c, &Route::Direct, None).unwrap();
        assert_eq!(wait(&mut ai, id).text, "雪");
        let list = Mock::text(
            200,
            "application/json",
            r#"{"models":[{"name":"models/alpha"},{"name":"alpha"},{"name":"beta"}]}"#,
        );
        c.base = list.base.clone();
        c.model.clear();
        let id = ai.discover(&c, TARGET, &Route::Direct, None).unwrap();
        let e = wait(&mut ai, id);
        assert!(e.discovery);
        assert_eq!(e.models, ["alpha", "beta"]);
        assert!(
            list.observed.lock().unwrap()[0]
                .0
                .starts_with(&format!("GET {path} "))
        );
    }
}

#[test]
fn thirty_sources_revoke_budget_and_route_changes() {
    let service = Mock::text(
        200,
        "application/json",
        r#"{"choices":[{"message":{"content":"ok"}}]}"#,
    );
    let mut ai = Research::default();
    let mut c = service.conn(Protocol::Chat);
    let budget = ai.budget(2).unwrap();
    let all = pages(30);
    let mut p = Vec::new();
    for batch in all.chunks(10) {
        p.push(
            ai.preview(&c, TARGET, &Route::Direct, "汇总", batch)
                .unwrap()
                .with_budget(budget),
        );
    }
    let id = ai.send(p.remove(0), &c, &Route::Direct, None).unwrap();
    assert_eq!(wait(&mut ai, id).state, AiState::Completed);
    ai.revoke_source(11);
    assert!(ai.send(p.remove(0), &c, &Route::Direct, None).is_err());
    ai.revoke_environment(TARGET.environment);
    assert!(ai.send(p.remove(0), &c, &Route::Direct, None).is_err());
    assert_eq!(ai.remaining(budget), 1);
    let item = ai
        .preview(&c, TARGET, &Route::Direct, "汇总", &all)
        .unwrap();
    c.base.push_str("/v1");
    assert!(ai.send(item, &c, &Route::Direct, None).is_err());
    let frozen = ai
        .preview(&c, TARGET, &Route::Direct, "汇总", &all)
        .unwrap();
    ai.revoke_connection(c.id);
    assert!(ai.send(frozen, &c, &Route::Direct, None).is_err());
    let frozen = ai
        .preview(&c, TARGET, &Route::Direct, "汇总", &all)
        .unwrap();
    assert!(ai.send(frozen, &c, &Route::Blocked, None).is_err());
    assert_eq!(service.count(), 1);
    let retry = ai
        .preview(&c, TARGET, &Route::Direct, "汇总", &all)
        .unwrap()
        .with_budget(budget);
    let id = ai.send(retry, &c, &Route::Direct, None).unwrap();
    assert_eq!(wait(&mut ai, id).state, AiState::Completed);
    assert_eq!(ai.remaining(budget), 0);
    let over = ai
        .preview(&c, TARGET, &Route::Direct, "互审", &all)
        .unwrap()
        .with_budget(budget);
    assert!(ai.send(over, &c, &Route::Direct, None).is_err());
    assert_eq!(service.count(), 2);
    assert!(
        service.observed.lock().unwrap()[1]
            .1
            .to_string()
            .contains("山脉调查 30")
    );
    println!(
        "T13/T31 30-source review, selected deletion, network/recipient change and exhausted budget, server-observed requests=2"
    );
}

#[test]
fn cross_identity_stale_duplicate_or_unapproved_material_is_denied() {
    let mut ai = Research::default();
    let c = Connection::new(
        1,
        "非真实",
        Protocol::Chat,
        "https://invalid.example",
        "test",
    );
    let a = pages(1).remove(0);
    let mut b = a.clone();
    b.target.environment += 1;
    let mut d = a.clone();
    d.target = TARGET;
    d.target.document -= 1;
    for batch in [
        vec![a.clone(), a.clone()],
        vec![b],
        vec![d],
        vec![a.restricted()],
        pages(31),
    ] {
        assert!(
            ai.preview(&c, TARGET, &Route::Direct, "测试", &batch)
                .is_err()
        );
    }
    let p = ai.preview(&c, TARGET, &Route::Direct, "测试", &[]).unwrap();
    assert!(ai.send(p, &c, &Route::Direct, None).is_err());
    for url in [
        "https://test.invalid/?token=bad",
        "https://bad:secret@example.org",
        "http://example.invalid",
        "file:///x",
        "http://localhost/path#fragment",
    ] {
        assert!(
            Connection::new(1, "端点", Protocol::Chat, url, "model")
                .validate(false)
                .is_err()
        );
    }
    assert!(ai.poll().is_none());
}

#[test]
fn redirect_rejected_and_no_implicit_network_fallback() {
    let destination = Mock::text(200, "application/json", "{}");
    let target = destination.base.clone();
    let source = Mock::new(move |mut s| {
        let _ = write!(
            s,
            "HTTP/1.1 307 Redirect\r\nLocation: {target}\r\nContent-length: 0\r\nConnection: close\r\n\r\n"
        );
    });
    let mut ai = Research::default();
    let mut c = source.conn(Protocol::Chat);
    let key = Credential::new(&c, KEY.into()).unwrap();
    let p = ai.preview(&c, TARGET, &Route::Direct, "测试", &[]).unwrap();
    let id = ai.send(p, &c, &Route::Direct, Some(&key)).unwrap();
    assert!(wait(&mut ai, id).error.unwrap().contains("307"));
    assert_eq!(destination.count(), 0);
    assert_eq!(source.count(), 1);
    let proxy = Mock::text(
        200,
        "application/json",
        r#"{"choices":[{"message":{"content":"代理已收到"}}]}"#,
    );
    let route = Route::Proxy(proxy.base.clone());
    c.base = destination.base.clone();
    let p = ai.preview(&c, TARGET, &route, "代理测试", &[]).unwrap();
    let id = ai.send(p, &c, &route, None).unwrap();
    assert_eq!(wait(&mut ai, id).text, "代理已收到");
    assert_eq!(proxy.count(), 1);
    assert_eq!(destination.count(), 0);
    drop(proxy);
    let p = ai.preview(&c, TARGET, &route, "代理故障", &[]).unwrap();
    let id = ai.send(p, &c, &route, None).unwrap();
    assert!(wait(&mut ai, id).error.is_some());
    assert_eq!(destination.count(), 0);
    assert!(
        ai.preview(&c, TARGET, &Route::Blocked, "网络已停", &[])
            .is_err()
    );
    println!("T30 proxy requests=1, redirected target=0, direct fallback=0");
}

#[test]
fn socks_route_hands_name_to_loopback_proxy_and_does_not_retry() {
    for bad in [
        "socks5://127.0.0.1:0",
        "socks5://127.0.0.1:1/path",
        "socks5://proxy.invalid:1080",
        "socks5://user@127.0.0.1:1080",
    ] {
        assert!(Route::Proxy(bad.into()).label().is_err());
    }
    let entry = TcpListener::bind("127.0.0.1:0").unwrap();
    let route = Route::Proxy(format!("socks5://{}", entry.local_addr().unwrap()));
    entry.set_nonblocking(true).unwrap();
    let responder = thread::spawn(move || {
        let deadline = Instant::now() + TIMEOUT;
        let mut socket = until_accept(&entry, deadline);
        // Windows inherits nonblocking mode from the listening socket.
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(TIMEOUT)).unwrap();
        let mut greeting = [0u8; 2];
        socket.read_exact(&mut greeting).unwrap();
        assert_eq!(greeting[0], 5);
        socket
            .read_exact(&mut vec![0; greeting[1] as usize])
            .unwrap();
        socket.write_all(&[5, 0]).unwrap();
        let mut head = [0u8; 5];
        socket.read_exact(&mut head).unwrap();
        assert_eq!(&head[..4], &[5, 1, 0, 3]);
        let mut name = vec![0; head[4] as usize];
        socket.read_exact(&mut name).unwrap();
        assert_eq!(name.as_slice(), b"fixture.invalid");
        let mut port = [0u8; 2];
        socket.read_exact(&mut port).unwrap();
        assert_eq!(u16::from_be_bytes(port), 443);
        socket.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
        entry
    });
    let mut ai = Research::default();
    let c = Connection::new(
        12,
        "测试",
        Protocol::Chat,
        "https://fixture.invalid/v1",
        "test",
    );
    let key = Credential::new(&c, KEY.into()).unwrap();
    let preview = ai.preview(&c, TARGET, &route, "本地测试", &[]).unwrap();
    let id = ai.send(preview, &c, &route, Some(&key)).unwrap();
    let event = wait(&mut ai, id);
    // Once the request entered send(), any transport failure pauses the
    // request. Only an acknowledged failure is marked Failed.
    assert_eq!(event.state, AiState::Paused);
    assert_eq!(event.delivery, Delivery::Uncertain);
    let entry = responder.join().unwrap();
    assert_eq!(
        entry.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
fn until_accept(listener: &TcpListener, deadline: Instant) -> TcpStream {
    loop {
        if let Ok((socket, _)) = listener.accept() {
            return socket;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn cancellation_timeout_and_unknown_outcomes_do_not_replay() {
    let slow = Mock::new(|mut s| {
        let _=s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"prefix\"}}]}\n\n");
        let mut probe = [0; 8];
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let _ = s.read(&mut probe);
    });
    let mut ai = Research::default();
    let mut c = slow.conn(Protocol::Chat);
    for stop in [true, false] {
        c.timeout_secs = if stop { 5 } else { 1 };
        let p = ai.preview(&c, TARGET, &Route::Direct, "停止", &[]).unwrap();
        let id = ai.send(p, &c, &Route::Direct, None).unwrap();
        let deadline = Instant::now() + TIMEOUT;
        loop {
            assert!(Instant::now() < deadline);
            if let Some(e) = ai.poll() {
                assert!(!e.state.is_terminal(), "{e:?}");
                if e.state == AiState::Streaming {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
        if stop {
            ai.cancel(id);
        }
        let result = wait(&mut ai, id);
        assert_eq!(result.text, "prefix");
        assert_eq!(result.delivery, Delivery::Uncertain);
        assert_eq!(
            result.state,
            if stop {
                AiState::Cancelled
            } else {
                AiState::Paused
            }
        );
    }
    assert_eq!(slow.count(), 2);
    for code in [401, 402, 429, 503] {
        let server = Mock::text(code, "text/plain", KEY);
        let c = server.conn(Protocol::Chat);
        let p = ai.preview(&c, TARGET, &Route::Direct, "失败", &[]).unwrap();
        let id = ai.send(p, &c, &Route::Direct, None).unwrap();
        let e = wait(&mut ai, id);
        assert!(e.error.unwrap().contains(&code.to_string()));
        assert_eq!(
            e.state,
            if code == 503 {
                AiState::Paused
            } else {
                AiState::Failed
            }
        );
        assert_eq!(
            e.delivery,
            if code == 503 {
                Delivery::Uncertain
            } else {
                Delivery::Acknowledged
            }
        );
        assert_eq!(server.count(), 1);
    }
    let broken = Mock::text(
        200,
        "text/event-stream",
        "data: {\"choices\":[{\"delta\":{\"content\":\"半段\"}}]}\n\n",
    );
    let c = broken.conn(Protocol::Chat);
    let p = ai.preview(&c, TARGET, &Route::Direct, "断流", &[]).unwrap();
    let id = ai.send(p, &c, &Route::Direct, None).unwrap();
    let e = wait(&mut ai, id);
    assert!(e.error.is_some());
    assert_eq!(e.text, "半段");
    assert_eq!(broken.count(), 1);
    println!(
        "T12 cancel, timeout, partial close, 401/402/429/503 each exactly one provider request"
    );
}
