//! Versioned, process-independent map directories and point-of-interest data.

pub mod annotation;
pub mod catalog;
pub mod gathering;
pub mod marker_package;

pub use annotation::{
    normalize_map_key as normalize_annotation_map_key, AnnotationKind, AnnotationScheme,
    AnnotationSchemeMap, AnnotationSchemeOrigin, AnnotationStore, MapAnnotation, MapRoute,
    RouteDirection, RouteStyle, PERSONAL_SCHEME_ID,
};
pub use catalog::{
    is_fixed_map_path, is_runtime_map_path, LearnedMap, LearnedMapStore, MapBinding, MapCatalog,
    MapEntry, BLUECG_PROFILE, MAINLAND_CLASSIC_PROFILE,
};
pub use gathering::{
    CoordinatePrecision, GatheringItem, GatheringLibrary, GatheringLocation, GatheringMarker,
    GatheringPack, GatheringSkill, GatheringSource, MarkerOrigin, NavigationRejection,
    PersonalLocationStore,
};
pub use marker_package::{
    MarkerPackage, MarkerPackageMap, MarkerPackageMarker, MarkerPackageRoute,
    MARKER_PACKAGE_FORMAT, MARKER_PACKAGE_SCHEMA_VERSION,
};
