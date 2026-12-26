//! Import is deliberately data-only. Even a valid upstream configuration is
//! never executed: reconstruct a fresh, allow-listed set of individual proxies.
//! Networking, listeners, routing, callbacks and storage belong to this host.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read};
use zeroize::Zeroizing;
use zhi_data::LocalSecrets;
mod links;
const MAX: usize = 4 * 1024 * 1024;
const CHUNK: usize = 120 * 1024;
#[derive(Serialize, Deserialize)]
struct Bundle {
    address: String,
    proxies: BTreeMap<Id, Value>,
}

pub(super) fn random() -> Fallible<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| "无法创建独立的线路标识")?;
    Ok(bytes.iter().map(|n| format!("{n:02x}")).collect())
}
pub(super) fn displayable(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= 96
        && !name.chars().any(|c| {
            c.is_control()
                || ('\u{202a}'..='\u{202e}').contains(&c)
                || ('\u{2066}'..='\u{2069}').contains(&c)
        })
        && !name.contains(['@', '?', '#', '\\'])
        && !name.contains("://")
        && !name.to_lowercase().contains("token=")
}
fn region(s: &str) -> String {
    let name = s.to_uppercase();
    for (r, words) in [
        ("日本", vec!["日本", "东京", "大阪", " JP", "🇯🇵"]),
        ("美国", vec!["美国", "洛杉矶", " US", "🇺🇸"]),
        ("菲律宾", vec!["菲律宾", "马尼拉", " PH", "🇵🇭"]),
        ("香港", vec!["香港", " HK", "🇭🇰"]),
        ("台湾", vec!["台湾", " TW", "🇹🇼"]),
        ("新加坡", vec!["新加坡", " SG", "🇸🇬"]),
        ("韩国", vec!["韩国", " KR", "🇰🇷"]),
        ("英国", vec!["英国", " UK", "🇬🇧"]),
        ("德国", vec!["德国", " DE", "🇩🇪"]),
    ] {
        if words.iter().any(|w| {
            name.contains(w.trim_start()) && (name.contains(w) || name.starts_with(w.trim_start()))
        }) {
            return r.into();
        }
    }
    "其他".into()
}
fn stable(source: Id, input: &[&str]) -> Id {
    let mut bytes = Sha256::new();
    bytes.update(source.to_le_bytes());
    for s in input {
        bytes.update(s.len().to_le_bytes());
        bytes.update(s.as_bytes())
    }
    let hash = bytes.finalize();
    u64::from_le_bytes(hash[..8].try_into().expect("sha256")) % 3_900_000_000_000 + 1
}
fn clean_value(v: &Value) -> bool {
    match v {
        Value::String(s) => s.len() <= 4096 && !s.chars().any(char::is_control),
        Value::Bool(_) | Value::Number(_) => true,
        _ => false,
    }
}
fn leaf(row: &Value) -> Fallible<Value> {
    let protocol = row["type"].as_str().ok_or("缺少协议")?;
    let server = row["server"].as_str().ok_or("缺少地址")?;
    let port = row["port"]
        .as_u64()
        .or_else(|| row["port"].as_str()?.parse().ok())
        .filter(|p| (1..65536).contains(p))
        .ok_or("端口无效")?;
    if !matches!(
        protocol,
        "http" | "socks5" | "ss" | "trojan" | "vmess" | "vless" | "hysteria2"
    ) || server.is_empty()
        || server.len() > 253
        || server.contains(['@', '/', '\\', ' ', '#', '%', '?'])
        || server.chars().any(char::is_control)
        || server.parse::<std::net::IpAddr>().is_err() && url::Host::parse(server).is_err()
    {
        return Err("节点类型或地址无效".into());
    }
    if row.get("plugin").is_some()
        || row.get("dialer-proxy").is_some()
        || row.get("interface-name").is_some()
        || row.get("ca").is_some()
        || row.get("certificate").is_some()
        || row.get("private-key").is_some()
        || row.get("reality-opts").is_some()
        || row.get("ech-opts").is_some()
        || row
            .get("skip-cert-verify")
            .is_some_and(|v| v.as_bool() != Some(false))
    {
        return Err("节点需要未获授权的外部组件或不安全设置".into());
    }
    let mut out = json!({"type":protocol,"server":server,"port":port,"udp":false});
    for field in [
        "username",
        "password",
        "cipher",
        "uuid",
        "alterId",
        "tls",
        "sni",
        "servername",
        "network",
        "security",
        "flow",
        "auth",
        "up",
        "down",
        "tfo",
        "packet-encoding",
    ] {
        if let Some(value) = row.get(field) {
            if !clean_value(value) {
                return Err("不支持的节点字段".into());
            }
            out[field] = value.clone()
        }
    }
    if let Some(mode) = row["network"].as_str()
        && !matches!(mode, "ws" | "grpc" | "tcp" | "http" | "h2")
    {
        return Err("不支持的传输方式".into());
    }
    for (opt, keys) in [
        (
            "ws-opts",
            &["path", "max-early-data", "early-data-header-name"][..],
        ),
        ("grpc-opts", &["grpc-service-name"][..]),
        ("h2-opts", &["path"][..]),
    ] {
        if let Some(inner) = row.get(opt) {
            let mut m = Map::new();
            for &k in keys {
                if let Some(v) = inner.get(k).filter(|v| clean_value(v)) {
                    m.insert(k.into(), v.clone());
                }
            }
            if let Some(value) = inner.pointer("/headers/Host").filter(|v| clean_value(v)) {
                m.insert("headers".into(), json!({"Host":value}));
            }
            out[opt] = Value::Object(m)
        }
    }
    if let Some(a) = row["alpn"]
        .as_array()
        .filter(|a| a.len() < 12 && a.iter().all(clean_value))
    {
        out["alpn"] = Value::Array(a.clone())
    }
    Ok(out)
}
fn decode(bytes: &[u8]) -> Fallible<Value> {
    if bytes.is_empty() || bytes.len() > MAX {
        return Err("订阅为空或大于 4 MiB".into());
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "订阅需为 UTF-8 文本")?
        .trim_start_matches('\u{feff}')
        .trim();
    let decoded;
    let doc = if !text.contains([':', '{', '[', '<']) {
        let compact = Zeroizing::new(text.split_whitespace().collect::<String>());
        decoded = links::base64_text(&compact).ok_or("无法识别订阅，请检查链接是否有效")?;
        decoded.trim_start_matches('\u{feff}').trim()
    } else {
        text
    };
    if doc.starts_with('<') {
        return Err("服务返回了网页，请检查订阅链接是否过期或需要登录".into());
    }
    if let Some(result) = links::list(doc) {
        return result;
    }
    if let Ok(value) = serde_json::from_str::<Value>(doc) {
        return Ok(value);
    }
    // Do not allow alias expansion, merge keys, arbitrary YAML tags or directives.
    if doc.contains("<<:")
        || doc.lines().any(|s| {
            s.trim_start().starts_with('%')
                || s.split(|c: char| c.is_whitespace() || "[{,:".contains(c))
                    .any(|part| part.starts_with(['&', '*', '!']))
        })
    {
        return Err("订阅包含 YAML 引用或标签，请使用独立的静态节点".into());
    }
    serde_yaml_ng::from_str(doc)
        .map_err(|_| "无法读取订阅，请检查 YAML、JSON 或 Base64 的格式".into())
}
fn parse(id: Id, address: String, bytes: &[u8]) -> Fallible<(Edition, Bundle)> {
    let value = decode(bytes)?;
    let entries = value["proxies"]
        .as_array()
        .or_else(|| value.as_array())
        .ok_or_else(|| {
            if value.get("proxy-providers").is_some() {
                "此配置仅引用外部订阅，请使用包含实际节点的订阅地址"
            } else {
                "未找到可导入的节点，请检查订阅链接或选择 Clash 格式"
            }
        })?;
    if entries.len() > 4096 {
        return Err("单项订阅最多 4096 个节点".into());
    }
    let mut nodes = vec![];
    let mut proxies = BTreeMap::new();
    let mut names = HashMap::new();
    let mut groups = vec![];
    for row in entries {
        let Ok(mut safe) = leaf(row) else { continue };
        let Some(name) = row["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| displayable(s))
        else {
            continue;
        };
        if ["password", "uuid", "auth"].iter().any(|&k| {
            safe[k]
                .as_str()
                .is_some_and(|v| v.len() > 3 && name.contains(v))
        }) {
            continue;
        }
        let protocol = safe["type"].as_str().unwrap().to_string();
        let key = stable(
            id,
            &[
                "node",
                name,
                &protocol,
                safe["server"].as_str().unwrap(),
                &safe["port"].to_string(),
            ],
        );
        if names.insert(name.to_string(), key).is_some() {
            return Err("同一订阅中有重名节点，请先区分名称".into());
        }
        safe["name"] = json!(format!("n{key}"));
        if proxies.insert(key, safe).is_some() {
            return Err("节点标识冲突".into());
        }
        nodes.push(Leaf {
            id: key,
            name: name.into(),
            protocol,
            region: region(name),
        });
    }
    if nodes.is_empty() {
        return Err("订阅没有可安全启用的静态节点".into());
    }
    groups.push(Cluster {
        id: stable(id, &["all"]),
        name: "全部节点".into(),
        members: nodes.iter().map(|n| n.id).collect(),
    });
    let mut group_names = HashSet::new();
    let mut member_count = 0;
    for g in value["proxy-groups"]
        .as_array()
        .into_iter()
        .flatten()
        .take(256)
    {
        let Some(name) = g["name"].as_str().filter(|s| displayable(s)) else {
            continue;
        };
        if !group_names.insert(name) {
            continue;
        }
        let mut seen = HashSet::new();
        let members: Vec<_> = g["proxies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| names.get(v.as_str()?).copied())
            .filter(|id| seen.insert(*id))
            .collect();
        member_count += members.len();
        if member_count > 32768 {
            return Err("策略组成员过多".into());
        }
        if !members.is_empty() {
            groups.push(Cluster {
                id: stable(id, &["group", name]),
                name: name.into(),
                members,
            })
        }
    }
    Ok((
        Edition {
            revision: random()?,
            chunks: 0,
            created: now(),
            remote: !address.is_empty(),
            ignored: entries.len() - nodes.len(),
            nodes,
            groups,
        },
        Bundle { address, proxies },
    ))
}

fn slot(host: &str, id: Id, edition: &Edition, i: usize) -> String {
    format!(
        "network/{host}/{id}/{}/{}/{i}",
        edition.revision, edition.chunks
    )
}
fn seal(root: &Path, id: Id, edition: &mut Edition, bundle: &Bundle) -> Fallible {
    let encoded = Zeroizing::new(serde_json::to_vec(bundle).map_err(|_| "节点编码失败")?);
    edition.chunks = encoded.len().div_ceil(CHUNK);
    if edition.chunks > 64 {
        return Err("订阅超过本机保护上限".into());
    }
    let db = LocalSecrets::open(root).map_err(|e| e.to_string())?;
    let host = db.host_id().map_err(|e| e.to_string())?;
    for (i, chunk) in encoded.chunks(CHUNK).enumerate() {
        let key = slot(&host, id, edition, i);
        let envelope = zhi_intelligence::seal_route_chunk(&key, chunk)?;
        if let Err(err) = db.put(&key, &envelope) {
            for j in 0..i {
                let _ = db.forget(&slot(&host, id, edition, j));
            }
            return Err(err.to_string());
        }
    }
    Ok(())
}
pub(super) fn forget(root: &Path, id: Id, edition: &Edition) -> Fallible {
    let db = LocalSecrets::open(root).map_err(|e| e.to_string())?;
    let host = db.host_id().map_err(|e| e.to_string())?;
    for i in 0..edition.chunks {
        db.forget(&slot(&host, id, edition, i))
            .map_err(|e| e.to_string())?
    }
    Ok(())
}
fn open(root: &Path, id: Id, edition: &Edition) -> Fallible<Bundle> {
    let db = LocalSecrets::open(root).map_err(|e| e.to_string())?;
    let host = db.host_id().map_err(|e| e.to_string())?;
    let mut bytes = Zeroizing::new(Vec::new());
    for i in 0..edition.chunks {
        let key = slot(&host, id, edition, i);
        let sealed = db
            .get(&key)
            .map_err(|e| e.to_string())?
            .ok_or("订阅已锁定或不在本机，请重新导入")?;
        bytes.extend_from_slice(&zhi_intelligence::open_route_chunk(&key, &sealed)?)
    }
    let data: Bundle = serde_json::from_slice(&bytes).map_err(|_| "订阅内容与版本不符")?;
    if data.proxies.len() != edition.nodes.len()
        || edition
            .nodes
            .iter()
            .any(|v| !data.proxies.contains_key(&v.id))
    {
        return Err("节点与原版本不符，暂停使用".into());
    }
    Ok(data)
}
pub(super) fn http(proxy: &str, timeout: u64) -> Fallible<reqwest::blocking::Client> {
    if proxy == "pause" || !valid_route(proxy) {
        return Err("原环境线路尚未就绪".into());
    }
    let mut builder = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(timeout))
        .connect_timeout(Duration::from_secs(4))
        .pool_max_idle_per_host(0);
    if !proxy.is_empty() {
        let url = proxy.replacen("socks5:", "socks5h:", 1);
        builder = builder.proxy(reqwest::Proxy::all(url).map_err(|_| "无法绑定原环境")?);
    }
    builder.build().map_err(|_| "无法创建网络服务".into())
}
pub(super) fn fetch(
    proxy: &str,
    windows: Option<&system::Settings>,
    address: &str,
    max: usize,
) -> Fallible<Zeroizing<Vec<u8>>> {
    fetch_as(proxy, windows, address, max, "ZhiBrowser/5.0")
}
fn fetch_as(
    proxy: &str,
    windows: Option<&system::Settings>,
    address: &str,
    max: usize,
    agent: &'static str,
) -> Fallible<Zeroizing<Vec<u8>>> {
    let u = url::Url::parse(address).map_err(|_| "地址格式无效")?;
    if address.len() > 8192
        || u.host_str().is_none()
        || (!u.username().is_empty() || u.password().is_some() || u.fragment().is_some())
        || !(u.scheme() == "https" || u.scheme() == "http" && u.host_str() == Some("127.0.0.1"))
    {
        return Err("请输入 HTTPS 地址，不可包含登录身份或片段".into());
    }
    let proxy = if windows.is_some_and(|s| {
        s.bypass(
            u.host_str().unwrap_or_default(),
            u.port_or_known_default().unwrap_or_default(),
        )
    }) {
        ""
    } else {
        proxy
    };
    let r = http(proxy, 15)?
        .get(u)
        .header("Accept", "application/json, application/yaml, text/plain")
        .header("User-Agent", agent)
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                "网络服务超时，未切换线路"
            } else {
                "无法经此环境访问服务，未切换线路"
            }
        })?;
    if !r.status().is_success() {
        return Err(format!("服务返回 {}，未跟随重定向", r.status().as_u16()));
    }
    if r.content_length().is_some_and(|n| n > max as u64) {
        return Err("服务响应过大".into());
    }
    let mut buf = Zeroizing::new(Vec::new());
    r.take(max as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "服务响应不完整")?;
    if buf.len() > max {
        return Err("服务响应过大".into());
    }
    Ok(buf)
}
pub(super) enum Input {
    FromAddress(Zeroizing<String>),
    FromFile(PathBuf),
    Refresh(Edition),
}
pub(super) fn import(
    root: &Path,
    id: Id,
    proxy: &str,
    windows: Option<&system::Settings>,
    source: Input,
    cancel: &Cancel,
) -> Fallible<Edition> {
    let (address, bytes) = match source {
        Input::FromFile(file) => {
            let info = file.symlink_metadata().map_err(|_| "无法读取所选文件")?;
            if !info.is_file()
                || info.len() > MAX as u64
                || file.to_string_lossy().starts_with(r"\\")
            {
                return Err("请选择不大于 4 MiB 的本机 YAML 或 JSON 配置".into());
            }
            let mut bytes = Zeroizing::new(Vec::new());
            std::fs::File::open(file)
                .and_then(|f| f.take(MAX as u64 + 1).read_to_end(&mut bytes))
                .map_err(|_| "文件读取失败")?;
            (String::new(), bytes)
        }
        input => {
            let url = match input {
                Input::FromAddress(text) => text.trim().to_string(),
                Input::Refresh(current) => open(root, id, &current)?.address,
                Input::FromFile(_) => unreachable!(),
            };
            cancel.check()?;
            // As in 4.0, request the bundled core's format. Some providers
            // otherwise serve a list of share links or a web landing page.
            let bytes = fetch_as(proxy, windows, &url, MAX, "clash.meta")?;
            (url, bytes)
        }
    };
    cancel.check()?;
    let (mut ed, bundle) = parse(id, address, &bytes)?;
    service::validate(root, &bundle.proxies, cancel)?;
    cancel.check()?;
    seal(root, id, &mut ed, &bundle)?;
    if cancel.check().is_err() {
        let _ = forget(root, id, &ed);
        return Err("订阅操作已取消".into());
    }
    Ok(ed)
}

pub(super) fn proxies(root: &Path, src: &Source, ids: &[Id]) -> Fallible<Vec<Value>> {
    let mut bundle = open(root, src.id, &src.current)?;
    ids.iter()
        .map(|id| {
            bundle
                .proxies
                .remove(id)
                .ok_or_else(|| "原订阅已不包含所选节点".into())
        })
        .collect()
}
pub(super) fn local(address: &str) -> Fallible<Value> {
    if !valid_route(address) {
        return Err("不支持此线路".into());
    }
    let url = url::Url::parse(address).map_err(|_| "本机线路格式错误")?;
    let port = address
        .rsplit(':')
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or("缺少端口")?;
    Ok(json!({"name":"n0","server":"127.0.0.1","port":port,"type":url.scheme(),"udp":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn link_feeds_preserve_transport_and_identity() {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let plain = format!(
            "# fixture\r\nss://{}@example.invalid:8443#%E4%B8%9C%E4%BA%AC\r\n\
            vless://00000000-0000-4000-8000-000000000001@example.invalid:443?security=tls&type=ws&host=cdn.invalid&path=%2Fvideo%3Fa%3D1&sni=example.invalid#WS\r\n\
            trojan://abc%3A%40%2Bxyz@[::1]:8443?sni=test.invalid&type=grpc&serviceName=media#GRPC",
            URL_SAFE_NO_PAD.encode("aes-256-gcm:private+value")
        );
        let (a, raw) = parse(5, String::new(), plain.as_bytes()).unwrap();
        assert_eq!(a.nodes.len(), 3);
        assert_eq!(a.nodes[0].name, "东京");
        assert_eq!(raw.proxies[&a.nodes[0].id]["password"], "private+value");
        let ws = &raw.proxies[&a.nodes[1].id];
        assert_eq!(ws["tls"], true);
        assert_eq!(ws["servername"], "example.invalid");
        assert_eq!(ws["ws-opts"]["headers"]["Host"], "cdn.invalid");
        assert_eq!(ws["ws-opts"]["path"], "/video?a=1");
        let grpc = &raw.proxies[&a.nodes[2].id];
        assert_eq!(grpc["grpc-opts"]["grpc-service-name"], "media");
        assert_eq!(grpc["server"], "::1");
        assert_eq!(grpc["password"], "abc:@+xyz");
        for encoded in [STANDARD.encode(&plain), URL_SAFE_NO_PAD.encode(&plain)] {
            let wrapped = format!("\u{feff}{}\r\n{}", &encoded[..24], &encoded[24..]);
            let (_, decoded) = parse(5, String::new(), wrapped.as_bytes()).unwrap();
            assert_eq!(raw.proxies, decoded.proxies);
        }
    }

    #[test]
    fn reject_unsafe_or_non_node_responses() {
        let bad = [
            "trojan://password@localhost:443?allowInsecure=1#Unsafe",
            "hy2://password@localhost:443?insecure=true#Unsafe",
            "vless://private@localhost:443?security=reality#Unsupported",
            "vless://private@localhost:443?security=tls&security=none#Conflict",
            "trojan://password@localhost:443#password",
            "vmess://invalid",
            "ss://aes-256-gcm:secret@localhost:441/?plugin=external",
            "https://example.invalid/subscribe?token=private",
            "vless://private@localhost:443?Security=tls",
            "vless://private@localhost:443?TLS=true",
            "<!doctype html><body>private</body>",
            "proxy-providers: {other: {url: https://example.invalid}}",
        ];
        for text in bad {
            let error = parse(6, String::new(), text.as_bytes()).err().unwrap();
            assert!(!error.contains("private") && !error.contains("password"));
        }
        let mixed = format!(
            "{}\nsocks5://login:test@localhost:1080#A\nsocks5://localhost:1081#A",
            bad[..8].join("\n")
        );
        let (edition, _) = parse(6, String::new(), mixed.as_bytes()).unwrap();
        assert_eq!(edition.ignored, 8);
        assert_eq!(edition.nodes.len(), 2);
        assert_ne!(edition.nodes[0].name, edition.nodes[1].name);
        assert!(
            parse(
                6,
                String::new(),
                "socks5://localhost:1080#A\n".repeat(4097).as_bytes()
            )
            .is_err()
        );
    }

    #[test]
    fn legacy_ss_and_static_arrays() {
        let legacy = format!(
            "ss://{}#HK",
            STANDARD.encode("aes-256-gcm:private%40@localhost:1234")
        );
        let (_, data) = parse(6, String::new(), legacy.as_bytes()).unwrap();
        assert_eq!(data.proxies.values().next().unwrap()["password"], "private%40");
        assert!(
            parse(
                6,
                String::new(),
                br#"[{"type":"http","name":"A","server":"localhost","port":8080}]"#
            )
            .is_ok()
        );
    }
    #[test]
    fn sanitize_static_members() {
        let body=br#"{"proxies":[{"name":"A","type":"http","server":"127.0.0.1","port":8090,"evil":1},
            {"name":"B","type":"socks5","server":"localhost","port":8079,"skip-cert-verify":true}],
            "proxy-groups":[{"name":"auto","proxies":["DIRECT","A","A","missing"]}],"listeners":[{}],"tun":{"enable":true}}"#;
        let (a, data) = parse(1, "".into(), body).unwrap();
        let (b, _) = parse(2, "".into(), body).unwrap();
        let (c, _) = parse(1, "".into(), STANDARD.encode(body).as_bytes()).unwrap();
        assert_ne!(a.nodes[0].id, b.nodes[0].id);
        assert_eq!(a.nodes[0].id, c.nodes[0].id);
        assert_eq!(a.ignored, 1);
        assert_eq!(a.groups[1].members, vec![a.nodes[0].id]);
        assert!(data.proxies.values().all(|v| v.get("evil").is_none()));
        assert!(decode(b"proxies: &a [*a]").is_err());
        assert!(
            parse(
                1,
                "".into(),
                b"proxies: [{name: A, server: localhost, port: 7980, type: socks5}]"
            )
            .is_ok()
        );
    }
}
