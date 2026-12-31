// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! POP3 offline retention batch planner.

use std::collections::HashSet;

use crate::ids::hash_uid;

/// One POP3 message scheduled for offline retrieval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    pub num: u32,
    pub uid: u32,
    pub lost: bool,
}

/// Plans up to `max` messages from newest-first `entries`: lost bodies first, then uncached older
/// entries not skipped by `left`.
pub fn plan(
    entries: &[(u32, String)],
    lost: &[u32],
    cached: &HashSet<u32>,
    left: impl Fn(u32) -> bool,
    max: usize,
) -> Vec<Wanted> {
    let lost_set: HashSet<u32> = lost.iter().copied().collect();
    let lost_items = entries.iter().filter_map(|(num, uid_str)| {
        let uid = hash_uid(uid_str);
        lost_set.contains(&uid).then_some(Wanted {
            num: *num,
            uid,
            lost: true,
        })
    });
    let older_items = entries.iter().filter_map(|(num, uid_str)| {
        let uid = hash_uid(uid_str);
        (!lost_set.contains(&uid) && !cached.contains(&uid) && !left(uid)).then_some(Wanted {
            num: *num,
            uid,
            lost: false,
        })
    });
    lost_items.chain(older_items).take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lost_bodies_come_before_older_mail() {
        let entries = vec![(3, "u3".into()), (2, "u2".into()), (1, "u1".into())];
        let u1 = hash_uid("u1");
        let u2 = hash_uid("u2");
        let u3 = hash_uid("u3");
        let cached: HashSet<u32> = [u1, u3].into_iter().collect();
        let planned = plan(&entries, &[u1], &cached, |_| false, 10);
        assert_eq!(
            planned,
            vec![
                Wanted {
                    num: 1,
                    uid: u1,
                    lost: true
                },
                Wanted {
                    num: 2,
                    uid: u2,
                    lost: false
                },
            ]
        );
    }

    #[test]
    fn mail_left_for_the_session_is_not_asked_again() {
        let entries = vec![(3, "u3".into()), (2, "u2".into()), (1, "u1".into())];
        let u2 = hash_uid("u2");
        let u3 = hash_uid("u3");
        let planned = plan(&entries, &[], &HashSet::new(), |u| u == u2, 1);
        assert_eq!(
            planned,
            vec![Wanted {
                num: 3,
                uid: u3,
                lost: false
            }]
        );
    }
}
