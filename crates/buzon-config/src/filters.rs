// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Incoming mail filter rules, matching semantics, and TOML persistence (`filters.toml`).

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{config_file, is_false, read_toml, save_private_toml};

fn count_unread_default() -> bool {
    true
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

/// Message property inspected by a [`FilterCondition`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterField {
    FromAddress,
    FromName,
    Subject,
    Recipients,
    ReplyTo,
    Body,
    FromInContacts,
    FromNotInContacts,
}

impl FilterField {
    /// All filter fields in canonical UI order.
    pub const ALL: [Self; 8] = [
        Self::FromAddress,
        Self::FromName,
        Self::Subject,
        Self::Recipients,
        Self::ReplyTo,
        Self::Body,
        Self::FromInContacts,
        Self::FromNotInContacts,
    ];

    /// True for address-book membership checks (`FromInContacts` / `FromNotInContacts`).
    pub fn is_contact_check(self) -> bool {
        matches!(self, Self::FromInContacts | Self::FromNotInContacts)
    }
}

/// Comparison operator for a [`FilterCondition`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterMatch {
    Contains,
    Equals,
    StartsWith,
    EndsWith,
}

impl FilterMatch {
    /// All match operators in canonical UI order.
    pub const ALL: [Self; 4] = [
        Self::Contains,
        Self::Equals,
        Self::StartsWith,
        Self::EndsWith,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ContactCheck {
    InContacts,
    NotInContacts,
}

fn to_wire_field(field: FilterField, value: String) -> (FilterField, String, Option<ContactCheck>) {
    match field {
        FilterField::FromInContacts => (
            FilterField::FromAddress,
            String::new(),
            Some(ContactCheck::InContacts),
        ),
        FilterField::FromNotInContacts => (
            FilterField::FromAddress,
            String::new(),
            Some(ContactCheck::NotInContacts),
        ),
        other => (other, value, None),
    }
}

fn from_wire_field(field: FilterField, contacts: Option<ContactCheck>) -> FilterField {
    match contacts {
        Some(ContactCheck::InContacts) => FilterField::FromInContacts,
        Some(ContactCheck::NotInContacts) => FilterField::FromNotInContacts,
        None => field,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FilterConditionDisk {
    field: FilterField,
    matcher: FilterMatch,
    value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contacts: Option<ContactCheck>,
}

/// Single condition inside a [`FilterRule`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "FilterConditionDisk", into = "FilterConditionDisk")]
pub struct FilterCondition {
    pub field: FilterField,
    pub matcher: FilterMatch,
    pub value: String,
}

impl From<FilterConditionDisk> for FilterCondition {
    fn from(disk: FilterConditionDisk) -> Self {
        Self {
            field: from_wire_field(disk.field, disk.contacts),
            matcher: disk.matcher,
            value: disk.value,
        }
    }
}

impl From<FilterCondition> for FilterConditionDisk {
    fn from(cond: FilterCondition) -> Self {
        let (field, value, contacts) = to_wire_field(cond.field, cond.value);
        Self {
            field,
            matcher: cond.matcher,
            value,
            contacts,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FilterRuleDisk {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    name: String,
    account_email: String,
    field: FilterField,
    matcher: FilterMatch,
    value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contacts: Option<ContactCheck>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    more: Vec<FilterCondition>,
    #[serde(default, skip_serializing_if = "is_false")]
    any: bool,
    #[serde(default)]
    dest_path: String,
    #[serde(default)]
    tag: String,
    #[serde(default = "count_unread_default")]
    count_unread: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    forward_to: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    forward_since: i64,
    #[serde(default, skip_serializing_if = "is_false")]
    mark_read: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    delete: bool,
}

/// Incoming mail filter rule persisted in `filters.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "FilterRuleDisk", into = "FilterRuleDisk")]
pub struct FilterRule {
    pub name: String,
    pub account_email: String,
    pub field: FilterField,
    pub matcher: FilterMatch,
    pub value: String,
    pub more: Vec<FilterCondition>,
    pub any: bool,
    pub dest_path: String,
    pub tag: String,
    pub count_unread: bool,
    pub forward_to: Vec<String>,
    pub forward_since: i64,
    pub mark_read: bool,
    pub delete: bool,
}

impl From<FilterRuleDisk> for FilterRule {
    fn from(disk: FilterRuleDisk) -> Self {
        let delete = if disk.delete && !disk.dest_path.is_empty() {
            tracing::warn!(
                "filter rule for {} sets both dest_path and delete; ignoring delete",
                disk.account_email
            );
            false
        } else {
            disk.delete
        };
        Self {
            name: disk.name,
            account_email: disk.account_email,
            field: from_wire_field(disk.field, disk.contacts),
            matcher: disk.matcher,
            value: disk.value,
            more: disk.more,
            any: disk.any,
            dest_path: disk.dest_path,
            tag: disk.tag,
            count_unread: disk.count_unread,
            forward_to: disk.forward_to,
            forward_since: disk.forward_since,
            mark_read: disk.mark_read,
            delete,
        }
    }
}

impl From<FilterRule> for FilterRuleDisk {
    fn from(rule: FilterRule) -> Self {
        let (field, value, contacts) = to_wire_field(rule.field, rule.value);
        Self {
            name: rule.name,
            account_email: rule.account_email,
            field,
            matcher: rule.matcher,
            value,
            contacts,
            more: rule.more,
            any: rule.any,
            dest_path: rule.dest_path,
            tag: rule.tag,
            count_unread: rule.count_unread,
            forward_to: rule.forward_to,
            forward_since: rule.forward_since,
            mark_read: rule.mark_read,
            delete: rule.delete,
        }
    }
}

/// Top-level `filters.toml` document.
#[derive(Default, Serialize, Deserialize)]
pub struct FiltersFile {
    #[serde(default)]
    pub rules: Vec<FilterRule>,
}

/// Message attributes evaluated against a [`FilterRule`] or [`FilterCondition`].
#[derive(Clone, Copy, Debug, Default)]
pub struct FilterInput<'a> {
    pub from_addr: &'a str,
    pub from_name: &'a str,
    pub subject: &'a str,
    pub recipients: &'a str,
    pub reply_to: &'a str,
    pub body: &'a str,
    pub body_hits: &'a [String],
    pub contacts: Option<&'a HashSet<String>>,
}

fn recipient_haystacks(hay: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in hay.split(',') {
        let part = raw.trim();
        if part.is_empty() {
            continue;
        }
        if let (Some(lt), Some(gt)) = (part.rfind('<'), part.rfind('>')) {
            if lt < gt {
                let name = part[..lt].trim().trim_matches('"').trim();
                if !name.is_empty() {
                    out.push(name.to_owned());
                }
                let addr = part[lt + 1..gt].trim();
                out.push(addr.to_owned());
                continue;
            }
        }
        out.push(part.to_owned());
    }
    out
}

impl FilterCondition {
    /// Split comma-separated alternatives, trimming, lowercasing, and dropping blanks.
    pub fn alternatives(value: &str) -> Vec<String> {
        value
            .split(',')
            .map(|seg| seg.trim().to_lowercase())
            .filter(|seg| !seg.is_empty())
            .collect()
    }

    /// True when this condition matches `input`.
    pub fn matches(&self, input: &FilterInput<'_>) -> bool {
        match self.field {
            FilterField::FromInContacts | FilterField::FromNotInContacts => {
                let Some(contacts) = input.contacts else {
                    return false;
                };
                let known = contacts.contains(&input.from_addr.trim().to_lowercase());
                if self.field == FilterField::FromInContacts {
                    known
                } else {
                    !known
                }
            }
            FilterField::Body => {
                let alts = Self::alternatives(&self.value);
                if alts.is_empty() {
                    return false;
                }
                let body_lower = input.body.to_lowercase();
                alts.iter().any(|alt| {
                    input.body_hits.iter().any(|hit| hit == alt)
                        || body_lower.contains(alt.as_str())
                })
            }
            other => {
                let alts = Self::alternatives(&self.value);
                if alts.is_empty() {
                    return false;
                }
                let source = match other {
                    FilterField::FromAddress => input.from_addr,
                    FilterField::FromName => input.from_name,
                    FilterField::Subject => input.subject,
                    FilterField::Recipients => input.recipients,
                    FilterField::ReplyTo => {
                        if input.reply_to.trim().is_empty() {
                            input.from_addr
                        } else {
                            input.reply_to
                        }
                    }
                    _ => "",
                };
                let hay = source.to_lowercase();
                let candidates =
                    if other == FilterField::Recipients && self.matcher != FilterMatch::Contains {
                        recipient_haystacks(&hay)
                    } else {
                        vec![hay]
                    };
                alts.iter().any(|needle| {
                    candidates.iter().any(|cand| match self.matcher {
                        FilterMatch::Contains => cand.contains(needle.as_str()),
                        FilterMatch::Equals => cand == needle,
                        FilterMatch::StartsWith => cand.starts_with(needle.as_str()),
                        FilterMatch::EndsWith => cand.ends_with(needle.as_str()),
                    })
                })
            }
        }
    }
}

fn strip_reply_prefixes(subject: &str) -> String {
    let mut current = subject.trim();
    loop {
        let lower = current.to_ascii_lowercase();
        let prefix_len = if lower.starts_with("re:") || lower.starts_with("fw:") {
            Some(3)
        } else if lower.starts_with("fwd:") {
            Some(4)
        } else {
            None
        };
        if let Some(n) = prefix_len {
            current = current[n..].trim_start();
        } else {
            break;
        }
    }
    current.trim().to_owned()
}

impl FilterRule {
    /// Draft a new filter rule pre-populated from a message's sender and normalized subject.
    pub fn draft_from_message(account_email: &str, from_addr: &str, subject: &str) -> Self {
        let cleaned_subject = strip_reply_prefixes(subject);
        let mut more = Vec::new();
        if !cleaned_subject.is_empty() {
            more.push(FilterCondition {
                field: FilterField::Subject,
                matcher: FilterMatch::Contains,
                value: cleaned_subject,
            });
        }
        Self {
            name: String::new(),
            account_email: account_email.to_owned(),
            field: FilterField::FromAddress,
            matcher: FilterMatch::Equals,
            value: from_addr.trim().to_owned(),
            more,
            any: false,
            dest_path: String::new(),
            tag: String::new(),
            count_unread: true,
            forward_to: Vec::new(),
            forward_since: 0,
            mark_read: false,
            delete: false,
        }
    }

    /// All conditions on this rule (primary condition followed by `more`).
    pub fn conditions(&self) -> Vec<FilterCondition> {
        let mut out = Vec::with_capacity(1 + self.more.len());
        out.push(FilterCondition {
            field: self.field,
            matcher: self.matcher,
            value: self.value.clone(),
        });
        out.extend(self.more.iter().cloned());
        out
    }

    /// Replace all conditions on this rule; returns `false` without mutating if `conds` is empty.
    pub fn set_conditions(&mut self, conds: Vec<FilterCondition>) -> bool {
        let mut iter = conds.into_iter();
        let Some(first) = iter.next() else {
            return false;
        };
        self.field = first.field;
        self.matcher = first.matcher;
        self.value = first.value;
        self.more = iter.collect();
        true
    }

    /// Human-readable label for this rule (explicit name if non-blank, otherwise condition summary).
    pub fn label(&self) -> String {
        let trimmed = self.name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
        let sep = if self.any { " or " } else { " and " };
        self.conditions()
            .into_iter()
            .map(|c| format!("{:?} {:?} {}", c.field, c.matcher, c.value))
            .collect::<Vec<_>>()
            .join(sep)
    }

    /// True when this rule performs at least one action.
    pub fn has_action(&self) -> bool {
        !self.dest_path.is_empty()
            || !self.tag.is_empty()
            || !self.forward_to.is_empty()
            || self.mark_read
            || self.delete
    }

    /// True when any condition requires the user's address-book contacts set.
    pub fn needs_contacts(&self) -> bool {
        self.conditions().iter().any(|c| c.field.is_contact_check())
    }

    /// All lowercased body-search needles across `Body` conditions on this rule.
    pub fn body_needles(&self) -> Vec<String> {
        let mut out = Vec::new();
        for cond in self.conditions() {
            if cond.field == FilterField::Body {
                out.extend(FilterCondition::alternatives(&cond.value));
            }
        }
        out
    }

    /// True when `input` satisfies this rule (under `any` or `all` semantics).
    pub fn matches(&self, input: &FilterInput<'_>) -> bool {
        let conds = self.conditions();
        if self.any {
            conds.iter().any(|c| c.matches(input))
        } else {
            conds.iter().all(|c| c.matches(input))
        }
    }
}

/// Compute `forward_since` timestamp when editing a rule's forward recipients.
pub fn forward_start(prior: Option<(i64, &[String])>, to: &[String], now: i64) -> i64 {
    if to.is_empty() {
        return 0;
    }
    let normalize = |list: &[String]| {
        let mut v: Vec<String> = list.iter().map(|s| s.to_lowercase()).collect();
        v.sort();
        v
    };
    let next = normalize(to);
    if let Some((since, old)) = prior {
        if since > 0 && normalize(old) == next {
            return since;
        }
    }
    now
}

/// Parse and validate a comma-separated list of forward destination email addresses.
pub fn parse_forward_addresses(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for raw in text.split(',') {
        let part = raw.trim();
        if part.is_empty() {
            continue;
        }
        let valid = !part.chars().any(char::is_whitespace)
            && part.split_once('@').is_some_and(|(local, dom)| {
                !local.is_empty() && !dom.is_empty() && !dom.contains('@')
            });
        if !valid {
            return Err(part.to_owned());
        }
        let lower = part.to_lowercase();
        if !out.contains(&lower) {
            out.push(lower);
        }
    }
    Ok(out)
}

fn filters_path() -> Option<PathBuf> {
    config_file("filters.toml")
}

/// Load filter rules from `filters.toml`.
pub fn load_filters() -> Vec<FilterRule> {
    read_toml::<FiltersFile>(filters_path())
        .map(|f| f.rules)
        .unwrap_or_default()
}

/// Save filter rules to `filters.toml` with private permissions.
pub fn save_filters(rules: &[FilterRule]) {
    save_private_toml(
        filters_path(),
        &FiltersFile {
            rules: rules.to_vec(),
        },
        "filters",
        false,
    );
}

/// Collect sorted, deduplicated body needles for `email` from `rules`.
pub fn filter_body_needles_for(rules: &[FilterRule], email: &str) -> Vec<String> {
    let mut needles = Vec::new();
    for rule in rules {
        if rule.account_email.eq_ignore_ascii_case(email) {
            needles.extend(rule.body_needles());
        }
    }
    needles.sort();
    needles.dedup();
    needles
}

/// Load `filters.toml` and collect sorted, deduplicated body needles for `email`.
pub fn filter_body_needles(email: &str) -> Vec<String> {
    filter_body_needles_for(&load_filters(), email)
}
