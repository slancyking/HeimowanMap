//! Keep the last sent native map independent from the shared revision chain.
use super::Report;
use crate::maze::MazeSample;
use crate::online::{same_layout, valid_grid};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

pub(super) const LIMIT: usize = 8192;
type Changes = Vec<(usize, char)>;

pub(super) fn known(cell: char) -> bool {
    matches!(cell, '.' | '#' | 'U' | 'D' | 'J')
}

pub(super) enum Observation {
    Covered,
    Upload,
    Recheck,
}

/// The shared map is only a predicate. The next wire delta is still computed
/// from the last upload, never from a shared or previously suppressed map.
pub(super) fn classify(
    observed: &MazeSample,
    next: &MazeSample,
    shared: &MazeSample,
) -> Observation {
    if !same_layout(observed, next) || !same_layout(next, shared) {
        return Observation::Recheck;
    }
    let mut added = false;
    let mut covered = true;
    for (index, (old, new)) in observed.cells.bytes().zip(next.cells.bytes()).enumerate() {
        if old != new {
            if old != b'?' || !known(new as char) {
                return Observation::Recheck;
            }
            added = true;
        }
        if new != b'?' && shared.cells.as_bytes()[index] != new {
            covered = false;
        }
        // Some locally explored special cells are intentionally encoded as '?'.
        if observed.explored.get(index) == Some(&true) && next.explored.get(index) != Some(&true) {
            return Observation::Recheck;
        }
    }
    if added && covered {
        Observation::Covered
    } else {
        Observation::Upload
    }
}

#[derive(Serialize)]
struct Upload {
    seq: u64,
    instance: Uuid,
    base_seq: u64,
    changes: Changes,
}

fn additions(old: &MazeSample, new: &MazeSample) -> Option<Changes> {
    if !same_layout(old, new) {
        return None;
    }
    let mut changes = Vec::new();
    for (i, (a, b)) in old.cells.bytes().zip(new.cells.bytes()).enumerate() {
        if a == b {
            continue;
        }
        if a != b'?' || !known(b as char) || changes.len() == LIMIT {
            return None;
        }
        changes.push((i, b as char));
    }
    // A forced reread with identical evidence is meaningful to the server.
    (!changes.is_empty()).then_some(changes)
}

pub(super) fn update(
    enabled: bool,
    instance: Option<Uuid>,
    seq: u64,
    previous: &MazeSample,
    current: &MazeSample,
) -> (String, usize) {
    let full = || serde_json::json!({"seq":seq,"instance":instance,"sample":current}).to_string();
    if let (true, Some(instance)) = (enabled, instance) {
        if let Some(changes) = additions(previous, current) {
            let count = changes.len();
            let delta = serde_json::to_string(&Upload {
                seq,
                instance,
                base_seq: seq - 1,
                changes,
            })
            .expect("ASCII maze changes serialize");
            // Avoid serializing the whole grid for a small delta.
            if delta.len() < current.cells.len() {
                return (delta, count);
            }
            let whole = full();
            return if delta.len() < whole.len() {
                (delta, count)
            } else {
                (whole, 0)
            };
        }
    }
    (full(), 0)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Delta {
    pub(super) instance: Uuid,
    pub(super) generation: u64,
    pub(super) base: u64,
    pub(super) revision: u64,
    pub(super) changes: Changes,
}

impl Delta {
    pub(super) fn apply(
        self,
        report: &mut Report,
        native: &MazeSample,
    ) -> Result<usize, &'static str> {
        let baseline = report.grid.as_ref().ok_or("missing_baseline")?;
        if report.instance != Some(self.instance)
            || self.generation != report.generation
            || self.base != report.revision
            || self.revision <= self.base
        {
            return Err("wrong_revision");
        }
        let count = self.changes.len();
        if !(1..=LIMIT).contains(&count) || !same_layout(native, baseline) {
            return Err("invalid_layout_or_count");
        }
        // Apply only to a private copy. A malformed suffix cannot mutate earlier
        // reports (including those still being painted) or the outgoing sample.
        let mut cells = baseline.cells.as_bytes().to_owned();
        let mut previous = None;
        for (index, value) in self.changes {
            if previous.is_some_and(|last| index <= last)
                || cells.get(index) != Some(&b'?')
                || !known(value)
            {
                return Err("invalid_change");
            }
            cells[index] = value as u8;
            previous = Some(index);
        }
        let grid = MazeSample {
            cells: String::from_utf8(cells).map_err(|_| "invalid_cell")?,
            profile: baseline.profile,
            mode: baseline.mode.clone(),
            map: baseline.map.clone(),
            width: baseline.width,
            height: baseline.height,
            explored: Vec::new(),
        };
        if !valid_grid(native, &grid) {
            return Err("invalid_grid");
        }
        report.grid = Some(Arc::new(grid));
        report.revision = self.revision;
        Ok(count)
    }
}
