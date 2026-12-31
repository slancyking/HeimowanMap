//! Client-neutral runtime entities projected onto the shared map model.

use cg_core::Cell;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroundItem {
    pub name: String,
    pub cell: Cell,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Npc {
    pub east: i32,
    pub south: i32,
    pub name: String,
    pub unit_id: i32,
    pub model_id: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Portal {
    pub east: i32,
    pub south: i32,
    pub unit_id: i32,
    pub model_id: i32,
}
