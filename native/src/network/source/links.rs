//! Normalize plain or Base64 subscription lines into input for the same
//! allow-list as Clash files. Never resolve, log or execute a share link.
use super::*;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use percent_encoding::percent_decode_str;
use url::Url;

pub(super) fn base64_text(s: &str) -> Option<Zeroizing<String>> {
    let codec = match (s.contains(['-', '_']), s.ends_with('=')) {
        (false, true) => STANDARD,
        (false, false) => STANDARD_NO_PAD,
        (true, true) => URL_SAFE,
        (true, false) => URL_SAFE_NO_PAD,
    };
    String::from_utf8(codec.decode(s).ok()?)
        .ok()
        .map(Zeroizing::new)
}

fn unescape(s: &str) -> Option<String> {
    Some(percent_decode_str(s).decode_utf8().ok()?.into_owned())
}

fn transport(row: &mut Value, net: &str, host: &str, path: &str, service: &str) -> Option<()> {
    let mode = match net {
        "" | "tcp" | "raw" => "tcp",
        "ws" => {
            let mut options = json!({"path":if path.is_empty() {"/"} else {path}});
            if !host.is_empty() {
                options["headers"] = json!({"Host":host});
            }
            row["ws-opts"] = options;
            net
        }
        "grpc" => {
            row["grpc-opts"] = json!({"grpc-service-name":service});
            net
        }
        _ => return None,
    };
    row["network"] = json!(mode);
    Some(())
}

fn common(row: &mut Value, sni: &str, alpn: &str) {
    if !sni.is_empty() {
        let field = if matches!(row["type"].as_str(), Some("vless" | "vmess")) {
            "servername"
        } else {
            "sni"
        };
        row[field] = json!(sni);
    }
    if !alpn.is_empty() {
        row["alpn"] = json!(alpn.split(',').map(str::trim).collect::<Vec<_>>());
    }
}

fn secure_defaults(key: &str, value: &str) -> bool {
    match key.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "allowinsecure" | "insecure" | "skipcertverify" | "allowinsecuretls" => {
            value == "0" || value.eq_ignore_ascii_case("false")
        }
        "plugin" | "pluginopts" | "reality" | "pbk" | "obfs" | "obfspassword" | "pinsha256"
        | "certificate" | "privatekey" | "ca" | "dialerproxy" | "interfacename" | "ech" => false,
        _ => true,
    }
}

fn vmess(body: &str) -> Option<Value> {
    let decoded = base64_text(body)?;
    let v: Value = serde_json::from_str(&decoded).ok()?;
    for (k, val) in v.as_object()? {
        if !secure_defaults(
            k,
            &val.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| val.to_string()),
        ) {
            return None;
        }
    }
    let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default();
    if !matches!(get("type"), "" | "none") || get("id").is_empty() {
        return None;
    }
    let aid = match v.get("aid") {
        None => 0,
        Some(n) => n.as_u64().or_else(|| n.as_str()?.parse().ok())?,
    };
    let tls = match v.get("tls") {
        None => false,
        Some(Value::Bool(on)) => *on,
        Some(Value::String(s)) if s == "tls" => true,
        Some(Value::String(s)) if s.is_empty() || s == "none" => false,
        _ => return None,
    };
    let mut row = json!({"type":"vmess","server":get("add"),"port":v["port"],"name":get("ps"),
        "uuid":get("id"),"alterId":aid,"tls":tls,
        "cipher":if get("scy").is_empty() {"auto"} else {get("scy")}});
    transport(&mut row, get("net"), get("host"), get("path"), get("path"))?;
    common(&mut row, get("sni"), get("alpn"));
    Some(row)
}

fn shadowsocks(body: &str) -> Option<Value> {
    // SIP002 and the older Base64(method:password@host:port) layout.
    let (authority, query) = body.split_once('?').unwrap_or((body, ""));
    if url::form_urlencoded::parse(query.as_bytes()).any(|(k, v)| !secure_defaults(&k, &v)) {
        return None;
    }
    let decoded;
    let (credentials, address) = if let Some((auth, address)) = authority.rsplit_once('@') {
        let credentials = if auth.contains(':') {
            Zeroizing::new(unescape(auth)?)
        } else {
            base64_text(&unescape(auth)?)?
        };
        (credentials, address)
    } else {
        decoded = base64_text(authority)?;
        // Legacy Base64 wraps raw credentials. A literal %40 in the
        // decoded password is three characters, not an escaped '@'.
        let (auth, address) = decoded.rsplit_once('@')?;
        (Zeroizing::new(auth.to_owned()), address)
    };
    let endpoint = Url::parse(&format!("ss://{address}")).ok()?;
    if !matches!(endpoint.path(), "" | "/")
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
    {
        return None;
    }
    let (method, password) = credentials.split_once(':')?;
    if method.is_empty() || password.is_empty() {
        return None;
    }
    Some(
        json!({"type":"ss","server":host(&endpoint)?,"port":endpoint.port()?,
            "cipher":method,"password":password}),
    )
}

fn host(url: &Url) -> Option<String> {
    Some(match url.host()? {
        url::Host::Ipv6(ip) => ip.to_string(),
        other => other.to_string(),
    })
}

fn share(scheme: &str, body: &str) -> Option<Value> {
    if scheme == "vmess" {
        return vmess(body);
    }
    if scheme == "ss" {
        return shadowsocks(body);
    }
    let protocol = match scheme {
        "hy2" | "hysteria2" => "hysteria2",
        "vless" | "trojan" | "socks5" => scheme,
        _ => return None,
    };
    let url = Url::parse(&format!("{scheme}://{body}")).ok()?;
    if !matches!(url.path(), "" | "/") {
        return None;
    }
    let mut opts = HashMap::new();
    for (k, v) in url.query_pairs() {
        // Never silently fall back to plaintext for a mis-cased TLS option.
        if protocol == "vless"
            && (k.eq_ignore_ascii_case("tls")
                || (k.eq_ignore_ascii_case("security") && k != "security"))
        {
            return None;
        }
        if !secure_defaults(&k, &v) || opts.insert(k, v).is_some() {
            return None;
        }
    }
    let get = |key: &str| opts.get(key).map(|s| s.as_ref()).unwrap_or("");
    let mut row = json!({"type":protocol,"server":host(&url)?,"port":url.port()?});
    let user = unescape(url.username())?;
    if protocol == "socks5" {
        if !opts.is_empty() {
            return None;
        }
        if !user.is_empty() {
            row["username"] = json!(user);
            row["password"] = json!(unescape(url.password()?)?);
        } else if url.password().is_some() {
            return None;
        }
        return Some(row);
    }
    if user.is_empty() || url.password().is_some() {
        return None;
    }
    if protocol == "vless" {
        if !matches!(get("encryption"), "" | "none") {
            return None;
        }
        row["uuid"] = json!(user);
        row["tls"] = json!(match get("security") {
            "tls" => true,
            "" | "none" => false,
            _ => return None,
        });
        if !get("flow").is_empty() {
            row["flow"] = json!(get("flow"));
        }
    } else {
        if !matches!(get("security"), "" | "tls") {
            return None;
        }
        row["password"] = json!(user);
    }
    common(&mut row, get("sni"), get("alpn"));
    if protocol != "hysteria2" {
        if !matches!(get("headerType"), "" | "none") {
            return None;
        }
        transport(
            &mut row,
            get("type"),
            get("host"),
            get("path"),
            get("serviceName"),
        )?;
    }
    Some(row)
}

fn node(line: &str, index: usize) -> Option<Value> {
    if line.len() > 16384 || line.chars().any(char::is_control) {
        return None;
    }
    let (scheme, rest) = line.split_once("://")?;
    let (body, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let mut row = share(&scheme.to_ascii_lowercase(), body)?;
    if !fragment.is_empty() {
        row["name"] = json!(unescape(fragment)?);
    }
    if row["name"]
        .as_str()
        .is_none_or(|name| name.trim().is_empty())
    {
        row["name"] = json!(format!("{} · {}", row["type"].as_str()?, index + 1));
    }
    Some(row)
}

pub(super) fn list(doc: &str) -> Option<Fallible<Value>> {
    let mut lines = doc
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .peekable();
    let (scheme, _) = lines.peek()?.split_once("://")?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    {
        return None;
    }
    let mut rows = Vec::new();
    let mut names = HashSet::new();
    for (i, line) in lines.enumerate() {
        if i >= 4096 {
            return Some(Err("单项订阅最多 4096 个节点".into()));
        }
        // Null placeholders preserve the ignored count. Link lists have no
        // groups referencing names, so duplicate labels can be disambiguated.
        let mut row = node(line, i).unwrap_or(Value::Null);
        if let Some(name) = row["name"].as_str() {
            let label = name.trim();
            if !names.insert(label.to_owned()) {
                let unique = format!("{label} · {}", i + 1);
                if names.insert(unique.clone()) {
                    row["name"] = json!(unique)
                } else {
                    row = Value::Null
                }
            }
        }
        rows.push(row);
    }
    Some(Ok(Value::Array(rows)))
}
