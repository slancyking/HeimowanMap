//! Parse only the game's line label, never the full window title or display name.
//! Display language must not change the room key sent to the sync service.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Channel {
    pub server: String,
    pub line: String,
}

impl Channel {
    pub fn parse(label: &str) -> Self {
        let label = label.trim();
        if label.is_empty() || label.len() > 96 || label.chars().any(char::is_control) {
            return Self::default();
        }
        // The game normally uses "露比 I". Also accept a full-width space
        // and a Roman or numeric suffix directly attached to the realm.
        let split = label.find(char::is_whitespace).unwrap_or_else(|| {
            label
                .trim_end_matches(|c: char| {
                    c.is_ascii_digit() || matches!(c, 'i' | 'I' | 'v' | 'V' | 'x' | 'X' | 'Ⅰ'..='Ⅻ')
                })
                .len()
        });
        let (name, suffix) = label.split_at(split);
        let suffix = suffix.trim();
        let server = match name {
            "櫻之舞" | "樱之舞" => "樱之舞",
            "卡蓮" | "卡莲" => "卡莲",
            "露比" => "露比",
            "獅子座" | "獅子" | "狮子座" | "狮子" => "狮子",
            "歌姬" => "歌姬",
            "雙子座" | "雙子" | "双子座" | "双子" => "双子",
            // Other clients can advertise their own named realms, e.g. 牧羊座 II.
            other
                if !other.is_empty()
                    && !suffix.is_empty()
                    && other.chars().all(|c| ('一'..='鿿').contains(&c)) =>
            {
                other
            }
            _ => return Self::default(),
        };
        let line = match suffix {
            "Ⅰ" => "I",
            "Ⅱ" => "II",
            "Ⅲ" => "III",
            "Ⅳ" => "IV",
            "Ⅴ" => "V",
            "Ⅵ" => "VI",
            "Ⅶ" => "VII",
            "Ⅷ" => "VIII",
            "Ⅸ" => "IX",
            "Ⅹ" => "X",
            "Ⅺ" => "XI",
            "Ⅻ" => "XII",
            other => other,
        };
        let number = line.trim_end_matches(['线', '線']);
        let line = if !number.is_empty()
            && (number.bytes().all(|b| b.is_ascii_digit())
                || number.chars().all(|c| "IVXivx".contains(c))
                || number.chars().all(|c| "一二三四五六七八九十".contains(c)))
        {
            line.to_ascii_uppercase().replace('線', "线")
        } else {
            String::new()
        };
        Self {
            server: server.into(),
            line,
        }
    }

    pub fn ready_for(&self, profile: cg_core::ClientKind) -> bool {
        self.complete()
            || (profile == cg_core::ClientKind::BlueCg
                && !self.server.is_empty()
                && self.line.is_empty())
    }
    pub fn complete(&self) -> bool {
        !self.server.is_empty()
            && !self.line.is_empty()
            && self.server.len() + 1 + self.line.len() <= 96
    }
}
