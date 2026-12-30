// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Application cache facade over [`buzon_cache`].

#[allow(unused_imports)]
pub(crate) use buzon_cache::{
    at_rest, body_text, folders_equal, note_msgid_case, BodyHit, Cache, CopyKey, GalleryQuery,
    MailScope, ScopedFolder, SearchQuery,
};

use crate::models::Message;
use crate::ui::message_list::Query;

/// Converts a UI [`Query`] into a [`SearchQuery`] and runs [`Cache::find_messages`].
pub(crate) fn find_messages(
    cache: &Cache,
    scopes: &[MailScope],
    query: &Query,
    limit: usize,
    offset: usize,
) -> Vec<(u32, String, Message)> {
    let search = SearchQuery {
        terms: query.terms.clone(),
        from: query.from.clone(),
        to: query.to.clone(),
        subject: query.subject.clone(),
        folder: query.folder.clone(),
        attachment: query.attachment,
        unread: query.unread,
        starred: query.starred,
    };
    cache.find_messages(scopes, &search, limit, offset)
}
