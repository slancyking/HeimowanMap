use super::*;

fn frame(mut meta: Value, body: &[u8]) -> Vec<u8> {
    meta["sample"]["cells"] = json!("");
    with_meta(meta, body)
}

fn with_meta(meta: Value, body: &[u8]) -> Vec<u8> {
    let json = meta.to_string();
    let mut bytes = b"HMS1".to_vec();
    bytes.extend((json.len() as u16).to_le_bytes());
    bytes.extend(json.as_bytes());
    bytes.extend(body);
    bytes
}

async fn rejected(packet: Vec<u8>, native: Arc<MazeSample>) {
    let (listener, mut worker) = start().await;
    worker.submit(Arc::clone(&native), false);
    let mut socket = accept_wire(&listener, true, true, true).await;
    read(&mut socket).await;
    let mut baseline = snapshot(".");
    baseline["sample"] = json!(&*native);
    let first = reply(&mut socket, &mut worker, baseline).await;
    let after = send(&mut socket, &mut worker, Message::binary(packet)).await;
    assert!(after.grid.is_none() && after.status.contains("重新同步"));
    assert_eq!(first.grid.unwrap().cells, native.cells);
    assert_eq!(worker.current().cells, native.cells);
}

#[tokio::test]
async fn invalid_segments_and_versions_resync_without_mutating_evidence() {
    for cut in [0, 3, 20, 43, 44, 45, 46, 47, 48, 50, 51, 52, 56] {
        rejected(changes()[..cut].to_vec(), local(".")).await;
    }
    for (offset, value) in [
        (3, b'2'),
        (4, 0),
        (20, 2),
        (28, 4),
        (36, 3), // magic, uuid, generation, base, revision
        (44, 2), // terrain starting on an already known tile
        (45, 0),
        (46, 32),
        (48, 2), // empty, limit, padding
        (50, 0),
        (51, 32),
        (52, b'?'),
        (53, 255), // empty, limit, raw codes
    ] {
        let mut packet = changes();
        assert_ne!(packet[offset], value);
        packet[offset] = value;
        rejected(packet, local(".")).await;
    }
    for body in [
        &[0x84][..],
        &[0x84, 0x80], // truncated
        &[0x84, 0],
        &[0x84, 0x80, 0],
        &[0x84, 0x80, 0x80, 1], // redundant or overlong
        &[0x80, 8],
        &[0xfc, 7, 0],
        &[0xfe, 7, 2, 0, 0], // out-of-range gap, singleton or run
    ] {
        let mut packet = header();
        packet.extend_from_slice(body);
        rejected(packet, local(".")).await;
    }
}

#[tokio::test]
async fn canonical_multi_byte_gaps_start_after_the_previous_segment() {
    let (listener, mut worker) = start().await;
    let large = Arc::new(MazeSample {
        width: 128,
        height: 40,
        cells: format!("{:?<5120}", "."),
        explored: vec![false; 5120],
        ..sample()
    });
    worker.submit(Arc::clone(&large), false);
    let mut socket = accept_wire(&listener, true, true, true).await;
    read(&mut socket).await;
    let mut baseline = snapshot(".");
    baseline["sample"] = json!(&*large);
    reply(&mut socket, &mut worker, baseline).await;
    let mut packet = header();
    packet.extend([0x86, 0x08, 2, 0, 2]); // gap 257, kind 2, two cells
    packet.extend([0x80, 0x80, 1, 1]); // gap 4096, kind 0, then adjacent kind 1
    let grid = send(&mut socket, &mut worker, Message::binary(packet))
        .await
        .grid
        .unwrap();
    assert_eq!(&grid.cells[256..260], "?.#?");
    assert_eq!(&grid.cells[4354..4358], "?.#?");
}

#[tokio::test]
async fn strict_snapshot_metadata_special_counts_and_tail_bits() {
    let mut meta = snapshot(".");
    for (key, value) in [
        ("width", json!(512)),
        ("mode", json!("foreign")),
        ("map", json!("1/1/1")),
    ] {
        let mut bad = meta.clone();
        bad["sample"][key] = value;
        rejected(frame(bad, &[0; 64]), local(".")).await;
    }
    for packet in [
        with_meta(meta.clone(), &[0; 64]),
        with_meta(json!({"type":"reset"}), &[0; 64]),
        frame(meta.clone(), &[0; 63]),
        frame(meta.clone(), &[0; 65]),
        whole()[..6].to_vec(),
        whole()[..whole().len() - 1].to_vec(),
    ] {
        rejected(packet, local(".")).await;
    }
    let mut bad = whole();
    *bad.last_mut().unwrap() = b'#';
    rejected(bad, local(".")).await;
    let large = Arc::new(MazeSample {
        width: 257,
        height: 1,
        cells: format!("{:?<257}", "."),
        explored: vec![false; 257],
        ..sample()
    });
    meta["sample"] = json!(&*large);
    let mut body = vec![255; 64];
    body.push(3);
    body.extend([b'U'; 257]);
    rejected(frame(meta.clone(), &body), large).await;

    meta["sample"] = json!(sample());
    rejected(frame(meta.clone(), b"\xc9\x1fUDJ"), Arc::new(sample())).await;
    let (listener, mut worker) = start().await;
    worker.submit(Arc::new(sample()), false);
    let mut socket = accept_wire(&listener, true, true, true).await;
    read(&mut socket).await;
    let good = send(
        &mut socket,
        &mut worker,
        Message::binary(frame(meta, b"\xc9\x0fUDJ")),
    )
    .await;
    assert_eq!(good.grid.unwrap().cells, ".#?UDJ");
}

fn whole() -> Vec<u8> {
    let mut body = vec![0; 64];
    body[0] = 0b0011_1001; // . # U ?
    body[63] = 0b1100_1100;
    body.extend(b"UDJ");
    frame(allowed("."), &body)
}

fn header() -> Vec<u8> {
    let mut bytes = b"HMD1".to_vec();
    bytes.extend(uuid::Uuid::parse_str(INSTANCE).unwrap().as_bytes());
    for field in [1u64, 3, 5] {
        bytes.extend(field.to_le_bytes());
    }
    bytes
}

fn changes() -> Vec<u8> {
    let mut bytes = header();
    bytes.extend([18, 9, 0, 0b0001_0010, 1]); // gap 4, terrain [4,13)
    bytes.extend([11, 5, 0]); // gap 2, raw [15,20)
    bytes.extend(b".#UDJ");
    bytes.extend([4, 1]); // gap 1, walkable at 21, adjacent wall at 22
    bytes
}

#[tokio::test]
async fn mixed_broadcasts_preserve_versions_local_evidence_and_reset_behavior() {
    let (listener, mut worker) = start().await;
    let mut socket = accept_wire(&listener, true, true, true).await;
    read(&mut socket).await;
    let first = send(&mut socket, &mut worker, Message::binary(whole())).await;
    let grid = first.grid.unwrap();
    assert!(grid.cells.starts_with(".#U?"));
    assert!(grid.cells.ends_with("?D?J"));
    worker.submit(local(".#"), false);
    no_upload(&mut socket).await;
    let second = send(&mut socket, &mut worker, Message::binary(changes())).await;
    assert_eq!(second.revision, 5);
    let shared = second.grid.unwrap();
    assert_eq!(&shared.cells[4..13], ".#..#...#");
    assert_eq!(&shared.cells[15..20], ".#UDJ");
    assert_eq!(&shared.cells[20..24], "?.#?");
    assert_eq!(&grid.cells[4..13], "?????????");
    assert_eq!(worker.current().cells, local(".#").cells);
    let third = reply(
        &mut socket,
        &mut worker,
        json!({
            "type":"delta","instance":INSTANCE,"generation":1,"base":5,"revision":8,
            "changes":[[3,"D"]]
        }),
    )
    .await;
    assert_eq!(third.revision, 8);
    assert!(third.grid.unwrap().cells.starts_with(".#UD."));
    worker.submit(local(".#???????????D"), false);
    assert_eq!(
        read(&mut socket).await["changes"],
        json!([[1, "#"], [13, "D"]])
    );
    assert!(
        reply(&mut socket, &mut worker, json!({"type":"reset"}))
            .await
            .reread
    );
    worker.submit(local("."), true);
    assert_eq!(read(&mut socket).await["sample"]["cells"], local(".").cells);
    assert_eq!(
        reply(&mut socket, &mut worker, snapshot(".U"))
            .await
            .grid
            .unwrap()
            .cells,
        local(".U").cells
    );
}

#[tokio::test]
async fn binary_requires_all_three_capabilities_and_a_valid_frame() {
    for (jumps, deltas, packed) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
        (true, true, true),
    ] {
        let (listener, mut worker) = start().await;
        let mut socket = accept_wire(&listener, jumps, deltas, packed).await;
        read(&mut socket).await;
        reply(&mut socket, &mut worker, snapshot(".")).await;
        let mut packet = changes();
        if jumps && deltas && packed {
            packet[48] = 2; // nonzero padding
        }
        assert!(send(&mut socket, &mut worker, Message::binary(packet))
            .await
            .grid
            .is_none());
        let mut fresh = accept(&listener, true, true).await;
        assert_eq!(read(&mut fresh).await["sample"]["cells"], local(".").cells);
    }
}
