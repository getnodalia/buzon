// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Composer autocomplete address history and per-account correspondent lookup.

use std::collections::{HashMap, HashSet};

use rusqlite::params;

use crate::open::Cache;

fn accumulate_address(
    totals: &mut HashMap<String, (String, u32)>,
    name: &str,
    email: &str,
    weight: u32,
) {
    let trimmed_email = email.trim();
    if trimmed_email.is_empty() || !trimmed_email.contains('@') {
        return;
    }
    let key = trimmed_email.to_lowercase();
    let trimmed_name = name.trim();
    let preferred = if !trimmed_name.is_empty() && trimmed_name != trimmed_email {
        trimmed_name
    } else {
        trimmed_email
    };
    let entry = totals
        .entry(key)
        .or_insert_with(|| (preferred.to_string(), 0));
    if entry.0.is_empty() {
        entry.0 = preferred.to_string();
    }
    entry.1 = entry.1.saturating_add(weight);
}

impl Cache {
    /// Increments send frequency for each `(name, email)` pair in `addresses`.
    pub fn record_addresses(&self, entries: &[(String, String)]) {
        for (name, email) in entries {
            let trimmed_email = email.trim().to_lowercase();
            if trimmed_email.is_empty() || !trimmed_email.contains('@') {
                continue;
            }
            if let Err(err) = self.conn.execute(
                "INSERT INTO addresses (email, name, count) VALUES (?1, ?2, 1)
                 ON CONFLICT(email) DO UPDATE SET
                   count = count + 1,
                   name = CASE WHEN excluded.name <> '' THEN excluded.name ELSE addresses.name END",
                params![trimmed_email, name.trim()],
            ) {
                tracing::warn!("record_addresses failed: {err}");
            }
        }
    }

    /// Aggregates `(display_name, lowercased_email, count)` from `messages` and `addresses`,
    /// sorted by count descending.
    pub fn address_history(&self) -> Vec<(String, String, u32)> {
        let mut totals: HashMap<String, (String, u32)> = HashMap::new();

        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT from_name, from_addr, recipients, cc FROM messages")
        {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            }) {
                for (from_name, from_addr, recipients, cc) in rows.filter_map(Result::ok) {
                    accumulate_address(&mut totals, &from_name, &from_addr, 1);
                    for addr in recipients.split(',') {
                        let t = addr.trim();
                        accumulate_address(&mut totals, t, t, 1);
                    }
                    for addr in cc.split(',') {
                        let t = addr.trim();
                        accumulate_address(&mut totals, t, t, 1);
                    }
                }
            }
        }

        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT name, email, count FROM addresses")
        {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            }) {
                for (name, email, count) in rows.filter_map(Result::ok) {
                    accumulate_address(&mut totals, &name, &email, count.max(0) as u32);
                }
            }
        }

        let mut out: Vec<(String, String, u32)> = totals
            .into_iter()
            .map(|(email, (name, count))| (name, email, count))
            .collect();
        out.sort_by_key(|entry| std::cmp::Reverse(entry.2));
        out
    }

    /// Lowercased email addresses appearing in `from_addr`, `recipients`, or `cc` of `account_id`.
    pub fn account_addresses(&self, account_id: u32) -> HashSet<String> {
        let mut out = HashSet::new();
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT from_addr, recipients, cc FROM messages WHERE account_id = ?1")
        else {
            return out;
        };
        let Ok(rows) = stmt.query_map(params![account_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        }) else {
            return out;
        };
        for (from_addr, recipients, cc) in rows.filter_map(Result::ok) {
            let from = from_addr.trim();
            if from.contains('@') {
                out.insert(from.to_lowercase());
            }
            for item in recipients.split(',').chain(cc.split(',')) {
                let addr = item.trim();
                if addr.contains('@') {
                    out.insert(addr.to_lowercase());
                }
            }
        }
        out
    }
}
