//! Binary downlink only. Decoded frames enter the same revision and evidence
//! checks as JSON, without reconstructing an intermediate JSON message.
use super::{delta, MazeSample, Reply};
use crate::online::same_map;
use uuid::Uuid;

type Decode<T> = Result<T, &'static str>;

fn take<'a>(input: &mut &'a [u8], n: usize) -> Decode<&'a [u8]> {
    input.split_off(..n).ok_or("truncated")
}

fn bytes<const N: usize>(input: &mut &[u8]) -> Decode<[u8; N]> {
    let (field, rest) = input.split_first_chunk::<N>().ok_or("truncated")?;
    *input = rest;
    Ok(*field)
}

fn bits<'a>(input: &mut &'a [u8], count: usize) -> Decode<&'a [u8]> {
    let data = take(input, count.div_ceil(8))?;
    let used = count % 8;
    if used != 0 && data[data.len() - 1] >> used != 0 {
        return Err("padding");
    }
    Ok(data)
}

pub(super) fn decode(mut input: &[u8], native: &MazeSample) -> Decode<Reply> {
    match take(&mut input, 4)? {
        b"HMD1" => patch(input, native.cells.len()),
        b"HMS1" => snapshot(input, native),
        _ => Err("magic"),
    }
}

// HMD1 uses the shortest unsigned LEB128 representation, at most three bytes.
fn descriptor(input: &mut &[u8]) -> Decode<usize> {
    let mut value = 0;
    for shift in [0, 7, 14] {
        let [part] = bytes(input)?;
        value |= usize::from(part & 0x7f) << shift;
        if part & 0x80 == 0 {
            if part == 0 && shift != 0 {
                return Err("noncanonical_descriptor");
            }
            return Ok(value);
        }
    }
    Err("overlong_descriptor")
}

fn patch(mut input: &[u8], area: usize) -> Decode<Reply> {
    let instance = Uuid::from_bytes(bytes(&mut input)?);
    let generation = u64::from_le_bytes(bytes(&mut input)?);
    let base = u64::from_le_bytes(bytes(&mut input)?);
    let revision = u64::from_le_bytes(bytes(&mut input)?);
    let mut changes = Vec::new();
    let mut previous_end = 0usize;
    while !input.is_empty() {
        let segment = descriptor(&mut input)?;
        let kind = segment & 3;
        let start = previous_end
            .checked_add(segment >> 2)
            .ok_or("index_overflow")?;
        let n = if kind < 2 {
            1
        } else {
            usize::from(u16::from_le_bytes(bytes(&mut input)?))
        };
        let end = start.checked_add(n).ok_or("index_overflow")?;
        if n == 0 || end > area || changes.len() + n > delta::LIMIT {
            return Err("segment");
        }
        if kind < 2 {
            changes.push((start, if kind == 0 { '.' } else { '#' }));
        } else if kind == 3 {
            let raw = take(&mut input, n)?;
            for (index, &value) in (start..end).zip(raw) {
                if !delta::known(value as char) {
                    return Err("cell");
                }
                changes.push((index, value as char));
            }
        } else {
            let data = bits(&mut input, n)?;
            changes.extend((0..n).map(|i| {
                let wall = data[i / 8] & (1 << (i % 8)) != 0;
                (start + i, if wall { '#' } else { '.' })
            }));
        }
        previous_end = end;
    }
    if changes.is_empty() {
        return Err("empty_delta");
    }
    Ok(Reply::Delta(delta::Delta {
        instance,
        generation,
        base,
        revision,
        changes,
    }))
}

// A zero marks a special cell whose actual code follows the packed grid.
const QUADS: [[u8; 4]; 256] = {
    let mut table = [[0; 4]; 256];
    let mut byte = 0;
    while byte < table.len() {
        let mut i = 0;
        while i < 4 {
            table[byte][i] = b"?.#\0"[(byte >> (i * 2)) & 3];
            i += 1;
        }
        byte += 1;
    }
    table
};

fn snapshot(mut input: &[u8], native: &MazeSample) -> Decode<Reply> {
    let len = usize::from(u16::from_le_bytes(bytes(&mut input)?));
    let mut reply: Reply =
        serde_json::from_slice(take(&mut input, len)?).map_err(|_| "metadata")?;
    let Reply::Snapshot {
        sample,
        code: None,
        instance,
        generation,
        revision,
        ..
    } = &mut reply
    else {
        return Err("snapshot_type");
    };
    if !same_map(native, sample)
        || !sample.cells.is_empty()
        || !(1..=512).contains(&sample.width)
        || !(1..=512).contains(&sample.height)
        || instance.is_nil()
        || *generation == 0
        || *revision == 0
    {
        return Err("snapshot_layout");
    }
    let area = (sample.width * sample.height) as usize;
    if area != native.cells.len() {
        return Err("snapshot_size");
    }
    let data = bits(&mut input, area * 2)?;
    if input.len() > 256 || !input.iter().all(|v| matches!(v, b'U' | b'D' | b'J')) {
        return Err("special_cells");
    }
    let mut specials = input.iter();
    let mut cells = Vec::with_capacity(data.len() * 4);
    for &byte in data {
        let mut quad = QUADS[usize::from(byte)];
        if quad.contains(&0) {
            for cell in &mut quad {
                if *cell == 0 {
                    *cell = *specials.next().ok_or("missing_special")?;
                }
            }
        }
        cells.extend_from_slice(&quad);
    }
    if specials.next().is_some() {
        return Err("trailing_special");
    }
    // bits() already verified that every unused pair was zero.
    cells.truncate(area);
    sample.cells = String::from_utf8(cells).map_err(|_| "cell")?;
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::{valid_grid, Report};
    use serde_json::json;
    use std::{hint::black_box, sync::Arc, time::Instant};

    fn micros<T>(op: impl Fn() -> T) -> f64 {
        const ITERATIONS: u32 = 100;
        for _ in 0..5 {
            black_box(op());
        }
        let start = Instant::now();
        for _ in 0..ITERATIONS {
            black_box(op());
        }
        start.elapsed().as_secs_f64() * 1e6 / f64::from(ITERATIONS)
    }

    #[test]
    #[ignore = "Manual release comparison of client-side decoding and application"]
    fn compare_packed_and_json() {
        const AREA: usize = 384 * 384;
        const START: usize = 384 * 120;
        const COUNT: usize = 1600;
        let id = Uuid::from_u128(1234567);
        let native = MazeSample {
            profile: cg_core::ClientKind::BlueCg,
            map: "1/2/3".into(),
            mode: "flags".into(),
            width: 384,
            height: 384,
            cells: ".".to_owned() + &"?".repeat(AREA - 1),
            explored: vec![false; AREA],
        };
        let mut metadata = json!({"type":"snapshot", "instance":id, "generation":1, "revision":3,
            "skip_known":true, "sample":native});
        let mut cells = ".#..".repeat(AREA / 4);
        cells.replace_range(START..START + COUNT, &"?".repeat(COUNT));
        metadata["sample"]["cells"] = json!(cells);
        let text = metadata.to_string();
        metadata["sample"]["cells"] = json!("");
        let header = metadata.to_string();
        let mut wire = b"HMS1".to_vec();
        wire.extend((header.len() as u16).to_le_bytes());
        wire.extend(header.as_bytes());
        let mut body = vec![0b0101_1001; AREA / 4]; // . # . .
        body[START / 4..(START + COUNT) / 4].fill(0);
        wire.extend(body);
        let checked = |reply| {
            let Reply::Snapshot { sample, .. } = reply else {
                panic!()
            };
            assert!(valid_grid(&native, &sample));
            sample
        };
        let json_map = || checked(serde_json::from_str(black_box(&text)).unwrap());
        let packed_map = || checked(decode(black_box(&wire), &native).unwrap());
        let grid = json_map();
        assert!(grid == packed_map());
        println!(
            "snapshot decode+validate 384x384: JSON {} B {:.2} us, HMS1 {} B {:.2} us",
            text.len(),
            micros(json_map),
            wire.len(),
            micros(packed_map)
        );

        let baseline = Report {
            instance: Some(id),
            generation: 1,
            revision: 3,
            grid: Some(Arc::new(grid)),
            ..Default::default()
        };
        let changes: Vec<_> = (0..COUNT)
            .map(|i| (START + i, if i % 2 == 0 { '.' } else { '#' }))
            .collect();
        let text = json!({"type":"delta","instance":id,"generation":1,"base":3,"revision":5,
            "changes":changes})
        .to_string();
        let mut wire = b"HMD1".to_vec();
        wire.extend(id.as_bytes());
        for field in [1u64, 3, 5] {
            wire.extend(field.to_le_bytes());
        }
        let mut descriptor = (START << 2) | 2;
        while descriptor >= 0x80 {
            wire.push((descriptor & 0x7f) as u8 | 0x80);
            descriptor >>= 7;
        }
        wire.push(descriptor as u8);
        wire.extend((COUNT as u16).to_le_bytes());
        wire.extend([0xaa; COUNT / 8]);
        let applied = |reply| {
            let Reply::Delta(delta) = reply else { panic!() };
            let mut report = baseline.clone();
            assert_eq!(delta.apply(&mut report, &native).unwrap(), COUNT);
            report.grid.unwrap()
        };
        let json_delta = || applied(serde_json::from_str(black_box(&text)).unwrap());
        let packed_delta = || applied(decode(black_box(&wire), &native).unwrap());
        assert!(json_delta() == packed_delta());
        println!(
            "delta decode+apply 1600 cells: JSON {} B {:.2} us, HMD1 {} B {:.2} us",
            text.len(),
            micros(json_delta),
            wire.len(),
            micros(packed_delta)
        );
    }
}
