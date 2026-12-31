use cg_adapter_api::Npc;
use cg_core::chinese::{normalize_npc_name, NpcNameQuery};
use cg_core::Cell;
use std::collections::HashSet;

// A diagonal step counts as one tile, as in the map's direction hints.
const NEARBY_TILES: u32 = 5;
// Continuous mode retries at any distance, but ignores brief gaps.
const MISSES_BEFORE_RETRY: u8 = 3;

enum Tracking<'a> {
    Keep,
    Retry,
    SwitchTo(&'a Npc),
}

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
    fn new(search: Search, npc: &Npc, matches: &[&Npc]) -> Self {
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
        found.remember_neighbors(matches);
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
            retry: false,
        };
        let matches = search.matches(npcs);
        Some(Self::new(search, npc, &matches))
    }

    pub fn on_map(&self, path: &str) -> bool {
        self.search.map_key.eq_ignore_ascii_case(path)
    }

    // Include partial matches so a known neighbour is not mistaken for a
    // newly spawned target when the original leaves sight at a distance.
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
            for npc in matches {
                let cell = Cell::new(npc.east, npc.south);
                if cell != self.cell && npc.model_id == self.model_id && self.same_name(npc) {
                    self.other_cells.push(cell);
                }
            }
        }
    }

    // After discovery track the full name, even for a partial search.
    fn same_name(&self, npc: &Npc) -> bool {
        self.search.query.exact
            || npc.name == self.name
            || normalize_npc_name(&npc.name) == normalize_npc_name(&self.name)
    }

    fn nearby(&self, player: Cell) -> bool {
        self.cell
            .east
            .abs_diff(player.east)
            .max(self.cell.south.abs_diff(player.south))
            <= NEARBY_TILES
    }

    pub fn refresh_marker(&mut self, npcs: &[Npc]) {
        self.refresh(&self.search.matches(npcs), true);
    }

    fn refresh_search<'a>(&mut self, matches: &[&'a Npc], player: Option<Cell>) -> Tracking<'a> {
        let nearby = player.is_some_and(|cell| self.nearby(cell));
        let had_neighbors = self.matching_count > usize::from(self.in_sight);
        self.refresh(matches, !nearby && !self.search.continuous);
        if self.in_sight {
            return Tracking::Keep;
        }
        if self.search.continuous {
            return if self.missed_reads >= MISSES_BEFORE_RETRY {
                Tracking::Retry
            } else {
                Tracking::Keep
            };
        }
        if nearby {
            return Tracking::Retry;
        }
        let Some(player) = player else {
            return Tracking::Keep;
        };
        // Keep the distant waypoint unless a new match appears. Without IDs
        // we can only tell it is new if no other match was visible before.
        matches
            .iter()
            .copied()
            .filter(|npc| {
                if npc.unit_id == 0 || self.unit_id == 0 {
                    !had_neighbors
                } else {
                    !self.other_unit_ids.contains(&npc.unit_id)
                }
            })
            .min_by_key(|npc| distance_key(npc, Some(player)))
            .map_or(Tracking::Keep, Tracking::SwitchTo)
    }

    fn refresh(&mut self, matches: &[&Npc], allow_replacement: bool) {
        self.matching_count = matches.len();
        let same_name = matches.iter().copied().filter(|npc| self.same_name(npc));
        let selected = same_name
            .clone()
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
                // A fresh search must rank all matches by the original query,
                // not silently prefer a lookalike with a different ID.
                if self.unit_id == 0 || !allow_replacement {
                    return None;
                }
                let mut replacements = same_name.filter(|npc| {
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
        self.remember_neighbors(matches);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Search {
    map_key: String,
    target_name: String,
    query: NpcNameQuery,
    continuous: bool,
    retry: bool,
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
            retry: false,
        });
        true
    }

    /// Only a new discovery can take over navigation and trigger a notification.
    pub fn observe(&mut self, npcs: &[Npc], player: Option<Cell>) -> bool {
        if let Some(mut found) = self.tracked.take() {
            let matches = found.search.matches(npcs);
            match found.refresh_search(&matches, player) {
                Tracking::Retry => {
                    self.alert_open = false;
                    // Drop the old route, but never replace a newer user query.
                    if self.search.is_none() {
                        found.search.retry = true;
                        return self.select_nearest(found.search, &matches, player);
                    }
                }
                Tracking::SwitchTo(npc) if self.search.is_none() => {
                    found.search.retry = true;
                    self.discover(found.search, npc, &matches);
                    return true;
                }
                Tracking::Keep | Tracking::SwitchTo(_) => self.tracked = Some(found),
            }
        }
        let Some(search) = self.search.take() else {
            return false;
        };
        let matches = search.matches(npcs);
        self.select_nearest(search, &matches, player)
    }

    fn select_nearest(&mut self, search: Search, matches: &[&Npc], player: Option<Cell>) -> bool {
        if let Some(&npc) = matches.iter().min_by_key(|npc| distance_key(npc, player)) {
            self.discover(search, npc, matches);
            return true;
        }
        self.search = Some(search);
        false
    }

    fn discover(&mut self, search: Search, npc: &Npc, matches: &[&Npc]) {
        self.tracked = Some(FoundNpc::new(search, npc, matches));
        self.alert_open = true;
        self.notification_serial += 1;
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

    pub fn preserves_manual_route(&self) -> bool {
        self.current_search()
            .is_some_and(|s| s.continuous || s.retry)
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
            search.retry = false;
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
    fn partial_matches_keep_the_selected_name_while_out_of_range() {
        let mut finder = NpcFinder::default();
        let player = Some(Cell::new(0, 0));
        assert!(!finder.start("　 ", "map-a", false, false));
        assert!(finder.start(" 庫管 ", "map-a", false, false));
        let others = [npc("仓库管理员助手", 1, 2), npc("倉庫管理員", 5, 2)];
        assert!(finder.observe(&others, player));
        assert_eq!(finder.found().unwrap().matching_count, 2);
        assert_eq!(finder.found().unwrap().name, "仓库管理员助手");
        let distant = Some(Cell::new(7, 2));
        assert!(!finder.observe(&[npc("仓库管理员", 2, 2)], distant));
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
        assert!(!finder.observe(&[], Some(Cell::new(9, 1))));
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
        let player = Some(Cell::new(0, 8));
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
    fn default_search_keeps_distant_position_until_within_five_steps() {
        let mut finder = NpcFinder::default();
        finder.start("巡逻守卫", "map-a", true, false);
        let far = Some(Cell::new(2, 7));
        assert!(finder.observe(&[guard(1, 8)], far));
        for _ in 0..5 {
            assert!(!finder.observe(&[], far));
            assert_eq!(finder.tracked_cell(), Some(Cell::new(8, 2)));
            assert!(!finder.found().unwrap().in_sight);
        }
        // Five diagonal steps from the last known tile count as nearby.
        let near = Some(Cell::new(3, 7));
        assert!(!finder.observe(&[], near));
        assert!(finder.searching() && finder.exact() && !finder.continuous());
        assert!(finder.found().is_none() && finder.tracked_cell().is_none());
        assert!(!finder.observe(&[npc("巡逻守卫队长", 4, 7)], near));
        assert!(finder.observe(&[guard(42, 4)], near));
        assert_eq!(finder.visible_cell(), Some(Cell::new(4, 2)));
        assert_eq!(finder.notification_serial(), 2);
    }

    #[test]
    fn distant_waypoint_yields_to_a_new_keyword_match_but_not_a_known_neighbor() {
        let mut finder = NpcFinder::default();
        let player = Some(Cell::new(0, 0));
        finder.start("守卫", "map-a", false, false);
        assert!(finder.observe(&[guard(1, 7), guard(2, 9)], player));
        assert!(!finder.observe(&[], player));
        assert!(!finder.observe(&[guard(2, 1)], player));
        assert_eq!(finder.tracked_cell(), Some(Cell::new(7, 2)));
        let new_unit = Npc {
            unit_id: 3,
            model_id: 42,
            ..npc("北门守卫", 4, 2)
        };
        assert!(finder.observe(&[guard(2, 1), new_unit], player));
        assert_eq!(finder.visible_cell(), Some(Cell::new(4, 2)));
        assert_eq!(finder.notification_serial(), 2);
    }

    #[test]
    fn nearby_loss_reuses_the_original_query_on_the_same_read() {
        let mut finder = NpcFinder::default();
        let player = Some(Cell::new(0, 0));
        finder.start("守卫", "map-a", false, false);
        assert!(finder.observe(&[guard(1, 3)], player));
        finder.dismiss();
        // A new matching name must not distract from a still-visible unit.
        assert!(!finder.observe(&[guard(1, 4), npc("北门守卫", 1, 1)], player));
        assert_eq!(finder.visible_cell(), Some(Cell::new(4, 2)));
        // Even a unique lookalike must not outrank a closer partial match.
        assert!(finder.observe(&[guard(2, 7), npc("北門守衛", 1, 1)], player));
        assert_eq!(finder.target_name(), Some("守卫"));
        assert_eq!(finder.found().unwrap().name, "北門守衛");
        assert_eq!(finder.found().unwrap().matching_count, 2);
        assert!(!finder.observe(&[npc("北門守衛", 1, 1)], player));
        assert_eq!(finder.notification_serial(), 2);
    }

    #[test]
    fn nearby_loss_releases_old_target_without_replacing_new_query() {
        let mut finder = NpcFinder::default();
        let player = Some(Cell::new(0, 0));
        finder.start("守卫", "map-a", false, false);
        assert!(finder.observe(&[guard(1, 2)], player));
        finder.start("商人", "map-a", true, false);
        assert!(!finder.observe(&[guard(2, 2)], player));
        assert!(finder.tracked_cell().is_none());
        assert_eq!(finder.target_name(), Some("商人"));
        assert!(finder.observe(&[npc("商人", 1, 1)], player));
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
