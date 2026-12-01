//! App-token scope (BAD ACTOR W-04). A token is bound to the origin it was issued for and is
//! never sent over cleartext `ws://` except to a loopback host. Tokens the server issues with
//! `0x35` are stored per origin, like the browser's `localStorage`.

use std::path::PathBuf;

use crate::proto::valid_token;

/// `scheme://host:port`, scheme and host lowercased, explicit port. Userinfo is dropped.
pub fn origin_of(u: &url::Url) -> Option<String> {
    let host = u.host_str()?.to_ascii_lowercase();
    let port = u.port_or_known_default()?;
    Some(format!("{}://{host}:{port}", u.scheme()))
}

/// True when the URL points at this machine.
pub fn is_loopback(u: &url::Url) -> bool {
    match u.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(a)) => a.is_loopback(),
        Some(url::Host::Ipv6(a)) => a.is_loopback(),
        None => false,
    }
}

/// The URL with credentials removed, safe for messages.
pub fn redacted(u: &url::Url) -> String {
    let mut c = u.clone();
    let _ = c.set_username("");
    let _ = c.set_password(None);
    c.set_query(None);
    c.to_string()
}

fn store_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("OXITERM_GUI_TOKEN_FILE") {
        return Some(PathBuf::from(p));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("oxiterm").join("gui-tokens"))
}

fn load() -> Vec<(String, String)> {
    let Some(p) = store_path() else { return Vec::new() };
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, t)| valid_token(t))
        .map(|(o, t)| (o.to_string(), t.to_string()))
        .collect()
}

/// Stores (or, with an empty token, removes) the token of `origin`. Failures are ignored.
pub fn save(origin: &str, token: &str) {
    let Some(p) = store_path() else { return };
    let mut all = load();
    all.retain(|(o, _)| o != origin);
    if !token.is_empty() && valid_token(token) {
        all.push((origin.to_string(), token.to_string()));
    }
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut body = String::new();
    for (o, t) in &all {
        body.push_str(o);
        body.push('\t');
        body.push_str(t);
        body.push('\n');
    }
    let tmp = p.with_extension("tmp");
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp);
        if let Ok(mut f) = f {
            if f.write_all(body.as_bytes()).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }
    #[cfg(not(unix))]
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

/// The token to send to `u`, or `None`. Sources: the origin's stored token, then
/// `OXITERM_APP_TOKEN` when `OXITERM_APP_TOKEN_ORIGIN` names exactly this origin, or (no origin
/// variable) when the host is loopback. Cleartext `ws://` only goes to loopback.
pub fn token_for(u: &url::Url) -> Option<String> {
    if u.scheme() != "wss" && !is_loopback(u) {
        return None;
    }
    let origin = origin_of(u)?;
    if let Some((_, t)) = load().into_iter().find(|(o, _)| *o == origin) {
        return Some(t);
    }
    let tok = std::env::var("OXITERM_APP_TOKEN").ok().filter(|t| valid_token(t))?;
    match std::env::var("OXITERM_APP_TOKEN_ORIGIN") {
        Ok(o) => {
            let o = url::Url::parse(o.trim()).ok().and_then(|x| origin_of(&x))?;
            (o == origin).then_some(tok)
        }
        Err(_) => is_loopback(u).then_some(tok),
    }
}
