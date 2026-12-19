//! Parse the desktop and CLI search syntax once, before traversing the snapshot.

#[derive(Debug)]
pub(crate) struct SearchQuery {
    pub tokens: Vec<String>,
    pub files: bool,
    pub directories: bool,
    pub min_bytes: u64,
    pub max_bytes: u64,
}

impl SearchQuery {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut query = Self {
            tokens: Vec::new(),
            files: true,
            directories: true,
            min_bytes: 0,
            max_bytes: u64::MAX,
        };
        if raw.trim().is_empty() {
            return None;
        }
        for token in raw.split_whitespace().map(str::to_lowercase) {
            match token.as_str() {
                "type:file" => query.directories = false,
                "type:dir" => query.files = false,
                _ => {
                    let Some((op, bytes, fractional)) = parse_bound(&token) else {
                        query.tokens.push(token);
                        continue;
                    };
                    match op {
                        ">" => query.min_bytes = query.min_bytes.max(bytes.checked_add(1)?),
                        ">=" => {
                            query.min_bytes =
                                query.min_bytes.max(bytes.checked_add(fractional as u64)?)
                        }
                        "<" => {
                            query.max_bytes =
                                query.max_bytes.min(bytes.checked_sub(!fractional as u64)?)
                        }
                        "<=" => query.max_bytes = query.max_bytes.min(bytes),
                        _ => unreachable!(),
                    }
                }
            }
        }
        (query.min_bytes <= query.max_bytes && (query.files || query.directories)).then_some(query)
    }

    pub fn matches_size(&self, bytes: u64) -> bool {
        (self.min_bytes..=self.max_bytes).contains(&bytes)
    }
}

// Shift the decimal point without floating-point rounding at strict boundaries.
// The boolean records whether there is a nonzero fraction of a byte left over.
fn parse_bound(token: &str) -> Option<(&str, u64, bool)> {
    let op = [">=", "<=", ">", "<"]
        .into_iter()
        .find(|op| token.starts_with(op))?;
    let value = &token[op.len()..];
    let (number, unit) = value.split_at(
        value
            .find(|c: char| c.is_ascii_alphabetic())
            .unwrap_or(value.len()),
    );
    let places = match unit {
        "" | "b" => 0,
        "k" | "kb" => 3,
        "m" | "mb" => 6,
        "g" | "gb" => 9,
        "t" | "tb" => 12,
        _ => return None,
    };
    let (whole, fraction) = match number.split_once('.') {
        Some((_, "")) => return None,
        Some(parts) => parts,
        None => (number, ""),
    };
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut bytes = whole.parse::<u64>().ok()?;
    for i in 0..places {
        let digit = fraction.as_bytes().get(i).copied().unwrap_or(b'0') - b'0';
        bytes = bytes.checked_mul(10)?.checked_add(u64::from(digit))?;
    }
    let fractional = fraction.bytes().skip(places).any(|b| b != b'0');
    Some((op, bytes, fractional))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_intersect_and_respect_fractional_bytes() {
        let query = SearchQuery::parse("Logs TYPE:file >1k >=1.5KB <2K <=3mb").unwrap();
        assert_eq!(query.tokens, ["logs"]);
        assert!(query.files && !query.directories);
        assert_eq!((query.min_bytes, query.max_bytes), (1500, 1999));
        let exact = SearchQuery::parse(">=0.0000000011g <2.1b").unwrap();
        assert_eq!((exact.min_bytes, exact.max_bytes), (2, 2));
        assert_eq!(SearchQuery::parse(">1.001K").unwrap().min_bytes, 1002);
        for invalid in [
            "<0",
            ">1 <=1",
            "type:dir type:file",
            ">18446744073709551615",
        ] {
            assert!(SearchQuery::parse(invalid).is_none());
        }
    }

    #[test]
    fn unknown_syntax_stays_literal() {
        let query = SearchQuery::parse("type:report >. <1. >1x >1.2.3 中文").unwrap();
        assert_eq!(
            query.tokens,
            ["type:report", ">.", "<1.", ">1x", ">1.2.3", "中文"]
        );
    }
}
