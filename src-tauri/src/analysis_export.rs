//! Descriptive Markdown for a closed capture. The complete file is streamed.
use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use obd_ai::{
    debug::read,
    privacy::{Filter, Privacy},
};
use obd_core::{report::RecordingReport, session::Session};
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
                "started_at_unix_ms": session.started_at_unix_ms, "app_version": session.app_version,
                "vehicle": session.vehicle, "fuel_snapshot": session.fuel_snapshot,
                "pids": session.pids, "diagnostics": session.diagnostics, "events": session.events,
            });
            filter.learn(&context);
            filter.apply(&mut context);
            writeln!(
                out,
                "|{}|\n|---|\n|{}|\n",
                self.text("Contexto e diagnóstico", "Context and diagnostics"),
                cell(&context.to_string())
            )
            .map_err(file_error)?;
            writeln!(out, "{}\n\n|ms|{}|{}|ECU (hex)|{}|{}|\n|---:|---|---|---|---:|---|",
                self.text("Cada linha é um quadro. Os valores usam a forma parâmetro=valor, separados por espaço.",
                    "Each row is a frame. Values use the form parameter=value, separated by spaces."),
                self.text("Leituras", "Readings"), self.text("Sem resposta", "Missing"),
                self.text("Idade da velocidade (ms)", "Speed age (ms)"), self.text("Modo preciso", "Precision mode"),
            ).map_err(file_error)?;
            for frame in &session.frames {
                write!(out, "|{}|", frame.t_ms).map_err(file_error)?;
                for (key, value) in frame.values.iter() {
                    write!(out, "{key}={value} ").map_err(file_error)?;
                }
                write!(out, "|{}|", frame.missing.join(" ")).map_err(file_error)?;
                for (key, value) in frame.sources.iter() {
                    write!(out, "{key}={:X} ", *value as u32).map_err(file_error)?;
                }
                writeln!(
                    out,
                    "|{}|{}|",
                    frame
                        .speed_age_ms
                        .map(|ms| ms.to_string())
                        .unwrap_or_default(),
                    u8::from(frame.precise)
                )
                .map_err(file_error)?;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use obd_core::session::Frame;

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
        assert!(compact.contains("100–1000 ms") && !compact.contains("|1000|rpm=812.125"));
        assert!(complete.contains("|1000|rpm=812.125"));
        for private in [vin, "Onix de teste", "Nome de teste"] {
            assert!(!compact.contains(private) && !complete.contains(private));
        }
        export.privacy = Privacy::Full;
        let full = export.summary().unwrap();
        assert!(
            full.contains(vin) && full.contains("Onix de teste") && full.contains("Nome de teste")
        );
    }
}
