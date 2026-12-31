// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Mailing-list unsubscribe route detection across RFC 2369 / RFC 8058 headers and message bodies.

use crate::header_value::unfold;
use crate::html::unescape;
use crate::mailto;

/// Structured reply-to-unsubscribe instruction extracted from a plain-text footer.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReplyRoute {
    pub to: String,
    pub subject: String,
}

/// Discovered unsubscribe mechanisms and list identity for a message.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Unsubscribe {
    #[serde(default)]
    pub one_click: Option<String>,
    #[serde(default)]
    pub mailto: Option<String>,
    #[serde(default)]
    pub reply: Option<ReplyRoute>,
    #[serde(default)]
    pub web: Option<String>,
    #[serde(default)]
    pub list_id: String,
    #[serde(default)]
    pub in_headers: bool,
}

impl Unsubscribe {
    /// True when Buzón can execute the unsubscribe directly without opening a browser page.
    pub fn direct(&self) -> bool {
        self.one_click.is_some() || self.mailto.is_some() || self.reply.is_some()
    }

    /// Stable deduplication key identifying the mailing list or sender.
    pub fn key(&self, from_addr: &str) -> String {
        if self.list_id.is_empty() {
            format!("from:{}", from_addr.trim().to_ascii_lowercase())
        } else {
            format!("list:{}", self.list_id)
        }
    }
}

const REPLY_OR_FWD_PREFIXES: &[&str] = &[
    "re:", "fw:", "fwd:", "aw:", "sv:", "vs:", "tr:", "rv:", "wg:", "antw:", "r:", "i:",
];

/// True when `subject` starts with a recognized localized reply or forward prefix.
pub fn is_reply_or_forward_subject(subject: &str) -> bool {
    let lower = subject.trim_start().to_ascii_lowercase();
    REPLY_OR_FWD_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

const SCORE_STRONG_TEXT: u8 = 4;
const SCORE_STRONG_URL: u8 = 3;
const SCORE_CONTEXT: u8 = 3;
const SCORE_MEDIUM: u8 = 2;
const SCORE_GENERIC_MEDIUM: u8 = 1;

const STRONG_WORDS: &[&str] = &[
    "unsubscribe",
    "unsubcribe",
    "unsuscribe",
    "unsubscribing",
    "optout",
    "signoff",
    "stopreceiving",
    "nolongerwishtoreceive",
    "nolongerwanttoreceive",
    "nolongerreceive",
    "removeme",
    "removeyourself",
    "removefromthislist",
    "removefromlist",
    "removefromourlist",
    "leavethislist",
    "leavelist",
    "leavethegroup",
    "cancelsubscription",
    "cancelyoursubscription",
    "cancelmysubscription",
    "endsubscription",
    "stopemails",
    "stoptheseemails",
    "stopthesemessages",
    "turnoffthesenotifications",
    "turnoffnotifications",
    "abmelden",
    "abbestellen",
    "austragen",
    "newsletterabmelden",
    "keineweiteren",
    "désabonner",
    "desabonner",
    "désinscrire",
    "desinscrire",
    "désinscription",
    "desinscription",
    "désabonnement",
    "desabonnement",
    "neplusrecevoir",
    "darsedebaja",
    "darmedebaja",
    "dardebaja",
    "bajadelalista",
    "cancelarsuscripción",
    "cancelarsuscripcion",
    "anularsuscripción",
    "anularsuscripcion",
    "desuscribir",
    "dejarderecibir",
    "cancelarsubscrição",
    "cancelarsubscricao",
    "cancelarinscrição",
    "cancelarinscricao",
    "descadastrar",
    "desinscrever",
    "sairdalista",
    "deixarderecebir",
    "disiscriviti",
    "disiscrizione",
    "annullaiscrizione",
    "cancellaiscrizione",
    "cancellati",
    "rimuovimi",
    "nonriceverepiù",
    "afmelden",
    "uitschrijven",
    "uitschrijving",
    "afmelding",
    "avregistrera",
    "avslutaprenumeration",
    "avprenumerera",
    "afmeld",
    "frameld",
    "opsigabonnement",
    "avmeld",
    "avsluttabonnement",
    "meldavabonnement",
    "peruutatilaus",
    "poistatilaus",
    "perutilaus",
    "lopetatilaus",
    "wypiszsię",
    "wypiszsie",
    "rezygnacja",
    "anulujsubskrypcję",
    "anulujsubskrypcje",
    "zrezygnuj",
    "odhlásit",
    "odhlasit",
    "odhlášení",
    "odhlaseni",
    "zrušitodběr",
    "zrusitodber",
    "odhlásiť",
    "leiratkozás",
    "leiratkozas",
    "leiratkozom",
    "dezabonare",
    "dezabonează",
    "dezaboneaza",
    "отписаться",
    "отписка",
    "отменитьподписку",
    "отказатьсяотрассылки",
    "відписатися",
    "відписка",
    "απεγγραφή",
    "κατάργησηεγγραφής",
    "διαγραφήαπότηλίστα",
    "aboneliktençık",
    "aboneliktencik",
    "abonelikiptal",
    "aboneliğiiptal",
    "listedençık",
    "配信停止",
    "購読解除",
    "登録解除",
    "配信解除",
    "購読をやめる",
    "受信拒否",
    "配信を停止",
    "取消订阅",
    "退订",
    "取消訂閱",
    "退訂",
    "구독취소",
    "수신거부",
    "구독해지",
    "إلغاءالاشتراك",
    "الغاءالاشتراك",
    "הסרהמרשימתהתפוצה",
    "להסרהמרשימת",
    "הסרמרשימת",
    "berhentiberlangganan",
    "berhentilangganan",
    "hủyđăngký",
    "huydangky",
    "ยกเลิกการสมัคร",
    "ยกเลิกรับข่าวสาร",
    "सदस्यतारद्द",
    "सदस्यतासमाप्त",
];

const MEDIUM_WORDS: &[&str] = &[
    "emailpreference",
    "communicationpreference",
    "notificationpreference",
    "subscriptionpreference",
    "managepreference",
    "manageyourpreference",
    "updatepreference",
    "updateyourpreference",
    "changeyourpreference",
    "preferencecenter",
    "preferencecentre",
    "managesubscription",
    "manageyoursubscription",
    "managenotification",
    "notificationsetting",
    "emailsetting",
    "subscriptionsetting",
    "manageemail",
    "managealert",
    "manageyouremail",
    "mailingpreference",
];

const GENERIC_TEXTS: &[&str] = &[
    "here",
    "clickhere",
    "click",
    "thislink",
    "link",
    "thispage",
    "page",
    "this",
    "tap",
    "taphere",
    "clic",
    "cliquezici",
    "ici",
    "hier",
    "klickhier",
    "klickensiehier",
    "aquí",
    "aqui",
    "hagaclicaquí",
    "cliqueaqui",
    "qui",
    "clicca",
    "cliccaqui",
    "klikhier",
    "kliktutaj",
    "tutaj",
    "здесь",
    "тут",
    "こちら",
    "这里",
    "這裡",
    "여기",
];

const STRONG_URL_WORDS: &[&str] = &[
    "unsubscribe",
    "unsub",
    "optout",
    "opt-out",
    "opt_out",
    "/oo/",
    "signoff",
    "sign-off",
    "desabonn",
    "desinscri",
    "abmeld",
    "abbestell",
    "afmeld",
    "uitschrijv",
    "darsedebaja",
    "darse-de-baja",
    "descadastr",
    "disiscri",
    "wypisz",
    "otpis",
    "remove-me",
    "removeme",
    "remove_me",
    "/remove",
    "leave-list",
    "/leave",
];

const MEDIUM_URL_WORDS: &[&str] = &[
    "preference",
    "subscription",
    "/manage",
    "email-settings",
    "emailsettings",
    "notification",
];

const SEND_WORDS: &[&str] = &[
    "send",
    "email",
    "e-mail",
    "mail",
    "write",
    "message",
    "envía",
    "envia",
    "envoyer",
    "envoyez",
    "senden",
    "schreib",
    "invia",
    "stuur",
    "skicka",
    "wyślij",
    "отправ",
    "напиш",
];

const REPLY_WORDS: &[&str] = &[
    "reply",
    "replying",
    "respond",
    "responding",
    "antworten",
    "antwort",
    "répondre",
    "répondez",
    "repondre",
    "responder",
    "responda",
    "rispondi",
    "rispondere",
    "antwoord",
    "svara",
    "odpowiedz",
    "ответ",
];

const REPLY_COMMANDS: &[&str] = &[
    "unsubscribe",
    "stop",
    "remove",
    "signoff",
    "leave",
    "quit",
    "end",
];

/// Parse raw RFC 5322 bytes and detect unsubscribe routes.
pub fn detect_raw(raw: &[u8]) -> Option<Unsubscribe> {
    let parsed = mail_parser::MessageParser::default().parse(raw)?;
    detect(&parsed)
}

/// Detect unsubscribe routes from a parsed message's headers and HTML/plain bodies.
pub fn detect(parsed: &mail_parser::Message<'_>) -> Option<Unsubscribe> {
    let list_id = extract_list_id(parsed);
    let mut found = detect_from_headers(parsed, &list_id);

    let reply_addr = parsed
        .reply_to()
        .and_then(|a| a.first())
        .and_then(|a| a.address())
        .or_else(|| {
            parsed
                .from()
                .and_then(|a| a.first())
                .and_then(|a| a.address())
        });

    let mut body = BodyFindings::default();
    for idx in 0..parsed.html_body_count() {
        if let Some(html) = parsed.body_html(idx) {
            scan_html(&html, &mut body);
        }
    }
    for idx in 0..parsed.text_body_count() {
        if let Some(text) = parsed.body_text(idx) {
            scan_text(&text, reply_addr, &mut body);
        }
    }

    let is_thread_reply = parsed
        .in_reply_to()
        .as_text_list()
        .is_some_and(|list| !list.is_empty())
        || is_reply_or_forward_subject(parsed.subject().unwrap_or_default());
    if is_thread_reply {
        body.reply = None;
    }

    if !body.is_empty() {
        let entry = found.get_or_insert_with(|| Unsubscribe {
            list_id,
            in_headers: false,
            ..Unsubscribe::default()
        });
        if entry.mailto.is_none() {
            entry.mailto = body.mailto;
        }
        if entry.reply.is_none() {
            entry.reply = body.reply;
        }
        if entry.web.is_none() {
            entry.web = body.web.map(|(url, _)| url);
        }
    }

    found
}

fn raw_header_value(raw_msg: &[u8], h: &mail_parser::Header<'_>) -> Option<String> {
    let slice = raw_msg.get(h.offset_start() as usize..h.offset_end() as usize)?;
    let decoded = String::from_utf8_lossy(slice);
    let unfolded = unfold(&decoded);
    (!unfolded.is_empty()).then_some(unfolded)
}

fn first_top_header(parsed: &mail_parser::Message<'_>, target: &str) -> Option<String> {
    let raw_msg = parsed.raw_message();
    for h in parsed.headers() {
        if h.name().eq_ignore_ascii_case(target) {
            if let Some(val) = raw_header_value(raw_msg, h) {
                return Some(val);
            }
        }
    }
    None
}

fn extract_list_id(parsed: &mail_parser::Message<'_>) -> String {
    let Some(val) = first_top_header(parsed, "List-Id") else {
        return String::new();
    };
    let inner = match (val.find('<'), val.rfind('>')) {
        (Some(s), Some(e)) if e > s => &val[s + 1..e],
        _ => val.as_str(),
    };
    inner.trim().to_ascii_lowercase()
}

fn collect_unsubscribe_headers(parsed: &mail_parser::Message<'_>) -> Vec<String> {
    let raw_msg = parsed.raw_message();
    let is_unsub_hdr = |name: &str| {
        let lower = name.to_ascii_lowercase();
        lower.contains("unsubscribe") && lower != "list-unsubscribe-post"
    };

    let mut top: Vec<String> = parsed
        .headers()
        .iter()
        .filter(|h| is_unsub_hdr(h.name()))
        .filter_map(|h| raw_header_value(raw_msg, h))
        .collect();
    if !top.is_empty() {
        return top;
    }

    for part in parsed.parts.iter().skip(1) {
        for h in part.headers() {
            if is_unsub_hdr(h.name()) {
                if let Some(val) = raw_header_value(raw_msg, h) {
                    top.push(val);
                }
            }
        }
    }
    top
}

fn is_email(token: &str) -> bool {
    if token.contains(['/', ':', '?', ' ', '<', '>', ',', '"']) {
        return false;
    }
    let Some((local, domain)) = token.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.ends_with('.')
        && !domain.starts_with('.')
}

fn normalize_handle_scheme(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("mailto:") || lower.starts_with("http://") || lower.starts_with("https://")
    {
        Some(raw.to_owned())
    } else if lower.starts_with("www.") {
        Some(format!("https://{raw}"))
    } else if is_email(raw) {
        Some(format!("mailto:{raw}"))
    } else {
        None
    }
}

fn extract_handles(header_val: &str) -> Vec<String> {
    let mut raw_tokens = Vec::new();
    if header_val.contains('<') {
        let mut rest = header_val;
        while let Some(open) = rest.find('<') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('>') else {
                break;
            };
            let cleaned: String = after[..close]
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if !cleaned.is_empty() {
                raw_tokens.push(cleaned);
            }
            rest = &after[close + 1..];
        }
    } else {
        for piece in header_val.split(|c: char| c == ',' || c.is_whitespace()) {
            let cleaned = piece.trim_matches(['"', '\'', '(', ')']);
            if !cleaned.is_empty() {
                raw_tokens.push(cleaned.to_owned());
            }
        }
    }

    raw_tokens
        .into_iter()
        .filter_map(|tok| normalize_handle_scheme(&tok))
        .collect()
}

fn detect_from_headers(parsed: &mail_parser::Message<'_>, list_id: &str) -> Option<Unsubscribe> {
    let headers = collect_unsubscribe_headers(parsed);
    let mut first_https: Option<String> = None;
    let mut first_web: Option<String> = None;
    let mut first_mailto: Option<String> = None;

    for hdr in headers {
        for handle in extract_handles(&hdr) {
            let lower = handle.to_ascii_lowercase();
            if lower.starts_with("mailto:") {
                if first_mailto.is_none() && mailto::parse(&handle, "").is_some() {
                    first_mailto = Some(handle);
                }
            } else if lower.starts_with("https://") {
                if first_https.is_none() {
                    first_https = Some(handle.clone());
                }
                if first_web.is_none() {
                    first_web = Some(handle);
                }
            } else if lower.starts_with("http://") && first_web.is_none() {
                first_web = Some(handle);
            }
        }
    }

    let post_one_click = first_top_header(parsed, "List-Unsubscribe-Post").is_some_and(|v| {
        let flat: String = v
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
            .collect::<String>()
            .to_ascii_lowercase();
        flat == "list-unsubscribe=one-click"
    });

    let one_click = if post_one_click { first_https } else { None };
    if one_click.is_none() && first_mailto.is_none() && first_web.is_none() {
        return None;
    }

    Some(Unsubscribe {
        one_click,
        mailto: first_mailto,
        reply: None,
        web: first_web,
        list_id: list_id.to_owned(),
        in_headers: true,
    })
}

#[derive(Default)]
struct BodyFindings {
    mailto: Option<String>,
    reply: Option<ReplyRoute>,
    web: Option<(String, u8)>,
}

impl BodyFindings {
    fn is_empty(&self) -> bool {
        self.mailto.is_none() && self.reply.is_none() && self.web.is_none()
    }

    fn offer_web(&mut self, url: String, score: u8) {
        if score == 0 {
            return;
        }
        if self.web.as_ref().is_none_or(|(_, best)| score > *best) {
            self.web = Some((url, score));
        }
    }
}

fn squash(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_alphanumeric() {
            for low in ch.to_lowercase() {
                out.push(low);
            }
        }
    }
    out
}

fn has_strong(squashed: &str) -> bool {
    STRONG_WORDS.iter().any(|w| squashed.contains(w))
}

fn has_medium(squashed: &str) -> bool {
    MEDIUM_WORDS.iter().any(|w| squashed.contains(w))
}

fn is_generic_text(squashed: &str) -> bool {
    GENERIC_TEXTS.contains(&squashed)
}

fn url_score(url: &str) -> u8 {
    let lower = url.to_ascii_lowercase();
    if STRONG_URL_WORDS.iter().any(|w| lower.contains(w)) {
        SCORE_STRONG_URL
    } else if MEDIUM_URL_WORDS.iter().any(|w| lower.contains(w)) {
        SCORE_MEDIUM
    } else {
        0
    }
}

fn floor_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn extract_tag_attr(tag: &str, target: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut pos = 0;

    while let Some(rel) = lower[pos..].find(target) {
        let start = pos + rel;
        let preceded_by_ws = start > 0 && bytes[start - 1].is_ascii_whitespace();
        let after = start + target.len();
        if !preceded_by_ws {
            pos = after;
            continue;
        }
        let mut cursor = after;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            pos = after;
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            return None;
        }
        let raw_val = if bytes[cursor] == b'"' || bytes[cursor] == b'\'' {
            let quote = bytes[cursor];
            cursor += 1;
            let val_start = cursor;
            while cursor < bytes.len() && bytes[cursor] != quote {
                cursor += 1;
            }
            &tag[val_start..cursor]
        } else {
            let val_start = cursor;
            while cursor < bytes.len()
                && !bytes[cursor].is_ascii_whitespace()
                && bytes[cursor] != b'>'
            {
                cursor += 1;
            }
            &tag[val_start..cursor]
        };
        return Some(unescape(raw_val).trim().to_owned());
    }
    None
}

fn strip_html_text(snippet: &str) -> String {
    let mut raw = String::with_capacity(snippet.len());
    let lower = snippet.to_ascii_lowercase();
    let mut pos = 0;

    while pos < snippet.len() {
        let Some(rel) = snippet[pos..].find('<') else {
            raw.push_str(&snippet[pos..]);
            break;
        };
        let start = pos + rel;
        raw.push_str(&snippet[pos..start]);

        let Some(gt_rel) = snippet[start..].find('>') else {
            break;
        };
        let tag_end = start + gt_rel + 1;
        let tag_slice = &snippet[start..tag_end];
        let tag_lower = &lower[start..tag_end];

        if tag_lower.starts_with("<style") || tag_lower.starts_with("<script") {
            if let Some(close_rel) = lower[tag_end..].find("</") {
                if let Some(close_gt) = lower[tag_end + close_rel..].find('>') {
                    pos = tag_end + close_rel + close_gt + 1;
                    raw.push(' ');
                    continue;
                }
            }
            break;
        }

        if tag_lower.starts_with("<img") {
            if let Some(alt) =
                extract_tag_attr(tag_slice, "alt").or_else(|| extract_tag_attr(tag_slice, "title"))
            {
                raw.push(' ');
                raw.push_str(&alt);
                raw.push(' ');
            }
        } else {
            raw.push(' ');
        }
        pos = tag_end;
    }

    let decoded = unescape(&raw);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn scan_html(html: &str, out: &mut BodyFindings) {
    let lower = html.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut pos = 0;

    while let Some(rel) = lower[pos..].find("<a") {
        let open_start = pos + rel;
        let after_a = open_start + 2;
        if after_a >= bytes.len()
            || !(bytes[after_a].is_ascii_whitespace() || bytes[after_a] == b'>')
        {
            pos = after_a;
            continue;
        }
        let Some(gt_rel) = lower[after_a..].find('>') else {
            break;
        };
        let tag_end = after_a + gt_rel + 1;
        let open_tag = &html[open_start..tag_end];

        let close_start = lower[tag_end..]
            .find("</a")
            .map(|r| tag_end + r)
            .unwrap_or_else(|| floor_boundary(html, (tag_end + 400).min(html.len())));
        let close_end = lower[close_start..]
            .find('>')
            .map(|r| close_start + r + 1)
            .unwrap_or(close_start);

        pos = close_end.max(tag_end);

        let Some(href) = extract_tag_attr(open_tag, "href") else {
            continue;
        };
        if href.is_empty() {
            continue;
        }

        let mut text_parts = vec![strip_html_text(&html[tag_end..close_start])];
        if let Some(t) = extract_tag_attr(open_tag, "title") {
            text_parts.push(t);
        }
        if let Some(aria) = extract_tag_attr(open_tag, "aria-label") {
            text_parts.push(aria);
        }
        let link_text = text_parts.join(" ");

        let before_start = ceil_boundary(html, open_start.saturating_sub(600));
        let before_text = strip_html_text(&html[before_start..open_start]);
        let before_tail: String = before_text
            .chars()
            .rev()
            .take(160)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();

        let after_limit = floor_boundary(html, (close_end + 600).min(html.len()));
        let after_end = lower[close_end..after_limit]
            .find("<a")
            .map(|r| close_end + r)
            .unwrap_or(after_limit);
        let after_text = strip_html_text(&html[close_end..after_end]);
        let after_head: String = after_text.chars().take(160).collect();

        let context = format!("{before_tail} {after_head}");
        let sq_text = squash(&link_text);
        let sq_ctx = squash(&context);

        let href_lower = href.to_ascii_lowercase();
        if href_lower.starts_with("mailto:") {
            let sq_combined = squash(&format!("{link_text} {href}"));
            if out.mailto.is_none()
                && (has_strong(&sq_combined) || has_strong(&sq_ctx))
                && mailto::parse(&href, "").is_some()
            {
                out.mailto = Some(href);
            }
            continue;
        }

        if href_lower.starts_with("http://") || href_lower.starts_with("https://") {
            let text_ctx_score = if has_strong(&sq_text) {
                SCORE_STRONG_TEXT
            } else if has_medium(&sq_text) {
                SCORE_MEDIUM
            } else if is_generic_text(&sq_text) && has_strong(&sq_ctx) {
                SCORE_CONTEXT
            } else if is_generic_text(&sq_text) && has_medium(&sq_ctx) {
                SCORE_GENERIC_MEDIUM
            } else {
                0
            };
            let score = text_ctx_score.max(url_score(&href));
            out.offer_web(href, score);
        }
    }
}

fn instruction_command(line: &str) -> Option<String> {
    let lower = line.to_lowercase();
    let mentions_send_or_reply = REPLY_WORDS.iter().any(|w| lower.contains(w))
        || SEND_WORDS.iter().any(|w| lower.contains(w));
    if !mentions_send_or_reply {
        return None;
    }

    for token in line.split(|c: char| !c.is_alphanumeric()) {
        if token.is_empty() {
            continue;
        }
        let tok_lower = token.to_lowercase();
        if REPLY_COMMANDS.contains(&tok_lower.as_str())
            && (matches!(tok_lower.as_str(), "unsubscribe" | "signoff")
                || token.chars().all(|c| !c.is_lowercase()))
        {
            return Some(tok_lower.to_ascii_uppercase());
        }
    }
    None
}

fn scan_text(text: &str, reply_addr: Option<&str>, out: &mut BodyFindings) {
    let lines: Vec<&str> = text.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        let sq = squash(line);
        let asked = instruction_command(line);
        let strong = has_strong(&sq) || asked.is_some();
        let medium = !strong && has_medium(&sq);
        if !strong && !medium {
            continue;
        }

        let start = idx.saturating_sub(1);
        let end = (idx + 3).min(lines.len());
        let window = lines[start..end].join(" ");
        let base_score = if strong {
            SCORE_STRONG_TEXT
        } else {
            SCORE_MEDIUM
        };

        for raw_tok in window.split(|c: char| {
            c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']')
        }) {
            let tok = raw_tok.trim_end_matches(['.', ',', ';', ':', '!', '?']);
            let lower = tok.to_ascii_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                out.offer_web(tok.to_owned(), base_score.max(url_score(tok)));
            } else if lower.starts_with("www.") {
                let full = format!("https://{tok}");
                out.offer_web(full.clone(), base_score.max(url_score(&full)));
            }
        }

        if strong {
            let win_lower = window.to_lowercase();
            let subject = asked
                .clone()
                .or_else(|| {
                    REPLY_COMMANDS
                        .iter()
                        .find(|cmd| win_lower.contains(**cmd))
                        .map(|cmd| cmd.to_ascii_uppercase())
                })
                .unwrap_or_else(|| "UNSUBSCRIBE".to_owned());

            if out.reply.is_none() && REPLY_WORDS.iter().any(|w| win_lower.contains(w)) {
                if let Some(addr) = reply_addr {
                    out.reply = Some(ReplyRoute {
                        to: addr.to_owned(),
                        subject: subject.clone(),
                    });
                }
            }

            if out.mailto.is_none() {
                for raw_tok in window.split(|c: char| {
                    c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']')
                }) {
                    let tok = raw_tok.trim_end_matches(['.', ',', ';', ':', '!', '?']);
                    let lower = tok.to_ascii_lowercase();
                    if lower.starts_with("mailto:") && mailto::parse(tok, "").is_some() {
                        out.mailto = Some(tok.to_owned());
                        break;
                    } else if is_email(tok) {
                        out.mailto = Some(format!("mailto:{tok}?subject={subject}"));
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_rfc8058_one_click_and_mailto_from_headers() {
        let raw = concat!(
            "From: news@example.org\r\n",
            "List-Id: Weekly News <weekly.example.org>\r\n",
            "List-Unsubscribe: <mailto:leave@example.org?subject=bye>, <https://example.org/unsub/1>\r\n",
            "List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n",
            "\r\nBody\r\n",
        );
        let u = detect_raw(raw.as_bytes()).expect("unsubscribe");
        assert!(u.in_headers);
        assert!(u.direct());
        assert_eq!(u.one_click.as_deref(), Some("https://example.org/unsub/1"));
        assert_eq!(
            u.mailto.as_deref(),
            Some("mailto:leave@example.org?subject=bye")
        );
        assert_eq!(u.list_id, "weekly.example.org");
        assert_eq!(u.key("news@example.org"), "list:weekly.example.org");
    }

    #[test]
    fn rejects_http_one_click_and_guards_reply_subjects() {
        let raw = concat!(
            "From: news@example.org\r\n",
            "Subject: Re: Newsletter\r\n",
            "List-Unsubscribe: <http://example.org/unsub>\r\n",
            "List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n",
            "\r\nReply STOP to unsubscribe.\r\n",
        );
        let u = detect_raw(raw.as_bytes()).expect("web route");
        assert_eq!(u.one_click, None);
        assert_eq!(u.web.as_deref(), Some("http://example.org/unsub"));
        assert_eq!(u.reply, None);
    }

    #[test]
    fn detects_html_generic_link_with_surrounding_unsubscribe_context() {
        let raw = concat!(
            "From: sender@example.org\r\n",
            "Content-Type: text/html; charset=utf-8\r\n\r\n",
            "<p>No longer wish to receive these emails? Click <a href=\"https://example.org/out\">here</a>.</p>",
        );
        let u = detect_raw(raw.as_bytes()).expect("body web");
        assert!(!u.in_headers);
        assert_eq!(u.web.as_deref(), Some("https://example.org/out"));
    }
}
