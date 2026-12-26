use cg_adapter_api::Npc;
use cg_core::chinese::{convert, ChineseScript};
use cg_core::Cell;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NpcFinderNotice {
    MapChanged { target_name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundNpc {
    pub name: String,
    pub cell: Cell,
    pub matching_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Session {
    map_key: String,
    target_name: String,
    normalized_name: String,
    found: Option<FoundNpc>,
}

#[derive(Default)]
pub struct NpcFinder {
    session: Option<Session>,
    notice: Option<NpcFinderNotice>,
    notification_serial: u64,
}

impl NpcFinder {
    pub fn start(&mut self, name: &str, map_key: &str) -> bool {
        let normalized_name = normalize_name(name);
        if normalized_name.is_empty() || map_key.is_empty() {
            return false;
        }
        self.notice = None;
        self.session = Some(Session {
            map_key: map_key.to_owned(),
            target_name: name.trim().to_owned(),
            normalized_name,
            found: None,
        });
        true
    }

    /// Observes one runtime NPC snapshot. Only the first matching snapshot
    /// returns `true`; later calls keep the latched result.
    pub fn observe(&mut self, npcs: &[Npc], player: Option<Cell>) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        if session.found.is_some() {
            return false;
        }
        let mut matches = npcs
            .iter()
            .filter(|npc| normalize_name(&npc.name) == session.normalized_name);
        let Some(first) = matches.next() else {
            return false;
        };
        let mut selected = first;
        let mut selected_key = distance_key(first, player);
        let mut matching_count = 1;
        for npc in matches {
            matching_count += 1;
            let key = distance_key(npc, player);
            if key < selected_key {
                selected = npc;
                selected_key = key;
            }
        }
        session.found = Some(FoundNpc {
            name: selected.name.clone(),
            cell: Cell::new(selected.east, selected.south),
            matching_count,
        });
        self.notification_serial += 1;
        true
    }

    pub fn searching(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.found.is_none())
    }

    pub fn found(&self) -> Option<&FoundNpc> {
        self.session
            .as_ref()
            .and_then(|session| session.found.as_ref())
    }

    pub fn target_name(&self) -> Option<&str> {
        self.session
            .as_ref()
            .map(|session| session.target_name.as_str())
    }

    pub fn map_matches(&self, path: &str) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.map_key.eq_ignore_ascii_case(path))
    }

    /// A missing map means the game is temporarily unreadable, so the search
    /// is kept. A different concrete map stops an unfound search with a notice.
    pub fn map_available(&mut self, current_map: Option<&str>) {
        let Some(path) = current_map else {
            return;
        };
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if session.found.is_none() && !session.map_key.eq_ignore_ascii_case(path) {
            let target_name = session.target_name.clone();
            self.session = None;
            self.notice = Some(NpcFinderNotice::MapChanged { target_name });
        }
    }

    pub fn notice(&self) -> Option<&NpcFinderNotice> {
        self.notice.as_ref()
    }

    pub fn notification_serial(&self) -> u64 {
        self.notification_serial
    }

    pub fn dismiss(&mut self) {
        self.session = None;
        self.notice = None;
    }

    /// Clears the current map-bound search while retaining the monotonic
    /// notification serial used by the desktop notification bridge.
    pub fn reset_session(&mut self) {
        self.dismiss();
    }
}

fn distance_key(npc: &Npc, player: Option<Cell>) -> (i64, i32, i32, &str) {
    let distance = player.map_or(i64::MAX, |player| {
        let east = i64::from(npc.east) - i64::from(player.east);
        let south = i64::from(npc.south) - i64::from(player.south);
        east * east + south * south
    });
    (distance, npc.south, npc.east, npc.name.as_str())
}

/// Normalizes only equivalences promised in the confirmation UI. No fuzzy,
/// phonetic or substring matching is performed.
pub fn normalize_name(name: &str) -> String {
    let simplified = convert(
        name.trim(),
        ChineseScript::Traditional,
        ChineseScript::Simplified,
    );
    simplified
        .chars()
        .flat_map(|ch| {
            let mapped = match ch {
                '\u{3000}' => ' ',
                '\u{FF01}'..='\u{FF5E}' => {
                    char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)
                }
                _ => ch,
            };
            mapped.to_lowercase()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_adapter_api::Npc;
    use cg_core::Cell;

    fn npc(name: &str, east: i32, south: i32) -> Npc {
        Npc {
            east,
            south,
            name: name.into(),
            unit_id: 0,
            model_id: 0,
        }
    }

    #[test]
    fn exact_name_matching_normalizes_script_width_case_and_edge_spaces() {
        assert_eq!(
            normalize_name("  倉庫管理員  "),
            normalize_name("仓库管理员")
        );
        assert_eq!(normalize_name("　ＮＰＣ　Ａ　"), "npc a");
        assert_ne!(
            normalize_name("仓库管理员"),
            normalize_name("仓库管理员助手")
        );
    }

    #[test]
    fn first_match_latches_nearest_npc_and_notifies_once() {
        let mut finder = NpcFinder::default();
        assert!(finder.start("仓库管理员", r"map\0\100.dat"));
        assert!(finder.observe(
            &[npc("仓库管理员", 8, 2), npc("仓库管理员", 3, 1)],
            Some(Cell::new(0, 0)),
        ));
        assert_eq!(finder.notification_serial(), 1);
        assert_eq!(finder.found().unwrap().cell, Cell::new(3, 1));
        assert_eq!(finder.found().unwrap().matching_count, 2);
        assert!(!finder.observe(&[], Some(Cell::new(0, 0))));
        assert_eq!(finder.notification_serial(), 1);
        assert!(finder.found().is_some());
    }

    #[test]
    fn map_change_stops_search_but_keeps_a_latched_find_until_dismissed() {
        let mut finder = NpcFinder::default();
        assert!(finder.start("医师", "map-a"));
        finder.map_available(Some("map-b"));
        assert!(!finder.searching());
        assert_eq!(
            finder.notice(),
            Some(&NpcFinderNotice::MapChanged {
                target_name: "医师".into()
            })
        );
        finder.dismiss();

        assert!(finder.start("医师", "map-a"));
        assert!(finder.observe(&[npc("医师", 4, 5)], Some(Cell::new(0, 0))));
        finder.map_available(Some("map-b"));
        assert!(finder.found().is_some());
    }
}
