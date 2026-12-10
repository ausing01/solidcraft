//! The work offset a setup calls: `G54` to `G59`, written the way a machinist does.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A fixture offset, `G54` to `G59`. It is saved and given as its code (`"G54"`); designs saved
/// before that wrote the number alone (`54`), which still reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkOffset(u8);

impl WorkOffset {
    /// `G54`, the offset a setup has unless told otherwise.
    pub const G54: WorkOffset = WorkOffset(54);
    /// Every offset, in order.
    pub const ALL: [WorkOffset; 6] = [WorkOffset(54), WorkOffset(55), WorkOffset(56), WorkOffset(57), WorkOffset(58), WorkOffset(59)];

    /// The offset with this G number (54 to 59).
    pub fn from_number(n: u64) -> Option<WorkOffset> {
        u8::try_from(n).ok().filter(|n| (54..=59).contains(n)).map(WorkOffset)
    }

    /// The offset a text names: `G54`, `g55`, `G 56` or the bare number `57`.
    pub fn parse(text: &str) -> Option<WorkOffset> {
        let t = text.trim();
        let digits = t.strip_prefix(['G', 'g']).unwrap_or(t).trim();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse::<u64>().ok().and_then(WorkOffset::from_number)
    }

    /// The G number (54 to 59).
    pub fn number(self) -> u8 {
        self.0
    }

    /// The code a program calls it by: `G54`.
    pub fn code(self) -> String {
        format!("G{}", self.0)
    }
}

impl Default for WorkOffset {
    fn default() -> Self {
        WorkOffset::G54
    }
}

impl std::fmt::Display for WorkOffset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "G{}", self.0)
    }
}

impl Serialize for WorkOffset {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.code())
    }
}

impl<'de> Deserialize<'de> for WorkOffset {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Given {
            Number(u64),
            Text(String),
        }
        let wrong = || serde::de::Error::custom("the work offset is G54 to G59");
        match Given::deserialize(d)? {
            Given::Number(n) => WorkOffset::from_number(n).ok_or_else(wrong),
            Given::Text(t) => WorkOffset::parse(&t).ok_or_else(wrong),
        }
    }
}
