//! Expects a dedicated, offline Ollama QA server on the given loopback port.
//! Tests actual model discovery, a frozen source, streaming and cancellation
//! via the same API as Zhi. Neither an API key nor a user's profile is read.
use serde_json::json;
use std::time::{Duration, Instant};
use zhi_intelligence::{AiEvent, AiState, Connection, Material, Protocol, Research, Route, Target};

const DOC: Target = Target {
    workspace: 1,
    environment: 1,
    tab: 2,
    document: 3,
};
const MODEL: &str = "qwen2.5:0.5b";

fn wait(ai: &mut Research, id: u64, cancel: bool) -> Result<AiEvent, String> {
    let until = Instant::now() + Duration::from_secs(120);
    let mut updates = 0usize;
    let mut first = None;
    while Instant::now() < until {
        if let Some(e) = ai.poll() {
            assert_eq!((e.id, e.target), (id, DOC));
            if e.state == AiState::Streaming && !e.text.is_empty() {
                updates += 1;
                first.get_or_insert(e.elapsed_ms);
                if cancel {
                    ai.cancel(id);
                }
            }
            if e.state.is_terminal() {
                println!(
                    "{}",
                    json!({"state":e.state,"ms":e.elapsed_ms,"first_ms":first,
                    "stream_updates":updates, "discovery":e.discovery, "models":e.models,
                    "delivery":e.delivery,"usage":e.usage,"output":e.text,"error":e.error})
                );
                if e.state
                    != if cancel {
                        AiState::Cancelled
                    } else {
                        AiState::Completed
                    }
                {
                    return Err(e.error.unwrap_or_else(|| "请求未得到预期状态".into()));
                }
                if !e.discovery && (e.text.trim().is_empty() || cancel && updates == 0) {
                    return Err("模型没有返回内容".into());
                }
                return Ok(e);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    ai.cancel(id);
    Err("服务未按时响应".into())
}

fn main() -> Result<(), String> {
    let port = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|p| *p > 1024)
        .ok_or("只允许隔离服务端口")?;
    let mut ai = Research::default();
    for (i, protocol) in [Protocol::Ollama, Protocol::Chat].into_iter().enumerate() {
        let mut c = Connection::new(
            (i + 1) as u64,
            "本机测试",
            protocol,
            format!("http://127.0.0.1:{port}"),
            MODEL,
        );
        c.local_only = true;
        c.output_tokens = 96;
        c.temperature_milli = Some(0);
        c.stream_usage = true;
        println!(
            "{}",
            json!({"protocol":protocol,"model":MODEL,"local_only":true})
        );
        let id = ai.discover(&c, DOC, &Route::Direct, None)?;
        let ev = wait(&mut ai, id, false)?;
        if !ev.models.iter().any(|m| m == MODEL) {
            return Err("隔离服务缺少测试模型".into());
        }
        let item = Material::text(
            11,
            DOC,
            "测试卡片",
            "https://fixture.invalid/test",
            "雪山图书馆位于杭州。馆内图书可借阅。",
        );
        let p = ai.preview(
            &c,
            DOC,
            &Route::Direct,
            "根据引文，雪山图书馆位于哪个城市？只回答城市名。",
            &[item],
        )?;
        let id = ai.send(p, &c, &Route::Direct, None)?;
        let ev = wait(&mut ai, id, false)?;
        if !ev.text.contains("杭州") {
            return Err("模型输出与合成来源不符".into());
        }
        if ev.usage.input.is_none() || ev.usage.output.is_none() {
            return Err("服务缺少用量回执".into());
        }
        let p = ai.preview(
            &c,
            DOC,
            &Route::Direct,
            "Count from 1 to 50, each number on a separate line.",
            &[],
        )?;
        let id = ai.send(p, &c, &Route::Direct, None)?;
        wait(&mut ai, id, true)?;
    }
    ai.stop();
    Ok(())
}
