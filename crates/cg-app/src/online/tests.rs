use super::*;
use cg_map::MarkerKind;

mod delta;

#[test]
fn sharing_requires_consent_and_a_valid_endpoint_and_channel() {
    let mut online = Online::default();
    assert!(!online.enabled());
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "露比 I"));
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
    let config = ShareConfig {
        endpoint: "wss://map.example.org".into(),
        ..Default::default()
    };
    assert_eq!(
        online.configure(Some(config)).unwrap(),
        "wss://map.example.org/v1/maze/sync"
    );
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::BlueCg, ""));
    assert!(online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "露比"));
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::MainlandClassic3000, "露比"));
    assert!(!online.prepare("map/0/3.dat", ClientKind::BlueCg, "露比 I"));
    assert!(online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "露比 I"));
    online.set_character("甲");
    assert_eq!(online.character, "甲");
    online.set_character("污染\n名字");
    assert!(online.character.is_empty());
    online.configure(None);
    assert!(!online.enabled());
}

#[test]
fn manual_line_only_fills_missing_data_for_the_current_realm() {
    let mut online = Online::default();
    online
        .configure(Some(ShareConfig {
            endpoint: "ws://localhost:8080".into(),
            fallback_line: "雙子座 II".into(),
        }))
        .unwrap();
    assert_eq!(online.channel(""), Channel::parse("双子 II"));
    assert_eq!(online.channel("双子"), Channel::parse("双子 II"));
    assert!(!online.channel("狮子座").complete());
    assert!(online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "露比 I"));
    assert_eq!(online.channel("露比 I"), Channel::parse("露比 I"));
    assert!(!online.channel("").complete());
}

fn terrain() -> Arc<TerrainMap> {
    Arc::new(TerrainMap::from_kinds(
        3,
        2,
        vec![
            CellKind::Walkable,
            CellKind::Wall,
            CellKind::Unexplored,
            CellKind::Unexplored,
            CellKind::Unexplored,
            CellKind::Unexplored,
        ],
    ))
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
fn stalled_handshake_does_not_block_refresh_or_cancel() {
    use std::io::Read;
    use std::net::TcpListener;

    // Accept TCP but never answer the WebSocket upgrade. A synchronous connect
    // would wait for the eight-second deadline and miss the UI progress signal.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}", listener.local_addr().unwrap());
    let (progress, events) = std::sync::mpsc::channel();
    let (resume, start_frames) = std::sync::mpsc::channel();
    let ui = std::thread::spawn(move || {
        let mut online = Online::default();
        online
            .configure(Some(ShareConfig {
                endpoint,
                ..Default::default()
            }))
            .unwrap();
        online.sample("露比 I", sample());
        progress.send(()).unwrap();
        start_frames.recv_timeout(Duration::from_secs(5)).unwrap();
        let pixels = Arc::new(MapPixels {
            width: 3,
            height: 2,
            rgba: vec![7; 24],
        });
        let mut revision = 1;
        for _ in 0..100 {
            online.refresh(&pixels, &terrain(), 1, false, &mut revision);
            assert!(online.layer.is_none());
            assert!(!online.composing());
        }
        online.configure(None);
        progress.send(()).unwrap();
    });
    let limit = Duration::from_secs(2);
    events.recv_timeout(limit).unwrap();
    listener.set_nonblocking(true).unwrap();
    let started = Instant::now();
    let mut peer = loop {
        match listener.accept() {
            Ok((peer, _)) => break peer,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(started.elapsed() < limit);
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("{e}"),
        }
    };
    peer.set_nonblocking(false).unwrap();
    peer.set_read_timeout(Some(limit)).unwrap();
    let mut buf = [0; 4096];
    assert!(peer.read(&mut buf).unwrap() > 0);
    resume.send(()).unwrap();
    events.recv_timeout(limit).unwrap();
    ui.join().unwrap();
    // Closing sharing also cancels the outstanding handshake.
    loop {
        match peer.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => break,
            Err(e) => panic!("{e}"),
        }
    }
}

#[test]
fn refresh_queues_composition_and_discards_obsolete_results() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut online = Online::default();
    online
        .configure(Some(ShareConfig {
            endpoint: format!("ws://{}", listener.local_addr().unwrap()),
            ..Default::default()
        }))
        .unwrap();
    online.sample("露比 I", sample());
    let mut remote = sample();
    remote.cells = ".D.#UD".into();
    online.report.grid = Some(Arc::new(remote));
    let pixels = Arc::new(MapPixels {
        width: 3,
        height: 2,
        rgba: vec![7; 24],
    });
    let mut revision = 1;
    online.refresh(&pixels, &terrain(), 1, false, &mut revision);
    assert!(online.composing());
    assert!(
        online.layer.is_none(),
        "UI frame must only submit the composition"
    );
    // A new local tile and theme supersede the in-flight light layer.
    let mut newer = sample();
    newer.explored[5] = true;
    newer.cells = ".????D".into();
    online.sample("露比 I", newer);
    let started = Instant::now();
    loop {
        online.refresh(&pixels, &terrain(), 2, true, &mut revision);
        if let Some(layer) = &online.layer {
            assert!(!online.composing());
            assert_eq!(layer.pixels.pixel(2, 1), [7; 4]);
            assert_eq!(
                layer.pixels.pixel(2, 0),
                Theme::dark().shared_road().to_array()
            );
            assert!(!layer.shared(Cell::new(2, 1)));
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(5));
    }
    online.configure(None);
    online.refresh(&pixels, &terrain(), 2, true, &mut revision);
    assert!(online.layer.is_none());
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
        let layer = Layer::build(&local, &remote, &pixels, &terrain(), dark, 3).unwrap();
        assert_eq!(layer.count, 4);
        assert_eq!(layer.terrain.kind_at(1, 0), CellKind::Wall);
        assert_eq!(layer.terrain.kind_at(2, 0), CellKind::Walkable);
        assert_eq!(layer.terrain.kind_at(0, 1), CellKind::Wall);
        assert_eq!(layer.terrain.kind_at(2, 1), CellKind::Teleport);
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
fn shared_jump_is_undirected_and_yields_to_local_exploration() {
    let mut local = sample();
    let mut remote = sample();
    remote.cells = ".???J?".into();
    let pixels = MapPixels {
        width: 3,
        height: 2,
        rgba: vec![7; 24],
    };
    let pos = Cell::new(1, 1);
    let shared = Layer::build(&local, &remote, &pixels, &terrain(), false, 1).unwrap();
    assert_eq!(shared.stairs.len(), 1);
    assert_eq!(shared.stairs[0].kind, MarkerKind::StairJump);
    assert_eq!(shared.stairs[0].cell, pos);
    assert!(shared.shared_stairs.contains(&pos));
    local.cells = remote.cells.clone();
    local.explored[4] = true;
    let own = Layer::build(&local, &remote, &pixels, &terrain(), false, 2).unwrap();
    assert!(own.stairs.is_empty());
    assert_eq!(*own.pixels, pixels);
    remote.cells = ".???U?".into();
    assert!(Layer::build(&local, &remote, &pixels, &terrain(), false, 3).is_none());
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
        assert!(Layer::build(&local, &remote, &pixels, &terrain(), false, 1).is_none());
    }
    remote.cells = ".????D".into();
    remote.map = "1/2/4".into();
    assert!(Layer::build(&local, &remote, &pixels, &terrain(), false, 1).is_none());
}

#[test]
fn diagnostic_summary_omits_map_content_and_untrusted_errors() {
    let stats = diagnostics::cell_counts("?#UUDJ..#");
    assert_eq!(stats, "known=8 up=2 down=1 jump=1");
    assert_eq!(diagnostics::reason("limited_overlap"), "limited_overlap");
    assert_eq!(diagnostics::reason("Alice\nfake=1"), "unknown");
    assert_eq!(diagnostics::reason("Alice"), "unknown");
}
