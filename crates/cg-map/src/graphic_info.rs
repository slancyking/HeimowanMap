use std::collections::HashMap;

const RECORD_SIZE: usize = 40;
const AREA_EAST_OFFSET: usize = 28;
const AREA_SOUTH_OFFSET: usize = 29;
const WALK_VALUE_OFFSET: usize = 30;
const WALK_VALUE_HIGH_OFFSET: usize = 31;
const MAP_ID_OFFSET: usize = 36;
const MODERN_GRAPHIC_ID_BASE: u16 = 20_000;
const MODERN_GRAPHIC_ID_OFFSET: i32 = 200_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphicRule {
    /// The game compares `walk_word % 100` with 0 and 2.
    ///
    /// * 0 marks cells as blocked.
    /// * 2 marks cells as a higher-priority walkable override.
    /// * Every other remainder leaves the existing collision state untouched.
    pub walk_mod: u8,
    pub area_east: u8,
    pub area_south: u8,
}

impl Default for GraphicRule {
    fn default() -> Self {
        // Missing map IDs resolve to runtime GraphicInfo table slot zero.
        // In the stock client that is the first GraphicInfo_66 record.
        Self {
            walk_mod: 1,
            area_east: 1,
            area_south: 1,
        }
    }
}

impl GraphicRule {
    fn from_record(record: &[u8]) -> Self {
        let walk = u16::from_le_bytes([record[WALK_VALUE_OFFSET], record[WALK_VALUE_HIGH_OFFSET]]);
        Self {
            walk_mod: (walk % 100) as u8,
            area_east: record[AREA_EAST_OFFSET],
            area_south: record[AREA_SOUTH_OFFSET],
        }
    }

    pub fn blocks(&self) -> bool {
        self.walk_mod == 0
    }

    pub fn overrides_block(&self) -> bool {
        self.walk_mod == 2
    }
}

#[derive(Clone, Debug, Default)]
pub struct GraphicCatalog {
    rules: HashMap<i32, GraphicRule>,
    default_rule: GraphicRule,
}

impl GraphicCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_legacy(&mut self, map_id: i32, walk_value: u8, area_east: u8, area_south: u8) {
        self.rules.insert(
            map_id,
            GraphicRule {
                walk_mod: walk_value % 100,
                area_east,
                area_south,
            },
        );
    }

    pub fn insert_modern(&mut self, map_id: i32, walk_value: u8, area_east: u8, area_south: u8) {
        let key = if map_id < MODERN_GRAPHIC_ID_OFFSET {
            map_id + MODERN_GRAPHIC_ID_OFFSET
        } else {
            map_id
        };
        self.rules.insert(
            key,
            GraphicRule {
                walk_mod: walk_value % 100,
                area_east,
                area_south,
            },
        );
    }

    pub fn insert_info_bytes(&mut self, bytes: &[u8]) {
        let all = |_| true;
        self.insert_info_bytes_matching(bytes, all);
    }

    pub(crate) fn insert_info_bytes_matching(
        &mut self,
        bytes: &[u8],
        include: impl Fn(i32) -> bool,
    ) {
        for record in bytes.as_chunks::<RECORD_SIZE>().0 {
            if let Some(map_id) = map_id(record) {
                if include(map_id) {
                    // The client loads GraphicInfo files in a fixed order and the
                    // later record replaces the earlier lookup-table entry.
                    self.rules.insert(map_id, GraphicRule::from_record(record));
                }
            }
        }
    }

    pub fn rule_for_object(&self, object_id: u16) -> Option<&GraphicRule> {
        self.rule_for_normalized(normalize_map_id(object_id))
    }

    pub(crate) fn rule_for_normalized(&self, map_id: i32) -> Option<&GraphicRule> {
        self.rules.get(&map_id)
    }

    pub(crate) fn rule_or_default_for_graphic_id(&self, graphic_id: u16) -> GraphicRule {
        self.rule_for_normalized(normalize_map_id(graphic_id))
            .copied()
            .unwrap_or(self.default_rule)
    }

    pub(crate) fn set_default_from_bytes(&mut self, bytes: &[u8]) {
        if let Some(record) = bytes.get(..RECORD_SIZE) {
            self.default_rule = GraphicRule::from_record(record);
        }
    }
}

fn map_id(record: &[u8]) -> Option<i32> {
    if record.len() != RECORD_SIZE {
        return None;
    }
    let value = i32::from_le_bytes(record[MAP_ID_OFFSET..MAP_ID_OFFSET + 4].try_into().unwrap());
    (value > 0).then_some(value)
}

pub(crate) fn normalize_map_id(object_id: u16) -> i32 {
    if object_id >= MODERN_GRAPHIC_ID_BASE {
        i32::from(object_id) + MODERN_GRAPHIC_ID_OFFSET
    } else {
        i32::from(object_id)
    }
}
