use cg_core::Cell;
use cg_guide::{
    AnnotationKind, MarkerPackage, MarkerPackageMap, MarkerPackageMarker, MarkerPackageRoute,
    RouteDirection, RouteStyle, MARKER_PACKAGE_FORMAT, MARKER_PACKAGE_SCHEMA_VERSION,
};

fn sample() -> MarkerPackage {
    MarkerPackage {
        format: MARKER_PACKAGE_FORMAT.into(),
        schema_version: MARKER_PACKAGE_SCHEMA_VERSION,
        name: "任务 A".into(),
        maps: vec![MarkerPackageMap {
            map_id: Some("bluecg:map/0/59500.dat".into()),
            map_key: r"map\0\59500.dat".into(),
            map_name: "盖雷布伦森林".into(),
            markers: vec![MarkerPackageMarker {
                kind: AnnotationKind::SpecialEvent,
                cell: Cell::new(22, 65),
                name: "任务 A 起点".into(),
                note: "先与守卫对话".into(),
            }],
            routes: vec![MarkerPackageRoute {
                name: "森林推荐走法".into(),
                note: "沿左侧走".into(),
                waypoints: vec![Cell::new(10, 10), Cell::new(12, 11), Cell::new(20, 18)],
                direction: RouteDirection::Forward,
                style: RouteStyle::Recommended,
                visible: true,
            }],
        }],
    }
}

#[test]
fn marker_scheme_round_trips_as_a_portable_json_file() {
    let package = sample();
    let text = package.to_json().unwrap();
    assert!(!text.contains("\"map_key\"") || text.contains("59500.dat"));
    assert_eq!(MarkerPackage::parse(&text).unwrap(), package);

    let forum_post = format!("复制下面这段到工具里：\n```json\n{text}\n```\n欢迎补充坐标");
    assert_eq!(MarkerPackage::parse(&forum_post).unwrap(), package);
}

#[test]
fn malformed_or_hostile_marker_schemes_are_rejected() {
    let mut package = sample();
    package.format = "something-else".into();
    assert!(package.validate().is_err());

    let mut package = sample();
    package.maps[0].markers[0].cell = Cell::new(-1, 0);
    assert!(package.validate().is_err());

    let mut package = sample();
    package.maps.push(package.maps[0].clone());
    assert!(package.validate().is_err());

    let mut package = sample();
    package.name = "   ".into();
    assert!(package.validate().is_err());
}

#[test]
fn version_one_marker_packages_without_routes_still_import() {
    let json = r#"{
      "format":"heimowan-map-markers", "schema_version":1, "name":"旧方案",
      "maps":[{"map_key":"map\\0\\1.dat","markers":[
        {"kind":"npc","cell":{"east":2,"south":3},"name":"旧标记"}
      ]}]
    }"#;
    let package = MarkerPackage::parse(json).unwrap();
    assert_eq!(package.schema_version, 1);
    assert!(package.maps[0].routes.is_empty());
    assert_eq!(package.maps[0].markers.len(), 1);
}
