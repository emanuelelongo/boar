use std::{borrow::Cow, cell::Cell, path::PathBuf, rc::Rc, sync::mpsc};

use base64::{engine::general_purpose::STANDARD, Engine};
use eframe::egui;
use wry::{
    dpi::{PhysicalPosition, PhysicalSize},
    http::Response,
    WebView, WebViewBuilder,
};

pub const SUFFIX: &str = "excalidraw.png";
pub const EMPTY_NOTE: &str = "# Untitled drawing\n\n![Drawing canvas]()\n";
pub const MAX_BYTES: usize = 48 * 1024 * 1024;
include!(concat!(env!("OUT_DIR"), "/drawing_assets.rs"));

#[cfg(test)]
#[test]
fn embedded_editor_contains_its_entry_assets() {
    let html = std::str::from_utf8(drawing_asset("index.html").unwrap()).unwrap();
    for (attribute, extension) in [("src", ".js"), ("href", ".css")] {
        let prefix = format!("{attribute}=\"./assets/");
        let (_, path) = html.split_once(&prefix).unwrap();
        let (path, _) = path.split_once('"').unwrap();
        assert!(path.ends_with(extension));
        assert!(!drawing_asset(&format!("assets/{path}")).unwrap().is_empty());
    }
}

#[cfg(test)]
#[test]
fn standalone_canvas_is_an_explicit_single_image() {
    let mut note = crate::model::Note::from_seed("test", EMPTY_NOTE, 0, 0);
    let path = "assets/test/drawing.excalidraw.png";
    assert_eq!(note.standalone_drawing_path(), Some(""));
    note.body = format!("# Diagram\n\n![Drawing canvas]({path})\n");
    assert_eq!(note.standalone_drawing_path(), Some(path));
    note.body.push_str("\nOther text");
    assert_eq!(note.standalone_drawing_path(), None);
    note.body = format!("# Diagram\n\n![Excalidraw drawing]({path})\n");
    assert_eq!(note.standalone_drawing_path(), None);
}

#[cfg(test)]
#[test]
fn drawing_viewport_round_trips_at_supported_zoom() {
    let viewport = DrawingViewport { x: -18.25, y: 120.5, zoom: 2.5 };
    assert!(DrawingViewport::parse(&serde_json::to_string(&viewport).unwrap()) == Some(viewport));
    assert!(DrawingViewport::parse(r#"{"x":0,"y":0,"zoom":0}"#).is_none());
}

pub enum Exit {
    Note,
    NewDrawing,
    Workspace(String),
    App,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DrawingAfter {
    Note,
    NewDrawing,
    App,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DrawingPrompt {
    Reveal(DrawingAfter),
    Confirm(DrawingAfter),
    Saving(DrawingAfter),
}

#[derive(Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
struct DrawingViewport {
    x: f64,
    y: f64,
    zoom: f64,
}

impl DrawingViewport {
    fn parse(value: &str) -> Option<Self> {
        let viewport: Self = serde_json::from_str(value).ok()?;
        (viewport.x.is_finite() && viewport.y.is_finite() && (0.1..=30.0).contains(&viewport.zoom))
            .then_some(viewport)
    }
}

pub struct Drawing {
    pub workspace: String,
    pub note: String,
    pub source: Option<String>,
    pub standalone: bool,
    pub exit: Option<Exit>,
    pub failed: bool,
    pub prompt: Option<DrawingPrompt>,
    pub dirty: bool,
    pub insertion: (usize, chrono::DateTime<chrono::Utc>),
    input: Option<Vec<u8>>,
    view: Option<WebView>,
    messages: mpsc::Receiver<String>,
    sender: mpsc::Sender<String>,
    bounds: Option<(egui::Rect, f32)>,
    viewport: Rc<Cell<Option<DrawingViewport>>>,
    #[cfg(target_os = "macos")]
    pan_cursor: std::rc::Rc<std::cell::Cell<Option<egui::CursorIcon>>>,
}

impl Drawing {
    pub fn new(
        workspace: String,
        note: String,
        source: Option<String>,
        input: Option<Vec<u8>>,
        standalone: bool,
        insertion: (usize, chrono::DateTime<chrono::Utc>),
    ) -> Self {
        let (sender, messages) = mpsc::channel();
        Self {
            workspace,
            note,
            source,
            standalone,
            exit: None,
            failed: false,
            prompt: None,
            dirty: false,
            insertion,
            input,
            view: None,
            messages,
            sender,
            bounds: None,
            viewport: Default::default(),
            #[cfg(target_os = "macos")]
            pan_cursor: Default::default(),
        }
    }

    fn viewport_path(&self) -> Option<PathBuf> {
        (self.standalone && crate::attachments::owner(&format!("assets/{}/viewport.json", self.note)).is_some())
            .then(|| crate::model::workspace_directory(&self.workspace)
                .join("drawing-viewports").join(format!("{}.json", self.note)))
    }

    pub fn show(
        &mut self,
        frame: &eframe::Frame,
        ctx: &egui::Context,
        rect: egui::Rect,
        dark: bool,
    ) -> Result<(), String> {
        let scale = ctx.pixels_per_point();
        let bounds = wry::Rect {
            position: PhysicalPosition::new(
                (rect.left() * scale).round() as i32,
                (rect.top() * scale).round() as i32,
            )
            .into(),
            size: PhysicalSize::new(
                (rect.width() * scale).round().max(1.0) as u32,
                (rect.height() * scale).round().max(1.0) as u32,
            )
            .into(),
        };
        if let Some(view) = &self.view {
            #[cfg(target_os = "macos")]
            if let Some(cursor) = self.pan_cursor.get() {
                ctx.set_cursor_icon(cursor);
            }
            if self.bounds != Some((rect, scale)) {
                view.set_bounds(bounds).map_err(|error| error.to_string())?;
                let inset = Self::window_inset(rect);
                if self.bounds.is_none_or(|(previous, _)| Self::window_inset(previous) != inset) {
                    let _ = view.evaluate_script(&format!(
                        "window.boarWindowInset = {inset}; document.documentElement?.style.setProperty('--boar-window-inset', '{inset}px');"
                    ));
                }
                self.bounds = Some((rect, scale));
            }
            return view.set_visible(true).map_err(|error| error.to_string());
        }
        #[cfg(target_os = "linux")]
        gtk::init().map_err(|error| error.to_string())?;
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if dark { query.append_key_only("dark"); }
        if self.standalone { query.append_key_only("standalone"); }
        if self.input.is_some() { query.append_key_only("edit"); }
        let url = format!("board://localhost/index.html?{}", query.finish());
        let inset = Self::window_inset(rect);
        let input = self.input.clone();
        let send = self.sender.clone();
        let viewport = self.viewport.clone();
        let initial_viewport = self.viewport_path().and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|stored| DrawingViewport::parse(&stored));
        let initial_viewport = serde_json::to_string(&initial_viewport).unwrap_or_else(|_| "null".into());
        let native_paste = if cfg!(target_os = "macos") {
            "window.boarPasteDrawing = () => window.ipc.postMessage('paste');"
        } else {
            ""
        };
        #[cfg(target_os = "macos")]
        let pan_cursor = self.pan_cursor.clone();
        let ctx = ctx.clone();
        let view = WebViewBuilder::new()
            .with_bounds(bounds)
            .with_url(url)
            .with_initialization_script(&format!(
                "window.EXCALIDRAW_ASSET_PATH = new URL('./', location.href).href; window.boarWindowInset = {inset}; window.boarNativePanCursor = {}; window.boarDrawingViewport = {initial_viewport}; {native_paste}",
                cfg!(target_os = "macos"),
            ))
            .with_navigation_handler(|url| {
                matches!(url.split('?').next(),
                    Some("board://localhost/index.html" | "http://board.localhost/index.html"))
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_custom_protocol("board".into(), move |_, request| {
                let path = request.uri().path().trim_start_matches('/');
                let data = match path {
                    "scene.png" => input.clone().map(Cow::Owned),
                    path => drawing_asset(path).map(Cow::Borrowed),
                };
                let content = match path.rsplit('.').next() {
                    Some("html") => "text/html; charset=utf-8",
                    Some("js") => "application/javascript",
                    Some("css") => "text/css",
                    Some("png") => "image/png",
                    Some("svg") => "image/svg+xml",
                    Some("woff2") => "font/woff2",
                    _ => "application/octet-stream",
                };
                Response::builder()
                    .status(if data.is_some() { 200 } else { 404 })
                    .header("Content-Type", content)
                    .body(data.unwrap_or_default())
                    .expect("static response headers")
            })
            .with_ipc_handler(move |request| {
                if let Some(value) = request.body().strip_prefix("viewport:") {
                    if let Some(value) = DrawingViewport::parse(value) {
                        viewport.set(Some(value));
                    }
                    return;
                }
                // Keep the host's cursor rectangles in sync with the canvas.
                #[cfg(target_os = "macos")]
                if let Some(cursor) = request.body().strip_prefix("cursor:") {
                    pan_cursor.set(match cursor {
                        "grab" => Some(egui::CursorIcon::Grab),
                        "grabbing" => Some(egui::CursorIcon::Grabbing),
                        _ => None,
                    });
                    ctx.request_repaint();
                    return;
                }
                if request.body().len() <= MAX_BYTES * 4 / 3 + 32 {
                    let _ = send.send(request.into_body());
                    ctx.request_repaint();
                }
            })
            .build_as_child(frame)
            .map_err(|error| error.to_string())?;
        self.bounds = Some((rect, scale));
        self.view = Some(view);
        Ok(())
    }

    pub fn hide(&self) {
        #[cfg(target_os = "macos")]
        self.pan_cursor.set(None);
        if let Some(view) = &self.view {
            let _ = view.set_visible(false);
        }
    }

    fn window_inset(rect: egui::Rect) -> usize {
        if cfg!(target_os = "macos") && rect.left() < 76.0 { 105 } else { 0 }
    }

    pub fn focus_note(&self) {
        if let Some(view) = &self.view {
            let _ = view.focus_parent();
        }
    }

    #[cfg(target_os = "macos")]
    pub fn perform_clipboard_action(&self, selector: objc2::runtime::Sel) -> bool {
        use objc2_app_kit::NSView;
        use wry::WebViewExtMacOS;

        let Some(view) = &self.view else { return false };
        let webview = view.webview();
        if webview.isHiddenOrHasHiddenAncestor() { return false; }
        let Some(responder) = webview.window().and_then(|window| window.firstResponder())
            .and_then(|responder| responder.downcast::<NSView>().ok())
            .filter(|responder| responder.isDescendantOf(&webview))
        else { return false };
        // Only standard AppKit clipboard selectors are passed here.
        unsafe { responder.tryToPerform_with(selector, None) }
    }

    pub fn exit_after_save(&mut self, exit: Exit) {
        self.exit = Some(exit);
        if let Some(view) = &self.view {
            let _ = view
                .evaluate_script("window.boarExitRequested = true; window.boarFlushDrawing?.();");
        } else {
            let _ = self.sender.send("flushed".into());
        }
    }

    pub fn saved(&self) {
        if let Some(view) = &self.view {
            let _ = view.evaluate_script("window.boarSaveComplete?.();");
        }
    }

    pub fn request_save(&self) -> Result<(), String> {
        self.view.as_ref().ok_or("The drawing is still loading.")?
            .evaluate_script("window.boarSaveDrawing ? window.boarSaveDrawing() : window.ipc.postMessage('save-error');")
            .map_err(|error| error.to_string())
    }

    pub fn message(&self) -> Option<String> {
        self.messages.try_recv().ok()
    }

    pub fn save_failed(&self, message: &str) {
        if let Some(view) = &self.view {
            let argument = serde_json::Value::String(message.into());
            let _ = view.evaluate_script(&format!("window.boarSaveFailed({argument});"));
        }
    }
}

impl Drop for Drawing {
    fn drop(&mut self) {
        if let (Some(path), Some(viewport)) = (self.viewport_path(), self.viewport.get()) {
            if let Ok(bytes) = serde_json::to_vec(&viewport) {
                if let Err(error) = crate::model::write_atomic(&path, &bytes) {
                    eprintln!("Could not remember the drawing viewport: {error}");
                }
            }
        }
    }
}

pub fn decode_png(message: &str) -> Result<Vec<u8>, String> {
    let png = message
        .strip_prefix("data:image/png;base64,")
        .filter(|encoded| encoded.len() <= MAX_BYTES.div_ceil(3) * 4)
        .and_then(|encoded| STANDARD.decode(encoded).ok())
        .filter(|data| data.len() <= MAX_BYTES)
        .ok_or("Invalid drawing preview.")?;
    let reader =
        image::ImageReader::with_format(std::io::Cursor::new(&png), image::ImageFormat::Png);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| error.to_string())?;
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err("The drawing preview is too large.".into());
    }
    Ok(png)
}
