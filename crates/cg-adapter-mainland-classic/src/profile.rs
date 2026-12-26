//! Read-only state locations verified against the 2024 mainland nostalgic
//! client `cg_se_3000.exe`, file version 3.0.0.1988.
//!
//! The executable is protected and rewrites its PE header after launch. These
//! values are RVAs in the expanded image at its fixed `0x00400000` module base.
//! They were checked across process restarts and against movement in a live
//! session. Only state fields with a matching behavioral check belong here.

use cg_adapter_api::identity::ClientTextEncoding;
use cg_core::CollisionMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MainlandClassicProfile {
    pub image_base: usize,
    pub map_name_address: usize,
    pub map_name_length: usize,
    /// Floor/directory selector beside the map id. Zero selects `map\0`.
    pub map_floor_address: usize,
    /// Subdirectory used when `map_floor_address` is non-zero.
    pub map_sub_address: usize,
    pub map_id_address: usize,
    pub player_east_fixed_address: usize,
    pub player_south_fixed_address: usize,
    pub character_name_address: usize,
    pub character_name_length: usize,
    pub text_encoding: ClientTextEncoding,
    pub collision_mode: CollisionMode,
}

pub const MAINLAND_CLASSIC_3000: MainlandClassicProfile = MainlandClassicProfile {
    image_base: 0x0040_0000,
    map_name_address: 0x00AA_8770,
    map_name_length: 32,
    // The words are stored sub first, floor second. Checked against both map
    // locations: generated "奇怪的洞窟地下2楼" held sub=1, floor=1, id=18
    // and resolved to map\1\1\18.dat; installed "阿鲁巴斯实验所 0楼" held
    // sub=1, floor=0, id=15505 and resolved to map\0\15505.dat.
    map_floor_address: 0x00AA_8790,
    map_sub_address: 0x00AA_878C,
    map_id_address: 0x00AA_8794,
    // Continuous world coordinates, in 1/64-cell units. They are the same
    // values the client interpolates while a character walks.
    player_east_fixed_address: 0x00AA_87C8,
    player_south_fixed_address: 0x00AA_87CC,
    character_name_address: 0x00ED_4028,
    character_name_length: 50,
    text_encoding: ClientTextEncoding::Gbk,
    collision_mode: CollisionMode::GraphicInfo,
};
