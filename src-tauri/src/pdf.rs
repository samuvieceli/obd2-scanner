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

#[tauri::command]
pub async fn save_report_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    html: String,
    letter: bool,
) -> CmdResult<()> {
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

/// Renders `html` into PDF bytes on Windows (for diagnostic bundle export).
pub(crate) async fn render_html_to_pdf_bytes(
    app: &AppHandle,
    html: String,
    letter: bool,
) -> CmdResult<Vec<u8>> {
    if html.len() > MAX_HTML {
        return Err(CmdError::other("file", "report too large"));
    }
    let (width, height) = if letter { LETTER } else { A4 };
    let pdf = render(app, html, width, height).await?;
    blocking(move || {
        if pdf.metadata().map_or(true, |m| m.len() < 8) {
            let _ = std::fs::remove_file(&pdf);
            return Err(CmdError::other("file", "empty PDF"));
        }
        let bytes = std::fs::read(&pdf).map_err(|e| CmdError::other("file", e));
        let _ = std::fs::remove_file(&pdf);
        bytes
    })
    .await
}

/// Where the intermediate files live; wiped on every use and at start.
fn work_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("obd2-scanner-pdf")
}

/// Removes what a crash left in the work folder (the report page holds the
/// chassis number). Called once when the program starts, before any PDF.
pub fn clean_leftovers() {
    let _ = std::fs::remove_dir_all(work_dir());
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
    {
        let (dir, page) = (dir.clone(), page.clone());
        blocking(move || {
            // Leftovers of a crash must not pile up (they hold report data).
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).map_err(|e| CmdError::other("file", e))?;
            std::fs::write(&page, html).map_err(|e| CmdError::other("file", e))
        })
        .await?;
    }
    let url = tauri::Url::from_file_path(&page)
        .map_err(|_| CmdError::other("file", "invalid temporary report path"))?;

    let (loaded_tx, loaded_rx) = mpsc::channel::<()>();
    let label = format!("pdf-{id}");
    let allowed = url.clone();
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(url))
        .title("OBD2 Scanner PDF")
        .visible(false)
        .focused(false)
        .skip_taskbar(true)
        .inner_size(794.0, 1123.0)
        // Only the report itself may load: no links, redirects or other pages.
        .on_navigation(move |u| u == &allowed)
        .on_page_load(move |_, payload| {
            if payload.event() == PageLoadEvent::Finished {
                let _ = loaded_tx.send(());
            }
        })
        .build()
        .map_err(|e| CmdError::other("pdf", e))?;

    let result = print_window(&window, &pdf, width, height, loaded_rx).await;
    let _ = window.destroy();
    let _ = std::fs::remove_file(&page);
    result.map(|()| pdf.clone()).inspect_err(|_| {
        let _ = std::fs::remove_file(&pdf);
    })
}

#[cfg(windows)]
async fn print_window(
    window: &tauri::WebviewWindow,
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

    // 1. Wait until the page has been drawn.
    blocking(move || {
        loaded
            .recv_timeout(TIMEOUT)
            .map_err(|_| CmdError::other("pdf", "the report page did not load"))
    })
    .await?;

    // 2. Ask WebView2 to print to the file; it answers on the UI thread.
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

    // 3. Wait for the answer.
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
}
