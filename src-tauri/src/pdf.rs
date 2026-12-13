//! Saves a report straight to a PDF file, with the same layout as the report
//! shown on screen (the reports are standalone HTML pages).
//!
//! On Windows the page is drawn by the WebView2 engine that already ships with
//! the app and written by its own "print to PDF" call, so there is no extra
//! library and no print window. The report is loaded from a short-lived local
//! file in a hidden window that has no access to the app (no permissions, no
//! scripts, no network). Nothing is kept: the file and the window are removed
//! when the PDF is done, or when it fails, and what a crash left behind is
//! removed when the program starts again.

use tauri::{AppHandle, State};

use crate::{AppState, CmdError, CmdResult, blocking, files};

/// Paper sizes in inches (what WebView2 expects).
const A4: (f64, f64) = (8.27, 11.69);
const LETTER: (f64, f64) = (8.5, 11.0);
/// Page margin (about 10 mm), like the default of the print window.
#[cfg_attr(not(windows), allow(dead_code))]
const MARGIN: f64 = 0.4;
/// Longest wait for the page to load and print.
#[cfg(windows)]
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The reports are small, but refuse anything absurd before touching the disk.
const MAX_HTML: usize = 32 * 1024 * 1024;

/// Strict Content Security Policy injected into temporary report HTML files
/// before WebView2 opens them: zero scripts, zero network/sub-resource fetches,
/// inline styles and data-URI images only.
const PDF_CSP_META: &str = r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:;">"#;

/// RAII guard that removes a short-lived file on drop unless disarmed.
#[cfg_attr(not(windows), allow(dead_code))]
struct TempFileGuard(Option<std::path::PathBuf>);

#[cfg_attr(not(windows), allow(dead_code))]
impl TempFileGuard {
    fn new(path: std::path::PathBuf) -> Self {
        Self(Some(path))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Injects [`PDF_CSP_META`] inside `<head>` (case-insensitive) when present,
/// or prepends it at the top of the document otherwise.
#[cfg_attr(not(windows), allow(dead_code))]
fn inject_csp(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut search = 0;
    while let Some(rel) = lower[search..].find("<head") {
        let pos = search + rel;
        let after = pos + "<head".len();
        let next = html.as_bytes().get(after).copied();
        if matches!(next, Some(b'>' | b' ' | b'\t' | b'\r' | b'\n'))
            && let Some(gt_rel) = html[after..].find('>')
        {
            let insert_at = after + gt_rel + 1;
            let mut out = String::with_capacity(html.len() + PDF_CSP_META.len());
            out.push_str(&html[..insert_at]);
            out.push_str(PDF_CSP_META);
            out.push_str(&html[insert_at..]);
            return out;
        }
        search = after;
    }
    let mut out = String::with_capacity(html.len() + PDF_CSP_META.len());
    out.push_str(PDF_CSP_META);
    out.push_str(html);
    out
}

#[tauri::command]
pub async fn save_report_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    html: String,
    letter: bool,
) -> CmdResult<()> {
    crate::check_not_demo_export(&state)?;
    if html.len() > MAX_HTML {
        return Err(CmdError::other("file", "report too large"));
    }
    let path = files::write_grant(&state, &path, &["pdf"])?;
    let (width, height) = if letter { LETTER } else { A4 };
    let pdf = render(&app, html, width, height).await?;
    blocking(move || {
        if pdf.metadata().map_or(true, |m| m.len() < 8) {
            let _ = std::fs::remove_file(&pdf);
            return Err(CmdError::other("file", "empty PDF"));
        }
        let copied = files::copy_atomic(&pdf, &path);
        let _ = std::fs::remove_file(&pdf);
        copied.map_err(|e| CmdError::other("file", e))?;
        crate::debug::saved("pdf", &path);
        Ok(())
    })
    .await
}

fn work_dir_for(portable_dir: Option<&std::path::Path>) -> std::path::PathBuf {
    match portable_dir {
        Some(dir) => dir.join("tmp-pdf"),
        None => std::env::temp_dir().join("obd2-scanner-pdf"),
    }
}

/// Where the intermediate files live; wiped on every use and at start.
/// In portable mode, stays inside the portable data folder so no VIN traces
/// are left in the host PC's `%TEMP%`.
fn work_dir() -> std::path::PathBuf {
    work_dir_for(crate::portable::data_dir().as_deref())
}

/// Removes what a crash left in the work folder (the report page holds the
/// chassis number). Called once when the program starts, before any PDF.
pub fn clean_leftovers() {
    let dir = work_dir();
    let _ = std::fs::remove_dir_all(&dir);
    let temp = work_dir_for(None);
    if temp != dir {
        let _ = std::fs::remove_dir_all(temp);
    }
}

/// Prints `html` to a temporary PDF and returns its path.
#[cfg(not(windows))]
async fn render(
    _app: &AppHandle,
    _html: String,
    _width: f64,
    _height: f64,
) -> CmdResult<std::path::PathBuf> {
    Err(CmdError::other(
        "pdf_unsupported",
        "saving a PDF directly needs Windows",
    ))
}

#[cfg(windows)]
async fn render(
    app: &AppHandle,
    html: String,
    width: f64,
    height: f64,
) -> CmdResult<std::path::PathBuf> {
    use std::sync::mpsc;
    use tauri::webview::PageLoadEvent;
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let dir = work_dir();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let page = dir.join(format!("{id}.html"));
    let pdf = dir.join(format!("{id}.pdf"));
    let html = inject_csp(&html);
    let mut page_guard = TempFileGuard::new(page.clone());
    let mut pdf_guard = TempFileGuard::new(pdf.clone());
    {
        let (dir, page) = (dir.clone(), page.clone());
        blocking(move || {
            // Each PDF has its own file names, so two PDFs in a row do not
            // touch each other; crash leftovers go at start (`clean_leftovers`).
            std::fs::create_dir_all(&dir).map_err(|e| CmdError::other("file", e))?;
            std::fs::write(&page, html).map_err(|e| CmdError::other("file", e))
        })
        .await?;
    }
    let url = tauri::Url::from_file_path(&page)
        .map_err(|_| CmdError::other("file", "invalid temporary report path"))?;
    let blank = tauri::Url::parse("about:blank")
        .map_err(|e| CmdError::other("pdf", e))?;

    let (loaded_tx, loaded_rx) = mpsc::channel::<()>();
    let label = format!("pdf-{id}");
    let allowed_nav = url.clone();
    let allowed_load = url.clone();
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(blank))
        .title("OBD2 Scanner PDF")
        .visible(false)
        .focused(false)
        .skip_taskbar(true)
        .inner_size(794.0, 1123.0)
        // Only about:blank (before scripts are disabled) and the report itself may load.
        .on_navigation(move |u| {
            u.as_str().eq_ignore_ascii_case("about:blank") || u == &allowed_nav
        })
        .on_page_load(move |_, payload| {
            if payload.event() == PageLoadEvent::Finished && payload.url() == &allowed_load {
                let _ = loaded_tx.send(());
            }
        })
        .build()
        .map_err(|e| CmdError::other("pdf", e))?;

    let result = print_window(&window, &url, &pdf, width, height, loaded_rx).await;
    let _ = window.destroy();

    let page_to_remove = page.clone();
    let remove_pdf = result.is_err();
    let pdf_to_remove = pdf.clone();
    let _ = blocking(move || {
        let _ = std::fs::remove_file(&page_to_remove);
        if remove_pdf {
            let _ = std::fs::remove_file(&pdf_to_remove);
        }
        Ok(())
    })
    .await;
    page_guard.disarm();
    if result.is_ok() {
        pdf_guard.disarm();
        Ok(pdf)
    } else {
        pdf_guard.disarm();
        Err(result.unwrap_err())
    }
}

#[cfg(windows)]
async fn print_window(
    window: &tauri::WebviewWindow,
    url: &tauri::Url,
    pdf: &std::path::Path,
    width: f64,
    height: f64,
    loaded: std::sync::mpsc::Receiver<()>,
) -> CmdResult<()> {
    use std::sync::mpsc;

    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_7, ICoreWebView2Environment6,
    };
    use webview2_com::PrintToPdfCompletedHandler;
    use windows_core::{Interface, PCWSTR};

    // 1. Disable scripts before navigating from about:blank to the report file.
    let (nav_tx, nav_rx) = mpsc::channel::<Result<(), String>>();
    let nav_url: Vec<u16> = url
        .as_str()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    window
        .with_webview(move |webview| {
            let start = || -> windows_core::Result<()> {
                unsafe {
                    let core = webview.controller().CoreWebView2()?;
                    core.Settings()?.SetIsScriptEnabled(false)?;
                    core.Navigate(PCWSTR(nav_url.as_ptr()))
                }
            };
            let _ = nav_tx.send(start().map_err(|e| e.to_string()));
        })
        .map_err(|e| CmdError::other("pdf", e))?;
    blocking(move || {
        nav_rx
            .recv_timeout(TIMEOUT)
            .map_err(|_| CmdError::other("pdf", "timed out preparing the report page"))?
            .map_err(|e| CmdError::other("pdf", e))
    })
    .await?;

    // 2. Wait until the report page itself has finished drawing.
    blocking(move || {
        loaded
            .recv_timeout(TIMEOUT)
            .map_err(|_| CmdError::other("pdf", "the report page did not load"))
    })
    .await?;

    // 3. Ask WebView2 to print to the file; it answers on the UI thread.
    let (done_tx, done_rx) = mpsc::channel::<Result<(), String>>();
    let target: Vec<u16> = pdf
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let started = done_tx.clone();
    window
        .with_webview(move |webview| {
            let start = || -> windows_core::Result<()> {
                unsafe {
                    let core = webview.controller().CoreWebView2()?;
                    // The report has no scripts: keep it that way.
                    core.Settings()?.SetIsScriptEnabled(false)?;
                    let settings = webview
                        .environment()
                        .cast::<ICoreWebView2Environment6>()?
                        .CreatePrintSettings()?;
                    settings.SetPageWidth(width)?;
                    settings.SetPageHeight(height)?;
                    settings.SetMarginTop(MARGIN)?;
                    settings.SetMarginBottom(MARGIN)?;
                    settings.SetMarginLeft(MARGIN)?;
                    settings.SetMarginRight(MARGIN)?;
                    settings.SetShouldPrintBackgrounds(true)?;
                    settings.SetShouldPrintHeaderAndFooter(false)?;
                    let sender = done_tx.clone();
                    let handler =
                        PrintToPdfCompletedHandler::create(Box::new(move |error, success| {
                            let _ = sender.send(match error {
                                Ok(()) if success => Ok(()),
                                Ok(()) => Err("WebView2 could not create the PDF".into()),
                                Err(e) => Err(e.to_string()),
                            });
                            Ok(())
                        }));
                    core.cast::<ICoreWebView2_7>()?.PrintToPdf(
                        PCWSTR(target.as_ptr()),
                        &settings,
                        &handler,
                    )
                }
            };
            if let Err(e) = start() {
                let _ = started.send(Err(e.to_string()));
            }
        })
        .map_err(|e| CmdError::other("pdf", e))?;

    // 4. Wait for the answer.
    blocking(move || {
        done_rx
            .recv_timeout(TIMEOUT)
            .map_err(|_| CmdError::other("pdf", "timed out creating the PDF"))?
            .map_err(|e| CmdError::other("pdf", e))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_sizes_are_portrait_and_margins_fit() {
        for (w, h) in [A4, LETTER] {
            assert!(h > w);
            assert!(MARGIN * 2.0 < w);
        }
    }

    #[test]
    fn leftovers_of_a_crash_are_removed_at_start() {
        let dir = work_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("left.html"), "<p>9BWZZZ377VT004251</p>").unwrap();
        clean_leftovers();
        assert!(!dir.exists());
        // Nothing to remove is not an error.
        clean_leftovers();
    }

    #[test]
    fn inject_csp_places_policy_inside_head_or_at_top() {
        let with_head = inject_csp("<!doctype html><html><head><title>R</title></head><body></body></html>");
        assert!(with_head.contains(&format!("<head>{PDF_CSP_META}<title>")));

        let upper_attr = inject_csp("<html><HEAD lang=\"pt\"><style></style></HEAD></html>");
        assert!(upper_attr.contains(&format!("<HEAD lang=\"pt\">{PDF_CSP_META}<style>")));

        // Tag like <header> must not be confused with <head>.
        let header_only = inject_csp("<header><h1>Report</h1></header>");
        assert!(header_only.starts_with(PDF_CSP_META));
        assert!(header_only.ends_with("<header><h1>Report</h1></header>"));
    }

    #[test]
    fn temp_file_guard_removes_file_on_drop_unless_disarmed() {
        let dir = std::env::temp_dir().join(format!("obd2-pdf-guard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let removed = dir.join("removed.html");
        std::fs::write(&removed, "secret vin").unwrap();
        {
            let _guard = TempFileGuard::new(removed.clone());
        }
        assert!(!removed.exists());

        let kept = dir.join("kept.pdf");
        std::fs::write(&kept, "%PDF-1.4").unwrap();
        {
            let mut guard = TempFileGuard::new(kept.clone());
            guard.disarm();
        }
        assert!(kept.exists());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn work_dir_uses_portable_folder_when_portable_mode_active() {
        let portable = std::path::PathBuf::from(r"C:\USB\OBD2-Scanner-dados");
        assert_eq!(work_dir_for(Some(&portable)), portable.join("tmp-pdf"));
        assert_eq!(
            work_dir_for(None),
            std::env::temp_dir().join("obd2-scanner-pdf")
        );
    }

    #[test]
    fn demo_mode_blocks_pdf_export_before_file_grants() {
        let state = AppState::default();
        assert!(crate::check_not_demo_export(&state).is_ok());
        *state.adapter.lock().unwrap() = Some(obd_core::elm327::AdapterInfo {
            transport: "Demo".into(),
            ..Default::default()
        });
        assert_eq!(
            crate::check_not_demo_export(&state).unwrap_err().code,
            "demo_artifact"
        );
    }
}
