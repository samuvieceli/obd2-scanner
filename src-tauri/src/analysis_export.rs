//! Descriptive Markdown for a closed capture (`v3.0.1`, backed by `obd_ai::markdown`).

use std::io::Write;
use std::path::Path;

use obd_ai::{
    markdown::{Annotation, Export as InnerExport},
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

    fn as_inner<'a>(
        &'a self,
        annotations: &'a [Annotation<'a>],
        extra_names: &'a [&'a str],
    ) -> InnerExport<'a> {
        InnerExport {
            vin: self.vehicle.vin.as_deref(),
            profile_name: self.vehicle.profile_name.as_deref(),
            extra_names,
            session: self.session,
            report: self.report,
            annotations,
            debug: self.debug,
            debug_jsonl: self.debug_jsonl,
            privacy: self.privacy,
            portuguese: self.portuguese,
        }
    }

    pub fn write(&self, out: &mut impl Write) -> CmdResult<()> {
        self.write_captured(out, None)
    }

    pub fn write_captured(
        &self,
        out: &mut impl Write,
        captured: Option<obd_ai::debug::read::DebugCapture>,
    ) -> CmdResult<()> {
        let anns = self.convert_annotations();
        let extra_names: Vec<&str> = self
            .vehicle
            .previous_profile_names
            .iter()
            .map(String::as_str)
            .collect();
        self.as_inner(&anns, &extra_names)
            .write_captured(out, captured)
            .map_err(file_error)
    }
}
