use super::*;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        handshake::server::{Request, Response},
        Message,
    },
    WebSocketStream,
};

type Socket = WebSocketStream<tokio::net::TcpStream>;
const LIMIT: Duration = Duration::from_secs(3);
const INSTANCE: &str = "12345678-1234-4321-8123-000000000001";

fn local(prefix: &str) -> Arc<MazeSample> {
    let cells = format!("{prefix:?<256}");
    Arc::new(MazeSample {
        width: 256,
        height: 1,
        explored: cells.bytes().map(|c| c != b'?').collect(),
        cells,
        ..sample()
    })
}

async fn start() -> (TcpListener, Worker) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker = Worker::start(
        ShareConfig {
            endpoint: format!("ws://{}/v1/maze/sync", listener.local_addr().unwrap()),
            ..Default::default()
        },
        Channel::parse("露比 I"),
        String::new(),
        local("."),
    )
    .unwrap();
    (listener, worker)
}

async fn accept(listener: &TcpListener, jumps: bool, deltas: bool) -> Socket {
    let (stream, _) = timeout(LIMIT, listener.accept()).await.unwrap().unwrap();
    let handshake = accept_hdr_async(stream, move |req: &Request, mut response: Response| {
        for (header, enabled) in [("x-heimowan-jumps", jumps), ("x-heimowan-deltas", deltas)] {
            assert_eq!(
                req.headers().get(header).map(|v| v.as_bytes()),
                Some(b"1".as_slice()),
                "{header}"
            );
            if enabled {
                response.headers_mut().insert(header, "1".parse().unwrap());
            }
        }
        Ok(response)
    });
    timeout(LIMIT, handshake).await.unwrap().unwrap()
}

async fn read(socket: &mut Socket) -> Value {
    let message = timeout(LIMIT, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

async fn reply(socket: &mut Socket, worker: &mut Worker, packet: Value) -> Report {
    socket
        .send(Message::text(packet.to_string()))
        .await
        .unwrap();
    timeout(LIMIT, worker.output.changed())
        .await
        .unwrap()
        .unwrap();
    worker.output.borrow_and_update().clone()
}

fn snapshot(cells: &str) -> Value {
    json!({"type":"snapshot", "instance":INSTANCE, "generation":1,
        "revision":3, "sample":local(cells).as_ref()})
}

fn patch() -> Value {
    json!({"type":"delta","instance":INSTANCE,"generation":1,
        "base":3,"revision":5,"changes":[[2,"U"],[4,"J"]]})
}

#[tokio::test]
async fn local_and_shared_baselines_advance_independently_without_acks() {
    let (listener, mut worker) = start().await;
    let mut socket = accept(&listener, true, true).await;
    assert_eq!(read(&mut socket).await["sample"]["cells"], local(".").cells);
    let first = reply(&mut socket, &mut worker, snapshot(".??#")).await;
    let next = reply(&mut socket, &mut worker, patch()).await;
    assert_eq!(first.grid.unwrap().cells, local(".??#").cells);
    assert_eq!(next.grid.unwrap().cells, local(".?U#J").cells);
    assert_eq!(next.revision, 5);
    assert_eq!(worker.input.borrow().cells, local(".").cells);

    for (seq, cells, index, value) in [(1, ".J", 1, "J"), (2, ".J???D", 5, "D")] {
        worker.input.send_replace(local(cells));
        assert_eq!(
            read(&mut socket).await,
            json!({"seq":seq, "instance":INSTANCE, "base_seq":seq-1, "changes":[[index,value]]})
        );
    }
    worker.input.send_replace(local(".#"));
    let full = read(&mut socket).await;
    assert_eq!(full["seq"], 3);
    assert_eq!(full["sample"]["cells"], local(".#").cells);
    worker.input.send_replace(local(".#U"));
    assert_eq!(read(&mut socket).await["base_seq"], 3);
}

#[tokio::test]
async fn reset_and_pending_require_full_revalidation() {
    let (listener, mut worker) = start().await;
    let mut socket = accept(&listener, true, true).await;
    read(&mut socket).await;
    reply(&mut socket, &mut worker, snapshot(".")).await;
    for response in [
        json!({"type":"reset"}),
        json!({"type":"pending","reason":"stairs"}),
    ] {
        let report = reply(&mut socket, &mut worker, response).await;
        assert!(report.reread && report.grid.is_none());
        worker.input.send_replace(local(".J"));
        let full = read(&mut socket).await;
        assert!(full["instance"].is_null());
        assert_eq!(full["sample"]["cells"], local(".J").cells);
    }
    reply(&mut socket, &mut worker, snapshot(".J")).await;
    worker.input.send_replace(local(".J#"));
    assert_eq!(read(&mut socket).await["base_seq"], 2);
}

#[tokio::test]
async fn either_missing_capability_keeps_legacy_uploads() {
    for (jumps, deltas) in [(true, false), (false, true), (false, false)] {
        let (listener, mut worker) = start().await;
        let mut socket = accept(&listener, jumps, deltas).await;
        read(&mut socket).await;
        reply(&mut socket, &mut worker, snapshot(".")).await;
        worker.input.send_replace(local(".J#"));
        let full = read(&mut socket).await;
        let expected = if jumps { ".J#" } else { ".?#" };
        assert_eq!(full["sample"]["cells"], local(expected).cells);
        assert_eq!(worker.input.borrow().cells, local(".J#").cells);
    }
}

#[tokio::test]
async fn full_upload_for_dense_changes_lost_cells_or_more_than_8192_additions() {
    let (listener, mut worker) = start().await;
    let mut socket = accept(&listener, true, true).await;
    read(&mut socket).await;
    reply(&mut socket, &mut worker, snapshot(".")).await;
    for cells in [local(&".".repeat(256)), local(".")] {
        worker.input.send_replace(cells);
        assert!(read(&mut socket).await["sample"].is_object());
    }
    let large = |count| {
        Arc::new(MazeSample {
            width: 500,
            height: 240,
            cells: ".".repeat(count) + &"?".repeat(120_000 - count),
            explored: vec![false; 120_000],
            ..sample()
        })
    };
    worker.input.send_replace(large(1));
    assert!(read(&mut socket).await["sample"].is_object());
    let mut confirmed = snapshot(".");
    confirmed["sample"] = json!(large(1).as_ref());
    reply(&mut socket, &mut worker, confirmed).await;
    worker.input.send_replace(large(8193));
    assert_eq!(
        read(&mut socket).await["changes"].as_array().unwrap().len(),
        8192
    );
    worker.input.send_replace(large(8193 + 8193));
    assert!(read(&mut socket).await["sample"].is_object());
}

#[tokio::test]
async fn invalid_delta_never_enters_the_shared_layer() {
    for (key, value) in [
        ("instance", json!("22345678-1234-4321-8123-000000000001")),
        ("generation", json!(2)),
        ("revision", json!(3)),
        ("revision", json!(1)),
        ("changes", json!([])),
        ("changes", json!([[2, "."], [2, "."]])),
        ("changes", json!([[2, "."], [1, "#"]])),
        ("changes", json!([[256, "."]])),
        ("changes", json!([[2, "?"]])),
        ("changes", json!([[2, "é"]])),
        ("changes", json!([[2, ".."]])),
        ("changes", json!([[-1, "."]])),
        ("changes", json!([[1, "U"], [3, "."]])),
    ] {
        let (listener, mut worker) = start().await;
        let mut socket = accept(&listener, true, true).await;
        read(&mut socket).await;
        let stable = reply(&mut socket, &mut worker, snapshot(".??#")).await;
        let mut invalid = patch();
        invalid[key] = value;
        assert!(reply(&mut socket, &mut worker, invalid)
            .await
            .grid
            .is_none());
        assert_eq!(stable.grid.unwrap().cells, local(".??#").cells);
        let mut again = accept(&listener, true, true).await;
        assert_eq!(read(&mut again).await["sample"]["cells"], local(".").cells);
    }
}

#[tokio::test]
async fn dimension_switch_isolates_in_flight_snapshots_and_allows_revalidation() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut online = Online::default();
    online
        .configure(Some(ShareConfig {
            endpoint: format!("ws://{}", listener.local_addr().unwrap()),
            ..Default::default()
        }))
        .unwrap();
    let line = "露比 I";
    online.sample(line, (*local(".")).clone());
    let mut old = accept(&listener, true, true).await;
    read(&mut old).await;
    reply(&mut old, online.worker.as_mut().unwrap(), snapshot(".??#")).await;
    let old_reports = online.worker.as_ref().unwrap().output.clone();

    online.sample(line, sample());
    let new = online.worker.as_mut().unwrap();
    assert!(!old_reports.same_channel(&new.output));
    // The old socket may already be closed or still have a packet in flight.
    let _ = old.send(Message::text(snapshot(".U").to_string())).await;
    let mut socket = accept(&listener, true, true).await;
    let hello = read(&mut socket).await;
    assert_eq!(hello["sample"], json!(sample()));
    assert!(hello.get("seq").is_none());
    let pending = reply(
        &mut socket,
        new,
        json!({"type":"pending","reason":"dimensions"}),
    )
    .await;
    assert!(pending.reread && pending.grid.is_none());
    online.reread = Some(Instant::now());
    assert!(online.prepare("map/1/2/3.dat", ClientKind::BlueCg, line));
    online.sample(line, sample());
    let confirmation = read(&mut socket).await;
    assert_eq!(confirmation["sample"], json!(sample()));
    assert_eq!(confirmation["seq"], 1);
    assert!(confirmation["instance"].is_null());
}

#[tokio::test]
async fn disconnect_restarts_full_and_rejects_deltas_without_a_fresh_snapshot() {
    let (listener, mut worker) = start().await;
    let mut socket = accept(&listener, true, true).await;
    read(&mut socket).await;
    reply(&mut socket, &mut worker, snapshot(".??#")).await;
    drop(socket);
    timeout(LIMIT, worker.output.changed())
        .await
        .unwrap()
        .unwrap();
    assert!(worker.output.borrow_and_update().grid.is_none());
    worker.input.send_replace(local(".J"));
    let mut again = accept(&listener, true, true).await;
    assert_eq!(read(&mut again).await["sample"]["cells"], local(".J").cells);
    assert!(reply(&mut again, &mut worker, patch()).await.grid.is_none());
    // A preceding TCP failure must not defer the first protocol resync.
    let mut fresh = timeout(Duration::from_secs(1), accept(&listener, true, true))
        .await
        .unwrap();
    assert_eq!(read(&mut fresh).await["sample"]["cells"], local(".J").cells);
}

#[tokio::test]
async fn a_generation_change_cannot_reuse_the_same_instance() {
    let (listener, mut worker) = start().await;
    let mut socket = accept(&listener, true, true).await;
    read(&mut socket).await;
    reply(&mut socket, &mut worker, snapshot(".??#")).await;
    let mut changed = snapshot(".D");
    changed["generation"] = json!(2);
    assert!(reply(&mut socket, &mut worker, changed)
        .await
        .grid
        .is_none());
    let mut fresh = accept(&listener, true, true).await;
    assert_eq!(read(&mut fresh).await["sample"]["cells"], local(".").cells);
}

#[tokio::test]
async fn wrong_revision_and_resync_error_drop_shared_grid_and_reconnect_with_only_local_data() {
    for error in [false, true] {
        let (listener, mut worker) = start().await;
        let mut socket = accept(&listener, true, true).await;
        read(&mut socket).await;
        reply(&mut socket, &mut worker, snapshot(".??#")).await;
        worker.input.send_replace(local(".J"));
        assert_eq!(read(&mut socket).await["base_seq"], 0);
        let mut bad = patch();
        bad["base"] = json!(2);
        if error {
            bad = json!({"type":"error", "reason":"delta_resync"});
        }
        assert!(reply(&mut socket, &mut worker, bad).await.grid.is_none());
        let mut again = accept(&listener, true, true).await;
        let hello = read(&mut again).await;
        assert_eq!(hello["sample"]["cells"], local(".J").cells);
        assert!(hello.get("seq").is_none());
        reply(&mut again, &mut worker, snapshot(".J")).await;
        worker.input.send_replace(local(".J#"));
        assert_eq!(read(&mut again).await["base_seq"], 0);
    }
}
