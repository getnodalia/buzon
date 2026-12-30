// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! iCalendar (`text/calendar` / `.ics`) invitation parsing, VTIMEZONE fallback, and iTIP REPLY generation.

use chrono::{Datelike, NaiveDate, TimeZone, Utc};

pub use crate::content_line::fold;
use crate::content_line::{unfold, Line};
use crate::text_value::escape as escape_text;

const MAX_ICS_BYTES: usize = 256 * 1024;

/// Organizer or attendee extracted from a calendar `VEVENT`.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InvitePerson {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub rsvp: bool,
    #[serde(default)]
    pub resource: bool,
}

impl InvitePerson {
    /// Display name when non-blank, otherwise email address.
    pub fn label(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.email
        } else {
            &self.name
        }
    }
}

/// Parsed calendar invitation stored alongside sender verification cache records.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Invite {
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub uid: String,
    #[serde(default)]
    pub sequence: i64,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub start: i64,
    #[serde(default)]
    pub end: i64,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub recurrence_id: String,
    #[serde(default)]
    pub repeats: String,
    #[serde(default)]
    pub organizer: Option<InvitePerson>,
    #[serde(default)]
    pub attendees: Vec<InvitePerson>,
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub ics: String,
}

impl Invite {
    /// Unique event key distinguishing recurrence overrides (`uid#recurrence_id`).
    pub fn key(&self) -> String {
        if self.recurrence_id.is_empty() {
            self.uid.clone()
        } else {
            format!("{}#{}", self.uid, self.recurrence_id)
        }
    }

    /// True when the invite requests an RSVP answer from the user.
    pub fn asks_for_an_answer(&self) -> bool {
        !self.cancelled
            && matches!(self.method.as_str(), "REQUEST" | "COUNTER")
            && !self.uid.is_empty()
            && self
                .organizer
                .as_ref()
                .is_some_and(|org| org.email.contains('@'))
    }

    /// Locate the attendee entry matching any of the user's `addresses` (case-insensitive).
    pub fn me(&self, addresses: &[String]) -> Option<&InvitePerson> {
        self.attendees.iter().find(|att| {
            addresses
                .iter()
                .any(|addr| att.email.eq_ignore_ascii_case(addr))
        })
    }

    /// Non-resource attendees excluding the organizer.
    pub fn guests(&self) -> impl Iterator<Item = &InvitePerson> {
        let org_email = self.organizer.as_ref().map(|o| o.email.as_str());
        self.attendees.iter().filter(move |att| {
            !att.resource && !org_email.is_some_and(|org| att.email.eq_ignore_ascii_case(org))
        })
    }
}

/// Detect and parse the first `text/calendar` or `.ics` part from raw RFC 5322 bytes.
pub fn detect_raw(
    raw: &[u8],
    resolve_tz: impl Fn(Option<&str>, i32, i32, i32, i32, i32, i32) -> Option<i64>,
) -> Option<Invite> {
    let parsed = mail_parser::MessageParser::default().parse(raw)?;
    detect(&parsed, resolve_tz)
}

/// Detect and parse the first `text/calendar` or `.ics` MIME part in `parsed`.
pub fn detect(
    parsed: &mail_parser::Message<'_>,
    resolve_tz: impl Fn(Option<&str>, i32, i32, i32, i32, i32, i32) -> Option<i64>,
) -> Option<Invite> {
    use mail_parser::MimeHeaders;

    for part in &parsed.parts {
        if part.contents().len() > MAX_ICS_BYTES {
            continue;
        }
        let ct = part.content_type();
        let is_calendar_ct = ct.is_some_and(|c| {
            c.ctype().eq_ignore_ascii_case("text")
                && c.subtype()
                    .is_some_and(|s| s.eq_ignore_ascii_case("calendar"))
        });
        let is_ics_name = part.attachment_name().is_some_and(|name| {
            name.len() >= 4 && name[name.len() - 4..].eq_ignore_ascii_case(".ics")
        });
        if !is_calendar_ct && !is_ics_name {
            continue;
        }

        let text = part
            .text_contents()
            .map(str::to_owned)
            .unwrap_or_else(|| String::from_utf8_lossy(part.contents()).into_owned());
        if let Some(mut invite) = parse(&text, &resolve_tz) {
            if invite.method.is_empty() {
                let fallback = ct
                    .and_then(|c| c.attribute("method"))
                    .unwrap_or("PUBLISH")
                    .trim()
                    .to_ascii_uppercase();
                invite.method = fallback;
            }
            return Some(invite);
        }
    }
    None
}

#[derive(Debug, Clone, Default)]
struct Stamp {
    y: i32,
    mo: u32,
    d: u32,
    h: u32,
    mi: u32,
    s: u32,
    utc: bool,
    date_only: bool,
    tzid: String,
}

impl Stamp {
    fn parse_raw(raw: &str) -> Option<Self> {
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() < 8 {
            return None;
        }
        let y = digits[0..4].parse::<i32>().ok()?;
        let mo = digits[4..6].parse::<u32>().ok()?;
        let d = digits[6..8].parse::<u32>().ok()?;
        let (h, mi, s) = if digits.len() >= 14 {
            (
                digits[8..10].parse::<u32>().ok()?,
                digits[10..12].parse::<u32>().ok()?,
                digits[12..14].parse::<u32>().ok()?,
            )
        } else {
            (0, 0, 0)
        };
        let trimmed = raw.trim();
        let utc = trimmed.ends_with('Z') || trimmed.ends_with('z');
        let date_only = digits.len() == 8;
        Some(Self {
            y,
            mo,
            d,
            h,
            mi,
            s,
            utc,
            date_only,
            tzid: String::new(),
        })
    }

    fn from_line(line: &Line) -> Option<Self> {
        let mut stamp = Self::parse_raw(&line.raw)?;
        if line
            .param("VALUE")
            .is_some_and(|v| v.eq_ignore_ascii_case("DATE"))
        {
            stamp.date_only = true;
        }
        if let Some(tz) = line.param("TZID") {
            stamp.tzid = tz.trim().to_owned();
        }
        Some(stamp)
    }

    fn naive_utc_seconds(&self) -> Option<i64> {
        let date = NaiveDate::from_ymd_opt(self.y, self.mo, self.d)?;
        let dt = date.and_hms_opt(self.h, self.mi, self.s)?;
        Some(Utc.from_utc_datetime(&dt).timestamp())
    }

    fn resolve(
        &self,
        zones: &[TimeZoneSpec],
        resolve_tz: &impl Fn(Option<&str>, i32, i32, i32, i32, i32, i32) -> Option<i64>,
    ) -> Option<i64> {
        if self.utc {
            return self.naive_utc_seconds();
        }
        if self.tzid.is_empty() {
            return resolve_tz(
                None,
                self.y,
                self.mo as i32,
                self.d as i32,
                self.h as i32,
                self.mi as i32,
                self.s as i32,
            );
        }
        if let Some(ts) = resolve_tz(
            Some(&self.tzid),
            self.y,
            self.mo as i32,
            self.d as i32,
            self.h as i32,
            self.mi as i32,
            self.s as i32,
        ) {
            return Some(ts);
        }
        let spec = zones
            .iter()
            .find(|z| z.id.eq_ignore_ascii_case(&self.tzid))?;
        let offset_secs = spec.offset_at(self)?;
        Some(self.naive_utc_seconds()? - i64::from(offset_secs))
    }
}

#[derive(Debug, Clone, Default)]
struct Observance {
    offset_to: i32,
    month: u32,
    day: u32,
    weekday: u32,
    ordinal: i32,
    at_secs: u32,
}

impl Observance {
    fn day_in(&self, year: i32) -> Option<u32> {
        if self.day > 0 {
            return Some(self.day);
        }
        if self.weekday == 0 || !(1..=12).contains(&self.month) {
            return None;
        }
        let last = days_in_month(year, self.month)?;
        if self.ordinal < 0 {
            let target = self.ordinal.unsigned_abs();
            let mut count = 0u32;
            for d in (1..=last).rev() {
                let date = NaiveDate::from_ymd_opt(year, self.month, d)?;
                if date.weekday().number_from_monday() == self.weekday {
                    count += 1;
                    if count == target {
                        return Some(d);
                    }
                }
            }
            None
        } else {
            let target = (self.ordinal.max(1)) as u32;
            let mut count = 0u32;
            for d in 1..=last {
                let date = NaiveDate::from_ymd_opt(year, self.month, d)?;
                if date.weekday().number_from_monday() == self.weekday {
                    count += 1;
                    if count == target {
                        return Some(d);
                    }
                }
            }
            None
        }
    }
}

#[derive(Debug, Clone, Default)]
struct TimeZoneSpec {
    id: String,
    observances: Vec<Observance>,
}

impl TimeZoneSpec {
    fn offset_at(&self, when: &Stamp) -> Option<i32> {
        if self.observances.is_empty() {
            return None;
        }
        if self.observances.len() == 1 {
            return Some(self.observances[0].offset_to);
        }
        let reading = stamp_key(when.mo, when.d, when.h * 3600 + when.mi * 60 + when.s);
        let mut changes: Vec<(u64, i32)> = self
            .observances
            .iter()
            .filter_map(|obs| {
                let d = obs.day_in(when.y)?;
                Some((stamp_key(obs.month, d, obs.at_secs), obs.offset_to))
            })
            .collect();
        if changes.is_empty() {
            return Some(self.observances[0].offset_to);
        }
        changes.sort_by_key(|(k, _)| *k);
        if let Some((_, off)) = changes.iter().rev().find(|(k, _)| *k <= reading) {
            Some(*off)
        } else {
            changes.last().map(|(_, off)| *off)
        }
    }
}

fn stamp_key(mo: u32, d: u32, secs: u32) -> u64 {
    u64::from(mo) * 100_000_000 + u64::from(d) * 100_000 + u64::from(secs)
}

fn days_in_month(year: i32, month: u32) -> Option<u32> {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let next = NaiveDate::from_ymd_opt(ny, nm, 1)?;
    Some(next.pred_opt()?.day())
}

fn parse_tz_offset(raw: &str) -> Option<i32> {
    let trimmed = raw.trim();
    let (sign, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (-1i32, r)
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (1i32, r)
    } else {
        (1i32, trimmed)
    };
    let digits: String = rest.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 4 {
        return None;
    }
    let hh = digits[0..2].parse::<i32>().ok()?;
    let mm = digits[2..4].parse::<i32>().ok()?;
    let ss = if digits.len() >= 6 {
        digits[4..6].parse::<i32>().ok()?
    } else {
        0
    };
    Some(sign * (hh * 3600 + mm * 60 + ss))
}

fn parse_weekday(code: &str) -> Option<u32> {
    match code {
        "MO" => Some(1),
        "TU" => Some(2),
        "WE" => Some(3),
        "TH" => Some(4),
        "FR" => Some(5),
        "SA" => Some(6),
        "SU" => Some(7),
        _ => None,
    }
}

fn apply_rrule_to_observance(rrule: &str, obs: &mut Observance) {
    for part in rrule.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_uppercase();
        let val = v.trim().to_ascii_uppercase();
        match key.as_str() {
            "BYMONTH" => {
                if let Ok(m) = val.parse::<u32>() {
                    obs.month = m;
                }
            }
            "BYMONTHDAY" => {
                if let Ok(d) = val.parse::<u32>() {
                    obs.day = d;
                }
            }
            "BYDAY" => {
                let first = val.split(',').next().unwrap_or("");
                if first.len() >= 2 {
                    let (ord_str, wd_str) = first.split_at(first.len() - 2);
                    if let Some(wd) = parse_weekday(wd_str) {
                        obs.weekday = wd;
                        obs.ordinal = ord_str.parse::<i32>().unwrap_or(1);
                        obs.day = 0;
                    }
                }
            }
            _ => {}
        }
    }
}

fn parse_duration_seconds(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    let (sign, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (-1i64, r)
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (1i64, r)
    } else {
        (1i64, trimmed)
    };
    let rest = rest.strip_prefix('P').or_else(|| rest.strip_prefix('p'))?;
    let mut total = 0i64;
    let mut digits = String::new();
    for ch in rest.chars() {
        if ch.eq_ignore_ascii_case(&'T') {
            continue;
        }
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        let n = digits.parse::<i64>().ok()?;
        digits.clear();
        let mult = match ch.to_ascii_uppercase() {
            'W' => 604_800,
            'D' => 86_400,
            'H' => 3_600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        total = total.checked_add(n.checked_mul(mult)?)?;
    }
    if !digits.is_empty() {
        return None;
    }
    Some(sign * total)
}

fn parse_person(line: &Line) -> Option<InvitePerson> {
    let raw = line.raw.trim();
    let email_str = if raw.len() >= 7 && raw[..7].eq_ignore_ascii_case("mailto:") {
        raw[7..].trim()
    } else {
        raw
    };
    let raw_name = line.param("CN").unwrap_or_default().trim();
    if email_str.is_empty() && raw_name.is_empty() {
        return None;
    }
    let name = if raw_name.eq_ignore_ascii_case(email_str) {
        String::new()
    } else {
        raw_name.to_owned()
    };
    let status = line
        .param("PARTSTAT")
        .unwrap_or("NEEDS-ACTION")
        .trim()
        .to_ascii_uppercase();
    let rsvp = line
        .param("RSVP")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("TRUE"));
    let resource = line.param("CUTYPE").is_some_and(|v| {
        let t = v.trim();
        t.eq_ignore_ascii_case("RESOURCE") || t.eq_ignore_ascii_case("ROOM")
    });

    Some(InvitePerson {
        name,
        email: email_str.to_owned(),
        status,
        rsvp,
        resource,
    })
}

#[derive(Default)]
struct EventProps {
    uid: String,
    sequence: i64,
    summary: String,
    location: String,
    status: String,
    recurrence_id: String,
    repeats: String,
    dtstart: Option<Stamp>,
    dtend: Option<Stamp>,
    duration: Option<i64>,
    organizer: Option<InvitePerson>,
    attendees: Vec<InvitePerson>,
}

/// Parse a standalone iCalendar document into an [`Invite`] using `resolve_tz` for local/named zones.
pub fn parse(
    ics: &str,
    resolve_tz: &impl Fn(Option<&str>, i32, i32, i32, i32, i32, i32) -> Option<i64>,
) -> Option<Invite> {
    let lines = unfold(ics);
    let mut stack: Vec<String> = Vec::new();
    let mut method = String::new();
    let mut zones: Vec<TimeZoneSpec> = Vec::new();
    let mut active_zone: Option<TimeZoneSpec> = None;
    let mut active_obs: Option<Observance> = None;
    let mut active_event: Option<EventProps> = None;
    let mut captured_event: Option<EventProps> = None;

    for line in lines {
        let prop = line.name.as_str();

        if prop == "BEGIN" {
            let comp = line.value.trim().to_ascii_uppercase();
            if comp == "VEVENT"
                && captured_event.is_none()
                && active_event.is_none()
                && !stack.iter().any(|s| s == "VTIMEZONE")
            {
                active_event = Some(EventProps::default());
            } else if comp == "VTIMEZONE" {
                active_zone = Some(TimeZoneSpec::default());
            } else if matches!(comp.as_str(), "STANDARD" | "DAYLIGHT") && active_zone.is_some() {
                active_obs = Some(Observance::default());
            }
            stack.push(comp);
            continue;
        }

        if prop == "END" {
            let comp = line.value.trim().to_ascii_uppercase();
            if comp == "VEVENT" {
                if let Some(ev) = active_event.take() {
                    captured_event = Some(ev);
                }
            } else if comp == "VTIMEZONE" {
                if let Some(z) = active_zone.take() {
                    zones.push(z);
                }
            } else if matches!(comp.as_str(), "STANDARD" | "DAYLIGHT") {
                if let (Some(obs), Some(z)) = (active_obs.take(), active_zone.as_mut()) {
                    z.observances.push(obs);
                }
            }
            stack.pop();
            continue;
        }

        let top = stack.last().map(String::as_str).unwrap_or("");
        if top == "VALARM" {
            continue;
        }
        if prop == "METHOD" && top == "VCALENDAR" {
            method = line.value.trim().to_ascii_uppercase();
            continue;
        }

        if let Some(obs) = active_obs.as_mut() {
            match prop {
                "TZOFFSETTO" => {
                    if let Some(off) = parse_tz_offset(&line.raw) {
                        obs.offset_to = off;
                    }
                }
                "DTSTART" => {
                    if let Some(st) = Stamp::parse_raw(&line.raw) {
                        obs.month = st.mo;
                        obs.day = st.d;
                        obs.at_secs = st.h * 3600 + st.mi * 60 + st.s;
                    }
                }
                "RRULE" => apply_rrule_to_observance(&line.raw, obs),
                _ => {}
            }
            continue;
        }

        if let Some(z) = active_zone.as_mut() {
            if prop == "TZID" {
                z.id = line.value.trim().to_owned();
            }
            continue;
        }

        if let Some(ev) = active_event.as_mut() {
            match prop {
                "UID" => ev.uid = line.value,
                "SEQUENCE" => ev.sequence = line.value.trim().parse().unwrap_or_default(),
                "SUMMARY" => ev.summary = line.value.trim().to_owned(),
                "LOCATION" => ev.location = line.value.trim().to_owned(),
                "STATUS" => ev.status = line.value.trim().to_owned(),
                "RECURRENCE-ID" => ev.recurrence_id = line.raw.trim().to_owned(),
                "RRULE" => ev.repeats = line.raw.trim().to_ascii_uppercase(),
                "DTSTART" => ev.dtstart = Stamp::from_line(&line),
                "DTEND" => ev.dtend = Stamp::from_line(&line),
                "DURATION" => ev.duration = parse_duration_seconds(line.raw.trim()),
                "ORGANIZER" => ev.organizer = parse_person(&line),
                "ATTENDEE" => {
                    if let Some(p) = parse_person(&line) {
                        ev.attendees.push(p);
                    }
                }
                _ => {}
            }
        }
    }

    let ev = captured_event?;
    let all_day = ev.dtstart.as_ref().is_some_and(|s| s.date_only);
    let start_opt = ev
        .dtstart
        .as_ref()
        .and_then(|s| s.resolve(&zones, resolve_tz));
    let end_opt = ev
        .dtend
        .as_ref()
        .and_then(|s| s.resolve(&zones, resolve_tz))
        .or_else(|| Some(start_opt? + ev.duration?))
        .or(start_opt);

    Some(Invite {
        method,
        uid: ev.uid,
        sequence: ev.sequence,
        summary: ev.summary,
        location: ev.location,
        start: start_opt.unwrap_or(0),
        end: end_opt.unwrap_or(0),
        all_day,
        recurrence_id: ev.recurrence_id,
        repeats: ev.repeats,
        organizer: ev.organizer,
        attendees: ev.attendees,
        cancelled: ev.status.eq_ignore_ascii_case("CANCELLED"),
        ics: ics.to_owned(),
    })
}

fn format_cn_param(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let clean: String = trimmed.chars().filter(|&c| c != '"' && c != '\\').collect();
    format!(";CN=\"{clean}\"")
}

/// Build an RFC 5546 iTIP `METHOD:REPLY` iCalendar document for `invite` at Unix timestamp `now`.
pub fn reply_ics(invite: &Invite, name: &str, email: &str, status: &str, now: i64) -> String {
    let dtstamp = chrono::DateTime::from_timestamp(now, 0)
        .unwrap_or(chrono::DateTime::UNIX_EPOCH)
        .format("%Y%m%dT%H%M%SZ")
        .to_string();

    let mut lines = vec![
        "BEGIN:VCALENDAR".to_owned(),
        "PRODID:-//Nodalia//Buzon//EN".to_owned(),
        "VERSION:2.0".to_owned(),
        "METHOD:REPLY".to_owned(),
        "BEGIN:VEVENT".to_owned(),
        format!("UID:{}", escape_text(&invite.uid)),
        format!("SEQUENCE:{}", invite.sequence),
        format!("DTSTAMP:{dtstamp}"),
    ];

    if !invite.recurrence_id.is_empty() {
        lines.push(format!("RECURRENCE-ID:{}", invite.recurrence_id));
    }
    if !invite.summary.is_empty() {
        lines.push(format!("SUMMARY:{}", escape_text(&invite.summary)));
    }
    if let Some(org) = &invite.organizer {
        lines.push(format!(
            "ORGANIZER{}:mailto:{}",
            format_cn_param(&org.name),
            org.email
        ));
    }
    lines.push(format!(
        "ATTENDEE{};PARTSTAT={status}:mailto:{email}",
        format_cn_param(name)
    ));
    lines.push("END:VEVENT".to_owned());
    lines.push("END:VCALENDAR".to_owned());

    let mut out = String::new();
    for line in lines {
        out.push_str(&fold(&line));
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc_only(tz: Option<&str>, y: i32, mo: i32, d: i32, h: i32, mi: i32, s: i32) -> Option<i64> {
        if tz.is_some() {
            return None;
        }
        let date = NaiveDate::from_ymd_opt(y, mo as u32, d as u32)?;
        let dt = date.and_hms_opt(h as u32, mi as u32, s as u32)?;
        Some(Utc.from_utc_datetime(&dt).timestamp())
    }

    #[test]
    fn parses_vtimezone_dst_event_skips_valarm_and_builds_reply() {
        let ics = concat!(
            "BEGIN:VCALENDAR\r\n",
            "VERSION:2.0\r\n",
            "METHOD:REQUEST\r\n",
            "BEGIN:VTIMEZONE\r\n",
            "TZID:Custom/Zone\r\n",
            "BEGIN:STANDARD\r\n",
            "DTSTART:19701025T030000\r\n",
            "RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\n",
            "TZOFFSETTO:+0100\r\n",
            "END:STANDARD\r\n",
            "BEGIN:DAYLIGHT\r\n",
            "DTSTART:19700329T020000\r\n",
            "RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\n",
            "TZOFFSETTO:+0200\r\n",
            "END:DAYLIGHT\r\n",
            "END:VTIMEZONE\r\n",
            "BEGIN:VEVENT\r\n",
            "UID:evt-1@example.org\r\n",
            "SEQUENCE:2\r\n",
            "SUMMARY:Design Review\r\n",
            "DTSTART;TZID=Custom/Zone:20260715T120000\r\n",
            "DURATION:PT1H30M\r\n",
            "ORGANIZER;CN=Ada:mailto:ada@example.org\r\n",
            "ATTENDEE;CN=Bob;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:bob@example.org\r\n",
            "ATTENDEE;CUTYPE=ROOM;CN=Room 1:mailto:room1@example.org\r\n",
            "BEGIN:VALARM\r\n",
            "TRIGGER:-PT15M\r\n",
            "SUMMARY:Alarm Noise\r\n",
            "END:VALARM\r\n",
            "END:VEVENT\r\n",
            "END:VCALENDAR\r\n",
        );

        let inv = parse(ics, &utc_only).expect("invite");
        assert_eq!(inv.method, "REQUEST");
        assert_eq!(inv.summary, "Design Review");
        assert!(inv.asks_for_an_answer());
        assert_eq!(inv.end - inv.start, 5400);
        // 12:00 at +02:00 -> 10:00 UTC
        let expected_start = NaiveDate::from_ymd_opt(2026, 7, 15)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        assert_eq!(
            inv.start,
            Utc.from_utc_datetime(&expected_start).timestamp()
        );
        assert_eq!(inv.guests().count(), 1);

        let reply = reply_ics(
            &inv,
            "Bob \"B\"",
            "bob@example.org",
            "ACCEPTED",
            1_700_000_000,
        );
        assert!(reply.contains("METHOD:REPLY\r\n"));
        assert!(reply.contains("UID:evt-1@example.org\r\n"));
        assert!(reply.contains("ORGANIZER;CN=\"Ada\":mailto:ada@example.org\r\n"));
        assert!(
            reply.contains("ATTENDEE;CN=\"Bob B\";PARTSTAT=ACCEPTED:mailto:bob@example.org\r\n")
        );
    }
}
