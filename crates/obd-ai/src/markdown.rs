//! Markdown export (`v3.0.1`) for recorded trips and debug sessions: one
//! format, readable by people and AI agents without any decoder (5-min
//! blocks in JSON lines, debug events in safe TSV).

mod encoding;
pub mod metadata;
fn ordered_frames(session: &Session) -> Vec<&Frame> {
    let mut ordered: Vec<_> = session.frames.iter().collect();
    if !ordered.is_sorted_by_key(|f| f.t_ms) {
        ordered.sort_by_key(|f| f.t_ms);
    }
    ordered
}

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
    Result,
    debug::{Event, read, redact::Redactor},
    privacy::{Filter, Privacy, sensitive_key},
};

pub use encoding::*;
pub use metadata::{BLOCK_MS, SCHEMA_VERSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Annotation<'a> {
    Marker { time_ms: u64, name: &'a str },
    Excerpt { start_ms: u64, end_ms: u64 },
}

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
    frames: &[&'a Frame],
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
        prev_ms = prev_ms.max(frame.t_ms);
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

/// Pre-processed session and debug payload.
struct PreparedExport<'a> {
    context_json: Option<String>,
    blocks: Vec<PreparedBlock<'a>>,
    debug: Option<(String, Vec<(i64, Value)>)>,
}

struct Snapshot {
    filter: Filter,
    diary: Option<(Value, Vec<(i64, Event)>)>,
}

pub struct Export<'a> {
    pub vin: Option<&'a str>,
    pub profile_name: Option<&'a str>,
    pub extra_names: &'a [&'a str],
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

    fn snapshot(&self, captured: Option<read::DebugCapture>) -> Result<Snapshot> {
        let mut r = Redactor::for_export(self.privacy, self.profile_name, self.vin);
        r.language(self.portuguese);
        r.add_names(self.extra_names.iter().copied());
        if let Some(report) = self.report {
            r.learn(
                &serde_json::json!({"vehicle":report.vehicle,"diagnostics":report.diagnostics}),
            );
        }
        if let Some(s) = self.session {
            r.learn(&serde_json::json!({"vehicle": s.vehicle, "diagnostics": s.diagnostics, "events": s.events}));
        }
        if self.debug.is_some() && self.debug_jsonl.is_some() {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput).into());
        }
        let diary = if let Some((root, id)) = self.debug {
            let capture = match captured {
                Some(capture) => capture,
                None => read::DebugCapture::read(root, id)?,
            }
            .redact(&mut r);
            let rows = capture
                .events
                .into_iter()
                .map(|e| (i64::try_from(e.ms).unwrap_or(i64::MAX), e))
                .collect();
            Some((capture.info, rows))
        } else if let Some(path) = self.debug_jsonl {
            Some(crate::debug::collector::filtered_jsonl(path, &mut r)?)
        } else {
            None
        };
        Ok(Snapshot {
            filter: r.into_filter().in_language(self.portuguese),
            diary,
        })
    }

    pub fn summary(&self) -> Result<String> {
        self.render_summary(&self.snapshot(None)?)
    }

    fn render_summary(&self, snapshot: &Snapshot) -> Result<String> {
        let filter = &snapshot.filter;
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
                cell(&filter.adapter(&report.adapter)),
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
                let _ = writeln!(summary, "- {} · {mark} ms", self.text("Marcador", "Marker"));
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
        if let Some((info, rows)) = &snapshot.diary {
            let id = self.debug.map_or("debug.jsonl", |(_, id)| id);
            let report = read::summarize_timed(
                id,
                info.clone(),
                rows.iter().map(|(ms, e)| (i128::from(*ms), e.clone())),
            );
            let _ = writeln!(summary, "\n### {}\n", self.text("Depuração", "Debug diary"));
            for (heading, key) in [
                (self.text("Eventos", "Events"), "events"),
                (self.text("Por categoria", "By category"), "by_category"),
                (self.text("Adaptador", "Adapter"), "adapter"),
            ] {
                if let Some(value) = report.get(key) {
                    let _ = writeln!(summary, "- {heading} · {}", cell(&value.to_string()));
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
    fn prepare(&self, snapshot: Snapshot) -> Result<PreparedExport<'_>> {
        let Snapshot { mut filter, diary } = snapshot;
        let (context_json, blocks) = if let Some(session) = self.session {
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
                "vehicle": report.vehicle,
                "fuel_snapshot": session.fuel_snapshot,
                "channel_catalog": metadata::channel_catalog(session, Some(report)),
                "pid_support_snapshots": metadata::pid_support_snapshots(report),
                "diagnostics": metadata::diagnostics_for_context(report),
                "events": session.events,
                "marks": session.marks,
            });
            filter.learn(&context);
            filter.apply(&mut context);
            let context_json = fence_safe_json(&context)?;
            let mut ecu_state = BTreeMap::new();
            let blocks = ordered_frames(session)
                .chunk_by(|a, b| a.t_ms / BLOCK_MS == b.t_ms / BLOCK_MS)
                .enumerate()
                .map(|(idx, frames)| prepare_block(idx, frames, self.privacy, &mut ecu_state))
                .collect();
            (Some(context_json), blocks)
        } else {
            (None, Vec::new())
        };

        let debug = if let Some((mut info, raw_rows)) = diary {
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
            blocks,
            debug,
        })
    }

    /// A caller-supplied summary may belong to an older policy or diary.
    pub fn write(&self, out: &mut impl Write, _summary: &str) -> Result<()> {
        self.write_current(out)
    }

    pub fn write_current(&self, out: &mut impl Write) -> Result<()> {
        self.write_captured(out, None)
    }

    /// The caller may freeze the diary under its lifecycle lock before opening the destination.
    pub fn write_captured(
        &self,
        out: &mut impl Write,
        captured: Option<read::DebugCapture>,
    ) -> Result<()> {
        let snapshot = self.snapshot(captured)?;
        let summary = self.render_summary(&snapshot)?;
        let prepared = self.prepare(snapshot)?;
        let title = self.text("COMPLETO", "COMPLETE");
        let notice = self.text(
            "Gravação completa em blocos de 5 min e TSV. Para trechos longos, comece pelo resumo.",
            "Complete recording in 5-min blocks and TSV. For long captures, start with the summary.",
        );
        let policy = match self.privacy {
            Privacy::Private => self.text("Privado", "Private"),
            Privacy::Full => self.text("Tudo liberado", "Everything"),
        };
        let privacy_label = self.text("Privacidade aplicada", "Privacy applied");
        writeln!(
            out,
            "# OBD2 Scanner · {title}\n\n**{privacy_label}:** {policy}\n\n> {notice}\n\n{summary}"
        )?;
        self.write_details(out, &prepared)
    }

    fn write_details(&self, out: &mut impl Write, prepared: &PreparedExport<'_>) -> Result<()> {
        if let Some(context_json) = &prepared.context_json {
            writeln!(
                out,
                "\n## {}\n",
                self.text("Dados da gravação", "Recording data")
            )?;
            writeln!(
                out,
                "### {}\n\n```json\n{}\n```\n",
                self.text("Contexto e diagnóstico", "Context and diagnostics"),
                context_json
            )?;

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

        if let Some((info_json, rows)) = &prepared.debug {
            self.write_debug_section(out, info_json, rows)?;
        }
        Ok(())
    }

    fn write_debug_section(
        &self,
        out: &mut impl Write,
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
        writeln!(out, "```tsv\nms\tcat\tdir\tdur_ms\ttext\tdata")?;
        for (t_ms, json) in rows {
            let cat = json["cat"].as_str().unwrap_or("");
            let dir = json["dir"].as_str().unwrap_or("");
            let dur = json["dur_ms"]
                .as_u64()
                .map_or_else(String::new, |d| d.to_string());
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
                Value::Array(pair) => {
                    vec![pair[0].as_f64().unwrap(); pair[1].as_u64().unwrap() as usize]
                }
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
                        let omitted: BTreeSet<usize> =
                            decode_index_spec(omit).into_iter().collect();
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
        assert_eq!(
            Presence::from_indices(&present, 30),
            Presence::OmitAt(vec![IndexItem::Single(12)])
        );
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
    fn export_preserves_frames_ecu_continuity_fences_and_negative_zero() {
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
                f0.values = [
                    ("ambient_temp", 25.0),
                    ("rpm", 800.0),
                    ("speed", 50.0),
                    ("trim", -0.0),
                ]
                .into();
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
        let did = rec
            .start(&dir, Privacy::Full, serde_json::json!({"note": "a```b"}))
            .unwrap();
        rec.record(
            crate::debug::Cat::Elm,
            Some(crate::debug::Dir::Tx),
            "AT\tOK\n```fence",
            None,
        );
        rec.stop();

        let precomputed = RecordingReport::from_session(&session);
        let export = Export {
            vin: Some("9BWAB45UXRT000123"),
            profile_name: Some("Onix de teste"),
            extra_names: &[],
            session: Some(&session),
            report: Some(&precomputed),
            annotations: &[Annotation::Marker {
                time_ms: 500,
                name: "Ponto",
            }],
            debug: Some((&dir, &did)),
            debug_jsonl: None,
            privacy: Privacy::Private,
            portuguese: false,
        };
        let summary = export.summary().unwrap();
        let sum_json: Value = serde_json::from_str(extract_fences(&summary)[0].1).unwrap();
        assert_eq!(sum_json["md_schema_version"], "3.0.1");
        assert_eq!(sum_json["block_index"][0]["block"], "B000");
        assert_eq!(sum_json["block_index"][1]["block"], "B001");
        assert!(
            sum_json["statistics"]["channels"]["rpm"]
                .get("time_weighted_mean")
                .is_some()
        );
        assert!(
            sum_json["statistics"]["channels"]["ambient_temp"]
                .get("time_weighted_mean")
                .is_none()
        );

        let mut direct_bytes = Vec::new();
        export.write(&mut direct_bytes, &summary).unwrap();
        let direct_md = String::from_utf8(direct_bytes).unwrap();
        assert!(direct_md.contains("\n**Privacy applied:** Private\n"));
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
        assert_eq!(
            direct_blocks[1]["readings"]["speed"]["ecu"],
            serde_json::json!([[0, null]])
        );

        let frames = &session.frames;
        let decoded_direct = decode_direct_frames(&direct_md);
        assert_eq!(decoded_direct.len(), frames.len());
        for (orig, dec) in frames.iter().zip(decoded_direct.iter()) {
            assert_eq!(orig.t_ms, dec.t_ms);
            assert_eq!(orig.precise, dec.precise);
            assert_eq!(orig.speed_age_ms, dec.speed_age_ms);
            assert_eq!(orig.missing.as_ref(), dec.missing.as_slice());
            for (k, v) in &orig.values {
                assert_eq!(
                    v.to_bits(),
                    dec.values[k].to_bits(),
                    "mismatch on {k} at {}",
                    orig.t_ms
                );
            }
            for (k, v) in &orig.sources {
                assert_eq!(
                    *v as u32, dec.sources[k],
                    "ecu mismatch on {k} at {}",
                    orig.t_ms
                );
            }
            assert_eq!(orig.sources.iter().count(), dec.sources.len());
        }

        // The debug text keeps tabs, line breaks and fences, escaped.
        assert!(direct_md.contains(&tsv_escape("AT\tOK\n```fence")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_export_learns_from_later_rows_before_writing_any_section() {
        use crate::debug::{Cat, writer::Recorder};
        let dir = std::env::temp_dir().join(format!("obd-ai-late-{}", uuid_simple()));
        let rec = Recorder::new();
        let id = rec
            .start(
                &dir,
                Privacy::Full,
                serde_json::json!({"note":"PerfilAzul"}),
            )
            .unwrap();
        rec.record(Cat::Error, None, "PerfilAzul", None);
        rec.record(
            Cat::Config,
            None,
            "settings",
            Some(serde_json::json!({"profile":"PerfilAzul"})),
        );
        rec.stop();
        let jsonl = dir.join("debug.jsonl");
        std::fs::write(
            &jsonl,
            r#"{"cats":["error","config"],"note":"PerfilAzul"}
[-1,0,null,null,"PerfilAzul"]
[1,1,null,null,"settings",{"profile":"PerfilAzul"}]
"#,
        )
        .unwrap();
        let session = Session {
            adapter: "Teste PerfilAzul".into(),
            ..Default::default()
        };
        for local in [false, true] {
            let mut export = Export {
                vin: None,
                profile_name: Some("OutroNome"),
                extra_names: &[],
                session: Some(&session),
                report: None,
                annotations: &[],
                debug: local.then_some((dir.as_path(), id.as_str())),
                debug_jsonl: (!local).then_some(jsonl.as_path()),
                privacy: Privacy::Full,
                portuguese: true,
            };
            let full = export.summary().unwrap();
            let mut md = Vec::new();
            export.write(&mut md, &full).unwrap();
            assert!(String::from_utf8(md).unwrap().contains("PerfilAzul"));
            export.privacy = Privacy::Private;
            assert!(!export.summary().unwrap().contains("PerfilAzul"));
            let mut md = Vec::new();
            export.write(&mut md, &full).unwrap();
            assert!(!String::from_utf8(md).unwrap().contains("PerfilAzul"));
        }
        let _ = std::fs::remove_dir_all(dir);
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
        rec.record(crate::debug::Cat::Error, None, "falha em Meu Onix", None);
        rec.record(
            crate::debug::Cat::Elm,
            Some(crate::debug::Dir::Tx),
            "22F100",
            None,
        );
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
            extra_names: &[],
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
        export.write(&mut md, &summary).unwrap();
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
            extra_names: &[],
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
        assert_eq!(
            sum_json["statistics"]["channels"]["calc_fuel_flow"]["unit"],
            "L/h"
        );
        assert_eq!(
            sum_json["statistics"]["channels"]["calc_economy"]["unit"],
            "km/L"
        );

        let mut direct_bytes = Vec::new();
        export.write(&mut direct_bytes, &summary).unwrap();
        let direct_md = String::from_utf8(direct_bytes).unwrap();
        let ctx_json: Value = serde_json::from_str(extract_fences(&direct_md)[1].1).unwrap();
        assert_eq!(
            ctx_json["channel_catalog"]["calc_fuel_flow"]["source"],
            "derived"
        );
        assert_eq!(ctx_json["channel_catalog"]["calc_fuel_flow"]["unit"], "L/h");
        assert_eq!(
            ctx_json["channel_catalog"]["calc_economy"]["source"],
            "derived"
        );
        assert_eq!(ctx_json["channel_catalog"]["calc_economy"]["unit"], "km/L");
    }

    #[test]
    fn extra_names_are_redacted_only_in_private_mode() {
        let session = Session::default();
        let make = |privacy| Export {
            vin: None,
            profile_name: Some("NomeAtual"),
            extra_names: &["ApelidoAntigo"],
            session: Some(&session),
            report: None,
            annotations: &[Annotation::Marker {
                time_ms: 0,
                name: "nota sobre ApelidoAntigo e NomeAtual",
            }],
            debug: None,
            debug_jsonl: None,
            privacy,
            portuguese: true,
        };
        let priv_exp = make(Privacy::Private);
        let priv_summary = priv_exp.summary().unwrap();
        let mut priv_md = Vec::new();
        priv_exp.write(&mut priv_md, &priv_summary).unwrap();
        let priv_md = String::from_utf8(priv_md).unwrap();
        assert!(!priv_md.contains("ApelidoAntigo"));
        assert!(!priv_md.contains("NomeAtual"));

        let full_exp = make(Privacy::Full);
        let full_summary = full_exp.summary().unwrap();
        let mut full_md = Vec::new();
        full_exp.write(&mut full_md, &full_summary).unwrap();
        let full_md = String::from_utf8(full_md).unwrap();
        assert!(full_md.contains("ApelidoAntigo"));
        assert!(full_md.contains("NomeAtual"));
    }

    #[test]
    fn non_monotonic_frames_sort_into_monotonic_blocks_and_jsonl_summary_renders() {
        let session = Session {
            frames: vec![
                Frame {
                    t_ms: 300_500,
                    values: [("rpm", 2000.0)].into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 1_000,
                    values: [("rpm", 800.0)].into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 300_100,
                    values: [("rpm", 1800.0)].into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let index = metadata::summary(&session, &RecordingReport::from_session(&session));
        assert_eq!(index["block_index"][0]["frames"], 1);
        assert_eq!(index["block_index"][1]["frames"], 2);
        assert_eq!(index["session"]["last_frame_ms"], 300500);
        let dir = std::env::temp_dir().join(format!("obd-ai-b6-{}", uuid_simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let jsonl = dir.join("debug.jsonl");
        std::fs::write(
            &jsonl,
            concat!(
                "{\"v\":1,\"started_at_unix_ms\":1000,\"dropped\":0}\n",
                "[0,2,2,null,\"erro de leitura teste\",null]\n"
            ),
        )
        .unwrap();
        let export = Export {
            vin: None,
            profile_name: None,
            extra_names: &[],
            session: Some(&session),
            report: None,
            annotations: &[],
            debug: None,
            debug_jsonl: Some(&jsonl),
            privacy: Privacy::Full,
            portuguese: true,
        };
        let summary = export.summary().unwrap();
        assert!(summary.contains("### Depuração"));
        assert!(summary.contains("erro de leitura teste"));

        let mut md = Vec::new();
        export.write(&mut md, &summary).unwrap();
        let md = String::from_utf8(md).unwrap();
        // Expect 2 distinct blocks (0 ms and 300000 ms) and sorted timestamps.
        let blocks: Vec<u64> = extract_fences(&md)
            .into_iter()
            .filter(|(lang, _)| *lang == "jsonl")
            .flat_map(|(_, body)| body.lines())
            .filter(|l| !l.is_empty())
            .map(|l| {
                serde_json::from_str::<Value>(l).unwrap()["start_ms"]
                    .as_u64()
                    .unwrap()
            })
            .collect();
        assert_eq!(blocks, vec![0, 300_000]);
        let decoded_ts: Vec<u64> = decode_direct_frames(&md)
            .into_iter()
            .map(|f| f.t_ms)
            .collect();
        assert_eq!(decoded_ts, vec![1_000, 300_100, 300_500]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inverted_index_range_is_rejected_and_expand_skips_inverted() {
        assert!(serde_json::from_str::<encoding::IndexItem>("[5,2]").is_err());
        assert_eq!(
            serde_json::from_str::<encoding::IndexItem>("[2,5]").unwrap(),
            encoding::IndexItem::Range(2, 5)
        );
        assert!(encoding::expand_indices(&[encoding::IndexItem::Range(5, 2)]).is_empty());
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
