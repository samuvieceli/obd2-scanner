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

use tauri::{AppHandle, Manager, State};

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

/// RAII guard that destroys the hidden PDF window on drop (including async
/// cancellation) so no invisible WebView2 remains behind.
#[cfg(windows)]
struct WindowGuard(Option<tauri::WebviewWindow>);

#[cfg(windows)]
impl WindowGuard {
    fn new(window: tauri::WebviewWindow) -> Self {
        Self(Some(window))
    }

    fn window(&self) -> &tauri::WebviewWindow {
        self.0.as_ref().expect("PDF window still open")
    }

    fn close(&mut self) {
        if let Some(window) = self.0.take() {
            let _ = window.destroy();
        }
    }
}

#[cfg(windows)]
impl Drop for WindowGuard {
    fn drop(&mut self) {
        self.close();
    }
}

/// Finds the byte offset immediately after the first real `<head...>` opening
/// tag, skipping HTML comments (`<!-- ... -->`) and quoted attribute values so
/// `<head>` inside a comment or `>` inside an attribute cannot mislead CSP
/// injection.
#[cfg_attr(not(windows), allow(dead_code))]
fn find_head_insert_pos(html: &str) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut doctype = false;
    let mut root = false;
    loop {
        while bytes.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        let rest = &html[i..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            if comment.starts_with('>') || comment.starts_with("->") {
                return None;
            }
            let end = comment.find("-->")?;
            if comment[..end].contains("--!") {
                return None;
            }
            i += 4 + end + 3;
            continue;
        }
        if !doctype
            && !root
            && bytes
                .get(i..i + 15)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"<!doctype html>"))
        {
            doctype = true;
            i += 15;
            continue;
        }
        let expected = if root { b"<head" } else { b"<html" };
        if !bytes.get(i..i + 5)?.eq_ignore_ascii_case(expected)
            || !(bytes.get(i + 5)?.is_ascii_whitespace() || bytes[i + 5] == b'>')
        {
            return None;
        }
        i = tag_end(bytes, i + 5)?;
        if root {
            return Some(i);
        }
        root = true;
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut quote = None;
    for (offset, &b) in bytes[start..].iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == 39 => quote = Some(b),
            None if b == b'>' => return Some(start + offset + 1),
            None => {}
        }
    }
    None
}

/// Injects [`PDF_CSP_META`] inside the first real `<head>` (case-insensitive,
/// ignoring HTML comments and quoted `>` in attributes) when present, or
/// prepends it at the top of the document otherwise.
#[cfg_attr(not(windows), allow(dead_code))]
fn inject_csp(html: &str) -> String {
    let mut out = String::with_capacity(html.len() + PDF_CSP_META.len());
    if let Some(insert_at) = find_head_insert_pos(html) {
        out.push_str(&html[..insert_at]);
        out.push_str(PDF_CSP_META);
        out.push_str(&html[insert_at..]);
    } else {
        out.push_str(PDF_CSP_META);
        out.push_str(html);
    }
    out
}

/// Restricts the hidden PDF WebView2 to `about:blank` (before scripts are
/// disabled) and the exact temporary report URL.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_allowed_pdf_navigation(url: &tauri::Url, allowed: &tauri::Url) -> bool {
    url.as_str().eq_ignore_ascii_case("about:blank") || url == allowed
}

#[tauri::command]
pub async fn save_report_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    html: String,
    letter: bool,
    policy: files::ExportPolicy,
) -> CmdResult<()> {
    crate::check_not_demo_export(&state)?;
    if html.len() > MAX_HTML {
        return Err(CmdError::other("file", "report too large"));
    }
    let path = files::write_grant(&state, &path, &["pdf"])?;
    policy
        .validate(&state)
        .map_err(|e| CmdError::other("file", e))?;
    let (width, height) = if letter { LETTER } else { A4 };
    let (pdf, guard) = render(&app, html, width, height).await?;
    blocking(move || {
        let _pdf_guard = guard;
        if pdf.metadata().map_or(true, |m| m.len() < 8) {
            return Err(CmdError::other("file", "empty PDF"));
        }
        policy
            .write(&app.state::<AppState>(), &path, |out| {
                std::io::copy(&mut std::fs::File::open(&pdf)?, out).map(|_| ())
            })
            .map_err(|e| CmdError::other("file", e))?;
        crate::debug::saved("pdf", &path);
        Ok(())
    })
    .await
}

fn work_dir_for(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("tmp-pdf")
}

/// WebView2 user data directory for the secondary hidden PDF window.
/// In portable mode, mirrors the main window (`lib.rs`) so WebView2 stays
/// inside the portable folder instead of writing to `%LOCALAPPDATA%`.
#[cfg_attr(not(windows), allow(dead_code))]
fn webview_data_dir_for(portable_dir: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    portable_dir.map(std::path::Path::to_path_buf)
}

/// Remove crash leftovers in the current installation and the legacy temporary folder.
pub fn clean_leftovers(data_dir: Option<&std::path::Path>, temp: &std::path::Path) {
    if let Some(dir) = data_dir {
        let _ = std::fs::remove_dir_all(work_dir_for(dir));
    }
    let _ = std::fs::remove_dir_all(temp.join("obd2-scanner-pdf"));
}

/// Prints `html` to a temporary PDF and returns its path.
#[cfg(not(windows))]
async fn render(
    _app: &AppHandle,
    _html: String,
    _width: f64,
    _height: f64,
) -> CmdResult<(std::path::PathBuf, TempFileGuard)> {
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
) -> CmdResult<(std::path::PathBuf, TempFileGuard)> {
    use std::sync::mpsc;
    use tauri::webview::PageLoadEvent;
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    let portable = app.state::<crate::PortableData>();
    let portable_dir = &portable.0;
    let dir = app
        .state::<AppState>()
        .data_dir
        .lock()
        .map_err(|_| CmdError::other("file", "data directory unavailable"))?
        .as_deref()
        .map(work_dir_for)
        .ok_or_else(|| CmdError::other("file", "data directory unavailable"))?;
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
    let blank = tauri::Url::parse("about:blank").map_err(|e| CmdError::other("pdf", e))?;

    let (loaded_tx, loaded_rx) = mpsc::channel::<()>();
    let label = format!("pdf-{id}");
    let allowed_nav = url.clone();
    let allowed_load = url.clone();
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(blank))
        .title("OBD2 Scanner PDF")
        .visible(false)
        .focused(false)
        .skip_taskbar(true)
        .inner_size(794.0, 1123.0)
        // Only about:blank (before scripts are disabled) and the report itself may load.
        .on_navigation(move |u| is_allowed_pdf_navigation(u, &allowed_nav))
        .on_page_load(move |_, payload| {
            if payload.event() == PageLoadEvent::Finished && payload.url() == &allowed_load {
                let _ = loaded_tx.send(());
            }
        });
    if let Some(data_dir) = webview_data_dir_for(portable_dir.as_deref()) {
        builder = builder.data_directory(data_dir);
    }
    let mut window = WindowGuard::new(builder.build().map_err(|e| CmdError::other("pdf", e))?);

    let result = print_window(window.window(), &url, &pdf, width, height, loaded_rx).await;
    window.close();

    let page_to_remove = page.clone();
    let remove_pdf = result.is_err();
    let pdf_to_remove = pdf.clone();
    let cleaned = blocking(move || {
        let _ = std::fs::remove_file(&page_to_remove);
        if remove_pdf {
            let _ = std::fs::remove_file(&pdf_to_remove);
        }
        Ok(())
    })
    .await;
    if cleaned.is_ok() {
        page_guard.disarm();
    }
    if result.is_err() && cleaned.is_ok() {
        pdf_guard.disarm();
    }
    result.map(|()| (pdf, pdf_guard))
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
                    let settings = core.Settings()?;
                    settings.SetIsScriptEnabled(false)?;
                    settings.SetAreHostObjectsAllowed(false)?;
                    settings.SetIsWebMessageEnabled(false)?;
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
        let base = std::env::temp_dir().join(format!("obd2-pdf-{}", uuid::Uuid::new_v4()));
        let local = base.join("local");
        let dir = work_dir_for(&local);
        assert_eq!(dir, local.join("tmp-pdf"));
        let legacy = base.join("obd2-scanner-pdf");
        for path in [&dir, &legacy] {
            std::fs::create_dir_all(path).unwrap();
            std::fs::write(path.join("left.html"), "sample").unwrap();
        }
        clean_leftovers(Some(&local), &base);
        assert!(!dir.exists() && !legacy.exists());
        clean_leftovers(Some(&local), &base);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn ignores_head_in_text_and_attributes() {
        for tag in [
            "TITLE", "style", "script", "textarea", "xmp", "noembed", "noscript", "iframe",
        ] {
            let fake = format!("<{tag} data-x='>'>é</{tag}x><head>");
            assert!(inject_csp(&fake).starts_with(PDF_CSP_META));
            let real = format!(
                "{fake}</{} ><div x='<head>'><Head>",
                tag.to_ascii_lowercase()
            );
            assert!(inject_csp(&real).starts_with(PDF_CSP_META));
        }
        for prefix in [
            "<body>",
            "<svg>",
            "<math>",
            "text",
            "<script><!--<script></script>",
            "<!-->",
            "<!--->",
            "<noscript>",
        ] {
            assert!(inject_csp(&format!("<html>{prefix}<head>")).starts_with(PDF_CSP_META));
        }
    }

    #[test]
    fn inject_csp_places_policy_inside_head_or_at_top() {
        let with_head =
            inject_csp("<!doctype html><html><head><title>R</title></head><body></body></html>");
        assert!(with_head.contains(&format!("<head>{PDF_CSP_META}<title>")));

        let upper_attr = inject_csp("<html><HEAD lang=\"pt\"><style></style></HEAD></html>");
        assert!(upper_attr.contains(&format!("<HEAD lang=\"pt\">{PDF_CSP_META}<style>")));

        // Tag like <header> must not be confused with <head>.
        let header_only = inject_csp("<header><h1>Report</h1></header>");
        assert!(header_only.starts_with(PDF_CSP_META));
        assert!(header_only.ends_with("<header><h1>Report</h1></header>"));

        // Commented <head> must be skipped so CSP lands inside the real <head>.
        let commented = inject_csp(
            "<!doctype html><!-- <head><title>fake</title></head> --><html><head><meta charset=\"utf-8\"></head><body></body></html>",
        );
        assert!(
            commented.contains(&format!(
                "<!-- <head><title>fake</title></head> --><html><head>{PDF_CSP_META}<meta charset=\"utf-8\">"
            )),
            "CSP injected inside comment: {commented}"
        );

        // Quoted `>` inside <head> attributes must not split the opening tag.
        let quoted_gt =
            inject_csp("<html><head data-x=\"a>b\" data-y='c>d'><title>T</title></head></html>");
        assert!(
            quoted_gt.contains(&format!(
                "<head data-x=\"a>b\" data-y='c>d'>{PDF_CSP_META}<title>"
            )),
            "CSP split quoted attribute: {quoted_gt}"
        );

        // Unclosed HTML comment containing <head> falls back to prepending CSP safely.
        let unclosed = inject_csp("<!-- <head><title>never closed</head>");
        assert!(unclosed.starts_with(PDF_CSP_META));

        // Actual report HTML shape produced by src/views/report.ts.
        let report_html = concat!(
            "<!doctype html>\n",
            "<html lang=\"pt-BR\"><head><meta charset=\"utf-8\"><title>Relatório</title>\n",
            "<style>body{font-family:sans-serif}</style></head><body><h1>Relatório</h1></body></html>"
        );
        let injected = inject_csp(report_html);
        assert!(injected.contains(&format!("<head>{PDF_CSP_META}<meta charset=\"utf-8\">")));
        assert!(injected.contains("default-src 'none'"));
        assert!(injected.contains("style-src 'unsafe-inline'"));
        assert!(injected.contains("img-src data:"));
    }

    #[test]
    fn portable_mode_routes_webview_data_dir_and_cleans_leftovers() {
        let base = std::env::temp_dir().join(format!("obd2-pdf-port-{}", uuid::Uuid::new_v4()));
        let portable = base.join("OBD2-Scanner-dados");
        let work = work_dir_for(&portable);
        assert_eq!(work, portable.join("tmp-pdf"));
        assert_eq!(
            webview_data_dir_for(Some(&portable)),
            Some(portable.clone())
        );
        assert_eq!(webview_data_dir_for(None), None);

        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("crash.html"), "<p>9BWZZZ377VT004251</p>").unwrap();
        std::fs::write(work.join("crash.pdf"), "%PDF-1.4").unwrap();
        clean_leftovers(Some(&portable), &base);
        assert!(!work.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn pdf_navigation_allows_only_blank_and_report_file() {
        let report =
            tauri::Url::parse("file:///C:/USB/OBD2-Scanner-dados/tmp-pdf/abc.html").unwrap();
        let blank = tauri::Url::parse("about:blank").unwrap();
        let blank_upper = tauri::Url::parse("ABOUT:BLANK").unwrap();
        let other_file = tauri::Url::parse("file:///C:/Users/outro.html").unwrap();
        let https = tauri::Url::parse("https://example.com/").unwrap();
        let data = tauri::Url::parse("data:text/html,<script>alert(1)</script>").unwrap();

        assert!(is_allowed_pdf_navigation(&blank, &report));
        assert!(is_allowed_pdf_navigation(&blank_upper, &report));
        assert!(is_allowed_pdf_navigation(&report, &report));
        assert!(!is_allowed_pdf_navigation(&other_file, &report));
        assert!(!is_allowed_pdf_navigation(&https, &report));
        assert!(!is_allowed_pdf_navigation(&data, &report));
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
