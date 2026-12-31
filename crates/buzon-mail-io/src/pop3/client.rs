// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Async POP3/TLS/STLS wire client (RFC 1939 / RFC 2595).

use async_native_tls::TlsStream;
use buzon_config::accounts::AccountConfig;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::tls::tls_connector;

/// Connected POP3 session over TLS (implicit port 995 or explicit STLS).
pub struct Pop3 {
    stream: BufReader<TlsStream<TcpStream>>,
}

/// Strips all trailing `\r` and `\n` bytes from a wire line.
pub fn strip_crlf(mut line: &[u8]) -> &[u8] {
    while let Some(&last) = line.last() {
        if last == b'\r' || last == b'\n' {
            line = &line[..line.len() - 1];
        } else {
            break;
        }
    }
    line
}

/// Applies RFC 1939 §3 dot-unstuffing to a multi-line reply line.
/// Returns `None` on the terminating lone `.` line.
pub fn unstuffed(line: &[u8]) -> Option<&[u8]> {
    let trimmed = strip_crlf(line);
    if trimmed == b"." {
        None
    } else if let Some(rest) = trimmed.strip_prefix(b"..") {
        // Return `&trimmed[1..]` keeping the single leading dot.
        let _ = rest;
        Some(&trimmed[1..])
    } else {
        Some(trimmed)
    }
}

/// Parses a `UIDL` multi-line body into `(message_number, uid_string)` pairs.
pub fn parse_uidl(body: &[u8]) -> Vec<(u32, String)> {
    let text = String::from_utf8_lossy(body);
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(num_str), Some(uid)) = (parts.next(), parts.next()) else {
            continue;
        };
        if let Ok(num) = num_str.parse::<u32>() {
            out.push((num, uid.to_string()));
        }
    }
    out
}

fn truncate_log(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

impl Pop3 {
    /// Connects to a POP3 server using implicit TLS on port 995 or explicit STLS otherwise.
    pub async fn connect(account: &AccountConfig) -> Result<Self, String> {
        let host = account.imap_host.as_str();
        let port = account.imap_port;
        let tcp = TcpStream::connect((host, port))
            .await
            .map_err(|e| format!("POP3 connect failed: {e}"))?;
        let connector = tls_connector(host, account.tls_accept_hostname_mismatch, false);

        if port == 995 {
            let tls = connector
                .connect(host, tcp)
                .await
                .map_err(|e| format!("POP3 TLS handshake failed: {e}"))?;
            let mut pop = Self {
                stream: BufReader::new(tls),
            };
            pop.read_reply("CONNECT").await?;
            Ok(pop)
        } else {
            let mut plain = BufReader::new(tcp);
            let mut greeting = Vec::new();
            let n = plain
                .read_until(b'\n', &mut greeting)
                .await
                .map_err(|e| format!("POP3 greeting failed: {e}"))?;
            if n == 0 {
                return Err("connection closed".to_string());
            }
            if !greeting.starts_with(b"+OK") {
                return Err(String::from_utf8_lossy(strip_crlf(&greeting)).into_owned());
            }

            plain
                .get_mut()
                .write_all(b"STLS\r\n")
                .await
                .map_err(|e| format!("POP3 STLS write failed: {e}"))?;
            plain
                .get_mut()
                .flush()
                .await
                .map_err(|e| format!("POP3 STLS flush failed: {e}"))?;

            let mut reply = Vec::new();
            let n = plain
                .read_until(b'\n', &mut reply)
                .await
                .map_err(|e| format!("POP3 STLS reply failed: {e}"))?;
            if n == 0 || !reply.starts_with(b"+OK") {
                return Err("server refused STLS".to_string());
            }

            let tls = connector
                .connect(host, plain.into_inner())
                .await
                .map_err(|e| format!("POP3 STLS handshake failed: {e}"))?;
            Ok(Self {
                stream: BufReader::new(tls),
            })
        }
    }

    async fn read_reply(&mut self, cmd_label: &str) -> Result<(), String> {
        let mut line = Vec::new();
        let n = self
            .stream
            .read_until(b'\n', &mut line)
            .await
            .map_err(|e| format!("POP3 read failed: {e}"))?;
        if n == 0 {
            return Err("connection closed".to_string());
        }
        let text = String::from_utf8_lossy(strip_crlf(&line)).into_owned();
        if line.starts_with(b"+OK") {
            tracing::debug!(
                target: "buzon::pop3",
                "< ({cmd_label}) {}",
                truncate_log(&text, 80)
            );
            Ok(())
        } else {
            tracing::warn!(target: "buzon::pop3", "< ({cmd_label}) {text}");
            Err(text)
        }
    }

    /// Sends a single POP3 command and checks for `+OK`, redacting `PASS` arguments in logs.
    pub async fn command(&mut self, cmd: &str) -> Result<(), String> {
        let shown = if cmd.starts_with("PASS ") {
            "PASS ****"
        } else {
            cmd
        };
        tracing::debug!(target: "buzon::pop3", "> {shown}");
        let wire = format!("{cmd}\r\n");
        self.stream
            .get_mut()
            .write_all(wire.as_bytes())
            .await
            .map_err(|e| format!("POP3 write failed: {e}"))?;
        self.stream
            .get_mut()
            .flush()
            .await
            .map_err(|e| format!("POP3 flush failed: {e}"))?;
        let label = if cmd.starts_with("PASS ") {
            "PASS"
        } else {
            cmd
        };
        self.read_reply(label).await
    }

    async fn multiline(&mut self, cmd: &str) -> Result<Vec<u8>, String> {
        self.command(cmd).await?;
        let mut body = Vec::new();
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = self
                .stream
                .read_until(b'\n', &mut line)
                .await
                .map_err(|e| format!("POP3 multiline read failed: {e}"))?;
            if n == 0 {
                return Err("connection closed".to_string());
            }
            match unstuffed(&line) {
                Some(content) => {
                    body.extend_from_slice(content);
                    body.extend_from_slice(b"\r\n");
                }
                None => break,
            }
        }
        Ok(body)
    }

    /// Authenticates using `USER` and `PASS`.
    pub async fn login(&mut self, user: &str, pass: &str) -> Result<(), String> {
        self.command(&format!("USER {user}")).await?;
        self.command(&format!("PASS {pass}")).await
    }

    /// Fetches all `(message_number, uidl)` entries on the server.
    pub async fn uidl(&mut self) -> Result<Vec<(u32, String)>, String> {
        let body = self.multiline("UIDL").await?;
        Ok(parse_uidl(&body))
    }

    /// Downloads raw RFC 5322 bytes for message number `num`.
    pub async fn retr(&mut self, num: u32) -> Result<Vec<u8>, String> {
        self.multiline(&format!("RETR {num}")).await
    }

    /// Sends `QUIT` to commit deletions and close cleanly, ignoring transport errors.
    pub async fn quit(&mut self) {
        let _ = self.command("QUIT").await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uidl_lines_pair_a_number_with_a_uid() {
        let parsed = parse_uidl(b"1 abc123\r\n2 def456 extra\r\nbad line\r\nonlyone\r\n3 ghi789\n");
        assert_eq!(
            parsed,
            vec![
                (1, "abc123".into()),
                (2, "def456".into()),
                (3, "ghi789".into()),
            ]
        );
        assert!(parse_uidl(b"").is_empty());
    }

    #[test]
    fn a_multiline_reply_loses_its_dot_stuffing_and_ends_at_a_lone_dot() {
        assert_eq!(unstuffed(b".\r\n"), None);
        assert_eq!(unstuffed(b".\n"), None);
        assert_eq!(unstuffed(b"..x\r\n"), Some(b".x".as_slice()));
        assert_eq!(unstuffed(b"...\r\n"), Some(b"..".as_slice()));
        assert_eq!(unstuffed(b".x\r\n"), Some(b".x".as_slice()));
        assert_eq!(unstuffed(b"\r\n"), Some(b"".as_slice()));
        assert_eq!(unstuffed(b"text"), Some(b"text".as_slice()));
    }

    #[test]
    fn strip_crlf_drops_every_trailing_line_end() {
        assert_eq!(strip_crlf(b"a\rb\r\n\r\n"), b"a\rb");
    }
}
