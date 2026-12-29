// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! A link as it is opened or copied when Buzón is asked to keep trackers out of it: known tracking
//! parameters are dropped, and redirectors that only record the click are skipped.

use crate::percent;

/// Query parameters that only tell the sender who clicked. Everything starting `utm_` counts too.
const TRACKING: &[&str] = &[
    "__hsfp",
    "__hssc",
    "__hstc",
    "_hsenc",
    "_hsmi",
    "_kx",
    "_openstat",
    "ck_subscriber_id",
    "dclid",
    "fbclid",
    "gbraid",
    "gclid",
    "gclsrc",
    "hsctatracking",
    "igshid",
    "li_fat_id",
    "mc_cid",
    "mc_eid",
    "mkt_tok",
    "ml_subscriber",
    "ml_subscriber_hash",
    "msclkid",
    "oly_anon_id",
    "oly_enc_id",
    "rb_clickid",
    "s_cid",
    "sc_cid",
    "ttclid",
    "twclid",
    "vero_conv",
    "vero_id",
    "wbraid",
    "wickedid",
    "yclid",
];

/// How many redirectors wrapped in one another are opened.
const MOST_REDIRECTS: usize = 4;

/// `uri` without surrounding white space, redirectors and tracking parameters. Only web addresses
/// lose more than the white space.
pub fn clean_link(uri: &str) -> String {
    let uri = uri.trim();
    let Some(mut link) = web_address(uri).map(str::to_string) else {
        return uri.to_string();
    };
    for _ in 0..MOST_REDIRECTS {
        match redirected_to(&link) {
            Some(destination) => link = destination,
            None => break,
        }
    }
    without_tracking(&link)
}

/// `text`, if it is an `http` or `https` address.
fn web_address(text: &str) -> Option<&str> {
    let (scheme, _) = text.split_once("://")?;
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")).then_some(text)
}

/// The parts of a web address, as written.
struct Parts<'a> {
    /// Scheme, authority and path.
    base: &'a str,
    /// What follows the `?`, if there is one.
    query: Option<&'a str>,
    /// The `#` and what follows it, or nothing.
    fragment: &'a str,
}

fn parts(link: &str) -> Parts<'_> {
    let (rest, fragment) = link.split_at(link.find('#').unwrap_or(link.len()));
    match rest.split_once('?') {
        Some((base, query)) => Parts {
            base,
            query: Some(query),
            fragment,
        },
        None => Parts {
            base: rest,
            query: None,
            fragment,
        },
    }
}

/// The name of the server a link goes to, in lower case, and the path asked of it.
fn host_and_path(base: &str) -> Option<(String, &str)> {
    let (_, rest) = base.split_once("://")?;
    // Browsers read `\` in a web address as `/`, so it ends the server's name too.
    let (authority, path) = rest.split_at(rest.find(['/', '\\']).unwrap_or(rest.len()));
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split_once(':').map_or(host, |(name, _port)| name);
    Some((host.trim_end_matches('.').to_ascii_lowercase(), path))
}

/// `google.com` and Google's national sites, such as `google.es` or `google.co.uk`.
fn is_google(host: &str) -> bool {
    let Some(domain) = host.strip_prefix("google.") else {
        return false;
    };
    let country = |code: &str| code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic());
    domain == "com"
        || country(domain)
        || domain
            .strip_prefix("com.")
            .or_else(|| domain.strip_prefix("co."))
            .is_some_and(country)
}

/// The parameter holding the destination, if the address is one of the redirectors known.
fn redirector_parameter(host: &str, path: &str) -> Option<&'static str> {
    let path = path.trim_end_matches('/').to_ascii_lowercase();
    let without_www = host.strip_prefix("www.").unwrap_or(host);
    match path.as_str() {
        "/url" if is_google(without_www) => Some("q"),
        "/redirect" if matches!(without_www, "youtube.com" | "m.youtube.com") => Some("q"),
        "/l.php"
            if matches!(
                host,
                "l.facebook.com" | "lm.facebook.com" | "l.messenger.com"
            ) =>
        {
            Some("u")
        }
        _ => None,
    }
}

/// Where a redirector's link sends the reader, when that is a web address.
fn redirected_to(link: &str) -> Option<String> {
    let parts = parts(link);
    let (host, path) = host_and_path(parts.base)?;
    let wanted = redirector_parameter(&host, path)?;
    let value = parts
        .query?
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))?
        .1;
    let destination = percent::decode(value, false);
    let destination = web_address(destination.trim())?;
    // A space or a control character means this is not the address it claims to be.
    (!destination.contains(|c: char| c.is_whitespace() || c.is_control()))
        .then(|| destination.to_string())
}

fn is_tracking(pair: &str) -> bool {
    let name = pair.split('=').next().unwrap_or(pair).to_ascii_lowercase();
    name.starts_with("utm_") || TRACKING.contains(&name.as_str())
}

fn without_tracking(link: &str) -> String {
    let parts = parts(link);
    let Some(query) = parts.query else {
        return link.to_string();
    };
    if !query.split('&').any(is_tracking) {
        return link.to_string();
    }
    let kept: Vec<&str> = query.split('&').filter(|pair| !is_tracking(pair)).collect();
    if kept.iter().all(|pair| pair.is_empty()) {
        return format!("{}{}", parts.base, parts.fragment);
    }
    format!("{}?{}{}", parts.base, kept.join("&"), parts.fragment)
}

#[cfg(test)]
mod tests {
    use super::clean_link;

    fn redirect(destination: &str) -> String {
        format!(
            "https://www.google.com/url?sa=t&q={}&ved=1",
            crate::percent::encode(destination)
        )
    }

    #[test]
    fn tracking_parameters_are_dropped() {
        assert_eq!(
            clean_link("https://shop.example/p?id=7&UTM_Source=a&fbclid=b#top"),
            "https://shop.example/p?id=7#top"
        );
        assert_eq!(
            clean_link("https://shop.example/?gclid=1"),
            "https://shop.example/"
        );
        assert_eq!(
            clean_link("https://shop.example/?utmost=1#utm_a=2"),
            "https://shop.example/?utmost=1#utm_a=2"
        );
    }

    #[test]
    fn what_is_not_a_web_address_is_left_alone() {
        for uri in ["mailto:a@b.example?utm_a=1", "a.example/?gclid=1"] {
            assert_eq!(clean_link(uri), uri);
        }
        assert_eq!(clean_link(" cid:x\n"), "cid:x");
    }

    #[test]
    fn redirectors_are_skipped() {
        let to = "https://t.example/x?a=1&utm_b=2";
        assert_eq!(clean_link(&redirect(to)), "https://t.example/x?a=1");
        assert_eq!(
            clean_link("https://l.facebook.com/l.php?u=https%3A%2F%2Ft.example&h=x"),
            "https://t.example"
        );
        assert_eq!(
            clean_link("https://youtube.com/redirect/?q=http://t.example"),
            "http://t.example"
        );
        let mut nested = "https://t.example".to_string();
        for _ in 0..4 {
            nested = redirect(&nested);
        }
        assert_eq!(clean_link(&nested), "https://t.example");
    }

    #[test]
    fn a_link_only_looking_like_a_redirector_is_kept() {
        for uri in [
            "https://google.evil.example/url?q=https://t.example",
            "https://evilgoogle.com/url?q=https://t.example",
            "https://evil.example\\@google.com/url?q=https://t.example",
            "https://evil.example?@google.com/url?q=https://t.example",
            "https://google.com/url?q=javascript%3Aalert(1)",
            "https://google.com/url?q=https%3A%2F%2Ft.example%0Ax",
        ] {
            assert_eq!(clean_link(uri), uri);
        }
    }
}
