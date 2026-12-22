// Typed bridge to the Rust backend (src-tauri/src/lib.rs and its command files).
import { invoke as tauriInvoke, type InvokeArgs } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { state } from "./store";
import { debugEvent } from "./debuglog";
import { british } from "./locales/en-GB";
import type { HistoryEntry, HistoryVehicle, RecordingAnnotation } from "./history";

// Capture both identifiers synchronously at the IPC boundary, including
// when a screen passes an API method as a callback.
function currentLink() {
  return { connectionId: state.connectionId, linkRevision: state.linkRevision };
}

/** Calls Rust; a failed command is also noted in the debug diary (when on). */
function invoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  return tauriInvoke<T>(cmd, args).catch((e: unknown) => {
    debugEvent("error", `command ${cmd} failed`, { error: e });
    throw e;
  });
}

export interface CmdError {
  code: string;
  message: string;
}

export interface PortInfo {
  name: string;
  kind: "usb" | "bluetooth" | "bluetooth_in" | "pci" | "unknown";
  description: string;
}

export type Category = "engine" | "fuel" | "air" | "temperature" | "emissions" | "electrical" | "vehicle";

export interface PidMeta {
  pid: number;
  key: string;
  unit: string;
  min: number;
  max: number;
  category: Category;
}

/** Car model with manufacturer parameters (OBDb data, crates/obd-core/src/maker.rs). */
export interface MakerModel {
  id: string;
  make: string;
  model: string;
  params: number;
  /** Parameters confirmed on a real car in some model year. */
  verified: number;
  required_years?: number[];
}

/** A named raw value: `word` is on/off/yes/no, otherwise `en`/`pt` name it. */
export interface MakerState {
  raw: number;
  word?: "on" | "off" | "yes" | "no";
  en?: string;
  pt?: string;
}

/** One manufacturer parameter of the chosen model. */
export interface MakerParam {
  key: string;
  name: string;
  service: number;
  identifier: string;
  header: string;
  request_group: number;
  bit: number;
  description?: string;
  /** OBDb group: Engine, Transmission, Battery... */
  group: string;
  unit: string;
  min: number;
  max: number;
  /** Confirmed on a real car (in this model year, when known). */
  verified: boolean;
  states?: MakerState[];
}

export interface AdapterInfo {
  version: string;
  protocol: string;
  protocol_number: string;
  transport: string;
  supported_pids: number[];
  unsupported_pid_keys?: string[];
  unconfirmed_pid_from?: number | null;
  unconfirmed_pid_keys?: string[];
  unsupported_at: string[];
  likely_clone: boolean;
  /** Remembered protocol at the last search: true answered, false failed (searched), null not tried. */
  remembered_protocol?: boolean | null;
}

export type ConnectionTarget =
  | { kind: "serial"; port: string; baud_rate: number }
  | { kind: "tcp"; host: string; port: number }
  | { kind: "ble"; id: string; name: string }
  | { kind: "demo" };

export interface BleDevice {
  id: string;
  name: string;
  rssi: number | null;
  likely_obd: boolean;
}

export interface ElmConfig {
  command_timeout_ms: number;
  reset_timeout_ms: number;
  search_timeout_ms: number;
  protocol: string;
  elm_timeout_hex: string;
  multi_pid: boolean;
  /** Protocol found last time with this adapter and car, tried first ("" = none; see protocolmemory.ts). */
  remembered_protocol?: string;
}

export interface ConnectResult {
  linkRevision: number;
  adapter: AdapterInfo;
  vehicleError: CmdError | null;
  /** Automatic reconnection asked for but impossible on this serial port (see lib.rs). */
  reconnectOff: "usb_no_serial" | "not_identifiable" | null;
}

export interface DtcInfo {
  code: string;
  description: string;
  system: string;
  generic: boolean;
  known: boolean;
  brand: string | null;
  translated: boolean;
}

/** The Rust side only knows Portuguese and (American) English: texts asked
 *  for in en-GB get the British spelling here, like the rest of the screens. */
const gb = (lang: string) => (text: string) => (lang === "en-GB" ? british(text) : text);
const gbDtc = (fix: (s: string) => string) => (d: DtcInfo): DtcInfo => ({ ...d, description: fix(d.description) });

export interface DtcReport {
  stored: DtcInfo[];
  pending: DtcInfo[];
  permanent: DtcInfo[];
  /** Mode 03, 07, 0A, in service order. */
  quality?: ("complete" | "partial" | "unsupported" | "unavailable")[];
  permanentSupported?: boolean;
  storedAvailable?: boolean;
  pendingAvailable?: boolean;
}

export interface FreezeFrame {
  dtc: DtcInfo | null;
  values: { key: string; value: number }[];
}

export type MonitorState = "complete" | "incomplete" | "not_supported";

export interface TestResult {
  mid: number;
  tid: number;
  uas_id: number;
  value: number;
  min: number;
  max: number;
  unit: string;
  scaled: boolean;
  passed: boolean;
  /** `false`: the ECU has not run this test yet (all zero); not a pass. */
  completed?: boolean;
  /** The minimum is the lowest raw number: only the upper limit counts (absent in older recordings). */
  min_open?: boolean;
  /** The maximum is the highest raw number: only the lower limit counts (absent in older recordings). */
  max_open?: boolean;
  group: string;
  index: number;
  test: string | null;
}

export interface Readiness {
  mil_on: boolean;
  dtc_count: number;
  compression_ignition: boolean;
  monitors: { key: string; state: MonitorState }[];
}

export interface VehicleIdentity {
  ecu_address?: number | null;
  vin: string | null;
  calibration_id: string | null;
  ecu_name: string | null;
  /** PID 1C code (e.g. 29 = OBDBr-2), when the car answers it. */
  obd_standard?: number | null;
  /** PID 51 code (e.g. 9 = bifuel running gasoline), when the car answers it. */
  fuel_type?: number | null;
  oxygen_sensor_locations?: { bank: number; sensor: number }[] | null;
}

export interface VinInfo {
  vin: string;
  valid_format: boolean;
  check_digit_ok: boolean | null;
  wmi: string;
  region: string;
  country: string;
  manufacturer: string | null;
  model_year: number | null;
  plant_code: string;
  serial: string;
}

export interface VehicleInfo {
  adapter: AdapterInfo;
  identity: VehicleIdentity;
  vinInfo: VinInfo | null;
  batteryVoltage: number | null;
}

export interface RecordingStatus {
  recording: boolean;
  frames: number;
  /** Events marked in the recording in progress. */
  marks: number;
  lastFrames: number;
  lastDurationS: number;
  /** Start of the recording in progress (or the last one). */
  startedAtUnixMs: number | null;
  activeId: string | null;
  lastId: string | null;
  lastHistoryVehicle: HistoryVehicle | null;
  lastStartedAtUnixMs: number | null;
  lastEndedAtUnixMs: number | null;
  lastCaptureDurationMs: number | null;
  historyError: CmdError | null;
  /** The recording is as long as it can be (it can still be reopened): it adds no more readings. */
  full?: boolean;
  /** Faults and alerts the program noticed during it (shown when it stops). */
  events: AutoEvent[];
}

/** Something the program noticed by itself during a recording. */
export interface AutoEvent {
  /** Milliseconds since the start of the recording. */
  t_ms: number;
  kind: "dtc_stored" | "dtc_pending" | "mil" | "alert" | "manual";
  /** Trouble code or parameter key; missing when there is none. */
  code?: string;
}

export type PerformanceEvent =
  | { state: "selected" | "armed" | "started" }
  | { state: "discarded"; reason: import("./perf").PerfAbort }
  | { state: "finished"; time_ms: number; distance_dm: number; rate_deci_hz: number };

export type RecordedEvent = AutoEvent | {
  t_ms: number;
  kind: "performance" | "performance_precise";
  code: import("./perf").PerfTestId;
  performance: PerformanceEvent;
};

export interface DebugSession {
  id: string;
  started_at_unix_ms: number;
  bytes: number;
  app_version: string;
}

/** Debug mode (Settings → Debug mode, see src-tauri/src/debug.rs). */
export interface DebugStatus {
  historyError?: CmdError | null;
  enabled: boolean;
  sinceUnixMs: number;
  autoOffUnixMs: number;
  /** It turned itself off at this start (its days were over). */
  autoTurnedOff: boolean;
  writer: { session: string | null; failed: boolean; dropped: number };
  /** Newest first. */
  sessions: DebugSession[];
  totalBytes: number;
  folder: string;
  /** Global privacy switch (Settings). */
  privacy: "private" | "full";
}

export interface LiveFrame {
  connection_id?: number;
  t_ms: number;
  values: Record<string, number>;
  speed_age_ms?: number | null;
  sample_ages_ms?: number[];
  sources?: Record<string, number>;
  precise?: boolean;
  missing: string[];
  deferred: string[];
  rate_hz: number;
  samples_per_s?: number;
}

export interface AdapterReport {
  claimed: string | null;
  real: string | null;
  probes: { version: string; command: string; result: "accepted" | "rejected" | "no_answer" }[];
  overclaims: boolean;
}

/** How live readings are asked (see crates/obd-core/src/optimize.rs). */
export interface LinkOptimization {
  /** Groups whose answer fits one CAN frame, instead of up to 6 PIDs. */
  shortGroups: boolean;
  /** Response-count digit "1" on those requests. */
  responseCount: boolean;
}

/** Why a wanted connection profile is not (or no longer) in use. */
export type OptimizationReason = "not_can" | "no_headers" | "no_pids" | "several_units" | "refused" | "check_failed" | "fallback";

export interface OptimizationUpdate extends OptimizationStatus {
  connectionId: number;
  linkRevision: number;
  update: number;
}

export interface OptimizationStatus {
  wanted: LinkOptimization;
  active: LinkOptimization;
  reason: OptimizationReason | null;
}

export interface LinkTestRound {
  readingsPerS: number;
  medianMs: number;
  p95Ms: number;
  requests: number;
  failures: number;
}

export type LinkTestMode = "basic" | "complete";

export interface LinkTestScenario {
  name: "fast" | "mixed" | "wide";
  pids: number[];
  candidates: { rule: LinkOptimization; round: LinkTestRound; reason: OptimizationReason | null }[];
}

/** "Test my connection": standard and optimized ways measured on this adapter and car. */
export interface LinkTestReport {
  standard: LinkTestRound;
  optimized: LinkTestRound | null;
  recommended: LinkOptimization;
  gainPercent: number | null;
  reason: OptimizationReason | null;
  pids: number[];
  scenarios?: LinkTestScenario[];
}

export interface EcuInfo {
  address: string;
  role: "engine" | "transmission" | "other";
  supported_pids: number;
  name: string | null;
  /** Chassis number stored in this unit (mode 09 PID 02), when it answers. */
  vin: string | null;
  ids: { key: string; value: string }[];
}

/** Change in the state of the link to the adapter (see worker.rs). */
export interface LinkStatus {
  connectionId: number;
  linkRevision: number;
  state: "recovering" | "recovered" | "vehicle_silent" | "reconnecting" | "reconnected";
  attempt: number;
  nextInS: number;
  adapter: AdapterInfo | null;
  error: CmdError | null;
}

export type Severity = "ok" | "info" | "warning" | "critical";

export interface Finding {
  id: string;
  severity: Severity;
  values: Record<string, number>;
  /** Possible causes, most likely first (`causes.<id>` texts). Two or more:
   * the readings cannot tell them apart, and the screen says so. */
  causes?: string[];
  /** What the other readings say about the causes (`clues.<id>` texts). */
  clues?: string[];
  /** Trouble codes behind a finding about codes (`{codes}` in its text). */
  codes?: string[];
}

export interface ExportPolicy {
  expectedPrivacy: "private" | "full";
  privacyRevision: number;
}

export interface PrivacyStatus {
  privacyRevision: number;
  effective: "private" | "full";
  persisted: "private" | "full" | null;
  diaryConfirmed: boolean;
  pending: boolean;
}

export interface LogEvent {
  connectionId: number;
  linkRevision: number;
  dir: "tx" | "rx" | "info";
  text: string;
}

export interface Session {
  format_version: number;
  app_version: string;
  started_at_unix_ms: number;
  adapter: string;
  protocol: string;
  vehicle: VehicleIdentity;
  pids: PidMeta[];
  frames: {
    t_ms: number;
    values: Record<string, number>;
    missing?: string[];
    speed_age_ms?: number;
    sample_ages_ms?: number[];
    precise?: boolean;
    sources?: Record<string, number>;
  }[];
  fuel_snapshot?: import("./fuel-calculation").FuelSnapshot;
  /** Names in the loaded frames, calculated during native import. */
  frameKeys?: string[];
  /** Moments marked by the driver, ms since the start (missing in old files). */
  marks?: number[];
  /** Diagnostic reads saved with the recording (missing in old files). */
  diagnostics?: DiagnosticSnapshot[];
  /** Faults the program noticed (missing when none). */
  events?: RecordedEvent[];
}

interface SessionLoad {
  id: number | null;
  frameCount: number;
  frameKeys: string[];
  session: Session;
}

async function receiveSession(load: Promise<SessionLoad>): Promise<Session> {
  const { id, frameCount, frameKeys, session } = await load;
  session.frameKeys = frameKeys;
  if (id === null) return session;
  try {
    while (session.frames.length < frameCount) {
      const page = await invoke<Session["frames"]>("session_page", { id });
      if (!page.length) throw { code: "file_damaged", message: "Incomplete recording transfer" };
      session.frames.push(...page);
    }
    return session;
  } catch (error) {
    await invoke<void>("cancel_session_load", { id }).catch(() => undefined);
    throw error;
  }
}

/** Diagnostic reads taken at one moment of a recording; a part that could
 * not be read is missing. */
export interface DiagnosticSnapshot {
  /** Milliseconds since the start of the recording (set by the program). */
  t_ms?: number;
  moment?: "start" | "end";
  vehicle?: VehicleInfo;
  dtcs?: DtcReport;
  freeze?: FreezeFrame;
  readiness?: Readiness;
  mode06?: TestResult[];
  link_stats?: {
    ok_cycles: number;
    retries: number;
    timeouts: number;
    recoveries: number;
    rate_hz: number;
    ecu_p50_ms: Record<string, number>;
  };
}

/** Summary of a recording for the diagnostic report (crates/obd-core/src/report.rs). */
interface ReportRange {
  min: number;
  max: number;
}

export interface RecordingReport {
  app_version: string;
  started_at_unix_ms: number;
  adapter: string;
  protocol: string;
  vehicle: VehicleIdentity;
  duration_s: number;
  frames: number;
  marks: number[];
  events: RecordedEvent[];
  diagnostics: DiagnosticSnapshot[];
  stats: {
    key: string; unit: string; min: number; avg: number; max: number; count: number;
    missing_count?: number; first_frame_ms?: number | null; last_frame_ms?: number | null;
    max_gap_ms?: number | null; observed_hz?: number | null;
    p05?: number; p95?: number; std_dev?: number; median?: number;
    time_avg?: number | null; covered_s?: number; sources?: number[]; unknown_sources?: number;
    phases?: { running?: ReportRange; stopped_or_starting?: ReportRange; unknown?: ReportRange };
    /** Only on calc_economy: the same figures in L/100 km, per reading (reports from 0.9.0-beta on; missing before). */
    reciprocal?: Omit<RecordingReport["stats"][number], "reciprocal">;
  }[];
  coverage?: { from_s: number; to_s: number; keys: string[]; precise_frames: number; frames: number }[];
  findings: (Finding & { first_s: number; last_s: number; seconds: number; episodes?: number })[];
  mixture_evaluated?: boolean;
  charts: { key: string; unit: string; t: number[]; v: number[] }[];
}

export const isTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** Size of the bundled databases (Documentation screen). */
export interface DataInfo {
  dtc: { codes: number; translatedPt: number; brands: [string, number][] };
  wmis: number;
}

export const api = {
  keepAwake: (on: boolean) => invoke<void>("keep_awake", { on }),
  appInfo: () => invoke<{ version: string; portableData: string | null }>("app_info"),
  listPorts: () => invoke<PortInfo[]>("list_ports"),
  scanBle: (seconds?: number) => invoke<BleDevice[]>("scan_ble", { seconds }),
  pidCatalog: () => invoke<PidMeta[]>("pid_catalog"),
  makerModels: () => invoke<MakerModel[]>("maker_models"),
  makerParams: (model: string, year: number | null, lang: string) =>
    invoke<MakerParam[]>("maker_params", { model, year, lang }).then((ps) =>
      ps.map((p) => ({ ...p, name: gb(lang)(p.name), description: p.description && gb(lang)(p.description) })),
    ),
  dataInfo: () => invoke<DataInfo>("data_info"),
  describeDtc: (code: string, lang: string) => invoke<DtcInfo>("describe_dtc", { code, lang }).then(gbDtc(gb(lang))),
  connect: (target: ConnectionTarget, config: ElmConfig, demoQuirky: boolean, autoReconnect: boolean, connectionId: number) =>
    invoke<ConnectResult>("connect", { request: { target, config, demoQuirky, autoReconnect, connectionId } }),
  retryVehicle: () => invoke<AdapterInfo>("retry_vehicle", currentLink()),
  disconnect: () => invoke<void>("disconnect"),
  /** An omitted mode keeps the current test running. Leaving a test requires "normal". */
  setLive: (keys: string[], polling: boolean, mode: "normal" | "guided" | "performance" | "precise" | undefined, connectionId: number, linkRevision = state.linkRevision) =>
    invoke<void>("set_live", { keys, polling, mode, connectionId, linkRevision }),
  performanceEvent: (
    connectionId: number,
    recordingId: string,
    test: import("./perf").PerfTestId,
    precise: boolean,
    performance: PerformanceEvent,
    linkRevision: number,
  ) =>
    invoke<boolean>("performance_event", { connectionId, linkRevision, recordingId, test, precise, performance }),
  readDtcs: (lang: string) =>
    invoke<DtcReport>("read_dtcs", { ...currentLink(), lang }).then((r) => {
      const fix = gbDtc(gb(lang));
      return { ...r, stored: r.stored.map(fix), pending: r.pending.map(fix), permanent: r.permanent.map(fix) };
    }),
  clearDtcs: (connectionId: number, linkRevision: number) => invoke<void>("clear_dtcs", { connectionId, linkRevision }),
  readFreezeFrame: (lang: string) =>
    invoke<FreezeFrame>("read_freeze_frame", { ...currentLink(), lang }).then((f) => ({ ...f, dtc: f.dtc && gbDtc(gb(lang))(f.dtc) })),
  readReadiness: () => invoke<Readiness>("read_readiness", currentLink()),
  readFreezeParameters: (lang: string, connectionId: number, linkRevision: number) =>
    invoke<FreezeFrame>("read_freeze_parameters", { lang, connectionId, linkRevision }),
  readMode06: (connectionId: number, linkRevision: number) => invoke<TestResult[]>("read_mode06", { connectionId, linkRevision }),
  readVehicleParameters: (connectionId: number, linkRevision: number) => invoke<[number, string][]>("read_vehicle_parameters", { connectionId, linkRevision }),
  checkMakerParameters: (connectionId: number, keys: string[], linkRevision: number) =>
    invoke<string[]>("check_maker_parameters", { connectionId, keys, linkRevision }),
  /** Reads these parameters once; those the car lacks are left out. */
  readPids: (keys: string[]) => invoke<Record<string, number>>("read_pids", { ...currentLink(), keys }),
  testAdapter: () => invoke<AdapterReport>("test_adapter", currentLink()),
  setLinkOptimization: (connectionId: number, linkRevision: number, wanted: LinkOptimization) =>
    invoke<OptimizationUpdate>("set_link_optimization", { connectionId, linkRevision, wanted }),
  testLinkSpeed: (connectionId: number, linkRevision: number, mode: LinkTestMode) =>
    invoke<LinkTestReport>("test_link_speed", { connectionId, linkRevision, mode }),
  cancelLinkTest: () => invoke<void>("cancel_link_test"),
  scanEcus: () => invoke<EcuInfo[]>("scan_ecus", currentLink()),
  readVehicleInfo: () => invoke<VehicleInfo>("read_vehicle_info", currentLink()),
  sendRaw: (command: string, timeoutMs?: number) => invoke<string>("send_raw", { ...currentLink(), command, timeoutMs }),
  /** Sets the adapter up again if the AT terminal changed it; true when it did. */
  restoreAdapter: () => invoke<boolean>("restore_adapter", currentLink()),
  startRecording: (
    connectionId: number,
    vehicle: HistoryVehicle,
    fuelSnapshot: NonNullable<Session["fuel_snapshot"]>,
    lang?: string,
  ) => invoke<RecordingStatus>("start_recording", { connectionId, vehicle, fuelSnapshot, lang }),
  stopRecording: (recordingId: string | null) => invoke<RecordingStatus>("stop_recording", { recordingId }),
  setRecordingSuspended: (connectionId: number, linkRevision: number, suspended: boolean) =>
    invoke<void>("set_recording_suspended", { connectionId, linkRevision, suspended }),
  addMark: (connectionId: number, linkRevision: number, recordingId: string) =>
    invoke<RecordingStatus>("add_mark", { connectionId, linkRevision, recordingId }),
  recordAlertEvent: (key: string, connectionId: number, linkRevision: number, recordingId: string) =>
    invoke<boolean>("record_alert_event", { key, connectionId, linkRevision, recordingId }),
  addRecordingDiagnostics: (id: string, snapshot: DiagnosticSnapshot, linkRevision: number) =>
    invoke<boolean>("add_recording_diagnostics", { id, snapshot, linkRevision }),
  /** Report of the recording saved at `path`, or of the last recording. */
  recordingReport: (path?: string, recordingId?: string) =>
    invoke<RecordingReport>("recording_report", { path: path ?? null, recordingId: recordingId ?? null }),
  recordingStatus: () => invoke<RecordingStatus>("get_recording_status"),
  getPrivacy: () => invoke<PrivacyStatus>("get_privacy"),
  setPrivacy: (privacy: "private" | "full") => invoke<PrivacyStatus>("set_privacy", { privacy }),
  recordingFileIdentity: (path: string) => invoke<{ adapter: string; vin: string | null }>("recording_file_identity", { path }),
  exportLastExcerpt: (
    recordingId: string,
    format: "csv" | "csv_br" | "json" | "md",
    path: string,
    startMs: number,
    endMs: number,
    preserveClock = true,
  ) => invoke<void>("export_last_excerpt", { recordingId, format, path, startMs, endMs, preserveClock }),
  historyList: (strict = false) => invoke<HistoryEntry[]>("history_list", { strict }),
  historyOverview: () => invoke<{ items: HistoryEntry[]; quota: { totalBytes: number; pinnedBytes: number; quotaBytes: number; sessionCount: number; pinnedCount: number } }>("history_overview"),
  historyRevealPath: (id: string) => invoke<string>("history_reveal_path", { id }),
  historyDelete: (id: string) => invoke<void>("history_delete", { id }),
  historySave: (id: string) => invoke<HistoryEntry>("history_save", { id }),
  historyUnsave: (id: string) => invoke<HistoryEntry>("history_unsave", { id }),
  historyAddAnnotation: (id: string, annotation: RecordingAnnotation) =>
    invoke<RecordingAnnotation[]>("history_add_annotation", { id, annotation }),
  historyRetryProcessing: (id: string) => invoke<void>("history_retry_processing", { id }),
  historyReadAnalysis: (id: string, portuguese: boolean) =>
    invoke<string>("history_read_analysis", { id, portuguese }),
  historyExportAnalysis: (id: string, path: string, portuguese: boolean) =>
    invoke<void>("history_export_analysis", { id, path, portuguese }),
  finishRecordingDiagnostics: (recordingId: string) =>
    invoke<void>("finish_recording_diagnostics", { recordingId }),
  requestClose: () => invoke<void>("request_close"),
  resolveClose: (action: "exit" | "retry" | "keepOpen" | "discard") => invoke<void>("resolve_close", { action }),
  historyLoadRecording: (id: string) => receiveSession(invoke<SessionLoad>("history_load_recording", { id })),
  historyReadReport: (id: string) => invoke<RecordingReport>("history_read_report", { id }),
  historyExport: (id: string, format: "csv" | "csv_br" | "json" | "md", path: string) =>
    invoke<void>("history_export", { id, format, path }),
  historyExportExcerpt: (
    id: string,
    format: "csv" | "csv_br" | "json" | "md",
    path: string,
    startMs: number,
    endMs: number,
    preserveClock = true,
  ) => invoke<void>("history_export_excerpt", { id, format, path, startMs, endMs, preserveClock }),
  historyRenameProfile: (vehicle: HistoryVehicle) => invoke<void>("history_rename_profile", { vehicle }),
  historyRemoveProfileData: (vehicle: HistoryVehicle) => invoke<void>("history_remove_profile_data", { vehicle }),
  pickRecording: () => invoke<string | null>("pick_recording"),
  pickExport: (name: string) => invoke<string | null>("pick_export", { name }),
  loadSession: (path: string) => receiveSession(invoke<SessionLoad>("load_session", { path })),
  exampleRecording: (lang: string) => receiveSession(invoke<SessionLoad>("example_recording", { lang })),
  exampleReport: (lang: string) => invoke<RecordingReport>("example_report", { lang }),
  interpretFrames: (frames: Session["frames"]) => invoke<Finding[]>("interpret_frames", { frames }),
  saveFile: (path: string, data: number[], policy: ExportPolicy) => invoke<void>("save_file", { path, data, policy }),
  saveText: (path: string, text: string, policy: ExportPolicy) => invoke<void>("save_text", { path, text, policy }),
  /** Saves a report page as a PDF file, with the same layout as on screen. */
  saveReportPdf: (path: string, html: string, letter: boolean, policy: ExportPolicy) =>
    invoke<void>("save_report_pdf", { path, html, letter, policy }),
  debugStatus: () => invoke<DebugStatus>("debug_status"),
  debugSet: (enabled: boolean, vehicle?: HistoryVehicle) => invoke<DebugStatus>("debug_set", { enabled, vehicle }),
  debugHistoryVehicle: (vehicle: HistoryVehicle, connectionId: number, linkRevision: number) =>
    invoke<void>("debug_history_vehicle", { vehicle, connectionId, linkRevision }),
  debugExport: (ids: string[], path: string, portuguese = true) =>
    invoke<number>("debug_export", { ids, path, portuguese }),
  /** One session, or (no id) every one but the session being written. */
  debugDelete: (id?: string) => invoke<DebugStatus>("debug_delete", { id: id ?? null }),
};

export const events = {
  linkOptimization: (f: (e: OptimizationUpdate) => void): Promise<UnlistenFn> =>
    listen<OptimizationUpdate>("link-optimization", (e) => f(e.payload)),
  liveFrame: (f: (e: LiveFrame) => void): Promise<UnlistenFn> => listen<LiveFrame>("live-frame", (e) => f(e.payload)),
  findings: (f: (e: { connectionId: number; list: Finding[] }) => void): Promise<UnlistenFn> =>
    listen<{ connectionId: number; list: Finding[] }>("findings", (e) => f(e.payload)),
  log: (f: (e: LogEvent) => void): Promise<UnlistenFn> => listen<LogEvent>("elm-log", (e) => f(e.payload)),
  linkStatus: (f: (e: LinkStatus) => void): Promise<UnlistenFn> => listen<LinkStatus>("link-status", (e) => f(e.payload)),
  connectStage: (f: (e: { connectionId: number; stage: "vehicle" }) => void): Promise<UnlistenFn> =>
    listen<{ connectionId: number; stage: "vehicle" }>("connect-stage", (e) => f(e.payload)),
  connectionLost: (f: (e: { connectionId: number; error: CmdError }) => void): Promise<UnlistenFn> =>
    listen<{ connectionId: number; error: CmdError }>("connection-lost", (e) => f(e.payload)),
  recordingStatus: (f: (e: RecordingStatus) => void): Promise<UnlistenFn> =>
    listen<RecordingStatus>("recording-status", (e) => f(e.payload)),
  sessionProcessing: (f: (e: { ready: boolean; failed: boolean }) => void): Promise<UnlistenFn> =>
    listen<{ ready: boolean; failed: boolean }>("session-processing", (e) => f(e.payload)),
  history: (f: () => void): Promise<UnlistenFn> => listen<unknown>("history", () => f()),
  closeProgress: (f: (e: { step: number; total: number; canSkip: boolean; error: CmdError | null }) => void): Promise<UnlistenFn> =>
    listen<{ step: number; total: number; canSkip: boolean; error: CmdError | null }>("close-progress", (e) => f(e.payload)),
};
