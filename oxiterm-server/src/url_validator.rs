//! URL validation helper to prevent SSRF.
//!
//! Validates schemes and blocks metadata/link-local IPv4/IPv6 addresses and domain patterns.

use url::Url;

/// Validates that a URL is HTTP/HTTPS and does not target link-local/cloud metadata IP space.
///
/// Reduces Server-Side Request Forgery (SSRF) risks on backend redirects.
pub fn validate_app_server_url(url_str: &str) -> anyhow::Result<()> {
    let parsed = Url::parse(url_str)?;
    
    // 1. Check scheme
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        anyhow::bail!("Unsupported URL scheme: {}. Only http and https are allowed.", scheme);
    }
    
    // 2. Check host
    if let Some(host) = parsed.host() {
        match host {
            url::Host::Ipv4(ip) => {
                if is_link_local_ipv4(ip) {
                    anyhow::bail!("URL host resolves to a forbidden link-local/metadata IP address: {}", ip);
                }
            }
            url::Host::Ipv6(ip) => {
                if is_link_local_ipv6(ip) {
                    anyhow::bail!("URL host resolves to a forbidden link-local/metadata IP address: {}", ip);
                }
            }
            url::Host::Domain(domain) => {
                let domain_lower = domain.to_lowercase();
                if domain_lower.contains("metadata") || domain_lower.contains("169.254") {
                    anyhow::bail!("URL domain is forbidden: {}", domain);
                }
            }
        }
    } else {
        anyhow::bail!("URL has no host");
    }
    
    Ok(())
}

fn is_link_local_ipv4(ip: std::net::Ipv4Addr) -> bool {
    is_forbidden_ip(std::net::IpAddr::V4(ip))
}

fn is_link_local_ipv6(ip: std::net::Ipv6Addr) -> bool {
    is_forbidden_ip(std::net::IpAddr::V6(ip))
}

/// Addresses an App Server request must never reach: link-local (`169.254.0.0/16`, `fe80::/10`),
/// where the cloud metadata services live, and the other well-known metadata addresses
/// (`100.100.100.200`, `fd00:ec2::254`), also written as IPv4-mapped or IPv4-compatible IPv6.
/// Loopback and private ranges stay allowed: the App Server normally runs on the same host or
/// network, and its URL is set by the operator, not by a page or a client.
pub fn is_forbidden_ip(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    fn v4(ip: Ipv4Addr) -> bool {
        let o = ip.octets();
        (o[0] == 169 && o[1] == 254) || ip == Ipv4Addr::new(100, 100, 100, 200)
    }
    match ip {
        IpAddr::V4(ip) => v4(ip),
        IpAddr::V6(ip) => {
            if let Some(m) = ip.to_ipv4_mapped() {
                return v4(m);
            }
            let seg = ip.segments();
            // IPv4-compatible (::a.b.c.d, deprecated but still routed by some stacks)
            if seg[..6].iter().all(|s| *s == 0) && !(seg[6] == 0 && seg[7] <= 1) {
                let o = ip.octets();
                return v4(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
            }
            (seg[0] & 0xffc0) == 0xfe80 || ip == Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254)
        }
    }
}

/// Resolves `netloc` (`host:port`) and drops every forbidden address ([`is_forbidden_ip`]). The
/// HTTP client connects only to what this returns, so the address that was checked is the
/// address that is used (no second lookup a DNS answer could change). Fails when nothing is
/// left.
pub fn resolve_allowed(netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    use std::net::ToSocketAddrs;
    let all: Vec<std::net::SocketAddr> = netloc.to_socket_addrs()?.collect();
    let ok: Vec<std::net::SocketAddr> = all.iter().copied().filter(|a| !is_forbidden_ip(a.ip())).collect();
    if ok.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{netloc} resolves only to link-local or metadata addresses"),
        ));
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Security review 2026-12-04 (NEON-06): metadata addresses in every spelling.
    #[test]
    fn metadata_addresses_are_refused_in_every_spelling() {
        for bad in [
            "http://169.254.169.254/",
            "http://[::ffff:169.254.169.254]/",
            "http://[::ffff:a9fe:a9fe]/",
            "http://[::169.254.169.254]/",
            "http://[fd00:ec2::254]/",
            "http://[fe80::1]/",
            "http://100.100.100.200/",
            "http://metadata.google.internal/",
            "gopher://127.0.0.1/",
        ] {
            assert!(validate_app_server_url(bad).is_err(), "{bad} accepted");
        }
        for good in ["http://127.0.0.1:8889/events", "http://[::1]:8889/events", "http://10.0.0.5/", "https://app.example.com/events"] {
            assert!(validate_app_server_url(good).is_ok(), "{good} refused");
        }
    }

    #[test]
    fn resolver_drops_forbidden_addresses() {
        assert!(resolve_allowed("169.254.169.254:80").is_err());
        assert!(resolve_allowed("[::ffff:169.254.169.254]:80").is_err());
        assert_eq!(resolve_allowed("127.0.0.1:80").unwrap(), vec!["127.0.0.1:80".parse().unwrap()]);
    }
}
