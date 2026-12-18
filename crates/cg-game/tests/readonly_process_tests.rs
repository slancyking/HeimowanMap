#[test]
fn opening_an_invalid_process_id_returns_an_error() {
    let result = cg_game::readonly_process::ReadOnlyProcess::open(u32::MAX);
    assert!(result.is_err());
}

#[test]
fn reading_an_invalid_address_returns_an_error_without_panicking() {
    let process =
        cg_game::readonly_process::ReadOnlyProcess::open(std::process::id()).expect("open self");

    let result = process.read(0, 16);

    assert!(result.is_err());
}

#[test]
fn an_exact_read_of_an_impossible_size_returns_an_error() {
    let process =
        cg_game::readonly_process::ReadOnlyProcess::open(std::process::id()).expect("open self");

    let result = process.read(1, usize::MAX);

    assert!(result.is_err());
}

#[test]
fn game_sources_do_not_use_mutating_process_apis() {
    let source_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let forbidden = [
        concat!("WriteProcess", "Memory"),
        concat!("CreateRemote", "Thread"),
        concat!("VirtualAlloc", "Ex"),
    ];

    let mut pending = vec![source_root];
    while let Some(path) = pending.pop() {
        for entry in std::fs::read_dir(path).expect("read source directory") {
            let entry = entry.expect("read source entry");
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().and_then(|value| value.to_str()) == Some("rs") {
                let source = std::fs::read_to_string(&path).expect("read Rust source");
                for token in forbidden {
                    assert!(
                        !source.contains(token),
                        "{} contains forbidden API {token}",
                        path.display()
                    );
                }
            }
        }
    }
}
