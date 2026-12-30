// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Portable settings export/import bundle (`SettingsBundle`) and OAuth secret preservation.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::accounts::{self, AccountConfig};
use crate::filters::{load_filters, save_filters, FilterRule};
use crate::privacy::{load_privacy, privacy_path, PrivacyFile};
use crate::state::{state_path, StateFile};
use crate::tags::{load_tags, save_tags, Tag};
use crate::window::{sidebar_path, window_path, SidebarFile, WindowFile};
use crate::{read_toml, write_private};

fn none_vec<T>() -> Option<Vec<T>> {
    None
}

/// Portable settings bundle format (version 1).
#[derive(Serialize, Deserialize)]
pub struct SettingsBundle<C = toml::Value> {
    pub version: u32,
    pub privacy: PrivacyFile,
    #[serde(default)]
    pub accounts: Vec<AccountConfig>,
    #[serde(default)]
    pub filters: Vec<FilterRule>,
    #[serde(default)]
    pub tags: Vec<Tag>,
    #[serde(default)]
    pub sidebar: Option<SidebarFile>,
    #[serde(default)]
    pub window: Option<WindowFile>,
    #[serde(default)]
    pub state: Option<StateFile>,
    #[serde(default = "none_vec", skip_serializing_if = "Option::is_none")]
    pub cloud: Option<Vec<C>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spell_words: Option<BTreeMap<String, Vec<String>>>,
}

/// Clear OAuth `client_secret` fields before exporting accounts into a shareable bundle.
pub fn strip_client_secrets(accounts: &mut [AccountConfig]) {
    for acct in accounts {
        if let Some(ref mut oauth) = acct.oauth_settings {
            oauth.client_secret.clear();
        }
    }
}

/// Preserve existing local OAuth `client_secret` values when importing a stripped bundle.
pub fn keep_client_secrets(imported: &mut [AccountConfig], local: &[AccountConfig]) {
    for acct in imported {
        let Some(ref mut oauth) = acct.oauth_settings else {
            continue;
        };
        if !oauth.client_secret.is_empty() {
            continue;
        }
        let matching = local.iter().find_map(|known| {
            if !known.email.eq_ignore_ascii_case(&acct.email) {
                return None;
            }
            let ko = known.oauth_settings.as_ref()?;
            (ko.client_id == oauth.client_id && ko.token_url == oauth.token_url)
                .then(|| ko.client_secret.clone())
        });
        if let Some(secret) = matching {
            oauth.client_secret = secret;
        }
    }
}

/// Export all configuration files plus caller-supplied cloud accounts and spell words as pretty TOML.
pub fn export_bundle_with<C: Serialize>(
    cloud: Option<Vec<C>>,
    spell_words: Option<BTreeMap<String, Vec<String>>>,
) -> Result<String, String> {
    let mut accounts = accounts::load().unwrap_or_default();
    strip_client_secrets(&mut accounts);
    let bundle = SettingsBundle {
        version: 1,
        privacy: load_privacy(),
        accounts,
        filters: load_filters(),
        tags: load_tags(),
        sidebar: read_toml(sidebar_path()),
        window: read_toml(window_path()),
        state: read_toml(state_path()),
        cloud,
        spell_words,
    };
    toml::to_string_pretty(&bundle).map_err(|err| err.to_string())
}

/// Import a TOML settings bundle, saving accounts via `save_accounts`, optional cloud accounts, and spell words.
pub fn import_bundle_with<C: DeserializeOwned>(
    text: &str,
    save_accounts: impl FnOnce(&[AccountConfig]) -> std::io::Result<()>,
    save_cloud: impl FnOnce(&[C]),
    mut merge_spell_words: impl FnMut(&str, &[String]),
) -> Result<usize, String> {
    let mut bundle: SettingsBundle<C> = toml::from_str(text).map_err(|err| err.to_string())?;
    if bundle.version != 1 {
        return Err(format!("unsupported bundle version {}", bundle.version));
    }

    let local = accounts::load().unwrap_or_default();
    keep_client_secrets(&mut bundle.accounts, &local);

    let p_path = privacy_path().ok_or_else(|| "no config directory".to_owned())?;
    let privacy_toml = toml::to_string_pretty(&bundle.privacy).map_err(|err| err.to_string())?;
    write_private(&p_path, &privacy_toml).map_err(|err| err.to_string())?;

    save_accounts(&bundle.accounts).map_err(|err| err.to_string())?;
    save_filters(&bundle.filters);
    save_tags(&bundle.tags);

    if let (Some(sidebar), Some(path)) = (&bundle.sidebar, sidebar_path()) {
        let s = toml::to_string_pretty(sidebar).map_err(|err| err.to_string())?;
        write_private(&path, &s).map_err(|err| err.to_string())?;
    }
    if let (Some(window), Some(path)) = (&bundle.window, window_path()) {
        let s = toml::to_string_pretty(window).map_err(|err| err.to_string())?;
        write_private(&path, &s).map_err(|err| err.to_string())?;
    }
    if let (Some(state), Some(path)) = (&bundle.state, state_path()) {
        let s = toml::to_string_pretty(state).map_err(|err| err.to_string())?;
        write_private(&path, &s).map_err(|err| err.to_string())?;
    }
    if let Some(ref cloud) = bundle.cloud {
        save_cloud(cloud);
    }
    if let Some(ref words) = bundle.spell_words {
        for (lang, list) in words {
            merge_spell_words(lang, list);
        }
    }

    Ok(bundle.accounts.len())
}
