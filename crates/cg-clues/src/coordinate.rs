use cg_core::Cell;

pub fn parse_coordinate(text: &str) -> Option<Cell> {
    let normalized = normalize(text);
    if normalized.contains('-') {
        return None;
    }
    let mut numbers = Vec::new();
    let mut current = String::new();
    for ch in normalized.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if !current.is_empty() {
            numbers.push(current.parse::<i32>().ok()?);
            current.clear();
        }
    }
    if !current.is_empty() {
        numbers.push(current.parse::<i32>().ok()?);
    }
    if numbers.len() != 2 || numbers.iter().any(|value| *value < 0) {
        return None;
    }
    Some(Cell::new(numbers[0], numbers[1]))
}

fn normalize(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\u{FF10}'..='\u{FF19}' => char::from_u32(ch as u32 - 0xFF10 + b'0' as u32).unwrap(),
            '\u{FF0D}' => '-',
            _ => ch,
        })
        .collect()
}
