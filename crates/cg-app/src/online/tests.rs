use super::*;
use cg_map::MarkerKind;

mod delta;

#[test]
fn public_service_only_accepts_a_bare_ipv4_address() {
    assert_eq!(
        public_sync_url(" 192.0.2.1\r\n").as_deref(),
        Some("wss://192.0.2.1:60001/v1/maze/sync")
    );
    for invalid in [
        "",
        " ",
        "192.0.2.256",
        "192.0.2.1:80",
        "ws://192.0.2.1/path",
    ] {
        assert!(public_sync_url(invalid).is_none());
    }
}

#[test]
fn service_is_fixed_across_legacy_settings_and_toggles() {
    let expected = option_env!("SERVER_ADDR").and_then(public_sync_url);
    for url in [
        "ws://127.0.0.1:60001/v1/maze/sync",
        "wss://example.org/v1/maze/sync",
    ] {
        let settings = serde_json::from_value(serde_json::json!({
            "sync_endpoint": url, "sync_endpoint_version": 1, "sync_enabled": true
        }))
        .unwrap();
        let mut online = Online::from_settings(&settings);
        assert!(online.enabled());
        assert_eq!(online.endpoint.url(), expected);
        online.configure(None);
        assert!(!online.view("").enabled);
        assert_eq!(online.endpoint.url(), expected);
        online.configure(Some(ShareConfig {
            fallback_line: "露比 I".into(),
        }));
        assert!(online.enabled());
        assert_eq!(online.endpoint.url(), expected);
        let view = online.view("狮子 II");
        assert_eq!(view.server, "狮子");
        assert_eq!(view.line, "II");
    }
}

#[test]
fn sharing_requires_consent_and_a_valid_channel() {
    let mut online = Online::default();
    assert!(!online.enabled());
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "露比 I"));
    online.configure(Some(ShareConfig::default()));
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::BlueCg, ""));
    assert!(online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "露比"));
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::MainlandClassic3000, "露比"));
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::MainlandClassic3000, "露比 I"));
    let mut unsupported = sample();
    unsupported.profile = ClientKind::MainlandClassic3000;
    online.sample("露比 I", unsupported);
    assert!(online.worker.is_none());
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
    online.configure(Some(ShareConfig {
        fallback_line: "雙子座 II".into(),
    }));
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

pub(super) fn sample() -> MazeSample {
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
    let port = listener.local_addr().unwrap().port();
    let (progress, events) = std::sync::mpsc::channel();
    let (resume, start_frames) = std::sync::mpsc::channel();
    let ui = std::thread::spawn(move || {
        let mut online = Online::for_loopback(port);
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
    let mut online = Online::for_loopback(listener.local_addr().unwrap().port());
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
    // Simulate an abruptly terminated worker with the last good grid still
    // visible and no final error notification.
    online.worker.as_mut().unwrap().output = tokio::sync::watch::channel(online.report.clone()).1;
    online.refresh(&pixels, &terrain(), 2, true, &mut revision);
    assert!(online.layer.is_none() && !online.composing());
    assert!(online.view("露比 I").status.contains("本机"));
    assert!(!online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "露比 I"));
    online.sample("露比 I", sample());
    assert!(online.worker.is_none());
    online.restart_after = Some(Instant::now());
    assert!(online.prepare("map/1/2/3.dat", ClientKind::BlueCg, "露比 I"));
    online.configure(None);
    online.refresh(&pixels, &terrain(), 2, true, &mut revision);
    assert!(online.layer.is_none());
}

fn build_layer(
    local: &MazeSample,
    remote: &MazeSample,
    pixels: &MapPixels,
    terrain: &Arc<TerrainMap>,
    dark: bool,
    revision: u64,
) -> Option<Layer> {
    Layer::build(
        LayerSource {
            local: Arc::new(local.clone()),
            remote: Arc::new(remote.clone()),
            pixels: Arc::new(pixels.clone()),
            terrain: Arc::clone(terrain),
            dark,
        },
        revision,
    )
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
        let layer = build_layer(&local, &remote, &pixels, &terrain(), dark, 3).unwrap();
        assert_eq!(layer.count, 4);
        let online = Online {
            layer: Some(layer),
            ..Default::default()
        };
        let status = online.view("露比 I").status;
        assert!(
            status.contains("本机 2 格 · 共享补全 4 格 · 合计 6 格"),
            "{status}"
        );
        let layer = online.layer.unwrap();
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

fn displayed_layer() -> (Online, tokio::sync::watch::Sender<Report>, Arc<MapPixels>) {
    let (worker, reports) = Worker::simulated(Channel::parse("露比 I"), sample());
    let mut online = Online {
        enabled: true,
        worker: Some(worker),
        ..Default::default()
    };
    let mut remote = sample();
    remote.cells = ".?.#UD".into();
    reports.send_replace(Report {
        instance: Some(uuid::Uuid::from_u128(1)),
        generation: 1,
        revision: 1,
        grid: Some(Arc::new(remote)),
        ..Default::default()
    });
    let pixels = Arc::new(MapPixels {
        width: 3,
        height: 2,
        rgba: vec![7; 24],
    });
    let mut scene = 1;
    online.refresh(&pixels, &terrain(), 1, false, &mut scene);
    queued_layer(&online).run();
    online.refresh(&pixels, &terrain(), 1, false, &mut scene);
    assert_eq!(online.layer.as_ref().unwrap().revision, 2);
    (online, reports, pixels)
}

fn queued_layer(online: &Online) -> Composition {
    online
        .worker
        .as_ref()
        .unwrap()
        .jobs
        .borrow()
        .clone()
        .unwrap()
}

#[test]
fn local_additions_keep_shared_stairs_and_apply_native_tiles_in_one_frame() {
    let (mut online, _reports, mut pixels) = displayed_layer();
    let mut local = sample();
    let mut kinds = terrain().kinds().to_vec();
    let mut scene = 2;
    let up = Cell::new(1, 1);
    let down = Cell::new(2, 1);
    // The second addition is locally known but withheld from the wire.
    for (i, cells, kind) in [
        (5, ".????D", CellKind::Teleport),
        (2, ".????D", CellKind::Wall),
        (3, ".??#?D", CellKind::WallInterior),
    ] {
        local.cells = cells.into();
        local.explored[i] = true;
        kinds[i] = kind;
        Arc::make_mut(&mut pixels).rgba[4 * i..4 * i + 4].fill(42);
        let native = Arc::new(TerrainMap::from_kinds(3, 2, kinds.clone()));
        online.sample("露比 I", local.clone());
        let expected = scene + 1;
        // Include an unchanged base revision, as when an imported tile already matched.
        let base = if i == 2 { 3 } else { expected };
        for _ in 0..3 {
            online.refresh(&pixels, &native, base, false, &mut scene);
            let layer = online.layer.as_ref().expect("no empty frame between reads");
            assert!(!online.composing());
            assert_eq!(scene, expected);
            assert_eq!(layer.revision, expected);
            assert_eq!(
                layer.local_count,
                local.explored.iter().filter(|&&v| v).count()
            );
            assert_eq!(layer.count + layer.local_count, 6);
            assert_eq!(layer.terrain.kinds()[i], kind);
            assert_eq!(layer.pixels.pixel(i % 3, i / 3), [42; 4]);
            assert!(!layer.mask[i]);
            assert!(!layer.shared(down));
            assert!(layer.shared(up));
            assert_eq!(layer.stairs.len(), 1);
            assert_eq!(layer.stairs[0].cell, up);
            assert_eq!(*online.view("露比 I").stairs, HashSet::from([up]));
        }
        assert_eq!(online.worker.as_ref().unwrap().current().cells, cells);
    }
}

#[test]
fn incremental_layer_matches_a_full_composition_across_partial_blocks() {
    // Leave a partial block, and change the import, collision and exploration
    // in distinct blocks. Earlier UI frames can still own the old pixels.
    let n = BLOCK * 4 + 3;
    let mut local = sample();
    local.width = n as i32;
    local.height = 1;
    local.explored = vec![false; n];
    local.cells = "?".repeat(n);
    let mut remote = local.clone();
    remote.cells.replace_range(BLOCK - 1..BLOCK + 1, "UD");
    remote.cells.replace_range(n - 1..n, "#");
    let mut source = LayerSource {
        local: Arc::new(local),
        remote: Arc::new(remote),
        pixels: Arc::new(MapPixels {
            width: n,
            height: 1,
            rgba: vec![7; 4 * n],
        }),
        terrain: Arc::new(TerrainMap::from_kinds(
            n as i32,
            1,
            vec![CellKind::Unexplored; n],
        )),
        dark: false,
    };
    let initial = Layer::build(source.clone(), 1).unwrap();
    let old_pixels = Arc::clone(&initial.pixels);
    let native = Arc::make_mut(&mut source.local);
    native.explored[BLOCK - 1] = true;
    native.explored[n - 1] = true;
    native.cells.replace_range(n - 1..n, "#");
    Arc::make_mut(&mut source.pixels).rgba[4 * BLOCK * 2] = 255;
    let mut kinds = source.terrain.kinds().to_vec();
    kinds[3 * BLOCK] = CellKind::Wall;
    source.terrain = Arc::new(TerrainMap::from_kinds(n as i32, 1, kinds));
    let expected = Layer::build(source.clone(), 2).unwrap();
    let layer = initial.update_local(source, 2).unwrap();
    assert_eq!(old_pixels.rgba[4 * BLOCK * 2], 7);
    assert_eq!(layer.pixels.rgba, expected.pixels.rgba);
    assert_eq!(layer.terrain.kinds(), expected.terrain.kinds());
    assert_eq!(layer.mask, expected.mask);
    assert_eq!(layer.shared_stairs, expected.shared_stairs);
    assert_eq!(layer.stairs.len(), 1);
    assert_eq!(layer.stairs[0].cell, Cell::new(BLOCK as i32, 0));
    assert_eq!((layer.local_count, layer.count), (2, 1));
}

#[test]
fn echo_of_local_evidence_does_not_advance_the_scene_again() {
    let (mut online, reports, pixels) = displayed_layer();
    let mut local = sample();
    local.cells = ".#????".into();
    online.sample("露比 I", local);
    let mut scene = 2;
    online.refresh(&pixels, &terrain(), 1, false, &mut scene);
    assert_eq!(scene, 3);
    let mut echo = online.report.clone();
    echo.revision += 1;
    Arc::make_mut(echo.grid.as_mut().unwrap()).cells = ".#.#UD".into();
    reports.send_replace(echo);
    online.refresh(&pixels, &terrain(), 1, false, &mut scene);
    assert_eq!(online.report.revision, 2);
    assert_eq!(online.layer.as_ref().unwrap().revision, 3);
    assert_eq!(scene, 3);
    assert!(!online.composing());
}

#[test]
fn local_growth_uses_the_latest_pending_snapshot_and_map_switch_clears_it() {
    let (mut online, reports, pixels) = displayed_layer();
    let mut scene = 2;
    let mut next = online.report.clone();
    next.revision += 1;
    Arc::make_mut(next.grid.as_mut().unwrap()).cells = ".?##UD".into();
    reports.send_replace(next);
    online.refresh(&pixels, &terrain(), 1, false, &mut scene);
    let obsolete = queued_layer(&online);
    let mut local = sample();
    local.cells = ".#????".into();
    online.sample("露比 I", local);
    online.refresh(&pixels, &terrain(), 1, false, &mut scene);
    assert_eq!(
        online.layer.as_ref().unwrap().terrain.kind_at(2, 0),
        CellKind::Wall
    );
    obsolete.run();
    online.refresh(&pixels, &terrain(), 1, false, &mut scene);
    assert_eq!(online.layer.as_ref().unwrap().revision, 4);
    assert!(online.prepare("map/1/2/4.dat", ClientKind::BlueCg, "露比 I"));
    assert!(online.layer.is_none() && !online.composing());
}

#[test]
fn local_conflicts_and_regressions_discard_even_an_in_flight_layer() {
    for (cells, i, explored) in [
        (".??.??", 3, true),  // new road conflicts with a shared wall
        ("#?????", 0, true),  // existing evidence changed
        ("??????", 0, false), // existing evidence disappeared
        (".?????", 1, false), // local-only exploration regressed
    ] {
        let (mut online, reports, pixels) = displayed_layer();
        let mut scene = 2;
        let mut next = online.report.clone();
        next.revision += 1;
        Arc::make_mut(next.grid.as_mut().unwrap()).cells = ".?##UD".into();
        reports.send_replace(next);
        online.refresh(&pixels, &terrain(), 1, false, &mut scene);
        assert!(online.composing());
        let obsolete = queued_layer(&online);
        let mut local = sample();
        local.cells = cells.into();
        local.explored[i] = explored;
        online.sample("露比 I", local);
        assert!(online.layer.is_none() && !online.composing());
        obsolete.run();
        online.refresh(&pixels, &terrain(), 2, false, &mut scene);
        assert!(online.layer.is_none() && !online.composing());
    }
}

#[test]
fn local_growth_cannot_bridge_a_disconnect_reset_new_instance_or_remote_conflict() {
    for change in ["disconnect", "reset", "instance", "stream", "conflict"] {
        let (mut online, reports, pixels) = displayed_layer();
        let mut local = sample();
        local.explored[2] = true;
        local.cells = ".?.???".into();
        online.sample("露比 I", local);
        let mut next = online.report.clone();
        match change {
            "disconnect" => next = Report::default(),
            "reset" => next.grid = None,
            "instance" => next.instance = Some(uuid::Uuid::from_u128(2)),
            "stream" => next.stream = Arc::new(()),
            "conflict" => Arc::make_mut(next.grid.as_mut().unwrap()).cells = ".?##UD".into(),
            _ => unreachable!(),
        }
        reports.send_replace(next);
        let mut scene = 2;
        online.refresh(&pixels, &terrain(), 2, false, &mut scene);
        assert!(online.layer.is_none(), "{change}");
        if matches!(change, "disconnect" | "reset" | "conflict") {
            assert!(!online.composing());
        }
    }
}

#[test]
fn local_exploration_uses_native_mask_even_offline_and_clears_on_map_switch() {
    let (mut online, reports, pixels) = displayed_layer();
    let hidden = Cell::new(1, 0);
    assert!(online.locally_explored(hidden));
    for (east, south) in [
        (-1, 0),
        (0, -1),
        (3, 0),
        (0, 2),
        (2, 1),
        (i32::MAX, i32::MAX),
    ] {
        assert!(!online.locally_explored(Cell::new(east, south)));
    }
    reports.send_replace(Report::default());
    let mut scene = 2;
    online.refresh(&pixels, &terrain(), 1, false, &mut scene);
    assert!(online.layer.is_none());
    assert!(online.locally_explored(hidden));
    assert!(online.prepare("map/1/2/4.dat", ClientKind::BlueCg, "露比 I"));
    assert!(!online.locally_explored(hidden));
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
    let shared = build_layer(&local, &remote, &pixels, &terrain(), false, 1).unwrap();
    assert_eq!(shared.stairs.len(), 1);
    assert_eq!(shared.stairs[0].kind, MarkerKind::StairJump);
    assert_eq!(shared.stairs[0].cell, pos);
    assert!(shared.shared_stairs.contains(&pos));
    local.cells = remote.cells.clone();
    local.explored[4] = true;
    let own = build_layer(&local, &remote, &pixels, &terrain(), false, 2).unwrap();
    assert!(own.stairs.is_empty());
    assert_eq!(*own.pixels, pixels);
    remote.cells = ".???U?".into();
    assert!(build_layer(&local, &remote, &pixels, &terrain(), false, 3).is_none());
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
        assert!(build_layer(&local, &remote, &pixels, &terrain(), false, 1).is_none());
    }
    remote.cells = ".????D".into();
    remote.map = "1/2/4".into();
    assert!(build_layer(&local, &remote, &pixels, &terrain(), false, 1).is_none());
}

#[test]
fn diagnostic_summary_omits_map_content_and_untrusted_errors() {
    let stats = diagnostics::cell_counts("?#UUDJ..#");
    assert_eq!(stats, "known=8 up=2 down=1 jump=1");
    assert_eq!(diagnostics::reason("limited_overlap"), "limited_overlap");
    assert_eq!(diagnostics::reason("Alice\nfake=1"), "unknown");
    assert_eq!(diagnostics::reason("Alice"), "unknown");
}
