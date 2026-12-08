use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};

use url::{Host, Url};

use crate::{Error, Result};

#[must_use]
fn is_private_ipv4(v4: &Ipv4Addr) -> bool {
    let [a, b, c, d] = v4.octets();
    a == 0
        || v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_unspecified()
        || v4.is_multicast()
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && c == 0 && !matches!(d, 9 | 10))
        || (a == 192 && b == 0 && c == 2)
        || (a == 198 && matches!(b, 18 | 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 192 && b == 88 && c == 99)
        || (a == 203 && b == 0 && c == 113)
        || a >= 240
}

/// Extract an embedded IPv4 address from known IPv6 transition mechanisms:
/// - IPv4-mapped (`::ffff:0:0/96`, RFC 4291)
/// - IPv4-compatible (`::/96`, RFC 4291)
/// - IPv4-translated (`::ffff:0:0:0/96`, RFC 2765)
/// - NAT64 well-known prefix (`64:ff9b::/96`, RFC 6052)
/// - 6to4 (`2002::/16`, RFC 3056)
/// - Teredo (`2001:0000::/32`, RFC 4380 — client IPv4 is bitwise-inverted in the last 32 bits)
#[must_use]
pub fn extract_embedded_ipv4(v6: &Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return Some(v4);
    }

    let segments = v6.segments();

    // IPv4-compatible (::/96), excluding :: and ::1.
    if segments[..6] == [0, 0, 0, 0, 0, 0] && !v6.is_unspecified() && !v6.is_loopback() {
        return Some(ipv4_from_segments(segments[6], segments[7]));
    }

    // IPv4-translated (::ffff:0:0:0/96, RFC 2765).
    if segments[..6] == [0, 0, 0, 0, 0xffff, 0] {
        return Some(ipv4_from_segments(segments[6], segments[7]));
    }

    // NAT64 well-known prefix (64:ff9b::/96, RFC 6052).
    if segments[..6] == [0x0064, 0xff9b, 0, 0, 0, 0] {
        return Some(ipv4_from_segments(segments[6], segments[7]));
    }

    // 6to4 (2002::/16, RFC 3056): IPv4 is embedded in bits 16..48.
    if segments[0] == 0x2002 {
        return Some(ipv4_from_segments(segments[1], segments[2]));
    }

    // Teredo (2001:0000::/32, RFC 4380): obfuscated IPv4 client address in bits 96..128.
    if segments[0] == 0x2001 && segments[1] == 0x0000 {
        return Some(ipv4_from_segments(!segments[6], !segments[7]));
    }

    None
}

#[must_use]
fn ipv4_from_segments(hi: u16, lo: u16) -> Ipv4Addr {
    Ipv4Addr::new(
        (hi >> 8) as u8,
        (hi & 0xff) as u8,
        (lo >> 8) as u8,
        (lo & 0xff) as u8,
    )
}

/// Check if an IP is covered by an SSRF allowlist entry.
#[must_use]
pub fn is_ssrf_allowed(ip: &IpAddr, allowlist: &[ipnet::IpNet]) -> bool {
    allowlist.iter().any(|net| net.contains(ip))
}

/// Check if an IP address is non-global and therefore unsuitable for
/// attacker-controlled outbound requests.
#[must_use]
pub fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_ipv4(v4),
        IpAddr::V6(v6) => {
            if extract_embedded_ipv4(v6).is_some_and(|v4| is_private_ipv4(&v4)) {
                return true;
            }
            let segments = v6.segments();
            let site_local = (segments[0] & 0xffc0) == 0xfec0;
            let documentation_3fff = segments[0] == 0x3fff && (segments[1] & 0xf000) == 0;
            let documentation_2001 = segments[0] == 0x2001 && segments[1] == 0x0db8;
            let discard_only = segments[..4] == [0x0100, 0, 0, 0];
            let dummy_prefix = segments[..4] == [0x0100, 0, 0, 1];
            // NAT64 well-known prefix (64:ff9b::/96, RFC 6052).
            let nat64_wkp = segments[..6] == [0x0064, 0xff9b, 0, 0, 0, 0];
            // NAT64 local-use prefix (64:ff9b:1::/48, RFC 8215).
            let nat64_local = segments[0] == 0x0064 && segments[1] == 0xff9b && segments[2] == 1;
            // IPv4-compatible (::/96, RFC 4291) and IPv4-translated (::ffff:0:0:0/96, RFC 2765).
            let ipv4_compatible = segments[..6] == [0, 0, 0, 0, 0, 0];
            let ipv4_translated = segments[..6] == [0, 0, 0, 0, 0xffff, 0];
            // Teredo (2001:0000::/32, RFC 4380).
            let teredo = segments[0] == 0x2001 && segments[1] == 0x0000;
            // 6to4 (2002::/16, RFC 3056).
            let six_to_four = segments[0] == 0x2002;
            let bits = u128::from_be_bytes(v6.octets());
            let ietf_protocol_exception = bits == 0x2001_0001_0000_0000_0000_0000_0000_0001
                || bits == 0x2001_0001_0000_0000_0000_0000_0000_0002
                || (segments[0] == 0x2001 && segments[1] == 3)
                || (segments[0] == 0x2001 && segments[1] == 4 && segments[2] == 0x0112)
                || (segments[0] == 0x2001 && (0x20..=0x3f).contains(&segments[1]));
            let ietf_protocol_assignment =
                segments[0] == 0x2001 && segments[1] < 0x0200 && !ietf_protocol_exception;
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.to_ipv4_mapped().is_some()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || site_local
                || documentation_3fff
                || documentation_2001
                || discard_only
                || dummy_prefix
                || nat64_wkp
                || nat64_local
                || ipv4_compatible
                || ipv4_translated
                || teredo
                || six_to_four
                || ietf_protocol_assignment
                || segments[0] == 0x5f00
        },
    }
}

fn validate_ssrf_ips(host: &str, ips: &[IpAddr], allowlist: &[ipnet::IpNet]) -> Result<()> {
    if ips.is_empty() {
        return Err(Error::message(format!("DNS resolution failed for {host}")));
    }

    for ip in ips {
        if is_private_ip(ip) && !is_ssrf_allowed(ip, allowlist) {
            return Err(Error::message(format!(
                "SSRF blocked: {host} resolves to non-global IP {ip}"
            )));
        }
    }

    Ok(())
}

/// Resolve the URL host, validate all resolved IPs against the SSRF policy, and
/// return the validated [`SocketAddr`] list so callers can pin DNS on the HTTP
/// client and eliminate DNS-rebinding TOCTOU races.
#[tracing::instrument(level = "debug", skip(url, allowlist), fields(host = ?url.host_str()))]
pub async fn ssrf_check_resolve(url: &Url, allowlist: &[ipnet::IpNet]) -> Result<Vec<SocketAddr>> {
    let port = url.port_or_known_default().unwrap_or(443);
    match url.host() {
        Some(Host::Ipv4(v4)) => {
            let ip = IpAddr::V4(v4);
            validate_ssrf_ips(&v4.to_string(), &[ip], allowlist)?;
            Ok(vec![SocketAddr::new(ip, port)])
        },
        Some(Host::Ipv6(v6)) => {
            let ip = IpAddr::V6(v6);
            validate_ssrf_ips(&v6.to_string(), &[ip], allowlist)?;
            Ok(vec![SocketAddr::new(ip, port)])
        },
        Some(Host::Domain(domain)) => {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((domain, port)).await?.collect();
            let ips: Vec<IpAddr> = addrs.iter().map(SocketAddr::ip).collect();
            validate_ssrf_ips(domain, &ips, allowlist)?;
            Ok(addrs)
        },
        None => Err(Error::message("URL has no host")),
    }
}

/// Resolve the URL host and reject non-global IPs unless explicitly allowlisted.
#[tracing::instrument(level = "debug", skip(url, allowlist), fields(host = ?url.host_str()))]
pub async fn ssrf_check(url: &Url, allowlist: &[ipnet::IpNet]) -> Result<()> {
    ssrf_check_resolve(url, allowlist).await.map(|_| ())
}

/// Blocking variant of [`ssrf_check_resolve`].
pub fn ssrf_check_blocking_resolve(
    url: &Url,
    allowlist: &[ipnet::IpNet],
) -> Result<Vec<SocketAddr>> {
    let port = url.port_or_known_default().unwrap_or(443);
    match url.host() {
        Some(Host::Ipv4(v4)) => {
            let ip = IpAddr::V4(v4);
            validate_ssrf_ips(&v4.to_string(), &[ip], allowlist)?;
            Ok(vec![SocketAddr::new(ip, port)])
        },
        Some(Host::Ipv6(v6)) => {
            let ip = IpAddr::V6(v6);
            validate_ssrf_ips(&v6.to_string(), &[ip], allowlist)?;
            Ok(vec![SocketAddr::new(ip, port)])
        },
        Some(Host::Domain(domain)) => {
            let addrs: Vec<SocketAddr> = (domain, port).to_socket_addrs()?.collect();
            let ips: Vec<IpAddr> = addrs.iter().map(SocketAddr::ip).collect();
            validate_ssrf_ips(domain, &ips, allowlist)?;
            Ok(addrs)
        },
        None => Err(Error::message("URL has no host")),
    }
}

/// Blocking variant of [`ssrf_check`].
pub fn ssrf_check_blocking(url: &Url, allowlist: &[ipnet::IpNet]) -> Result<()> {
    ssrf_check_blocking_resolve(url, allowlist).map(|_| ())
}

/// `reqwest` DNS resolver that validates every resolved IP against the SSRF
/// policy at connection time, preventing DNS-rebinding TOCTOU attacks even for
/// long-lived HTTP clients.
#[derive(Debug, Clone)]
pub struct SsrfDnsResolver {
    allowlist: Vec<ipnet::IpNet>,
}

impl SsrfDnsResolver {
    #[must_use]
    pub fn new(allowlist: Vec<ipnet::IpNet>) -> Self {
        Self { allowlist }
    }
}

impl reqwest::dns::Resolve for SsrfDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let allowlist = self.allowlist.clone();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|err| -> Box<dyn std::error::Error + Send + Sync> { Box::new(err) })?
                .collect();
            let ips: Vec<IpAddr> = addrs.iter().map(SocketAddr::ip).collect();
            validate_ssrf_ips(&host, &ips, &allowlist)
                .map_err(|err| -> Box<dyn std::error::Error + Send + Sync> { Box::new(err) })?;
            let iter: reqwest::dns::Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{
        net::{IpAddr, Ipv4Addr, Ipv6Addr},
        str::FromStr,
    };

    use {
        super::{
            extract_embedded_ipv4, is_private_ip, is_ssrf_allowed, ssrf_check, ssrf_check_blocking,
            ssrf_check_resolve,
        },
        url::Url,
    };

    #[test]
    fn private_ip_v4_rules() {
        for addr in [
            "0.1.2.3",
            "127.0.0.1",
            "192.168.1.1",
            "10.0.0.1",
            "172.16.0.1",
            "169.254.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "198.18.0.1",
            "198.51.100.1",
            "192.88.99.2",
            "203.0.113.1",
            "224.0.0.1",
            "233.252.0.1",
            "240.0.0.1",
            "255.255.255.255",
        ] {
            let ip =
                IpAddr::from_str(addr).unwrap_or_else(|error| panic!("valid test ip: {error}"));
            assert!(is_private_ip(&ip), "{addr} should be private");
        }

        for addr in [
            "8.8.8.8",
            "1.1.1.1",
            "93.184.216.34",
            "192.0.0.9",
            "192.0.0.10",
            "192.31.196.1",
        ] {
            let ip =
                IpAddr::from_str(addr).unwrap_or_else(|error| panic!("valid test ip: {error}"));
            assert!(!is_private_ip(&ip), "{addr} should be public");
        }
    }

    #[test]
    fn private_ip_v6_rules() {
        for addr in [
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
            "ff0e::1",
            "2001:2::1",
            "2001:db8::1",
            "100:0:0:1::1",
            "3fff::1",
            // NAT64 well-known prefix (64:ff9b::/96) and local-use (64:ff9b:1::/48)
            "64:ff9b::a9fe:a9fe",
            "64:ff9b::7f00:1",
            "64:ff9b::808:808",
            "64:ff9b:1::1",
            "64:ff9b:1::a9fe:a9fe",
            // IPv4-compatible (::/96) and IPv4-translated (::ffff:0:0:0/96)
            "::192.0.2.1",
            "::169.254.169.254",
            "::127.0.0.1",
            "::ffff:0:127.0.0.1",
            // IPv4-mapped (::ffff:0:0/96)
            "::ffff:8.8.8.8",
            "::ffff:7f00:1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:192.168.1.1",
            "::ffff:169.254.169.254",
            // Teredo (2001:0000::/32)
            "2001::1",
            "2001:0000:4136:e378:8000:63bf:5601:5601",
            "2001:0000:4136:e378:8000:63bf:5601:5602",
            // 6to4 (2002::/16)
            "2002::1",
            "2002:a9fe:a9fe::",
            "2002:7f00:1::",
            "5f00::1",
        ] {
            let ip =
                IpAddr::from_str(addr).unwrap_or_else(|error| panic!("valid test ip: {error}"));
            assert!(is_private_ip(&ip), "{addr} should be private");
        }

        for addr in [
            "2607:f8b0:4004:800::200e",
            "2606:4700:4700::1111",
            "2001:1::1",
            "2001:1::2",
            "2001:3::1",
            "2001:4:112::1",
            "2001:20::1",
            "2001:30::1",
        ] {
            let public =
                IpAddr::from_str(addr).unwrap_or_else(|error| panic!("valid test ip: {error}"));
            assert!(!is_private_ip(&public), "{addr} should be global");
        }
    }

    #[test]
    fn extract_embedded_ipv4_decodes_transition_addresses() {
        let cases = [
            ("::ffff:127.0.0.1", Some(Ipv4Addr::new(127, 0, 0, 1))),
            ("::169.254.169.254", Some(Ipv4Addr::new(169, 254, 169, 254))),
            ("::ffff:0:10.0.0.1", Some(Ipv4Addr::new(10, 0, 0, 1))),
            (
                "64:ff9b::a9fe:a9fe",
                Some(Ipv4Addr::new(169, 254, 169, 254)),
            ),
            ("2002:a9fe:a9fe::", Some(Ipv4Addr::new(169, 254, 169, 254))),
            (
                "2001:0000:4136:e378:8000:63bf:5601:5601",
                Some(Ipv4Addr::new(169, 254, 169, 254)),
            ),
            ("2607:f8b0:4004:800::200e", None),
            ("::1", None),
        ];
        for (addr, expected) in cases {
            let v6 = Ipv6Addr::from_str(addr).unwrap_or_else(|e| panic!("valid v6 {addr}: {e}"));
            assert_eq!(extract_embedded_ipv4(&v6), expected, "{addr}");
        }
    }

    #[test]
    fn allowlist_cidr_match() {
        let allowlist: Vec<ipnet::IpNet> = vec![
            "172.22.0.0/16"
                .parse()
                .unwrap_or_else(|error| panic!("valid cidr: {error}")),
        ];
        let ip =
            IpAddr::from_str("172.22.1.5").unwrap_or_else(|error| panic!("valid test ip: {error}"));
        assert!(is_ssrf_allowed(&ip, &allowlist));
    }

    #[tokio::test]
    async fn blocks_localhost_async() {
        let url = Url::parse("http://127.0.0.1/secret")
            .unwrap_or_else(|error| panic!("valid url: {error}"));
        let result = ssrf_check(&url, &[]).await;
        assert!(result.is_err());
        assert!(
            result
                .err()
                .unwrap_or_else(|| panic!("expected ssrf error"))
                .to_string()
                .contains("SSRF")
        );
    }

    #[tokio::test]
    async fn blocks_ipv6_transition_urls_async_and_blocking() {
        for raw in [
            "http://[64:ff9b::a9fe:a9fe]/latest/meta-data/",
            "http://[64:ff9b::7f00:1]/",
            "http://[64:ff9b:1::1]/",
            "http://[2002:a9fe:a9fe::]/",
            "http://[2002:7f00:1::]/",
            "http://[2001:0000:4136:e378:8000:63bf:5601:5601]/",
            "http://[::169.254.169.254]/",
            "http://[::ffff:7f00:1]/",
            "http://[::ffff:127.0.0.1]/secret",
        ] {
            let url = Url::parse(raw).unwrap_or_else(|e| panic!("valid url {raw}: {e}"));
            let async_res = ssrf_check(&url, &[]).await;
            assert!(async_res.is_err(), "async should block {raw}");
            assert!(
                async_res
                    .err()
                    .unwrap_or_else(|| panic!("expected ssrf error for {raw}"))
                    .to_string()
                    .contains("SSRF"),
                "async error for {raw} should mention SSRF"
            );

            let blocking_res = ssrf_check_blocking(&url, &[]);
            assert!(blocking_res.is_err(), "blocking should block {raw}");
            assert!(
                blocking_res
                    .err()
                    .unwrap_or_else(|| panic!("expected ssrf error for {raw}"))
                    .to_string()
                    .contains("SSRF"),
                "blocking error for {raw} should mention SSRF"
            );
        }
    }

    #[tokio::test]
    async fn ssrf_check_resolve_returns_validated_socket_addr() {
        let allowlist: Vec<ipnet::IpNet> = vec![
            "172.22.0.0/16"
                .parse()
                .unwrap_or_else(|error| panic!("valid cidr: {error}")),
        ];
        let url = Url::parse("http://172.22.1.5:8080/api")
            .unwrap_or_else(|error| panic!("valid url: {error}"));
        let addrs = ssrf_check_resolve(&url, &allowlist)
            .await
            .unwrap_or_else(|error| panic!("expected allowlisted ip: {error}"));
        assert_eq!(addrs.len(), 1);
        assert_eq!(addrs[0].port(), 8080);
        assert_eq!(addrs[0].ip().to_string(), "172.22.1.5");
    }
}
