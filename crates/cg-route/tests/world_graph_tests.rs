use cg_core::Cell;
use cg_map::TeleportGroup;
use cg_route::{map_graph_id_from_key, MapNodeKind, WorldMapGraph};

fn teleport_group(cells: &[Cell]) -> TeleportGroup {
    TeleportGroup {
        anchor: cells[0],
        cells: cells.to_vec(),
        center: [0.0, 0.0],
        name: None,
        destination_maps: Vec::new(),
    }
}

#[test]
fn bundled_bluecg_graph_keeps_the_archived_nodes_and_directed_edges() {
    let graph = WorldMapGraph::bundled();
    assert_eq!(graph.profile(), "bluecg");
    assert_eq!(graph.source(), "BlueCG Pocket public static map JSON");
    assert_eq!(graph.observed_at(), "2026-12-25T09:48:17.164Z");
    assert_eq!(graph.nodes().len(), 4_211);
    assert_eq!(graph.edges().len(), 7_918);
    assert_eq!(
        graph
            .nodes()
            .iter()
            .filter(|node| node.kind == MapNodeKind::Travel)
            .count(),
        4_147
    );
    assert_eq!(
        graph
            .nodes()
            .iter()
            .filter(|node| node.kind == MapNodeKind::Room)
            .count(),
        63
    );
    assert_eq!(
        graph
            .nodes()
            .iter()
            .filter(|node| node.kind == MapNodeKind::Direct)
            .count(),
        1
    );
    let ambiguous: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| edge.target.is_none())
        .collect();
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].from, 33_000);
    assert_eq!(ambiguous[0].cell, Cell::new(298, 405));
    assert_eq!(ambiguous[0].label.as_deref(), Some("南恰拉山第1通路"));
    assert!(ambiguous[0].evidence.has_alternative());
    assert_eq!(
        graph
            .edges()
            .iter()
            .filter(|edge| edge.target == Some(edge.from))
            .count(),
        1_067
    );
}

#[test]
fn bundled_graph_preserves_caution_and_alternative_evidence() {
    let graph = WorldMapGraph::bundled();
    let cautious = graph
        .outgoing(400)
        .find(|edge| edge.cell == Cell::new(135, 333) && edge.target == Some(16_510))
        .expect("cautious entrance edge");
    assert!(cautious.evidence.has_map_json());
    assert!(cautious.evidence.has_caution());
    assert!(!cautious.evidence.has_corridors());

    let alternative = graph
        .outgoing(15_542)
        .find(|edge| edge.cell == Cell::new(16, 26) && edge.target == Some(100))
        .expect("alternative entrance edge");
    assert!(alternative.evidence.has_map_json());
    assert!(alternative.evidence.has_alternative());
    assert_eq!(alternative.label.as_deref(), Some("芙蕾雅"));
}

#[test]
fn teleport_clusters_receive_destination_names_from_their_own_cells() {
    let graph = WorldMapGraph::bundled();
    let mut groups = vec![
        teleport_group(&[Cell::new(22, 87), Cell::new(22, 88), Cell::new(22, 89)]),
        teleport_group(&[Cell::new(61, 63)]),
        teleport_group(&[Cell::new(1, 1)]),
        // A synthetic mixed cluster verifies deterministic multi-target naming.
        teleport_group(&[Cell::new(22, 87), Cell::new(61, 63)]),
    ];

    let named = graph.name_teleports(1_000, &mut groups);

    assert_eq!(named, 3);
    assert_eq!(groups[0].name.as_deref(), Some("芙蕾雅"));
    assert_eq!(groups[0].destination_maps, vec![100]);
    assert_eq!(groups[1].name.as_deref(), Some("倉庫內部"));
    assert_eq!(groups[1].destination_maps, vec![21_501]);
    assert_eq!(groups[2].name, None);
    assert!(groups[2].destination_maps.is_empty());
    assert_eq!(groups[3].name.as_deref(), Some("倉庫內部 / 芙蕾雅"));
    assert_eq!(groups[3].destination_maps, vec![100, 21_501]);
    assert_eq!(graph.name_teleports(999_999, &mut groups), 0);
    assert_eq!(groups[0].name.as_deref(), Some("芙蕾雅"));
}

#[test]
fn exits_between_retains_directed_cells_and_ignores_same_map_warps() {
    let graph = WorldMapGraph::from_json(
        r#"{
          "schema_version": 1,
          "profile": "bluecg",
          "source": "fixture",
          "observed_at": "2026-01-01T00:00:00Z",
          "nodes": [
            {"id":1,"name":"A","kind":"travel","w":10,"h":10,"pages":1},
            {"id":2,"name":"B","kind":"travel","w":10,"h":10,"pages":1},
            {"id":3,"name":"C","kind":"room","w":10,"h":10,"pages":1},
            {"id":4,"name":"D","kind":"direct","w":10,"h":10,"pages":1}
          ],
          "edges": [
            [1,0,0,4,2],
            [1,1,1,4,1],
            [1,2,2,-1,4,"未知目标"],
            [1,3,3,1,1],
            [2,0,0,1,1]
          ]
        }"#,
    )
    .expect("synthetic graph");

    let exits: Vec<_> = graph.exits_between(1, 4).collect();
    assert_eq!(exits.len(), 2);
    assert_eq!(exits[0].cell, Cell::new(0, 0));
    assert!(exits[0].evidence.has_corridors());
    assert_eq!(exits[1].cell, Cell::new(1, 1));
    assert!(exits[1].evidence.has_map_json());
    assert_eq!(graph.exits_between(2, 1).count(), 1);
    assert_eq!(graph.exits_between(4, 1).count(), 0);
    assert_eq!(graph.exits_between(1, 1).count(), 0);
}

#[test]
#[cfg(not(feature = "bundled-bluecg-static-data"))]
fn bundled_graph_is_empty_when_bluecg_static_data_is_disabled() {
    let graph = WorldMapGraph::bundled();
    assert!(graph.nodes().is_empty());
    assert!(graph.edges().is_empty());
    assert_eq!(graph.outgoing(1_000).count(), 0);
}

#[test]
fn parser_rejects_wrong_profile_schema_and_unknown_references() {
    let wrong_profile = r#"{"schema_version":1,"profile":"mainland-classic-3000","source":"x","observed_at":"x","nodes":[],"edges":[]}"#;
    assert!(WorldMapGraph::from_json(wrong_profile).is_err());
    let wrong_schema = r#"{"schema_version":2,"profile":"bluecg","source":"x","observed_at":"x","nodes":[],"edges":[]}"#;
    assert!(WorldMapGraph::from_json(wrong_schema).is_err());
    let bad_target = r#"{"schema_version":1,"profile":"bluecg","source":"x","observed_at":"x","nodes":[{"id":1,"name":"A","kind":"travel","w":1,"h":1,"pages":1}],"edges":[[1,0,0,2,1]]}"#;
    assert!(WorldMapGraph::from_json(bad_target).is_err());
}

#[test]
fn map_ids_are_extracted_from_runtime_and_catalog_keys() {
    assert_eq!(map_graph_id_from_key("map\\0\\1000.dat"), Some(1_000));
    assert_eq!(map_graph_id_from_key("map/0/15000.DAT"), Some(15_000));
    assert_eq!(
        map_graph_id_from_key("bluecg:map/0/59500.dat"),
        Some(59_500)
    );
    assert_eq!(map_graph_id_from_key("map\\1\\1\\18.dat"), None);
    assert_eq!(map_graph_id_from_key("bluecg:map/1/0/1000.dat"), None);
    assert_eq!(map_graph_id_from_key("other:map/0/1000.dat"), None);
    assert_eq!(map_graph_id_from_key("bluecg:pocket/town"), None);
    assert_eq!(map_graph_id_from_key("map/0/abc.dat"), None);
}
