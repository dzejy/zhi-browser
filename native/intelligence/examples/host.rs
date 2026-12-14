//! Demonstrates the *host* side using one synthetic document and only test
//! inputs. Not installed as part of the product. Press Ctrl+C to terminate.
//! See tests/bridge.rs for two-client process tests and dispatch counts.
use serde_json::json;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use zhi_intelligence::{AgentAction, AgentHub, Effect, Target};

fn main() -> Result<(), String> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("请指定本次测试的 zhi-bridge.exe")?;
    let mut hub = AgentHub::default();
    let instance = hub.start_with_bridge(&path)?;
    println!("instance {instance}");
    let doc = Target {
        workspace: 1,
        environment: 2,
        tab: 3,
        document: 4,
    };
    let mut ordinary = String::new();
    let mut count = 0;
    let lifecycle =
        std::env::args_os().nth(3).as_deref() == Some(std::ffi::OsStr::new("--lifecycle"));
    let mut interrupted = false;
    let started = Instant::now();
    static EOF: AtomicBool = AtomicBool::new(false);
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--exit-on-eof")) {
        std::thread::spawn(|| {
            let _ = std::io::stdin().read_line(&mut String::new());
            EOF.store(true, Ordering::Relaxed);
        });
    }
    while !EOF.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(180) {
        for client in hub.pending() {
            // Synthetic-only authorization. The application substitutes an
            // explicit user decision and a fresh lookup of the current target.
            if hub.grants().is_empty() {
                let Ok(g) = hub.grant(client.offer, doc, true, 90) else {
                    // The applicant changed its request before the decision.
                    continue;
                };
                // Send CEF Grant with g.target, g.lease, g.write, g.ttl_ms.
                println!(
                    "authorized client={} pid={} tab={}",
                    client.process, client.pid, g.target.tab
                );
            } else {
                hub.reject(client.offer);
            }
        }
        while let Some(g) = hub.take_revoked() {
            // In the browser, send CEF Grant(lease=0) here.
            let disconnected = hub.client(g.client).is_none();
            println!("revoked tab={} disconnected={disconnected}", g.target.tab);
        }
        // Synthetic lifecycle tests start with a bounded read-only wait.
        // Cancel only after its arrival has been confirmed by the host.
        if lifecycle
            && !interrupted
            && let Some(g) = hub.grants().into_iter().find(|g| hub.in_progress(*g) > 0)
        {
            hub.revoke(g.target.tab);
            if !hub.audit().last().is_some_and(|a| {
                a.client == g.client
                    && a.effect == Effect::Blocked
                    && a.label
                        == (AgentAction::Wait {
                            milliseconds: 10000,
                        })
                        .label()
            }) {
                return Err("合成客户端未进入等待状态".into());
            }
            interrupted = true;
            println!("fixture-wait-blocked");
        }
        if let Some(req) = hub.poll() {
            if req.requires_confirmation() {
                // Browser shows its own confirmation dialog and either calls
                // hub.approve(&req) or hub.deny(req). This test denies both.
                hub.deny(req);
                continue;
            }
            let id = req.id;
            let mut delayed = None;
            let accepted=hub.dispatch(req,Some(doc),|action|{
                count+=1;
                match action{
                    AgentAction::Observe|AgentAction::Capture=>Ok(Some(json!({
                        "title":"雪山测试页","url":"https://synthetic.invalid/doc","text":"只读测试资料",
                        "elements":[{"element":"ordinary","type":"text","label":"普通文本"}]
                    }))),
                    AgentAction::Fill{element,text} if element=="ordinary"=>{
                        ordinary.clone_from(text);
                        // Simulate an asynchronously confirmed CEF result.
                        delayed=Some(json!({"ok":true}));
                        Ok(None)
                    }
                    AgentAction::Scroll{..}=>Ok(Some(json!({"ok":true}))),
                    _=>Err("测试页不接受此操作".into())
                }
            });
            if let Some(frame) = delayed {
                hub.complete(id, Some(doc), Ok(frame));
            }
            println!(
                "request={id} accepted={} dispatches={count} chars={}",
                accepted.is_ok(),
                ordinary.chars().count()
            );
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    hub.revoke(doc.tab);
    hub.stop();
    Ok(())
}
