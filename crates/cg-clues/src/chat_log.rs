use crate::CoordinateClue;
use regex::Regex;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const FIRST_READ_TAIL: u64 = 64 * 1024;
const MAX_LOGICAL_LINE: usize = 16 * 1024;

#[derive(Default)]
pub struct ChatLogReader {
    current_path: Option<PathBuf>,
    offset: u64,
    pending: Vec<u8>,
    initialized: bool,
}

impl ChatLogReader {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn read_new(&mut self, game_dir: &Path, include_existing: bool) -> Vec<CoordinateClue> {
        let Some((path, length)) = latest_log(game_dir) else {
            self.reset();
            return Vec::new();
        };
        let path_changed = self
            .current_path
            .as_ref()
            .is_none_or(|current| current != &path);
        if path_changed || length < self.offset {
            let include = include_existing || (self.initialized && !path_changed);
            self.current_path = Some(path.clone());
            self.offset = if include {
                length.saturating_sub(FIRST_READ_TAIL)
            } else {
                length
            };
            self.pending.clear();
            self.initialized = true;
        }
        if length == self.offset {
            return Vec::new();
        }

        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(_) => return Vec::new(),
        };
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut appended = Vec::new();
        if file.read_to_end(&mut appended).is_err() {
            return Vec::new();
        }
        self.offset = self
            .offset
            .saturating_add(u64::try_from(appended.len()).unwrap_or(u64::MAX));

        let mut data = std::mem::take(&mut self.pending);
        data.extend_from_slice(&appended);
        let Some(last_newline) = data.iter().rposition(|value| *value == b'\n') else {
            self.pending = data;
            return Vec::new();
        };
        self.pending = data[last_newline + 1..].to_vec();
        parse_complete_lines(&data[..=last_newline])
    }
}

fn latest_log(game_dir: &Path) -> Option<(PathBuf, u64)> {
    let log_dir = game_dir.join("Log");
    let entries = fs::read_dir(log_dir).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !is_chat_log_name(&name.to_string_lossy()) {
            continue;
        }
        let metadata = entry.metadata().ok()?;
        if metadata.is_file() {
            candidates.push((metadata.modified().ok(), entry.path(), metadata.len()));
        }
    }
    candidates
        .into_iter()
        .max_by_key(|(modified, _, _)| *modified)
        .map(|(_, path, length)| (path, length))
}

fn is_chat_log_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    bytes.len() == 15
        && lower.starts_with("chat_")
        && lower.ends_with(".txt")
        && bytes[5..11].iter().all(u8::is_ascii_digit)
}

fn parse_complete_lines(data: &[u8]) -> Vec<CoordinateClue> {
    let mut clues = Vec::new();
    for raw_line in data.split(|value| *value == b'\n') {
        let raw_line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if raw_line.is_empty() || raw_line.len() > MAX_LOGICAL_LINE {
            continue;
        }
        let (line, _, _) = encoding_rs::BIG5.decode(raw_line);
        if let Some(clue) = parse_line(&line) {
            clues.push(clue);
        }
    }
    clues
}

fn parse_line(line: &str) -> Option<CoordinateClue> {
    static TIME: OnceLock<Regex> = OnceLock::new();
    static CLUE: OnceLock<Regex> = OnceLock::new();
    let time = TIME.get_or_init(|| {
        Regex::new(r"(?P<hour>\d{1,2}):(?P<minute>\d{2}):(?P<second>\d{2})").unwrap()
    });
    let clue = CLUE.get_or_init(|| {
        Regex::new(r"^(?P<name>.+?)\s*\(\s*(?P<east>\d{1,4})\s*,\s*(?P<south>\d{1,4})\s*\)\s*$")
            .unwrap()
    });

    let time_match = time.find(line)?;
    let mut body = line[time_match.end()..].trim();
    body = body.trim_start_matches(is_noise);
    while let Some(entity) = body.strip_prefix("&#") {
        let Some(end) = entity.find(';') else {
            break;
        };
        if end == 0 || !entity[..end].chars().all(|ch| ch.is_ascii_digit()) {
            break;
        }
        body = entity[end + 1..].trim_start_matches(is_noise);
    }
    if body.contains(':') || body.contains('：') {
        return None;
    }
    let captures = clue.captures(body)?;
    let name = captures.name("name")?.as_str().trim();
    if name.is_empty() || name.chars().count() > 64 {
        return None;
    }
    let east = captures.name("east")?.as_str().parse::<i32>().ok()?;
    let south = captures.name("south")?.as_str().parse::<i32>().ok()?;
    Some(CoordinateClue::new(name, east, south))
}

fn is_noise(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '?' | '@' | '\u{FFFD}')
        || ('\u{E000}'..='\u{F8FF}').contains(&ch)
}
