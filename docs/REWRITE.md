# Rewriting Buzón as our own code

Most of Buzón's source was imported (see [`NOTICE`](../NOTICE)). The goal is to replace all of it
with code written for Buzón, keeping **every feature** the app has today. The shipped app keeps
working throughout: one part is replaced at a time, and accounts, settings and mail carry over.

`tools/own-code.py` says how far along it is. At the start (0.2.1) 98 % of 266,000 lines were
imported.

## What counts

- **In scope:** `src/`, `build.rs`, `styles.css`, the scripts in `tools/`, and the packaging.
- **Not in scope:** libraries (GTK, WebKitGTK, SQLite, the crates in `Cargo.toml`) and Nodalia
  Design.
- **Still to decide when their turn comes:** the translations in `po/`, the new-mail sounds, the
  colour themes and the bundled logos. They have their own authors, listed in
  [LICENSE.md](LICENSE.md).

## Rules

1. Write the replacement from the public standard, or from a behaviour description, **never from
   the old file**. Whoever writes the description of a part does not write its code.
2. To check parity, compare old and new from the outside (same input, same output) before deleting
   the old one. A difference is either a bug in the new code or a bug being fixed; say which.
3. The old file is deleted in the pull request that replaces it.
4. Own code lives under `crates/`, carries the SPDX header and `Copyright (C) 2026 Daniel Miguel
   Tejedor`, and never depends on code under `src/`.
5. A copyright notice is removed only when none of the code it covers is left. Moving or renaming
   old code is not rewriting it.

## Compatibility that must not break

- The files in `~/.config/buzon` (accounts, preferences, filters, tags, templates).
- The entries in the Secret Service (passwords, tokens, cache key).
- The cache database in `~/.cache/buzon`, including the encrypted form and the Outbox.
- Message ids already stored for POP3, JMAP and Microsoft 365.
- The app ID, the D-Bus names and the `mailto:` and `mid:` handlers.

## Order

| Step | Part | Where it is today |
|---|---|---|
| 1 | Mail formats (pure functions over public standards) | `src/mail`, `src/encoding.rs` |
| 2 | Accounts, settings and secrets | `src/config` |
| 3 | Cache, search index and Outbox | `src/cache`, `src/models` |
| 4 | IMAP, SMTP, then POP3, JMAP and Microsoft 365 | `src/worker` |
| 5 | Message list, reader and composer | `src/ui`, `src/app` |
| 6 | Settings, contacts and About | `src/ui`, `src/contacts` |
| 7 | PGP, calendar, translation, grammar, cloud attachments, AI access | `src/services`, `src/mcp`, `src/calendar` |

Steps 5 and 6 are new screens written directly with Nodalia Design widgets.

## Done

| Part | Crate and module | Standard |
|---|---|---|
| IMAP folder names | `buzon-formats::folder_name` | RFC 3501 §5.1.3 |
| Flowed plain text | `buzon-formats::flowed` | RFC 3676 |
| Base64 as mail carries it | `buzon-formats::mime_base64` | RFC 4648, RFC 2045 |
| Percent-encoding | `buzon-formats::percent` | RFC 3986 |
| iCalendar and vCard TEXT values | `buzon-formats::text_value` | RFC 5545, RFC 6350 |
| Plain text into HTML, character references | `buzon-formats::html` | HTML |
| Read receipts | `buzon-formats::receipt` | RFC 8098 |
| iCalendar content lines | `buzon-formats::content_line` | RFC 5545 §3.1 |
| Messages kept as files: telling and naming them | `buzon-formats::message_file` | RFC 5322, RFC 2046 |
| `mailto:` links as unsubscribing uses them | `buzon-formats::mailto` | RFC 6068 |
| One-click unsubscribing | `buzon-net::one_click` | RFC 8058 |
| Outlook `.msg` files into messages | `buzon-formats::outlook_msg` | MS-CFB, MS-OXMSG, MS-OXPROPS |
| Right-to-left marking of what is sent | `buzon-formats::direction` | HTML `dir`, UAX #9 (first strong character) |
| The words that announce an attachment | `buzon-formats::attachment_reminder` | Behaviour of the app |
| Links without trackers and redirectors | `buzon-formats::link_clean` | RFC 3986 and the trackers' own parameter names |
| Addresses written out in text, in Markdown messages | `buzon-formats::find_urls` | Behaviour of the app |
| Unfolding header values | `buzon-formats::header_value` | RFC 5322 §2.2.3 |
| Reply attribution templates | `buzon-formats::attribution` | Behaviour of the app |
| Sensitivity labels (`msip_labels` and `Sensitivity`) | `buzon-formats::sensitivity` | Microsoft Purview, RFC 2156 |
| Mail merge CSV parsing, placeholders and draft stand-ins | `buzon-formats::merge` | RFC 4180, RFC 5322 |
| Markdown rendering, HTML-to-Markdown and outgoing sanitization | `buzon-formats::markdown` | CommonMark, GFM, HTML |
| Quoting replies and forwards, plain-text detection | `buzon-formats::quote` | HTML, CSS inline styling |
| Reader View HTML normalization and block extraction | `buzon-formats::reader` | HTML |
| Mailing-list unsubscribe detection | `buzon-formats::unsubscribe` | RFC 2369, RFC 8058 |
| Meeting invitation parsing and iTIP replies | `buzon-formats::invite` | RFC 5545, RFC 5546 |
| Sender verification and provider vouching | `buzon-formats::verify` | RFC 8601, RFC 8058 §4 |
| OpenPGP detection, protected headers, Autocrypt and GnuPG status/keyring parsing | `buzon-formats::pgp` | RFC 3156, RFC 9788, Autocrypt |
| Accounts, preferences, filters, smart folders, tags, focus mode, state, toolbar, window, remembered lists and settings bundles | `buzon-config` | TOML 1.0, `~/.config/buzon` schemas |
| Domain models (accounts, folders, hierarchy, messages, attachments, outbox, receipts, verdicts) | `buzon-models` | Behaviour of the app, RFC 3501 / RFC 5545 / stored enum codes |
| Local SQLite/SQLCipher 4 cache, migrations (v0–v24), FTS5 body index, threading, outbox, offline retention, gallery, address history, assistant scoped search and smart scans | `buzon-cache` | SQLite 3 / SQLCipher 4, FTS5, `~/.local/share/buzon/cache.db` schema (also fixes empty-`keep` SQL syntax bug in `remove_downloaded_sparing`) |
| Outgoing RFC 5322/MIME composition, recipient parsing, OpenPGP/MIME wrapping, Maildir++ local storage & importer, POP3/STLS wire client, TLS helpers and SipHash-1-3 UID derivation | `buzon-mail-io` | RFC 5322, RFC 2046, RFC 3156, RFC 8098, RFC 9788, RFC 1939, RFC 2595, Maildir++ |
| Contacts domain, vCard 2.1/3.0/4.0 parsing & patching, local SQLite address book (`local_contacts.db`), read-only EDS SQLite reader, background photo index, `contacts.toml` source switches, CardDAV/LDAP `.source` INI codecs and Microsoft Graph directory client | `buzon-contacts` | RFC 2426, RFC 6350, RFC 2045, GKeyFile `.source` format, Microsoft Graph v1.0 |
| Microsoft Graph Mail v1.0 protocol client, HTTP Retry-After backoff, folder tree & well-known role probing, message/MAPI-verb/due-date parsing, incremental backfill planner and KQL search | `buzon-graph` | Microsoft Graph Mail REST API v1.0, MAPI extended properties |
| JMAP protocol client, auth-preserving session discovery, batched RPC, blob upload/download, RFC 9425 quota, mailbox hierarchy, `queryState`-guarded backfill, `EmailSubmission/set` with rollback, SSE EventSource push and search | `buzon-jmap` | RFC 8620, RFC 8621, RFC 9425 |
| Translations: the language, the lookups and the writing direction | `buzon-i18n` | GNU gettext manual, behaviour of the app |

## Parity checklist

Each line is ticked when the whole of it runs on own code.

- [ ] Accounts: IMAP, POP3, JMAP, Microsoft 365; OAuth and the desktop's online accounts; aliases
      with their own SMTP; Proton Bridge and servers with unusual certificates; local folders
      (Maildir) and their import
- [ ] Sync: whole mailbox, push (IDLE), offline use, metered connections, two-way flags, moves and
      deletes, also on servers without MOVE
- [ ] Folders: create, rename, move, reorder, delete, special roles, hidden, favorites, unified and
      smart folders
- [ ] Message list: conversations, sorting, quick filters, search with operators, one-line layout,
      swipe actions, date scrubbing, multiple selection
- [ ] Reader: blocked remote content and per-sender lists, Reader View, zoom, own font and colours,
      find, print and PDF, message files (.eml, .msg), pop-out windows, attachment drawer and gallery
- [ ] Composer: rich text, Markdown, HTML and plain text; signatures; drafts; templates; mail merge;
      inline images; spell and grammar check; undo send; send later; Outbox; cloud attachments
- [ ] Organising: tags, filters, snooze, archive, junk, automatic clean-up, moving between accounts
- [ ] Safety: DKIM, SPF, DMARC and BIMI; OpenPGP; link cleaning; sensitivity labels; cache
      encryption
- [ ] Mail features: invitations, events and tasks from mail, unsubscribe, read receipts,
      translation
- [ ] Contacts: own address book, vCard, CardDAV, groups, directories (LDAP, Microsoft 365)
- [ ] Desktop: notifications with actions, background mode, start at login, tray, launcher badge,
      global menu, single-key shortcuts, command palette, focus mode, backup of settings
- [ ] AI agents over the Model Context Protocol, with per-account permissions
- [ ] Eleven interface languages
