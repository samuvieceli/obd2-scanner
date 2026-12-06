//! Descriptive Markdown for a closed capture (`v3.0.0`, backed by `obd_ai::markdown`).

use std::io::Write;
use std::path::Path;

pub(crate) use obd_ai::markdown::AnalysisFormat;
use obd_ai::{
    markdown::{Annotation, Export as InnerExport, PreparedExport},
    privacy::Privacy,
};
use obd_core::{report::RecordingReport, session::Session};

use crate::{
    CmdError, CmdResult,
    history::{HistoryVehicle, RecordingAnnotation},
};

fn file_error(error: impl ToString) -> CmdError {
    CmdError::other("file", error)
}

pub(crate) struct Export<'a> {
    pub vehicle: &'a HistoryVehicle,
    pub session: Option<&'a Session>,
    pub report: Option<&'a RecordingReport>,
    pub annotations: &'a [RecordingAnnotation],
    pub debug: Option<(&'a Path, &'a str)>,
    pub debug_jsonl: Option<&'a Path>,
    pub privacy: Privacy,
    pub portuguese: bool,
}

impl Export<'_> {
    fn convert_annotations(&self) -> Vec<Annotation<'_>> {
        self.annotations
            .iter()
            .map(|ann| match ann {
                RecordingAnnotation::Marker { time_ms, name } => Annotation::Marker {
                    time_ms: *time_ms,
                    name: name.as_str(),
                },
                RecordingAnnotation::Excerpt { start_ms, end_ms } => Annotation::Excerpt {
                    start_ms: *start_ms,
                    end_ms: *end_ms,
                },
            })
            .collect()
    }

    fn as_inner<'a>(&'a self, annotations: &'a [Annotation<'a>]) -> InnerExport<'a> {
        InnerExport {
            vin: self.vehicle.vin.as_deref(),
            profile_name: self.vehicle.profile_name.as_deref(),
            session: self.session,
            report: self.report,
            annotations,
            debug: self.debug,
            debug_jsonl: self.debug_jsonl,
            privacy: self.privacy,
            portuguese: self.portuguese,
        }
    }

    pub fn summary(&self) -> CmdResult<String> {
        let anns = self.convert_annotations();
        self.as_inner(&anns).summary().map_err(file_error)
    }

    pub fn write(&self, out: &mut impl Write, summary: &str, format: AnalysisFormat) -> CmdResult<()> {
        let anns = self.convert_annotations();
        self.as_inner(&anns)
            .write(out, summary, format)
            .map_err(file_error)
    }

    pub fn write_both(
        &self,
        summary: &str,
        direct_out: &mut impl Write,
        code_out: &mut impl Write,
    ) -> CmdResult<()> {
        let anns = self.convert_annotations();
        let inner = self.as_inner(&anns);
        let prepared: PreparedExport<'_> = inner.prepare().map_err(file_error)?;
        inner
            .write_prepared(direct_out, summary, &prepared, AnalysisFormat::Direct)
            .map_err(file_error)?;
        inner
            .write_prepared(code_out, summary, &prepared, AnalysisFormat::Code)
            .map_err(file_error)
    }
}
