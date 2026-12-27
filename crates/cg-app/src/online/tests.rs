use super::*;

#[test]
fn sharing_requires_consent_and_a_valid_endpoint_and_channel() {
    let mut online = Online::default();
    assert!(!online.enabled());
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "一线"));
    for url in [
        "http://localhost",
        "ws://map.example.org",
        "wss://user@example.org",
        "wss://example.org/?token=1",
        "wss://example.org/other",
    ] {
        assert!(endpoint(url).is_none(), "{url}");
    }
    assert_eq!(
        endpoint("ws://127.0.0.1:8080").unwrap(),
        "ws://127.0.0.1:8080/v1/maze/sync"
    );
    let mut config = ShareConfig {
        endpoint: "wss://map.example.org".into(),
        mode: ShareMode::Join,
        ..Default::default()
    };
    assert!(online.configure(Some(config.clone())).is_none());
    config.server = " 一区 ".into();
    assert!(online.configure(Some(config.clone())).is_none());
    config.invitation = Uuid::nil().to_string();
    assert_eq!(
        online.configure(Some(config)).unwrap(),
        ("wss://map.example.org/v1/maze/sync".into(), "一区".into())
    );
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::BlueCg, ""));
    assert!(!online.prepare("map/0/3.dat", ClientKind::BlueCg, "一线"));
    assert!(online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "一线"));
    online.configure(None);
    assert!(!online.enabled());
}

fn sample() -> MazeSample {
    MazeSample {
        profile: ClientKind::BlueCg,
        map: "1/2/3".into(),
        mode: "flags".into(),
        width: 3,
        height: 2,
        cells: ".?????".into(),
        explored: vec![true, true, false, false, false, false],
    }
}

#[test]
fn only_unexplored_cells_are_tinted_and_local_evidence_is_unchanged() {
    let local = sample();
    let mut remote = sample();
    remote.cells = ".D.#UD".into();
    let pixels = MapPixels {
        width: 3,
        height: 2,
        rgba: vec![7; 24],
    };
    for dark in [false, true] {
        let theme = Theme::for_dark_mode(dark);
        let layer = Layer::build(&local, &remote, &pixels, dark, 3).unwrap();
        assert_eq!(layer.count, 4);
        assert_eq!(layer.pixels.pixel(0, 0), [7; 4]);
        assert_eq!(layer.pixels.pixel(1, 0), [7; 4]);
        assert_eq!(layer.pixels.pixel(2, 0), theme.shared_road().to_array());
        assert_eq!(layer.pixels.pixel(0, 1), theme.shared_wall().to_array());
        assert_eq!(layer.stairs.len(), 2);
        assert_eq!(layer.stairs[0].kind, MarkerKind::StairUp);
        assert_eq!(layer.stairs[1].kind, MarkerKind::StairDown);
        assert!(!layer.shared(Cell::new(1, 0)));
        assert!(layer.shared(Cell::new(2, 1)));
    }
    assert_eq!(pixels.rgba, vec![7; 24]);
    let wire = serde_json::to_value(local).unwrap();
    assert!(wire.get("explored").is_none());
    assert_eq!(wire["cells"], ".?????");
}

#[test]
fn stale_or_invalid_snapshots_are_never_drawn() {
    let local = sample();
    let pixels = MapPixels {
        width: 3,
        height: 2,
        rgba: vec![0; 24],
    };
    let mut remote = sample();
    for cells in ["#?????", ".????", ".????!", ".??????"] {
        remote.cells = cells.into();
        assert!(Layer::build(&local, &remote, &pixels, false, 1).is_none());
    }
    remote.cells = ".????D".into();
    remote.map = "1/2/4".into();
    assert!(Layer::build(&local, &remote, &pixels, false, 1).is_none());
}
