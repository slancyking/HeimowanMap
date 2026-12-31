//! Verified BlueCG address layout for the December 2026 client build.

// The map unit links directly to its 32-bit display actor. The first
// coordinate pair on the actor can lag by a step while walking.
pub(crate) mod actor {
    pub const UNIT_POINTER: usize = 0x11c;
    pub const FLAGS: usize = 0x24;
    pub const NAME: usize = 0xc4;
    pub const EAST: usize = 0x204;
    pub const SOUTH: usize = 0x214;
    pub const MODEL: usize = 0x2a8;
    pub const BASE_MODEL: usize = 0x2ac;
    pub const READ_SIZE: usize = BASE_MODEL + 4;
}

#[derive(Clone, Copy, Debug)]
pub struct MapUnitLayout {
    pub record_size: usize,
    pub max_records: usize,
    pub valid_offset: usize,
    pub type_offset: usize,
    pub unit_id_offset: usize,
    pub model_id_offset: usize,
    pub east_key_a_offset: usize,
    pub east_key_b_offset: usize,
    pub south_key_a_offset: usize,
    pub south_key_b_offset: usize,
    pub name_offset: usize,
    pub name_length: usize,
    pub item_name_offset: usize,
    pub item_type: i16,
    pub item_flag: i16,
    pub flags_offset: usize,
    pub player_type: i16,
    pub npc_flag: i16,
}

#[derive(Clone, Copy, Debug)]
pub struct BlueCgProfile {
    pub image_base: usize,
    pub map_name_address: usize,
    pub player_east_address: usize,
    pub player_south_address: usize,
    pub map_floor_address: usize,
    pub map_sub_address: usize,
    pub map_id_address: usize,
    pub collision_mode_address: usize,
    pub character_name_address: usize,
    pub character_name_length: usize,
    pub line_name_address: usize,
    pub line_name_length: usize,
    pub map_unit_table_address: usize,
    pub map_unit_record_size: usize,
    pub map_unit_max_records: usize,
    pub map_unit: MapUnitLayout,
}

pub const BLUECG: BlueCgProfile = BlueCgProfile {
    image_base: 0x0040_0000,
    map_name_address: 0x0095_C870,
    player_east_address: 0x0095_C88C,
    player_south_address: 0x0095_C890,
    map_floor_address: 0x0092_A21C,
    map_sub_address: 0x0096_1F74,
    map_id_address: 0x0097_0430,
    collision_mode_address: 0x0095_C8A8,
    character_name_address: 0x00F4_C3F8,
    character_name_length: 50,
    line_name_address: 0x005E_8670,
    line_name_length: 48,
    map_unit_table_address: 0x0059_91F8,
    map_unit_record_size: 0x13C,
    map_unit_max_records: 512,
    map_unit: MapUnitLayout {
        record_size: 0x13C,
        max_records: 512,
        valid_offset: 0,
        type_offset: 2,
        unit_id_offset: 4,
        model_id_offset: 8,
        east_key_a_offset: 16,
        east_key_b_offset: 20,
        south_key_a_offset: 32,
        south_key_b_offset: 36,
        name_offset: 84,
        name_length: 17,
        item_name_offset: 201,
        item_type: 2,
        item_flag: 0x0400,
        flags_offset: 276,
        player_type: 8,
        npc_flag: 0x1000,
    },
};
