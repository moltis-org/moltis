use std::net::{IpAddr, SocketAddr};

use {crate::error::Error, url::Url};

use crate::Result;

pub use moltis_common::ssrf::{SsrfDnsResolver, extract_embedded_ipv4};

/// Check if an IP is covered by an SSRF allowlist entry.
#[must_use]
pub fn is_ssrf_allowed(ip: &IpAddr, allowlist: &[ipnet::IpNet]) -> bool {
    moltis_common::ssrf::is_ssrf_allowed(ip, allowlist)
}

/// Check if an IP address is private, loopback, link-local, an IPv6 transition
/// address, or otherwise unsuitable for outbound fetches.
#[must_use]
pub fn is_private_ip(ip: &IpAddr) -> bool {
    moltis_common::ssrf::is_private_ip(ip)
}

/// SSRF protection for async callers returning validated resolved socket
/// addresses for DNS pinning.
#[tracing::instrument(level = "debug", skip(url, allowlist), fields(host = ?url.host_str()))]
pub async fn ssrf_check_resolve(url: &Url, allowlist: &[ipnet::IpNet]) -> Result<Vec<SocketAddr>> {
    moltis_common::ssrf::ssrf_check_resolve(url, allowlist)
        .await
        .map_err(|err| Error::message(err.to_string()))
}

/// SSRF protection for async callers.
///
/// Resolves the URL host and rejects private/loopback/link-local/transition IPs
/// unless explicitly allowlisted.
#[tracing::instrument(level = "debug", skip(url, allowlist), fields(host = ?url.host_str()))]
pub async fn ssrf_check(url: &Url, allowlist: &[ipnet::IpNet]) -> Result<()> {
    ssrf_check_resolve(url, allowlist).await.map(|_| ())
}

/// SSRF protection for blocking callers returning validated resolved socket
/// addresses.
pub fn ssrf_check_blocking_resolve(
    url: &Url,
    allowlist: &[ipnet::IpNet],
) -> Result<Vec<SocketAddr>> {
    moltis_common::ssrf::ssrf_check_blocking_resolve(url, allowlist)
        .map_err(|err| Error::message(err.to_string()))
}

/// SSRF protection for blocking callers.
pub fn ssrf_check_blocking(url: &Url, allowlist: &[ipnet::IpNet]) -> Result<()> {
    ssrf_check_blocking_resolve(url, allowlist).map(|_| ())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {super::*, rstest::rstest};

    #[rstest]
    #[case("127.0.0.1", true)]
    #[case("192.168.1.1", true)]
    #[case("10.0.0.1", true)]
    #[case("172.16.0.1", true)]
    #[case("169.254.1.1", true)]
    #[case("169.254.169.254", true)]
    #[case("100.64.0.1", true)]
    #[case("0.0.0.0", true)]
    #[case("8.8.8.8", false)]
    #[case("1.1.1.1", false)]
    fn private_ip_v4(#[case] addr: &str, #[case] expected: bool) {
        let ip: IpAddr = addr.parse().unwrap();
        assert_eq!(is_private_ip(&ip), expected, "{addr}");
    }

    #[rstest]
    #[case("::1", true)]
    #[case("::", true)]
    #[case("fd00::1", true)]
    #[case("fe80::1", true)]
    // NAT64 WKP (64:ff9b::/96) and local-use (64:ff9b:1::/48)
    #[case("64:ff9b::a9fe:a9fe", true)]
    #[case("64:ff9b::7f00:1", true)]
    #[case("64:ff9b::808:808", true)]
    #[case("64:ff9b:1::1", true)]
    // 6to4 (2002::/16)
    #[case("2002:a9fe:a9fe::", true)]
    #[case("2002:7f00:1::", true)]
    // Teredo (2001:0000::/32)
    #[case("2001:0000:4136:e378:8000:63bf:5601:5601", true)]
    #[case("2001:0000:4136:e378:8000:63bf:5601:5602", true)]
    // IPv4-compatible (::/96) and IPv4-translated (::ffff:0:0:0/96)
    #[case("::169.254.169.254", true)]
    #[case("::127.0.0.1", true)]
    #[case("::ffff:0:127.0.0.1", true)]
    // IPv4-mapped (::ffff:0:0/96)
    #[case("::ffff:7f00:1", true)]
    #[case("::ffff:127.0.0.1", true)]
    #[case("::ffff:169.254.169.254", true)]
    // Global IPv6
    #[case("2607:f8b0:4004:800::200e", false)]
    fn private_ip_v6(#[case] addr: &str, #[case] expected: bool) {
        let ip: IpAddr = addr.parse().unwrap();
        assert_eq!(is_private_ip(&ip), expected, "{addr}");
    }

    #[tokio::test]
    async fn blocks_localhost_async() {
        let url = Url::parse("http://127.0.0.1/secret").unwrap();
        let result = ssrf_check(&url, &[]).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("SSRF"));
    }

    #[test]
    fn blocks_localhost_blocking() {
        let url = Url::parse("http://127.0.0.1/secret").unwrap();
        let result = ssrf_check_blocking(&url, &[]);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("SSRF"));
    }

    #[rstest]
    #[case("http://[64:ff9b::a9fe:a9fe]/latest/meta-data/")]
    #[case("http://[64:ff9b::7f00:1]/")]
    #[case("http://[64:ff9b:1::1]/")]
    #[case("http://[2002:a9fe:a9fe::]/")]
    #[case("http://[2002:7f00:1::]/")]
    #[case("http://[2001:0000:4136:e378:8000:63bf:5601:5602]/")]
    #[case("http://[::169.254.169.254]/")]
    #[case("http://[::ffff:7f00:1]/")]
    #[tokio::test]
    async fn blocks_ipv6_transition_vectors(#[case] raw_url: &str) {
        let url = Url::parse(raw_url).unwrap();
        let async_err = ssrf_check(&url, &[]).await.unwrap_err();
        assert!(async_err.to_string().contains("SSRF"), "{raw_url}");
        let blocking_err = ssrf_check_blocking(&url, &[]).unwrap_err();
        assert!(blocking_err.to_string().contains("SSRF"), "{raw_url}");
    }

    #[test]
    fn allowlist_cidr_match() {
        let allowlist: Vec<ipnet::IpNet> = vec!["172.22.0.0/16".parse().unwrap()];
        let ip: IpAddr = "172.22.1.5".parse().unwrap();
        assert!(is_ssrf_allowed(&ip, &allowlist));
    }

    #[test]
    fn allowlist_non_match() {
        let allowlist: Vec<ipnet::IpNet> = vec!["172.22.0.0/16".parse().unwrap()];
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        assert!(!is_ssrf_allowed(&ip, &allowlist));
    }

    #[tokio::test]
    async fn allowlist_permits_private_async() {
        let allowlist: Vec<ipnet::IpNet> = vec!["172.22.0.0/16".parse().unwrap()];
        let url = Url::parse("http://172.22.1.5/api").unwrap();
        let result = ssrf_check(&url, &allowlist).await;
        assert!(result.is_ok());
    }

    #[test]
    fn allowlist_permits_private_blocking() {
        let allowlist: Vec<ipnet::IpNet> = vec!["172.22.0.0/16".parse().unwrap()];
        let url = Url::parse("http://172.22.1.5/api").unwrap();
        let result = ssrf_check_blocking(&url, &allowlist);
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn ssrf_check_resolve_returns_socket_addrs() {
        let allowlist: Vec<ipnet::IpNet> = vec!["172.22.0.0/16".parse().unwrap()];
        let url = Url::parse("http://172.22.1.5:8080/api").unwrap();
        let addrs = ssrf_check_resolve(&url, &allowlist).await.unwrap();
        assert_eq!(addrs, vec!["172.22.1.5:8080".parse().unwrap()]);
    }
}
