//! Small encodings used by the Markdown export: table cells, safe JSON
//! fences, TSV escaping, index ranges, presence maps and run-length lists.

use super::*;

/// Pure metadata/table/fence helpers.
pub(super) fn cell(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('|', "&#124;")
        .replace('`', "&#96;")
        .replace('[', "&#91;")
        .replace(']', "&#93;")
        .replace(['\r', '\n'], " ")
}

pub fn fence_safe_json(value: &Value) -> Result<String> {
    let text = serde_json::to_string(value)?;
    Ok(if text.contains("```") {
        text.replace("```", r"\u0060\u0060\u0060")
    } else {
        text
    })
}

/// Lossless TSV escaping (`\`, `\t`, `\r`, `\n`, plus `` ` `` when triple backticks occur).
pub fn tsv_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '\t' => out.push_str(r"\t"),
            '\r' => out.push_str(r"\r"),
            '\n' => out.push_str(r"\n"),
            c => out.push(c),
        }
    }
    if out.contains("```") {
        out = out.replace('`', r"\`");
    }
    out
}

pub fn tsv_unescape(text: &str) -> std::result::Result<String, &'static str> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('n') => out.push('\n'),
                Some('`') => out.push('`'),
                Some(_) => return Err("unknown TSV escape sequence"),
                None => return Err("dangling backslash in TSV"),
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexItem {
    Single(usize),
    Range(usize, usize),
}

impl Serialize for IndexItem {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Single(idx) => serializer.serialize_u64(*idx as u64),
            Self::Range(start, end) => [*start, *end].serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for IndexItem {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let val = Value::deserialize(deserializer)?;
        match val {
            Value::Number(n) => {
                let u = n
                    .as_u64()
                    .ok_or_else(|| serde::de::Error::custom("expected u64 index"))?;
                let idx = usize::try_from(u).map_err(serde::de::Error::custom)?;
                Ok(Self::Single(idx))
            }
            Value::Array(arr) if arr.len() == 2 => {
                let a = arr[0]
                    .as_u64()
                    .ok_or_else(|| serde::de::Error::custom("expected range start"))?;
                let b = arr[1]
                    .as_u64()
                    .ok_or_else(|| serde::de::Error::custom("expected range end"))?;
                let a = usize::try_from(a).map_err(serde::de::Error::custom)?;
                let b = usize::try_from(b).map_err(serde::de::Error::custom)?;
                if a > b {
                    return Err(serde::de::Error::custom("inverted index range"));
                }
                Ok(Self::Range(a, b))
            }
            _ => Err(serde::de::Error::custom("expected index scalar or [a,b]")),
        }
    }
}

/// Compresses strictly increasing indices into scalars and `[start, end]` pairs for runs `>= 3`.
pub fn compress_indices(sorted: &[usize]) -> Vec<IndexItem> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < sorted.len() {
        let start = sorted[i];
        let mut end = start;
        let mut j = i + 1;
        while j < sorted.len() && end.checked_add(1) == Some(sorted[j]) {
            end = sorted[j];
            j += 1;
        }
        let len = j - i;
        if len >= 3 {
            out.push(IndexItem::Range(start, end));
        } else {
            for &v in &sorted[i..j] {
                out.push(IndexItem::Single(v));
            }
        }
        i = j;
    }
    out
}

pub fn expand_indices(items: &[IndexItem]) -> Vec<usize> {
    let mut out = Vec::new();
    const MAX: usize = 1_000_000;
    for item in items {
        if out.len() >= MAX {
            return Vec::new();
        }
        match *item {
            IndexItem::Single(i) => out.push(i),
            IndexItem::Range(a, b) if b.saturating_sub(a) >= MAX - out.len() => return Vec::new(),
            IndexItem::Range(a, b) if a <= b => out.extend(a..=b),
            IndexItem::Range(_, _) => {}
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    Full,
    At(Vec<IndexItem>),
    OmitAt(Vec<IndexItem>),
}

impl Presence {
    pub fn from_indices(present: &[usize], frame_count: usize) -> Self {
        if present.len() == frame_count {
            return Self::Full;
        }
        let at = compress_indices(present);
        let mut absent = Vec::with_capacity(frame_count.saturating_sub(present.len()));
        let mut pi = 0;
        for idx in 0..frame_count {
            if present.get(pi) == Some(&idx) {
                pi += 1;
            } else {
                absent.push(idx);
            }
        }
        let omit = compress_indices(&absent);
        let at_len = serde_json::to_string(&at).map_or(usize::MAX, |s| 5 + s.len());
        let omit_len = serde_json::to_string(&omit).map_or(usize::MAX, |s| 10 + s.len());
        if at_len <= omit_len {
            Self::At(at)
        } else {
            Self::OmitAt(omit)
        }
    }

    pub fn expand(&self, frame_count: usize) -> Vec<usize> {
        match self {
            Self::Full => (0..frame_count).collect(),
            Self::At(items) => expand_indices(items),
            Self::OmitAt(items) => {
                let omitted: BTreeSet<usize> = expand_indices(items).into_iter().collect();
                (0..frame_count).filter(|i| !omitted.contains(i)).collect()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RleItem<T> {
    Single(T),
    Run(T, usize),
}

impl<T: Serialize> Serialize for RleItem<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Single(v) => v.serialize(serializer),
            Self::Run(v, count) => (v, count).serialize(serializer),
        }
    }
}

/// Mixed RLE: runs of length `>= 3` serialize as `[value, count]`; length 1 or 2 serialize as scalars.
pub fn encode_mixed_rle<T: Copy>(items: &[T], eq: impl Fn(&T, &T) -> bool) -> Vec<RleItem<T>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let head = items[i];
        let mut j = i + 1;
        while j < items.len() && eq(&head, &items[j]) {
            j += 1;
        }
        let count = j - i;
        if count >= 3 {
            out.push(RleItem::Run(head, count));
        } else {
            for _ in 0..count {
                out.push(RleItem::Single(head));
            }
        }
        i = j;
    }
    out
}

pub fn encode_f64_rle(items: &[f64]) -> Vec<RleItem<f64>> {
    encode_mixed_rle(items, |a, b| a.to_bits() == b.to_bits())
}
