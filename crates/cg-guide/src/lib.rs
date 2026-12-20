//! Versioned, process-independent map directories and point-of-interest data.

pub mod annotation;
pub mod catalog;
pub mod gathering;

pub use annotation::{AnnotationKind, AnnotationStore, MapAnnotation};
pub use catalog::{
    is_fixed_map_path, is_runtime_map_path, LearnedMap, LearnedMapStore, MapBinding, MapCatalog,
    MapEntry,
};
pub use gathering::{
    CoordinatePrecision, GatheringItem, GatheringLibrary, GatheringLocation, GatheringMarker,
    GatheringPack, GatheringSkill, GatheringSource, MarkerOrigin, NavigationRejection,
    PersonalLocationStore,
};
