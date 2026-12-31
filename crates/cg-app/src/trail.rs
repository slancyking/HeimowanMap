//! Per-map walking history for the current character. Not used for pathfinding or sharing.
use cg_core::Cell;
use cg_game::identity::Identity;
use cg_ui::view_model::TrailView;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Default)]
pub struct WalkTrail {
    pub recording: bool,
    pub hidden: bool,
    maps: HashMap<String, MapTrail>,
    identity: Identity,
    current: String,
    last: Option<Cell>,
}

#[derive(Default)]
struct MapTrail {
    steps: usize,
    segments: Arc<Vec<[Cell; 2]>>,
    seen: HashSet<[Cell; 2]>,
}

impl WalkTrail {
    pub fn view(&self) -> TrailView {
        let map = self.maps.get(&self.current);
        TrailView {
            recording: self.recording,
            hidden: self.hidden,
            steps: map.map_or(0, |m| m.steps),
            segments: map.map(|m| m.segments.clone()).unwrap_or_default(),
            map_count: self.maps.len(),
        }
    }

    pub fn clear_current(&mut self) {
        self.maps.remove(&self.current);
        self.interrupt();
    }

    pub fn interrupt(&mut self) {
        self.last = None;
    }

    pub fn observe(&mut self, path: &str, identity: &Identity, player: Option<Cell>) {
        if !self.recording && self.maps.is_empty() {
            return;
        }
        if !self.current.eq_ignore_ascii_case(path) {
            self.current = path.to_ascii_lowercase();
            self.interrupt();
        }
        if self.identity != *identity {
            // Briefly missing identity fields during battle are not a switch.
            if (identity.character_name.is_empty() && !self.identity.character_name.is_empty())
                || (identity.line_name.is_empty() && !self.identity.line_name.is_empty())
            {
                self.interrupt();
                return;
            }
            self.maps.clear();
            self.identity.clone_from(identity);
            self.interrupt();
        }
        if !self.recording {
            return;
        }
        let previous = std::mem::replace(&mut self.last, player);
        let (Some(from), Some(to)) = (previous, player) else {
            return;
        };
        // Do not invent intermediate tiles across teleports or missing reads.
        if from
            .east
            .abs_diff(to.east)
            .max(from.south.abs_diff(to.south))
            != 1
        {
            return;
        }
        let map = match self.maps.get_mut(&self.current) {
            Some(map) => map,
            None => self.maps.entry(self.current.clone()).or_default(),
        };
        map.steps += 1;
        // Walking back over an edge does not darken it or grow the drawing.
        if map.seen.insert([from.min(to), from.max(to)]) {
            Arc::make_mut(&mut map.segments).push([from, to]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returning_to_a_map_restores_its_own_trail_and_clear_only_affects_that_map() {
        let mut trail = WalkTrail {
            recording: true,
            ..Default::default()
        };
        let who = Identity::default();
        let a = Cell::new(3, 2);
        let b = Cell::new(4, 3);
        let c = Cell::new(5, 3);
        let d = Cell::new(6, 3);
        trail.observe("A", &who, Some(a));
        trail.observe("A", &who, Some(b));
        let before = trail.view();
        trail.observe("B", &who, Some(c));
        assert_eq!(trail.view().steps, 0);
        trail.observe("B", &who, Some(d));
        trail.observe("a", &who, Some(c));
        assert_eq!(trail.view().map_count, 2);
        assert!(Arc::ptr_eq(&before.segments, &trail.view().segments));
        trail.observe("a", &who, Some(d));
        assert_eq!(*trail.view().segments, [[a, b], [c, d]]);
        assert_eq!(*before.segments, [[a, b]]);
        trail.clear_current();
        assert!(trail.view().segments.is_empty() && trail.recording);
        trail.observe("B", &who, Some(b));
        assert_eq!(trail.view().map_count, 1);
        assert_eq!(*trail.view().segments, [[c, d]]);
    }

    #[test]
    fn trail_skips_idle_samples_gaps_and_teleports_and_deduplicates_return_steps() {
        let mut trail = WalkTrail {
            recording: true,
            ..Default::default()
        };
        let who = Identity {
            character_name: "甲".into(),
            line_name: "1".into(),
        };
        for x in [
            Some(1),
            Some(1),
            Some(2),
            Some(1),
            None,
            Some(2),
            Some(12),
            Some(13),
        ] {
            trail.observe("A", &who, x.map(|x| Cell::new(x, 2)));
        }
        assert_eq!(trail.view().steps, 3);
        assert_eq!(trail.view().segments.len(), 2);
        trail.observe("A", &Identity::default(), None);
        trail.observe("A", &who, Some(Cell::new(14, 2)));
        assert_eq!(trail.view().steps, 3);
        let other = Identity {
            character_name: "乙".into(),
            ..who
        };
        trail.observe("A", &other, Some(Cell::new(15, 2)));
        assert_eq!(trail.view().map_count, 0);
        assert!(trail.view().segments.is_empty());
    }
}
