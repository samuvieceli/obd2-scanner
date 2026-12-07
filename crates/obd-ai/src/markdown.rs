//! Markdown export (`v3.0.0`) for recorded trips and debug sessions.
//! Supports `Direct` (agent-readable blocks + safe TSV) and `Code`
//! (positional arrays + embedded stdlib-only Python decoder).

pub mod metadata;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use obd_core::{
    report::RecordingReport,
    session::{Frame, Session},
};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::{
    Error, Result,
    debug::read,
    privacy::{Filter, Privacy, sensitive_key},
};

pub use metadata::{BLOCK_MS, SCHEMA_VERSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisFormat {
    Direct,
    Code,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Annotation<'a> {
    Marker { time_ms: u64, name: &'a str },
    Excerpt { start_ms: u64, end_ms: u64 },
}

/// Pure metadata/table/fence helpers.
fn cell(text: &str) -> String {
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
                Ok(Self::Single(u as usize))
            }
            Value::Array(arr) if arr.len() == 2 => {
                let a = arr[0]
                    .as_u64()
                    .ok_or_else(|| serde::de::Error::custom("expected range start"))?;
                let b = arr[1]
                    .as_u64()
                    .ok_or_else(|| serde::de::Error::custom("expected range end"))?;
                Ok(Self::Range(a as usize, b as usize))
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
        while j < sorted.len() && sorted[j] == end + 1 {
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
    for item in items {
        match *item {
            IndexItem::Single(i) => out.push(i),
            IndexItem::Range(a, b) => out.extend(a..=b),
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

pub const PYTHON_DECODER: &str = r#"#!/usr/bin/env python3
import json, re, sys

def unrle(seq):
    out = []
    for x in seq:
        out.extend([x[0]] * x[1] if isinstance(x, list) else [x])
    return out

def exp_idx(spec):
    out = []
    for x in spec:
        out.extend(range(x[0], x[1] + 1) if isinstance(x, list) else [x])
    return out

def decode_md(text):
    chans, ecu_cur, frames, dbg, cats, dirs = [], {}, [], [], [], []
    for kind, body in re.findall(r"```(\w+)\n(.*?)```", text, re.S):
        if kind != "jsonl":
            continue
        for line in body.splitlines():
            if not line:
                continue
            row = json.loads(line)
            if isinstance(row, dict):
                chans = row.get("channels", chans)
                cats, dirs = row.get("cats", cats), row.get("dirs", dirs)
            elif row and isinstance(row[0], str):
                row += [None] * (7 - len(row))
                bid, t0, dts, readings, miss, prec, spd = row[:7]
                dts = unrle(dts)
                n, t = len(dts), t0
                bf = [{"block": bid, "t_ms": (t := t + dt), "values": {}, "ages": {}, "sources": {}, "missing": []} for dt in dts]
                for idx in exp_idx(prec or []):
                    bf[idx]["precise"] = True
                if spd is not None:
                    for i, a in enumerate(unrle(spd)):
                        if a is not None:
                            bf[i]["speed_age_ms"] = a
                for i, ks in (miss or []):
                    bf[i]["missing"] = [chans[k] for k in ks]
                for r in readings:
                    r += [None] * (6 - len(r))
                    ch, vals, pm, ps, ages, ecus = chans[r[0]], unrle(r[1]), r[2], r[3], r[4], r[5]
                    idxs = list(range(n)) if pm == 0 else (exp_idx(ps) if pm == 1 else [i for i in range(n) if i not in set(exp_idx(ps))])
                    au = unrle(ages) if ages is not None else [None] * len(vals)
                    ep = dict(ecus or [])
                    for vi, fi in enumerate(idxs):
                        if vi in ep:
                            ecu_cur[ch] = ep[vi]
                        bf[fi]["values"][ch] = vals[vi]
                        if au[vi] is not None:
                            bf[fi]["ages"][ch] = au[vi]
                        if ecu_cur.get(ch) is not None:
                            bf[fi]["sources"][ch] = ecu_cur[ch]
                frames.extend(bf)
            elif row and isinstance(row[0], int):
                row += [None] * (6 - len(row))
                ms, ci, di, dur, txt, data = row[:6]
                dbg.append({"ms": ms, "cat": cats[ci], "dir": dirs[di] if di is not None else None, "dur_ms": dur, "text": txt, "data": data})
    return {"channels": chans, "frames": frames, "debug": dbg}

if __name__ == "__main__":
    with open(sys.argv[1], encoding="utf-8") as f:
        print(json.dumps(decode_md(f.read()), ensure_ascii=False))"#;

struct PreparedColumn<'a> {
    key: &'a str,
    values: Vec<RleItem<f64>>,
    presence: Presence,
    ages_ms: Vec<RleItem<Option<u64>>>,
    ecu: Vec<(usize, Option<u32>)>,
}

struct PreparedBlock<'a> {
    block: String,
    start_ms: u64,
    frames_dt_ms: Vec<RleItem<u64>>,
    columns: Vec<PreparedColumn<'a>>,
    missing: Vec<(usize, Vec<&'a str>)>,
    precise: Vec<IndexItem>,
    speed_ages_rle: Vec<RleItem<Option<u64>>>,
}

#[derive(Default)]
struct ColumnBuilder<'a> {
    key: &'a str,
    values: Vec<f64>,
    at: Vec<usize>,
    ages: Vec<Option<u64>>,
    ecu: Vec<(usize, Option<u32>)>,
}

fn prepare_block<'a>(
    idx: usize,
    frames: &'a [Frame],
    privacy: Privacy,
    ecu_state: &mut BTreeMap<&'a str, Option<u32>>,
) -> PreparedBlock<'a> {
    let private = privacy == Privacy::Private;
    let start_ms = frames[0].t_ms / BLOCK_MS * BLOCK_MS;
    let mut prev_ms = start_ms;
    let mut dts = Vec::with_capacity(frames.len());
    let mut builders: BTreeMap<&'a str, ColumnBuilder<'a>> = BTreeMap::new();
    let mut missing = Vec::new();
    let mut precise_indices = Vec::new();
    let mut speed_ages = Vec::with_capacity(frames.len());
    let mut any_speed_age = false;

    for (index, frame) in frames.iter().enumerate() {
        let dt = frame.t_ms.saturating_sub(prev_ms);
        prev_ms = frame.t_ms;
        dts.push(dt);
        let frame_missing: Vec<&'a str> = frame
            .missing
            .iter()
            .map(String::as_str)
            .filter(|key| !private || !sensitive_key(key))
            .collect();
        if !frame_missing.is_empty() {
            missing.push((index, frame_missing));
        }
        if frame.precise {
            precise_indices.push(index);
        }
        if frame.speed_age_ms.is_some() {
            any_speed_age = true;
        }
        speed_ages.push(frame.speed_age_ms);

        for (pos, (key, &value)) in frame.values.iter().enumerate() {
            if private && sensitive_key(key) {
                continue;
            }
            let builder = builders.entry(key).or_insert_with(|| ColumnBuilder {
                key,
                ..Default::default()
            });
            let sender = frame.sources.get(key).map(|&id| id as u32);
            let prev_sender = ecu_state.get(key).copied().flatten();
            if sender != prev_sender {
                builder.ecu.push((builder.values.len(), sender));
                ecu_state.insert(key, sender);
            }
            builder.values.push(value);
            builder.at.push(index);
            builder.ages.push(frame.sample_ages_ms.get(pos).copied());
        }
    }

    let columns = builders
        .into_values()
        .map(|b| {
            let ages_ms = if b.ages.iter().all(Option::is_none) {
                Vec::new()
            } else {
                encode_mixed_rle(&b.ages, |a, b| a == b)
            };
            PreparedColumn {
                key: b.key,
                values: encode_f64_rle(&b.values),
                presence: Presence::from_indices(&b.at, frames.len()),
                ages_ms,
                ecu: b.ecu,
            }
        })
        .collect();

    PreparedBlock {
        block: format!("B{idx:03}"),
        start_ms,
        frames_dt_ms: encode_mixed_rle(&dts, |a, b| a == b),
        columns,
        missing,
        precise: compress_indices(&precise_indices),
        speed_ages_rle: if any_speed_age {
            encode_mixed_rle(&speed_ages, |a, b| a == b)
        } else {
            Vec::new()
        },
    }
}

#[derive(Serialize)]
struct DirectReadingColumn<'b> {
    values: &'b [RleItem<f64>],
    #[serde(skip_serializing_if = "slice_is_empty")]
    at: &'b [IndexItem],
    #[serde(skip_serializing_if = "slice_is_empty")]
    omit_at: &'b [IndexItem],
    #[serde(skip_serializing_if = "slice_is_empty")]
    ages_ms: &'b [RleItem<Option<u64>>],
    #[serde(skip_serializing_if = "slice_is_empty")]
    ecu: &'b [(usize, Option<u32>)],
}

fn slice_is_empty<T>(s: &[T]) -> bool {
    s.is_empty()
}

#[derive(Serialize)]
struct DirectBlock<'b> {
    block: &'b str,
    start_ms: u64,
    frames_dt_ms: &'b [RleItem<u64>],
    readings: BTreeMap<&'b str, DirectReadingColumn<'b>>,
    #[serde(skip_serializing_if = "slice_is_empty")]
    missing: &'b [(usize, Vec<&'b str>)],
    #[serde(skip_serializing_if = "slice_is_empty")]
    precise: &'b [IndexItem],
    #[serde(skip_serializing_if = "slice_is_empty")]
    speed_ages_rle: &'b [RleItem<Option<u64>>],
}

impl<'b> DirectBlock<'b> {
    fn from_prepared<'a: 'b>(block: &'b PreparedBlock<'a>) -> Self {
        let mut readings = BTreeMap::new();
        for col in &block.columns {
            let (at, omit_at): (&[IndexItem], &[IndexItem]) = match &col.presence {
                Presence::Full => (&[], &[]),
                Presence::At(items) => (items.as_slice(), &[]),
                Presence::OmitAt(items) => (&[], items.as_slice()),
            };
            readings.insert(
                col.key,
                DirectReadingColumn {
                    values: &col.values,
                    at,
                    omit_at,
                    ages_ms: &col.ages_ms,
                    ecu: &col.ecu,
                },
            );
        }
        Self {
            block: &block.block,
            start_ms: block.start_ms,
            frames_dt_ms: &block.frames_dt_ms,
            readings,
            missing: &block.missing,
            precise: &block.precise,
            speed_ages_rle: &block.speed_ages_rle,
        }
    }
}

/// Pre-processed session and debug payload reused when emitting both Direct and Code Markdown files.
pub struct PreparedExport<'a> {
    context_json: Option<String>,
    channels: Vec<&'a str>,
    blocks: Vec<PreparedBlock<'a>>,
    debug: Option<(String, Vec<(i64, Value)>)>,
}

pub struct Export<'a> {
    pub vin: Option<&'a str>,
    pub profile_name: Option<&'a str>,
    pub session: Option<&'a Session>,
    pub report: Option<&'a RecordingReport>,
    pub annotations: &'a [Annotation<'a>],
    pub debug: Option<(&'a Path, &'a str)>,
    pub debug_jsonl: Option<&'a Path>,
    pub privacy: Privacy,
    pub portuguese: bool,
}

impl Export<'_> {
    fn text<'a>(&self, pt: &'a str, en: &'a str) -> &'a str {
        if self.portuguese { pt } else { en }
    }

    fn report_filter(&self) -> Filter {
        let mut filter = Filter::new(self.privacy, self.profile_name.into_iter());
        if let Some(vin) = self.vin {
            filter.add_vin(vin);
        }
        filter
    }

    pub fn summary(&self) -> Result<String> {
        let mut filter = self.report_filter();
        let computed;
        let report = match (self.session, self.report) {
            (_, Some(r)) => Some(r),
            (Some(s), None) => {
                computed = RecordingReport::from_session(s);
                Some(&computed)
            }
            (None, None) => None,
        };
        let mut structured = serde_json::json!({"md_schema_version": SCHEMA_VERSION});
        if let Some((session, report)) = self.session.zip(report) {
            filter.learn(
                &serde_json::json!({"vehicle": session.vehicle, "diagnostics": session.diagnostics}),
            );
            structured = metadata::summary(session, report);
            filter.apply(&mut structured);
        }
        let mut summary = String::from(self.text(
            "## Resumo\n\nCaptura OBD2 ELM327 (`t_ms` relativo ao início; lacunas = ausências na coleta; indícios e códigos não determinam causa isolada).\n",
            "## Summary\n\nOBD2 ELM327 capture (`t_ms` relative to start; gaps = missing samples; findings and codes do not isolate a single cause).\n",
        ));
        if self.privacy == Privacy::Full {
            let _ = writeln!(
                summary,
                "\n{}: {} · VIN: {}",
                self.text("Veículo", "Vehicle"),
                cell(self.profile_name.unwrap_or("—")),
                cell(self.vin.unwrap_or("—"))
            );
        }
        let _ = writeln!(
            summary,
            "\n### {}\n\n```json\n{}\n```",
            self.text("Resumo estruturado", "Structured summary"),
            fence_safe_json(&structured)?
        );
        if let Some(report) = report {
            let _ = writeln!(
                summary,
                "\n### {}\n\n{} · {} · {}: {} · {}: {:.2} s",
                self.text("Gravação e relatório", "Recording and report"),
                cell(&filter.text(&report.adapter)),
                cell(&filter.text(&report.protocol)),
                self.text("Quadros", "Frames"),
                report.frames,
                self.text("Duração", "Duration"),
                report.duration_s
            );
            let _ = writeln!(
                summary,
                "\n#### {}\n",
                self.text("Eventos e indícios", "Events and findings")
            );
            for mark in &report.marks {
                let _ = writeln!(
                    summary,
                    "- {} · {mark} ms",
                    self.text("Marcador", "Marker")
                );
            }
            for annotation in self.annotations {
                match *annotation {
                    Annotation::Marker { time_ms, name } => {
                        let label = if self.privacy == Privacy::Private || name.is_empty() {
                            self.text("Marcador", "Marker").to_owned()
                        } else {
                            cell(name)
                        };
                        let _ = writeln!(summary, "- {time_ms} ms · {label}");
                    }
                    Annotation::Excerpt { start_ms, end_ms } => {
                        let _ = writeln!(
                            summary,
                            "- {} · {start_ms}–{end_ms} ms",
                            self.text("Excerto", "Excerpt")
                        );
                    }
                }
            }
            for event in &report.events {
                let _ = writeln!(
                    summary,
                    "- {} ms · {} {}",
                    event.t_ms,
                    cell(&filter.text(&event.kind)),
                    cell(&filter.text(&event.code))
                );
            }
            for finding in &report.findings {
                let _ = writeln!(
                    summary,
                    "- {} · {:.1}–{:.1} s · {}: {}",
                    cell(&filter.text(&finding.id)),
                    finding.first_s,
                    finding.last_s,
                    self.text("episódios", "episodes"),
                    finding.episodes
                );
            }
        }
        if let Some((root, id)) = self.debug {
            let report = read::summary_with(
                root,
                id,
                self.privacy,
                self.profile_name,
                self.vin,
            )?;
            let _ = writeln!(summary, "\n### {}\n", self.text("Depuração", "Debug diary"));
            for (heading, key) in [
                (self.text("Eventos", "Events"), "events"),
                (self.text("Por categoria", "By category"), "by_category"),
                (self.text("Adaptador", "Adapter"), "adapter"),
            ] {
                if let Some(value) = report.get(key) {
                    let _ = writeln!(
                        summary,
                        "- {heading} · {}",
                        cell(&filter.text(&value.to_string()))
                    );
                }
            }
            if let Some(errors) = report["errors"].as_array() {
                for error in errors.iter().take(12) {
                    let _ = writeln!(
                        summary,
                        "- {} × {}",
                        error["count"],
                        cell(&filter.text(error["text"].as_str().unwrap_or("")))
                    );
                }
            }
        }
        Ok(summary)
    }

    /// Pre-computes context, 5-minute blocks, and filtered debug rows once so
    /// multiple Markdown formats can be emitted in a single pass.
    pub fn prepare(&self) -> Result<PreparedExport<'_>> {
        let mut filter = self.report_filter();
        let (context_json, channels, blocks) = if let Some(session) = self.session {
            let computed;
            let report = match self.report {
                Some(r) => r,
                None => {
                    computed = RecordingReport::from_session(session);
                    &computed
                }
            };
            let mut context = serde_json::json!({
                "format_version": session.format_version,
                "started_at_unix_ms": session.started_at_unix_ms,
                "app_version": session.app_version,
                "adapter": session.adapter,
                "protocol": session.protocol,
                "vehicle": session.vehicle,
                "fuel_snapshot": session.fuel_snapshot,
                "channel_catalog": metadata::channel_catalog(session, Some(report)),
                "pid_support_snapshots": metadata::pid_support_snapshots(session),
                "diagnostics": metadata::diagnostics_for_context(session),
                "events": session.events,
                "marks": session.marks,
                "automatic": session.automatic,
            });
            filter.learn(&context);
            filter.apply(&mut context);
            let context_json = fence_safe_json(&context)?;
            let private = self.privacy == Privacy::Private;
            let channels: Vec<&str> = session
                .frames
                .iter()
                .flat_map(|f| {
                    f.values
                        .keys()
                        .chain(f.missing.iter().map(String::as_str))
                })
                .filter(|k| !private || !sensitive_key(k))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let mut ecu_state = BTreeMap::new();
            let blocks = session
                .frames
                .chunk_by(|a, b| a.t_ms / BLOCK_MS == b.t_ms / BLOCK_MS)
                .enumerate()
                .map(|(idx, frames)| prepare_block(idx, frames, self.privacy, &mut ecu_state))
                .collect();
            (Some(context_json), channels, blocks)
        } else {
            (None, Vec::new(), Vec::new())
        };

        let debug = if let Some((root, id)) = self.debug {
            let (mut info, events) = read::filtered_with(
                root,
                id,
                self.privacy,
                self.profile_name,
                self.vin,
            )?;
            filter.learn(&info);
            filter.apply(&mut info);
            let info_json = fence_safe_json(&info)?;
            let mut rows = Vec::new();
            for e in events {
                let mut json = serde_json::to_value(&e)?;
                filter.apply(&mut json);
                rows.push((e.ms as i64, json));
            }
            Some((info_json, rows))
        } else if let Some(jsonl_path) = self.debug_jsonl {
            let (mut info, raw_rows) = crate::debug::collector::read_filtered_jsonl(
                jsonl_path,
                self.privacy,
                self.profile_name,
                self.vin,
            )?;
            filter.learn(&info);
            filter.apply(&mut info);
            let info_json = fence_safe_json(&info)?;
            let mut rows = Vec::with_capacity(raw_rows.len());
            for (t_ms, e) in raw_rows {
                let mut json = serde_json::to_value(&e)?;
                filter.apply(&mut json);
                rows.push((t_ms, json));
            }
            Some((info_json, rows))
        } else {
            None
        };

        Ok(PreparedExport {
            context_json,
            channels,
            blocks,
            debug,
        })
    }

    pub fn write(&self, out: &mut impl Write, summary: &str, format: AnalysisFormat) -> Result<()> {
        let prepared = self.prepare()?;
        self.write_prepared(out, summary, &prepared, format)
    }

    pub fn write_prepared(
        &self,
        out: &mut impl Write,
        summary: &str,
        prepared: &PreparedExport<'_>,
        format: AnalysisFormat,
    ) -> Result<()> {
        let (title, notice) = match format {
            AnalysisFormat::Direct => (
                self.text("COMPLETO (DIRETO)", "COMPLETE (DIRECT)"),
                self.text(
                    "Formato direto em blocos de 5 min e TSV. Para trechos longos, comece pelo resumo.",
                    "Direct format in 5-min blocks and TSV. For long captures, start with the summary.",
                ),
            ),
            AnalysisFormat::Code => (
                self.text("COMPLETO (CÓDIGO)", "COMPLETE (CODE)"),
                self.text(
                    "Formato posicional compacto; decodifique executando o script Python embutido (`python3 dec.py arquivo.md`).",
                    "Compact positional format; decode by running the embedded Python script (`python3 dec.py file.md`).",
                ),
            ),
        };
        writeln!(out, "# OBD2 Scanner · {title}\n\n> {notice}\n\n{summary}")?;
        if format == AnalysisFormat::Code {
            writeln!(
                out,
                "\n### {}\n\n```python\n{}\n```",
                self.text("Decodificador Python", "Python decoder"),
                PYTHON_DECODER
            )?;
        }
        self.write_details_prepared(out, prepared, format)
    }

    fn write_details_prepared(
        &self,
        out: &mut impl Write,
        prepared: &PreparedExport<'_>,
        format: AnalysisFormat,
    ) -> Result<()> {
        if let Some(context_json) = &prepared.context_json {
            writeln!(out, "\n## {}\n", self.text("Dados da gravação", "Recording data"))?;
            writeln!(
                out,
                "### {}\n\n```json\n{}\n```\n",
                self.text("Contexto e diagnóstico", "Context and diagnostics"),
                context_json
            )?;

            match format {
                AnalysisFormat::Direct => {
                    writeln!(
                        out,
                        "{}\n\n```jsonl",
                        self.text(
                            "Blocos de 5 min (`B000` em `block_index`): `frames_dt_ms` e `values`/`ages_ms`/`speed_ages_rle` usam RLE misto (`[v, n]` para runs >= 3); `at`/`omit_at`/`precise` usam escalares ou `[ini, fim]` inclusivo (>= 3); `ecu` continua entre blocos.",
                            "5-min blocks (`B000` in `block_index`): `frames_dt_ms`, `values`, `ages_ms`, `speed_ages_rle` use mixed RLE (`[v, n]` for runs >= 3); `at`/`omit_at`/`precise` use scalars or inclusive `[start, end]` (>= 3); `ecu` persists across blocks."
                        )
                    )?;
                    for prep in &prepared.blocks {
                        let line = serde_json::to_value(DirectBlock::from_prepared(prep))?;
                        writeln!(out, "{}", fence_safe_json(&line)?)?;
                    }
                    writeln!(out, "```")?;
                }
                AnalysisFormat::Code => {
                    let ch_idx: BTreeMap<&str, usize> = prepared
                        .channels
                        .iter()
                        .enumerate()
                        .map(|(i, &k)| (k, i))
                        .collect();
                    writeln!(out, "```jsonl")?;
                    writeln!(
                        out,
                        "{}",
                        fence_safe_json(&serde_json::json!({"channels": prepared.channels}))?
                    )?;
                    for prep in &prepared.blocks {
                        let readings: Vec<Value> = prep
                            .columns
                            .iter()
                            .map(|col| {
                                let ci = ch_idx[col.key];
                                let (pm, ps) = match &col.presence {
                                    Presence::Full => (0u8, Value::Null),
                                    Presence::At(v) => (1, serde_json::to_value(v)?),
                                    Presence::OmitAt(v) => (2, serde_json::to_value(v)?),
                                };
                                let mut arr = vec![
                                    serde_json::json!(ci),
                                    serde_json::to_value(&col.values)?,
                                    serde_json::json!(pm),
                                    ps,
                                ];
                                let ages_v = if col.ages_ms.is_empty() {
                                    Value::Null
                                } else {
                                    serde_json::to_value(&col.ages_ms)?
                                };
                                let ecu_v = if col.ecu.is_empty() {
                                    Value::Null
                                } else {
                                    serde_json::to_value(&col.ecu)?
                                };
                                if !ecu_v.is_null() {
                                    arr.push(ages_v);
                                    arr.push(ecu_v);
                                } else if !ages_v.is_null() {
                                    arr.push(ages_v);
                                }
                                Ok::<_, Error>(Value::Array(arr))
                            })
                            .collect::<Result<_>>()?;
                        let missing_v = if prep.missing.is_empty() {
                            Value::Null
                        } else {
                            let pairs: Vec<Value> = prep
                                .missing
                                .iter()
                                .map(|(fi, ks)| {
                                    let ids: Vec<usize> = ks.iter().map(|k| ch_idx[*k]).collect();
                                    serde_json::json!([fi, ids])
                                })
                                .collect();
                            Value::Array(pairs)
                        };
                        let prec_v = if prep.precise.is_empty() {
                            Value::Null
                        } else {
                            serde_json::to_value(&prep.precise)?
                        };
                        let spd_v = if prep.speed_ages_rle.is_empty() {
                            Value::Null
                        } else {
                            serde_json::to_value(&prep.speed_ages_rle)?
                        };
                        let mut row = vec![
                            serde_json::json!(prep.block),
                            serde_json::json!(prep.start_ms),
                            serde_json::to_value(&prep.frames_dt_ms)?,
                            Value::Array(readings),
                        ];
                        if !spd_v.is_null() {
                            row.extend([missing_v, prec_v, spd_v]);
                        } else if !prec_v.is_null() {
                            row.extend([missing_v, prec_v]);
                        } else if !missing_v.is_null() {
                            row.push(missing_v);
                        }
                        writeln!(out, "{}", fence_safe_json(&Value::Array(row))?)?;
                    }
                    writeln!(out, "```")?;
                }
            }
        }

        if let Some((info_json, rows)) = &prepared.debug {
            self.write_debug_section(out, format, info_json, rows)?;
        }
        Ok(())
    }

    fn write_debug_section(
        &self,
        out: &mut impl Write,
        format: AnalysisFormat,
        info_json: &str,
        rows: &[(i64, Value)],
    ) -> Result<()> {
        writeln!(
            out,
            "\n## {}\n\n### {}\n\n```json\n{}\n```\n",
            self.text("Eventos da depuração", "Debug events"),
            self.text("Sessão", "Session"),
            info_json,
        )?;
        match format {
            AnalysisFormat::Direct => {
                writeln!(out, "```tsv\nms\tcat\tdir\tdur_ms\ttext\tdata")?;
                for (t_ms, json) in rows {
                    let cat = json["cat"].as_str().unwrap_or("");
                    let dir = json["dir"].as_str().unwrap_or("");
                    let dur = json["dur_ms"].as_u64().map_or_else(String::new, |d| d.to_string());
                    let text = tsv_escape(json["text"].as_str().unwrap_or(""));
                    let data = json
                        .get("data")
                        .filter(|v| !v.is_null())
                        .map(|v| serde_json::to_string(v).map(|s| tsv_escape(&s)))
                        .transpose()?
                        .unwrap_or_default();
                    writeln!(out, "{t_ms}\t{cat}\t{dir}\t{dur}\t{text}\t{data}")?;
                }
                writeln!(out, "```")?;
            }
            AnalysisFormat::Code => {
                let cats = ["elm", "link", "error", "ui", "config", "system", "perf"];
                let dirs = ["tx", "rx", "info"];
                writeln!(out, "```jsonl")?;
                writeln!(
                    out,
                    "{}",
                    fence_safe_json(&serde_json::json!({"cats": cats, "dirs": dirs}))?
                )?;
                for (t_ms, json) in rows {
                    let cat_s = json["cat"].as_str().unwrap_or("system");
                    let ci = cats.iter().position(|&c| c == cat_s).unwrap_or(5);
                    let di = json["dir"]
                        .as_str()
                        .and_then(|d| dirs.iter().position(|&x| x == d));
                    let dur = json["dur_ms"].as_u64();
                    let text = json["text"].as_str().unwrap_or("");
                    let data = json.get("data").filter(|v| !v.is_null()).cloned();
                    let mut row = vec![
                        serde_json::json!(t_ms),
                        serde_json::json!(ci),
                        serde_json::json!(di),
                        serde_json::json!(dur),
                        serde_json::json!(text),
                    ];
                    if let Some(d) = data {
                        row.push(d);
                    }
                    writeln!(out, "{}", fence_safe_json(&Value::Array(row))?)?;
                }
                writeln!(out, "```")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract_fences(md: &str) -> Vec<(&str, &str)> {
        let mut out = Vec::new();
        let mut rest = md;
        while let Some(start) = rest.find("```") {
            let after = &rest[start + 3..];
            let Some(nl) = after.find('\n') else {
                break;
            };
            let lang = after[..nl].trim();
            let body_start = &after[nl + 1..];
            let Some(end) = body_start.find("\n```").or_else(|| body_start.find("```")) else {
                break;
            };
            let body = body_start[..end].trim_end_matches('\r');
            out.push((lang, body));
            let skip = if body_start[end..].starts_with("\n```") {
                end + 4
            } else {
                end + 3
            };
            rest = &body_start[skip..];
        }
        out
    }

    fn decode_rle_f64(val: &Value) -> Vec<f64> {
        val.as_array()
            .unwrap()
            .iter()
            .flat_map(|x| match x {
                Value::Array(pair) => vec![pair[0].as_f64().unwrap(); pair[1].as_u64().unwrap() as usize],
                _ => vec![x.as_f64().unwrap()],
            })
            .collect()
    }

    fn decode_rle_opt_u64(val: &Value) -> Vec<Option<u64>> {
        val.as_array()
            .unwrap()
            .iter()
            .flat_map(|x| match x {
                Value::Array(pair) => vec![pair[0].as_u64(); pair[1].as_u64().unwrap() as usize],
                _ => vec![x.as_u64()],
            })
            .collect()
    }

    fn decode_rle_u64(val: &Value) -> Vec<u64> {
        decode_rle_opt_u64(val)
            .into_iter()
            .map(Option::unwrap)
            .collect()
    }

    fn decode_index_spec(val: &Value) -> Vec<usize> {
        let items: Vec<IndexItem> = serde_json::from_value(val.clone()).unwrap();
        expand_indices(&items)
    }

    #[derive(Debug, Default)]
    struct DecodedFrame {
        t_ms: u64,
        values: BTreeMap<String, f64>,
        ages: BTreeMap<String, u64>,
        sources: BTreeMap<String, u32>,
        missing: Vec<String>,
        precise: bool,
        speed_age_ms: Option<u64>,
    }

    fn decode_direct_frames(md: &str) -> Vec<DecodedFrame> {
        let mut ecu_cur: BTreeMap<String, Option<u32>> = BTreeMap::new();
        let mut frames = Vec::new();
        for (lang, body) in extract_fences(md) {
            if lang != "jsonl" {
                continue;
            }
            for line in body.lines().filter(|l| !l.is_empty()) {
                let b: Value = serde_json::from_str(line).unwrap();
                let mut t = b["start_ms"].as_u64().unwrap();
                let dts = decode_rle_u64(&b["frames_dt_ms"]);
                let n = dts.len();
                let mut bf: Vec<DecodedFrame> = dts
                    .into_iter()
                    .map(|dt| {
                        t += dt;
                        DecodedFrame {
                            t_ms: t,
                            ..Default::default()
                        }
                    })
                    .collect();
                if let Some(p) = b.get("precise") {
                    for i in decode_index_spec(p) {
                        bf[i].precise = true;
                    }
                }
                if let Some(spd) = b.get("speed_ages_rle") {
                    for (i, age) in decode_rle_opt_u64(spd).into_iter().enumerate() {
                        bf[i].speed_age_ms = age;
                    }
                }
                if let Some(miss) = b.get("missing").and_then(Value::as_array) {
                    for entry in miss {
                        let fi = entry[0].as_u64().unwrap() as usize;
                        bf[fi].missing = entry[1]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|s| s.as_str().unwrap().to_owned())
                            .collect();
                    }
                }
                for (key, col) in b["readings"].as_object().unwrap() {
                    let vals = decode_rle_f64(&col["values"]);
                    let idxs = if let Some(at) = col.get("at") {
                        decode_index_spec(at)
                    } else if let Some(omit) = col.get("omit_at") {
                        let omitted: BTreeSet<usize> = decode_index_spec(omit).into_iter().collect();
                        (0..n).filter(|i| !omitted.contains(i)).collect()
                    } else {
                        (0..n).collect()
                    };
                    let ages = col
                        .get("ages_ms")
                        .map(decode_rle_opt_u64)
                        .unwrap_or_else(|| vec![None; vals.len()]);
                    let ecu_changes: BTreeMap<usize, Option<u32>> = col
                        .get("ecu")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .map(|pair| {
                                    (
                                        pair[0].as_u64().unwrap() as usize,
                                        pair[1].as_u64().map(|x| x as u32),
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    for (vi, fi) in idxs.into_iter().enumerate() {
                        if let Some(&new_ecu) = ecu_changes.get(&vi) {
                            ecu_cur.insert(key.clone(), new_ecu);
                        }
                        bf[fi].values.insert(key.clone(), vals[vi]);
                        if let Some(a) = ages[vi] {
                            bf[fi].ages.insert(key.clone(), a);
                        }
                        if let Some(Some(sender)) = ecu_cur.get(key) {
                            bf[fi].sources.insert(key.clone(), *sender);
                        }
                    }
                }
                frames.extend(bf);
            }
        }
        frames
    }

    fn decode_code_mode(
        md: &str,
    ) -> (
        Vec<DecodedFrame>,
        Vec<(u64, String, Option<String>, Option<u64>, String, Option<Value>)>,
    ) {
        let mut chans = Vec::<String>::new();
        let mut cats = Vec::<String>::new();
        let mut dirs = Vec::<String>::new();
        let mut ecu_cur: BTreeMap<String, Option<u32>> = BTreeMap::new();
        let mut frames = Vec::new();
        let mut dbg = Vec::new();
        for (lang, body) in extract_fences(md) {
            if lang != "jsonl" {
                continue;
            }
            for line in body.lines().filter(|l| !l.is_empty()) {
                let row: Value = serde_json::from_str(line).unwrap();
                if let Some(obj) = row.as_object() {
                    if let Some(c) = obj.get("channels").and_then(Value::as_array) {
                        chans = c.iter().map(|s| s.as_str().unwrap().to_owned()).collect();
                    }
                    if let Some(c) = obj.get("cats").and_then(Value::as_array) {
                        cats = c.iter().map(|s| s.as_str().unwrap().to_owned()).collect();
                    }
                    if let Some(d) = obj.get("dirs").and_then(Value::as_array) {
                        dirs = d.iter().map(|s| s.as_str().unwrap().to_owned()).collect();
                    }
                } else if let Some(arr) = row.as_array() {
                    if arr.first().is_some_and(Value::is_string) {
                        let mut t = arr[1].as_u64().unwrap();
                        let dts = decode_rle_u64(&arr[2]);
                        let n = dts.len();
                        let mut bf: Vec<DecodedFrame> = dts
                            .into_iter()
                            .map(|dt| {
                                t += dt;
                                DecodedFrame {
                                    t_ms: t,
                                    ..Default::default()
                                }
                            })
                            .collect();
                        if let Some(miss) = arr.get(4).and_then(Value::as_array) {
                            for entry in miss {
                                let fi = entry[0].as_u64().unwrap() as usize;
                                bf[fi].missing = entry[1]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .map(|ci| chans[ci.as_u64().unwrap() as usize].clone())
                                    .collect();
                            }
                        }
                        if let Some(p) = arr.get(5).filter(|v| !v.is_null()) {
                            for i in decode_index_spec(p) {
                                bf[i].precise = true;
                            }
                        }
                        if let Some(spd) = arr.get(6).filter(|v| !v.is_null()) {
                            for (i, age) in decode_rle_opt_u64(spd).into_iter().enumerate() {
                                bf[i].speed_age_ms = age;
                            }
                        }
                        for r in arr[3].as_array().unwrap() {
                            let ra = r.as_array().unwrap();
                            let ch = chans[ra[0].as_u64().unwrap() as usize].clone();
                            let vals = decode_rle_f64(&ra[1]);
                            let pm = ra[2].as_u64().unwrap();
                            let idxs = match pm {
                                0 => (0..n).collect(),
                                1 => decode_index_spec(&ra[3]),
                                2 => {
                                    let om: BTreeSet<usize> =
                                        decode_index_spec(&ra[3]).into_iter().collect();
                                    (0..n).filter(|i| !om.contains(i)).collect()
                                }
                                _ => unreachable!(),
                            };
                            let ages = ra
                                .get(4)
                                .filter(|v| !v.is_null())
                                .map(decode_rle_opt_u64)
                                .unwrap_or_else(|| vec![None; vals.len()]);
                            let ecu_changes: BTreeMap<usize, Option<u32>> = ra
                                .get(5)
                                .and_then(Value::as_array)
                                .map(|ecus| {
                                    ecus.iter()
                                        .map(|p| {
                                            (
                                                p[0].as_u64().unwrap() as usize,
                                                p[1].as_u64().map(|x| x as u32),
                                            )
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            for (vi, fi) in idxs.into_iter().enumerate() {
                                if let Some(&new_ecu) = ecu_changes.get(&vi) {
                                    ecu_cur.insert(ch.clone(), new_ecu);
                                }
                                bf[fi].values.insert(ch.clone(), vals[vi]);
                                if let Some(a) = ages[vi] {
                                    bf[fi].ages.insert(ch.clone(), a);
                                }
                                if let Some(Some(sender)) = ecu_cur.get(&ch) {
                                    bf[fi].sources.insert(ch.clone(), *sender);
                                }
                            }
                        }
                        frames.extend(bf);
                    } else if let Some(ms) = arr.first().and_then(Value::as_u64) {
                        let ci = arr[1].as_u64().unwrap() as usize;
                        let di = arr[2].as_u64().map(|x| dirs[x as usize].clone());
                        let dur = arr[3].as_u64();
                        let txt = arr[4].as_str().unwrap().to_owned();
                        let data = arr.get(5).cloned();
                        dbg.push((ms, cats[ci].clone(), di, dur, txt, data));
                    }
                }
            }
        }
        (frames, dbg)
    }

    #[test]
    fn mixed_rle_distinguishes_negative_zero_and_uses_runs_only_for_len_ge_3() {
        let input = [-0.0_f64, -0.0, -0.0, 0.0, 0.0, 1.5, 1.5, 1.5, 1.5];
        let encoded = encode_f64_rle(&input);
        assert_eq!(encoded.len(), 4);
        assert!(matches!(encoded[0], RleItem::Run(v, 3) if v.is_sign_negative()));
        assert!(matches!(encoded[1], RleItem::Single(v) if v.is_sign_positive() && v == 0.0));
        assert!(matches!(encoded[2], RleItem::Single(v) if v.is_sign_positive() && v == 0.0));
        assert!(matches!(encoded[3], RleItem::Run(v, 4) if v == 1.5));
        let json = serde_json::to_value(&encoded).unwrap();
        let decoded = decode_rle_f64(&json);
        assert_eq!(decoded.len(), input.len());
        for (a, b) in input.iter().zip(decoded.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    #[test]
    fn index_compression_uses_inclusive_ranges_for_len_ge_3_and_scalars_for_len_2() {
        let indices = vec![0, 1, 4, 5, 6, 7, 10];
        let compressed = compress_indices(&indices);
        assert_eq!(
            compressed,
            vec![
                IndexItem::Single(0),
                IndexItem::Single(1),
                IndexItem::Range(4, 7),
                IndexItem::Single(10),
            ]
        );
        assert_eq!(expand_indices(&compressed), indices);
        // When almost all frames present, OmitAt beats At
        let present: Vec<usize> = (0..30).filter(|&i| i != 12).collect();
        assert_eq!(Presence::from_indices(&present, 30), Presence::OmitAt(vec![IndexItem::Single(12)]));
        assert_eq!(Presence::from_indices(&present, 30).expand(30), present);
    }

    #[test]
    fn tsv_escape_roundtrips_control_chars_and_triple_backticks_losslessly() {
        let raw = "linha1\tcol2\r\nlinha2\\fim ```código``` com `crase`";
        let escaped = tsv_escape(raw);
        assert!(!escaped.contains('\t'));
        assert!(!escaped.contains('\n'));
        assert!(!escaped.contains('\r'));
        assert!(!escaped.contains("```"));
        assert_eq!(tsv_unescape(&escaped).unwrap(), raw);
    }

    #[test]
    fn direct_and_code_exports_preserve_frames_ecu_continuity_fences_and_negative_zero() {
        let ecu = f64::from(0x7E8_u32);
        let mut frames = Vec::new();
        for i in 0..8_u64 {
            let trim = if i < 4 { -0.0 } else { 0.0 };
            let f = if i != 4 {
                Frame {
                    t_ms: 100 + i * 250,
                    values: [("rpm", 800.0), ("speed", 50.0), ("trim", trim)].into(),
                    sample_ages_ms: [10, 2, 5].into(),
                    speed_age_ms: Some(0),
                    sources: [("rpm", ecu), ("speed", ecu)].into(),
                    precise: (2..=5).contains(&i),
                    ..Default::default()
                }
            } else {
                Frame {
                    t_ms: 100 + i * 250,
                    values: [("rpm", 800.0), ("trim", trim)].into(),
                    sample_ages_ms: [10, 5].into(),
                    speed_age_ms: Some(0),
                    sources: [("rpm", ecu)].into(),
                    missing: ["speed".into()].into(),
                    precise: true,
                    ..Default::default()
                }
            };
            frames.push(f);
        }
        // Cross into next 5-min block (B001) keeping rpm ecu continuous, changing speed ecu to None
        frames.push(Frame {
            t_ms: BLOCK_MS + 1000,
            values: [("rpm", 1200.0), ("speed", 65.0)].into(),
            sample_ages_ms: [10, 10].into(),
            sources: [("rpm", ecu)].into(),
            ..Default::default()
        });
        let session = Session {
            format_version: 3,
            started_at_unix_ms: 1_764_411_673_000,
            marks: vec![1_000, BLOCK_MS + 500],
            frames: {
                let mut f = frames.clone();
                // Single isolated reading (> 2500 ms from anything else) -> null time_weighted_mean (must be omitted).
                let mut f0 = f[0].clone();
                f0.values = [("ambient_temp", 25.0), ("rpm", 800.0), ("speed", 50.0), ("trim", -0.0)].into();
                f0.sample_ages_ms = [1, 10, 2, 5].into();
                f0.sources = [("rpm", ecu), ("speed", ecu)].into();
                f[0] = f0;
                f
            },
            diagnostics: vec![
                obd_core::session::Snapshot {
                    t_ms: 500,
                    moment: Some(obd_core::session::DiagnosticMoment::Start),
                    vehicle: Some(serde_json::json!({
                        "identity": {"vin": "9BWAB45UXRT000123"},
                        "adapter": {"supported_pids": [5, 12, 32], "unconfirmed_pid_from": 33}
                    })),
                    ..Default::default()
                },
                obd_core::session::Snapshot {
                    t_ms: BLOCK_MS + 1000,
                    moment: Some(obd_core::session::DiagnosticMoment::End),
                    vehicle: Some(serde_json::json!({
                        "adapter": {"supported_pids": [5, 12, 32], "unconfirmed_pid_from": 33}
                    })),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let dir = std::env::temp_dir().join(format!("obd-md-v3-{}", uuid_simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let rec = crate::debug::writer::Recorder::new();
        let did = rec.start(&dir, Privacy::Full, serde_json::json!({"note": "a```b"})).unwrap();
        rec.record(crate::debug::Cat::Elm, Some(crate::debug::Dir::Tx), "AT\tOK\n```fence", None);
        rec.stop();

        let precomputed = RecordingReport::from_session(&session);
        let export = Export {
            vin: Some("9BWAB45UXRT000123"),
            profile_name: Some("Onix de teste"),
            session: Some(&session),
            report: Some(&precomputed),
            annotations: &[Annotation::Marker { time_ms: 500, name: "Ponto" }],
            debug: Some((&dir, &did)),
            debug_jsonl: None,
            privacy: Privacy::Private,
            portuguese: false,
        };
        let summary = export.summary().unwrap();
        let sum_json: Value = serde_json::from_str(extract_fences(&summary)[0].1).unwrap();
        assert_eq!(sum_json["md_schema_version"], "3.0.0");
        assert_eq!(sum_json["block_index"][0]["block"], "B000");
        assert_eq!(sum_json["block_index"][1]["block"], "B001");
        assert!(sum_json["statistics"]["channels"]["rpm"].get("time_weighted_mean").is_some());
        assert!(sum_json["statistics"]["channels"]["ambient_temp"].get("time_weighted_mean").is_none());

        let mut direct_bytes = Vec::new();
        export.write(&mut direct_bytes, &summary, AnalysisFormat::Direct).unwrap();
        let direct_md = String::from_utf8(direct_bytes).unwrap();
        assert!(!direct_md.contains("9BWAB45UXRT000123"));
        assert!(!direct_md.contains("Onix de teste"));
        assert!(direct_md.contains(r#""same_as_start_pids":true"#));
        assert!(direct_md.contains("```tsv\n"));

        // B001 rpm must NOT repeat ecu because 0x7E8 persisted across blocks!
        let direct_blocks: Vec<Value> = extract_fences(&direct_md)
            .into_iter()
            .find(|(k, _)| *k == "jsonl")
            .unwrap()
            .1
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(direct_blocks[1]["readings"]["rpm"].get("ecu").is_none());
        assert_eq!(direct_blocks[1]["readings"]["speed"]["ecu"], serde_json::json!([[0, null]]));

        let frames = &session.frames;
        let decoded_direct = decode_direct_frames(&direct_md);
        assert_eq!(decoded_direct.len(), frames.len());
        for (orig, dec) in frames.iter().zip(decoded_direct.iter()) {
            assert_eq!(orig.t_ms, dec.t_ms);
            assert_eq!(orig.precise, dec.precise);
            assert_eq!(orig.speed_age_ms, dec.speed_age_ms);
            assert_eq!(orig.missing.as_ref(), dec.missing.as_slice());
            for (k, v) in &orig.values {
                assert_eq!(v.to_bits(), dec.values[k].to_bits(), "mismatch on {k} at {}", orig.t_ms);
            }
            for (k, v) in &orig.sources {
                assert_eq!(*v as u32, dec.sources[k], "ecu mismatch on {k} at {}", orig.t_ms);
            }
            assert_eq!(orig.sources.iter().count(), dec.sources.len());
        }

        // Code mode roundtrip
        let mut code_bytes = Vec::new();
        export.write(&mut code_bytes, &summary, AnalysisFormat::Code).unwrap();
        let code_md = String::from_utf8(code_bytes).unwrap();
        assert!(code_md.contains("def decode_md"));
        let (decoded_code, dbg_rows) = decode_code_mode(&code_md);
        assert_eq!(decoded_code.len(), frames.len());
        for (orig, dec) in frames.iter().zip(decoded_code.iter()) {
            assert_eq!(orig.t_ms, dec.t_ms);
            assert_eq!(orig.precise, dec.precise);
            assert_eq!(orig.speed_age_ms, dec.speed_age_ms);
            assert_eq!(orig.missing.as_ref(), dec.missing.as_slice());
            for (k, v) in &orig.values {
                assert_eq!(v.to_bits(), dec.values[k].to_bits());
            }
            for (k, v) in &orig.sources {
                assert_eq!(*v as u32, dec.sources[k]);
            }
            assert_eq!(orig.sources.iter().count(), dec.sources.len());
        }
        assert!(dbg_rows.iter().any(|r| r.4 == "AT\tOK\n```fence"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reexporting_full_diary_in_private_hides_profile_name_and_hex_vin() {
        let dir = std::env::temp_dir().join(format!("obd-ai-diary-priv-{}", uuid_simple()));
        let rec = crate::debug::writer::Recorder::new();
        let vin = "9BWZZZ377VT004251";
        let hex_vin: String = vin
            .bytes()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        let id = rec
            .start(
                &dir,
                Privacy::Full,
                serde_json::json!({ "profile": "Meu Onix" }),
            )
            .unwrap();
        rec.record(
            crate::debug::Cat::Error,
            None,
            "falha em Meu Onix",
            None,
        );
        rec.record(crate::debug::Cat::Elm, Some(crate::debug::Dir::Tx), "22F100", None);
        rec.record(
            crate::debug::Cat::Elm,
            Some(crate::debug::Dir::Rx),
            &format!("62 F1 00 {hex_vin}"),
            None,
        );
        rec.stop();

        let export = Export {
            vin: Some(vin),
            profile_name: Some("Meu Onix"),
            session: None,
            report: None,
            annotations: &[],
            debug: Some((&dir, &id)),
            debug_jsonl: None,
            privacy: Privacy::Private,
            portuguese: true,
        };
        let summary = export.summary().unwrap();
        assert!(!summary.contains("Meu Onix"), "{summary}");
        let mut md = Vec::new();
        export.write(&mut md, &summary, AnalysisFormat::Direct).unwrap();
        let md = String::from_utf8(md).unwrap();
        assert!(!md.contains("Meu Onix"), "{md}");
        assert!(!md.contains(&hex_vin), "{md}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn derived_fuel_channels_keep_units_in_stats_and_catalog() {
        let session = Session {
            format_version: 3,
            started_at_unix_ms: 1_764_411_673_000,
            fuel_snapshot: Some(obd_core::session::FuelSnapshot {
                fuel: "auto".into(),
                fuel_region: "br".into(),
                displacement_l: None,
                volumetric_eff: None,
                turbo: None,
                allow_map: Some(false),
                maf_factor: 1.0,
                maf_calibrated: false,
                map_calibrated: false,
            }),
            frames: vec![
                Frame {
                    t_ms: 0,
                    values: [("rpm", 1500.0), ("speed", 40.0), ("maf", 6.0)].into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 500,
                    values: [("rpm", 1600.0), ("speed", 45.0), ("maf", 6.5)].into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let report = RecordingReport::from_session(&session);
        let export = Export {
            vin: None,
            profile_name: None,
            session: Some(&session),
            report: Some(&report),
            annotations: &[],
            debug: None,
            debug_jsonl: None,
            privacy: Privacy::Private,
            portuguese: true,
        };
        let summary = export.summary().unwrap();
        let sum_json: Value = serde_json::from_str(extract_fences(&summary)[0].1).unwrap();
        assert_eq!(sum_json["statistics"]["channels"]["calc_fuel_flow"]["unit"], "L/h");
        assert_eq!(sum_json["statistics"]["channels"]["calc_economy"]["unit"], "km/L");

        let mut direct_bytes = Vec::new();
        export.write(&mut direct_bytes, &summary, AnalysisFormat::Direct).unwrap();
        let direct_md = String::from_utf8(direct_bytes).unwrap();
        let ctx_json: Value = serde_json::from_str(extract_fences(&direct_md)[1].1).unwrap();
        assert_eq!(ctx_json["channel_catalog"]["calc_fuel_flow"]["source"], "derived");
        assert_eq!(ctx_json["channel_catalog"]["calc_fuel_flow"]["unit"], "L/h");
        assert_eq!(ctx_json["channel_catalog"]["calc_economy"]["source"], "derived");
        assert_eq!(ctx_json["channel_catalog"]["calc_economy"]["unit"], "km/L");
    }

    fn uuid_simple() -> String {
        format!(
            "{:x}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )
    }
}
