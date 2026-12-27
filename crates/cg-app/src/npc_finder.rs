use cg_adapter_api::Npc;
use cg_core::chinese::{normalize_npc_name, NpcNameQuery};
use cg_core::Cell;
use std::collections::HashSet;

// Only fresh NPC lists count. A transient loss of sight must not alert again.
const MISSES_BEFORE_RETRY: u8 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundNpc {
    search: Search,
    unit_id: i32,
    model_id: i32,
    other_cells: Vec<Cell>,
    other_unit_ids: HashSet<i32>,
    pub name: String,
    pub cell: Cell,
    pub matching_count: usize,
    pub in_sight: bool,
    missed_reads: u8,
}

impl FoundNpc {
    fn new(search: Search, npc: &Npc, mut matches: Vec<&Npc>) -> Self {
        let mut found = Self {
            search,
            unit_id: npc.unit_id,
            model_id: npc.model_id,
            other_cells: Vec::new(),
            other_unit_ids: HashSet::new(),
            name: npc.name.clone(),
            cell: Cell::new(npc.east, npc.south),
            matching_count: matches.len(),
            in_sight: true,
            missed_reads: 0,
        };
        found.retain_same_name(&mut matches);
        found.remember_neighbors(&matches);
        found
    }

    pub fn at_marker(npcs: &[Npc], cell: Cell, path: &str) -> Option<Self> {
        let npc = npcs
            .iter()
            .find(|npc| Cell::new(npc.east, npc.south) == cell)?;
        let search = Search {
            map_key: path.to_owned(),
            target_name: npc.name.clone(),
            query: NpcNameQuery::new(&npc.name, true)?,
            continuous: false,
        };
        let matches = search.matches(npcs);
        Some(Self::new(search, npc, matches))
    }

    pub fn on_map(&self, path: &str) -> bool {
        self.search.map_key.eq_ignore_ascii_case(path)
    }

    // Never adopt a known neighbour when the original unit disappears.
    fn remember_neighbors(&mut self, matches: &[&Npc]) {
        if self.unit_id != 0 {
            if self.in_sight && !self.search.continuous {
                self.other_unit_ids.extend(
                    matches
                        .iter()
                        .map(|npc| npc.unit_id)
                        .filter(|&id| id != 0 && id != self.unit_id),
                );
            }
        } else {
            self.other_cells.clear();
            self.other_cells.extend(
                matches
                    .iter()
                    .filter(|npc| npc.model_id == self.model_id)
                    .map(|npc| Cell::new(npc.east, npc.south))
                    .filter(|&cell| cell != self.cell),
            );
        }
    }

    // After discovery track the full name, even for a partial search.
    fn retain_same_name(&self, matches: &mut Vec<&Npc>) {
        if !self.search.query.exact {
            let full_name = normalize_npc_name(&self.name);
            matches
                .retain(|npc| npc.name == self.name || normalize_npc_name(&npc.name) == full_name);
        }
    }

    pub fn refresh(&mut self, npcs: &[Npc]) {
        let mut matches = self.search.matches(npcs);
        self.matching_count = matches.len();
        self.retain_same_name(&mut matches);
        let selected = matches
            .iter()
            .copied()
            .filter(|npc| {
                if self.unit_id != 0 {
                    npc.unit_id == self.unit_id
                } else {
                    npc.model_id == self.model_id
                        && self.other_cells.iter().all(|&other| {
                            distance_key(npc, Some(self.cell)) <= distance_key(npc, Some(other))
                        })
                }
            })
            .min_by_key(|npc| distance_key(npc, Some(self.cell)))
            .or_else(|| {
                // Ordinary tracking accepts a unique replacement. Continuous
                // searches must first confirm that the original ID disappeared.
                if self.unit_id == 0 || self.search.continuous {
                    return None;
                }
                let mut replacements = matches.iter().copied().filter(|npc| {
                    npc.model_id == self.model_id && !self.other_unit_ids.contains(&npc.unit_id)
                });
                let replacement = replacements.next()?;
                replacements.next().is_none().then_some(replacement)
            });
        self.in_sight = selected.is_some();
        if let Some(npc) = selected {
            self.missed_reads = 0;
            if npc.unit_id != 0 && npc.unit_id != self.unit_id {
                log::info!(target: "heimowan_map::runtime",
                    "[NPC 寻找] 重新识别目标：单位 ID {} → {}，坐标=({}, {})",
                    self.unit_id, npc.unit_id, npc.east, npc.south);
                self.unit_id = npc.unit_id;
            }
            self.model_id = npc.model_id;
            self.cell = Cell::new(npc.east, npc.south);
            self.name.clone_from(&npc.name);
        } else if self.search.continuous {
            self.missed_reads = self.missed_reads.saturating_add(1);
        }
        self.remember_neighbors(&matches);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Search {
    map_key: String,
    target_name: String,
    query: NpcNameQuery,
    continuous: bool,
}

impl Search {
    fn matches<'a>(&self, npcs: &'a [Npc]) -> Vec<&'a Npc> {
        npcs.iter()
            .filter(|npc| self.query.matches(&npc.name))
            .collect()
    }
}

#[derive(Default)]
pub struct NpcFinder {
    // A pending search leaves the existing moving route active until it hits.
    search: Option<Search>,
    tracked: Option<FoundNpc>,
    alert_open: bool,
    notification_serial: u64,
}

impl NpcFinder {
    pub fn start(&mut self, name: &str, map_key: &str, exact: bool, continuous: bool) -> bool {
        let Some(query) = NpcNameQuery::new(name, exact) else {
            return false;
        };
        if map_key.is_empty() {
            return false;
        }
        self.alert_open = false;
        if !self.map_matches(map_key) {
            self.tracked = None;
        }
        self.search = Some(Search {
            map_key: map_key.to_owned(),
            target_name: name.trim().to_owned(),
            query,
            continuous,
        });
        true
    }

    /// Only a new discovery can take over navigation and trigger a notification.
    pub fn observe(&mut self, npcs: &[Npc], player: Option<Cell>) -> bool {
        if let Some(found) = &mut self.tracked {
            found.refresh(npcs);
            // A pending user query always wins over a previous moving route.
            if self.search.is_none() && found.missed_reads >= MISSES_BEFORE_RETRY {
                log::info!(target: "heimowan_map::runtime",
                    "[NPC 寻找] 连续 {} 次未见原目标，按原条件重新寻找", found.missed_reads);
                self.alert_open = false;
                self.search = self.tracked.take().map(|npc| npc.search);
            }
        }
        // Search this same list so a nearby replacement can be selected now.
        if let Some(search) = self.search.take() {
            let matches = search.matches(npcs);
            if let Some(&npc) = matches.iter().min_by_key(|npc| distance_key(npc, player)) {
                self.tracked = Some(FoundNpc::new(search, npc, matches));
                self.alert_open = true;
                self.notification_serial += 1;
                return true;
            }
            self.search = Some(search);
        }
        false
    }

    pub fn searching(&self) -> bool {
        self.search.is_some()
    }

    pub fn found(&self) -> Option<&FoundNpc> {
        self.tracked.as_ref().filter(|_| self.alert_open)
    }

    pub fn tracked_cell(&self) -> Option<Cell> {
        self.tracked.as_ref().map(|npc| npc.cell)
    }

    pub fn visible_cell(&self) -> Option<Cell> {
        self.tracked
            .as_ref()
            .filter(|npc| npc.in_sight)
            .map(|npc| npc.cell)
    }

    fn current_search(&self) -> Option<&Search> {
        self.search
            .as_ref()
            .or_else(|| self.tracked.as_ref().map(|npc| &npc.search))
    }

    pub fn target_name(&self) -> Option<&str> {
        self.current_search()
            .map(|session| session.target_name.as_str())
    }

    pub fn exact(&self) -> bool {
        self.current_search()
            .is_some_and(|search| search.query.exact)
    }

    pub fn continuous(&self) -> bool {
        self.current_search().is_some_and(|s| s.continuous)
    }

    pub fn map_matches(&self, path: &str) -> bool {
        self.current_search()
            .is_some_and(|session| session.map_key.eq_ignore_ascii_case(path))
    }

    /// Keep the search options across maps. Only the tracked unit and the
    /// current alert belong to a single visit.
    pub fn map_available(&mut self, current_map: Option<&str>) {
        let Some(path) = current_map.filter(|path| !path.is_empty()) else {
            return;
        };
        if self.map_matches(path) {
            return;
        }
        let previous = self.tracked.take();
        if self.search.is_none() {
            self.search = previous.map(|npc| npc.search);
        }
        if let Some(search) = &mut self.search {
            search.map_key = path.to_owned();
        }
        self.alert_open = false;
    }

    pub fn notification_serial(&self) -> u64 {
        self.notification_serial
    }

    pub fn dismiss(&mut self) {
        self.alert_open = false;
    }

    /// Retain the notification serial used by the desktop notification bridge.
    pub fn reset_session(&mut self) {
        self.dismiss();
        self.search = None;
        self.tracked = None;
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
            normalize_npc_name("  倉庫管理員  "),
            normalize_npc_name("仓库管理员")
        );
        assert_eq!(normalize_npc_name("　ＮＰＣ　Ａ　"), "npc a");
        assert_ne!(
            normalize_npc_name("仓库管理员"),
            normalize_npc_name("仓库管理员助手")
        );
    }

    #[test]
    fn partial_matches_choose_nearest_then_follow_only_the_selected_name() {
        let mut finder = NpcFinder::default();
        let player = Some(Cell::new(0, 0));
        assert!(!finder.start("　 ", "map-a", false, false));
        assert!(finder.start(" 庫管 ", "map-a", false, false));
        let others = [npc("仓库管理员助手", 1, 2), npc("倉庫管理員", 5, 2)];
        assert!(finder.observe(&others, player));
        assert_eq!(finder.found().unwrap().matching_count, 2);
        assert_eq!(finder.found().unwrap().name, "仓库管理员助手");
        assert!(!finder.observe(&[npc("仓库管理员", 2, 2)], player));
        assert!(!finder.found().unwrap().in_sight);
        assert_eq!(finder.tracked_cell(), Some(Cell::new(1, 2)));
        assert!(!finder.observe(&[npc("倉庫管理員助手", 3, 2)], player));
        assert_eq!(finder.tracked_cell(), Some(Cell::new(3, 2)));
        assert_eq!(finder.notification_serial(), 1);
        finder.map_available(Some("map-b"));
        assert!(finder.observe(&[npc("仓库管理员", 4, 3)], player));
    }

    #[test]
    fn exact_mode_rejects_longer_names_even_after_map_change() {
        let mut finder = NpcFinder::default();
        assert!(finder.start("ＮＰＣ 仓库", "map-a", true, false));
        assert!(!finder.observe(&[npc("npc 倉庫管理員", 1, 1)], None));
        finder.map_available(Some("map-b"));
        assert!(!finder.observe(&[npc("小npc 倉庫", 2, 2)], None));
        assert!(finder.observe(&[npc("npc 倉庫", 3, 3)], None));
    }

    #[test]
    fn first_match_latches_nearest_npc_and_notifies_once() {
        let mut finder = NpcFinder::default();
        assert!(finder.start("仓库管理员", r"map\0\100.dat", true, false));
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
    fn follows_same_unit_across_moves_and_gaps_without_repeating_notification() {
        let mut finder = NpcFinder::default();
        finder.start("医师", "map-a", false, false);
        let doctor = |unit_id, east| Npc {
            unit_id,
            ..npc("医师", east, 1)
        };
        let player = Some(Cell::new(0, 0));
        assert!(finder.observe(&[doctor(5, 2), doctor(6, 4)], player));
        assert!(!finder.observe(&[doctor(6, 1), doctor(5, 3)], player));
        assert_eq!(finder.found().unwrap().cell, Cell::new(3, 1));
        assert!(!finder.observe(&[doctor(6, 2)], player));
        assert_eq!(finder.found().unwrap().cell, Cell::new(3, 1));
        assert!(!finder.observe(&[], player));
        assert_eq!(finder.found().unwrap().cell, Cell::new(3, 1));
        assert!(!finder.observe(&[doctor(5, 8)], player));
        assert_eq!(finder.found().unwrap().cell, Cell::new(8, 1));
        assert_eq!(finder.notification_serial(), 1);
    }

    #[test]
    fn recreated_target_requires_a_unique_match_and_excludes_known_neighbors() {
        let mut finder = NpcFinder::default();
        finder.start("冰企鹅", "map-a", false, false);
        let penguin = |unit_id, model_id, east, south| Npc {
            unit_id,
            model_id,
            ..npc("冰企鵝", east, south)
        };
        let original = Cell::new(266, 245);
        finder.observe(&[penguin(1, 80, 266, 245)], None);
        finder.observe(&[penguin(2, 81, 264, 245)], None);
        assert_eq!(finder.tracked_cell(), Some(original));
        finder.observe(&[penguin(2, 80, 264, 245), penguin(3, 80, 262, 243)], None);
        assert_eq!(finder.tracked_cell(), Some(original));
        finder.observe(&[penguin(4, 80, 260, 242)], None);
        assert_eq!(finder.tracked_cell(), Some(Cell::new(260, 242)));
        finder.observe(&[penguin(4, 80, 261, 242), penguin(5, 80, 258, 242)], None);
        finder.observe(&[], None);
        finder.observe(&[penguin(5, 80, 259, 242)], None);
        assert_eq!(finder.tracked_cell(), Some(Cell::new(261, 242)));
        assert_eq!(finder.notification_serial(), 1);
    }

    #[test]
    fn without_unit_id_prefers_same_model_near_last_position() {
        let mut finder = NpcFinder::default();
        finder.start("医师", "map-a", false, false);
        let doctor = |model_id, east| Npc {
            model_id,
            ..npc("医师", east, 1)
        };
        let player = Some(Cell::new(0, 0));
        finder.observe(&[doctor(8, 9)], player);
        finder.observe(&[doctor(8, 2), doctor(9, 9), doctor(8, 10)], player);
        assert_eq!(finder.found().unwrap().cell, Cell::new(10, 1));
        // The other identical doctor stays visible while the target leaves.
        finder.observe(&[doctor(8, 2)], player);
        assert_eq!(finder.found().unwrap().cell, Cell::new(10, 1));
        assert!(!finder.found().unwrap().in_sight);
        finder.observe(&[doctor(9, 11)], player);
        assert_eq!(finder.found().unwrap().cell, Cell::new(10, 1));
        finder.observe(&[doctor(8, 11)], player);
        assert_eq!(finder.found().unwrap().cell, Cell::new(11, 1));
        assert!(finder.found().unwrap().in_sight);
    }

    fn guard(unit_id: i32, east: i32) -> Npc {
        Npc {
            unit_id,
            model_id: 31,
            ..npc("巡逻守卫", east, 2)
        }
    }

    #[test]
    fn continuous_search_ignores_brief_gaps_then_finds_a_new_unit_after_dismissal() {
        let mut finder = NpcFinder::default();
        let player = Some(Cell::new(0, 0));
        assert!(finder.start("守卫", "map-a", false, true));
        assert!(finder.observe(&[guard(1, 1), guard(2, 8)], player));
        finder.dismiss();
        for _ in 0..2 {
            assert!(!finder.observe(&[guard(2, 6)], player));
            assert_eq!(finder.tracked_cell(), Some(Cell::new(1, 2)));
        }
        assert!(!finder.observe(&[guard(1, 4), guard(2, 1)], player));
        assert_eq!(finder.visible_cell(), Some(Cell::new(4, 2)));
        assert!(finder.found().is_none());
        for _ in 0..2 {
            assert!(!finder.observe(&[guard(2, 6)], player));
        }
        // The old neighbour is eligible again, and the original partial
        // query can also find a nearer unit with a different full name.
        assert!(finder.observe(&[guard(2, 6), npc("北门守卫", 1, 1)], player));
        assert_eq!(finder.found().unwrap().name, "北门守卫");
        assert_eq!(finder.target_name(), Some("守卫"));
        assert!(!finder.exact() && finder.continuous());
        assert_eq!(finder.notification_serial(), 2);
    }

    #[test]
    fn continuous_search_treats_a_replacement_id_as_a_new_target_once() {
        let mut finder = NpcFinder::default();
        finder.start("巡逻守卫", "map-a", true, true);
        assert!(finder.observe(&[guard(1, 2)], None));
        for _ in 0..2 {
            assert!(!finder.observe(&[guard(20, 2)], None));
        }
        assert!(finder.observe(&[guard(20, 2)], None));
        for x in 3..10 {
            assert!(!finder.observe(&[guard(20, x)], None));
        }
        assert_eq!(finder.notification_serial(), 2);
        assert_eq!(finder.visible_cell(), Some(Cell::new(9, 2)));
        finder.map_available(Some("map-b"));
        assert!(finder.continuous() && finder.exact() && finder.searching());
        assert!(!finder.observe(&[npc("巡逻守卫队长", 2, 2)], None));
        assert!(finder.observe(&[guard(20, 3)], None));
        assert_eq!(finder.notification_serial(), 3);
    }

    #[test]
    fn continuous_search_can_switch_to_a_known_neighbour_without_ids() {
        let mut finder = NpcFinder::default();
        let player = Some(Cell::new(0, 0));
        finder.start("巡逻守卫", "map-a", true, true);
        assert!(finder.observe(&[guard(0, 1), guard(0, 8)], player));
        for _ in 0..2 {
            assert!(!finder.observe(&[guard(0, 8)], player));
        }
        assert!(finder.observe(&[guard(0, 8)], player));
        assert_eq!(finder.visible_cell(), Some(Cell::new(8, 2)));
        assert_eq!(finder.notification_serial(), 2);
    }

    #[test]
    fn continuous_search_never_supersedes_a_new_pending_query() {
        let mut finder = NpcFinder::default();
        finder.start("巡逻守卫", "map-a", true, true);
        assert!(finder.observe(&[guard(1, 1)], None));
        finder.start("商人", "map-a", false, false);
        for _ in 0..4 {
            assert!(!finder.observe(&[], None));
        }
        assert!(!finder.observe(&[guard(2, 1)], None));
        assert_eq!(finder.target_name(), Some("商人"));
        assert!(!finder.continuous());
        assert!(finder.observe(&[npc("旅行商人", 4, 3)], None));
        for _ in 0..6 {
            assert!(!finder.observe(&[], None));
        }
        assert!(!finder.searching());
        assert_eq!(finder.tracked_cell(), Some(Cell::new(4, 3)));
    }

    #[test]
    fn map_change_keeps_name_and_forgets_map_local_identity_and_position() {
        let mut finder = NpcFinder::default();
        assert!(finder.start("医师", "map-a", false, false));
        finder.map_available(None);
        finder.map_available(Some("map-b"));
        assert!(finder.searching());
        assert_eq!(finder.target_name(), Some("医师"));
        assert!(finder.map_matches("map-b"));
        assert!(finder.observe(&[npc("医师", 4, 5)], Some(Cell::new(0, 0))));
        finder.map_available(None);
        finder.map_available(Some("MAP-B"));
        assert_eq!(finder.tracked_cell(), Some(Cell::new(4, 5)));
        finder.map_available(Some("map-c"));
        assert!(finder.searching());
        assert_eq!(finder.tracked_cell(), None);
        assert_eq!(finder.notification_serial(), 1);
        assert!(finder.observe(
            &[npc("医师", 9, 1), npc("医师", 1, 2)],
            Some(Cell::new(0, 0))
        ));
        assert_eq!(finder.tracked_cell(), Some(Cell::new(1, 2)));
        assert_eq!(finder.notification_serial(), 2);
        finder.dismiss();
        finder.map_available(Some("map-d"));
        assert!(finder.searching());
        assert_eq!(finder.target_name(), Some("医师"));
        finder.reset_session();
        finder.map_available(Some("map-e"));
        assert!(!finder.observe(&[npc("医师", 2, 1)], None));
        assert_eq!(finder.target_name(), None);
    }

    #[test]
    fn map_change_keeps_new_search_instead_of_previous_route() {
        let mut finder = NpcFinder::default();
        finder.start("医师", "map-a", false, false);
        finder.observe(&[npc("医师", 4, 5)], None);
        finder.start("护士", "map-a", false, false);
        finder.map_available(Some("map-b"));
        assert_eq!(finder.target_name(), Some("护士"));
        assert_eq!(finder.tracked_cell(), None);
        assert!(!finder.observe(&[npc("医师", 4, 5)], None));
        assert!(finder.observe(&[npc("护士", 1, 2)], None));
    }
}
