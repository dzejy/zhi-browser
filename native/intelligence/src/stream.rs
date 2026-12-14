//! Incremental UTF-8, SSE and NDJSON parsing. A socket EOF is not a
//! completion event; keep the already received text on interruption.
use crate::{Protocol, Usage, scrub};
use serde_json::Value;
use std::collections::HashSet;

const MAX_FRAME: usize = 2 * 1024 * 1024;
const MAX_BODY: usize = 16 * 1024 * 1024;
const MAX_TEXT: usize = 4 * 1024 * 1024;
const MALFORMED: &str = "模型返回的格式异常，请检查协议设置";
const HUGE: &str = "模型响应超过大小上限，已停止接收";
const CALL_IGNORED: &str = "模型要求调用工具。此请求未授权工具执行，已保留已收到的文字";
const PROBE_FAILED: &str = "未收到匹配的单次函数声明。本次没有执行任何工具";

fn single(v: &Value) -> Result<&Value, String> {
    v.as_array()
        .filter(|v| v.len() == 1)
        .and_then(|v| v.first())
        .ok_or_else(|| PROBE_FAILED.to_owned())
}

pub(crate) struct Stream {
    protocol: Protocol,
    event_stream: bool,
    bytes: Vec<u8>,
    frame: String,
    event_id: String,
    seen: HashSet<String>,
    total: usize,
    pub(crate) answer: String,
    pub(crate) usage: Usage,
    pub(crate) sources: Vec<String>,
    pub(crate) done: bool,
    chat_stopped: bool,
}

impl Stream {
    pub(crate) fn new(protocol: Protocol, event_stream: bool) -> Self {
        Self {
            protocol,
            event_stream,
            bytes: Vec::new(),
            frame: String::new(),
            event_id: String::new(),
            seen: HashSet::new(),
            total: 0,
            answer: String::new(),
            usage: Usage::default(),
            sources: Vec::new(),
            done: false,
            chat_stopped: false,
        }
    }

    pub(crate) fn push(&mut self, chunk: &[u8]) -> Result<(), String> {
        self.total += chunk.len();
        if self.total > MAX_BODY {
            return Err(HUGE.into());
        }
        for part in chunk.split_inclusive(|&b| b == b'\n') {
            if self.done {
                break;
            }
            self.bytes.extend_from_slice(part);
            if self.bytes.len() > MAX_FRAME {
                return Err(HUGE.into());
            }
            if part.ends_with(b"\n") {
                self.line()?;
            }
        }
        Ok(())
    }

    fn line(&mut self) -> Result<(), String> {
        let raw = std::mem::take(&mut self.bytes);
        let line = std::str::from_utf8(&raw)
            .map_err(|_| "模型返回了无效 UTF-8 数据")?
            .trim_end_matches(['\r', '\n'])
            .trim_start_matches('\u{feff}');
        if !self.event_stream {
            if !line.trim().is_empty() {
                self.consume(line, true)?;
            }
        } else if line.is_empty() {
            self.flush()?;
        } else if let Some(data) = line.strip_prefix("data:") {
            if !self.frame.is_empty() {
                self.frame.push('\n');
            }
            self.frame.push_str(data.strip_prefix(' ').unwrap_or(data));
            if self.frame.len() > MAX_FRAME {
                return Err(HUGE.into());
            }
        } else if let Some(id) = line.strip_prefix("id:") {
            if id.len() > 256 {
                return Err(MALFORMED.into());
            }
            self.event_id = id.trim().to_string();
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        let data = std::mem::take(&mut self.frame);
        let id = std::mem::take(&mut self.event_id);
        if data.trim().is_empty() {
            return Ok(());
        }
        if !id.is_empty() && !self.seen.insert(format!("e{id}")) {
            return Ok(());
        }
        self.consume(data.trim(), true)
    }

    pub(crate) fn finish(&mut self) -> Result<(), String> {
        if !self.done && !self.bytes.is_empty() {
            self.line()?;
        }
        if !self.done && self.event_stream {
            self.flush()?;
        }
        if self.chat_stopped {
            self.done = true;
        }
        if !self.done {
            return Err("模型连接中断，已保留收到的内容，费用与最终结果待核对".into());
        }
        if self.answer.trim().is_empty() {
            return Err("服务未返回可显示的回答".into());
        }
        Ok(())
    }

    pub(crate) fn one(&mut self, raw: &[u8]) -> Result<(), String> {
        self.consume(std::str::from_utf8(raw).map_err(|_| MALFORMED)?, false)?;
        self.finish()
    }
    /// A protocol test, isolated from normal text parsing. Never call a
    /// function or feed untrusted tool names/parameters to the command bus.
    pub(crate) fn check_tool(&mut self, raw: &[u8], marker: &str) -> Result<(), String> {
        if raw.len() > MAX_FRAME {
            return Err(HUGE.into());
        }
        let response: Value = serde_json::from_slice(raw).map_err(|_| MALFORMED)?;
        if !response.is_object() || !response["error"].is_null() {
            return Err(PROBE_FAILED.into());
        }
        self.usage(&response["usage"]);
        let (name, args) = match self.protocol {
            Protocol::Chat => {
                let item = single(&response["choices"])?;
                let call = single(&item["message"]["tool_calls"])?;
                if item["finish_reason"] != "tool_calls" || call["type"] != "function" {
                    return Err(PROBE_FAILED.into());
                }
                (&call["function"]["name"], &call["function"]["arguments"])
            }
            Protocol::Responses => {
                if response["status"] != "completed" {
                    return Err(PROBE_FAILED.into());
                }
                let mut items = response["output"]
                    .as_array()
                    .ok_or(PROBE_FAILED)?
                    .iter()
                    .filter(|v| v["type"] != "reasoning");
                let call = items.next().ok_or(PROBE_FAILED)?;
                if call["type"] != "function_call" || items.next().is_some() {
                    return Err(PROBE_FAILED.into());
                }
                (&call["name"], &call["arguments"])
            }
            Protocol::Anthropic => {
                if response["stop_reason"] != "tool_use" {
                    return Err(PROBE_FAILED.into());
                }
                let mut items = response["content"]
                    .as_array()
                    .ok_or(PROBE_FAILED)?
                    .iter()
                    .filter(|v| v["type"] != "text");
                let call = items.next().ok_or(PROBE_FAILED)?;
                if call["type"] != "tool_use" || items.next().is_some() {
                    return Err(PROBE_FAILED.into());
                }
                (&call["name"], &call["input"])
            }
            Protocol::Gemini => {
                let item = single(&response["candidates"])?;
                if item["finishReason"] != "STOP" {
                    return Err(PROBE_FAILED.into());
                }
                let call = &single(&item["content"]["parts"])?["functionCall"];
                self.usage(&response["usageMetadata"]);
                (&call["name"], &call["args"])
            }
            Protocol::Ollama => {
                if response["done"] != true || response["done_reason"] == "length" {
                    return Err(PROBE_FAILED.into());
                }
                let call = &single(&response["message"]["tool_calls"])?["function"];
                self.usage(&response);
                (&call["name"], &call["arguments"])
            }
        };
        if name != "zhi_probe" {
            return Err(PROBE_FAILED.into());
        }
        let parsed;
        let args = if matches!(self.protocol, Protocol::Chat | Protocol::Responses) {
            parsed = serde_json::from_str::<Value>(args.as_str().ok_or(PROBE_FAILED)?)
                .map_err(|_| PROBE_FAILED)?;
            &parsed
        } else {
            args
        };
        if args.as_object().is_none_or(|v| v.len() != 1) || args["marker"].as_str() != Some(marker)
        {
            return Err(PROBE_FAILED.into());
        }
        self.answer = marker.to_owned();
        self.done = true;
        Ok(())
    }

    fn usage(&mut self, usage: &Value) {
        let first = |fields: &[&str]| fields.iter().find_map(|key| usage[key].as_u64());
        self.usage.input = first(&[
            "input_tokens",
            "prompt_tokens",
            "promptTokenCount",
            "prompt_eval_count",
        ])
        .or(self.usage.input);
        self.usage.output = first(&[
            "output_tokens",
            "completion_tokens",
            "candidatesTokenCount",
            "eval_count",
        ])
        .or(self.usage.output);
    }

    fn append(&mut self, v: &Value) {
        if let Some(text) = v.as_str() {
            self.answer.push_str(text);
        }
    }

    fn reference(&mut self, v: &Value) {
        if self.sources.len() < 64
            && let Some(url) = v.as_str().and_then(scrub::source_url)
            && !self.sources.contains(&url)
        {
            self.sources.push(url);
        }
    }

    fn consume(&mut self, line: &str, stream: bool) -> Result<(), String> {
        if line == "[DONE]" && self.protocol == Protocol::Chat {
            self.done = true;
            return Ok(());
        }
        let v: Value = serde_json::from_str(line).map_err(|_| MALFORMED)?;
        if !v.is_object() {
            return Err(MALFORMED.into());
        }
        if self.seen.len() > 65_536 {
            return Err(HUGE.into());
        }
        // OpenAI Responses supplies a unique sequence number per event.
        // A chat completion's top-level id is shared by all of its chunks.
        if self.protocol == Protocol::Responses
            && let Some(seq) = v["sequence_number"].as_u64()
            && !self.seen.insert(format!("s{seq}"))
        {
            return Ok(());
        }
        let ty = v["type"].as_str().unwrap_or("");
        if !v["error"].is_null()
            || matches!(ty, "error" | "response.failed" | "response.incomplete")
        {
            return Err("服务报告生成失败或未完成，请核对模型、额度和已接收内容".into());
        }
        self.usage(&v["usage"]);
        match self.protocol {
            Protocol::Chat => {
                let choice = &v["choices"][0];
                let message = &choice[if stream { "delta" } else { "message" }];
                if message["tool_calls"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty())
                    || message["function_call"].is_object()
                    || matches!(
                        choice["finish_reason"].as_str(),
                        Some("tool_calls" | "function_call")
                    )
                {
                    return Err(CALL_IGNORED.into());
                }
                if self.chat_stopped && message["content"].as_str().is_some_and(|s| !s.is_empty()) {
                    return Err("服务在确认结束后继续输出，请核对协议".into());
                }
                self.append(&message["content"]);
                for citation in v["citations"].as_array().into_iter().flatten() {
                    self.reference(citation);
                }
                for a in message["annotations"].as_array().into_iter().flatten() {
                    self.reference(&a["url_citation"]["url"]);
                }
                match choice["finish_reason"].as_str() {
                    Some("length" | "max_tokens") => {
                        return Err("输出达到上限，已保留部分回答".into());
                    }
                    Some("content_filter") => return Err("服务限制了本次回答".into()),
                    // The final usage-only chunk follows the choice stop.
                    Some("stop") if stream => self.chat_stopped = true,
                    Some("stop") => self.done = true,
                    _ => {}
                }
            }
            Protocol::Responses => {
                if matches!(
                    v["item"]["type"].as_str(),
                    Some("function_call" | "custom_tool_call" | "computer_call")
                ) || ty.starts_with("response.function_call_arguments.")
                {
                    return Err(CALL_IGNORED.into());
                }
                if ty == "response.output_text.delta" {
                    self.append(&v["delta"]);
                }
                if ty == "response.output_text.annotation.added" {
                    self.reference(&v["annotation"]["url"]);
                }
                if !stream || ty == "response.completed" {
                    let result = if stream { &v["response"] } else { &v };
                    self.usage(&result["usage"]);
                    if matches!(
                        result["status"].as_str(),
                        Some("failed" | "incomplete" | "cancelled")
                    ) {
                        return Err("服务没有完成回答".into());
                    }
                    let mut final_text = String::new();
                    for msg in result["output"].as_array().into_iter().flatten() {
                        if matches!(
                            msg["type"].as_str(),
                            Some("function_call" | "custom_tool_call" | "computer_call")
                        ) {
                            return Err(CALL_IGNORED.into());
                        }
                        for block in msg["content"].as_array().into_iter().flatten() {
                            if block["type"] == "output_text" {
                                final_text.push_str(block["text"].as_str().unwrap_or(""));
                                for a in block["annotations"].as_array().into_iter().flatten() {
                                    self.reference(&a["url"]);
                                }
                            }
                        }
                    }
                    if !final_text.is_empty() {
                        self.answer = final_text;
                    }
                    self.done = true;
                }
            }
            Protocol::Anthropic => {
                if v["content_block"]["type"] == "tool_use"
                    || v["delta"]["stop_reason"] == "tool_use"
                    || v["stop_reason"] == "tool_use"
                {
                    return Err(CALL_IGNORED.into());
                }
                if stream {
                    match ty {
                        "message_start" => self.usage(&v["message"]["usage"]),
                        "content_block_start" if v["content_block"]["type"] == "text" => {
                            self.append(&v["content_block"]["text"])
                        }
                        "content_block_delta" if v["delta"]["type"] == "text_delta" => {
                            self.append(&v["delta"]["text"])
                        }
                        "message_delta" if v["delta"]["stop_reason"] == "max_tokens" => {
                            return Err("输出达到上限，已保留部分回答".into());
                        }
                        "message_stop" => self.done = true,
                        _ => {}
                    }
                } else {
                    for block in v["content"].as_array().into_iter().flatten() {
                        if block["type"] == "tool_use" {
                            return Err(CALL_IGNORED.into());
                        }
                        if block["type"] == "text" {
                            self.append(&block["text"]);
                        }
                    }
                }
            }
            Protocol::Gemini => {
                let candidate = &v["candidates"][0];
                for part in candidate["content"]["parts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    if part["functionCall"].is_object() {
                        return Err(CALL_IGNORED.into());
                    }
                    if part["thought"] != true {
                        self.append(&part["text"]);
                    }
                }
                for block in candidate["groundingMetadata"]["groundingChunks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    self.reference(&block["web"]["uri"]);
                }
                self.usage(&v["usageMetadata"]);
                if let Some(reason) = candidate["finishReason"].as_str() {
                    if reason != "STOP" {
                        return Err("服务终止了本次回答，请核对输出上限或内容限制".into());
                    }
                    self.done = true;
                }
                if v["promptFeedback"]["blockReason"].is_string() {
                    return Err("当前请求已被服务拒绝".into());
                }
            }
            Protocol::Ollama => {
                if v["message"]["tool_calls"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty())
                {
                    return Err(CALL_IGNORED.into());
                }
                self.append(&v["message"]["content"]);
                self.usage(&v);
                if v["done_reason"] == "length" {
                    return Err("输出达到上限，已保留部分回答".into());
                }
                self.done = v["done"] == true;
            }
        }
        if self.answer.len() > MAX_TEXT {
            return Err(HUGE.into());
        }
        if !stream {
            self.done = true;
        }
        Ok(())
    }

    /// A malicious endpoint may reflect the bearer token across chunks.
    /// Never stream a suffix which can still grow into the active secret.
    pub(crate) fn redacted(&self, key: &str, terminal: bool) -> String {
        if key.is_empty() {
            return self.answer.clone();
        }
        let mut safe = self.answer.replace(key, "［已隐藏］");
        if !terminal {
            let mut n = safe.len().saturating_sub(key.len());
            while !safe.is_char_boundary(n) {
                n += 1;
            }
            let suffix = &safe[n..];
            let pending = suffix
                .char_indices()
                .find(|(i, _)| key.starts_with(&suffix[*i..]))
                .map(|(i, _)| i);
            if let Some(i) = pending {
                safe.truncate(n + i);
            }
        }
        safe
    }
}

pub(crate) fn model_list(raw: &[u8]) -> Result<Vec<String>, String> {
    let payload: Value = serde_json::from_slice(raw).map_err(|_| MALFORMED)?;
    let rows = payload["data"]
        .as_array()
        .or_else(|| payload["models"].as_array())
        .ok_or(MALFORMED)?;
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for item in rows {
        if !item["visibility"].is_null() && item["visibility"] != "list" {
            continue;
        }
        if let Some(methods) = item["supportedGenerationMethods"].as_array()
            && !methods.iter().any(|m| m == "generateContent")
        {
            continue;
        }
        if let Some(name) = ["slug", "id", "name", "model"]
            .iter()
            .find_map(|k| item[k].as_str())
        {
            let name = name.strip_prefix("models/").unwrap_or(name);
            if name.is_empty()
                || name.len() > 512
                || name.contains(char::is_control)
                || !seen.insert(name)
            {
                continue;
            }
            result.push(name.to_string());
        }
        if result.len() == 512 {
            break;
        }
    }
    if result.is_empty() {
        return Err("没有可用的模型，请检查账号范围或本机模型安装".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_bytes_and_duplicate_sse() {
        let mut stream = Stream::new(Protocol::Responses, true);
        let payload = ": keepalive\r\nid: 23\r\ndata: {\"type\":\"response.output_text.delta\",\r\ndata: \"delta\":\"雪花\",\"sequence_number\":2}\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"雪花\",\"sequence_number\":2}\n\nid: 23\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"雪花\"}\n\ndata: {\"type\":\"response.completed\"}\n\n";
        for b in payload.as_bytes() {
            stream.push(&[*b]).unwrap();
        }
        stream.finish().unwrap();
        assert_eq!(stream.answer, "雪花");
    }
    #[test]
    fn truncated_stream_is_never_a_success() {
        let mut s = Stream::new(Protocol::Chat, true);
        s.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n")
            .unwrap();
        assert!(s.finish().is_err());
        assert_eq!(s.answer, "ok");
        assert!(s.push(b"data: broken\n\n").is_err());
        assert!(s.push(b"data: \xFF\n\n").is_err());
    }
    #[test]
    fn repeated_tokens_and_reflected_secret() {
        let mut s = Stream::new(Protocol::Chat, true);
        for d in ["雪", "雪", "syn-", "thetic", "-key", "。"] {
            let chunk = serde_json::json!({"id":"same","choices":[{"delta":{"content":d}}]});
            s.push(format!("data: {chunk}\n\n").as_bytes()).unwrap();
            assert!(!s.redacted("syn-thetic-key", false).contains("syn"));
        }
        s.push(b"data: [DONE]\n\n").unwrap();
        s.finish().unwrap();
        assert_eq!(s.redacted("syn-thetic-key", true), "雪雪［已隐藏］。");
    }
    #[test]
    fn usage_after_last_text() {
        let mut s = Stream::new(Protocol::Chat, true);
        let chunks = [
            r#"{"choices":[{"delta":{"content":"杭州"},"finish_reason":null}]}"#,
            r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":128,"completion_tokens":2}}"#,
            "[DONE]",
        ];
        for line in chunks {
            s.push(format!("data: {line}\n\n").as_bytes()).unwrap();
        }
        s.finish().unwrap();
        assert_eq!(s.answer, "杭州");
        assert_eq!(
            s.usage,
            Usage {
                input: Some(128),
                output: Some(2)
            }
        );
    }
    #[test]
    fn model_shape() {
        assert_eq!(model_list(br#"{"models":[{"slug":"abc","visibility":"list"},{"slug":"x","visibility":"hidden"},{"name":"models/stable"}]}"#).unwrap(),["abc","stable"]);
    }
}

#[cfg(test)]
mod function_call_tests {
    use super::*;
    use serde_json::json;

    fn response(p: Protocol, name: &str, arguments: Value) -> Value {
        match p {
            Protocol::Chat => json!({"choices":[{"finish_reason":"tool_calls","message":{
                "tool_calls":[{"type":"function","function":{"name":name,"arguments":arguments.to_string()}}]
            }}]}),
            Protocol::Responses => json!({"status":"completed","output":[{"type":"reasoning"},
                {"type":"function_call","name":name,"arguments":arguments.to_string()}]}),
            Protocol::Anthropic => json!({"stop_reason":"tool_use","content":[
                {"type":"text","text":"OK"},{"type":"tool_use","name":name,"input":arguments}]}),
            Protocol::Gemini => json!({"candidates":[{"finishReason":"STOP","content":{
                "parts":[{"functionCall":{"name":name,"args":arguments}}]
            }}]}),
            Protocol::Ollama => json!({"done":true,"message":{
                "tool_calls":[{"function":{"name":name,"arguments":arguments}}]
            }}),
        }
    }

    #[test]
    fn probe_requires_native_call_with_one_exact_argument_and_is_never_executable() {
        for p in [
            Protocol::Chat,
            Protocol::Responses,
            Protocol::Anthropic,
            Protocol::Gemini,
            Protocol::Ollama,
        ] {
            let encoded = |v: Value| serde_json::to_vec(&v).unwrap();
            let args = json!({"marker":"5afa"});
            let valid = encoded(response(p, "zhi_probe", args.clone()));
            let mut probe = Stream::new(p, false);
            probe.check_tool(&valid, "5afa").unwrap();
            assert!(probe.done);
            assert_eq!(probe.answer, "5afa");
            assert!(Stream::new(p, false).one(&valid).is_err());
            for wrong in [
                encoded(response(p, "zhi_click", args.clone())),
                encoded(response(
                    p,
                    "zhi_probe",
                    json!({"marker":"5afa","other":"ignored"}),
                )),
                encoded(response(p, "zhi_probe", json!({"marker":null}))),
                encoded(json!({"text":"5afa"})),
                encoded(json!({})),
                vec![],
            ] {
                let mut test = Stream::new(p, false);
                assert!(test.check_tool(&wrong, "5afa").is_err());
                assert!(!test.done);
                assert!(test.answer.is_empty());
            }
            assert!(Stream::new(p, false).check_tool(&valid, "wrong").is_err());
        }
    }

    #[test]
    fn second_call_and_partial_response_never_prove_support() {
        let p = Protocol::Responses;
        let mut body = response(p, "zhi_probe", json!({"marker":"ok"}));
        body["status"] = json!("incomplete");
        assert!(
            Stream::new(p, false)
                .check_tool(&serde_json::to_vec(&body).unwrap(), "ok")
                .is_err()
        );
        body["status"] = json!("completed");
        body["output"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"function_call","name":"another"}));
        assert!(
            Stream::new(p, false)
                .check_tool(&serde_json::to_vec(&body).unwrap(), "ok")
                .is_err()
        );
    }
}
