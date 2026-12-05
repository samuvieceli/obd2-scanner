//! Descriptive Markdown for a closed capture. The complete file is streamed.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use obd_ai::{
    debug::read,
    privacy::{Filter, Privacy},
};
use obd_core::{
    report::RecordingReport,
    session::{Frame, Session},
};
use serde::Serialize;
use serde_json::Value;

use crate::{
    CmdError, CmdResult,
    history::{HistoryVehicle, RecordingAnnotation},
};

fn file_error(error: impl ToString) -> CmdError {
    CmdError::other("file", error)
}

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

const MINUTE_MS: u64 = 60_000;

#[derive(Default, Serialize)]
struct ReadingColumn {
    values: Vec<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    at: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ages_ms: Vec<Option<u64>>,
    // Changes in sender, indexed within this column's values. An explicit
    // null resets the sender to unknown. Each block starts with unknown senders.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ecu: Vec<(usize, Option<u32>)>,
}

#[derive(Serialize)]
struct MinuteBlock<'a> {
    start_ms: u64,
    frames_ms: Vec<u64>,
    readings: BTreeMap<&'a str, ReadingColumn>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    missing: Vec<(usize, &'a [String])>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    precise: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    speed_age_ms: Vec<(usize, u64)>,
}

impl<'a> MinuteBlock<'a> {
    fn new(frames: &'a [Frame]) -> Self {
        let mut block = Self {
            start_ms: frames[0].t_ms / MINUTE_MS * MINUTE_MS,
            frames_ms: Vec::with_capacity(frames.len()),
            readings: BTreeMap::new(),
            missing: Vec::new(),
            precise: Vec::new(),
            speed_age_ms: Vec::new(),
        };
        for (index, frame) in frames.iter().enumerate() {
            block.frames_ms.push(frame.t_ms);
            if !frame.missing.is_empty() {
                block.missing.push((index, &frame.missing));
            }
            if frame.precise {
                block.precise.push(index);
            }
            if let Some(age) = frame.speed_age_ms {
                block.speed_age_ms.push((index, age));
            }
            for (position, (key, &value)) in frame.values.iter().enumerate() {
                let column = block.readings.entry(key).or_default();
                let sender = frame.sources.get(key).map(|&id| id as u32);
                if sender != column.ecu.last().and_then(|&(_, id)| id) {
                    column.ecu.push((column.values.len(), sender));
                }
                column.values.push(value);
                column.at.push(index);
                column
                    .ages_ms
                    .push(frame.sample_ages_ms.get(position).copied());
            }
        }
        for column in block.readings.values_mut() {
            if column.at.len() == frames.len() {
                column.at.clear();
            }
            if column.ages_ms.iter().all(Option::is_none) {
                column.ages_ms.clear();
            }
        }
        block
    }
}

pub(crate) struct Export<'a> {
    pub vehicle: &'a HistoryVehicle,
    pub session: Option<&'a Session>,
    pub annotations: &'a [RecordingAnnotation],
    pub debug: Option<(&'a Path, &'a str)>,
    pub privacy: Privacy,
    pub portuguese: bool,
}

impl Export<'_> {
    fn text<'a>(&self, pt: &'a str, en: &'a str) -> &'a str {
        if self.portuguese { pt } else { en }
    }

    fn report_filter(&self) -> Filter {
        let mut filter = Filter::new(self.privacy, self.vehicle.profile_name.iter());
        if let Some(vin) = &self.vehicle.vin {
            filter.add_vin(vin);
        }
        filter
    }

    pub fn summary(&self) -> CmdResult<String> {
        let filter = self.report_filter();
        let mut summary = String::from(self.text(
            "## Resumo\n\nO OBD2 Scanner lê parâmetros e códigos das centrais do veículo por um adaptador ELM327. Cada quadro reúne as respostas de um ciclo de leitura. O tempo em ms é relativo ao início da respectiva coleta. Os valores usam as unidades indicadas. Ausências são lacunas na coleta. Alertas refletem limites configurados e os indícios do relatório descrevem padrões observados. Códigos relatam condições registradas pela central e podem ter várias causas.\n",
            "## Summary\n\nOBD2 Scanner reads parameters and trouble codes from vehicle control units via an ELM327 adapter. Each frame holds the responses from one polling cycle. Time in ms is relative to the start of its capture. Values use the listed units. Missing values are gaps in sampling. Alerts reflect configured limits, and report findings describe observed patterns. Trouble codes report conditions recorded by the control unit and may have several causes.\n",
        ));
        if self.privacy == Privacy::Full {
            let _ = writeln!(
                summary,
                "\n{}: {} · VIN: {}",
                self.text("Veículo", "Vehicle"),
                cell(self.vehicle.profile_name.as_deref().unwrap_or("—")),
                cell(self.vehicle.vin.as_deref().unwrap_or("—"))
            );
        }
        if let Some(session) = self.session {
            let report = RecordingReport::from_session(session);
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
                "\n| {} | {} | {} | {} | {} | {} |\n|---|---|---:|---:|---:|---:|",
                self.text("Parâmetro", "Parameter"),
                self.text("Unidade", "Unit"),
                self.text("Leituras", "Readings"),
                self.text("Mínimo", "Minimum"),
                self.text("Média", "Mean"),
                self.text("Máximo", "Maximum")
            );
            for stat in &report.stats {
                let _ = writeln!(
                    summary,
                    "|{}|{}|{}|{:.4}|{:.4}|{:.4}|",
                    cell(&filter.text(&stat.key)),
                    cell(&filter.text(&stat.unit)),
                    stat.count,
                    stat.min,
                    stat.avg,
                    stat.max
                );
            }
            let _ = writeln!(
                summary,
                "\n#### {}\n",
                self.text(
                    "Marcadores, excertos, alertas e falhas",
                    "Markers, excerpts, alerts and faults"
                )
            );
            for mark in &report.marks {
                let _ = writeln!(
                    summary,
                    "- {} · {mark} ms",
                    self.text("Marcador da gravação", "Recording marker")
                );
            }
            for annotation in self.annotations {
                match annotation {
                    RecordingAnnotation::Marker { time_ms, name } => {
                        let name = if self.privacy == Privacy::Private || name.is_empty() {
                            self.text("Marcador", "Marker").to_owned()
                        } else {
                            cell(name)
                        };
                        let _ = writeln!(summary, "- {time_ms} ms · {name}");
                    }
                    RecordingAnnotation::Excerpt { start_ms, end_ms } => {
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
            for snapshot in &report.diagnostics {
                if let Some(mut dtcs) = snapshot.dtcs.clone() {
                    filter.apply(&mut dtcs);
                    let _ = writeln!(
                        summary,
                        "- {} · {} ms · {}",
                        self.text("Códigos da central", "Control unit codes"),
                        snapshot.t_ms,
                        cell(&dtcs.to_string())
                    );
                }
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
            let report = read::summary(root, id, self.privacy).map_err(file_error)?;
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
                        cell(error["text"].as_str().unwrap_or(""))
                    );
                }
            }
        }
        Ok(summary)
    }

    pub fn write(&self, out: &mut impl Write, summary: &str, complete: bool) -> CmdResult<()> {
        let (title, notice) = if complete {
            (self.text("COMPLETO", "COMPLETE"), self.text(
                "Se a gravação for longa demais para ler inteira, use o resumo do começo.",
                "If the recording is too long to read in full, use the summary at the beginning."))
        } else {
            (
                self.text("COMPACTO", "COMPACT"),
                self.text(
                    "Os dados completos estão no outro arquivo.",
                    "The full data is in the other file.",
                ),
            )
        };
        writeln!(out, "# OBD2 Scanner · {title}\n\n> {notice}\n\n{summary}").map_err(file_error)?;
        if complete {
            self.write_details(out)?;
        }
        Ok(())
    }

    fn write_details(&self, out: &mut impl Write) -> CmdResult<()> {
        if let Some(session) = self.session {
            let mut filter = self.report_filter();
            writeln!(
                out,
                "\n## {}\n",
                self.text("Dados da gravação", "Recording data")
            )
            .map_err(file_error)?;
            let mut context = serde_json::json!({
                "format_version": session.format_version, "started_at_unix_ms": session.started_at_unix_ms,
                "app_version": session.app_version, "adapter": session.adapter, "protocol": session.protocol,
                "vehicle": session.vehicle, "fuel_snapshot": session.fuel_snapshot,
                "pids": session.pids, "diagnostics": session.diagnostics, "events": session.events,
                "marks": session.marks, "automatic": session.automatic,
            });
            filter.learn(&context);
            filter.apply(&mut context);
            writeln!(
                out,
                "### {}\n\n```json\n{}\n```\n",
                self.text("Contexto e diagnóstico", "Context and diagnostics"),
                context
            )
            .map_err(file_error)?;
            writeln!(
                out,
                "{}\n\n```jsonl",
                self.text(
                    "Cada linha JSON é um minuto com leituras. `start_ms` aponta o início desse minuto na gravação. `frames_ms` contém os horários dos quadros desde o início da gravação. Em `readings`, cada parâmetro traz seus `values` na unidade indicada no contexto. Com `at`, os valores correspondem aos índices informados em `frames_ms`, começando em zero. Sem `at`, há um valor por quadro. `ages_ms` acompanha os valores nessa ordem. Subtraia a idade do horário do quadro para obter o horário em que a resposta chegou. Uma idade ausente ou nula indica horário da resposta desconhecido. `ecu` registra mudanças de central com pares [índice em values, ID decimal ou null]. `missing` lista pares [índice do quadro, parâmetros sem resposta]. Uma ausência em ambas as listas indica que o parâmetro ficou fora do quadro. `precise` lista quadros em modo preciso e `speed_age_ms` lista pares [índice do quadro, idade da velocidade], inclusive de gravações antigas.",
                    "Each JSON line is one minute with readings. `start_ms` is the start of that minute in the recording. `frames_ms` contains frame times since the start of the recording. In `readings`, each parameter has its `values` in the unit listed in the context. When `at` is present, the values match the listed zero-based indices in `frames_ms`. Without `at`, there is one value per frame. `ages_ms` follows the same order as the values. Subtract the age from the frame time to get when the reply arrived. An absent or null age means its reply time is unknown. `ecu` records changes in sender as [index in values, decimal ID or null]. `missing` lists [frame index, unanswered parameters] pairs. Absence from both lists means the parameter was left out of the frame. `precise` lists precision-mode frames and `speed_age_ms` lists [frame index, speed age] pairs, including those from older recordings."
                ),
            )
            .map_err(file_error)?;
            for frames in session
                .frames
                .chunk_by(|a, b| a.t_ms / MINUTE_MS == b.t_ms / MINUTE_MS)
            {
                write_json_line(out, &MinuteBlock::new(frames))?;
            }
            writeln!(out, "```").map_err(file_error)?;
        }
        if let Some((root, id)) = self.debug {
            let (info, events) = read::filtered(root, id, self.privacy).map_err(file_error)?;
            writeln!(
                out,
                "\n## {}\n\n|{}|\n|---|\n|{}|\n\n|ms|{}|\n|---:|---|",
                self.text("Eventos da depuração", "Debug events"),
                self.text("Sessão", "Session"),
                cell(&info.to_string()),
                self.text("Evento (JSON)", "Event (JSON)")
            )
            .map_err(file_error)?;
            for event in events {
                let json = serde_json::to_value(&event).map_err(file_error)?;
                writeln!(out, "|{}|{}|", event.ms, cell(&Value::to_string(&json)))
                    .map_err(file_error)?;
            }
        }
        Ok(())
    }
}

fn write_json_line(out: &mut impl Write, value: &impl Serialize) -> CmdResult<()> {
    serde_json::to_writer(&mut *out, value).map_err(file_error)?;
    writeln!(out).map_err(file_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_modes_share_the_summary_complete_keeps_original_frames_and_private_hides_identity() {
        let vin = "9BWAB45UXRT000123";
        let vehicle = HistoryVehicle {
            vin: Some(vin.into()),
            profile_name: Some("Onix de teste".into()),
            ..Default::default()
        };
        let mut session = Session {
            frames: vec![Frame {
                t_ms: 1_000,
                values: [("rpm", 812.125)].into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        session.vehicle.vin = Some(vin.into());
        let annotations = [
            RecordingAnnotation::Marker {
                time_ms: 1_000,
                name: "Nome de teste".into(),
            },
            RecordingAnnotation::Excerpt {
                start_ms: 100,
                end_ms: 1_000,
            },
        ];
        let mut export = Export {
            vehicle: &vehicle,
            session: Some(&session),
            annotations: &annotations,
            debug: None,
            privacy: Privacy::Private,
            portuguese: true,
        };
        let summary = export.summary().unwrap();
        let output = |export: &Export<'_>, summary: &str, complete| {
            let mut bytes = Vec::new();
            export.write(&mut bytes, summary, complete).unwrap();
            String::from_utf8(bytes).unwrap()
        };
        let compact = output(&export, &summary, false);
        let complete = output(&export, &summary, true);
        assert!(compact.contains(&summary) && complete.contains(&summary));
        assert!(compact.contains("100–1000 ms") && !compact.contains("```jsonl"));
        assert!(complete.contains(r#""frames_ms":[1000],"readings":{"rpm":{"values":[812.125]}}"#));
        for private in [vin, "Onix de teste", "Nome de teste"] {
            assert!(!compact.contains(private) && !complete.contains(private));
        }
        export.privacy = Privacy::Full;
        let full = export.summary().unwrap();
        assert!(
            full.contains(vin) && full.contains("Onix de teste") && full.contains("Nome de teste")
        );
    }

    #[test]
    fn complete_export_keeps_sparse_readings_and_times_across_minute_boundaries() {
        let engine = f64::from(0x7E8_u32);
        let session = Session {
            marks: vec![59_975],
            frames: vec![
                Frame {
                    t_ms: 59_900,
                    values: [("speed", 12.0), ("rpm", 812.125)].into(),
                    sample_ages_ms: [34, 0].into(),
                    speed_age_ms: Some(0),
                    sources: [("rpm", engine), ("speed", engine)].into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 59_950,
                    values: [("rpm", 827.0625)].into(),
                    missing: ["speed".into()].into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 59_999,
                    values: [("rpm", 831.5)].into(),
                    sample_ages_ms: [7].into(),
                    sources: [("rpm", engine)].into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 60_000,
                    values: [("speed", 13.0)].into(),
                    speed_age_ms: Some(3),
                    sources: [("speed", engine)].into(),
                    precise: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let export = Export {
            vehicle: &HistoryVehicle::default(),
            session: Some(&session),
            annotations: &[],
            debug: None,
            privacy: Privacy::Full,
            portuguese: false,
        };
        let mut out = Vec::new();
        export.write(&mut out, "", true).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains(r#""marks":[59975]"#));
        let lines = text.split_once("```jsonl\n").unwrap().1;
        let blocks: Vec<Value> = lines
            .lines()
            .take_while(|line| *line != "```")
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            blocks,
            [
                serde_json::json!({
                    "start_ms": 0, "frames_ms": [59_900, 59_950, 59_999],
                    "readings": {
                        "rpm": {"values": [812.125, 827.0625, 831.5], "ages_ms": [34, null, 7],
                            "ecu": [[0, 0x7E8], [1, null], [2, 0x7E8]]},
                        "speed": {"values": [12.0], "at": [0], "ages_ms": [0],
                            "ecu": [[0, 0x7E8]]},
                    },
                    "missing": [[1, ["speed"]]], "speed_age_ms": [[0, 0]],
                }),
                serde_json::json!({
                    "start_ms": 60_000, "frames_ms": [60_000],
                    "readings": {"speed": {"values": [13.0], "ecu": [[0, 0x7E8]]}},
                    "precise": [0], "speed_age_ms": [[0, 3]],
                }),
            ]
        );
    }
}
