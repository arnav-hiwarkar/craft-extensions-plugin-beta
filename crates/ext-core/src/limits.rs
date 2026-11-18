#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub cbor_depth: usize,
    pub json_depth: usize,
    pub ui_depth: usize,
    pub surface_nodes: usize,
    pub draw_ops: usize,
    pub component_props_bytes: usize,
    pub frame_bytes: usize,
    pub payload_bytes: usize,
    pub form_params: usize,
    pub form_cond_depth: usize,
    pub form_cond_nodes: usize,
    pub path_bytes: usize,
    pub path_segment_bytes: usize,
    pub path_depth: usize,
}

pub const LIMITS: Limits = Limits {
    cbor_depth: 64,
    json_depth: 64,
    ui_depth: 64,
    surface_nodes: 20_000,
    draw_ops: 20_000,
    component_props_bytes: 64 * 1024,
    frame_bytes: 16 * 1024 * 1024,
    payload_bytes: 8 * 1024 * 1024,
    form_params: 128,
    form_cond_depth: 16,
    form_cond_nodes: 256,
    path_bytes: 200,
    path_segment_bytes: 64,
    path_depth: 8,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitError {
    TooLarge { max: usize },
    TooDeep { max: usize },
    TooMany { max: usize },
    Malformed,
}

impl std::fmt::Display for LimitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge { max } => write!(f, "larger than {max} bytes"),
            Self::TooDeep { max } => write!(f, "nested deeper than {max} levels"),
            Self::TooMany { max } => write!(f, "more than {max} items"),
            Self::Malformed => f.write_str("malformed data"),
        }
    }
}

impl std::error::Error for LimitError {}

fn at_most(len: usize, max: usize) -> Result<(), LimitError> {
    if len > max { Err(LimitError::TooLarge { max }) } else { Ok(()) }
}

impl Limits {
    pub fn check_frame(&self, len: usize) -> Result<(), LimitError> {
        at_most(len, self.frame_bytes)
    }

    pub fn check_payload(&self, len: usize) -> Result<(), LimitError> {
        at_most(len, self.payload_bytes)
    }

    pub fn check_surface(&self, nodes: usize, depth: usize) -> Result<(), LimitError> {
        if nodes > self.surface_nodes {
            return Err(LimitError::TooMany { max: self.surface_nodes });
        }
        if depth > self.ui_depth {
            return Err(LimitError::TooDeep { max: self.ui_depth });
        }
        Ok(())
    }

    pub fn check_json(&self, bytes: &[u8]) -> Result<(), LimitError> {
        self.check_payload(bytes.len())?;
        let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
        for &b in bytes {
            if in_string {
                match (escaped, b) {
                    (true, _) => escaped = false,
                    (false, b'\\') => escaped = true,
                    (false, b'"') => in_string = false,
                    _ => {}
                }
                continue;
            }
            match b {
                b'"' => in_string = true,
                b'[' | b'{' => {
                    depth += 1;
                    if depth > self.json_depth {
                        return Err(LimitError::TooDeep { max: self.json_depth });
                    }
                }
                b']' | b'}' => depth = depth.checked_sub(1).ok_or(LimitError::Malformed)?,
                _ => {}
            }
        }
        if in_string || depth != 0 { Err(LimitError::Malformed) } else { Ok(()) }
    }

    pub fn check_cbor(&self, bytes: &[u8]) -> Result<(), LimitError> {
        self.check_payload(bytes.len())?;
        Cbor { bytes, pos: 0, open: Vec::new(), max_depth: self.cbor_depth }.scan()
    }
}

struct Cbor<'a> {
    bytes: &'a [u8],
    pos: usize,
    open: Vec<Option<u64>>,
    max_depth: usize,
}

impl Cbor<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], LimitError> {
        let end = self.pos.checked_add(n).ok_or(LimitError::Malformed)?;
        let slice = self.bytes.get(self.pos..end).ok_or(LimitError::Malformed)?;
        self.pos = end;
        Ok(slice)
    }

    fn argument(&mut self, info: u8) -> Result<Option<u64>, LimitError> {
        let width = match info {
            0..=23 => return Ok(Some(u64::from(info))),
            24 => 1,
            25 => 2,
            26 => 4,
            27 => 8,
            31 => return Ok(None),
            _ => return Err(LimitError::Malformed),
        };
        Ok(Some(self.take(width)?.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b))))
    }

    fn remaining(&self) -> u64 {
        u64::try_from(self.bytes.len().saturating_sub(self.pos)).unwrap_or(u64::MAX)
    }

    fn open(&mut self, items: Option<u64>) -> Result<(), LimitError> {
        if self.open.len() >= self.max_depth {
            return Err(LimitError::TooDeep { max: self.max_depth });
        }
        if items.is_some_and(|n| n > self.remaining()) {
            return Err(LimitError::Malformed);
        }
        self.open.push(items);
        Ok(())
    }

    fn finish_item(&mut self) {
        while let Some(Some(left)) = self.open.last_mut() {
            *left -= 1;
            if *left > 0 {
                return;
            }
            self.open.pop();
        }
    }

    fn scan(mut self) -> Result<(), LimitError> {
        loop {
            let [head] = *self.take(1)? else { return Err(LimitError::Malformed) };
            let (major, info) = (head >> 5, head & 0x1f);
            let arg = self.argument(info)?;
            let complete = match (major, arg) {
                (0 | 1, Some(_)) => true,
                (2 | 3, Some(len)) => {
                    let len = usize::try_from(len).map_err(|_| LimitError::Malformed)?;
                    self.take(len)?;
                    true
                }
                (2..=5, None) => {
                    self.open(None)?;
                    false
                }
                (4, Some(0)) | (5, Some(0)) => true,
                (4, Some(n)) => {
                    self.open(Some(n))?;
                    false
                }
                (5, Some(n)) => {
                    self.open(Some(n.checked_mul(2).ok_or(LimitError::Malformed)?))?;
                    false
                }
                (6, Some(_)) => {
                    self.open(Some(1))?;
                    false
                }
                (7, Some(_)) => true,
                (7, None) => {
                    if self.open.pop() != Some(None) {
                        return Err(LimitError::Malformed);
                    }
                    true
                }
                _ => return Err(LimitError::Malformed),
            };
            if complete {
                self.finish_item();
                if self.open.is_empty() {
                    return if self.pos == self.bytes.len() { Ok(()) } else { Err(LimitError::Malformed) };
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocLimits {
    pub max_depth: usize,
    pub max_nodes: usize,
}

impl DocLimits {
    pub fn check(&self, depth: usize, nodes: usize) -> Result<(), LimitError> {
        if depth > self.max_depth {
            return Err(LimitError::TooDeep { max: self.max_depth });
        }
        if nodes > self.max_nodes {
            return Err(LimitError::TooMany { max: self.max_nodes });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Node;

    fn json_nested(depth: usize) -> Vec<u8> {
        format!("{}{}", "[".repeat(depth), "]".repeat(depth)).into_bytes()
    }

    fn cbor_nested(depth: usize) -> Vec<u8> {
        let mut bytes = vec![0x81; depth];
        bytes.push(0x00);
        bytes
    }

    fn ui_nested(depth: usize) -> Node {
        (0..depth).fold(Node::Separator, |child, _| Node::Column { children: vec![child] })
    }

    #[test]
    fn limits_table_depth_64_for_cbor_json_ui() {
        assert_eq!((LIMITS.cbor_depth, LIMITS.json_depth, LIMITS.ui_depth), (64, 64, 64));
        assert_eq!((crate::ui::MAX_DEPTH, crate::ui::tree::limits::MAX_DEPTH), (64, 64));
        assert_eq!(LIMITS.check_json(&json_nested(64)), Ok(()));
        assert_eq!(LIMITS.check_json(&json_nested(65)), Err(LimitError::TooDeep { max: 64 }));
        assert_eq!(LIMITS.check_json(br#"{"a":"[[[[[[[[","b":[1,{"c":"\"]"}]}"#), Ok(()));
        assert_eq!(LIMITS.check_cbor(&cbor_nested(64)), Ok(()));
        assert_eq!(LIMITS.check_cbor(&cbor_nested(65)), Err(LimitError::TooDeep { max: 64 }));
        assert_eq!(LIMITS.check_cbor(&[0x9f, 0xbf, 0x61, b'k', 0x9f, 0xff, 0xff, 0xff]), Ok(()));
        assert_eq!(ui_nested(64).validate(), Ok(()));
        assert!(ui_nested(65).validate().is_err());
    }

    #[test]
    fn limits_surface_20000_nodes() {
        assert_eq!(LIMITS.surface_nodes, 20_000);
        assert_eq!((crate::ui::MAX_NODES, crate::ui::tree::limits::MAX_NODES), (20_000, 20_000));
        assert_eq!(LIMITS.check_surface(20_000, 64), Ok(()));
        assert_eq!(LIMITS.check_surface(20_001, 1), Err(LimitError::TooMany { max: 20_000 }));
        let column = |n: usize| Node::Column { children: vec![Node::Separator; n] };
        assert_eq!(column(19_999).validate(), Ok(()));
        assert!(column(20_000).validate().is_err());
    }

    #[test]
    fn doclimits_refuse_over_nesting() {
        let doc = DocLimits { max_depth: 8, max_nodes: 100 };
        assert_eq!(doc.check(8, 100), Ok(()));
        assert_eq!(doc.check(9, 1), Err(LimitError::TooDeep { max: 8 }));
        assert_eq!(doc.check(1, 101), Err(LimitError::TooMany { max: 100 }));
    }

    #[test]
    fn limits_checked_before_allocation() {
        assert_eq!(LIMITS.check_payload(8 * 1024 * 1024), Ok(()));
        assert_eq!(LIMITS.check_payload(8 * 1024 * 1024 + 1), Err(LimitError::TooLarge { max: 8 * 1024 * 1024 }));
        assert_eq!(LIMITS.check_frame(16 * 1024 * 1024 + 1), Err(LimitError::TooLarge { max: 16 * 1024 * 1024 }));
        let oversized = vec![b' '; LIMITS.payload_bytes + 1];
        assert_eq!(LIMITS.check_json(&oversized), Err(LimitError::TooLarge { max: LIMITS.payload_bytes }));
        assert_eq!(LIMITS.check_cbor(&oversized), Err(LimitError::TooLarge { max: LIMITS.payload_bytes }));
        assert_eq!(LIMITS.check_cbor(&[0x9b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]), Err(LimitError::Malformed));
        assert_eq!(LIMITS.check_cbor(&[0x5a, 0x40, 0x00, 0x00, 0x00]), Err(LimitError::Malformed));
        assert_eq!(LIMITS.check_cbor(&[0xbb, 0x80, 0, 0, 0, 0, 0, 0, 0]), Err(LimitError::Malformed));
        assert_eq!(LIMITS.check_json(b"[]]"), Err(LimitError::Malformed));
        assert_eq!(LIMITS.check_cbor(&[0x00, 0x00]), Err(LimitError::Malformed));
    }
}
