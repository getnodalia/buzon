// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! TLS connector policy for mail servers, local bridges (loopback), and hostname-mismatch detection.

use std::net::IpAddr;

use async_native_tls::TlsConnector;

const HOSTNAME_MISMATCH_PATTERNS: [&str; 6] = [
    "hostname mismatch",
    "host name mismatch",
    "certificate name does not match",
    "does not match the",
    "invalid for name",
    "notvalidforname",
];

/// True only when `host` names this machine's loopback interface (`localhost` or loopback IP).
pub fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.eq_ignore_ascii_case("localhost") {
        return true;
    }
    trimmed.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Builds an async TLS connector honoring loopback bridge certs and explicit user overrides.
pub fn tls_connector(
    host: &str,
    accept_hostname_mismatch: bool,
    accept_invalid_certs: bool,
) -> TlsConnector {
    let base = TlsConnector::new();
    if is_loopback_host(host) || accept_invalid_certs {
        base.danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true)
    } else if accept_hostname_mismatch {
        base.danger_accept_invalid_hostnames(true)
    } else {
        base
    }
}

/// True when a TLS handshake error string indicates a certificate hostname mismatch.
pub fn is_hostname_mismatch(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    HOSTNAME_MISMATCH_PATTERNS
        .iter()
        .any(|pat| lower.contains(pat))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_machine_counts_as_a_local_bridge() {
        for ok in [
            "127.0.0.1",
            "localhost",
            "LocalHost",
            "::1",
            "[::1]",
            "127.1.2.3",
        ] {
            assert!(is_loopback_host(ok), "expected loopback: {ok}");
        }
        for bad in [
            "localhost.evil.com",
            "127.0.0.1.example.com",
            "192.168.1.1",
            "mail.example",
        ] {
            assert!(!is_loopback_host(bad), "expected non-loopback: {bad}");
        }
    }

    #[test]
    fn names_the_name_check_only() {
        assert!(is_hostname_mismatch(
            "TLS error: certificate name does not match"
        ));
        assert!(is_hostname_mismatch("Host Name Mismatch for mail.example"));
        assert!(is_hostname_mismatch("NotValidForName"));
        assert!(!is_hostname_mismatch("self signed certificate in chain"));
        assert!(!is_hostname_mismatch("connection timed out"));
    }
}
