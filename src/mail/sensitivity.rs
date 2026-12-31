// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Localized UI labels for [`buzon_formats::sensitivity::SensitivityLabel`].

pub(crate) use buzon_formats::sensitivity::{detect, LegacySensitivity, SensitivityLabel};

use crate::i18n::{i18n, i18n_f};

pub(crate) fn short_label(label: &SensitivityLabel) -> String {
    if label.is_purview() {
        if label.name.is_empty() {
            i18n("Labeled")
        } else {
            label.name.clone()
        }
    } else {
        match label.legacy_kind() {
            LegacySensitivity::Personal => i18n("Personal"),
            LegacySensitivity::Private => i18n("Private"),
            LegacySensitivity::Confidential => i18n("Confidential"),
        }
    }
}

pub(crate) fn summary(label: &SensitivityLabel) -> String {
    if !label.is_purview() {
        return i18n_f(
            "The sender marked this message “{label}”.",
            &[("label", &short_label(label))],
        );
    }
    if label.name.is_empty() {
        return i18n(
            "The sender's organization labeled this message without naming the label in it. For a Microsoft 365 account, turning on “Show sensitivity label names” in its settings shows the name. Buzón shows the label but does not apply its rules.",
        );
    }
    let said = i18n_f(
        "The sender's organization labeled this message “{label}”. Buzón shows the label but does not apply its rules.",
        &[("label", &label.name)],
    );
    if label.tooltip.is_empty() {
        said
    } else {
        format!("{said}\n\n{}", label.tooltip)
    }
}
