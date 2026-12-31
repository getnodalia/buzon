// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! JMAP EventSource (SSE) push listener (RFC 8620 §7.3).

use std::io::{BufRead, BufReader};
use std::time::Duration;

use tokio::sync::mpsc;

use crate::wire::{fill_template, JmapSession};

/// Parses an SSE byte stream, invoking `on_state` whenever an `event: state` block finishes.
/// Stops early if `on_state` returns `false` or the stream reaches EOF.
pub fn parse_sse_stream<R: BufRead, F: FnMut() -> bool>(reader: R, mut on_state: F) {
    let mut current_event = String::new();
    for line_res in reader.lines() {
        let Ok(raw_line) = line_res else {
            break;
        };
        let line = raw_line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("event:") {
            current_event = rest.trim().to_string();
        } else if line.is_empty() {
            if current_event == "state" && !on_state() {
                break;
            }
            current_event.clear();
        }
    }
}

/// Spawns a dedicated OS thread listening on the session's `eventSourceUrl` and sending `()`
/// over `tx` on each `event: state` notification. Exits automatically when `tx` closes.
pub fn spawn_jmap_push_with<FReach>(
    s: JmapSession,
    tx: mpsc::UnboundedSender<()>,
    reaches_url: FReach,
) where
    FReach: Fn(&str) -> bool + Send + 'static,
{
    let Some(template) = s.event_source_url.clone() else {
        return;
    };
    let url = fill_template(
        &template,
        &[
            ("types", "Email,Mailbox"),
            ("closeafter", "no"),
            ("ping", "30"),
        ],
    );

    let _ = std::thread::Builder::new()
        .name("jmap-push".into())
        .spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(20))
                .timeout_read(Duration::from_secs(120))
                .build();

            loop {
                if tx.is_closed() {
                    break;
                }
                if !reaches_url(&url) {
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                }
                tracing::debug!(target: "buzon::jmap", "> GET events");
                match agent
                    .get(&url)
                    .set("Authorization", &s.auth)
                    .set("Accept", "text/event-stream")
                    .call()
                {
                    Ok(resp) => {
                        let reader = BufReader::new(resp.into_reader());
                        parse_sse_stream(reader, || tx.send(()).is_ok());
                    }
                    Err(err) => {
                        tracing::warn!(target: "buzon::jmap", "< {err} (GET events)");
                    }
                }
                if tx.is_closed() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(30));
            }
        });
}
