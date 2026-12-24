// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! One-click unsubscribing (RFC 8058).

use std::time::Duration;

/// What RFC 8058 §3.2 has the request say.
const BODY: &str = "List-Unsubscribe=One-Click";
const TIMEOUT: Duration = Duration::from_secs(20);

/// Posts to a list's one-click handle, which must be `https`.
pub fn post(url: &str, user_agent: &str) -> Result<(), String> {
    let url = url.trim();
    let https = url
        .get(..8)
        .is_some_and(|start| start.eq_ignore_ascii_case("https://"));
    if !https {
        return Err("the list's one-click handle is not an https address".to_string());
    }
    send(url, user_agent)
}

/// Only an answer of success counts. A redirect is not followed (§3.2 asks
/// senders not to redirect, and following one would drop the body).
fn send(url: &str, user_agent: &str) -> Result<(), String> {
    let answer = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(TIMEOUT)
        .user_agent(user_agent)
        .build()
        .post(url)
        .set("Content-Type", "application/x-www-form-urlencoded")
        .send_string(BODY);
    let status = match answer {
        Ok(response) => response.status(),
        Err(ureq::Error::Status(status, _)) => status,
        Err(e) => return Err(e.to_string()),
    };
    match status {
        200..=299 => Ok(()),
        _ => Err(format!("the list's server answered {status}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// A server for one request: the URL to it, and what it was sent.
    fn answer(status: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/u", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0; 1024];
            while !got.ends_with(BODY.as_bytes()) {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0, "request ended early");
                got.extend_from_slice(&buf[..n]);
            }
            write!(
                stream,
                "HTTP/1.1 {status}\r\nLocation: /v\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            String::from_utf8(got).unwrap()
        });
        (url, server)
    }

    #[test]
    fn the_request_is_the_one_rfc_8058_asks_for() {
        let (url, server) = answer("200 OK");
        assert_eq!(send(&url, "Buzon-test"), Ok(()));
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /u HTTP/1.1\r\n"), "{request}");
        assert!(request.contains("\r\nUser-Agent: Buzon-test\r\n"));
        assert!(request.contains("\r\nContent-Type: application/x-www-form-urlencoded\r\n"));
    }

    #[test]
    fn a_redirect_or_an_error_is_not_success() {
        for status in ["302 Found", "404 Not Found", "500 Oops"] {
            let (url, server) = answer(status);
            let why = send(&url, "t").unwrap_err();
            assert!(why.ends_with(&status[..3]), "{why}");
            server.join().unwrap();
        }
    }

    #[test]
    fn only_https_is_posted_to() {
        for url in ["http://127.0.0.1:1/", "ftp://x", "https:/", "héllo://x"] {
            assert!(
                post(url, "t").unwrap_err().contains("not an https"),
                "{url}"
            );
        }
    }
}
