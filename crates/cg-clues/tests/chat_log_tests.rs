use cg_clues::chat_log::ChatLogReader;
use std::fs::{self, OpenOptions};
use std::io::Write;
use tempfile::tempdir;

fn write_log(directory: &std::path::Path, text: &str) {
    let log_dir = directory.join("Log");
    fs::create_dir_all(&log_dir).unwrap();
    fs::write(
        log_dir.join("chat_261207.txt"),
        encoding_rs::BIG5.encode(text).0.as_ref(),
    )
    .unwrap();
}

fn append_log(directory: &std::path::Path, text: &str) {
    let path = directory.join("Log").join("chat_261207.txt");
    let mut file = OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(encoding_rs::BIG5.encode(text).0.as_ref())
        .unwrap();
}

#[test]
fn parses_map_item_coordinates_and_rejects_player_chat() {
    let temp = tempdir().unwrap();
    write_log(
        temp.path(),
        "12:07:30\u{EEB8}雲煙之谷2標高800M (48,45)\n\
         12:07:30\u{EEB8}雲煙山嶺 (13,78)\n\
         12:08:00\u{0081}@[GP]小黑: 48 45\n\
         12:08:01\u{0081}@小黑: 去 (13,78)\n",
    );
    let mut reader = ChatLogReader::default();

    let clues = reader.read_new(temp.path(), true);

    assert_eq!(clues.len(), 2);
    assert_eq!(clues[0].name, "雲煙之谷2標高800M");
    assert_eq!((clues[0].east, clues[0].south), (48, 45));
    assert_eq!(clues[1].name, "雲煙山嶺");
    assert_eq!((clues[1].east, clues[1].south), (13, 78));
}

#[test]
fn returns_only_coordinates_appended_after_the_previous_read() {
    let temp = tempdir().unwrap();
    write_log(temp.path(), "12:07:30\u{EEB8}雲煙山嶺 (13,78)\n");
    let mut reader = ChatLogReader::default();
    assert_eq!(reader.read_new(temp.path(), true).len(), 1);

    append_log(temp.path(), "12:08:00\u{EEB8}雲霧之湖 (18,35)\r\n");
    let clues = reader.read_new(temp.path(), true);

    assert_eq!(clues.len(), 1);
    assert_eq!(clues[0].name, "雲霧之湖");
    assert_eq!((clues[0].east, clues[0].south), (18, 35));
}

#[test]
fn first_read_can_skip_messages_written_before_detection_started() {
    let temp = tempdir().unwrap();
    write_log(temp.path(), "12:07:30\u{EEB8}舊座標 (13,78)\n");
    let mut reader = ChatLogReader::default();
    assert!(reader.read_new(temp.path(), false).is_empty());

    append_log(temp.path(), "12:08:00\u{EEB8}新座標 (18,35)\r\n");
    let clues = reader.read_new(temp.path(), false);

    assert_eq!(clues.len(), 1);
    assert_eq!(clues[0].name, "新座標");
}
