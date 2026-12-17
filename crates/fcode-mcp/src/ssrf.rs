// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! OAuth `resource_metadata` origin and SSRF guard.
//!
//! MCP authorization can point a client at a `resource_metadata` document.
//! That URL must stay on the same HTTPS origin as the protected resource and
//! must never resolve to loopback, private, link-local, or cloud metadata
//! addresses. The guard is layered:
//!
//! 1. [`SsrfGuard::new`] validates the trusted resource origin itself,
//! 2. [`SsrfGuard::validate`] enforces same-origin for metadata URLs,
//! 3. [`guard_resolved_addresses`] must be called with the DNS answer before a
//!    connection is opened, closing the DNS-rebinding gap.
//!
//! The contract keeps OAuth metadata fetches constrained before any production
//! OAuth flow is wired.

use std::net::{IpAddr, Ipv4Addr};

use thiserror::Error;
use url::Url;

/// Why a URL or resolved address was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SsrfError {
    /// The URL could not be parsed by the caller.
    #[error("URL parse error: {0}")]
    Parse(String),
    /// Only HTTPS is accepted.
    #[error("OAuth metadata requires https, got `{0}`")]
    InsecureScheme(String),
    /// The metadata URL points at a different origin.
    #[error("metadata origin `{0}` does not match the resource origin")]
    CrossOrigin(String),
    /// Userinfo in a URL can smuggle a different authority.
    #[error("URL must not contain credentials")]
    Credentials,
    /// The host is a known metadata service name.
    #[error("host `{0}` is a metadata-service name")]
    MetadataHost(String),
    /// The host or resolved address is in a blocked range.
    #[error("address `{0}` is not publicly routable")]
    BlockedAddress(String),
    /// The URL has no host.
    #[error("URL has no host")]
    MissingHost,
}

/// A validated, trusted OAuth resource origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsrfGuard {
    host: String,
    port: u16,
}

impl SsrfGuard {
    /// Validate the protected resource URL and remember its origin.
    ///
    /// # Errors
    ///
    /// Returns [`SsrfError`] for non-HTTPS URLs, credentials, metadata host
    /// names, or blocked literal addresses.
    pub fn new(resource: &Url) -> Result<Self, SsrfError> {
        validate_https_origin(resource)?;
        let host = resource
            .host_str()
            .ok_or(SsrfError::MissingHost)?
            .to_ascii_lowercase();
        validate_host(&host)?;
        Ok(Self {
            host,
            port: resource.port_or_known_default().unwrap_or(443),
        })
    }

    /// Validate a `resource_metadata` URL against the trusted origin.
    ///
    /// # Errors
    ///
    /// Returns [`SsrfError`] when the URL leaves the origin, uses credentials,
    /// or names a blocked host.
    pub fn validate(&self, metadata: &Url) -> Result<(), SsrfError> {
        validate_https_origin(metadata)?;
        let host = metadata
            .host_str()
            .ok_or(SsrfError::MissingHost)?
            .to_ascii_lowercase();
        let port = metadata.port_or_known_default().unwrap_or(443);
        if host != self.host || port != self.port {
            return Err(SsrfError::CrossOrigin(format!("{host}:{port}")));
        }
        validate_host(&host)
    }
}

fn validate_https_origin(url: &Url) -> Result<(), SsrfError> {
    if url.scheme() != "https" {
        return Err(SsrfError::InsecureScheme(url.scheme().to_string()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(SsrfError::Credentials);
    }
    if url.host_str().is_none() {
        return Err(SsrfError::MissingHost);
    }
    Ok(())
}

fn validate_host(host: &str) -> Result<(), SsrfError> {
    let lower = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "localhost"
            | "metadata"
            | "metadata.google.internal"
            | "metadata.azure.internal"
            | "instance-data"
            | "instance-data.ec2.internal"
    ) || lower.ends_with(".local")
        || lower.ends_with(".internal")
    {
        return Err(SsrfError::MetadataHost(lower));
    }
    if let Ok(ip) = lower.parse::<IpAddr>()
        && is_blocked_ip(ip)
    {
        return Err(SsrfError::BlockedAddress(ip.to_string()));
    }
    Ok(())
}

/// Whether an address is loopback, private, link-local, unspecified,
/// multicast, documentation-only, or an IPv4-mapped private address.
#[must_use]
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_v4(mapped);
            }
            if let Some(compatible) = v6.to_ipv4() {
                return is_blocked_v4(compatible);
            }
            let segments = v6.segments();
            // 6to4 embeds an IPv4 address in bits 16..48.
            if segments[0] == 0x2002 {
                let embedded = std::net::Ipv4Addr::new(
                    (segments[1] >> 8) as u8,
                    segments[1] as u8,
                    (segments[2] >> 8) as u8,
                    segments[2] as u8,
                );
                if is_blocked_v4(embedded) {
                    return true;
                }
            }
            // NAT64 well-known prefix 64:ff9b::/96 embeds IPv4 in the last 32 bits.
            if segments[0] == 0x0064
                && segments[1] == 0xff9b
                && segments[2] == 0
                && segments[3] == 0
                && segments[4] == 0
                && segments[5] == 0
            {
                // Block the NAT64 well-known mapping range entirely.
                return true;
            }
            // Local-use NAT64 prefix 64:ff9b:1::/48 is not a public destination.
            if segments[0] == 0x0064 && segments[1] == 0xff9b && segments[2] == 1 {
                return true;
            }
            // Teredo embeds the client address XOR 0xffffffff in the last 32 bits.
            if segments[0] == 0x2001 && segments[1] == 0 {
                let encoded = u32::from_be_bytes([
                    (segments[6] >> 8) as u8,
                    segments[6] as u8,
                    (segments[7] >> 8) as u8,
                    segments[7] as u8,
                ]);
                let embedded = std::net::Ipv4Addr::from(!encoded);
                if is_blocked_v4(embedded) {
                    return true;
                }
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                || (v6.segments()[0] & 0xffc0) == 0xfec0
                || (v6.segments()[0] == 0x2001 && v6.segments()[1] == 0x0db8)
        }
    }
}

fn is_blocked_v4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || octets[0] == 0
        || octets[0] >= 240
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
        || (octets[0] == 198 && matches!(octets[1], 18 | 19))
        || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
}

/// Reject a DNS answer if any address is blocked.
///
/// Call this immediately before opening the connection, after resolution.
///
/// # Errors
///
/// Returns [`SsrfError::BlockedAddress`] for the first blocked address.
pub fn guard_resolved_addresses(addresses: &[IpAddr]) -> Result<(), SsrfError> {
    for address in addresses {
        if is_blocked_ip(*address) {
            return Err(SsrfError::BlockedAddress(address.to_string()));
        }
    }
    Ok(())
}

/// Convenience: parse and validate one metadata URL against a resource URL.
///
/// # Errors
///
/// Returns [`SsrfError::Parse`] or any validation error.
pub fn validate_resource_metadata(resource: &str, metadata: &str) -> Result<Url, SsrfError> {
    let resource = Url::parse(resource).map_err(|error| SsrfError::Parse(error.to_string()))?;
    let metadata = Url::parse(metadata).map_err(|error| SsrfError::Parse(error.to_string()))?;
    let guard = SsrfGuard::new(&resource)?;
    guard.validate(&metadata)?;
    Ok(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(value: &str) -> Url {
        Url::parse(value).expect("url")
    }

    #[test]
    fn same_origin_https_metadata_is_allowed() {
        let resource = url("https://api.example.com/v1/models");
        let guard = SsrfGuard::new(&resource).expect("guard");
        guard
            .validate(&url(
                "https://api.example.com/.well-known/oauth-protected-resource",
            ))
            .expect("same origin");
        assert!(
            guard
                .validate(&url("https://api.example.com:443/meta"))
                .is_ok()
        );
        assert!(
            validate_resource_metadata(
                "https://api.example.com",
                "https://api.example.com/.well-known/oauth-authorization-server"
            )
            .is_ok()
        );
    }

    #[test]
    fn scheme_origin_and_credentials_are_rejected() {
        let guard = SsrfGuard::new(&url("https://api.example.com")).expect("guard");
        assert!(matches!(
            guard.validate(&url("http://api.example.com/meta")),
            Err(SsrfError::InsecureScheme(_))
        ));
        assert!(matches!(
            guard.validate(&url("https://evil.example.net/meta")),
            Err(SsrfError::CrossOrigin(_))
        ));
        assert!(matches!(
            guard.validate(&url("https://api.example.com:8443/meta")),
            Err(SsrfError::CrossOrigin(_))
        ));
        assert!(matches!(
            guard.validate(&url("https://user:pass@api.example.com/meta")),
            Err(SsrfError::Credentials)
        ));
    }

    #[test]
    fn metadata_hosts_and_blocked_literals_are_rejected() {
        for value in [
            "http://169.254.169.254/latest/meta-data",
            "https://127.0.0.1/meta",
            "https://10.0.0.1/meta",
            "https://192.168.1.5/meta",
            "https://[::1]/meta",
            "https://[fd00::1]/meta",
            "https://metadata.google.internal/meta",
            "https://localhost/meta",
        ] {
            assert!(
                SsrfGuard::new(&url(value)).is_err(),
                "{value} must be blocked"
            );
        }
        assert!(matches!(
            SsrfGuard::new(&url("https://metadata.google.internal")),
            Err(SsrfError::MetadataHost(_))
        ));
    }

    #[test]
    fn resolved_answers_close_the_dns_rebinding_gap() {
        guard_resolved_addresses(&[
            "93.184.216.34".parse().expect("public"),
            "2606:2800:220:1:248:1893:25c8:1946"
                .parse()
                .expect("public v6"),
        ])
        .expect("public answers");
        assert!(matches!(
            guard_resolved_addresses(&[
                "93.184.216.34".parse().expect("public"),
                "127.0.0.1".parse().expect("loopback")
            ]),
            Err(SsrfError::BlockedAddress(_))
        ));
        assert!(is_blocked_ip("169.254.169.254".parse().expect("imds")));
        assert!(is_blocked_ip(
            "::ffff:169.254.169.254".parse().expect("mapped imds")
        ));
        assert!(!is_blocked_ip("8.8.8.8".parse().expect("public")));
    }
}

#[cfg(test)]
mod embedded_address_tests {
    use super::*;

    #[test]
    fn ipv4_compatible_six_to_four_and_reserved_ranges_are_blocked() {
        for value in [
            "::127.0.0.1",
            "::a00:1",
            "2002:c0a8:101::1",
            "240.0.0.1",
            "192.0.0.8",
            "::ffff:169.254.169.254",
            "64:ff9b::a00:1",
            "64:ff9b:1::1",
        ] {
            let ip: IpAddr = value.parse().expect("ip");
            assert!(is_blocked_ip(ip), "{value} must be blocked");
        }
        assert!(!is_blocked_ip("8.8.8.8".parse().expect("public")));
        assert!(!is_blocked_ip(
            "2606:4700:4700::1111".parse().expect("public v6")
        ));
    }

    #[test]
    fn resolved_address_lists_fail_closed_on_any_blocked_entry() {
        let addresses = [
            "8.8.8.8".parse().expect("public"),
            "2002:7f00:1::1".parse().expect("6to4 loopback"),
        ];
        assert!(guard_resolved_addresses(&addresses).is_err());
    }
}
