//! Game identity parsing for line names and character names.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientTextEncoding {
    Big5,
    Gbk,
}

impl ClientTextEncoding {
    fn decode(self, raw: &[u8]) -> String {
        let (text, _, _) = match self {
            Self::Big5 => encoding_rs::BIG5.decode(raw),
            Self::Gbk => encoding_rs::GBK.decode(raw),
        };
        text.into_owned()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryIdentity {
    pub line_name: String,
    pub character_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub line_name: String,
    pub character_name: String,
}

impl Identity {
    pub fn resolve(title: &str, memory: Option<&MemoryIdentity>) -> Self {
        let memory_line = memory
            .map(|value| value.line_name.trim())
            .unwrap_or_default();
        let memory_character = memory
            .map(|value| value.character_name.trim())
            .unwrap_or_default();
        let character_name = if memory_character.is_empty() {
            extract_character_name(title)
        } else {
            memory_character.to_owned()
        };
        Self {
            line_name: extract_line_name(title, memory_line),
            character_name,
        }
    }
}

pub fn decode_character_name(raw: &[u8]) -> String {
    decode_character_name_with(raw, ClientTextEncoding::Big5)
}

pub fn decode_character_name_with(raw: &[u8], encoding: ClientTextEncoding) -> String {
    let end = raw
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(raw.len());
    encoding.decode(&raw[..end]).trim().to_owned()
}

pub fn decode_line_name(raw: &[u8]) -> String {
    decode_line_name_with(raw, ClientTextEncoding::Big5)
}

pub fn decode_line_name_with(raw: &[u8], encoding: ClientTextEncoding) -> String {
    let text = encoding.decode(raw);
    let end = text
        .find(['】', '，', '\r', '\n', '\0'])
        .unwrap_or(text.len());
    text[..end].trim().to_owned()
}

pub fn extract_line_name(title: &str, memory_line_name: &str) -> String {
    if let Some(start) = title.find('[') {
        let remainder = &title[start + 1..];
        if let Some(end) = remainder.find(']') {
            let line = remainder[..end].trim();
            if !line.is_empty() {
                return line.to_owned();
            }
        }
    }
    memory_line_name.trim().to_owned()
}

pub fn extract_character_name(title: &str) -> String {
    let lower = title.to_ascii_lowercase();
    let Some(marker) = lower.find("name:") else {
        return String::new();
    };
    let start = marker + "name:".len();
    let possible_ends = [" hp:", " mp:", " lv:", " exp:", " map:"];
    let end = possible_ends
        .iter()
        .filter_map(|terminator| lower[start..].find(terminator).map(|offset| start + offset))
        .min()
        .unwrap_or(title.len());
    title[start..end].trim().to_owned()
}

pub fn format_display_name(line_name: &str, character_name: &str) -> String {
    let line_name = line_name.trim();
    let character_name = character_name.trim();
    match (line_name.is_empty(), character_name.is_empty()) {
        (false, false) => format!("{line_name} · {character_name}"),
        (false, true) => line_name.to_owned(),
        (true, false) => character_name.to_owned(),
        (true, true) => String::new(),
    }
}
