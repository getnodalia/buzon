// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Built-in offline demonstration address books and sample contacts/groups.

use crate::details::{ContactDetails, GroupFormat, Labeled, Member, Postal};
use crate::edit::{new_group_vcard, GroupEdit};
use crate::local::LOCAL_BOOK_UID;
use crate::read::{local_book_named, Book};

/// Returns the three demonstration address books.
pub fn demo_books(local_book_name: &str, on_this_computer_name: &str) -> Vec<Book> {
    vec![
        Book {
            uid: "system-address-book".into(),
            name: on_this_computer_name.into(),
            groups: Some(GroupFormat::Evolution),
        },
        Book {
            uid: "demo-carddav".into(),
            name: "CardDAV — jason@getnodalia.com".into(),
            groups: Some(GroupFormat::Apple),
        },
        local_book_named(local_book_name),
    ]
}

/// Returns the eight sample people and two sample groups for offline demo mode.
pub fn demo_contacts(local_book_name: &str, on_this_computer_name: &str) -> Vec<ContactDetails> {
    let mut contacts = vec![
        ContactDetails {
            name: "Sophie Turner".into(),
            org: "Studio.dev".into(),
            title: "Design Lead".into(),
            emails: vec![Labeled {
                label: "Work".into(),
                value: "sophie@studio.dev".into(),
            }],
            phones: vec![Labeled {
                label: "Mobile".into(),
                value: "+44 7700 900123".into(),
            }],
            addresses: vec![Labeled {
                label: "Work".into(),
                value: "14 Redchurch St, London, E2 7DD, UK".into(),
            }],
            postal: vec![Postal {
                label: "Work".into(),
                street: "14 Redchurch St".into(),
                locality: "London".into(),
                code: "E2 7DD".into(),
                country: "UK".into(),
                ..Postal::default()
            }],
            book_uid: "system-address-book".into(),
            book_name: on_this_computer_name.into(),
            eds_uid: "demo-sophie".into(),
            ..ContactDetails::default()
        },
        ContactDetails {
            name: "Marcus Chen".into(),
            org: "Studio.dev".into(),
            title: "Principal Engineer".into(),
            emails: vec![Labeled {
                label: "Work".into(),
                value: "marcus@studio.dev".into(),
            }],
            phones: vec![Labeled {
                label: "Mobile".into(),
                value: "+1 415 555 0142".into(),
            }],
            book_uid: "system-address-book".into(),
            book_name: on_this_computer_name.into(),
            eds_uid: "demo-marcus".into(),
            ..ContactDetails::default()
        },
        ContactDetails {
            name: "Priya Sharma".into(),
            org: "Studio.dev".into(),
            title: "Product Manager".into(),
            emails: vec![Labeled {
                label: "Work".into(),
                value: "priya@studio.dev".into(),
            }],
            book_uid: "demo-carddav".into(),
            book_name: "CardDAV — jason@getnodalia.com".into(),
            eds_uid: "demo-priya".into(),
            ..ContactDetails::default()
        },
        ContactDetails {
            name: "Emma Wright".into(),
            emails: vec![Labeled {
                label: "Home".into(),
                value: "emma.wright@example.org".into(),
            }],
            book_uid: LOCAL_BOOK_UID.into(),
            book_name: local_book_name.into(),
            eds_uid: "demo-emma".into(),
            ..ContactDetails::default()
        },
        ContactDetails {
            name: "Lena Fischer".into(),
            org: "Nordic Type".into(),
            title: "Type Designer".into(),
            emails: vec![Labeled {
                label: "Work".into(),
                value: "lena@nordictype.example".into(),
            }],
            book_uid: "demo-carddav".into(),
            book_name: "CardDAV — jason@getnodalia.com".into(),
            eds_uid: "demo-lena".into(),
            ..ContactDetails::default()
        },
        ContactDetails {
            name: "Diego Álvarez".into(),
            org: "Nodalia".into(),
            title: "Systems Engineer".into(),
            emails: vec![Labeled {
                label: "Work".into(),
                value: "diego@nodalia.example".into(),
            }],
            book_uid: LOCAL_BOOK_UID.into(),
            book_name: local_book_name.into(),
            eds_uid: "demo-diego".into(),
            ..ContactDetails::default()
        },
        ContactDetails {
            name: "Tom Okafor".into(),
            emails: vec![Labeled {
                label: "Home".into(),
                value: "tom.okafor@example.org".into(),
            }],
            book_uid: "system-address-book".into(),
            book_name: on_this_computer_name.into(),
            eds_uid: "demo-tom".into(),
            ..ContactDetails::default()
        },
        ContactDetails {
            name: "Grace Kim".into(),
            org: "Studio.dev".into(),
            title: "QA Lead".into(),
            emails: vec![Labeled {
                label: "Work".into(),
                value: "grace@studio.dev".into(),
            }],
            book_uid: "demo-carddav".into(),
            book_name: "CardDAV — jason@getnodalia.com".into(),
            eds_uid: "demo-grace".into(),
            ..ContactDetails::default()
        },
    ];

    let team_edit = GroupEdit {
        name: "Studio.dev Team".into(),
        members: vec![
            Member {
                name: "Sophie Turner".into(),
                email: "sophie@studio.dev".into(),
                ..Member::default()
            },
            Member {
                name: "Marcus Chen".into(),
                email: "marcus@studio.dev".into(),
                ..Member::default()
            },
            Member {
                name: "Priya Sharma".into(),
                email: "priya@studio.dev".into(),
                ..Member::default()
            },
            Member {
                name: "Grace Kim".into(),
                email: "grace@studio.dev".into(),
                ..Member::default()
            },
        ],
        hide_addresses: false,
        kept: Vec::new(),
    };
    contacts.push(demo_group(&team_edit, local_book_name));

    let club_edit = GroupEdit {
        name: "Book Club".into(),
        members: vec![
            Member {
                name: "Emma Wright".into(),
                email: "emma.wright@example.org".into(),
                ..Member::default()
            },
            Member {
                name: "Tom Okafor".into(),
                email: "tom.okafor@example.org".into(),
                ..Member::default()
            },
            Member {
                name: "Diego Álvarez".into(),
                email: "diego@nodalia.example".into(),
                ..Member::default()
            },
        ],
        hide_addresses: true,
        kept: Vec::new(),
    };
    contacts.push(demo_group(&club_edit, local_book_name));

    contacts
}

fn demo_group(edit: &GroupEdit, local_book_name: &str) -> ContactDetails {
    let raw = new_group_vcard(edit);
    ContactDetails {
        name: edit.name.clone(),
        book_uid: LOCAL_BOOK_UID.into(),
        book_name: local_book_name.into(),
        eds_uid: format!("demo-{}", edit.name),
        raw_vcard: raw,
        group: Some(GroupFormat::Evolution),
        members: edit.members.clone(),
        hide_addresses: edit.hide_addresses,
        ..ContactDetails::default()
    }
}
