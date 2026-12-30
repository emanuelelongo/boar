use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use chrono::{Datelike, NaiveDate};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Rect,
    RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2,
};

use crate::editor;
use crate::export::{self, ExportFormat};
use crate::icons::{self, Icon};
use crate::markdown::{self, BlockKind};
use crate::model::{self, Note, SidebarFilter, Store, SyncProvider, TagInfo};
use crate::sync;
use crate::theme::{self, Palette};

const MAC_WINDOW_CONTROLS_INSET: f32 = 84.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Collection {
    All,
    Untagged,
    Todo,
    Today,
    ThisWeek,
    ThisMonth,
    ThisYear,
    Locked,
    Pinned,
    Archive,
    Trash,
    Tag(String),
}

impl Collection {
    const SIDEBAR_FILTERS: [(SidebarFilter, Self); 8] = [
        (SidebarFilter::Today, Self::Today),
        (SidebarFilter::ThisWeek, Self::ThisWeek),
        (SidebarFilter::ThisMonth, Self::ThisMonth),
        (SidebarFilter::ThisYear, Self::ThisYear),
        (SidebarFilter::Untagged, Self::Untagged),
        (SidebarFilter::Todo, Self::Todo),
        (SidebarFilter::Locked, Self::Locked),
        (SidebarFilter::Pinned, Self::Pinned),
    ];

    fn includes_date(&self, date: NaiveDate, today: NaiveDate) -> bool {
        match self {
            Self::Today => date == today,
            Self::ThisWeek => date.iso_week() == today.iso_week(),
            Self::ThisMonth => (date.year(), date.month()) == (today.year(), today.month()),
            Self::ThisYear => date.year() == today.year(),
            _ => false,
        }
    }

    fn for_note(note: &Note) -> Self {
        if note.trashed {
            Self::Trash
        } else if note.archived {
            Self::Archive
        } else {
            Self::All
        }
    }

    fn title(&self) -> String {
        match self {
            Self::All => "Notes".into(),
            Self::Untagged => "Untagged".into(),
            Self::Todo => "Todo".into(),
            Self::Today => "Today".into(),
            Self::ThisWeek => "This Week".into(),
            Self::ThisMonth => "This Month".into(),
            Self::ThisYear => "This Year".into(),
            Self::Locked => "Locked".into(),
            Self::Pinned => "Pinned".into(),
            Self::Archive => "Archive".into(),
            Self::Trash => "Trash".into(),
            Self::Tag(t) => format!("#{t}"),
        }
    }

    fn icon(&self) -> Icon {
        match self {
            Self::All => Icon::AllNotes,
            Self::Untagged => Icon::Untagged,
            Self::Todo => Icon::Todo,
            Self::Today | Self::ThisWeek | Self::ThisMonth | Self::ThisYear => Icon::Today,
            Self::Locked => Icon::Lock,
            Self::Pinned => Icon::Pin,
            Self::Archive => Icon::Archive,
            Self::Trash => Icon::Trash,
            Self::Tag(_) => Icon::Tag,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefTab {
    Editor,
    Sidebar,
    Themes,
    Workspaces,
    WorkspaceDetails,
    CreateWorkspace,
    OpenCloud,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyKind {
    Markdown,
    Html,
    Plain,
    Link,
}

#[derive(Clone, Copy, Debug)]
pub enum WorkspaceConfirmation {
    DeleteLocal,
    DeleteICloud,
    Disconnect,
}

#[derive(Clone, Debug)]
pub enum Dialog {
    CreatePassword {
        note_id: String,
        password: String,
        confirm: String,
        error: String,
    },
    Unlock {
        note_id: String,
        password: String,
        error: String,
    },
    RenameNote { note_id: String, title: String, select_all: bool },
    RenameTag {
        old: String,
        new: String,
        error: String,
    },
    DeleteTag {
        tag: String,
    },
    DeleteForever {
        note_ids: Vec<String>,
    },
    EmptyTrash,
    RestoreWelcome,
    DeleteTheme(String),
    Workspace(model::Workspace, WorkspaceConfirmation),
    Shortcuts,
    About,
    TagIcon {
        tag: String,
    },
}

#[derive(Clone, Debug)]
pub enum Action {
    NewNote,
    RestoreWelcome,
    NewTag,
    QuickOpen,
    Find,
    FindReplace,
    Prefs,
    ExportNote,
    Backup,
    Import,
    AttachFile,
    OpenAttachment(String),
    SaveAttachment { path: String, name: String },
    #[cfg(feature = "excalidraw")]
    InsertDrawing,
    #[cfg(feature = "excalidraw")]
    NewDrawing,
    EmptyTrash,
    Quit,
    Duplicate,
    RenameNote(String),
    CopyLink,
    MoveTrash,
    Restore,
    DeleteForever,
    ArchiveNote,
    Unarchive,
    Pin,
    Unpin,
    Lock,
    Unlock,
    RemovePassword,
    ToggleReadOnly,
    CopyAs(CopyKind),
    ExportSelected(ExportFormat),
    ToggleSidebar,
    ToggleNotes,
    ToggleInfo,
    ToggleFocus,
    ToggleTypewriter,
    TogglePreview,
    Theme(String),
    ThemeSettings,
    FontSize(f32),
    SyncNow,
    SyncSettings,
    OpenWorkspace(String),
    About,
    Shortcuts,
    RenameTag(String),
    DeleteTag(String),
    TagIcon(String),
    ExportTag(String),
    OpenNote(String),
    SelectNote(String),
    ToggleNoteSelection(String),
    StopSelectingNotes,
    MoveSelectedNotesToTrash,
    PinSelectedNotes,
    MakeSelectedNotesReadOnly,
    ArchiveSelectedNotes,
    RestoreSelectedNotes,
    DeleteSelectedNotes,
    NavigateHistory { forward: bool },
    FollowLink(editor::LinkTarget),
    SetCollection(Collection),
    ToggleTag(String),
    ClearSearch,
    Format(FormatKind),
    PrintToPdf,
}

pub use crate::formatting::FormatKind;

impl Action {
    pub(crate) fn unavailable_in_trash(&self) -> bool {
        matches!(self,
            Self::NewTag | Self::Find | Self::FindReplace | Self::ExportNote | Self::AttachFile
            | Self::Duplicate | Self::CopyLink | Self::MoveTrash | Self::ArchiveNote | Self::Unarchive
            | Self::Pin | Self::Unpin | Self::Lock | Self::Unlock | Self::RemovePassword
            | Self::ToggleReadOnly | Self::CopyAs(_) | Self::ExportSelected(_) | Self::ToggleInfo
            | Self::TogglePreview | Self::Format(_) | Self::PrintToPdf
        )
    }
}

#[derive(Clone)]
struct RowData {
    id: String,
    title: String,
    excerpt: String,
    standalone_drawing: bool,
    date: String,
    pinned: bool,
    archived: bool,
    trashed: bool,
    read_only: bool,
    imported_html: bool,
    tags: Vec<String>,
    todo: (usize, usize),
}

impl From<&Note> for RowData {
    fn from(note: &Note) -> Self {
        let standalone_drawing = note.standalone_drawing_path().is_some();
        Self {
            id: note.id.clone(),
            title: note.title(),
            excerpt: if standalone_drawing { "Excalidraw drawing".into() } else { note.excerpt() },
            standalone_drawing,
            date: model::format_short_date(note.modified),
            pinned: note.pinned,
            archived: note.archived,
            trashed: note.trashed,
            read_only: note.is_read_only(),
            imported_html: note.is_imported_html(),
            tags: note.tags(),
            todo: note.todo_counts(),
        }
    }
}

pub struct ShotState {
    pub path: PathBuf,
    pub frame: u32,
    pub requested: bool,
    pub finished: bool,
    /// Photo mode: render the note as a clean page and save the picture as a
    /// JPEG instead of the app window as a PNG.
    pub photo: bool,
}

/// A picture export asked for from the export dialog: the note is drawn as a
/// full-window page for a few frames, then the pixels are cropped and saved.
pub struct PhotoExport {
    pub path: PathBuf,
    pub frame: u32,
    pub requested: bool,
}

struct ThemeEditor {
    name: String,
    draft_name: String,
    name_error: Option<&'static str>,
}

enum CloudOpenEvent {
    Catalog(Box<sync::CloudCatalog>),
    Linked(model::Workspace, model::SyncSettings),
    Deleted(String),
    #[cfg(target_os = "macos")]
    Sharing(Result<(), String>),
}

struct CloudJob<T> {
    done: mpsc::Receiver<Result<T, String>>,
    cancelled: Arc<AtomicBool>,
}

impl<T> CloudJob<T> {
    fn show_progress(&self, ui: &mut Ui, message: &str, cancellable: bool) {
        if self.cancelled.load(Ordering::Relaxed) {
            ui.label("Cancelling sign-in…");
        } else {
            ui.spinner();
            ui.label(message);
            if cancellable && ui.button("Cancel").clicked() {
                self.cancelled.store(true, Ordering::Relaxed);
            }
        }
    }
}

#[derive(Default)]
struct CloudOpen {
    settings: model::SyncSettings,
    keys: crate::s3::Keys,
    catalog: Option<Box<sync::CloudCatalog>>,
    job: Option<CloudJob<CloudOpenEvent>>,
    error: String,
    invitation: String,
    deleting: Option<String>,
}

type AttachmentCleanup = Arc<Mutex<Vec<crate::attachments::Cleanup>>>;

struct WorkspaceSync {
    done: mpsc::Receiver<(sync::SyncCache, Result<Store, String>)>,
    eligible: AttachmentCleanup,
}

const IMPORT_EXTENSIONS: &[&str] = &["md", "markdown", "txt", "html", "htm", "zip"];

#[cfg(target_os = "linux")]
#[derive(Default)]
struct ImportDialog {
    path: String,
    error: String,
    focus_path: bool,
    picker: Option<mpsc::Receiver<Option<Vec<PathBuf>>>>,
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct LinuxMenuBar {
    visible: bool,
    alt_down: bool,
    alt_tap: bool,
    focus_file: bool,
    previous_focus: Option<egui::Id>,
    bar_id: Option<egui::Id>,
}

#[cfg(target_os = "linux")]
impl LinuxMenuBar {
    fn alt_released(&mut self, input: &egui::RawInput) -> bool {
        let was_down = self.alt_down;
        self.alt_down = input.modifiers.alt;
        if !input.focused || input.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(_))) {
            self.alt_tap = false;
            return false;
        }
        if self.alt_down && !was_down {
            self.alt_tap = true;
        }
        let modifiers = input.modifiers;
        if modifiers.ctrl || modifiers.shift || modifiers.command || modifiers.mac_cmd
            || input.events.iter().any(|event| matches!(event,
                egui::Event::Key { .. } | egui::Event::PointerButton { .. }
                | egui::Event::MouseWheel { .. } | egui::Event::Text(_)
                | egui::Event::Ime(egui::ImeEvent::Preedit(_) | egui::ImeEvent::Commit(_))))
        {
            self.alt_tap = false;
        }
        was_down && !self.alt_down && std::mem::take(&mut self.alt_tap)
    }

    fn toggle(&mut self, ctx: &egui::Context) {
        if self.visible {
            self.hide(ctx);
        } else {
            self.visible = true;
            self.focus_file = true;
            self.previous_focus = ctx.memory(|memory| memory.focused());
        }
    }

    fn hide(&mut self, ctx: &egui::Context) {
        self.visible = false;
        self.focus_file = false;
        if let Some(id) = self.bar_id.take() {
            egui::menu::BarState::default().store(ctx, id);
        }
        if let Some(id) = self.previous_focus.take() {
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
        ctx.request_repaint();
    }
}

#[derive(Clone, PartialEq)]
struct NoteLocation {
    workspace: String,
    id: String,
    offset: f32,
    caret: Option<usize>,
}

struct NoteJump {
    from: NoteLocation,
    to: NoteLocation,
}

pub struct BoarNoteApp {
    workspaces: model::Workspaces,
    workspace_name: String,
    cloud_open: CloudOpen,
    pub store: Store,
    pub selection_server: Option<crate::selection::Server>,
    pub note_link_inbox: Option<crate::note_link::Inbox>,
    library_revision: Option<(SystemTime, u64)>,
    last_library_check: Instant,
    pub selected: Option<String>,
    note_selection: Option<HashSet<String>>,
    note_back: Vec<NoteJump>,
    note_forward: Vec<NoteJump>,
    pending_note_jump: Option<NoteLocation>,
    pending_caret_click: Option<(NoteJump, f64)>,
    mouse_jump_origin: Option<NoteLocation>,
    page_caret: Option<(String, usize)>,
    page_scroll: Option<(String, f32)>,
    restore_location: Option<NoteLocation>,
    pub collection: Collection,
    pub search: String,
    pub search_focus: bool,
    pub search_open: bool,
    pub show_sidebar: bool,
    workspace_expanded: bool,
    pub show_notes: bool,
    pub show_info: bool,
    show_formatting: bool,
    pub find_open: bool,
    pub find_focus: bool,
    pub find_query: String,
    pub replace_query: String,
    pub show_replace: bool,
    pub find_index: usize,
    pub quick_open: bool,
    pub quick_focus: bool,
    pub quick_query: String,
    pub quick_sel: usize,
    pub prefs_open: bool,
    pub prefs_tab: PrefTab,
    pub prefs_theme_dark: bool,
    editing_theme: Option<ThemeEditor>,
    #[cfg(target_os = "linux")]
    import_dialog: Option<ImportDialog>,
    pub export_open: bool,
    html_preview: crate::html_preview::HtmlPreview,
    html_text_view: Option<String>,
    pub export_format: ExportFormat,
    pub dialog: Option<Dialog>,
    pub toast: Option<(String, Instant)>,
    pub dirty: bool,
    pub last_edit: Instant,
    pub last_save: Instant,
    pub focus_editor: bool,
    pub last_cursor: (usize, usize),
    pub images: editor::ImageCache,
    /// Per-note folded section anchors (full line indices), like the
    /// original's per-note folding state.
    pub folds_by_note: HashMap<String, BTreeSet<usize>>,
    pub passwords: HashMap<String, String>,
    pub collapsed_tags: HashSet<String>,
    pub expanded_tags: HashSet<String>,
    note_sync_pending: bool,
    sync_pull: Option<(Instant, f32)>,
    cloud_connect: Option<CloudJob<(sync::Connection, Option<String>)>>,
    sync_workers: HashMap<String, WorkspaceSync>,
    sync_caches: HashMap<String, sync::SyncCache>,
    inactive_sync_errors: HashSet<String>,
    sync_attempts: HashMap<String, Instant>,
    background_check: Option<Instant>,
    attachment_selection: Option<(String, bool)>,
    attachment_scans: Option<(mpsc::Sender<crate::attachments::Scan>, mpsc::Receiver<crate::attachments::Scan>)>,
    attachment_cleanup: AttachmentCleanup,
    #[cfg(feature = "excalidraw")]
    drawing: Option<crate::drawing::Drawing>,
    #[cfg(feature = "excalidraw")]
    suspended_drawing: Option<crate::drawing::Drawing>,
    s3_keys: crate::s3::Keys,
    pub saving_enabled: bool,
    pub shot: Option<ShotState>,
    /// A picture export in flight (the note page is being rendered).
    pub photo: Option<PhotoExport>,
    pub initialised: bool,
    pub show_tag_editor: bool,
    pub new_tag_name: String,
    pub rename_tag_old: String,
    pub rename_tag_new: String,
    pub last_collection_for_sidebar: Collection,
    pub pdf_cache: RefCell<HashMap<String, String>>,
    pub logo: egui::TextureHandle,
    ime_composing: bool,
    #[cfg(target_os = "linux")]
    linux_menu: LinuxMenuBar,
}

#[cfg(target_os = "macos")]
use crate::menu_mac;

impl BoarNoteApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shot: Option<ShotState>,
        start_view: Option<String>,
    ) -> Self {
        install_fonts(&cc.egui_ctx);
        let logo_image = image::load_from_memory(include_bytes!("../assets/boar-1024.png"))
            .expect("Boar Note icon asset must be a valid image").to_rgba8();
        let logo = cc.egui_ctx.load_texture(
            "boarnote-logo",
            egui::ColorImage::from_rgba_unmultiplied(
                [logo_image.width() as usize, logo_image.height() as usize],
                logo_image.as_raw(),
            ),
            egui::TextureOptions::LINEAR,
        );
        let seeded = shot.is_some();
        let workspaces = if seeded { model::Workspaces::default() } else { model::Workspaces::load() };
        let inactive_sync_errors = workspaces.entries.iter()
            .filter(|workspace| workspace.id != workspaces.active
                && !model::load_workspace_sync_settings(&workspace.id).last_message.is_empty())
            .map(|workspace| workspace.id.clone())
            .collect();
        model::set_workspace(&workspaces.active);
        let mut store = Store::load_or_seed(seeded);
        if !seeded {
            store.settings = model::load_preferences();
            store.settings.sync = model::load_sync_settings();
        }
        if !seeded && store.note(model::WELCOME_NOTE_ID)
            .is_some_and(|note| note.body.contains(model::WELCOME_IMAGE_PATH))
        {
            if let Err(error) = model::install_welcome_image() {
                eprintln!("Could not install the welcome image: {error}");
            }
        }
        let selected = store
            .notes
            .iter()
            .find(|n| !n.trashed && !n.archived)
            .map(|n| n.id.clone())
            .or_else(|| store.notes.first().map(|n| n.id.clone()));
        let mut app = Self {
            workspaces,
            workspace_name: String::new(),
            cloud_open: CloudOpen::default(),
            store,
            selection_server: None,
            note_link_inbox: None,
            library_revision: if seeded { None } else { Self::library_revision() },
            last_library_check: Instant::now(),
            selected,
            note_selection: None,
            note_back: Vec::new(),
            note_forward: Vec::new(),
            pending_note_jump: None,
            pending_caret_click: None,
            mouse_jump_origin: None,
            page_caret: None,
            page_scroll: None,
            restore_location: None,
            collection: Collection::All,
            search: String::new(),
            search_focus: false,
            search_open: false,
            show_sidebar: true,
            workspace_expanded: true,
            show_notes: true,
            show_info: false,
            show_formatting: false,
            find_open: false,
            find_focus: false,
            find_query: String::new(),
            replace_query: String::new(),
            show_replace: false,
            find_index: 0,
            quick_open: false,
            quick_focus: false,
            quick_query: String::new(),
            quick_sel: 0,
            prefs_open: false,
            prefs_tab: PrefTab::Editor,
            prefs_theme_dark: false,
            editing_theme: None,
            #[cfg(target_os = "linux")]
            import_dialog: None,
            export_open: false,
            html_preview: Default::default(),
            html_text_view: None,
            export_format: ExportFormat::Markdown,
            dialog: None,
            toast: None,
            dirty: false,
            last_edit: Instant::now(),
            last_save: Instant::now(),
            focus_editor: false,
            last_cursor: (usize::MAX / 2, usize::MAX / 2),
            images: editor::ImageCache::default(),
            folds_by_note: HashMap::new(),
            passwords: HashMap::new(),
            collapsed_tags: HashSet::new(),
            expanded_tags: HashSet::new(),
            note_sync_pending: false,
            sync_pull: None,
            cloud_connect: None,
            sync_workers: HashMap::new(),
            sync_caches: HashMap::new(),
            inactive_sync_errors,
            sync_attempts: HashMap::new(),
            background_check: None,
            attachment_selection: None,
            attachment_scans: None,
            #[cfg(feature = "excalidraw")]
            drawing: None,
            #[cfg(feature = "excalidraw")]
            suspended_drawing: None,
            attachment_cleanup: Default::default(),
            s3_keys: crate::s3::Keys::default(),
            saving_enabled: !seeded,
            shot,
            photo: None,
            initialised: false,
            show_tag_editor: false,
            new_tag_name: String::new(),
            rename_tag_old: String::new(),
            rename_tag_new: String::new(),
            last_collection_for_sidebar: Collection::All,
            pdf_cache: RefCell::new(HashMap::new()),
            logo,
            ime_composing: false,
            #[cfg(target_os = "linux")]
            linux_menu: LinuxMenuBar::default(),
        };
        app.restore_open_note();
        match start_view.as_deref() {
            Some("emoji") if seeded => {
                let note = Note::from_seed("visual-emoji", "# Emoji\n\nEmoji: ❤️ 🐗 🙂 ⭐ 📷 🎮 🚀 ✅\n\nVarianti: 👍🏽 👩‍💻 👨‍👩‍👧‍👦 🇮🇹 1️⃣\n\nTesto prima 🙂 testo dopo.\n\n| Emoji | Testo |\n| --- | --- |\n| 🐗 | Boar Note |", 0, 0);
                app.selected = Some(note.id.clone());
                app.store.notes.insert(0, note);
                app.store.settings.follow_system = false;
                app.store.settings.theme_light = "Moss".into();
            }
            Some("type" | "type-dark" | "type-menu" | "code-end" | "code-open") if seeded => {
                let mut note = Note::from_seed("visual-type",
                    include_str!("../fixtures/typography.md").trim_end(), 0, 0);
                if matches!(start_view.as_deref(), Some("code-open")) {
                    note.body.truncate(note.body.len() - 4);
                }
                app.selected = Some(note.id.clone());
                app.store.notes.insert(0, note);
                app.store.settings.follow_system = false;
                app.store.settings.font_size = 15.0; // compare with the existing preference, not just the new default
                app.store.settings.theme_light = if start_view.as_deref() == Some("type") {
                    "Moss".into()
                } else { "Moss Dark".into() };
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.0, 900.0)));
                if start_view.as_deref() == Some("type-menu") {
                    cc.egui_ctx.memory_mut(|m| m.open_popup(egui::Id::new(("boar-hmenu", "visual-type", 0usize))));
                }
            }
            Some("tagicon") if seeded => {
                app.dialog = Some(Dialog::TagIcon { tag: "guide".into() });
            }
            Some("check") if seeded => {
                app.selected = app.store.notes.iter()
                    .find(|n| n.title() == "Reading list").map(|n| n.id.clone());
            }
            Some("readonly") if seeded => {
                if let Some(id) = app.selected.clone() {
                    if let Some(note) = app.store.notes.iter_mut().find(|n| n.id == id) {
                        note.read_only = true;
                    }
                }
            }
            Some("prefs") => app.prefs_open = true,
            Some("workspaces") if seeded => {
                app.prefs_open = true;
                app.prefs_tab = PrefTab::Workspaces;
            }
            Some("workspace-cloud") if seeded => {
                app.prefs_open = true;
                app.prefs_tab = PrefTab::OpenCloud;
            }
            Some("workspace-create" | "workspace-create-light") if seeded => {
                app.prefs_open = true;
                app.prefs_tab = PrefTab::CreateWorkspace;
                if start_view.as_deref() == Some("workspace-create-light") {
                    app.store.settings.select_theme("Moss");
                }
            }
            Some("sync" | "sync-s3") => {
                app.prefs_open = true;
                app.prefs_tab = PrefTab::WorkspaceDetails;
                if seeded && start_view.as_deref() == Some("sync-s3") {
                    app.store.settings.sync.provider = SyncProvider::S3;
                }
            }
            Some("themes") => {
                app.prefs_open = true;
                app.prefs_tab = PrefTab::Themes;
            }
            Some("themes-synthwave") if seeded => {
                app.store.settings.select_theme("Synthwave 80");
                app.prefs_open = true;
                app.prefs_tab = PrefTab::Themes;
                app.prefs_theme_dark = true;
            }
            Some("table-edit") if seeded => {
                if let Some(note) = app.store.notes.iter().find(|note| note.id == "seed-markdown") {
                    app.selected = Some(note.id.clone());
                    if let Some(start) = note.body.find("| Tool |") {
                        let target = crate::table_editor::TableTarget {
                            start: note.body[..start].chars().count(), row: 1, column: 1,
                        };
                        editor::focus_table_cell(&cc.egui_ctx, note, target);
                        cc.egui_ctx.data_mut(|data| data.insert_temp(egui::Id::new("shot-scroll"), 280.0_f32));
                    }
                }
            }
            Some("preview") => app.store.settings.preview = true,
            Some("code" | "code-dark" | "code-preview" | "code-narrow" | "sticky" | "formatting" | "formatting-dark") if seeded => {
                if start_view.as_deref() == Some("code-narrow") {
                    cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(980.0, 620.0)));
                }
                app.selected = app.store.notes.iter()
                    .find(|n| n.title() == "Markdown cookbook").map(|n| n.id.clone());
                match start_view.as_deref() {
                    Some("code" | "formatting") => app.store.settings.select_theme("Moss"),
                    Some("code-dark" | "formatting-dark") => app.store.settings.select_theme("Moss Dark"),
                    _ => {}
                }
                app.show_formatting = matches!(start_view.as_deref(), Some("formatting" | "formatting-dark"));
                app.store.settings.preview = start_view.as_deref() == Some("code-preview");
                if start_view.as_deref() == Some("sticky") {
                    cc.egui_ctx.data_mut(|d| d.insert_temp(egui::Id::new("shot-scroll"), 280.0_f32));
                }
            }
            Some(view @ ("menu-bar-light" | "menu-bar-dark")) if seeded => {
                let theme = if view == "menu-bar-dark" { "Moss Dark" } else { "Moss" };
                app.store.settings.select_theme(theme);
                cc.egui_ctx.data_mut(|d| d.insert_temp(egui::Id::new("app-menu-preview"), true));
            }
            Some("dark") => {
                app.store.settings.follow_system = false;
                app.store.settings.theme_light = "Moss Dark".to_string();
            }
            Some("quick") => app.quick_open = true,
            Some("info") => app.show_info = true,
            Some("export") => app.export_open = true,
            Some("shortcuts") => app.dialog = Some(Dialog::Shortcuts),
            Some("about") => app.dialog = Some(Dialog::About),
            Some("encrypt") => {
                if let Some(id) = app.selected.clone() {
                    app.dialog = Some(Dialog::CreatePassword {
                        note_id: id,
                        password: String::new(),
                        confirm: String::new(),
                        error: String::new(),
                    });
                }
            }
            Some("newtag") => app.show_tag_editor = true,
            _ => {}
        }
        app
    }

    fn palette(&self, ctx: &egui::Context) -> Palette {
        let dark = ctx.input(|i| i.raw.system_theme == Some(egui::Theme::Dark));
        self.store.settings.palette(dark)
    }

    fn selected_note(&self) -> Option<&Note> {
        self.selected
            .as_ref()
            .and_then(|id| self.store.notes.iter().find(|n| &n.id == id))
    }

    fn selected_note_mut(&mut self) -> Option<&mut Note> {
        let id = self.selected.clone()?;
        self.store.notes.iter_mut().find(|n| n.id == id)
    }

    fn note_location(&self) -> Option<NoteLocation> {
        let id = self.selected_note()?.id.clone();
        if let Some(location) = self.restore_location.as_ref().filter(|location| location.id == id) {
            return Some(location.clone());
        }
        let offset = self.page_scroll.as_ref().filter(|(note, _)| note == &id).map_or(0.0, |(_, offset)| *offset);
        let caret = self.page_caret.as_ref().filter(|(note, _)| note == &id).map(|(_, caret)| *caret);
        Some(NoteLocation { workspace: self.workspaces.active.clone(), id, offset, caret })
    }

    fn record_note_visit(&mut self, previous: Option<NoteLocation>) {
        let Some(current) = self.note_location() else { return };
        if previous.as_ref().is_some_and(|previous| previous.workspace == current.workspace && previous.id == current.id) {
            return;
        }
        self.finish_caret_click();
        self.finish_note_jump(previous.clone());
        self.pending_note_jump = previous;
    }

    fn finish_caret_click(&mut self) {
        if let Some((jump, _)) = self.pending_caret_click.take() {
            self.record_note_jump(jump.from, jump.to);
        }
    }

    fn finish_note_jump(&mut self, destination: Option<NoteLocation>) {
        if let (Some(from), Some(to)) = (self.pending_note_jump.take(), destination) {
            self.record_note_jump(from, to);
        }
    }

    fn record_note_jump(&mut self, from: NoteLocation, to: NoteLocation) {
        if from.workspace == to.workspace && from.id == to.id {
            let same_position = match (from.caret, to.caret) {
                (Some(a), Some(b)) => a == b,
                (None, None) => (from.offset - to.offset).abs() < 0.5,
                _ => false,
            };
            if same_position { return; }
        }
        self.note_back.push(NoteJump { from, to });
        self.note_forward.clear();
    }

    fn activate_note(&mut self, id: String) {
        if self.selected.as_deref() != Some(id.as_str()) {
            self.last_cursor = (usize::MAX, usize::MAX);
            self.restore_location = None;
        }
        self.selected = Some(id);
        self.focus_editor = true;
    }

    fn history_entry_available(&self, entry: &NoteLocation) -> bool {
        if entry.workspace == self.workspaces.active {
            self.store.note(&entry.id).is_some()
        } else {
            self.workspaces.entries.iter().any(|workspace| workspace.id == entry.workspace)
        }
    }

    fn navigate_note_history(&mut self, forward: bool) {
        self.finish_caret_click();
        self.finish_note_jump(self.note_location());
        self.mouse_jump_origin = None;
        let mut skipped = false;
        loop {
            let history = if forward { &mut self.note_forward } else { &mut self.note_back };
            let Some(mut jump) = history.pop() else { return };
            if skipped {
                if let Some(current) = self.note_location() {
                    if forward { jump.from = current; } else { jump.to = current; }
                }
            }
            let entry = if forward { &jump.to } else { &jump.from };
            if !self.history_entry_available(entry) { skipped = true; continue; }
            if entry.workspace != self.workspaces.active {
                match self.open_workspace_with_note(&entry.workspace, Some(&entry.id)) {
                    Ok(true) => {}
                    Ok(false) => { skipped = true; continue; }
                    Err(error) => {
                        let history = if forward { &mut self.note_forward } else { &mut self.note_back };
                        history.push(jump);
                        self.toast(error);
                        return;
                    }
                }
            }
            let Some(note) = self.store.note(&entry.id) else { continue };
            if self.selected.as_ref() != Some(&entry.id) {
                self.collection = Collection::for_note(note);
                self.search.clear();
            }
            self.find_open = false;
            self.activate_note(entry.id.clone());
            self.restore_location = Some(entry.clone());
            let opposite = if forward { &mut self.note_back } else { &mut self.note_forward };
            opposite.push(jump);
            return;
        }
    }

    fn note_history_available(&self, ctx: &egui::Context) -> bool {
        self.dialog.is_none() && !self.quick_open && !self.prefs_open && !self.export_open
            && !self.show_tag_editor && !ctx.any_popup_open()
            && ctx.memory(|memory| memory.top_modal_layer().is_none())
    }

    fn note_history_mouse(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if !self.note_history_available(ctx) { return; }
        for (button, forward) in [(egui::PointerButton::Extra1, false), (egui::PointerButton::Extra2, true)] {
            if ctx.input(|input| input.pointer.button_pressed(button)) {
                actions.push(Action::NavigateHistory { forward });
            }
        }
    }

    fn selection_snapshot(&self, ctx: &egui::Context) -> Result<crate::selection::Snapshot, String> {
        use crate::selection::{Position, Selection, Snapshot};

        let note = self.selected_note().ok_or("No note is open.")?;
        if self.store.settings.preview || note.html_filename.is_some() {
            return Err("Open the note in the Markdown editor to get its source selection.".into());
        }
        let password = if note.encrypted {
            if !note.unlocked {
                return Err("Unlock the note in the desktop editor first.".into());
            }
            Some(self.passwords.get(&note.id).ok_or("The open note's password is unavailable.")?.clone())
        } else {
            None
        };
        let range = editor::source_selection(ctx, note)?;
        let (start, end) = self.folds_by_note.get(&note.id).filter(|folds| !folds.is_empty())
            .map_or((range.start, range.end), |folds| {
                let projection = crate::fold::project(&note.body, folds);
                (projection.full_char(range.start), projection.full_char(range.end))
            });
        let start = char_to_byte(&note.body, start);
        let end = char_to_byte(&note.body, end);
        let selection = Selection {
            workspace: self.workspaces.active.clone(),
            id: note.id.clone(),
            title: note.title(),
            start: Position::at(&note.body[..start]),
            end: Position::at(&note.body[..end]),
            text: note.body[start..end].to_owned(),
        };
        Ok(Snapshot { selection, password })
    }

    fn restore_open_note(&mut self) {
        if !self.saving_enabled { return; }
        if let Some(note) = model::load_last_open_note().and_then(|id| self.store.note(&id)) {
            self.collection = Collection::for_note(note);
            self.selected = Some(note.id.clone());
        }
    }

    fn remember_open_note(&self) {
        if !self.saving_enabled { return; }
        let Some(note) = self.selected_note() else { return };
        if let Err(error) = model::save_last_open_note(&note.id) {
            eprintln!("Could not remember the open note: {error}");
        }
    }

    fn ensure_selection(&mut self) {
        let ids = self.filtered_ids();
        if let Some(sel) = &self.selected {
            if ids.iter().any(|id| id == sel) {
                return;
            }
        }
        self.selected = ids.first().cloned();
        if self.selected.is_none() && self.collection != Collection::Trash {
            self.selected = self.store.notes.iter().find(|note| !note.trashed).map(|note| note.id.clone());
        }
    }

    fn filtered_ids(&self) -> Vec<String> {
        let mut notes: Vec<&Note> = self
            .store
            .notes
            .iter()
            .filter(|note| self.note_in_collection(note))
            .filter(|note| self.note_matches_search(note))
            .collect();
        notes.sort_by(|a, b| {
            let pa = a.pinned
                && self.collection != Collection::Trash
                && self.collection != Collection::Archive;
            let pb = b.pinned
                && self.collection != Collection::Trash
                && self.collection != Collection::Archive;
            pb.cmp(&pa).then_with(|| b.modified.cmp(&a.modified))
        });
        notes.into_iter().map(|n| n.id.clone()).collect()
    }

    fn note_in_collection(&self, note: &Note) -> bool {
        match &self.collection {
            Collection::All => !note.trashed && !note.archived,
            Collection::Untagged => !note.trashed && !note.archived && note.tags().is_empty(),
            Collection::Todo => !note.trashed && !note.archived && note.has_open_todo(),
            Collection::Today | Collection::ThisWeek | Collection::ThisMonth | Collection::ThisYear => {
                let today = chrono::Local::now().date_naive();
                !note.trashed && !note.archived && [note.created, note.modified].into_iter().any(|time| {
                    self.collection.includes_date(time.with_timezone(&chrono::Local).date_naive(), today)
                })
            }
            Collection::Locked => !note.trashed && note.encrypted,
            Collection::Pinned => note.pinned && !note.trashed && !note.archived,
            Collection::Archive => note.archived && !note.trashed,
            Collection::Trash => note.trashed,
            Collection::Tag(tag) => {
                if note.trashed || note.archived {
                    return false;
                }
                let lower = tag.to_lowercase();
                note.tags().iter().any(|t| {
                    let t = t.to_lowercase();
                    t == lower || t.starts_with(&format!("{lower}/"))
                })
            }
        }
    }

    fn note_matches_search(&self, note: &Note) -> bool {
        let q = self.search.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        if let Some(tag) = q.strip_prefix('#') {
            return note.tags().iter().any(|t| t.to_lowercase().contains(tag));
        }
        let hay = format!(
            "{} {} {}",
            note.title().to_lowercase(),
            note.markdown().to_lowercase(),
            note.tags().join(" ").to_lowercase()
        );
        if q.split_whitespace().all(|term| hay.contains(term)) {
            return true;
        }
        if note.html_filename.is_some() { return false; }
        // Attachment search: names first, then local text and PDF contents.
        for (name, path) in attachments(&note.body) {
            if q.split_whitespace()
                .all(|term| name.to_lowercase().contains(term))
            {
                return true;
            }
            let file = crate::attachments::resolve(&path);
            if !file.is_file() {
                continue;
            }
            let key = file.display().to_string();
            let text = if let Some(cached) = self.pdf_cache.borrow().get(&key) {
                cached.clone()
            } else {
                let ext = file
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let extracted = if ext == "pdf" {
                    std::panic::catch_unwind(|| {
                        pdf_extract::extract_text(&file).unwrap_or_default()
                    })
                    .unwrap_or_default()
                } else if matches!(
                    ext.as_str(),
                    "txt" | "md" | "markdown" | "csv" | "json" | "html" | "htm"
                ) {
                    std::fs::read_to_string(&file).unwrap_or_default()
                } else {
                    String::new()
                };
                self.pdf_cache
                    .borrow_mut()
                    .insert(key.clone(), extracted.clone());
                extracted
            };
            let low = text.to_lowercase();
            if q.split_whitespace().all(|term| low.contains(term)) {
                return true;
            }
        }
        false
    }

    fn rows(&self) -> Vec<RowData> {
        self.filtered_ids()
            .into_iter()
            .filter_map(|id| self.store.notes.iter().find(|n| n.id == id))
            .map(RowData::from)
            .collect()
    }

    fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.last_edit = Instant::now();
    }

    fn library_revision() -> Option<(SystemTime, u64)> {
        let metadata = model::store_path().metadata().ok()?;
        Some((metadata.modified().ok()?, metadata.len()))
    }

    fn reload_library_edits(&mut self) -> Result<(), String> {
        let revision = Self::library_revision();
        if revision != self.library_revision {
            self.merge_library_edits()?;
            self.library_revision = revision;
        }
        Ok(())
    }

    fn merge_library_edits(&mut self) -> Result<(), String> {
        let Some(snapshot) = Self::read_workspace_library(&model::store_path())? else { return Ok(()); };
        let revisions: HashMap<_, _> = self.store.notes.iter()
            .map(|note| (note.id.as_str(), note.modified))
            .collect();
        let edits: HashMap<_, _> = snapshot.notes.into_iter()
            .filter(|note| revisions.get(note.id.as_str()).is_none_or(|local| *local < note.modified))
            .map(|note| (note.id.clone(), note))
            .collect();
        let known_deletions: HashMap<_, _> = self.store.deleted.iter()
            .map(|entry| (entry.id.as_str(), entry.modified))
            .collect();
        let deletions: HashMap<_, _> = snapshot.deleted.into_iter()
            .filter(|entry| known_deletions.get(entry.id.as_str()).is_none_or(|local| *local < entry.modified))
            .map(|entry| (entry.id.clone(), entry))
            .collect();
        if !edits.is_empty() || !deletions.is_empty() {
            sync::merge_backup(&mut self.store, &edits, &deletions);
            self.attachment_selection = None;
            self.ensure_selection();
            self.note_sync_pending = true;
        }
        Ok(())
    }

    fn save_now(&mut self) {
        if !self.saving_enabled {
            return;
        }
        let result = self.save_library()
            .and_then(|()| model::save_sync_settings(&self.store.settings.sync))
            .and_then(|()| model::save_preferences(&self.store.settings));
        if let Err(err) = result {
            self.toast(format!("Could not save: {err}"));
            self.last_edit = Instant::now();
            return;
        }
        self.dirty = false;
        self.last_save = Instant::now();
    }

    fn save_library(&mut self) -> Result<(), String> {
        let _lock = model::lock_library().map_err(|error| error.to_string())?;
        self.merge_library_edits()?;
        self.refresh_unlocked_notes();
        self.store.try_save()?;
        self.library_revision = Self::library_revision();
        Ok(())
    }

    fn refresh_unlocked_notes(&mut self) {
        // Keep encrypted notes' ciphertext current without hiding the editor text.
        let unlocked: Vec<(String, String)> = self
            .store
            .notes
            .iter()
            .filter(|n| n.encrypted && n.unlocked)
            .filter_map(|n| self.passwords.get(&n.id).map(|p| (n.id.clone(), p.clone())))
            .collect();
        for (id, password) in unlocked {
            if let Some(note) = self.store.note_mut(&id) {
                note.refresh_cipher(&password);
            }
        }
    }

    fn create_note(&mut self) {
        let previous = self.note_location();
        let mut note = Note::new();
        let title = format!("# Untitled\n\n");
        note.body = title;
        note.touch();
        let id = note.id.clone();
        self.store.notes.push(note);
        self.collection = Collection::All;
        self.search.clear();
        self.selected = Some(id);
        self.focus_editor = true;
        self.record_note_visit(previous);
        self.mark_dirty();
    }

    fn restore_welcome(&mut self) {
        if self.saving_enabled {
            if let Err(error) = model::install_welcome_image() {
                self.toast(format!("Could not restore the welcome image: {error}"));
                return;
            }
        }
        let id = model::WELCOME_NOTE_ID;
        self.store.restore_welcome_note();
        self.passwords.remove(id);
        self.folds_by_note.remove(id);
        self.collection = Collection::All;
        self.search.clear();
        self.selected = Some(id.to_owned());
        self.find_open = false;
        self.last_cursor = (0, 0);
        self.mark_dirty();
        self.toast("Welcome note restored");
    }

    fn duplicate_note(&mut self) {
        if let Some(note) = self.selected_note().cloned() {
            if note.encrypted && !note.unlocked { self.toast("Unlock the note before duplicating it"); return; }
            let mut copy = note.clone();
            copy.id = model::new_id();
            if let Err(error) = crate::attachments::copy_owned(&note, &mut copy, &model::data_dir()) {
                self.toast(format!("Could not duplicate attachments: {error}"));
                return;
            }
            copy.pinned = false;
            copy.trashed = false;
            copy.archived = false;
            copy.encrypted = false;
            copy.cipher = None;
            copy.locked_title = None;
            copy.locked_tags.clear();
            copy.unlocked = true;
            let new_title = if copy.body.trim().is_empty() {
                "# Untitled copy\n".to_string()
            } else {
                let mut lines: Vec<String> = copy.body.lines().map(|s| s.to_string()).collect();
                if let Some(first) = lines.first_mut() {
                    first.push_str(" copy");
                }
                lines.join("\n")
            };
            copy.body = new_title;
            copy.created = chrono::Utc::now();
            copy.modified = chrono::Utc::now();
            self.selected = Some(copy.id.clone());
            self.store.notes.push(copy);
            self.mark_dirty();
            self.toast("Note duplicated");
        }
    }

    fn move_selected_to_trash(&mut self) {
        if let Some(id) = self.selected.clone() { self.set_notes_trashed(&HashSet::from([id]), true); }
    }

    fn restore_selected(&mut self) {
        if let Some(id) = self.selected.clone() { self.set_notes_trashed(&HashSet::from([id]), false); }
    }

    fn set_notes_trashed(&mut self, ids: &HashSet<String>, trashed: bool) {
        let mut changed = false;
        for note in &mut self.store.notes {
            if ids.contains(&note.id) && note.trashed != trashed {
                note.trashed = trashed;
                if trashed { note.pinned = false; }
                note.touch();
                changed = true;
            }
        }
        if changed {
            self.toast(if trashed { "Moved to Trash" } else { "Restored from Trash" });
            self.mark_dirty();
            self.note_sync_pending = true;
            self.ensure_selection();
        }
    }

    fn toggle_pin(&mut self) {
        if let Some(id) = self.selected.clone() {
            if let Some(note) = self.store.note_mut(&id) {
                note.pinned = !note.pinned;
                note.touch();
                self.mark_dirty();
            }
        }
    }

    fn toggle_archive(&mut self) {
        if let Some(id) = self.selected.clone() {
            if let Some(note) = self.store.note_mut(&id) {
                note.archived = !note.archived;
                note.pinned = false;
                note.touch();
                let archived = note.archived;
                self.toast(if archived {
                    "Note archived"
                } else {
                    "Note unarchived"
                });
                self.mark_dirty();
                self.ensure_selection();
            }
        }
    }

    fn apply_format(&mut self, ctx: &egui::Context, kind: FormatKind) {
        let Some(id) = self.selected.clone() else { return };
        let Some(note) = self.store.note_mut(&id) else { return };
        if note.is_read_only() || (note.encrypted && !note.unlocked) {
            self.toast("This note is read-only");
            return;
        }
        let folds = self.folds_by_note.entry(id).or_default();
        let result = editor::format_note(ctx, note, folds, self.last_cursor, kind);
        self.last_cursor = result.cursor;
        self.focus_editor = !result.table;
        if result.changed { self.mark_dirty(); }
    }

    fn copy_selected(&mut self, ctx: &egui::Context, kind: CopyKind) {
        if let Some(note) = self.selected_note() {
            let text = match kind {
                CopyKind::Markdown => note.markdown().to_owned(),
                CopyKind::Html => export::note_html(note, Some(&self.palette(ctx).accent.to_hex())),
                CopyKind::Plain => {
                    format!("{}\n\n{}", note.title(), markdown::plain_text(note.markdown()))
                }
                CopyKind::Link => crate::note_link::NoteLink::url(&note.id, &self.workspaces.active),
            };
            ctx.copy_text(text);
            self.toast("Copied");
        }
    }

    fn follow_note_link(&mut self, link: crate::note_link::NoteLink, previous: Option<NoteLocation>) {
        let result = link.workspace.as_deref().map_or(Ok(()), |workspace| self.open_workspace(workspace));
        if let Err(error) = result {
            self.toast(error);
        } else if let Some(note) = self.store.note(&link.id) {
            self.collection = Collection::for_note(note);
            self.search.clear();
            self.activate_note(link.id);
            self.record_note_visit(previous);
        } else {
            self.toast("Note not found.");
        }
    }

    fn lock_selected(&mut self) {
        if let Some(id) = self.selected.clone() {
            if let Some(note) = self.store.note_mut(&id) {
                if note.encrypted {
                    if !note.body.is_empty() {
                        let password = self.passwords.get(&id).cloned();
                        if let Some(pw) = password {
                            if note.seal(&pw).is_ok() {
                                self.toast("Note locked");
                                self.mark_dirty();
                            }
                        } else {
                            self.dialog = Some(Dialog::Unlock {
                                note_id: id,
                                password: String::new(),
                                error: "Enter the password first.".into(),
                            });
                        }
                    }
                } else {
                    self.dialog = Some(Dialog::CreatePassword {
                        note_id: id,
                        password: String::new(),
                        confirm: String::new(),
                        error: String::new(),
                    });
                }
            }
        }
    }

    fn check_attachments(&mut self, ctx: &egui::Context) {
        if !self.saving_enabled { return; }
        let scans: Vec<_> = self.attachment_scans.as_ref()
            .map(|(_, rx)| rx.try_iter().collect()).unwrap_or_default();
        let connected = self.store.settings.sync.connected;
        self.attachment_cleanup.lock().unwrap().retain(|(id, rev, _)| {
            self.store.note(id).is_some_and(|note| note.modified == *rev && !note.trashed)
        });
        for scan in scans {
            let Some(note) = self.store.note_mut(&scan.id) else { continue };
            if note.modified != scan.revision || note.attachments != scan.prior || note.trashed { continue; }
            let changed = note.attachments != scan.checked;
            note.attachments = scan.checked;
            if !scan.retired.is_empty() {
                if connected {
                    let mut cleanup = self.attachment_cleanup.lock().unwrap();
                    cleanup.retain(|(id, _, _)| id != &scan.id);
                    cleanup.push((scan.id, scan.revision, scan.retired));
                } else {
                    for entry in &scan.retired { note.attachments.remove(&entry.id); }
                    let paths = scan.retired.iter().map(|entry| entry.id.clone()).collect();
                    self.store.deleted.extend(scan.retired);
                    self.save_attachment_deletions(paths);
                }
            }
            if changed { self.mark_dirty(); }
        }

        let selection = self.selected_note().map(|note| (note.id.clone(), !note.encrypted || note.unlocked));
        if self.attachment_selection == selection { return; }
        let before = std::mem::replace(&mut self.attachment_selection, selection.clone());
        let snapshots: Vec<_> = before.iter().chain(selection.iter())
            .filter_map(|(id, _)| self.store.note(id))
            .filter(|note| !note.attachments.is_empty() && !note.trashed && (!note.encrypted || note.unlocked))
            .cloned().collect();
        if snapshots.is_empty() { return; }
        let (tx, _) = self.attachment_scans.get_or_insert_with(mpsc::channel);
        let tx = tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for note in snapshots {
                let _ = tx.send(crate::attachments::check(note, chrono::Utc::now()));
            }
            ctx.request_repaint();
        });
    }

    fn remove_local_attachments(paths: Vec<String>) {
        if paths.is_empty() { return; }
        let root = model::data_dir();
        std::thread::spawn(move || {
            for path in paths {
                if let Err(error) = crate::attachments::remove(&root, &path) {
                    eprintln!("Could not remove attachment {path}: {error}");
                }
            }
        });
    }

    fn save_attachment_deletions(&mut self, paths: Vec<String>) {
        self.mark_dirty();
        self.save_now();
        if !self.dirty { Self::remove_local_attachments(paths); }
    }

    fn delete_notes_with_attachments(&mut self, ids: &[String]) -> Result<(), String> {
        let _lock = if self.saving_enabled {
            let lock = model::lock_library().map_err(|error| error.to_string())?;
            self.merge_library_edits()?;
            self.refresh_unlocked_notes();
            Some(lock)
        } else { None };
        let mut next = self.store.clone();
        let mut paths = Vec::new();
        for id in ids {
            if let Some(note) = next.note(id).filter(|note| note.trashed) {
                paths.extend(note.attachments.keys().filter(|path| crate::attachments::owner(path) == Some(id.as_str())).cloned());
                next.remove_note(id);
            }
        }
        if self.saving_enabled {
            next.try_save()?;
            self.library_revision = Self::library_revision();
            Self::remove_local_attachments(paths);
        }
        self.store = next;
        self.note_sync_pending = true;
        self.ensure_selection();
        Ok(())
    }

    fn syncing_current_workspace(&self) -> bool {
        self.sync_workers.contains_key(&self.workspaces.active)
    }

    fn current_workspace_has_sync_error(&self) -> bool {
        !self.store.settings.sync.last_message.is_empty()
    }

    fn start_sync(&mut self, manual: bool, ctx: &egui::Context) {
        if self.syncing_current_workspace() || self.cloud_open.deleting.as_deref() == Some(&self.workspaces.active) {
            return;
        }
        let settings = &self.store.settings.sync;
        if !settings.connected {
            let message = format!("Connect {} first", settings.provider.label());
            self.prefs_open = true;
            self.prefs_tab = PrefTab::WorkspaceDetails;
            self.toast(message);
            return;
        }
        self.note_sync_pending = false;
        self.sync_attempts.insert(self.workspaces.active.clone(), Instant::now());
        if self.dirty {
            self.save_now();
            if self.dirty { return; }
        }
        self.spawn_workspace_sync(
            self.workspaces.current().clone(),
            Some(self.store.disk_copy()),
            self.store.settings.sync.clone(),
            self.attachment_cleanup.clone(),
            manual,
            ctx,
        );
    }

    fn spawn_workspace_sync(
        &mut self,
        workspace: model::Workspace,
        snapshot: Option<Store>,
        settings: model::SyncSettings,
        eligible: AttachmentCleanup,
        manual: bool,
        ctx: &egui::Context,
    ) {
        if self.cloud_open.deleting.as_deref() == Some(workspace.id.as_str()) { return; }
        let (tx, rx) = mpsc::channel();
        let mut cache = self.sync_caches.remove(&workspace.id).unwrap_or_default();
        self.sync_workers.insert(workspace.id.clone(), WorkspaceSync { done: rx, eligible: eligible.clone() });
        ctx.request_repaint_after(Duration::from_millis(100));
        let ctx = ctx.clone();
        let cleanup = eligible.lock().unwrap().clone();
        std::thread::spawn(move || {
            model::set_worker_workspace(&workspace.id);
            let result = (|| {
                let mut snapshot = match snapshot {
                    Some(snapshot) => snapshot,
                    None => {
                        let _lock = model::lock_library().map_err(|error| error.to_string())?;
                        Self::read_workspace_library(&model::store_path())?
                            .unwrap_or_else(|| Store::load_or_seed(false))
                    }

                };
                snapshot.settings.sync = settings;
                sync::sync(&mut snapshot, &workspace, manual, &mut cache, &cleanup, |request| {
                    eligible.lock().unwrap().contains(request)
                })?;
                Ok(snapshot)
            })();
            if result.is_err() { cache.invalidate_connection(); }
            if result.is_ok() {
                eligible.lock().unwrap().retain(|request| !cleanup.contains(request));
            }
            let _ = tx.send((cache, result));
            ctx.request_repaint();
        });
    }

    fn poll_cloud_sync(&mut self, ctx: &egui::Context) {
        let completed: Vec<_> = self.sync_workers.iter().filter_map(|(id, worker)| {
            let result = match worker.done.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Disconnected) => (
                    sync::SyncCache::default(),
                    Err("Cloud sync stopped unexpectedly.".to_owned()),
                ),
                Err(mpsc::TryRecvError::Empty) => return None,
            };
            Some((id.clone(), result))
        }).collect();

        for (id, (cache, result)) in completed {
            self.sync_workers.remove(&id);
            self.sync_caches.insert(id.clone(), cache);
            self.sync_attempts.insert(id.clone(), Instant::now());
            if id == self.workspaces.active {
                match result {
                    Ok(snapshot) => {
                        sync::merge_completed_sync(&mut self.store, snapshot);
                        self.mark_dirty();
                        self.ensure_selection();
                    }
                    Err(error) => {
                        self.store.settings.sync.last_message = error;
                        self.mark_dirty();
                    }
                }
            } else {
                let mut settings = model::load_workspace_sync_settings(&id);
                if let Err(error) = result.and_then(|snapshot| Self::save_inactive_sync(
                    &model::workspace_directory(&id).join("library.json"),
                    snapshot,
                    &mut settings,
                )) {
                    settings.last_message = error;
                }
                if settings.last_message.is_empty() {
                    self.inactive_sync_errors.remove(&id);
                } else {
                    self.inactive_sync_errors.insert(id.clone());
                }
                if let Err(error) = model::save_workspace_sync_settings(&id, &settings) {
                    eprintln!("Could not save workspace sync status: {error}");
                }
            }
        }
        if !self.sync_workers.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn read_workspace_library(path: &Path) -> Result<Option<Store>, String> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some)
                .map_err(|error| format!("Could not open this workspace: {error}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("Could not open this workspace: {error}")),
        }
    }

    fn save_inactive_sync(path: &Path, snapshot: Store, settings: &mut model::SyncSettings) -> Result<(), String> {
        let _lock = model::lock_library().map_err(|error| error.to_string())?;
        let mut store = Self::read_workspace_library(path)?.unwrap_or_default();
        sync::merge_completed_sync(&mut store, snapshot);
        store.try_save_to(path)?;
        settings.last_sync = store.settings.sync.last_sync;
        settings.last_message = store.settings.sync.last_message;
        Ok(())
    }

    fn sync_inactive_workspaces(&mut self, ctx: &egui::Context) {
        if self.workspaces.entries.len() < 2 { return; }
        ctx.request_repaint_after(Duration::from_secs(2));
        if self.sync_workers.keys().any(|id| id != &self.workspaces.active) { return; }
        if self.background_check.is_some_and(|last| last.elapsed() < Duration::from_secs(2)) { return; }
        self.background_check = Some(Instant::now());

        let next = self.workspaces.entries.iter().filter(|entry| entry.id != self.workspaces.active)
            .find_map(|workspace| {
                let settings = model::load_workspace_sync_settings(&workspace.id);
                let due = self.sync_attempts.get(&workspace.id)
                    .is_none_or(|last| last.elapsed() >= Duration::from_secs(settings.interval_secs.max(15)));
                (settings.connected && settings.auto_sync && due).then(|| (workspace.clone(), settings))
            });
        if let Some((workspace, settings)) = next {
            self.spawn_workspace_sync(workspace, None, settings, Default::default(), false, ctx);
        }
    }

    fn begin_cloud_connect(&mut self) {
        if self.cloud_connect.is_some() || self.cloud_open.job.is_some() {
            return;
        }
        let settings = self.store.settings.sync.clone();
        let workspace = self.workspaces.active.clone();
        let keys = self.s3_keys.clone();
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cloud_connect = Some(CloudJob { done: rx, cancelled: cancelled.clone() });
        if settings.provider == SyncProvider::Dropbox {
            self.store.settings.sync.last_message.clear();
        }
        std::thread::spawn(move || {
            let _ = tx.send(sync::connect(&settings, &workspace, keys, &cancelled));
        });
    }

    fn poll_cloud_connect(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.cloud_connect else { return };
        let result = match job.done.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Disconnected) => Err("Cloud sign-in stopped unexpectedly.".to_owned()),
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
        };
        let cancelled = job.cancelled.load(Ordering::Relaxed);
        self.cloud_connect = None;
        if cancelled { return; }
        let result = result.and_then(|(connection, token)| {
            if let Some(token) = token {
                crate::dropbox::save_token(&self.workspaces.active, token.as_bytes())?;
            }
            Ok(connection)
        });
        match result {
            Ok(connection) => {
                self.s3_keys = crate::s3::Keys::default();
                self.store.settings.sync.connected = true;
                self.store.settings.sync.account = connection.account;
                self.store.settings.sync.last_message.clear();
                self.mark_dirty();
                self.start_sync(false, ctx);
            }
            Err(err) => {
                self.store.settings.sync.last_message = err.clone();
                self.toast(err);
            }
        }
    }

    fn open_export(&mut self) {
        self.export_open = true;
    }

    fn do_export(&mut self, format: ExportFormat) {
        let note = match self.selected_note() {
            Some(n) => n.clone(),
            None => return,
        };
        // The picture export renders the note through the window and crops
        // the pixels, so it is driven from update() instead of this writer.
        if format == ExportFormat::Jpg {
            let name = sanitise(&note.title());
            let chosen = rfd::FileDialog::new()
                .set_file_name(format!("{name}.jpg"))
                .add_filter("JPEG picture", &["jpg", "jpeg"])
                .save_file();
            if let Some(path) = chosen {
                self.photo = Some(PhotoExport {
                    path,
                    frame: 0,
                    requested: false,
                });
                self.export_open = false;
            }
            return;
        }
        let name = sanitise(&note.title());
        let ext = format.extension();
        let chosen = rfd::FileDialog::new()
            .set_file_name(format!("{name}.{ext}"))
            .add_filter(format.label(), &[ext])
            .save_file();
        if let Some(path) = chosen {
            match export::export_note(&note, format, &path) {
                Ok(()) => {
                    self.toast(format!("Exported {}", path.display()));
                    self.export_open = false;
                }
                Err(err) => self.toast(format!("Export failed: {err}")),
            }
        }
    }

    fn do_backup(&mut self) {
        let chosen = rfd::FileDialog::new()
            .set_file_name("Boar Note Backup.zip")
            .add_filter("Boar Note backup", &["zip"])
            .save_file();
        if let Some(path) = chosen {
            match export::backup_store(&self.store, &path) {
                Ok(()) => self.toast("Backup saved"),
                Err(err) => self.toast(format!("Backup failed: {err}")),
            }
        }
    }

    fn export_workspace(&mut self) {
        let workspace = self.workspaces.current().clone();
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{}.workspace.zip", sanitise(&workspace.name)))
            .add_filter("Boar Note workspace", &["zip"]).save_file() else { return };
        match export::backup_workspace(&self.store, &path, &workspace) {
            Ok(()) => self.toast("Workspace exported"),
            Err(error) => self.toast(format!("Could not export workspace: {error}")),
        }
    }

    fn import_workspace(&mut self, path: &Path) -> Result<(), String> {
        let _lock = model::lock_library().map_err(|error| error.to_string())?;
        let root = model::workspace_directory(model::DEFAULT_WORKSPACE).join("workspaces");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let stage = tempfile::tempdir_in(&root).map_err(|error| error.to_string())?;
        let mut workspace = export::unpack_workspace(path, stage.path()).map_err(|error| error.to_string())?;
        let mut registry = model::Workspaces::try_load()?;
        if registry.entries.iter().any(|entry| entry.id == workspace.id ||
            entry.name.trim().to_lowercase() == workspace.name.to_lowercase())
        {
            return Err(format!("Workspace “{}” already exists.", workspace.name));
        }
        workspace.id = model::new_workspace_id();
        let destination = model::workspace_directory(&workspace.id);
        std::fs::rename(stage.path(), &destination).map_err(|error| error.to_string())?;
        registry.entries.push(workspace);
        if let Err(error) = registry.save() {
            let _ = std::fs::remove_dir_all(&destination);
            return Err(error);
        }
        self.workspaces = registry;
        Ok(())
    }

    fn import_picker() -> rfd::FileDialog {
        rfd::FileDialog::new()
            .set_title("Import Notes or Backup")
            .add_filter("Notes and backups", IMPORT_EXTENSIONS)
            .add_filter("Markdown or text", &["md", "markdown", "txt"])
            .add_filter("HTML document", &["html", "htm"])
            .add_filter("Boar Note backup", &["zip"])
    }

    fn do_import(&mut self) {
        #[cfg(target_os = "linux")]
        self.import_dialog.get_or_insert_with(|| ImportDialog { focus_path: true, ..Default::default() });

        #[cfg(not(target_os = "linux"))]
        if let Some(paths) = Self::import_picker().pick_files() {
            self.import_paths(paths);
        }
    }

    fn import_paths(&mut self, paths: Vec<PathBuf>) {
        let (archives, documents): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| {
            path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        });
        for path in archives {
            let restored = (|| {
                let _lock = model::lock_library().map_err(|error| error.to_string())?;
                self.merge_library_edits()?;
                let restored = export::restore_store(&self.store, &path).map_err(|error| error.to_string())?;
                restored.try_save()?;
                self.library_revision = Self::library_revision();
                Ok::<_, String>(restored)
            })();
            match restored {
                Ok(restored) => {
                    self.store = restored;
                    Self::remove_local_attachments(self.store.deleted.iter()
                        .filter(|item| crate::attachments::owner(&item.id).is_some())
                        .map(|item| item.id.clone()).collect());
                    if self.selected.as_deref().is_none_or(|id| self.store.note(id).is_none()) {
                        self.selected = self.store.notes.iter().find(|note| !note.trashed && !note.archived)
                            .map(|note| note.id.clone());
                    }
                    self.collection = Collection::All;
                    self.toast("Backup imported");
                }
                Err(error) => self.toast(format!("Could not import {}: {error}", path.display())),
            }
        }
        let mut first_import = None;
        let mut count = 0;
        let mut failure = None;
        for path in documents {
            match export::import_file(&path) {
                Ok(note) => {
                    first_import.get_or_insert_with(|| note.id.clone());
                    self.store.notes.push(note);
                    count += 1;
                }
                Err(error) => {
                    failure.get_or_insert_with(|| format!("Could not import {}: {error}",
                        path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()));
                }
            }
        }
        if let Some(id) = first_import {
            self.selected = Some(id);
            self.collection = Collection::All;
            self.search.clear();
            self.mark_dirty();
        }
        match failure {
            Some(error) if count > 0 => self.toast(format!("Imported {count}. {error}")),
            Some(error) => self.toast(error),
            None if count > 0 => self.toast(format!("Imported {count} note{}", if count == 1 { "" } else { "s" })),
            None => {}
        }
    }

    #[cfg(target_os = "linux")]
    fn import_path(input: &str) -> Result<PathBuf, String> {
        let input = input.trim();
        let path = if let Some(relative) = input.strip_prefix("~/") {
            directories::BaseDirs::new().ok_or("Could not find your home directory.")?
                .home_dir().join(relative)
        } else if input.starts_with("file://") {
            url::Url::parse(input).ok().and_then(|url| url.to_file_path().ok())
                .ok_or("Enter a local file path.")?
        } else {
            PathBuf::from(input)
        };
        let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
        if !IMPORT_EXTENSIONS.iter().any(|ext| ext.eq_ignore_ascii_case(extension)) {
            return Err("Choose an HTML, Markdown or text file, or a Boar Note ZIP backup.".into());
        }
        if !path.is_file() {
            return Err("Could not find a file at that path.".into());
        }
        Ok(path)
    }

    #[cfg(target_os = "linux")]
    fn show_import_dialog(&mut self, ctx: &egui::Context, p: &Palette, frame: &eframe::Frame) {
        let Some(mut dialog) = self.import_dialog.take() else { return };
        if let Some(picker) = &dialog.picker {
            match picker.try_recv() {
                Ok(Some(paths)) if !paths.is_empty() => {
                    self.import_paths(paths);
                    return;
                }
                Ok(_) => {
                    dialog.picker = None;
                    dialog.focus_path = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    dialog.picker = None;
                    dialog.focus_path = true;
                    dialog.error = "The file chooser closed unexpectedly.".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        let waiting = dialog.picker.is_some();
        let mut browse = false;
        let mut submit = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::new("import-notes"))
            .frame(theme::dialog_frame(ctx, p))
            .show(ctx, |ui| {
                ui.set_width(466.0);
                dialog_title(ui, p, "Import notes or backup", "HTML, Markdown, plain text, or a Boar Note ZIP backup.");
                ui.add_enabled_ui(!waiting, |ui| {
                    let label = ui.label("File path");
                    let field = ui.add(TextEdit::singleline(&mut dialog.path)
                        .hint_text("/home/…/document.html")
                        .margin(Margin::symmetric(10, 7))
                        .desired_width(f32::INFINITY)).labelled_by(label.id);
                    if std::mem::take(&mut dialog.focus_path) {
                        field.request_focus();
                    }
                    if field.changed() { dialog.error.clear(); }
                    if !dialog.error.is_empty() {
                        ui.colored_label(ui.visuals().error_fg_color, &dialog.error);
                    }
                    ui.horizontal(|ui| {
                        browse = ui.button("Browse").clicked();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            submit = ui.add_enabled(!dialog.path.trim().is_empty(), settings_primary(p, "Import")).clicked();
                            cancel = ui.button("Cancel").clicked();
                        });
                    });
                    submit |= field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                });
                if waiting { ui.spinner(); }
            });

        if waiting {
            self.import_dialog = Some(dialog);
            return;
        }
        if cancel || modal.should_close() { return; }
        if submit {
            match Self::import_path(&dialog.path) {
                Ok(path) => {
                    self.import_paths(vec![path]);
                    return;
                }
                Err(error) => {
                    dialog.error = error;
                    dialog.focus_path = true;
                }
            }
        }
        if browse {
            let picker = Self::import_picker().set_parent(frame);
            let (send, receive) = mpsc::channel();
            dialog.picker = Some(receive);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = send.send(picker.pick_files());
                ctx.request_repaint();
            });
        }
        self.import_dialog = Some(dialog);
    }

    fn attach_file(&mut self) {
        if self.selected_note().is_some_and(Note::is_read_only) {
            self.toast("This note is read-only");
            return;
        }
        let Some(paths) = rfd::FileDialog::new().pick_files() else {
            return;
        };
        let Some(id) = self.selected.clone() else {
            return;
        };
        let mut snippets = String::new();
        let mut attached = Vec::new();
        for path in paths {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("attachment");
            let ext = path.extension().and_then(|ext| ext.to_str()).unwrap_or("").to_ascii_lowercase();
            let suffix = if name.ends_with(".excalidraw.png") {
                "excalidraw.png"
            } else if !ext.is_empty() && ext.bytes().all(|c| c.is_ascii_alphanumeric()) {
                ext.as_str()
            } else { "bin" };
            let result = crate::attachments::import(&model::data_dir(), &path, &id, suffix);
            let target = match result {
                Ok(target) => target,
                Err(error) => { self.toast(format!("Could not attach {name}: {error}")); continue; }
            };
            attached.push(target.clone());
            if matches!(
                ext.as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
            ) {
                snippets.push_str(&format!("\n![]({target})\n"));
            } else {
                snippets.push_str(&format!("\n[{name}]({target})\n"));
            }
        }
        if snippets.is_empty() { return; }
        if let Some(note) = self.store.note_mut(&id) {
            note.attachments.extend(attached.into_iter().map(|path| (path, Default::default())));
            let cursor = self.folds_by_note.get(&id).map_or(self.last_cursor.0, |folds| {
                crate::fold::project(&note.body, folds).full_char(self.last_cursor.0)
            });
            let at = char_to_byte(&note.body, cursor);
            note.body.insert_str(at, &snippets);
            note.touch();
            self.mark_dirty();
            self.toast("Attachment added");
        }
    }

    #[cfg(feature = "excalidraw")]
    fn open_drawing(&mut self, source: Option<String>) -> Result<(), String> {
        if self.drawing.is_some() {
            return Err("Return to the note with the open drawing first.".into());
        }
        let note = self.selected_note().ok_or("Select a note first.")?;
        if note.encrypted || note.trashed || note.is_read_only() {
            return Err("This note cannot be used to edit a drawing.".into());
        }
        let canvas = note.standalone_drawing_path();
        let standalone = canvas.is_some();
        if !standalone && self.suspended_drawing.is_some() {
            return Err("Return to the note with the open drawing first.".into());
        }
        let source = if let Some(path) = canvas {
            (!path.is_empty()).then(|| path.to_owned())
        } else {
            source
        };
        let cursor = self.folds_by_note.get(&note.id).map_or(self.last_cursor.0, |folds| {
            crate::fold::project(&note.body, folds).full_char(self.last_cursor.0)
        });
        let root = model::data_dir();
        let input = source.as_deref().map(|path| {
            if crate::attachments::owner(path) != Some(note.id.as_str())
                || !path.ends_with(crate::drawing::SUFFIX) || !note.attachments.contains_key(path)
            {
                return Err("Invalid drawing attachment.".into());
            }
            let size = crate::attachments::size(&root, path).map_err(|error| error.to_string())?;
            if size == 0 || size > crate::drawing::MAX_BYTES as u64 {
                return Err("This drawing is missing or is too large.".into());
            }
            std::fs::read(root.join(path)).map_err(|error| error.to_string())
        }).transpose()?;
        self.drawing = Some(crate::drawing::Drawing::new(
            self.workspaces.active.clone(), note.id.clone(), source, input, standalone, (cursor, note.modified),
        ));
        Ok(())
    }

    #[cfg(feature = "excalidraw")]
    fn save_drawing(&mut self, drawing: &mut crate::drawing::Drawing, message: &str) -> Result<(), String> {
        use std::io::Write;
        let note = self.store.note_mut(&drawing.note)
            .filter(|note| self.workspaces.active == drawing.workspace
                && !note.trashed && !note.encrypted && !note.is_read_only())
            .ok_or("Return to the original workspace and make sure the note is editable.")?;
        let previous = drawing.source.as_deref().unwrap_or("");
        if (drawing.standalone && note.standalone_drawing_path() != Some(previous))
            || (!drawing.standalone && !previous.is_empty() && !note.body.contains(&format!("]({previous})")))
        {
            return Err("This drawing changed while it was open.".into());
        }
        let path = if drawing.standalone && message == "empty" {
            None
        } else {
            let png = crate::drawing::decode_png(message)?;
            let mut file = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
            file.write_all(&png).map_err(|error| error.to_string())?;
            let path = crate::attachments::import(&model::data_dir(), file.path(), &note.id, crate::drawing::SUFFIX)?;
            note.attachments.insert(path.clone(), Default::default());
            Some(path)
        };
        let target = path.as_deref().unwrap_or("");
        if drawing.standalone {
            note.body = note.body.replace(&format!("![Drawing canvas]({previous})"), &format!("![Drawing canvas]({target})"));
        } else if drawing.source.is_some() {
            note.body = note.body.replace(&format!("]({previous})"), &format!("]({target})"));
        } else {
            let (cursor, revision) = drawing.insertion;
            let at = if revision == note.modified { char_to_byte(&note.body, cursor) } else { note.body.len() };
            note.body.insert_str(at, &format!("\n\n![Excalidraw drawing]({target})\n\n"));
        }
        drawing.source = path;
        note.touch();
        self.mark_dirty();
        Ok(())
    }

    #[cfg(feature = "excalidraw")]
    fn create_drawing_note(&mut self) {
        self.create_note();
        if let Some(note) = self.selected_note_mut() {
            note.body = crate::drawing::EMPTY_NOTE.into();
        }
        self.focus_editor = false;
    }

    #[cfg(feature = "excalidraw")]
    fn request_new_drawing(&mut self, ctx: &egui::Context) -> Result<(), String> {
        use crate::drawing::{DrawingAfter, Exit};
        if let Some(drawing) = self.drawing.as_mut().filter(|drawing| drawing.standalone) {
            drawing.exit_after_save(Exit::NewDrawing);
            return Ok(());
        }
        self.request_drawing_exit(DrawingAfter::NewDrawing, ctx)
    }

    #[cfg(feature = "excalidraw")]
    fn request_drawing_exit(&mut self, after: crate::drawing::DrawingAfter, ctx: &egui::Context) -> Result<(), String> {
        use crate::drawing::DrawingPrompt;
        if self.drawing.is_none() {
            self.drawing = self.suspended_drawing.take();
        }
        let Some(drawing) = &self.drawing else {
            self.finish_drawing_exit(after, ctx);
            return Ok(());
        };
        if drawing.prompt.is_some() { return Ok(()); }
        if !drawing.dirty && !drawing.failed && !drawing.standalone {
            self.finish_drawing_exit(after, ctx);
            return Ok(());
        }
        let id = drawing.note.clone();
        let workspace = drawing.workspace.clone();
        let previous = self.note_location();
        if !self.open_workspace_with_note(&workspace, Some(&id))? {
            return Err("The note with the open drawing is unavailable.".into());
        }
        self.collection = Collection::All;
        self.search.clear();
        self.note_selection = None;
        self.activate_note(id);
        self.record_note_visit(previous);
        if let Some(drawing) = &mut self.drawing {
            drawing.prompt = Some(DrawingPrompt::Reveal(after));
        }
        ctx.request_repaint();
        Ok(())
    }

    #[cfg(feature = "excalidraw")]
    fn finish_drawing_exit(&mut self, after: crate::drawing::DrawingAfter, ctx: &egui::Context) {
        use crate::drawing::DrawingAfter;
        if let Some(drawing) = self.drawing.take() { drawing.focus_note(); }
        match after {
            DrawingAfter::Note => {}
            DrawingAfter::NewDrawing => self.create_drawing_note(),
            DrawingAfter::App => {
                if self.suspended_drawing.is_some() {
                    if let Err(error) = self.request_drawing_exit(after, ctx) { self.toast(error); }
                    return;
                }
                if self.dirty { self.save_now(); }
                if !self.dirty || !self.saving_enabled {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        ctx.request_repaint();
    }

    #[cfg(feature = "excalidraw")]
    fn confirm_drawing_exit(&mut self, ctx: &egui::Context) {
        use crate::drawing::DrawingPrompt;
        let Some(drawing) = &mut self.drawing else { return; };
        let after = match drawing.prompt {
            Some(DrawingPrompt::Reveal(after)) => {
                // Present the selected canvas before blocking for the native dialog.
                drawing.prompt = Some(DrawingPrompt::Confirm(after));
                ctx.request_repaint();
                return;
            }
            Some(DrawingPrompt::Confirm(after)) => after,
            _ => return,
        };
        const SAVE: &str = "Save";
        const DISCARD: &str = "Discard";
        const CANCEL: &str = "Cancel";
        const MESSAGE: &str = "Save the changes to this drawing?";
        #[cfg(target_os = "macos")]
        let choice = {
            let result = rfd::MessageDialog::new()
                .set_title("Unsaved drawing")
                .set_description(MESSAGE)
                .set_buttons(rfd::MessageButtons::YesNoCancelCustom(
                    SAVE.into(), DISCARD.into(), CANCEL.into(),
                )).show();
            match result {
                rfd::MessageDialogResult::Custom(label) if label == SAVE => SAVE,
                rfd::MessageDialogResult::Custom(label) if label == DISCARD => DISCARD,
                _ => CANCEL,
            }
        };
        #[cfg(not(target_os = "macos"))]
        let choice = {
            let modal = egui::Modal::new(egui::Id::new("unsaved-drawing")).show(ctx, |ui| {
                ui.heading("Unsaved drawing");
                ui.label(MESSAGE);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    [SAVE, DISCARD, CANCEL].into_iter().find(|label| ui.button(*label).clicked())
                }).inner
            });
            let Some(choice) = modal.inner.or_else(|| modal.should_close().then_some(CANCEL)) else { return; };
            choice
        };
        drawing.prompt = None;
        match choice {
            SAVE => match drawing.request_save() {
                Ok(()) => drawing.prompt = Some(DrawingPrompt::Saving(after)),
                Err(error) => self.toast(format!("Could not save the drawing: {error}")),
            },
            DISCARD => self.finish_drawing_exit(after, ctx),
            _ => {}
        }
        ctx.request_repaint();
    }

    #[cfg(feature = "excalidraw")]
    fn route_drawing_for_selection(&mut self, show_standalone: bool) {
        if show_standalone && self.suspended_drawing.is_none()
            && self.drawing.as_ref().is_some_and(|drawing| !drawing.standalone
                && drawing.prompt.is_none()
                && (self.selected.as_ref() != Some(&drawing.note) || self.workspaces.active != drawing.workspace))
        {
            if let Some(drawing) = self.drawing.take() {
                drawing.hide();
                self.suspended_drawing = Some(drawing);
            }
        } else if !show_standalone && self.drawing.is_none() {
            self.drawing = self.suspended_drawing.take();
        }
    }

    #[cfg(feature = "excalidraw")]
    fn poll_suspended_drawing(&mut self) {
        let Some(message) = self.suspended_drawing.as_ref().and_then(crate::drawing::Drawing::message) else { return; };
        if matches!(message.as_str(), "drag-window" | "paste") { return; }
        let Some(mut drawing) = self.suspended_drawing.take() else { return; };
        if message == "close" {
            if !drawing.dirty && !drawing.failed { return; }
            drawing.prompt = Some(crate::drawing::DrawingPrompt::Reveal(crate::drawing::DrawingAfter::Note));
        } else if matches!(message.as_str(), "dirty" | "clean") {
            drawing.dirty = message == "dirty";
        } else if message == "save-error" {
            drawing.failed = true;
        } else {
            match self.save_drawing(&mut drawing, &message) {
                Ok(()) => {
                    self.toast("Drawing saved");
                    return;
                }
                Err(error) => {
                    drawing.failed = true;
                    drawing.save_failed(&error);
                }
            }
        }
        self.suspended_drawing = Some(drawing);
    }

    #[cfg(feature = "excalidraw")]
    fn drawing_panel(&mut self, ctx: &egui::Context, frame: &eframe::Frame, palette: &Palette) -> bool {
        #[cfg(target_os = "linux")]
        if gtk::is_initialized() {
            while gtk::events_pending() { gtk::main_iteration_do(false); }
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        use crate::drawing::{DrawingAfter, DrawingPrompt, Exit};
        self.poll_suspended_drawing();
        let mut revealed_draft = false;
        if ctx.input(|input| input.viewport().close_requested()) {
            if self.drawing.is_none() && self.suspended_drawing.is_none() { return false; }
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if let Some(drawing) = self.drawing.as_mut().filter(|drawing| drawing.standalone && !drawing.failed) {
                drawing.exit_after_save(Exit::App);
            } else if let Err(error) = self.request_drawing_exit(DrawingAfter::App, ctx) {
                self.toast(error);
            }
            if self.drawing.is_none() { return false; }
        }
        if let Some(message) = self.drawing.as_ref().and_then(crate::drawing::Drawing::message) {
            ctx.request_repaint();
            if message == "flushed" {
                if let Some(exit) = self.drawing.as_mut().and_then(|drawing| drawing.exit.take()) {
                    match exit {
                        Exit::Note => {
                            if let Some(drawing) = self.drawing.take() { drawing.focus_note(); }
                        }
                        Exit::NewDrawing => {
                            self.drawing = self.suspended_drawing.take();
                            self.apply_action(Action::NewDrawing, ctx);
                            revealed_draft = true;
                        }
                        Exit::Workspace(id) => {
                            self.drawing = None;
                            self.apply_action(Action::OpenWorkspace(id), ctx);
                        }
                        Exit::App => {
                            self.finish_drawing_exit(DrawingAfter::App, ctx);
                            if self.drawing.is_none() { return false; }
                            revealed_draft = true;
                        }
                    }
                }
            } else if message == "drag-window" {
                if cfg!(target_os = "macos") {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            } else if message == "paste" {
                #[cfg(target_os = "macos")]
                if let Some(drawing) = &self.drawing {
                    drawing.perform_clipboard_action(objc2::sel!(paste:));
                }
            } else if matches!(message.as_str(), "dirty" | "clean") {
                if let Some(drawing) = &mut self.drawing { drawing.dirty = message == "dirty"; }
            } else if message == "save-error" {
                if let Some(drawing) = &mut self.drawing {
                    drawing.failed = true;
                    drawing.prompt = None;
                    if let Some(exit) = drawing.exit.take() {
                        if matches!(exit, Exit::App) {
                            drawing.prompt = Some(DrawingPrompt::Reveal(DrawingAfter::App));
                        }
                        let id = drawing.note.clone();
                        self.activate_note(id);
                    }
                }
            } else if message == "close" {
                if let Err(error) = self.request_drawing_exit(DrawingAfter::Note, ctx) { self.toast(error); }
            } else if let Some(mut drawing) = self.drawing.take() {
                match self.save_drawing(&mut drawing, &message) {
                    Ok(()) => {
                        let after = match drawing.prompt.take() {
                            Some(DrawingPrompt::Saving(after)) => after,
                            _ => DrawingAfter::Note,
                        };
                        if drawing.standalone {
                            drawing.failed = false;
                            drawing.saved();
                            if after == DrawingAfter::App { drawing.exit_after_save(Exit::App); }
                            self.drawing = Some(drawing);
                        } else {
                            self.drawing = Some(drawing);
                            self.finish_drawing_exit(after, ctx);
                            if after == DrawingAfter::App && self.drawing.is_none() { return false; }
                            self.toast("Drawing saved");
                        }
                    }
                    Err(error) => {
                        drawing.failed = true;
                        drawing.prompt = None;
                        drawing.save_failed(&error);
                        if drawing.exit.take().is_some() {
                            self.activate_note(drawing.note.clone());
                        }
                        self.drawing = Some(drawing);
                    }
                }
            }
        }
        let failed_key = egui::Id::new("drawing-load-failed");
        let failed = ctx.data(|data| data.get_temp::<String>(failed_key));
        if failed.is_some() && self.selected != failed {
            ctx.data_mut(|data| data.remove::<String>(failed_key));
        }
        let show_standalone = (failed.is_none() || self.selected != failed)
            && self.selected_note().is_some_and(|note| !note.encrypted && !note.trashed && !note.is_read_only()
                && note.standalone_drawing_path()
                    .is_some_and(|path| path.is_empty() || crate::attachments::resolve(path).is_file()));
        self.route_drawing_for_selection(show_standalone);
        if self.drawing.is_none() && show_standalone {
            if let Err(error) = self.open_drawing(None) {
                if let Some(id) = self.selected.clone() { ctx.data_mut(|data| data.insert_temp(failed_key, id)); }
                self.toast(error);
            }
        }
        let Some(drawing) = &mut self.drawing else { return false; };
        if drawing.workspace != self.workspaces.active || self.selected.as_ref() != Some(&drawing.note) {
            drawing.hide();
            if drawing.standalone && drawing.exit.is_none() {
                drawing.exit_after_save(Exit::Note);
                ctx.request_repaint();
            }
            return false;
        }
        let hidden = self.prefs_open || self.export_open || self.quick_open || self.dialog.is_some()
            || (ctx.any_popup_open() && !note_list_menu_avoids_canvas(ctx, ctx.available_rect().left()));
        let overlay_prompt = !cfg!(target_os = "macos")
            && matches!(drawing.prompt, Some(DrawingPrompt::Confirm(_)));
        let result = egui::CentralPanel::default().frame(Frame::none().fill(palette.bg)).show(ctx, |ui| {
            if hidden || overlay_prompt {
                drawing.hide();
                return Ok(());
            }
            drawing.show(frame, ctx, ui.available_rect_before_wrap(), palette.dark)
        }).inner;
        if let Err(error) = result {
            ctx.data_mut(|data| data.insert_temp(failed_key, drawing.note.clone()));
            self.drawing = None;
            self.toast(format!("Could not open Excalidraw: {error}"));
        } else if !hidden && !revealed_draft {
            self.confirm_drawing_exit(ctx);
        }
        true
    }

    fn rename_tag(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = markdown::normalize_tag(new);
        if new.is_empty() || new.contains(' ') || new.starts_with('#') {
            return Err("Use a single tag word, with slashes for nesting.".to_string());
        }
        let old_lower = old.to_lowercase();
        for note in &mut self.store.notes {
            if note.is_imported_html() || (note.encrypted && note.body.is_empty()) {
                continue;
            }
            note.body = replace_tag(&note.body, &old_lower, &new);
        }
        self.mark_dirty();
        Ok(())
    }

    fn delete_tag(&mut self, tag: &str) {
        let lower = tag.to_lowercase();
        for note in &mut self.store.notes {
            if note.is_imported_html() || (note.encrypted && note.body.is_empty()) {
                continue;
            }
            note.body = remove_tag(&note.body, &lower);
        }
        if self.collection == Collection::Tag(tag.to_string()) {
            self.collection = Collection::All;
        }
        self.mark_dirty();
        self.toast(format!("#{tag} removed"));
    }
}

fn char_to_byte(text: &str, idx: usize) -> usize {
    text.char_indices()
        .nth(idx)
        .map(|(i, _)| i)
        .unwrap_or(text.len())
}

fn replace_tag(body: &str, old_lower: &str, new: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(pos) = rest.find('#') {
        out.push_str(&rest[..pos]);
        if let Some((tag, end)) = markdown::scan_tag_at(rest, pos) {
            let lower = tag.to_lowercase();
            if lower == old_lower {
                out.push('#');
                out.push_str(new);
            } else if lower.starts_with(&format!("{old_lower}/")) {
                let wanted = old_lower.chars().count();
                let cut = tag
                    .char_indices()
                    .nth(wanted)
                    .map(|(i, _)| i)
                    .unwrap_or(tag.len());
                if tag.is_char_boundary(cut) {
                    out.push('#');
                    out.push_str(new);
                    out.push_str(&tag[cut..]);
                } else {
                    out.push('#');
                    out.push_str(new);
                }
            } else {
                out.push_str(&rest[pos..end]);
            }
            rest = &rest[end..];
        } else {
            out.push('#');
            rest = &rest[pos + 1..];
        }
    }
    out.push_str(rest);
    out
}

fn remove_tag(body: &str, tag_lower: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(pos) = rest.find('#') {
        out.push_str(&rest[..pos]);
        if let Some((tag, end)) = markdown::scan_tag_at(rest, pos) {
            if tag.to_lowercase() == tag_lower
                || tag.to_lowercase().starts_with(&format!("{tag_lower}/"))
            {
                // skip the tag and one following space
                let after = &rest[end..];
                let skip = after.len() - after.trim_start_matches(' ').len();
                rest = &after[skip..];
            } else {
                out.push_str(&rest[pos..end]);
                rest = &rest[end..];
            }
        } else {
            out.push('#');
            rest = &rest[pos + 1..];
        }
    }
    out.push_str(rest);
    out
}

fn sanitise(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect();
    let s = s.trim().to_string();
    if s.is_empty() {
        "Untitled".to_string()
    } else {
        model::truncate_chars(&s, 80)
    }
}

pub(crate) fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    crate::emoji::install_fonts(&mut fonts);
    let default_sans = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let default_mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let sans_paths: &[&str] = if cfg!(target_os = "macos") {
        &[
            // The system face: San Francisco, as in the original's Mac look.
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Supplemental/Helvetica.ttf",
            "/Library/Fonts/Arial.ttf",
        ]
    } else if cfg!(target_os = "windows") {
        &[
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
        ]
    } else {
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ]
    };
    let bold_paths: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/System/Library/Fonts/Supplemental/Helvetica Bold.ttf",
        ]
    } else if cfg!(target_os = "windows") {
        &[
            "C:\\Windows\\Fonts\\segoeuib.ttf",
            "C:\\Windows\\Fonts\\arialbd.ttf",
        ]
    } else {
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        ]
    };
    let serif_paths: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/System/Library/Fonts/Supplemental/Georgia.ttf",
            "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
        ]
    } else if cfg!(target_os = "windows") {
        &[
            "C:\\Windows\\Fonts\\georgia.ttf",
            "C:\\Windows\\Fonts\\times.ttf",
        ]
    } else {
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
        ]
    };
    let serif_bold_paths: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
            "/System/Library/Fonts/Supplemental/Times New Roman Bold.ttf",
        ]
    } else if cfg!(target_os = "windows") {
        &[
            "C:\\Windows\\Fonts\\georgiab.ttf",
            "C:\\Windows\\Fonts\\timesbd.ttf",
        ]
    } else {
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
        ]
    };

    let mut family = |name: &str, paths: &[&str], fallback: &Vec<String>| {
        if let Some((data, real_name)) = load_first(paths) {
            let tweak = egui::FontTweak {
                // egui scales to the ascender/descender span, not the
                // typographic em. Match the native control's optical size.
                scale: if name.starts_with("Sans") { 1.10 } else if name == "Mono" { 1.12 } else { 1.0 },
                ..Default::default()
            };
            fonts.font_data.insert(
                format!("{name}-data"),
                std::sync::Arc::new(egui::FontData::from_owned(data).tweak(tweak)),
            );
            let mut list = vec![format!("{name}-data")];
            list.extend(fallback.iter().cloned());
            let _ = real_name;
            fonts.families.insert(FontFamily::Name(name.into()), list);
            true
        } else {
            fonts
                .families
                .insert(FontFamily::Name(name.into()), fallback.clone());
            false
        }
    };
    let sans_loaded = family("Sans", sans_paths, &default_sans);
    family("SansBold", bold_paths, &default_sans);
    family("Serif", serif_paths, &default_sans);
    family("SerifBold", serif_bold_paths, &default_sans);
    let mono_paths: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/System/Library/Fonts/SFNSMono.ttf",
            "/System/Library/Fonts/Menlo.ttc",
        ]
    } else {
        &[]
    };
    let mono_loaded = family("Mono", mono_paths, &default_mono);
    fonts
        .families
        .entry(FontFamily::Name("Mono".into()))
        .or_insert_with(|| default_mono.clone());
    if sans_loaded {
        // The whole interface follows the system face on this platform.
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "Sans-data".into());
        }
    }
    if mono_loaded {
        if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
            list.insert(0, "Mono-data".into());
        }
    }
    // The installed Avenir Next collection supplies Regular (7) and Demi Bold (2).
    #[cfg(target_os = "macos")]
    if let Ok(data) = std::fs::read("/System/Library/Fonts/Avenir Next.ttc") {
        for (family, index, scale) in [("Sans", 7, 1.08), ("SansBold", 2, 1.12)] {
            let name = format!("document-{family}");
            let mut font = egui::FontData::from_owned(data.clone()).tweak(egui::FontTweak {
                scale, ..Default::default()
            });
            font.index = index;
            fonts.font_data.insert(name.clone(), std::sync::Arc::new(font));
            fonts.families.get_mut(&FontFamily::Name(family.into())).unwrap().insert(0, name);
        }
    }
    ctx.set_fonts(fonts);
}

pub(crate) fn normalize_ime_commits(events: &mut Vec<egui::Event>, composing: &mut bool) {
    let mut normalized = Vec::with_capacity(events.len());
    for event in events.drain(..) {
        match &event {
            egui::Event::Ime(egui::ImeEvent::Preedit(text)) => *composing = !text.is_empty(),
            egui::Event::Ime(egui::ImeEvent::Commit(_)) => {
                // Character Viewer commits have no preedit; insert at the current cursor.
                if !*composing {
                    normalized.push(egui::Event::Ime(egui::ImeEvent::Enabled));
                }
                *composing = false;
            }
            egui::Event::Ime(egui::ImeEvent::Disabled) | egui::Event::WindowFocused(false) => {
                *composing = false;
            }
            _ => {}
        }
        normalized.push(event);
    }
    *events = normalized;
}

fn load_first(paths: &[&str]) -> Option<(Vec<u8>, String)> {
    for p in paths {
        if let Ok(data) = std::fs::read(p) {
            return Some((data, (*p).to_string()));
        }
    }
    None
}

#[cfg(target_os = "linux")]
impl BoarNoteApp {
    fn menu_shortcuts_available(&self) -> bool {
        self.import_dialog.is_none() && self.dialog.is_none() && !self.prefs_open
            && !self.quick_open && !self.export_open && !self.show_tag_editor
    }
}

impl eframe::App for BoarNoteApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        #[cfg(target_os = "linux")]
        if self.linux_menu.alt_released(input) && self.menu_shortcuts_available() {
            self.linux_menu.toggle(_ctx);
        }
        normalize_ime_commits(&mut input.events, &mut self.ime_composing);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx();
        let previous_selection = self.selected.clone();
        let previous_collection = self.collection.clone();
        if self.saving_enabled && self.last_library_check.elapsed() >= Duration::from_millis(250) {
            self.last_library_check = Instant::now();
            if let Err(error) = self.reload_library_edits() {
                eprintln!("Could not reload library edits: {error}");
            }
        }
        self.poll_cloud_open(ctx);
        #[cfg(target_os = "macos")]
        {
            if let Some(result) = crate::icloud::take_invitation() {
                match result {
                    Ok(()) => {
                        self.prefs_open = true;
                        self.prefs_tab = PrefTab::OpenCloud;
                        if self.cloud_open.job.is_none() {
                            self.cloud_open = CloudOpen::default();
                            self.cloud_open.settings.provider = SyncProvider::ICloud;
                            self.begin_cloud_discovery();
                        }
                    }
                    Err(error) => self.toast(error),
                }
            }
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        self.poll_cloud_connect(ctx);
        self.poll_cloud_sync(ctx);
        if self.saving_enabled { self.sync_inactive_workspaces(ctx); }
        let palette = self.palette(ctx);
        theme::apply_context(ctx, &palette, self.store.settings.font_size);
        if !self.initialised {
            self.initialised = true;
            #[cfg(target_os = "macos")]
            crate::icloud::install_invite_handler();
            self.ensure_selection();
            self.last_save = Instant::now();
            if self.saving_enabled {
                Self::remove_local_attachments(self.store.deleted.iter()
                    .filter(|item| crate::attachments::owner(&item.id).is_some())
                    .map(|item| item.id.clone()).collect());
            }
            #[cfg(target_os = "macos")]
            menu_mac::install(ctx);
        }

        if let Some(inbox) = &self.note_link_inbox {
            ctx.request_repaint_after(Duration::from_millis(250));
            if let Some(link) = inbox.take() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                self.follow_note_link(link, self.note_location());
            }
        }

        // A picture export in flight draws only the note page; when the
        // frame arrives it is cropped and saved as a JPEG.
        if self.shot.as_ref().is_some_and(|s| s.photo) {
            let mut shot = self.shot.take().expect("photo shot checked above");
            self.photo_shot_step(ctx, &palette, &mut shot);
            if !shot.finished {
                self.shot = Some(shot);
            }
            return;
        }
        if self.photo.is_some() {
            self.photo_step(ctx, &palette);
            return;
        }

        #[cfg(target_os = "linux")]
        let importing = self.import_dialog.is_some();
        #[cfg(not(target_os = "linux"))]
        let importing = false;
        #[cfg(target_os = "linux")]
        if self.menu_shortcuts_available() {
            let toggle = ctx.input_mut(|input| {
                let mut toggle = false;
                input.events.retain(|event| {
                    if let egui::Event::Key { key: egui::Key::F10, pressed: true, repeat, modifiers, .. } = event {
                        if modifiers.is_none() {
                            toggle |= !repeat;
                            return false;
                        }
                    }
                    true
                });
                toggle
            });
            if toggle { self.linux_menu.toggle(ctx); }
        }
        if !importing { self.global_shortcuts(ctx); }
        let mut actions: Vec<Action> = Vec::new();
        if !importing { self.note_history_mouse(ctx, &mut actions); }

        // The native menu bar feeds the same actions as the in-window
        // menus on other platforms.
        #[cfg(target_os = "macos")]
        {
            menu_mac::set_trash_context(self.collection == Collection::Trash || self.selected_note().is_some_and(|note| note.trashed));
            menu_mac::poll(
                ctx, &mut actions,
                #[cfg(feature = "excalidraw")]
                self.drawing.as_ref(),
            );
        }

        let menu_preview = self.shot.is_some()
            && ctx.data(|d| d.get_temp::<bool>(egui::Id::new("app-menu-preview")).is_some());
        #[cfg(target_os = "linux")]
        let menu_visible = self.linux_menu.visible;
        #[cfg(not(target_os = "linux"))]
        let menu_visible = !cfg!(target_os = "macos");
        if menu_visible || menu_preview {
            self.menu_bar(ctx, &palette, &mut actions);
        }

        let focus = self.store.settings.focus_mode;
        if self.show_sidebar && !focus {
            self.sidebar(ctx, &palette, &mut actions);
        }
        if self.show_notes && !focus {
            self.note_list(ctx, &palette, &mut actions);
        }
        if self.show_info && !focus && !self.selected_note().is_some_and(|note| note.trashed) {
            self.info_panel(ctx, &palette, &mut actions);
        }
        #[cfg(feature = "excalidraw")]
        let drawing_open = self.drawing_panel(ctx, _frame, &palette);
        #[cfg(not(feature = "excalidraw"))]
        let drawing_open = false;
        if !drawing_open { self.editor_panel(ctx, &palette, &mut actions); }

        if self.prefs_open {
            self.preferences(ctx, &palette, &mut actions);
        }
        if self.export_open {
            self.export_dialog(ctx, &palette);
        }
        if self.quick_open {
            self.quick_open_modal(ctx, &palette, &mut actions);
        }
        if let Some(dialog) = self.dialog.clone() {
            self.dialog_modal(ctx, &palette, dialog, &mut actions);
        }
        self.new_tag_modal(ctx, &palette);
        #[cfg(target_os = "linux")]
        self.show_import_dialog(ctx, &palette, _frame);
        self.toast_layer(ctx, &palette);

        for action in actions {
            self.apply_action(action, ctx);
        }
        if self.collection != previous_collection { self.note_selection = None; }

        if let Some(request) = self.selection_server.as_ref().and_then(crate::selection::Server::take) {
            let _ = request.send(self.selection_snapshot(ctx));
        }
        self.check_attachments(ctx);

        if self.dirty
            && self.last_edit.elapsed()
                >= Duration::from_secs_f32(self.store.settings.autosave_secs.max(1) as f32)
        {
            self.save_now();
        }
        let settings = &self.store.settings.sync;
        if settings.auto_sync && settings.connected {
            self.note_sync_pending |= self.selected != previous_selection;
        } else {
            self.note_sync_pending = false;
        }
        if settings.auto_sync && settings.connected && !self.syncing_current_workspace() {
            let interval = Duration::from_secs(settings.interval_secs.max(15));
            let remaining = self.sync_attempts.get(&self.workspaces.active).map_or(Duration::ZERO, |last| interval.saturating_sub(last.elapsed()));
            if self.note_sync_pending || remaining.is_zero() {
                self.start_sync(false, ctx);
            } else {
                ctx.request_repaint_after(remaining);
            }
        }

        if self.shot.is_some() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        // The requested window picture arrives as an event. Save it and leave
        // without ever taking focus (the window was opened inactive).
        if let Some(shot) = &mut self.shot {
            shot.frame += 1;
            if shot.frame > 120 && !shot.requested {
                shot.requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            let image = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(image) = image {
                let [w, h] = image.size;
                let mut rgba = Vec::with_capacity(w * h * 4);
                for px in &image.pixels {
                    rgba.extend_from_slice(&[px.r(), px.g(), px.b(), px.a()]);
                }
                if let Some(parent) = shot.path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match image::save_buffer(
                    &shot.path,
                    &rgba,
                    w as u32,
                    h as u32,
                    image::ColorType::Rgba8,
                ) {
                    Ok(()) => eprintln!("screenshot saved to {}", shot.path.display()),
                    Err(err) => eprintln!("could not save screenshot: {err}"),
                }
                shot.finished = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(id) = self.selected.clone() {
            if let Some(note) = self.store.note_mut(&id).filter(|note| !note.attachments.is_empty()) {
                note.attachments = crate::attachments::scan(note, chrono::Utc::now());
            }
        }
        self.save_now();
        self.remember_open_note();
    }
}

impl BoarNoteApp {
    /// The note alone on a quiet backdrop — the picture a JPG export takes.
    /// Returns the page rect in points so the pixels can be cropped.
    fn photo_page(&mut self, ctx: &egui::Context, p: &Palette) -> Rect {
        let screen = ctx.screen_rect();
        let backdrop = mix_to_black(p.bg, 0.45);
        let shadow = mix_to_black(p.bg, 0.62);
        let paper_w = (screen.width() * 0.6).min(720.0).max(400.0);
        let top = 52.0;
        let left = (screen.width() - paper_w) / 2.0;
        let paper = Rect::from_min_max(
            egui::pos2(left, top),
            egui::pos2(left + paper_w, screen.height() - top),
        );
        let settings = self.store.settings.clone();
        let palette = p.clone();
        egui::CentralPanel::default()
            .frame(Frame::none().fill(backdrop))
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    paper.translate(Vec2::new(0.0, 8.0)),
                    CornerRadius::same(3),
                    shadow,
                );
                ui.painter()
                    .rect_filled(paper, CornerRadius::same(3), palette.bg);
                let inner = paper.shrink(42.0);
                ui.set_clip_rect(paper);
                ui.allocate_ui_at_rect(inner, |ui| {
                    if let Some(note) = self.selected_note_mut() {
                        let mut text_note;
                        let note = if note.html_filename.is_some() {
                            text_note = note.clone();
                            text_note.body = note.markdown().to_owned();
                            text_note.html_filename = None;
                            &mut text_note
                        } else {
                            note
                        };
                        let _ = editor::show_preview(ui, note, &settings, &palette, inner.width(), None);
                    }
                });
            });
        paper
    }

    /// Drive a picture export asked for from the export dialog: render the
    /// page for a few frames, request the pixels, crop and save, then hand
    /// control back to the normal interface with a toast.
    fn photo_step(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(mut photo) = self.photo.take() else {
            return;
        };
        let paper = self.photo_page(ctx, p);
        ctx.request_repaint_after(Duration::from_millis(16));
        photo.frame += 1;
        if photo.frame > 5 && !photo.requested {
            photo.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        match image {
            Some(shot) => match save_paper_jpeg(&shot, paper, ctx.pixels_per_point(), &photo.path)
            {
                Ok(()) => self.toast(format!("Exported {}", photo.path.display())),
                Err(err) => self.toast(format!("Export failed: {err}")),
            },
            None => self.photo = Some(photo),
        }
    }

    /// The same page rendered for a `--screenshot --view photo` run: after
    /// the picture arrives the process closes, like the normal shot flow.
    fn photo_shot_step(&mut self, ctx: &egui::Context, p: &Palette, shot: &mut ShotState) {
        let paper = self.photo_page(ctx, p);
        ctx.request_repaint_after(Duration::from_millis(16));
        shot.frame += 1;
        if shot.frame > 120 && !shot.requested {
            shot.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            match save_paper_jpeg(&image, paper, ctx.pixels_per_point(), &shot.path) {
                Ok(()) => eprintln!("photo saved to {}", shot.path.display()),
                Err(err) => eprintln!("could not save photo: {err}"),
            }
            shot.finished = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// Darken a colour towards black by `amount` (0 keeps it, 1 is black).
fn mix_to_black(color: Color32, amount: f32) -> Color32 {
    let t = amount.clamp(0.0, 1.0);
    let ch = |c: u8| (c as f32 * (1.0 - t)).round() as u8;
    Color32::from_rgb(ch(color.r()), ch(color.g()), ch(color.b()))
}

/// Crop the page rect out of a captured frame and write it as a JPEG.
fn save_paper_jpeg(
    img: &egui::ColorImage,
    paper: Rect,
    pixels_per_point: f32,
    path: &Path,
) -> Result<(), String> {
    use image::ImageEncoder;
    let [iw, ih] = img.size;
    let to_px = |v: f32| ((v * pixels_per_point).round().max(0.0) as usize).min(iw.max(ih));
    let x0 = to_px(paper.min.x).min(iw);
    let y0 = to_px(paper.min.y).min(ih);
    let x1 = to_px(paper.max.x).min(iw).max(x0);
    let y1 = to_px(paper.max.y).min(ih).max(y0);
    let (cw, ch) = (x1 - x0, y1 - y0);
    if cw == 0 || ch == 0 {
        return Err("the picture came out empty".to_string());
    }
    // JPEG has no alpha channel: the page is opaque, so drop it.
    let mut rgb = Vec::with_capacity(cw * ch * 3);
    for y in y0..y1 {
        for x in x0..x1 {
            let px = img.pixels[y * iw + x];
            rgb.extend_from_slice(&[px.r(), px.g(), px.b()]);
        }
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut jpg = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 92);
    encoder
        .write_image(&rgb, cw as u32, ch as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    std::fs::write(path, jpg).map_err(|e| e.to_string())
}

impl BoarNoteApp {
    fn global_shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = egui::Modifiers::COMMAND;
        let mut act: Option<Action> = None;
        // The native View menu handles these key equivalents on macOS.
        #[cfg(any(not(target_os = "macos"), test))]
        for (key, action) in [
            (egui::Key::Num1, Action::ToggleSidebar),
            (egui::Key::Num2, Action::ToggleNotes),
        ] {
            let toggle = ctx.input_mut(|input| {
                let mut toggle = false;
                input.events.retain(|event| {
                    if let egui::Event::Key { key: pressed_key, modifiers, pressed: true, repeat, .. } = event {
                        if *pressed_key == key && modifiers.matches_exact(cmd | egui::Modifiers::ALT) {
                            toggle ^= !repeat;
                            return false;
                        }
                    }
                    true
                });
                toggle
            });
            if toggle {
                self.apply_action(action, ctx);
            }
        }
        if ctx.input_mut(|i| i.consume_key(cmd, egui::Key::N)) {
            self.create_note();
        }
        if ctx.input_mut(|i| i.consume_key(cmd, egui::Key::O)) {
            self.open_quick();
        }
        if ctx.input_mut(|i| i.consume_key(cmd, egui::Key::F)) {
            self.apply_action(Action::Find, ctx);
        }
        if ctx.input_mut(|i| i.consume_key(cmd | egui::Modifiers::SHIFT, egui::Key::F)) {
            self.search_open = true;
            self.search_focus = true;
        }
        if ctx.input_mut(|i| i.consume_key(cmd, egui::Key::Comma)) {
            self.prefs_open = true;
        }
        if ctx.input_mut(|i| i.consume_key(cmd | egui::Modifiers::SHIFT, egui::Key::E)) {
            self.apply_action(Action::ExportNote, ctx);
        }
        if ctx.input_mut(|i| i.consume_key(cmd | egui::Modifiers::SHIFT, egui::Key::B)) {
            self.do_backup();
        }
        if ctx.input_mut(|i| i.consume_key(cmd | egui::Modifiers::SHIFT, egui::Key::P)) {
            self.apply_action(Action::Pin, ctx);
        }
        if ctx.input_mut(|i| i.consume_key(cmd | egui::Modifiers::SHIFT, egui::Key::A)) {
            self.apply_action(Action::ArchiveNote, ctx);
        }
        if ctx.input_mut(|i| i.consume_key(cmd | egui::Modifiers::SHIFT, egui::Key::D)) {
            self.apply_action(Action::Duplicate, ctx);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if self.quick_open {
                self.quick_open = false;
            } else if self.dialog.is_some() {
                self.dialog = None;
            } else if self.prefs_open {
                self.prefs_open = false;
            } else if self.export_open {
                self.export_open = false;
            } else {
                #[cfg(target_os = "linux")]
                if self.linux_menu.visible {
                    self.linux_menu.hide(ctx);
                    return;
                }
                if self.note_selection.is_some() {
                    self.note_selection = None;
                } else if self.find_open {
                    self.find_open = false;
                } else if self.store.settings.focus_mode {
                    self.store.settings.focus_mode = false;
                } else if !self.search.is_empty() {
                    self.search.clear();
                }
            }
        }
        let _ = act.take();
    }

    fn apply_action(&mut self, action: Action, ctx: &egui::Context) {
        if action.unavailable_in_trash()
            && (self.collection == Collection::Trash || self.selected_note().is_some_and(|note| note.trashed))
        {
            return;
        }
        match action {
            Action::NewNote => self.create_note(),
            #[cfg(feature = "excalidraw")]
            Action::NewDrawing => {
                if let Err(error) = self.request_new_drawing(ctx) {
                    rfd::MessageDialog::new().set_title("Drawing in progress")
                        .set_description(error).show();
                }
                ctx.request_repaint();
            }
            Action::RestoreWelcome => {
                if self.workspaces.active != model::DEFAULT_WORKSPACE {
                    if let Err(error) = self.open_workspace(model::DEFAULT_WORKSPACE) {
                        self.toast(error);
                        return;
                    }
                }
                let customized = self.store.notes.iter().any(|note| {
                    note.id == model::WELCOME_NOTE_ID && (note.encrypted || note.body != model::WELCOME_NOTE_BODY)
                });
                if customized {
                    self.dialog = Some(Dialog::RestoreWelcome);
                } else {
                    self.restore_welcome();
                }
            }
            Action::NewTag => {
                self.show_tag_editor = true;
                self.new_tag_name.clear();
            }
            Action::QuickOpen => self.open_quick(),
            Action::Find => self.open_find(false),
            Action::FindReplace => self.open_find(true),
            Action::Prefs | Action::ThemeSettings => {
                self.prefs_open = true;
                self.prefs_tab = if matches!(action, Action::ThemeSettings) { PrefTab::Themes } else { PrefTab::Editor };
                self.prefs_theme_dark = self.palette(ctx).dark;
                self.editing_theme = None;
            }
            Action::ExportNote => self.export_open = true,
            Action::Backup => self.do_backup(),
            Action::Import => self.do_import(),
            Action::AttachFile => self.attach_file(),
            Action::OpenAttachment(path) | Action::FollowLink(editor::LinkTarget::Attachment(path)) => {
                let path = crate::attachments::resolve(&path);
                if !path.is_file() {
                    self.toast("This attachment is not available on this device.");
                } else if let Err(error) = open_path(&path) {
                    self.toast(format!("Could not open the attachment: {error}"));
                }
            }
            Action::SaveAttachment { path, name } => {
                let source = crate::attachments::resolve(&path);
                if !source.is_file() {
                    self.toast("This attachment is not available on this device.");
                } else {
                    let mut filename = PathBuf::from(Path::new(&name).file_name().unwrap_or_default());
                    if filename.extension().is_none() {
                        if let Some(ext) = source.extension().filter(|ext| *ext != "bin") { filename.set_extension(ext); }
                    }
                    if let Some(target) = rfd::FileDialog::new()
                        .set_file_name(filename.to_string_lossy()).save_file()
                    {
                        let copied = (|| {
                            let folder = target.parent().ok_or_else(|| std::io::Error::other("Missing destination"))?;
                            let mut copy = tempfile::NamedTempFile::new_in(folder)?;
                            std::io::copy(&mut std::fs::File::open(source)?, copy.as_file_mut())?;
                            copy.persist(target)?;
                            Ok::<_, std::io::Error>(())
                        })();
                        match copied {
                            Ok(_) => self.toast("Attachment saved"),
                            Err(error) => self.toast(format!("Could not save the attachment: {error}")),
                        }
                    }
                }
            }
            #[cfg(feature = "excalidraw")]
            Action::InsertDrawing => {
                if let Err(error) = self.open_drawing(None) { self.toast(error); }
                ctx.request_repaint();
            }
            #[cfg(feature = "excalidraw")]
            Action::FollowLink(editor::LinkTarget::Drawing(path)) => {
                if let Err(error) = self.open_drawing(Some(path)) { self.toast(error); }
                ctx.request_repaint();
            }
            Action::EmptyTrash => {
                if self.store.notes.iter().any(|n| n.trashed) {
                    self.dialog = Some(Dialog::EmptyTrash);
                } else {
                    self.toast("Trash is already empty");
                }
            }
            Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Action::Duplicate => self.duplicate_note(),
            Action::RenameNote(note_id) => {
                if let Some(note) = self.store.note(&note_id).filter(|note| can_rename_note(note)) {
                    let title = heading_title_range(&note.body)
                        .map_or_else(|| note.title(), |range| note.body[range].trim().to_owned());
                    self.dialog = Some(Dialog::RenameNote { note_id, title, select_all: true });
                }
            }
            Action::CopyLink => self.copy_selected(ctx, CopyKind::Link),
            Action::MoveTrash => self.move_selected_to_trash(),
            Action::Restore => self.restore_selected(),
            Action::DeleteForever => {
                if let Some(note) = self.selected_note().filter(|note| note.trashed) {
                    self.dialog = Some(Dialog::DeleteForever { note_ids: vec![note.id.clone()] });
                }
            }
            Action::ArchiveNote | Action::Unarchive => self.toggle_archive(),
            Action::Pin | Action::Unpin => self.toggle_pin(),
            Action::ToggleReadOnly => {
                if let Some(note) = self.selected_note_mut().filter(|note| !note.is_imported_html()) {
                    note.read_only = !note.read_only;
                    let now_read_only = note.read_only;
                    self.mark_dirty();
                    self.toast(if now_read_only {
                        "Note is now read-only"
                    } else {
                        "Editing is allowed again"
                    });
                }
            }
            Action::Lock | Action::Unlock => self.lock_selected(),
            Action::RemovePassword => {
                if let Some(id) = self.selected.clone() {
                    if let Some(note) = self.store.note_mut(&id) {
                        if note.encrypted && note.unlocked {
                            note.encrypted = false;
                            note.cipher = None;
                            note.locked_title = None;
                            note.locked_tags.clear();
                            note.touch();
                            self.passwords.remove(&id);
                            self.mark_dirty();
                            self.toast("Password removed");
                        }
                    }
                }
            }
            Action::CopyAs(kind) => self.copy_selected(ctx, kind),
            Action::ExportSelected(format) => self.do_export(format),
            Action::ToggleSidebar => self.show_sidebar = !self.show_sidebar,
            Action::ToggleNotes => self.show_notes = !self.show_notes,
            Action::ToggleInfo => self.show_info = !self.show_info,
            Action::ToggleFocus => {
                self.store.settings.focus_mode = !self.store.settings.focus_mode;
                self.show_info = false;
            }
            Action::ToggleTypewriter => {
                self.store.settings.typewriter = !self.store.settings.typewriter;
                self.mark_dirty();
            }
            Action::TogglePreview => {
                if let Some(note) = self.selected_note().filter(|note| note.html_filename.is_some()) {
                    self.html_text_view = (self.html_text_view.as_deref() != Some(note.id.as_str()))
                        .then(|| note.id.clone());
                } else {
                    self.store.settings.preview = !self.store.settings.preview;
                    self.mark_dirty();
                }
            }
            Action::Theme(name) => {
                self.store.settings.select_theme(&name);
                self.mark_dirty();
            }
            Action::FontSize(size) => {
                self.store.settings.font_size = size.clamp(11.0, 28.0);
                self.mark_dirty();
            }
            Action::SyncNow => self.start_sync(true, ctx),
            Action::SyncSettings => {
                self.prefs_open = true;
                self.prefs_tab = PrefTab::WorkspaceDetails;
            }
            Action::OpenWorkspace(id) => {
                #[cfg(feature = "excalidraw")]
                if id != self.workspaces.active {
                    if let Some(drawing) = self.drawing.as_mut().filter(|drawing| drawing.standalone) {
                        drawing.exit_after_save(crate::drawing::Exit::Workspace(id));
                        ctx.request_repaint();
                        return;
                    }
                }
                let previous = self.note_location();
                if let Err(error) = self.open_workspace(&id) {
                    self.toast(error);
                } else {
                    self.record_note_visit(previous);
                }
            }
            Action::About => self.dialog = Some(Dialog::About),
            Action::Shortcuts => self.dialog = Some(Dialog::Shortcuts),
            Action::RenameTag(tag) => {
                self.dialog = Some(Dialog::RenameTag {
                    old: tag.clone(),
                    new: tag,
                    error: String::new(),
                })
            }
            Action::DeleteTag(tag) => self.dialog = Some(Dialog::DeleteTag { tag }),
            Action::TagIcon(tag) => self.dialog = Some(Dialog::TagIcon { tag }),
            Action::ExportTag(tag) => {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    let mut filtered = self.store.clone();
                    filtered.notes.retain(|n| {
                        let lower = tag.to_lowercase();
                        n.tags().iter().any(|t| {
                            let t = t.to_lowercase();
                            t == lower || t.starts_with(&format!("{lower}/"))
                        })
                    });
                    match export::export_all_markdown(&filtered, &folder) {
                        Ok(count) => self.toast(format!("Exported {count} notes from #{tag}")),
                        Err(err) => self.toast(format!("Export failed: {err}")),
                    }
                }
            }
            Action::FollowLink(editor::LinkTarget::Web(url)) => {
                let previous = self.mouse_jump_origin.take().or_else(|| self.note_location());
                if let Some(link) = crate::note_link::NoteLink::parse(&url) {
                    self.follow_note_link(link, previous);
                } else if let Some(url) = url::Url::parse(&url).ok().filter(markdown::is_vscode_file_url) {
                    if let Err(error) = open_editor_link(&url) {
                        self.toast(format!("Could not open the editor link: {error}"));
                    }
                } else if !url.starts_with("boar:") {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
            }
            Action::FollowLink(editor::LinkTarget::Wiki(target)) => {
                let previous = self.mouse_jump_origin.take().or_else(|| self.note_location());
                if let Some(id) = wiki_note_id(&self.store.notes, &target) {
                    let id = id.to_owned();
                    self.collection = Collection::All;
                    self.search.clear();
                    self.activate_note(id);
                    self.record_note_visit(previous);
                } else {
                    self.toast(format!("Could not find a unique note for {target}"));
                }
            }
            Action::FollowLink(editor::LinkTarget::Heading(anchor)) => {
                self.mouse_jump_origin = None;
                self.toast(format!("Could not find section #{anchor}"));
            }
            Action::OpenNote(id) => {
                self.collection = Collection::All;
                self.search.clear();
                self.apply_action(Action::SelectNote(id), ctx);
            }
            Action::SelectNote(id) => {
                let previous = self.note_location();
                self.activate_note(id);
                self.record_note_visit(previous);
            }
            Action::ToggleNoteSelection(id) => {
                if self.store.note(&id).is_some_and(|note| self.note_in_collection(note) && self.note_matches_search(note)) {
                    let selection = self.note_selection.get_or_insert_with(HashSet::new);
                    if !selection.remove(&id) { selection.insert(id); }
                }
            }
            Action::StopSelectingNotes => self.note_selection = None,
            Action::MoveSelectedNotesToTrash | Action::PinSelectedNotes | Action::MakeSelectedNotesReadOnly
            | Action::ArchiveSelectedNotes | Action::RestoreSelectedNotes | Action::DeleteSelectedNotes => {
                let trashed = self.collection == Collection::Trash;
                if trashed != matches!(action, Action::RestoreSelectedNotes | Action::DeleteSelectedNotes) { return; }
                let Some(selection) = &self.note_selection else { return };
                let ids: HashSet<_> = self.filtered_ids().into_iter()
                    .filter(|id| selection.contains(id)).collect();
                if ids.is_empty() { return; }
                match action {
                    Action::DeleteSelectedNotes => {
                        self.dialog = Some(Dialog::DeleteForever { note_ids: ids.into_iter().collect() });
                        return;
                    }
                    Action::MoveSelectedNotesToTrash | Action::RestoreSelectedNotes => self.set_notes_trashed(&ids, !trashed),
                    _ => {
                        let mut changed = false;
                        for note in self.store.notes.iter_mut().filter(|note| ids.contains(&note.id) && !note.trashed) {
                            match action {
                                Action::PinSelectedNotes if !note.pinned => note.pinned = true,
                                Action::MakeSelectedNotesReadOnly if !note.is_read_only() => note.read_only = true,
                                Action::ArchiveSelectedNotes if !note.archived => {
                                    note.archived = true;
                                    note.pinned = false;
                                }
                                _ => continue,
                            }
                            note.touch();
                            changed = true;
                        }
                        if changed {
                            self.mark_dirty();
                            self.note_sync_pending = true;
                            self.ensure_selection();
                        }
                    }
                }
                self.note_selection = None;
            }
            Action::NavigateHistory { forward } => {
                if self.note_history_available(ctx) {
                    self.navigate_note_history(forward);
                    ctx.request_repaint();
                }
            }
            Action::SetCollection(c) => {
                let previous = self.note_location();
                self.collection = c;
                self.note_selection = None;
                self.search.clear();
                self.ensure_selection();
                self.record_note_visit(previous);
            }
            Action::ToggleTag(tag) => {
                if self.collapsed_tags.contains(&tag) {
                    self.collapsed_tags.remove(&tag);
                } else {
                    self.collapsed_tags.insert(tag);
                }
            }
            Action::ClearSearch => self.search.clear(),
            Action::Format(kind) => self.apply_format(ctx, kind),
            Action::PrintToPdf => {
                if let Some(note) = self.selected_note() {
                    let path =
                        std::env::temp_dir().join(format!("{}.html", sanitise(&note.title())));
                    let _ = std::fs::write(&path, export::note_html(note, None));
                    let _ = open_path(&path);
                    self.toast("Opened a print-ready page — choose Print to save as PDF");
                }
            }
        }
    }

    fn open_quick(&mut self) {
        self.quick_open = true;
        self.quick_focus = true;
        self.quick_query.clear();
        self.quick_sel = 0;
    }

    fn open_find(&mut self, replace: bool) {
        self.find_open = true;
        self.find_focus = true;
        self.show_replace = replace;
        self.find_index = 0;
    }
}

fn wiki_note_id<'a>(notes: &'a [Note], target: &str) -> Option<&'a str> {
    let basename = target.rsplit_once('/').map(|(_, title)| title);
    for title in std::iter::once(target).chain(basename) {
        let title = title.trim().to_lowercase();
        let mut matches = notes.iter().filter(|note| !note.trashed && note.title().to_lowercase() == title);
        if let Some(first) = matches.next() {
            return matches.next().is_none().then_some(first.id.as_str());
        }
    }
    None
}

fn open_path(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn()?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(path)
            .spawn()?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
    }
    Ok(())
}

fn open_editor_link(url: &url::Url) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32.exe")
            .arg("url.dll,FileProtocolHandler")
            .arg(url.as_str())
            .spawn()?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    open_path(Path::new(url.as_str()))
}

impl BoarNoteApp {
    fn menu_bar(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<Action>) {
        let trashed = self.collection == Collection::Trash || self.selected_note().is_some_and(|note| note.trashed);
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("trash-menu-context"), trashed));
        #[cfg(target_os = "linux")]
        let previous_actions = actions.len();
        let mut paste = false;
        let _panel = egui::TopBottomPanel::top("app-menu")
            .exact_height(38.0)
            .frame(Frame::new().fill(p.bg).inner_margin(Margin::symmetric(10, 4)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.spacing_mut().interact_size = Vec2::new(0.0, 28.0);
                    ui.spacing_mut().button_padding = Vec2::new(11.0, 3.0);
                    ui.style_mut().text_styles.insert(egui::TextStyle::Button, FontId::proportional(theme::UI_HELP));
                    let widgets = &mut ui.visuals_mut().widgets;
                    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    widgets.inactive.bg_stroke = Stroke::NONE;
                    widgets.hovered.weak_bg_fill = p.bg_secondary;
                    widgets.hovered.bg_stroke = Stroke::NONE;

                    let _file = desktop_menu_button(ui, p, "File", |ui| {
                        menu_item(ui, actions, Action::NewNote, "New Note", "Ctrl+N");
                        menu_item(ui, actions, Action::NewTag, "New Tag", "");
                        ui.separator();
                        menu_item(ui, actions, Action::QuickOpen, "Quick Open", "Ctrl+O");
                        menu_item(ui, actions, Action::Import, "Import Notes or Backup", "");
                        menu_item(ui, actions, Action::AttachFile, "Add Files", "");
                        menu_item(
                            ui,
                            actions,
                            Action::ExportNote,
                            "Export Note",
                            "Ctrl+Shift+E",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Backup,
                            "Backup Notes",
                            "Ctrl+Shift+B",
                        );
                        ui.separator();
                        menu_item(ui, actions, Action::EmptyTrash, "Empty Trash", "");
                        menu_item(ui, actions, Action::Quit, "Quit Boar Note", "");
                    });
                    #[cfg(target_os = "linux")]
                    if self.linux_menu.visible {
                        self.linux_menu.bar_id = Some(ui.id());
                        if std::mem::take(&mut self.linux_menu.focus_file) {
                            _file.request_focus();
                        }
                    }
                    desktop_menu_button(ui, p, "Edit", |ui| {
                        if ui.add(egui::Button::new("Paste").shortcut_text("Ctrl+V")).clicked() {
                            paste = true;
                            ui.close_menu();
                        }
                        ui.separator();
                        menu_item(ui, actions, Action::Find, "Find", "Ctrl+F");
                        menu_item(
                            ui,
                            actions,
                            Action::FindReplace,
                            "Find and Replace",
                            "",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Duplicate,
                            "Duplicate Note",
                            "Ctrl+Shift+D",
                        );
                        menu_item(ui, actions, Action::CopyLink, "Copy Link to Note", "");
                        menu_item(
                            ui,
                            actions,
                            Action::CopyAs(CopyKind::Markdown),
                            "Copy as Markdown",
                            "",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::CopyAs(CopyKind::Html),
                            "Copy as HTML",
                            "",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::CopyAs(CopyKind::Plain),
                            "Copy as Plain Text",
                            "",
                        );
                        ui.separator();
                        menu_item(ui, actions, Action::MoveTrash, "Move to Trash", "");
                    });
                    desktop_menu_button(ui, p, "Format", |ui| {
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Bold),
                            "Bold",
                            "Ctrl+B",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Italic),
                            "Italic",
                            "Ctrl+I",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Underline),
                            "Underline",
                            "Ctrl+U",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Strike),
                            "Strikethrough",
                            "Ctrl+Shift+S",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Highlight),
                            "Highlight",
                            "Ctrl+Shift+H",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Code),
                            "Code",
                            "Ctrl+E",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::CodeBlock),
                            "Code Block",
                            "",
                        );
                        ui.separator();
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Heading(1)),
                            "Heading 1",
                            "Ctrl+1",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Heading(2)),
                            "Heading 2",
                            "Ctrl+2",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Heading(3)),
                            "Heading 3",
                            "Ctrl+3",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Heading(0)),
                            "Body Text",
                            "Ctrl+0",
                        );
                        ui.separator();
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Bullet),
                            "Bulleted List",
                            "Ctrl+Shift+U",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Numbered),
                            "Numbered List",
                            "",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Todo),
                            "To-do",
                            "Ctrl+Shift+L",
                        );
                        menu_item(ui, actions, Action::Format(FormatKind::Quote), "Quote", "");
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Link),
                            "Link",
                            "Ctrl+Shift+K",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Separator),
                            "Line Separator",
                            "",
                        );
                        menu_item(
                            ui,
                            actions,
                            Action::Format(FormatKind::Clear),
                            "Clear Inline Style",
                            "",
                        );
                    });
                    desktop_menu_button(ui, p, "View", |ui| {
                        menu_item(ui, actions, Action::ToggleSidebar, "Toggle Sidebar", "Ctrl+Alt+1");
                        menu_item(ui, actions, Action::ToggleNotes, "Toggle Note List", "Ctrl+Alt+2");
                        menu_item(ui, actions, Action::ToggleInfo, "Show Information", "");
                        ui.separator();
                        menu_item(ui, actions, Action::ToggleFocus, "Focus Mode", "");
                        menu_item(
                            ui,
                            actions,
                            Action::ToggleTypewriter,
                            "Typewriter Mode",
                            "",
                        );
                        menu_item(ui, actions, Action::TogglePreview, "Reading View", "");
                        ui.separator();
                        ui.menu_button("Theme", |ui| {
                            desktop_menu_contents(ui, p);
                            for t in self.store.settings.themes() {
                                if ui
                                    .radio(
                                        p.name == t.name,
                                        t.name.as_ref(),
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::Theme(t.name.to_string()));
                                    ui.close_menu();
                                }
                            }
                            if ui.button("More theme settings").clicked() {
                                actions.push(Action::ThemeSettings);
                                ui.close_menu();
                            }
                        });
                        ui.menu_button("Text Size", |ui| {
                            desktop_menu_contents(ui, p);
                            for (label, size) in [
                                ("Small", 14.0),
                                ("Default", 16.0),
                                ("Large", 18.0),
                                ("Extra Large", 21.0),
                            ] {
                                if ui
                                    .radio(
                                        (self.store.settings.font_size - size).abs() < 0.1,
                                        label,
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::FontSize(size));
                                    ui.close_menu();
                                }
                            }
                        });
                        ui.separator();
                        if ui.button("Archived Notes").clicked() {
                            actions.push(Action::SetCollection(Collection::Archive));
                            ui.close_menu();
                        }
                        ui.separator();
                        menu_item(ui, actions, Action::Prefs, "Preferences", "Ctrl+,");
                    });
                    desktop_menu_button(ui, p, "Sync", |ui| {
                        let status = if self.store.settings.sync.connected {
                            self.store.settings.sync.provider.label()
                        } else {
                            "Not connected"
                        };
                        ui.label(RichText::new(status).size(theme::UI_HELP).color(p.text_secondary));
                        ui.separator();
                        menu_item(ui, actions, Action::SyncNow, "Sync Now", "");
                        menu_item(ui, actions, Action::SyncSettings, "Sync Settings", "");
                    });
                    desktop_menu_button(ui, p, "Help", |ui| {
                        menu_item(ui, actions, Action::RestoreWelcome, "Restore Welcome Note", "");
                        menu_item(ui, actions, Action::Shortcuts, "Keyboard Shortcuts", "");
                        menu_item(ui, actions, Action::About, "About Boar Note", "");
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        ui.visuals_mut().widgets.inactive.weak_bg_fill = p.bg_secondary;
                        ui.visuals_mut().widgets.hovered.weak_bg_fill = p.bg_tertiary;
                        if ui.add(egui::Button::new("Quick Open")
                            .shortcut_text(RichText::new("Ctrl+O").color(p.text_secondary))
                            .min_size(Vec2::new(148.0, 28.0)))
                            .clicked()
                        {
                            actions.push(Action::QuickOpen);
                        }
                    });
                });
            });
        #[cfg(target_os = "linux")]
        if self.linux_menu.visible {
            let outside = ctx.input(|input| {
                input.pointer.any_click() && input.pointer.interact_pos()
                    .is_some_and(|position| !_panel.response.rect.contains(position))
            });
            let has_popup = self.linux_menu.bar_id.is_some_and(|id|
                egui::menu::BarState::load(ctx, id).as_ref().is_some());
            if paste || actions.len() > previous_actions || (outside && !has_popup) {
                self.linux_menu.hide(ctx);
            }
        }
        if paste {
            let event = editor::clipboard_paste_event();
            ctx.input_mut(|input| input.events.push(event));
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<Action>) {
        let frame = Frame::none()
            .fill(p.sidebar_bg)
            .inner_margin(Margin::symmetric(9, 8));
        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(190.0)
            .width_range(170.0..=310.0)
            .frame(frame)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                // The native window controls occupy the top of the full-size content view.
                if cfg!(target_os = "macos") && ui.available_width() < 205.0 {
                    ui.add_space(26.0);
                }
                ui.add_space(8.0);

                let tags = model::tag_tree(&self.store);
                let visible = self.visible_tags(&tags);
                ScrollArea::vertical()
                    .id_salt("workspace-tree")
                    .max_height((ui.available_height() - SIDEBAR_ROW_HEIGHT - 14.0).max(0.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for workspace in &self.workspaces.entries {
                            let active = workspace.id == self.workspaces.active;
                            let sync_error = if active { self.current_workspace_has_sync_error() }
                                else { self.inactive_sync_errors.contains(&workspace.id) };
                            nav_row(ui, p, &workspace.name, active && self.collection == Collection::All,
                                Icon::Workspace, 14.0, active.then_some(&mut self.workspace_expanded), sync_error, || {
                                    actions.push(if active {
                                        Action::SetCollection(Collection::All)
                                    } else {
                                        Action::OpenWorkspace(workspace.id.clone())
                                    });
                                });
                            if active && self.workspace_expanded {
                                for (filter, collection) in Collection::SIDEBAR_FILTERS {
                                    if self.store.settings.sidebar_filters.contains(&filter) {
                                        nav_row(ui, p, &collection.title(), self.collection == collection,
                                            collection.icon(), 28.0, None, false, || actions.push(Action::SetCollection(collection)));
                                    }
                                }
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(38.0);
                                    ui.label(RichText::new("Tags").size(theme::UI_HELP).strong().color(p.sidebar_text));
                                });
                                if visible.is_empty() {
                                    ui.horizontal(|ui| {
                                        ui.add_space(38.0);
                                        ui.label(RichText::new("No tags yet").size(theme::UI_HELP).color(p.sidebar_icon));
                                    });
                                }
                                for tag in &visible {
                                    self.tag_row(ui, p, tag, actions);
                                }
                            }
                        }
                        ui.add_space(6.0);
                        nav_row(ui, p, "Trash", self.collection == Collection::Trash,
                            Icon::Trash, 0.0, None, false, || actions.push(Action::SetCollection(Collection::Trash)));
                    });
                ui.add_space(4.0);
                let (rule, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(rule, CornerRadius::ZERO, p.sidebar_bg2);
                nav_row(ui, p, "Settings", self.prefs_open, Icon::Gear, 0.0, None, false,
                    || actions.push(Action::Prefs));
            });
    }

    fn visible_tags(&self, tags: &[TagInfo]) -> Vec<TagInfo> {
        let mut out = Vec::new();
        for t in tags {
            let mut hidden = false;
            let parts: Vec<&str> = t.name.split('/').collect();
            for i in 1..parts.len() {
                let parent = parts[..i].join("/").to_lowercase();
                if self.collapsed_tags.contains(&parent) {
                    hidden = true;
                    break;
                }
            }
            if !hidden {
                out.push(t.clone());
            }
        }
        out
    }

    fn tag_row(&self, ui: &mut Ui, p: &Palette, tag: &TagInfo, actions: &mut Vec<Action>) {
        let h = 25.0;
        let indent = 14.0 + tag.depth as f32 * 12.0;
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
        let selected = self.collection == Collection::Tag(tag.name.clone());
        if selected {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(4), p.sidebar_selected);
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(4), p.sidebar_bg2);
        }
        let x = rect.left() + 7.0 + indent;
        let color = if selected {
            p.sidebar_text2
        } else {
            p.sidebar_text
        };
        // Keep separate columns for disclosure, icon and label, including
        // leaves: a missing disclosure must not pull the tag icon left.
        let icon_x = x + 27.0;
        let text_x = x + 44.0;
        if tag.has_children {
            let (cr, cresp) = {
                let cr = Rect::from_min_size(egui::pos2(x, rect.top() + 6.0), Vec2::splat(13.0));
                (cr, ui.allocate_rect(cr, Sense::click()))
            };
            let open = !self.collapsed_tags.contains(&tag.key);
            icons::paint(
                ui.painter(),
                cr,
                if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                p.sidebar_icon,
            );
            if cresp.clicked() {
                actions.push(Action::ToggleTag(tag.key.clone()));
            }
        }
        crate::tag_icons::paint(
            ui.painter(),
            Rect::from_center_size(
                egui::pos2(icon_x, rect.center().y),
                Vec2::splat(18.0),
            ),
            tag.icon.as_deref().unwrap_or("tag"),
            p.sidebar_icon,
        );
        // Nested tags are shown by their last segment, indented under the
        // parent, exactly as the original's tag tree reads.
        let leaf = tag.name.rsplit('/').next().unwrap_or(&tag.name);
        ui.painter().text(
            egui::pos2(text_x, rect.center().y),
            Align2::LEFT_CENTER,
            leaf,
            FontId::proportional(13.0),
            color,
        );
        if resp.clicked() {
            actions.push(Action::SetCollection(Collection::Tag(tag.name.clone())));
        }
        let tag_name = tag.name.clone();
        resp.context_menu(|ui| {
            theme::menu_contents(ui, p);
            if ui.button("Open tag").clicked() {
                actions.push(Action::SetCollection(Collection::Tag(tag_name.clone())));
                ui.close_menu();
            }
            if ui.button("Rename tag").clicked() {
                actions.push(Action::RenameTag(tag_name.clone()));
                ui.close_menu();
            }
            if ui.button("Tag icon").clicked() {
                actions.push(Action::TagIcon(tag_name.clone()));
                ui.close_menu();
            }
            if ui.button("Export notes in tag").clicked() {
                actions.push(Action::ExportTag(tag_name.clone()));
                ui.close_menu();
            }
            if ui.button("Delete tag").clicked() {
                actions.push(Action::DeleteTag(tag_name.clone()));
                ui.close_menu();
            }
        });
    }

}

fn desktop_menu_button(ui: &mut Ui, p: &Palette, title: &str, contents: impl FnOnce(&mut Ui)) -> egui::Response {
    let mut state = egui::menu::BarState::load(ui.ctx(), ui.id());
    let preview = egui::Id::new("app-menu-preview");
    let opening_for_preview = ui.ctx().data(|d| d.get_temp::<bool>(preview) == Some(true));
    let open = state.as_ref().is_some_and(|root| root.id == ui.next_auto_id());
    let mut button = egui::Button::new(title);
    if open || opening_for_preview {
        button = button.fill(p.selection);
    }
    let response = ui.add(button);
    if opening_for_preview {
        let anchor = response.rect.left_bottom() + Vec2::new(0.0, 4.0);
        **state = Some(egui::menu::MenuRoot::new(anchor, response.id));
        ui.ctx().data_mut(|d| d.insert_temp(preview, false));
    }
    state.bar_menu(&response, |ui| {
        desktop_menu_contents(ui, p);
        contents(ui);
    });
    state.store(ui.ctx(), ui.id());
    response
}

fn desktop_menu_contents(ui: &mut Ui, p: &Palette) {
    theme::menu_contents(ui, p);
    ui.set_min_width(268.0);
    ui.spacing_mut().item_spacing.x = 20.0;
    ui.spacing_mut().interact_size.y = 28.0;
    ui.spacing_mut().button_padding.y = 4.0;
    ui.style_mut().text_styles.insert(egui::TextStyle::Button, FontId::proportional(theme::UI_HELP));
    ui.visuals_mut().button_frame = true;
    ui.visuals_mut().widgets.noninteractive.fg_stroke.color = p.text_secondary;
}

fn trash_note_menu(ui: &mut Ui, actions: &mut Vec<Action>) {
    menu_item(ui, actions, Action::Restore, "Restore from Trash", "");
    menu_item(ui, actions, Action::DeleteForever, "Delete permanently", "");
}

fn menu_item(ui: &mut Ui, actions: &mut Vec<Action>, action: Action, label: &str, shortcut: &str) {
    let shortcut = RichText::new(shortcut).color(ui.visuals().noninteractive().text_color());
    let enabled = !action.unavailable_in_trash()
        || !ui.ctx().data(|data| data.get_temp::<bool>(egui::Id::new("trash-menu-context")).unwrap_or_default());
    if ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(shortcut)).clicked() {
        actions.push(action);
        ui.close_menu();
    }
}

fn note_list_context_menu(
    ui: &Ui, p: &Palette, response: &egui::Response, beside_drawing: bool, contents: impl FnOnce(&mut Ui),
) {
    let popup = egui::Popup::context_menu(response);
    if !beside_drawing {
        popup.show(|ui| {
            theme::menu_contents(ui, p);
            contents(ui);
        });
        return;
    }

    let ctx = ui.ctx();
    let position_id = popup.get_id().with("note-menu-position");
    if response.secondary_clicked() {
        if let Some(position) = response.interact_pointer_pos() {
            ctx.data_mut(|data| data.insert_temp(position_id, position));
        }
    }
    let Some(mut position) = ctx.data(|data| data.get_temp::<egui::Pos2>(position_id)) else { return };
    let frame = Frame::popup(ui.style());
    let margin = frame.total_margin().sum().x;
    let left = ctx.content_rect().left();
    let right = ui.max_rect().right() - 6.0;
    let width = theme::MENU_WIDTH.min(right - left - margin).max(1.0);
    position.x = position.x.min(right - width - margin).max(left);
    let shown = popup.at_position(position)
        .align(egui::RectAlign::BOTTOM_START)
        .align_alternatives(&[egui::RectAlign::TOP_START])
        .width(width)
        .frame(frame)
        .show(|ui| {
            theme::menu_contents_with_width(ui, p, width);
            contents(ui);
        });
    if let Some(shown) = shown {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("note-list-menu"),
            (pass, shown.response.rect)));
    }
}

#[cfg(feature = "excalidraw")]
fn note_list_menu_avoids_canvas(ctx: &egui::Context, canvas_left: f32) -> bool {
    ctx.data(|data| data.get_temp::<(u64, Rect)>(egui::Id::new("note-list-menu")))
        .is_some_and(|(pass, rect)| pass == ctx.cumulative_pass_nr() && rect.right() <= canvas_left)
}

const SIDEBAR_ROW_HEIGHT: f32 = 26.0;

fn nav_row(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    selected: bool,
    icon: Icon,
    content_indent: f32,
    expanded: Option<&mut bool>,
    sync_error: bool,
    on_click: impl FnOnce(),
) {
    let (id, rect) = ui.allocate_space(Vec2::new(ui.available_width(), SIDEBAR_ROW_HEIGHT));
    let disclosure = Rect::from_min_size(rect.min, Vec2::new(16.0, rect.height()));
    let mut label_rect = rect;
    if expanded.is_some() {
        label_rect.min.x = disclosure.max.x;
    }
    let resp = ui.interact(label_rect, id, Sense::click());
    resp.widget_info(|| {
        let name = if sync_error { format!("{label}, sync error") } else { label.to_owned() };
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, name)
    });
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if selected {
        painter
            .rect_filled(rect, CornerRadius::same(5), p.sidebar_selected);
    } else if resp.hovered() {
        painter
            .rect_filled(rect, CornerRadius::same(5), p.sidebar_bg2);
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            egui::pos2(rect.left() + content_indent + 17.0, rect.center().y),
            Vec2::splat(21.0),
        ),
        icon,
        p.sidebar_icon,
    );
    let text_left = rect.left() + content_indent + 34.0;
    let font = FontId::proportional(13.0);
    let visible_label = if sync_error {
        let center = painter.round_pos_to_pixels(egui::pos2(rect.right() - 13.0, rect.center().y));
        painter.circle(center, 7.5, Color32::from_rgb(198, 38, 61),
            Stroke::new(1.0, Color32::from_rgb(255, 154, 163)));
        painter.line_segment([center - Vec2::new(0.0, 3.5), center + Vec2::new(0.0, 0.5)],
            Stroke::new(1.8, Color32::WHITE));
        painter.circle_filled(center + Vec2::new(0.0, 3.2), 1.0, Color32::WHITE);
        resp.clone().on_hover_text("Sync error");
        fit_text(ui, label, font.clone(), (center.x - 12.0 - text_left).max(1.0))
    } else {
        label.to_owned()
    };
    painter.text(
        egui::pos2(text_left, rect.center().y),
        Align2::LEFT_CENTER,
        visible_label,
        font,
        if selected {
            p.sidebar_text2
        } else {
            p.sidebar_text
        },
    );
    if let Some(expanded) = expanded {
        let toggle = ui.interact(disclosure, resp.id.with("disclosure"), Sense::click());
        toggle.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true,
            if *expanded { "Collapse workspace" } else { "Expand workspace" }));
        icons::paint(&painter, Rect::from_center_size(disclosure.center(), Vec2::splat(11.0)),
            if *expanded { Icon::ChevronDown } else { Icon::ChevronRight }, p.sidebar_icon);
        if toggle.clicked() {
            *expanded = !*expanded;
            return;
        }
    }
    if resp.clicked() {
        on_click();
    }
}

/// The Boar Note mark: a boar in profile on a warm yellow plate. Brand colours
/// are fixed rather than themed, as an app icon should be.
fn paint_logo(ui: &mut Ui, rect: Rect, logo: &egui::TextureHandle) {
    ui.painter().image(
        logo.id(), rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// A circular toolbar button with a larger hit area than its outline.
fn circle_icon_button(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    size: f32,
    tooltip: &str,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size + 8.0), Sense::click());
    let circle = Rect::from_center_size(rect.center(), Vec2::splat(size));
    let fill = if resp.hovered() {
        p.bg_tertiary
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().circle_filled(circle.center(), size * 0.5, fill);
    ui.painter().circle_stroke(circle.center(), size * 0.5, Stroke::new(1.0, p.border));
    icons::paint(
        ui.painter(),
        Rect::from_center_size(circle.center(), Vec2::splat(size - 12.0)),
        icon,
        p.text_secondary,
    );
    resp.on_hover_text(tooltip).clicked()
}

fn fit_text(ui: &Ui, text: &str, font: FontId, width: f32) -> String {
    if width <= 0.0 {
        return text.to_string();
    }
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE));
    if galley.size().x <= width {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut test = out.clone();
        test.push(ch);
        test.push('…');
        let g = ui.fonts_mut(|f| f.layout_no_wrap(test.clone(), font.clone(), Color32::WHITE));
        if g.size().x > width {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        "…".to_string()
    } else {
        format!("{out}…")
    }
}

impl BoarNoteApp {
    fn showing_drawing_for_selected_note(&self) -> bool {
        #[cfg(feature = "excalidraw")]
        return self.drawing.as_ref().is_some_and(|drawing| {
            drawing.workspace == self.workspaces.active && self.selected.as_ref() == Some(&drawing.note)
        });
        #[cfg(not(feature = "excalidraw"))]
        false
    }

    fn check_sync_pull(&mut self, ui: &Ui, at_top: bool, viewport: Rect, actions: &mut Vec<Action>) {
        if !at_top || !self.store.settings.sync.connected || self.syncing_current_workspace()
            || !ui.rect_contains_pointer(viewport)
        {
            self.sync_pull = None;
            return;
        }
        let options = ui.ctx().options(|options| options.input_options);
        let delta = ui.input(|input| input.events.iter().filter_map(|event| {
            let egui::Event::MouseWheel { unit, delta, modifiers, .. } = event else { return None };
            let delta = match unit {
                egui::MouseWheelUnit::Point => *delta,
                egui::MouseWheelUnit::Line => *delta * options.line_scroll_speed,
                egui::MouseWheelUnit::Page => *delta * input.viewport_rect().height(),
            };
            let horizontal = modifiers.matches_any(options.horizontal_scroll_modifier);
            let vertical = modifiers.matches_any(options.vertical_scroll_modifier);
            Some(match (horizontal, vertical) {
                (true, false) => egui::vec2(delta.x + delta.y, 0.0),
                (false, true) => egui::vec2(0.0, delta.x + delta.y),
                _ => delta,
            })
        }).fold(Vec2::ZERO, |total, delta| total + delta));
        if delta.y < 0.0 || delta.x.abs() > delta.y.abs() {
            self.sync_pull = None;
        } else if delta.y > 0.0 {
            let previous = self.sync_pull.filter(|(time, _)| time.elapsed() < Duration::from_millis(250));
            let amount = previous.map_or(0.0, |(_, amount)| amount) + delta.y;
            self.sync_pull = Some((Instant::now(), amount));
            if amount >= 72.0 {
                self.sync_pull = None;
                actions.push(Action::SyncNow);
            }
        }
    }

    fn note_list(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<Action>) {
        let frame = Frame::none()
            .fill(p.notes_bg)
            .inner_margin(Margin::symmetric(0, 0))
            .stroke(Stroke::new(1.0, p.border));
        egui::SidePanel::left("note-list")
            .resizable(true)
            .default_width(300.0)
            .width_range(240.0..=470.0)
            .frame(frame)
            .show(ctx, |ui| {
                let header = Frame::none().inner_margin(Margin::symmetric(14, 10));
                header.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if cfg!(target_os = "macos") && !self.show_sidebar {
                            ui.add_space((MAC_WINDOW_CONTROLS_INSET - ui.cursor().left()).max(0.0));
                        }
                        let resp = ui.add(
                            egui::Label::new(
                                RichText::new(self.collection.title())
                                    .font(FontId::new(14.0, editor::family("System", true)))
                                    .color(p.text),
                            )
                            .sense(Sense::click()),
                        );
                        note_list_context_menu(ui, p, &resp, self.showing_drawing_for_selected_note(), |ui| {
                            if self.collection == Collection::Trash {
                                menu_item(ui, actions, Action::EmptyTrash, "Empty Trash", "");
                                return;
                            }
                            if ui.button("New note").clicked() {
                                actions.push(Action::NewNote);
                                ui.close_menu();
                            }
                            if ui.button("Export note").clicked() {
                                actions.push(Action::ExportNote);
                                ui.close_menu();
                            }
                            if ui.button("Backup all notes").clicked() {
                                actions.push(Action::Backup);
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("Empty Trash").clicked() {
                                actions.push(Action::EmptyTrash);
                                ui.close_menu();
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if circle_icon_button(ui, p, Icon::Search, 28.0, "Search notes") {
                            self.search_open = !self.search_open;
                            if self.search_open {
                                self.search_focus = true;
                            }
                        }
                        if self.collection != Collection::Trash && self.note_selection.is_none()
                            && circle_icon_button(ui, p, Icon::Pen, 28.0, "New note")
                        {
                            actions.push(Action::NewNote);
                        }
                        #[cfg(feature = "excalidraw")]
                        if self.collection != Collection::Trash && self.note_selection.is_none()
                            && circle_icon_button(ui, p, Icon::Drawing, 28.0, "New drawing")
                        {
                            actions.push(Action::NewDrawing);
                        }
                        });
                    });
                    if self.search_open || !self.search.is_empty() {
                        ui.add_space(7.0);
                        let search_bg = Frame::none()
                            .fill(p.bg_secondary)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(9, 4));
                        search_bg.show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                                icons::paint(ui.painter(), r, Icon::Search, p.text_secondary);
                                let resp = ui.add(
                                    TextEdit::singleline(&mut self.search)
                                        .frame(Frame::NONE.inner_margin(Margin::symmetric(4, 2)))
                                        .hint_text(
                                            RichText::new("Search notes")
                                                .color(p.text_tertiary)
                                                .size(12.0),
                                        )
                                        .desired_width(ui.available_width() - 24.0)
                                        .text_color(p.text)
                                        .font(FontId::proportional(12.0)),
                                );
                                if self.search_focus {
                                    resp.request_focus();
                                    self.search_focus = false;
                                }
                                if !self.search.is_empty()
                                    && icons::icon_button(
                                        ui,
                                        Icon::Close,
                                        p.text_tertiary,
                                        10.0,
                                        "Clear search",
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::ClearSearch);
                                }
                            });
                        });
                    }
                });
                let rows = self.rows();
                if let Some(selection) = &mut self.note_selection {
                    let visible: HashSet<_> = rows.iter().map(|row| &row.id).collect();
                    selection.retain(|id| visible.contains(id));
                    Frame::none().inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(format!("{} selected", selection.len()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("Done").clicked() { actions.push(Action::StopSelectingNotes); }
                            });
                        });
                        if self.collection == Collection::Trash {
                            ui.horizontal_wrapped(|ui| {
                                ui.add_enabled_ui(!selection.is_empty(), |ui| {
                                    if ui.button("Restore").clicked() { actions.push(Action::RestoreSelectedNotes); }
                                    if ui.button(RichText::new("Delete permanently").color(p.accent)).clicked() {
                                        actions.push(Action::DeleteSelectedNotes);
                                    }
                                });
                            });
                        }
                    });
                    ui.separator();
                }
                if rows.is_empty() {
                    ui.add_space(50.0);
                    ui.vertical_centered(|ui| {
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                        icons::paint(ui.painter(), ir, self.collection.icon(), p.text_tertiary);
                        ui.add_space(8.0);
                        let (title, hint) = match self.collection {
                            Collection::Locked => (
                                "No encrypted notes",
                                "Encrypted notes appear here. Use Lock note in a note's menu to protect one with a password.",
                            ),
                            Collection::Trash => (
                                "Trash is empty",
                                "Notes you delete wait here until you restore or empty them.",
                            ),
                            _ => ("Nothing here yet", ""),
                        };
                        ui.label(
                            RichText::new(title)
                                .size(14.0)
                                .color(p.text_secondary),
                        );
                        ui.add_space(4.0);
                        if !hint.is_empty() {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(hint)
                                    .size(theme::UI_HELP)
                                    .color(p.text_tertiary),
                            );
                            ui.add_space(6.0);
                        }
                        if self.collection == Collection::All {
                            if ui.button("Write a note").clicked() {
                                actions.push(Action::NewNote);
                            }
                        }
                    });
                    self.check_sync_pull(ui, true, ui.max_rect(), actions);
                    return;
                }

                let avail_h = ui.available_height();
                let scroll = ScrollArea::vertical()
                    .id_salt(("notes-scroll", self.collection.title()))
                    .auto_shrink([false, false])
                    .max_height(avail_h)
                    .show(ui, |ui| {
                        ui.add_space(3.0);
                        for row in rows {
                            self.note_row(ui, p, &row, actions);
                        }
                        ui.add_space(20.0);
                    });
                self.check_sync_pull(ui, scroll.state.offset.y <= 0.5, scroll.inner_rect, actions);
            });
    }

    fn note_row(&mut self, ui: &mut Ui, p: &Palette, row: &RowData, actions: &mut Vec<Action>) {
        let settings = &self.store.settings;
        let width = ui.available_width();
        let checkbox_width = if self.note_selection.is_some() { 30.0 } else { 0.0 };
        let text_width = (width - 30.0 - checkbox_width).max(1.0);
        let mut title = egui::text::LayoutJob::simple(
            row.title.clone(),
            editor::font(&settings.font_choice, true, settings.font_size),
            p.text,
            text_width,
        );
        title.wrap.max_rows = 1;
        crate::emoji::prepare(&mut title);
        let title = ui.fonts_mut(|fonts| fonts.layout_job(title));

        let excerpt_size = settings.font_size - 1.0;
        let mut excerpt = egui::text::LayoutJob::simple(
            row.excerpt.clone(),
            editor::font(&settings.font_choice, false, excerpt_size),
            p.text_secondary,
            text_width,
        );
        excerpt.wrap.max_rows = 2;
        excerpt.sections[0].format.line_height = Some((excerpt_size * 1.4).round());
        crate::emoji::prepare(&mut excerpt);
        let excerpt = ui.fonts_mut(|fonts| fonts.layout_job(excerpt));

        let selected = self.note_selection.as_ref().map_or_else(
            || self.selected.as_deref() == Some(row.id.as_str()),
            |selection| selection.contains(&row.id),
        );
        let excerpt_gap = 5.0;
        let text_height = title.size().y + excerpt_gap + excerpt.size().y;
        let height = if row.standalone_drawing {
            text_height + 24.0
        } else {
            (text_height + 34.0).max(92.0) + if row.pinned { 8.0 } else { 0.0 }
        };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        if selected {
            ui.painter().rect_filled(
                rect.shrink2(Vec2::new(4.0, 0.0)),
                CornerRadius::same(5),
                p.notes_selected,
            );
            ui.painter().rect_filled(
                Rect::from_min_size(rect.left_top() + Vec2::new(4.0, 8.0), Vec2::new(3.0, height - 16.0)),
                CornerRadius::same(2),
                p.accent,
            );
        } else if resp.hovered() {
            ui.painter().rect_filled(
                rect.shrink2(Vec2::new(4.0, 0.0)),
                CornerRadius::same(5),
                p.bg_secondary,
            );
        }
        if self.note_selection.is_some() {
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, selected, &row.title));
            let checkbox = Rect::from_min_size(rect.left_top() + Vec2::new(16.0, 13.0), Vec2::splat(18.0));
            icons::draw_check(ui, checkbox, selected, if selected { p.accent } else { p.text_secondary }, p.accent_text());
        } else {
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &row.title));
        }
        let left = rect.left() + 16.0 + checkbox_width;
        let right = rect.right() - 14.0;
        let top = rect.top() + 12.0;
        // A hairline between rows, inset from the panel edges, as in the
        // original's note list.
        ui.painter().line_segment(
            [
                egui::pos2(left, rect.bottom() - 0.5),
                egui::pos2(right, rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, p.border),
        );
        let origin = egui::pos2(left, top);
        ui.painter().galley(origin, title.clone(), p.text);
        crate::emoji::paint(ui.painter(), &title, origin);
        let excerpt_pos = egui::pos2(left, top + title.size().y + excerpt_gap);
        ui.painter().galley(excerpt_pos, excerpt.clone(), p.text_secondary);
        crate::emoji::paint(ui.painter(), &excerpt, excerpt_pos);

        if !row.standalone_drawing {
            let bottom = rect.bottom() - 14.0;
            let date_x = if row.pinned {
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(
                        egui::pos2(left + 8.0, bottom),
                        Vec2::splat(17.0),
                    ),
                    Icon::Pin,
                    p.accent,
                );
                left + 28.0
            } else {
                left
            };
            ui.painter().text(
                egui::pos2(date_x, bottom),
                Align2::LEFT_CENTER,
                &row.date,
                FontId::proportional(theme::UI_HELP),
                p.text_secondary,
            );
            if row.read_only {
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(
                        egui::pos2(right - 6.0, bottom),
                        Vec2::splat(11.0),
                    ),
                    Icon::Lock,
                    p.text_tertiary,
                );
            }
        }

        if resp.clicked() {
            actions.push(if self.note_selection.is_some() {
                Action::ToggleNoteSelection(row.id.clone())
            } else {
                Action::SelectNote(row.id.clone())
            });
        }
        if self.note_selection.is_some() {
            if selected && !row.trashed {
                note_list_context_menu(ui, p, &resp, self.showing_drawing_for_selected_note(), |ui| {
                    menu_item(ui, actions, Action::MoveSelectedNotesToTrash, "Move to Trash", "");
                    menu_item(ui, actions, Action::PinSelectedNotes, "Pin to top", "");
                    menu_item(ui, actions, Action::MakeSelectedNotesReadOnly, "Make read-only", "");
                    menu_item(ui, actions, Action::ArchiveSelectedNotes, "Archive", "");
                });
            }
            return;
        }
        let id = row.id.clone();
        note_list_context_menu(ui, p, &resp, self.showing_drawing_for_selected_note(), |ui| {
            menu_item(ui, actions, Action::ToggleNoteSelection(id.clone()), "Select", "");
            ui.separator();
            if row.trashed {
                let before = actions.len();
                trash_note_menu(ui, actions);
                if actions.len() != before { self.selected = Some(id.clone()); }
                return;
            }
            if self.store.note(&id).is_some_and(can_rename_note) {
                menu_item(ui, actions, Action::RenameNote(id.clone()), "Rename", "");
            }
            if ui
                .button(if row.pinned {
                    "Unpin note"
                } else {
                    "Pin to top"
                })
                .clicked()
            {
                if self.selected.as_deref() != Some(id.as_str()) {
                    self.selected = Some(id.clone());
                }
                actions.push(if row.pinned {
                    Action::Unpin
                } else {
                    Action::Pin
                });
                ui.close_menu();
            }
            if ui.button("Duplicate note").clicked() {
                if self.selected.as_deref() != Some(id.as_str()) {
                    self.selected = Some(id.clone());
                }
                actions.push(Action::Duplicate);
                ui.close_menu();
            }
            if !row.imported_html && ui
                .button(if row.read_only {
                    "Allow editing"
                } else {
                    "Make read-only"
                })
                .clicked()
            {
                if self.selected.as_deref() != Some(id.as_str()) {
                    self.selected = Some(id.clone());
                }
                actions.push(Action::ToggleReadOnly);
                ui.close_menu();
            }
            if ui.button("Copy link to note").clicked() {
                if self.selected.as_deref() != Some(id.as_str()) {
                    self.selected = Some(id.clone());
                }
                actions.push(Action::CopyLink);
                ui.close_menu();
            }
            ui.separator();
            if ui.button(if row.archived { "Unarchive" } else { "Archive" }).clicked() {
                if self.selected.as_deref() != Some(id.as_str()) {
                    self.selected = Some(id.clone());
                }
                actions.push(if row.archived { Action::Unarchive } else { Action::ArchiveNote });
                ui.close_menu();
            }
            if ui.button("Move to Trash").clicked() {
                if self.selected.as_deref() != Some(id.as_str()) {
                    self.selected = Some(id.clone());
                }
                actions.push(Action::MoveTrash);
                ui.close_menu();
            }
        });
    }
}

impl BoarNoteApp {
    fn editor_panel(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<Action>) {
        let (now, multi_click) = ctx.input(|input| (
            input.time,
            input.pointer.button_double_clicked(egui::PointerButton::Primary)
                || input.pointer.button_triple_clicked(egui::PointerButton::Primary),
        ));
        if multi_click {
            self.pending_caret_click = None;
        } else if self.pending_caret_click.as_ref().is_some_and(|(_, deadline)| now >= *deadline) {
            self.finish_caret_click();
        }
        if ctx.input(|input| input.pointer.button_pressed(egui::PointerButton::Primary)) {
            self.mouse_jump_origin = self.note_location();
        }
        let click_origin = if ctx.input(|input| input.pointer.button_released(egui::PointerButton::Primary)) {
            self.mouse_jump_origin.take()
        } else {
            None
        };
        let frame = Frame::none().fill(p.bg).inner_margin(Margin::same(0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let note_id = match self.selected.clone() {
                Some(id) if self.store.notes.iter().any(|n| n.id == id) => id,
                _ => {
                    self.empty_editor(ui, p, actions);
                    return;
                }
            };
            let settings = self.store.settings.clone();
            let note_idx = self
                .store
                .notes
                .iter()
                .position(|n| n.id == note_id)
                .unwrap();

            let (title, pinned, archived, encrypted, locked, read_only, imported_html, has_html, trashed) = {
                let n = &self.store.notes[note_idx];
                (
                    n.title(),
                    n.pinned,
                    n.archived,
                    n.encrypted,
                    n.encrypted && n.body.is_empty(),
                    n.is_read_only() || n.trashed,
                    n.is_imported_html(),
                    n.html_filename.is_some(),
                    n.trashed,
                )
            };

            let html_text_view = self.html_text_view.as_deref() == Some(note_id.as_str());
            if locked && has_html {
                self.html_preview = Default::default();
            }
            if locked || settings.preview {
                editor::clear_table_cell(ctx, &note_id, locked);
            }
            let can_format = !locked && !read_only && !settings.preview && !has_html;

            // Controls float on the paper; they do not consume page height.
            let page_rect = ui.max_rect();
            let controls_rect = Rect::from_min_max(
                egui::pos2(page_rect.right() - 232.0, page_rect.top() + 6.0),
                egui::pos2(page_rect.right() - 8.0, page_rect.top() + 38.0),
            );
            let toolbar = Frame::none()
                .fill(p.bg)
                .inner_margin(Margin::symmetric(4, 2));
            egui::Area::new(egui::Id::new("editor-controls"))
                .order(egui::Order::Foreground)
                .fixed_pos(controls_rect.min)
                .movable(false)
                .show(ctx, |ui| {
            ui.set_width(controls_rect.width());
            toolbar.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                         let more =
                             icons::icon_button(ui, Icon::More, p.text_secondary, 20.0, "More");
                         let menu_id = more.id.with("note-options");
                         if more.clicked() {
                             ui.memory_mut(|m| m.toggle_popup(menu_id));
                         }
                         let mut menu_anchor = more.clone();
                         menu_anchor.rect.min.x = menu_anchor.rect.right() - (theme::MENU_WIDTH + 16.0);
                         egui::popup_below_widget(ui, menu_id, &menu_anchor,
                             egui::PopupCloseBehavior::CloseOnClick, |ui| {
                            theme::menu_contents(ui, p);
                            if trashed {
                                trash_note_menu(ui, actions);
                                return;
                            }
                            if ui.button("Export note").clicked() {
                                actions.push(Action::ExportNote);
                                ui.close_menu();
                            }
                            if ui.button("Copy as Markdown").clicked() {
                                actions.push(Action::CopyAs(CopyKind::Markdown));
                                ui.close_menu();
                            }
                            if ui.button("Duplicate note").clicked() {
                                actions.push(Action::Duplicate);
                                ui.close_menu();
                            }
                            if !imported_html && ui
                                .button(if read_only {
                                    "Allow editing"
                                } else {
                                    "Make read-only"
                                })
                                .clicked()
                            {
                                actions.push(Action::ToggleReadOnly);
                                ui.close_menu();
                            }
                            if ui.button("Copy link to note").clicked() {
                                actions.push(Action::CopyLink);
                                ui.close_menu();
                            }
                            if ui.button("Add files").clicked() {
                                actions.push(Action::AttachFile);
                                ui.close_menu();
                            }
                            #[cfg(feature = "excalidraw")]
                            if !encrypted && !read_only {
                                menu_item(ui, actions, Action::InsertDrawing, "New drawing", "");
                            }
                            ui.separator();
                            if ui
                                .button(if pinned {
                                    "Unpin note"
                                } else {
                                    "Pin to top"
                                })
                                .clicked()
                            {
                                actions.push(if pinned {
                                    Action::Unpin
                                } else {
                                    Action::Pin
                                });
                                ui.close_menu();
                            }
                            if ui
                                .button(if archived {
                                    "Unarchive note"
                                } else {
                                    "Archive note"
                                })
                                .clicked()
                            {
                                actions.push(if archived {
                                    Action::Unarchive
                                } else {
                                    Action::ArchiveNote
                                });
                                ui.close_menu();
                            }
                            if ui
                                .button(match (has_html, if has_html { html_text_view } else { settings.preview }) {
                                    (true, true) => "HTML view",
                                    (true, false) => "Text view",
                                    (false, true) => "Back to editing",
                                    (false, false) => "Reading view",
                                })
                                .clicked()
                            {
                                actions.push(Action::TogglePreview);
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("Print / Save as PDF").clicked() {
                                actions.push(Action::PrintToPdf);
                                ui.close_menu();
                            }
                            if encrypted {
                                if ui
                                    .button(if locked {
                                        "Unlock note"
                                    } else {
                                        "Lock note"
                                    })
                                    .clicked()
                                {
                                    actions.push(if locked {
                                        Action::Unlock
                                    } else {
                                        Action::Lock
                                    });
                                    ui.close_menu();
                                }
                            } else if ui.button("Lock note").clicked() {
                                actions.push(Action::Lock);
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("Move to Trash").clicked() {
                                actions.push(Action::MoveTrash);
                                ui.close_menu();
                            }
                        });
                        if trashed { return; }
                        if icons::icon_button(ui, Icon::Share, p.text_secondary, 20.0, "Export")
                            .clicked()
                        {
                            actions.push(Action::ExportNote);
                        }
                        if read_only {
                            let (pill, resp) = ui.allocate_exact_size(
                                Vec2::new(92.0, 24.0), if imported_html { Sense::hover() } else { Sense::click() });
                            ui.painter().rect_filled(pill, CornerRadius::same(12), p.bg_secondary);
                            icons::paint(
                                ui.painter(),
                                Rect::from_center_size(
                                    egui::pos2(pill.left() + 13.0, pill.center().y),
                                    Vec2::splat(12.0),
                                ),
                                Icon::Lock,
                                p.text_secondary,
                            );
                            ui.painter().text(
                                egui::pos2(pill.left() + 24.0, pill.center().y),
                                Align2::LEFT_CENTER,
                                "Read-only",
                                FontId::proportional(theme::UI_HELP),
                                p.text_secondary,
                            );
                            if !imported_html && resp.on_hover_text("Allow editing").clicked() {
                                actions.push(Action::ToggleReadOnly);
                            }
                        }
                        if icons::icon_button(
                            ui,
                            Icon::Info,
                            if self.show_info {
                                p.accent
                            } else {
                                p.text_secondary
                            },
                            20.0,
                            "Note information",
                        )
                        .clicked()
                        {
                            actions.push(Action::ToggleInfo);
                        }
                        if can_format {
                            crate::formatting::toggle(ui, p, &mut self.show_formatting);
                        }
                    });
                });
            });
            });

            let find_open = self.find_open && !trashed;
            if find_open {
                ui.add_space(44.0);
                self.find_bar(ui, p, actions, &note_id);
            }

            if can_format && self.show_formatting {
                let body = &self.store.notes[note_idx].body;
                let cursor = self.folds_by_note.get(&note_id).filter(|folds| !folds.is_empty())
                    .map_or(self.last_cursor, |folds| {
                        let projection = crate::fold::project(body, folds);
                        (projection.full_char(self.last_cursor.0), projection.full_char(self.last_cursor.1))
                    });
                crate::formatting::toolbar(ui, p, crate::formatting::active_highlight(body, cursor), actions);
            }

            let focus = settings.focus_mode;

            let mut changed = false;
            let mut clicked_caret = false;
            let mut jumped_to_heading = false;
            let mut linked_note = false;
            let mut link_caret = None;
            let mut reader_jump = false;
            if locked {
                self.page_caret = None;
                self.lock_screen(ui, p, actions, &note_id, &title);
            } else {
                let max_width = match settings.line_width.as_str() {
                    "Narrow" => 540.0,
                    "Wide" => 820.0,
                    "Max" => f32::INFINITY,
                    _ => 660.0,
                } + if focus { 40.0 } else { 0.0 };
                let reading = settings.preview || has_html;
                let (left_margin, right_margin, min_width) = if max_width.is_infinite() {
                    (if reading { 16.0 } else { editor::GUTTER_WIDTH + 2.0 }, 16.0, 1.0)
                } else {
                    (60.0, 60.0, 120.0)
                };
                let scroll_id = ("page-scroll", &self.workspaces.active, &note_id);
                let avail_h = ui.available_height();
                let typewriter = settings.typewriter && !reading && !read_only;
                let mut scroll_area = ScrollArea::vertical()
                    .id_salt(scroll_id)
                    .animated(!typewriter)
                    .auto_shrink([false, false]);
                if let Some(offset) = ctx.data_mut(|d| d.remove_temp::<f32>(egui::Id::new("shot-scroll"))) {
                    scroll_area = scroll_area.vertical_scroll_offset(offset);
                }
                if self.restore_location.as_ref().is_some_and(|location| location.id == note_id) {
                    if let Some(location) = self.restore_location.take() {
                        scroll_area = scroll_area.vertical_scroll_offset(location.offset);
                        if let Some(caret) = location.caret.filter(|_| !reading) {
                            editor::jump_to_source(ctx, &note_id, (caret, caret), false);
                        }
                    }
                }
                if reading { self.page_caret = None; }
                let top_pad = if typewriter {
                    (avail_h * 0.5).max(52.0)
                } else { 52.0 };
                let bottom_pad = if typewriter { (avail_h * 0.55).max(140.0) } else { 140.0 };
                let render_html = has_html && !html_text_view && !find_open;
                let sticky_title_offset = top_pad + settings.font_size * 2.5;
                let sticky_title_height = 44.0;
                let scroll = scroll_area.show_viewport(ui, |ui, viewport| {
                        let editor_id = egui::Id::new(("note-editor", note_id.as_str()));
                        if !ctx.any_popup_open() && ctx.memory(|memory| {
                            memory.top_modal_layer().is_none()
                                && memory.focused().is_none_or(|id| id == editor_id)
                        }) {
                            let pages = ui.input_mut(|input| {
                                if !input.modifiers.is_none() {
                                    return 0.0;
                                }
                                let up = input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::PageUp);
                                let down = input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::PageDown);
                                up as f32 - down as f32
                            });
                            if pages != 0.0 {
                                let step = (viewport.height() - sticky_title_height).max(1.0);
                                ui.scroll_with_delta_animation(
                                    egui::vec2(0.0, pages * step), egui::style::ScrollAnimation::none(),
                                );
                            }
                        }
                        let mut selection_drag_y = None;
                        ui.add_space(top_pad);
                        if render_html {
                            let note = &self.store.notes[note_idx];
                            if let Some(url) = self.html_preview.show(ui, note, avail_h - top_pad, ui.visuals().dark_mode) {
                                actions.push(Action::FollowLink(editor::LinkTarget::Web(url.into())));
                                linked_note = true;
                            }
                            ui.add_space(bottom_pad);
                            return;
                        }
                        let total = ui.available_width();
                        let left = ((total - max_width) / 2.0).max(left_margin);
                        ui.horizontal(|ui| {
                            ui.add_space(left);
                            ui.vertical(|ui| {
                                ui.set_width(max_width.min(total - left_margin - right_margin).max(min_width));
                                if reading {
                                    let mut text_note;
                                    let note = &mut self.store.notes[note_idx];
                                    let note = if has_html {
                                        text_note = note.clone();
                                        text_note.body = note.markdown().to_owned();
                                        text_note.html_filename = None;
                                        &mut text_note
                                    } else {
                                        note
                                    };
                                    let (link, jumped) = editor::show_preview(
                                        ui,
                                        note,
                                        &settings,
                                        p,
                                        max_width,
                                        if find_open {
                                            Some(self.find_query.as_str())
                                        } else {
                                            None
                                        },
                                    );
                                    reader_jump = jumped;
                                    if let Some(target) = link {
                                        actions.push(Action::FollowLink(target));
                                        linked_note = true;
                                    }
                                } else {
                                    let note = &mut self.store.notes[note_idx];
                                    let folds = self
                                        .folds_by_note
                                        .entry(note_id.clone())
                                        .or_default();
                                    let result = editor::show_editor(
                                        ui,
                                        note,
                                        &settings,
                                        p,
                                        &note_id,
                                        self.focus_editor,
                                        if find_open {
                                            Some(self.find_query.as_str())
                                        } else {
                                            None
                                        },
                                        self.last_cursor,
                                        read_only,
                                        &mut self.images,
                                        folds,
                                    );
                                    self.focus_editor = false;
                                    selection_drag_y = result.selection_drag_y;
                                    self.last_cursor = result.cursor.unwrap_or(self.last_cursor);
                                    self.page_caret = result.source_caret.map(|caret| (note_id.clone(), caret));
                                    clicked_caret = result.clicked_caret;
                                    jumped_to_heading = result.jumped_to_heading;
                                    link_caret = result.link_caret;
                                    changed |= result.changed;
                                    if let Some(error) = result.clipboard_error {
                                        self.toast(error);
                                    }
                                    if let Some(target) = result.link {
                                        actions.push(Action::FollowLink(target));
                                        linked_note = true;
                                    }
                                }
                            });
                        });
                        ui.add_space(bottom_pad);
                        if let Some(y) = selection_drag_y {
                            let top = ui.min_rect().top() + viewport.top();
                            let bottom = top + viewport.height();
                            let header = if !find_open && viewport.top() > sticky_title_offset {
                                sticky_title_height
                            } else { 0.0 };
                            let edge = 32.0_f32.min((viewport.height() - header).max(0.0) * 0.25);
                            let distance = (y - (bottom - edge)).max(0.0)
                                - (top + header + edge - y).max(0.0);
                            let seconds = ui.input(|input| input.stable_dt.min(1.0 / 30.0));
                            let remaining = (ui.min_size().y - viewport.bottom()).max(0.0);
                            let step = ((distance * 16.0).clamp(-1000.0, 1000.0) * seconds)
                                .clamp(-viewport.top(), remaining);
                            if step != 0.0 {
                                ui.scroll_with_delta_animation(
                                    egui::vec2(0.0, -step), egui::style::ScrollAnimation::none(),
                                );
                            }
                        }
                    });
                self.page_scroll = Some((note_id.clone(), scroll.state.offset.y));
                // A compact title replaces the scrolled-away document title.
                // It is painted over the page, so showing it never moves text.
                if !find_open && scroll.state.offset.y > sticky_title_offset {
                    let rect = Rect::from_min_max(
                        page_rect.min,
                        egui::pos2(page_rect.right(), page_rect.top() + sticky_title_height),
                    );
                    ui.painter().rect_filled(rect, 0, p.bg);
                    let mut title_left = if render_html { 16.0 } else { ((page_rect.width() - max_width) / 2.0).max(left_margin) };
                    if cfg!(target_os = "macos")
                        && ((!self.show_sidebar && !self.show_notes) || settings.focus_mode)
                    {
                        title_left = title_left.max(MAC_WINDOW_CONTROLS_INSET - rect.left());
                    }
                    let title_font = FontId::new(16.0, editor::family("System", true));
                    let label = fit_text(ui, &title, title_font.clone(),
                        (controls_rect.left() - rect.left() - title_left - 16.0).max(20.0));
                    ui.painter().text(
                        egui::pos2(rect.left() + title_left, rect.top() + 22.0),
                        Align2::LEFT_CENTER, label, title_font, p.heading(),
                    );
                    if ui.interact(rect, ui.id().with("sticky-title"), Sense::click())
                        .on_hover_text("Back to title").clicked() {
                        let mut state = scroll.state;
                        state.offset.y = 0.0;
                        state.store(ctx, scroll.id);
                        self.page_scroll = Some((note_id.clone(), 0.0));
                    }
                }
            }

            let destination = self.note_location();
            self.finish_note_jump(destination.clone());
            if let Some(mut origin) = click_origin.filter(|origin| origin.id == note_id && origin.workspace == self.workspaces.active) {
                if jumped_to_heading {
                    origin.caret = link_caret;
                    self.finish_caret_click();
                    self.pending_note_jump = Some(origin);
                } else if linked_note {
                    origin.caret = link_caret;
                    self.mouse_jump_origin = Some(origin);
                } else if let Some(destination) = destination {
                    if reader_jump {
                        self.finish_caret_click();
                        self.record_note_jump(origin, destination);
                    } else if clicked_caret && origin.caret.is_some() && destination.caret.is_some() {
                        self.finish_caret_click();
                        // Wait for a possible double-click word selection.
                        let delay = ctx.options(|options| options.input_options.max_double_click_delay);
                        self.pending_caret_click = Some((NoteJump { from: origin, to: destination }, now + delay));
                        ctx.request_repaint_after(Duration::from_secs_f64(delay));
                    }
                }
            }
            if changed {
                self.mark_dirty();
            }
        });
    }

    fn empty_editor(&mut self, ui: &mut Ui, p: &Palette, actions: &mut Vec<Action>) {
        if self.collection == Collection::Trash { return; }
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.28);
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
            icons::paint(ui.painter(), rect, Icon::Pen, p.text_tertiary);
            ui.add_space(14.0);
            ui.label(
                RichText::new("A quiet place to write")
                    .size(20.0)
                    .color(p.text_secondary),
            );
            ui.add_space(5.0);
            ui.label(
                RichText::new("Choose a note, or start a new one.")
                    .size(12.0)
                    .color(p.text_tertiary),
            );
            ui.add_space(14.0);
            if ui
                .add(
                    egui::Button::new(RichText::new("New note").size(12.0).color(p.accent_text()))
                        .fill(p.accent)
                        .corner_radius(CornerRadius::same(6)),
                )
                .clicked()
            {
                actions.push(Action::NewNote);
            }
        });
    }

    fn lock_screen(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        actions: &mut Vec<Action>,
        note_id: &str,
        title: &str,
    ) {
        let trashed = self.store.note(note_id).is_some_and(|note| note.trashed);
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.20);
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(50.0), Sense::hover());
            icons::paint(ui.painter(), rect, Icon::Lock, p.accent);
            ui.add_space(12.0);
            ui.label(RichText::new(title).size(24.0).color(p.text).strong());
            ui.add_space(6.0);
            ui.label(
                RichText::new(if trashed { "Restore this note to unlock it." } else { "This note is encrypted. Enter its password to read and edit it." })
                    .size(12.0)
                    .color(p.text_secondary),
            );
            if trashed { return; }
            ui.add_space(16.0);
            if ui
                .add(
                    egui::Button::new(RichText::new("Unlock note").size(12.0).color(p.accent_text()))
                        .fill(p.accent)
                        .corner_radius(CornerRadius::same(6)),
                )
                .clicked()
            {
                self.dialog = Some(Dialog::Unlock {
                    note_id: note_id.to_string(),
                    password: String::new(),
                    error: String::new(),
                });
            }
            let _ = actions;
        });
    }

    fn find_bar(&mut self, ui: &mut Ui, p: &Palette, _actions: &mut Vec<Action>, note_id: &str) {
        let frame = Frame::none()
            .fill(p.bg_secondary)
            .inner_margin(Margin::symmetric(18, 5))
            .stroke(Stroke::new(1.0, p.border));
        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                let resp = ui.add(
                    TextEdit::singleline(&mut self.find_query)
                        .frame(Frame::NONE.inner_margin(Margin::symmetric(4, 2)))
                        .hint_text(
                            RichText::new("Find in note")
                                .size(theme::UI_HELP)
                                .color(p.text_tertiary),
                        )
                        .desired_width(180.0)
                        .font(FontId::proportional(theme::UI_HELP)),
                );
                if self.find_focus || ui.memory(|m| m.focused().is_none()) {
                    resp.request_focus();
                    self.find_focus = false;
                }
                let body = self
                    .selected_note()
                    .map(|n| n.markdown().to_owned())
                    .unwrap_or_default();
                let matches = find_positions(&body, &self.find_query);
                let count = matches.len();
                let current = if count == 0 {
                    0
                } else {
                    self.find_index % count + 1
                };
                ui.label(
                    RichText::new(format!("{current} of {count}"))
                        .size(theme::UI_HELP)
                        .color(p.text_tertiary),
                );
                if icons::icon_button(ui, Icon::Back, p.text_secondary, 12.0, "Previous match")
                    .clicked()
                    && count > 0
                {
                    self.find_index = (self.find_index + count - 1) % count;
                    self.finish_caret_click();
                    self.pending_note_jump = self.note_location();
                    editor::jump_to_source(ui.ctx(), note_id, matches[self.find_index], true);
                }
                if icons::icon_button(ui, Icon::Forward, p.text_secondary, 12.0, "Next match")
                    .clicked()
                    && count > 0
                {
                    self.find_index = (self.find_index + 1) % count;
                    self.finish_caret_click();
                    self.pending_note_jump = self.note_location();
                    editor::jump_to_source(ui.ctx(), note_id, matches[self.find_index], true);
                }
                if self.show_replace && !self.store.note(note_id).is_some_and(Note::is_read_only) {
                    ui.add_space(8.0);
                    ui.add(
                        TextEdit::singleline(&mut self.replace_query)
                            .frame(Frame::NONE.inner_margin(Margin::symmetric(4, 2)))
                            .hint_text(
                                RichText::new("Replace with")
                                    .size(theme::UI_HELP)
                                    .color(p.text_tertiary),
                            )
                            .desired_width(140.0)
                            .font(FontId::proportional(theme::UI_HELP)),
                    );
                    if ui.small_button("Replace").clicked() {
                        if let Some(note) = self.store.note_mut(note_id) {
                            if let Some((start, end)) = matches.get(self.find_index) {
                                let bstart = char_to_byte(&note.body, *start);
                                let bend = char_to_byte(&note.body, *end);
                                note.body.replace_range(bstart..bend, &self.replace_query);
                                note.touch();
                                self.mark_dirty();
                            }
                        }
                    }
                    if ui.small_button("All").clicked() {
                        if let Some(note) = self.store.note_mut(note_id) {
                            note.body = note.body.replace(&self.find_query, &self.replace_query);
                            note.touch();
                            self.mark_dirty();
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icons::icon_button(ui, Icon::Close, p.text_secondary, 12.0, "Close find")
                        .clicked()
                    {
                        self.find_open = false;
                    }
                });
            });
        });
    }
}

impl BoarNoteApp {
    fn info_panel(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<Action>) {
        let frame = Frame::none()
            .fill(p.bg_secondary)
            .inner_margin(Margin::symmetric(14, 12))
            .stroke(Stroke::new(1.0, p.border));
        egui::SidePanel::right("info-panel")
            .resizable(true)
            .default_width(286.0)
            .width_range(230.0..=360.0)
            .frame(frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("INFORMATION")
                            .size(9.5)
                            .color(p.text_tertiary)
                            .extra_letter_spacing(1.1),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icons::icon_button(ui, Icon::Close, p.text_secondary, 12.0, "Close")
                            .clicked()
                        {
                            actions.push(Action::ToggleInfo);
                        }
                    });
                });
                ui.add_space(10.0);
                let Some(note) = self.selected_note() else {
                    ui.label(
                        RichText::new("No note selected")
                            .size(theme::UI_HELP)
                            .color(p.text_tertiary),
                    );
                    return;
                };
                ui.label(
                    RichText::new(note.title())
                        .size(17.0)
                        .strong()
                        .color(p.text),
                );
                ui.add_space(6.0);
                // The statistics popover's two date rows, in the original's
                // order and wording: "Modified" then "Created" (sub_1000baef8
                // behind 0x1000b9b74), both with dateStyle 2 and timeStyle 1.
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Modified").size(theme::UI_HELP).color(p.text_secondary));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(model::format_long_date(note.modified))
                                .size(theme::UI_HELP)
                                .color(p.text),
                        );
                    });
                });
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Created").size(theme::UI_HELP).color(p.text_secondary));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(model::format_long_date(note.created))
                                .size(theme::UI_HELP)
                                .color(p.text_tertiary),
                        );
                    });
                });
                ui.add_space(14.0);
                let stats = [
                    ("Words", note.word_count().to_string()),
                    ("Characters", note.char_count().to_string()),
                    ("Characters w/o spaces", note.char_count_no_spaces().to_string()),
                    ("Paragraphs", note.paragraph_count().to_string()),
                    ("Read Time", note.read_time_compact()),
                ];
                for (label, value) in stats {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(label).size(theme::UI_HELP).color(p.text_secondary));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(value).size(theme::UI_HELP).color(p.text));
                        });
                    });
                    ui.add_space(4.0);
                }
                let (done, total) = note.todo_counts();
                if total > 0 {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("TASKS")
                            .size(9.0)
                            .color(p.text_tertiary)
                            .extra_letter_spacing(1.0),
                    );
                    ui.add_space(3.0);
                    let frac = done as f32 / total as f32;
                    let (bar, _) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
                    ui.painter()
                        .rect_filled(bar, CornerRadius::same(3), p.bg_tertiary);
                    ui.painter().rect_filled(
                        Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac, bar.height())),
                        CornerRadius::same(3),
                        p.accent,
                    );
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new(format!("{done} of {total} complete"))
                            .size(9.5)
                            .color(p.text_secondary),
                    );
                }

                let tags = note.tags();
                if !tags.is_empty() {
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("TAGS")
                            .size(9.0)
                            .color(p.text_tertiary)
                            .extra_letter_spacing(1.0),
                    );
                    ui.add_space(4.0);
                    let mut clicked_tag: Option<String> = None;
                    ui.horizontal_wrapped(|ui| {
                        for tag in &tags {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("#{tag}")).size(theme::UI_HELP).color(p.accent),
                                    )
                                    .fill(p.bg_tertiary)
                                    .corner_radius(CornerRadius::same(4)),
                                )
                                .clicked()
                            {
                                clicked_tag = Some(tag.clone());
                            }
                        }
                    });
                    if let Some(tag) = clicked_tag {
                        actions.push(Action::SetCollection(Collection::Tag(tag)));
                    }
                }

                let backlinks = self.backlinks(&note.id, &note.title());
                ui.add_space(14.0);
                ui.label(
                    RichText::new("BACKLINKS")
                        .size(9.0)
                        .color(p.text_tertiary)
                        .extra_letter_spacing(1.0),
                );
                ui.add_space(4.0);
                if backlinks.is_empty() {
                    ui.label(
                        RichText::new("No notes link here yet.")
                            .size(theme::UI_HELP)
                            .color(p.text_tertiary),
                    );
                } else {
                    for (id, title) in backlinks.iter().take(6) {
                        let resp = ui.add(
                            egui::Label::new(RichText::new(title).size(theme::UI_HELP).color(p.link))
                                .sense(Sense::click()),
                        );
                        if resp.clicked() {
                            actions.push(Action::OpenNote(id.clone()));
                        }
                    }
                }

                let files = if note.html_filename.is_some() { Vec::new() } else { attachments(&note.body) };
                if !files.is_empty() {
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("ATTACHMENTS")
                            .size(9.0)
                            .color(p.text_tertiary)
                            .extra_letter_spacing(1.0),
                    );
                    ui.add_space(4.0);
                    ScrollArea::vertical().id_salt("note-attachments").max_height(160.0).show(ui, |ui| {
                    for (name, path) in &files {
                        ui.horizontal(|ui| {
                            if icons::icon_button(ui, Icon::Download, p.text_secondary, 16.0, "Save attachment as").clicked() {
                                actions.push(Action::SaveAttachment { path: path.clone(), name: name.clone() });
                            }
                            let resp = ui.add(
                                egui::Label::new(
                                    RichText::new(name).size(theme::UI_HELP).color(p.text_secondary),
                                )
                                .truncate()
                                .sense(Sense::click()),
                            ).on_hover_text("Open attachment");
                            if resp.clicked() {
                                actions.push(Action::OpenAttachment(path.clone()));
                            }
                        });
                    }
                    });
                }

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.add_space(4.0);
                    if note.encrypted && note.unlocked {
                        if ui.button("Remove password").clicked() {
                            actions.push(Action::RemovePassword);
                        }
                    } else if note.encrypted && !note.unlocked {
                        if ui.button("Unlock note").clicked() {
                            actions.push(Action::Unlock);
                        }
                    } else if ui.button("Lock note").clicked() {
                        actions.push(Action::Lock);
                    }
                    if note.encrypted {
                        ui.label(
                            RichText::new("Encrypted notes sync as locked files.")
                                .size(9.0)
                                .color(p.text_tertiary),
                        );
                    }
                });
            });
    }

    fn backlinks(&self, id: &str, title: &str) -> Vec<(String, String)> {
        let target = title.to_lowercase();
        let mut out = Vec::new();
        for n in &self.store.notes {
            if n.id == id || n.trashed {
                continue;
            }
            let links = markdown::wiki_links(n.markdown());
            let linked = links.iter().any(|l| l.to_lowercase() == target)
                || n.body.to_lowercase().contains(&format!("[[{}]]", target));
            if linked {
                out.push((n.id.clone(), n.title()));
            }
        }
        out
    }
}

impl BoarNoteApp {
    fn quick_results(&self) -> Vec<RowData> {
        let mut notes: Vec<&Note> = self
            .store
            .notes
            .iter()
            .filter(|n| !n.trashed)
            .filter(|n| {
                let q = self.quick_query.trim().to_lowercase();
                q.is_empty()
                    || n.title().to_lowercase().contains(&q)
                    || n.body.to_lowercase().contains(&q)
                    || n.tags().iter().any(|t| t.to_lowercase().contains(&q))
            })
            .collect();
        notes.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.modified.cmp(&a.modified))
        });
        notes
            .into_iter()
            .take(10)
            .map(RowData::from)
            .collect()
    }

    fn quick_open_modal(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<Action>) {
        let results = self.quick_results();
        if self.quick_sel >= results.len() {
            self.quick_sel = results.len().saturating_sub(1);
        }
        let response = egui::Modal::new(egui::Id::new("quick-open"))
            .frame(theme::dialog_frame(ctx, p))
            .show(ctx, |ui| {
                ui.set_width(620.0);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    icons::paint(ui.painter(), ir, Icon::Search, p.text_secondary);
                    let field = ui.add(
                        TextEdit::singleline(&mut self.quick_query)
                            .frame(Frame::NONE.inner_margin(Margin::symmetric(4, 2)))
                            .hint_text(
                                RichText::new("Search notes or jump to one")
                                    .size(16.0)
                                    .color(p.text_tertiary),
                            )
                            .font(FontId::proportional(16.0))
                            .desired_width(ui.available_width() - 30.0),
                    );
                    if self.quick_focus || ui.memory(|m| m.focused().is_none()) {
                        field.request_focus();
                        self.quick_focus = false;
                    }
                });
                ui.add_space(6.0);
                let (line, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(line, CornerRadius::ZERO, p.border);
                ui.add_space(4.0);
                if results.is_empty() {
                    ui.add_space(18.0);
                    ui.label(
                        RichText::new("No matching notes")
                            .size(12.0)
                            .color(p.text_tertiary),
                    );
                    ui.add_space(18.0);
                } else {
                    let mut open: Option<String> = None;
                    for (i, row) in results.iter().enumerate() {
                        let selected = i == self.quick_sel;
                        let (rect, resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 48.0),
                            Sense::click(),
                        );
                        if selected || resp.hovered() {
                            ui.painter()
                                .rect_filled(rect, CornerRadius::same(5), p.bg_secondary);
                        }
                        let tx = rect.left() + 10.0;
                        ui.painter().text(
                            egui::pos2(tx, rect.top() + 8.0),
                            Align2::LEFT_TOP,
                            fit_text(
                                ui,
                                &row.title,
                                FontId::proportional(13.0),
                                rect.width() - 150.0,
                            ),
                            FontId::proportional(13.0),
                            p.text,
                        );
                        ui.painter().text(
                            egui::pos2(tx, rect.top() + 26.0),
                            Align2::LEFT_TOP,
                            fit_text(
                                ui,
                                &row.excerpt,
                                FontId::proportional(theme::UI_HELP),
                                rect.width() - 150.0,
                            ),
                            FontId::proportional(theme::UI_HELP),
                            p.text_secondary,
                        );
                        ui.painter().text(
                            egui::pos2(rect.right() - 10.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            if row.tags.is_empty() {
                                row.date.clone()
                            } else {
                                format!("#{}", row.tags[0])
                            },
                            FontId::proportional(theme::UI_HELP),
                            p.text_tertiary,
                        );
                        if resp.clicked() {
                            open = Some(row.id.clone());
                        }
                    }
                    if let Some(id) = open {
                        actions.push(Action::OpenNote(id));
                        self.quick_open = false;
                    }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Up / Down").size(theme::UI_HELP).color(p.text_tertiary));
                    ui.label(RichText::new("choose").size(theme::UI_HELP).color(p.text_tertiary));
                    ui.add_space(8.0);
                    ui.label(RichText::new("Enter").size(theme::UI_HELP).color(p.text_tertiary));
                    ui.label(RichText::new("open").size(theme::UI_HELP).color(p.text_tertiary));
                    ui.add_space(8.0);
                    ui.label(RichText::new("esc").size(theme::UI_HELP).color(p.text_tertiary));
                    ui.label(RichText::new("close").size(theme::UI_HELP).color(p.text_tertiary));
                });
            });
        let down = ctx.input(|i| i.key_pressed(egui::Key::ArrowDown));
        let up = ctx.input(|i| i.key_pressed(egui::Key::ArrowUp));
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if down && !results.is_empty() {
            self.quick_sel = (self.quick_sel + 1) % results.len();
        }
        if up && !results.is_empty() {
            self.quick_sel = (self.quick_sel + results.len() - 1) % results.len();
        }
        if enter {
            if let Some(row) = results.get(self.quick_sel) {
                actions.push(Action::OpenNote(row.id.clone()));
                self.quick_open = false;
            }
        }
        if response.backdrop_response.clicked() {
            self.quick_open = false;
        }
    }
}

fn prefs_heading(ui: &mut Ui, p: &Palette, title: &str, subtitle: &str) {
    ui.label(
        RichText::new(title)
            .size(theme::UI_SECTION)
            .strong()
            .color(p.heading()),
    );
    if !subtitle.is_empty() {
        ui.add_space(2.0);
        ui.label(RichText::new(subtitle).size(theme::UI_HELP).color(p.text_secondary));
    }
    ui.add_space(7.0);
}

/// A settings row with a real switch. The whole row is the hit target;
/// the label and the description stay separate lines for scanning.
fn theme_color_row(ui: &mut Ui, label: &str, color: &mut Color32) {
    ui.label(label);
    let mut rgb = [color.r(), color.g(), color.b()];
    let response = ui.color_edit_button_srgb(&mut rgb);
    if response.changed() {
        *color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    ui.end_row();
}

fn pref_toggle(ui: &mut Ui, p: &Palette, label: &str, description: &str, value: &mut bool) -> bool {
    let height = if description.is_empty() { 40.0 } else { 58.0 };
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme::CONTROL_RADIUS), p.bg_secondary);
    }
    let text_area = rect.shrink2(Vec2::new(12.0, 7.0));
    let text_area = Rect::from_min_max(text_area.min, text_area.max - Vec2::new(51.0, 0.0));
    let mut label_ui = ui.new_child(
        egui::UiBuilder::new().max_rect(text_area).layout(Layout::top_down(Align::Min)),
    );
    label_ui.spacing_mut().item_spacing.y = 2.0;
    label_ui.label(RichText::new(label).size(theme::UI_BODY).color(p.text));
    if !description.is_empty() {
        label_ui.label(RichText::new(description).size(theme::UI_HELP).color(p.text_secondary));
    }
    let track = Rect::from_center_size(
        egui::pos2(rect.right() - 25.0, rect.center().y),
        Vec2::new(32.0, 19.0),
    );
    ui.painter().rect_filled(
        track,
        CornerRadius::same(10),
        if *value { p.accent } else { p.bg_tertiary },
    );
    let knob_x = if *value { track.right() - 10.0 } else { track.left() + 10.0 };
    ui.painter().circle_filled(
        egui::pos2(knob_x, track.center().y),
        7.2,
        if p.dark { p.bg } else { Color32::WHITE },
    );
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *value, label));
    if response.clicked() {
        *value = !*value;
        return true;
    }
    false
}

fn settings_primary<'a>(p: &Palette, label: &'a str) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).strong().color(theme::readable_text(p.accent))).fill(p.accent).min_size(Vec2::new(0.0, 30.0))
}

fn settings_nav_row(ui: &mut Ui, p: &Palette, label: &str, subtitle: Option<&str>, icon: Icon, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), if subtitle.is_some() { 46.0 } else { 34.0 }), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, response.enabled(), selected, label));
    if selected || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 6, if selected { theme::tint(p.bg_secondary, p.accent, 15) } else { p.bg_tertiary });
    }
    let icon_rect = Rect::from_center_size(egui::pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(18.0));
    icons::paint(ui.painter(), icon_rect, icon, if selected { p.accent } else { p.text_secondary });
    let text_y = rect.center().y - if subtitle.is_some() { 8.0 } else { 0.0 };
    let clip = rect.shrink2(Vec2::new(7.0, 0.0));
    let painter = ui.painter().with_clip_rect(clip);
    painter.text(egui::pos2(rect.left() + 31.0, text_y), Align2::LEFT_CENTER, label,
        FontId::proportional(theme::UI_HELP), p.text);
    if let Some(subtitle) = subtitle {
        painter.text(egui::pos2(rect.left() + 31.0, rect.center().y + 9.0), Align2::LEFT_CENTER,
            subtitle, FontId::proportional(11.0), p.text_secondary);
    }
    response
}

fn settings_panel(ui: &mut Ui, p: &Palette, contents: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(p.bg_secondary).corner_radius(10).inner_margin(16).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 7.0;
        let visuals = ui.visuals_mut();
        visuals.extreme_bg_color = p.bg;
        visuals.widgets.inactive.bg_fill = p.bg;
        visuals.widgets.inactive.weak_bg_fill = p.bg;
        contents(ui);
    });
}

fn settings_form_row(ui: &mut Ui, label: &str, controls: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let label_size = Vec2::new(132.0, 30.0);
        ui.allocate_ui_with_layout(label_size, Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_size(label_size);
            if !label.is_empty() { ui.label(label); }
        });
        controls(ui);
    });
}

fn settings_field_width(ui: &Ui) -> f32 {
    ui.available_width().clamp(0.0, 300.0)
}

fn settings_provider(ui: &mut Ui, provider: &mut SyncProvider, enabled: bool) {
    settings_form_row(ui, "Provider", |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            egui::ComboBox::from_id_salt("workspace-storage-provider")
                .selected_text(provider.label())
                .width(settings_field_width(ui))
                .show_ui(ui, |ui| {
                    for choice in [SyncProvider::Dropbox, SyncProvider::S3,
                        #[cfg(target_os = "macos")]
                        SyncProvider::ICloud,
                    ] {
                        ui.selectable_value(provider, choice, choice.label());
                    }
                });
        });
    });
}

fn settings_dropbox_location(ui: &mut Ui, folder: &mut Option<String>) -> bool {
    let before = folder.clone();
    settings_form_row(ui, "Dropbox access", |ui| {
        egui::ComboBox::from_id_salt("dropbox-access")
            .selected_text(if folder.is_some() { "Full Dropbox" } else { "App folder" })
            .show_ui(ui, |ui| {
                if ui.selectable_label(folder.is_none(), "App folder").clicked() { *folder = None; }
                if ui.selectable_label(folder.is_some(), "Full Dropbox").clicked() {
                    folder.get_or_insert_with(String::new);
                }
            });
    });
    if let Some(path) = folder {
        settings_form_row(ui, "Dropbox folder", |ui| {
            ui.add(TextEdit::singleline(path).hint_text("/Shared/Team").desired_width(settings_field_width(ui)));
        });
        ui.label("Dropbox grants access to the whole account. Boar Note syncs within the chosen folder.");
    }
    before != *folder
}

fn editor_number(ui: &mut Ui, p: &Palette, label: &str, value: &mut f32,
                 range: std::ops::RangeInclusive<f32>, step: f32, unit: &str) -> bool {
    let initial = *value;
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(RichText::new("+").size(17.0).color(p.accent)).clicked() {
                *value = (*value + step).min(*range.end());
            }
            ui.add(egui::DragValue::new(value).range(range.clone()).speed(step).fixed_decimals(if step < 1.0 { 2 } else { 0 }).suffix(unit));
            if ui.button(RichText::new("−").size(17.0).color(p.accent)).clicked() {
                *value = (*value - step).max(*range.start());
            }
        });
    });
    initial != *value
}

impl BoarNoteApp {
    fn preferences(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<Action>) {
        let editor_palette;
        let editing_theme = self.prefs_tab == PrefTab::Themes && self.editing_theme.is_some();
        let p = if editing_theme {
            editor_palette = theme::by_name(if p.dark { "Moss Dark" } else { "Moss" });
            &editor_palette
        } else {
            p
        };
        let modal = egui::Modal::new(egui::Id::new("preferences"))
            .frame(theme::dialog_frame(ctx, p))
            .show(ctx, |ui| {
                if editing_theme {
                    *ui.visuals_mut() = theme::visuals(p);
                }
                let screen = ctx.screen_rect();
                let width = (screen.width() - 64.0).min(770.0);
                let height = (screen.height() - 120.0).min(540.0);
                ui.set_width(width);
                ui.set_height(height + 60.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Settings")
                                .size(theme::UI_TITLE)
                                .strong()
                                .color(p.heading()),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icons::icon_button(ui, Icon::Close, p.text_secondary, 16.0, "Close")
                            .clicked()
                        {
                            self.prefs_open = false;
                        }
                    });
                });
                ui.separator();
                ui.add_space(8.0);
                ui.horizontal_top(|ui| {
                    egui::Frame::new().fill(p.bg_secondary).corner_radius(10).inner_margin(10).show(ui, |ui| {
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.set_width(172.0);
                            ScrollArea::vertical().id_salt("settings-navigation").max_height(height).show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.label(RichText::new("App settings").strong().color(p.text_secondary));
                                for (tab, label, icon) in [
                                    (PrefTab::Editor, "Editor", Icon::Pen),
                                    (PrefTab::Sidebar, "Sidebar", Icon::List),
                                    (PrefTab::Themes, "Themes", Icon::Palette),
                                    (PrefTab::About, "About", Icon::Info),
                                ] {
                                    if settings_nav_row(ui, p, label, None, icon, self.prefs_tab == tab).clicked() {
                                        self.prefs_tab = tab;
                                    }
                                }
                                ui.add_space(8.0);
                                ui.separator();
                                if settings_nav_row(ui, p, "Workspaces", None, Icon::Workspace,
                                    matches!(self.prefs_tab, PrefTab::Workspaces | PrefTab::CreateWorkspace | PrefTab::OpenCloud)).clicked() {
                                    self.prefs_tab = PrefTab::Workspaces;
                                }
                                for workspace in &self.workspaces.entries {
                                    ui.push_id(&workspace.id, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.add_space(12.0);
                                            let active = workspace.id == self.workspaces.active;
                                            let sync = if active { self.store.settings.sync.clone() }
                                                       else { model::load_workspace_sync_settings(&workspace.id) };
                                            let subtitle = if sync.connected { sync.provider.label() } else { "On this device" };
                                            if settings_nav_row(ui, p, &workspace.name, Some(subtitle), Icon::Workspace,
                                                active && self.prefs_tab == PrefTab::WorkspaceDetails).clicked() {
                                                self.prefs_tab = PrefTab::WorkspaceDetails;
                                                actions.push(Action::OpenWorkspace(workspace.id.clone()));
                                            }
                                        });
                                    });
                                }
                            });
                        });
                    });
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        let content_width = ui.available_width() - 14.0;
                        ScrollArea::vertical()
                            .id_salt(("prefs-scroll", self.prefs_tab as u8, editing_theme))
                            .max_height(height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(content_width);
                                ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                                match self.prefs_tab {
                                    PrefTab::Editor => self.prefs_editor(ui, p),
                                    PrefTab::Sidebar => self.prefs_sidebar(ui, p),
                                    PrefTab::Themes => self.prefs_themes(ui, p, actions),
                                    PrefTab::Workspaces => self.prefs_workspace_overview(ui, p),
                                    PrefTab::WorkspaceDetails => self.prefs_workspaces(ui, p, actions),
                                    PrefTab::CreateWorkspace => self.prefs_create_workspace(ui, p, actions),
                                    PrefTab::OpenCloud => self.prefs_open_cloud(ui, p),
                                    PrefTab::About => self.prefs_about(ui, p, actions),
                                }
                                ui.add_space(18.0);
                            });
                    });
                });
            });
        if modal.backdrop_response.clicked() {
            self.prefs_open = false;
        }
    }

    fn prefs_sidebar(&mut self, ui: &mut Ui, p: &Palette) {
        prefs_heading(ui, p, "Sidebar", "Choose which filters appear above the tags in each workspace.");
        settings_panel(ui, p, |ui| {
            for (filter, collection) in Collection::SIDEBAR_FILTERS {
                let mut visible = self.store.settings.sidebar_filters.contains(&filter);
                if ui.checkbox(&mut visible, collection.title()).changed() {
                    if visible {
                        self.store.settings.sidebar_filters.insert(filter);
                    } else {
                        self.store.settings.sidebar_filters.remove(&filter);
                    }
                    self.mark_dirty();
                }
            }
        });
    }

    fn prefs_editor(&mut self, ui: &mut Ui, p: &Palette) {
        prefs_heading(
            ui,
            p,
            "Writing",
            "These settings change the page only, never the interface.",
        );
        ui.horizontal(|ui| {
            ui.label(RichText::new("Font").size(theme::UI_BODY).color(p.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                egui::ComboBox::from_id_salt("font-choice")
                    .width(150.0)
                    .selected_text(&self.store.settings.font_choice)
                    .show_ui(ui, |ui| {
                        for choice in ["System", "Serif", "Monospace"] {
                            if ui
                                .selectable_value(
                                    &mut self.store.settings.font_choice,
                                    choice.to_string(),
                                    choice,
                                )
                                .changed()
                            {
                                self.mark_dirty();
                            }
                        }
                    });
            });
        });
        if editor_number(ui, p, "Text size", &mut self.store.settings.font_size, 12.0..=26.0, 1.0, " pt") {
            self.mark_dirty();
        }
        if editor_number(ui, p, "Line spacing", &mut self.store.settings.line_height, 1.2..=2.2, 0.05, "×") {
            self.mark_dirty();
        }
        ui.add_space(8.0);
        ui.label("Line width");
        ui.horizontal(|ui| {
            for (width, paragraph_width) in [("Narrow", 22.0), ("Medium", 34.0), ("Wide", 48.0), ("Max", 64.0)] {
                let selected = self.store.settings.line_width == width;
                let (rect, response) = ui.allocate_exact_size(Vec2::new(82.0, 58.0), Sense::click());
                response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, width));
                let color = if selected { p.accent } else { p.text_secondary };
                ui.painter().rect_filled(rect, 7, if selected { theme::tint(p.bg_secondary, p.accent, 15) } else if response.hovered() { p.bg_tertiary } else { p.bg_secondary });
                if selected || response.has_focus() {
                    ui.painter().rect_stroke(rect, 7, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
                }
                ui.painter().text(egui::pos2(rect.center().x, rect.top() + 14.0), Align2::CENTER_CENTER,
                    width, FontId::proportional(theme::UI_HELP), if selected { p.text } else { p.text_secondary });
                let x = rect.center().x - paragraph_width / 2.0;
                for (line, ratio) in [1.0, 1.0, 0.65].into_iter().enumerate() {
                    let y = rect.top() + 30.0 + line as f32 * 6.0;
                    ui.painter().line_segment([egui::pos2(x, y), egui::pos2(x + paragraph_width * ratio, y)],
                        Stroke::new(1.8, color));
                }
                if response.clicked() {
                    self.store.settings.line_width = width.to_owned();
                    self.mark_dirty();
                }
            }
        });
        ui.add_space(16.0);
        prefs_heading(ui, p, "Saving", "");
        ui.horizontal(|ui| {
            ui.label("Autosave delay");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut secs = self.store.settings.autosave_secs;
                if ui.add(egui::DragValue::new(&mut secs).range(1..=10).suffix(" s")).changed() {
                    self.store.settings.autosave_secs = secs;
                    self.mark_dirty();
                }
            });
        });
        ui.add_space(16.0);
        prefs_heading(ui, p, "Reading and focus", "");
        if pref_toggle(ui, p, "Typewriter mode", "Keep the writing line near the center.",
            &mut self.store.settings.typewriter) {
            self.mark_dirty();
        }
        if pref_toggle(ui, p, "Focus mode", "Hide the sidebar and note list.",
            &mut self.store.settings.focus_mode) {
            self.mark_dirty();
        }
        if pref_toggle(ui, p, "Open in reading view", "Start notes in the finished, rendered page.",
            &mut self.store.settings.preview) {
            self.mark_dirty();
        }
        if pref_toggle(ui, p, "Hide Markdown markers", "Markers appear only on the caret's line.",
            &mut self.store.settings.live_preview) {
            self.mark_dirty();
        }
        ui.add_space(16.0);
        ui.separator();
        if ui.button("Reset to defaults").clicked() {
            self.store.settings.reset_editor_preferences();
            self.mark_dirty();
        }
    }

    fn prefs_themes(&mut self, ui: &mut Ui, p: &Palette, actions: &mut Vec<Action>) {
        if self.editing_theme.is_some() {
            self.custom_theme_editor(ui, p);
            return;
        }
        let active = self.palette(ui.ctx());
        prefs_heading(
            ui,
            p,
            "Themes",
            "A paper for light and another for dark. Changes apply immediately.",
        );
        ui.horizontal(|ui| {
            if pref_toggle(
                ui,
                p,
                "Follow the system appearance",
                "Switch between the two chosen papers automatically.",
                &mut self.store.settings.follow_system,
            ) {
                self.mark_dirty();
            }
        });
        ui.add_space(12.0);
        // One group at a time keeps every dark paper visible without
        // pushing them below a long light list.
        let (seg, _) = ui.allocate_exact_size(Vec2::new(180.0, 30.0), Sense::hover());
        ui.painter().rect_filled(seg, CornerRadius::same(8), p.bg_secondary);
        for (i, (label, dark)) in [("Light", false), ("Dark", true)].iter().enumerate() {
            let cell = Rect::from_min_size(
                egui::pos2(seg.left() + 2.0 + i as f32 * 88.0, seg.top() + 2.0),
                Vec2::new(86.0, 26.0),
            );
            let selected = self.prefs_theme_dark == *dark;
            if selected {
                ui.painter().rect_filled(cell, CornerRadius::same(6), p.bg);
                ui.painter().rect_stroke(cell, CornerRadius::same(6),
                    Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            }
            ui.painter().text(
                cell.center(),
                Align2::CENTER_CENTER,
                *label,
                FontId::proportional(theme::UI_BODY),
                if selected { p.text } else { p.text_secondary },
            );
            let resp = ui.interact(cell, ui.id().with(("theme-group", dark)), Sense::click());
            if resp.clicked() {
                self.prefs_theme_dark = *dark;
            }
        }
        ui.add_space(10.0);
        self.theme_grid(ui, p, actions, self.prefs_theme_dark);
        ui.add_space(12.0);
        let custom = self.store.settings.custom_themes.iter().any(|theme| theme.name == active.name);
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, active.accent);
            let title = format!("Using {}", active.name);
            let font = FontId::proportional(theme::UI_HELP);
            let width = (ui.available_width() - if custom { 132.0 } else { 86.0 }).max(24.0);
            let label = fit_text(ui, &title, font.clone(), width);
            ui.label(RichText::new(label).font(font).color(p.text_secondary))
                .on_hover_text(title);
            if ui.link("Customize").clicked() {
                let name = if custom {
                    active.name.to_string()
                } else {
                    let name = self.store.settings.duplicate_theme(&active);
                    self.mark_dirty();
                    name
                };
                self.prefs_theme_dark = active.dark;
                self.editing_theme = Some(ThemeEditor { draft_name: name.clone(), name, name_error: None });
            }
            if custom && ui.link("Delete").clicked() {
                self.dialog = Some(Dialog::DeleteTheme(active.name.to_string()));
            }
        });
    }

    fn custom_theme_editor(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mut editor) = self.editing_theme.take() else { return };
        let was_active = self.palette(ui.ctx()).name == editor.name;
        let Some(palette) = self.store.settings.custom_themes.iter_mut().find(|theme| theme.name == editor.name) else {
            return;
        };
        let go_back = ui.button("Back to themes").clicked();
        prefs_heading(ui, p, &editor.name, "Base colors update related colors automatically. Changes apply immediately.");
        let mut dark = palette.dark;
        let mut commit_name = go_back;
        ui.horizontal(|ui| {
            let label = ui.label("Name");
            let field = ui.add(TextEdit::singleline(&mut editor.draft_name).desired_width(200.0))
                .labelled_by(label.id);
            commit_name |= field.lost_focus()
                || (field.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if field.changed() {
                editor.name_error = None;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Appearance");
            ui.selectable_value(&mut dark, false, "Light");
            ui.selectable_value(&mut dark, true, "Dark");
        });

        let before = palette.clone();
        egui::Grid::new("base-theme-colors").spacing(Vec2::new(16.0, 7.0)).show(ui, |ui| {
            for (label, color) in [
                ("Paper", &mut palette.bg),
                ("Text", &mut palette.text),
                ("Secondary text", &mut palette.text_secondary),
                ("Sidebar background", &mut palette.sidebar_bg),
                ("Sidebar text", &mut palette.sidebar_text),
                ("Accent", &mut palette.accent),
                ("Links", &mut palette.link),
                ("Highlight", &mut palette.highlight),
            ] {
                theme_color_row(ui, label, color);
            }
        });
        palette.derive_colors(&before);
        ui.collapsing("Advanced", |ui| {
            egui::Grid::new("advanced-theme-colors").spacing(Vec2::new(16.0, 7.0)).show(ui, |ui| {
                for (label, color) in [
                    ("Secondary background", &mut palette.bg_secondary),
                    ("Control hover background", &mut palette.bg_tertiary),
                    ("Muted text", &mut palette.text_tertiary),
                    ("Text selection", &mut palette.selection),
                    ("Sidebar hover background", &mut palette.sidebar_bg2),
                    ("Selected sidebar text", &mut palette.sidebar_text2),
                    ("Sidebar icons", &mut palette.sidebar_icon),
                    ("Sidebar selection", &mut palette.sidebar_selected),
                    ("Note list background", &mut palette.notes_bg),
                    ("Selected note background", &mut palette.notes_selected),
                    ("Toolbar", &mut palette.toolbar_bg),
                    ("Borders", &mut palette.border),
                    ("Code background", &mut palette.code_bg),
                    ("Highlighted text", &mut palette.highlight_text),
                ] {
                    theme_color_row(ui, label, color);
                }
            });
        });
        let issues: Vec<_> = palette.low_contrast_roles().collect();
        if !issues.is_empty() {
            ui.label(RichText::new(format!("Low contrast: {}", issues.join(", "))).color(p.link));
        }
        let colors_changed = *palette != before;
        let appearance_changed = dark != palette.dark;
        let name_changed = commit_name && editor.draft_name.trim() != editor.name;
        if appearance_changed || name_changed {
            let name = if name_changed { editor.draft_name.trim() } else { &editor.name };
            match self.store.settings.update_custom_theme(&editor.name, name, dark) {
                Ok(()) => {
                    editor.name = name.to_owned();
                    editor.draft_name = editor.name.clone();
                    editor.name_error = None;
                    self.prefs_theme_dark = dark;
                    if appearance_changed && was_active {
                        self.store.settings.select_theme(&editor.name);
                    }
                    self.mark_dirty();
                }
                Err(error) => editor.name_error = Some(error),
            }
        }
        if let Some(error) = editor.name_error {
            ui.label(RichText::new(error).color(p.link));
        }
        if colors_changed {
            self.mark_dirty();
        }
        if !go_back || editor.name_error.is_some() {
            self.editing_theme = Some(editor);
        }
    }

    fn theme_grid(&mut self, ui: &mut Ui, p: &Palette, actions: &mut Vec<Action>, dark: bool) {
        let themes: Vec<&theme::Palette> =
            self.store.settings.themes().filter(|t| t.dark == dark).collect();
        let card_width = (ui.available_width() - 20.0) / 3.0;
        egui::Grid::new(if dark { "dark-themes" } else { "light-themes" })
            .num_columns(3)
            .spacing(Vec2::new(10.0, 8.0))
            .show(ui, |ui| {
                for (i, t) in themes.iter().enumerate() {
                    let selected = p.name == t.name;
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(card_width, 58.0), Sense::click());
                    ui.painter().rect_filled(rect, CornerRadius::same(8), t.bg);
                    let side = Rect::from_min_size(rect.min, Vec2::new(26.0, rect.height()));
                    ui.painter().rect_filled(
                        side,
                        CornerRadius { nw: 8, sw: 8, ne: 0, se: 0 },
                        t.sidebar_bg,
                    );
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(8),
                        Stroke::new(
                            if selected { 2.0 } else { 1.0 },
                            if selected { p.accent }
                            else if resp.hovered() { p.text_tertiary }
                            else { p.border },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter()
                        .circle_filled(rect.min + Vec2::new(40.0, 20.0), 5.2, t.accent);
                    let title_font = FontId::new(theme::UI_HELP, editor::family("System", true));
                    let title = fit_text(ui, t.name.as_ref(), title_font.clone(), card_width - 68.0);
                    ui.painter().text(
                        rect.min + Vec2::new(52.0, 17.0),
                        Align2::LEFT_CENTER,
                        title,
                        title_font,
                        t.text,
                    );
                    resp.clone().on_hover_text(t.name.as_ref());
                    for (ci, c) in [t.text_secondary, t.bg_secondary, t.accent]
                        .iter()
                        .enumerate()
                    {
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                rect.min + Vec2::new(52.0 + ci as f32 * 16.0, 31.0),
                                Vec2::new(12.0, 5.0),
                            ),
                            CornerRadius::same(2),
                            *c,
                        );
                    }
                    if selected {
                        let badge = egui::pos2(rect.right() - 12.0, rect.top() + 12.0);
                        ui.painter().circle_filled(badge, 7.0, t.accent);
                        ui.painter().line_segment(
                            [badge + Vec2::new(-3.2, 0.2), badge + Vec2::new(-0.8, 2.8)],
                            Stroke::new(1.6, t.accent_text()),
                        );
                        ui.painter().line_segment(
                            [badge + Vec2::new(-0.8, 2.8), badge + Vec2::new(3.4, -2.6)],
                            Stroke::new(1.6, t.accent_text()),
                        );
                    }
                    if resp.clicked() {
                        actions.push(Action::Theme(t.name.to_string()));
                        self.prefs_theme_dark = dark;
                    }
                    if (i + 1) % 3 == 0 {
                        ui.end_row();
                    }
                }
            });
    }

    fn open_workspace(&mut self, id: &str) -> Result<(), String> {
        self.open_workspace_with_note(id, None).map(|_| ())
    }

    fn open_workspace_with_note(&mut self, id: &str, required_note: Option<&str>) -> Result<bool, String> {
        if id == self.workspaces.active {
            return Ok(required_note.is_none_or(|note| self.store.note(note).is_some()));
        }
        #[cfg(feature = "excalidraw")]
        if self.drawing.as_ref().is_some_and(|drawing| drawing.standalone) {
            return Err("Finish saving the drawing before switching workspaces.".into());
        }
        if self.cloud_connect.is_some() {
            return Err("Finish connecting this workspace before switching workspaces.".into());
        }
        if !self.workspaces.entries.iter().any(|entry| entry.id == id) {
            return Err("Workspace not found.".into());
        }
        if self.dirty {
            self.save_now();
            if self.dirty { return Err("Could not save this workspace.".into()); }
        }
        let _lock = model::lock_library().map_err(|error| error.to_string())?;
        let library = model::workspace_directory(id).join("library.json");
        let saved = Self::read_workspace_library(&library)?;
        if required_note.is_some_and(|note| saved.as_ref().is_none_or(|store| store.note(note).is_none())) {
            return Ok(false);
        }
        let mut registry = self.workspaces.clone();
        registry.active = id.into();
        registry.save()?;
        if !self.store.settings.sync.last_message.is_empty() {
            self.inactive_sync_errors.insert(self.workspaces.active.clone());
        }
        self.inactive_sync_errors.remove(id);
        self.remember_open_note();
        model::set_workspace(id);
        let mut store = Store::load_or_seed(false);
        store.settings = self.store.settings.clone();
        store.settings.sync = model::load_sync_settings();
        self.store = store;
        self.library_revision = Self::library_revision();
        self.workspaces = registry;
        self.workspace_expanded = true;
        self.collapsed_tags.clear();
        self.html_text_view = None;
        self.selected = None;
        self.note_selection = None;
        self.page_scroll = None;
        self.restore_location = None;
        self.page_caret = None;
        self.collection = Collection::All;
        self.search.clear();
        self.replace_query.clear();
        self.find_query.clear();
        self.last_cursor = (usize::MAX / 2, usize::MAX / 2);
        self.passwords.clear();
        self.folds_by_note.clear();
        self.images = Default::default();
        self.pdf_cache.borrow_mut().clear();
        self.attachment_selection = None;
        self.attachment_scans = None;
        self.attachment_cleanup = self.sync_workers.get(id)
            .map(|worker| worker.eligible.clone()).unwrap_or_default();
        self.s3_keys = Default::default();
        self.sync_pull = None;
        self.note_sync_pending = true;
        self.dialog = None;
        self.export_open = false;
        self.quick_open = false;
        self.restore_open_note();
        self.ensure_selection();
        Ok(true)
    }

    fn prefs_workspace_overview(&mut self, ui: &mut Ui, p: &Palette) {
        prefs_heading(ui, p, "Workspaces", "Keep separate collections of notes on this device or in the cloud.");
        for (page, heading, detail, button, icon) in [
            (PrefTab::CreateWorkspace, "Create a workspace", "Start with an empty library.", "Create", Icon::Plus),
            (PrefTab::OpenCloud, "Open from Cloud", "Find an existing workspace in cloud storage.", "Browse", Icon::Download),
        ] {
            settings_panel(ui, p, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                    icons::paint(ui.painter(), rect.shrink(4.0), icon, p.accent);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(heading).strong());
                        ui.label(RichText::new(detail).size(theme::UI_HELP).color(p.text_secondary));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(settings_primary(p, button).min_size(Vec2::new(96.0, 30.0))).clicked() {
                            if page == PrefTab::OpenCloud && self.cloud_open.job.is_none() {
                                self.cloud_open = CloudOpen::default();
                            }
                            self.prefs_tab = page;
                        }
                    });
                });
            });
        }
        if ui.button("Import workspace").clicked() {
            if let Some(path) = rfd::FileDialog::new().add_filter("Boar Note workspace", &["zip"]).pick_file() {
                match self.import_workspace(&path) {
                    Ok(()) => self.toast("Workspace imported"),
                    Err(error) => self.toast(error),
                }
            }
        }
    }

    fn prefs_workspaces(&mut self, ui: &mut Ui, p: &Palette, actions: &mut Vec<Action>) {
        let current = self.workspaces.current().clone();
        let detail = if self.store.settings.sync.connected { self.store.settings.sync.provider.label() } else { "On this device" };
        prefs_heading(ui, p, &current.name, detail);
        ui.horizontal(|ui| {
            if ui.button("Export workspace").clicked() { self.export_workspace(); }
            if current.id != model::DEFAULT_WORKSPACE
                && ui.button(RichText::new("Delete workspace").color(ui.visuals().error_fg_color)).clicked()
            {
                self.dialog = Some(Dialog::Workspace(current, WorkspaceConfirmation::DeleteLocal));
            }
        });
        self.prefs_sync(ui, p, actions);
    }

    fn remove_local_workspace(&mut self, workspace: &model::Workspace) -> Result<(), String> {
        if self.workspaces.active != workspace.id || workspace.id == model::DEFAULT_WORKSPACE {
            return Err("Open the workspace you want to delete first.".into());
        }
        if self.syncing_current_workspace() || self.cloud_connect.is_some() {
            return Err("Wait for synchronization to finish before removing this workspace.".into());
        }
        if self.store.settings.sync.connected {
            self.disconnect_current_workspace()?;
        }
        self.open_workspace(model::DEFAULT_WORKSPACE)?;
        let mut registry = self.workspaces.clone();
        registry.entries.retain(|entry| entry.id != workspace.id);
        registry.save()?;
        self.workspaces = registry;
        self.sync_caches.remove(&workspace.id);
        self.inactive_sync_errors.remove(&workspace.id);
        self.sync_attempts.remove(&workspace.id);
        let directory = model::workspace_directory(&workspace.id);
        if directory.exists() { std::fs::remove_dir_all(directory).map_err(|error| error.to_string())?; }
        Ok(())
    }

    fn disconnect_current_workspace(&mut self) -> Result<(), String> {
        if self.syncing_current_workspace() || self.cloud_connect.is_some() {
            return Err("Wait for synchronization to finish before disconnecting this workspace.".into());
        }
        sync::forget_token(self.store.settings.sync.provider)?;
        Self::clear_sync_connection(&mut self.store.settings.sync);
        self.sync_caches.remove(&self.workspaces.active);
        self.mark_dirty();
        Ok(())
    }

    fn clear_sync_connection(settings: &mut model::SyncSettings) {
        settings.connected = false;
        settings.account.clear();
        settings.icloud_location = None;
        settings.last_sync = None;
        settings.last_message.clear();
    }

    fn prefs_create_workspace(&mut self, ui: &mut Ui, p: &Palette, actions: &mut Vec<Action>) {
        prefs_heading(ui, p, "Create workspace", "");
        let mut create = false;
        settings_panel(ui, p, |ui| {
            settings_form_row(ui, "Workspace name", |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.workspace_name)
                    .hint_text(RichText::new("e.g. Studio").color(p.text_tertiary))
                    .margin(Margin::symmetric(10, 7)).desired_width((settings_field_width(ui) - 20.0).max(0.0)));
            });
            settings_form_row(ui, "", |ui| {
                create = ui.add_enabled(!self.workspace_name.trim().is_empty(), settings_primary(p, "Create workspace")).clicked();
            });
        });
        if create {
            let id = model::new_workspace_id();
            let mut registry = self.workspaces.clone();
            registry.entries.push(model::Workspace { id: id.clone(), name: self.workspace_name.trim().into() });
            match registry.save() {
                Ok(()) => {
                    self.workspaces = registry;
                    self.workspace_name.clear();
                    self.prefs_tab = PrefTab::WorkspaceDetails;
                    actions.push(Action::OpenWorkspace(id));
                }
                Err(error) => self.toast(error),
            }
        }
    }

    fn poll_cloud_open(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.cloud_open.job else { return };
        let result = match job.done.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Disconnected) => Err("Cloud connection stopped unexpectedly.".into()),
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
        };
        let cancelled = job.cancelled.load(Ordering::Relaxed);
        self.cloud_open.job = None;
        self.cloud_open.deleting = None;
        if cancelled { return; }
        match result {
            #[cfg(target_os = "macos")]
            Ok(CloudOpenEvent::Sharing(result)) => {
                if let Err(error) = result { self.toast(error); }
            }
            Ok(CloudOpenEvent::Catalog(catalog)) => {
                self.cloud_open.keys = Default::default();
                self.cloud_open.catalog = Some(catalog);
            }
            Ok(CloudOpenEvent::Deleted(id)) => {
                if let Some(catalog) = &mut self.cloud_open.catalog {
                    catalog.entries.retain(|entry| entry.id != id);
                    let active = self.workspaces.active == id;
                    let mut settings = if active { self.store.settings.sync.clone() }
                        else { model::load_workspace_sync_settings(&id) };
                    if settings.connected && settings.provider == SyncProvider::ICloud
                        && settings.account == catalog.settings.account
                        && settings.icloud_location.as_ref().is_none_or(|location| location.owner.is_empty() && location.workspace == id)
                    {
                        Self::clear_sync_connection(&mut settings);
                        self.sync_caches.remove(&id);
                        if let Err(error) = model::save_workspace_sync_settings(&id, &settings) {
                            if active {
                                self.store.settings.sync = settings;
                                self.mark_dirty();
                            }
                            self.toast(format!("Deleted from iCloud. Could not save the local connection: {error}"));
                            return;
                        }
                        self.inactive_sync_errors.remove(&id);
                        if active { self.store.settings.sync = settings; }
                    }
                }
                self.toast("Workspace deleted from iCloud");
            }
            Ok(CloudOpenEvent::Linked(workspace, settings)) => {
                if self.workspaces.entries.iter().any(|entry| entry.id == workspace.id) {
                    self.cloud_open.error = "This workspace is already on this device. Use the workspace selector to open it.".into();
                    return;
                }
                if let Err(error) = model::save_workspace_sync_settings(&workspace.id, &settings) {
                    self.cloud_open.error = error;
                    return;
                }
                let mut registry = self.workspaces.clone();
                registry.entries.push(workspace.clone());
                if let Err(error) = registry.save() {
                    self.cloud_open.error = error;
                    return;
                }
                self.workspaces = registry;
                match self.open_workspace(&workspace.id) {
                    Ok(()) => {
                        self.cloud_open = CloudOpen::default();
                        self.prefs_tab = PrefTab::WorkspaceDetails;
                        self.start_sync(false, ctx);
                    }
                    Err(error) => self.cloud_open.error = error,
                }
            }
            Err(error) => self.cloud_open.error = error,
        }
    }

    fn prefs_open_cloud(&mut self, ui: &mut Ui, p: &Palette) {
        prefs_heading(ui, p, "Open from Cloud", "Choose the storage location for the workspace.");
        if !self.cloud_open.error.is_empty() {
            ui.label(RichText::new(&self.cloud_open.error).color(ui.visuals().error_fg_color));
        }
        if let Some(job) = &self.cloud_open.job {
            settings_panel(ui, p, |ui| {
                ui.horizontal(|ui| {
                    let cancellable = self.cloud_open.catalog.is_none() && self.cloud_open.settings.provider == SyncProvider::Dropbox;
                    let status = if self.cloud_open.deleting.is_some() {
                        "Deleting workspace from iCloud…"
                    } else { "Connecting to cloud storage…" };
                    job.show_progress(ui, status, cancellable);
                });
            });
            return;
        }
        if let Some(catalog) = &self.cloud_open.catalog {
            let mut selected = None;
            settings_panel(ui, p, |ui| {
                if catalog.entries.is_empty() {
                    ui.label("No workspaces found in this cloud location.");
                } else {
                    ui.label(RichText::new("Cloud workspaces").strong());
                    for workspace in &catalog.entries {
                        let already_on_device = self.workspaces.entries.iter().any(|entry| entry.id == workspace.id);
                        ui.push_id(&workspace.id, |ui| {
                            let status = already_on_device.then_some("On this device");
                            let size = Vec2::new(ui.available_width(), if status.is_some() { 46.0 } else { 34.0 });
                            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                                if catalog.can_delete(&workspace.id)
                                    && ui.button("Delete from iCloud").clicked()
                                {
                                    self.dialog = Some(Dialog::Workspace(workspace.clone(), WorkspaceConfirmation::DeleteICloud));
                                }
                                if ui.add_enabled_ui(!already_on_device, |ui| {
                                    settings_nav_row(ui, p, &workspace.name, status, Icon::Workspace, false).clicked()
                                }).inner {
                                    selected = Some(workspace.clone());
                                }
                            });
                        });
                    }
                }
            });
            if let Some(workspace) = selected {
                if model::load_workspace_sync_settings(&workspace.id).connected {
                    self.cloud_open.error = "This workspace is already linked on this device. Use the workspace selector to open it.".into();
                } else if self.sync_workers.contains_key(&workspace.id) || self.cloud_connect.is_some() {
                    self.cloud_open.error = "Wait for synchronization to finish before linking a workspace.".into();
                } else {
                    let catalog = catalog.clone();
                    let (tx, rx) = mpsc::channel();
                    self.cloud_open.job = Some(CloudJob { done: rx, cancelled: Arc::default() });
                    std::thread::spawn(move || {
                        let outcome = catalog.link(&workspace)
                            .map(|settings| CloudOpenEvent::Linked(workspace, settings));
                        let _ = tx.send(outcome);
                    });
                }
            }
            if ui.button("Change cloud connection").clicked() { self.cloud_open.catalog = None; }
            return;
        }
        let mut find = false;
        settings_panel(ui, p, |ui| {
            settings_provider(ui, &mut self.cloud_open.settings.provider, true);
            if self.cloud_open.settings.provider == SyncProvider::S3 {
                Self::s3_fields(ui, p, &mut self.cloud_open.settings.s3, &mut self.cloud_open.keys, true);
            } else if self.cloud_open.settings.provider == SyncProvider::Dropbox {
                settings_dropbox_location(ui, &mut self.cloud_open.settings.dropbox_folder);
            } else {
                settings_form_row(ui, "Invitation link", |ui| {
                    ui.add(TextEdit::singleline(&mut self.cloud_open.invitation).hint_text("Optional iCloud share link"));
                });
            }
            settings_form_row(ui, "", |ui| {
                find = ui.add_enabled(self.cloud_connect.is_none(), settings_primary(p, "Find workspaces")).clicked();
            });
        });
        if find {
            self.begin_cloud_discovery();
        }
    }

    fn begin_cloud_discovery(&mut self) {
        self.cloud_open.error.clear();
        let settings = self.cloud_open.settings.clone();
        let keys = self.cloud_open.keys.clone();
        let invitation = self.cloud_open.invitation.trim().to_owned();
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cloud_open.job = Some(CloudJob { done: rx, cancelled: cancelled.clone() });
        std::thread::spawn(move || {
            let result = if settings.provider == SyncProvider::ICloud {
                sync::discover_icloud(settings, &invitation)
            } else {
                sync::discover(settings, keys, &cancelled)
            };
            let _ = tx.send(result.map(|catalog| CloudOpenEvent::Catalog(Box::new(catalog))));
        });
    }

    fn begin_icloud_deletion(&mut self, workspace: &model::Workspace) -> Result<(), String> {
        if self.cloud_open.job.is_some() || self.cloud_connect.is_some() || self.sync_workers.contains_key(&workspace.id) {
            return Err("Wait for synchronization to finish before deleting this workspace.".into());
        }
        let catalog = self.cloud_open.catalog.as_ref().filter(|catalog| catalog.can_delete(&workspace.id))
            .ok_or("Only the iCloud workspace owner can delete it.")?.clone();
        let id = workspace.id.clone();
        self.cloud_open.error.clear();
        self.cloud_open.deleting = Some(id.clone());
        let (tx, rx) = mpsc::channel();
        self.cloud_open.job = Some(CloudJob { done: rx, cancelled: Arc::default() });
        std::thread::spawn(move || {
            let _ = tx.send(catalog.delete(&id).map(|()| CloudOpenEvent::Deleted(id)));
        });
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn begin_icloud_sharing(&mut self) {
        let account = self.store.settings.sync.account.clone();
        let workspace = self.workspaces.current().clone();
        let (tx, rx) = mpsc::channel();
        self.cloud_open.job = Some(CloudJob { done: rx, cancelled: Arc::default() });
        std::thread::spawn(move || {
            let result = crate::icloud::show_sharing(&account, &workspace.id, &workspace.name);
            let _ = tx.send(Ok(CloudOpenEvent::Sharing(result)));
        });
    }

    fn s3_fields(ui: &mut Ui, p: &Palette, settings: &mut crate::s3::Settings, keys: &mut crate::s3::Keys, enabled: bool) -> bool {
        ui.add_enabled_ui(enabled, |ui| {
            let mut changed = false;
            for (label, field, hint, secret) in [
                ("Endpoint", &mut settings.endpoint, "https://s3.eu-central-1.amazonaws.com", false),
                ("Region", &mut settings.region, "us-east-1", false),
                ("Bucket", &mut settings.bucket, "Existing bucket", false),
                ("Prefix", &mut settings.prefix, "boarnote", false),
                ("Access key ID", &mut keys.access, "", false),
                ("Secret access key", &mut keys.secret, "", true),
            ] {
                settings_form_row(ui, label, |ui| {
                    let response = ui.add(TextEdit::singleline(field).hint_text(RichText::new(hint).color(p.text_tertiary))
                        .password(secret).margin(Margin::symmetric(10, 7))
                        .desired_width((settings_field_width(ui) - 20.0).max(0.0)));
                    if !hint.is_empty() { changed |= response.changed(); }
                });
            }
            settings_form_row(ui, "Addressing", |ui| {
                changed |= ui.checkbox(&mut settings.path_style, "Use path style").changed();
            });
            changed
        }).inner
    }

    fn prefs_sync(&mut self, ui: &mut Ui, p: &Palette, actions: &mut Vec<Action>) {
        let connecting = self.cloud_connect.is_some();
        let connected = self.store.settings.sync.connected;
        let syncing = self.syncing_current_workspace();
        settings_panel(ui, p, |ui| {
            ui.label(RichText::new("Storage").strong());
            let mut provider = self.store.settings.sync.provider;
            settings_provider(ui, &mut provider, !connected && !connecting);
            if provider != self.store.settings.sync.provider {
                self.store.settings.sync.provider = provider;
                self.store.settings.sync.icloud_location = None;
                self.store.settings.sync.last_sync = None;
                self.store.settings.sync.last_message.clear();
                self.mark_dirty();
            }
            if provider == SyncProvider::S3 && !connected
                && Self::s3_fields(ui, p, &mut self.store.settings.sync.s3, &mut self.s3_keys, !connecting)
            {
                self.mark_dirty();
            }
            if provider == SyncProvider::Dropbox && !connected && !connecting
                && settings_dropbox_location(ui, &mut self.store.settings.sync.dropbox_folder)
            {
                self.mark_dirty();
            }
            let sync = &self.store.settings.sync;
            let own_icloud = connected && provider == SyncProvider::ICloud &&
                sync.icloud_location.as_ref().is_none_or(|location| location.owner.is_empty());
            #[cfg(target_os = "macos")]
            let can_share = own_icloud && sync.last_sync.is_some() && self.cloud_open.job.is_none();
            if connected {
                if provider == SyncProvider::ICloud {
                    settings_form_row(ui, "Account", |ui| { ui.label(if own_icloud { "iCloud" } else { "Shared via iCloud" }); });
                } else {
                    settings_form_row(ui, "Account", |ui| { ui.label(&sync.account); });
                }
                if provider == SyncProvider::Dropbox {
                    if let Some(folder) = &sync.dropbox_folder {
                        settings_form_row(ui, "Dropbox folder", |ui| { ui.label(folder); });
                    }
                }
                if let Some(last) = sync.last_sync {
                    settings_form_row(ui, "Last sync", |ui| { ui.label(model::format_long_date(last)); });
                }
            }
            if !sync.last_message.is_empty() {
                ui.label(RichText::new(&sync.last_message).size(theme::UI_HELP).color(p.text_secondary));
            }
            settings_form_row(ui, "", |ui| {
                if let Some(job) = &self.cloud_connect {
                    if provider == SyncProvider::Dropbox {
                        job.show_progress(ui, "Complete sign-in in your browser", true);
                    } else {
                        job.show_progress(ui, if provider == SyncProvider::ICloud { "Checking iCloud access…" }
                            else { "Checking bucket access…" }, false);
                    }
                } else if syncing {
                    ui.spinner();
                    ui.label("Syncing…");
                } else if connected {
                    if ui.add(settings_primary(p, "Sync now")).clicked() { actions.push(Action::SyncNow); }
                    #[cfg(target_os = "macos")]
                    if own_icloud && ui.add_enabled(can_share, egui::Button::new("Share workspace"))
                        .on_disabled_hover_text("Sync this workspace before sharing it.").clicked()
                    {
                        self.begin_icloud_sharing();
                    }
                    if ui.button("Disconnect").clicked() {
                        self.dialog = Some(Dialog::Workspace(self.workspaces.current().clone(), WorkspaceConfirmation::Disconnect));
                    }
                } else if ui.add_enabled(self.cloud_open.job.is_none(), settings_primary(p, &format!("Connect {}", provider.label()))).clicked() {
                    self.begin_cloud_connect();
                }
            });
        });

        settings_panel(ui, p, |ui| {
            ui.label(RichText::new("Schedule").strong());
            settings_form_row(ui, "Automatic sync", |ui| {
                if ui.checkbox(&mut self.store.settings.sync.auto_sync, "While the app is open").changed() { self.mark_dirty(); }
            });
            if self.store.settings.sync.auto_sync {
                settings_form_row(ui, "Check interval", |ui| {
                    if ui.add(egui::DragValue::new(&mut self.store.settings.sync.interval_secs).range(15..=3600).suffix(" s")).changed() {
                        self.mark_dirty();
                    }
                });
            }
        });
    }

    fn prefs_about(&self, ui: &mut Ui, p: &Palette, actions: &mut Vec<Action>) {
        settings_panel(ui, p, |ui| self.about_content(ui, p));
        ui.horizontal_wrapped(|ui| {
            if ui.button("Keyboard shortcuts").clicked() {
                actions.push(Action::Shortcuts);
            }
            if ui.button("Open my notes folder").clicked() {
                let _ = open_path(&model::data_dir());
            }
        });
    }

    fn about_content(&self, ui: &mut Ui, p: &Palette) {
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
            paint_logo(ui, rect, &self.logo);
            ui.vertical(|ui| {
                ui.label(RichText::new(model::APP_NAME).size(24.0).strong().color(p.heading()));
                ui.label(RichText::new(format!("Version {}", model::VERSION)).color(p.text_secondary));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label("By");
                    ui.hyperlink_to("Emanuele Longo", "http://apps.0x7f.it/");
                });
            });
        });
        ui.add_space(6.0);
        ui.label(RichText::new("A local-first Markdown notebook.").color(p.text_secondary));
        ui.separator();
        for (label, url) in [
            ("Boar Note website", "https://boar.0x7f.it/"),
            ("Source code on GitHub", "https://github.com/emanuelelongo/boar"),
            ("Support", "https://github.com/emanuelelongo/boar/issues"),
            ("Privacy policy", "https://boar.0x7f.it/privacy.html"),
            ("License", "https://github.com/emanuelelongo/boar/blob/main/LICENSE"),
        ] {
            ui.hyperlink_to(label, url);
        }
    }
}

impl BoarNoteApp {
    fn export_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        let modal = egui::Modal::new(egui::Id::new("export-note"))
            .frame(theme::dialog_frame(ctx, p))
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Export note").size(21.0).strong().color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icons::icon_button(ui, Icon::Close, p.text_secondary, 13.0, "Close").clicked() {
                            self.export_open = false;
                        }
                    });
                });
                ui.label(RichText::new("The note keeps its Markdown tags and links in every format.").size(theme::UI_BODY).color(p.text_secondary));
                ui.add_space(12.0);
                ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 220.0).max(240.0))
                    .show(ui, |ui| {
                        for format in [ExportFormat::Markdown, ExportFormat::Html, ExportFormat::Text, ExportFormat::Rtf, ExportFormat::Docx, ExportFormat::Epub, ExportFormat::Jpg, ExportFormat::TextBundle, ExportFormat::Json] {
                            let selected = self.export_format == format;
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
                            if selected {
                                ui.painter().rect_filled(rect, CornerRadius::same(6), p.bg_secondary);
                                ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(rect, CornerRadius::same(6), p.bg_secondary);
                            }
                            ui.painter().text(rect.min + Vec2::new(12.0, 13.0), Align2::LEFT_TOP, format.label(), FontId::proportional(theme::UI_BODY), p.text);
                            ui.painter().text(rect.min + Vec2::new(12.0, 30.0), Align2::LEFT_TOP, format.description(), FontId::proportional(theme::UI_HELP), p.text_secondary);
                            ui.painter().text(rect.right_top() + Vec2::new(-12.0, 13.0), Align2::RIGHT_TOP, format!(" .{ext} ", ext = format.extension()), FontId::proportional(theme::UI_HELP), p.text_secondary);
                            if resp.clicked() {
                                self.export_format = format;
                            }
                        }
                    });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(egui::Button::new(RichText::new("Export").size(theme::UI_BODY).color(p.accent_text())).fill(p.accent).corner_radius(CornerRadius::same(6)))
                        .clicked()
                    {
                        self.do_export(self.export_format);
                    }
                    if ui.button("Copy as Markdown").clicked() {
                        self.copy_selected(ctx, CopyKind::Markdown);
                    }
                    if ui.button("Copy as HTML").clicked() {
                        self.copy_selected(ctx, CopyKind::Html);
                    }
                    if ui.button("Export all notes").clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            match export::export_all_markdown(&self.store, &folder) {
                                Ok(n) => self.toast(format!("Exported {n} notes")),
                                Err(err) => self.toast(format!("Export failed: {err}")),
                            }
                        }
                    }
                });
                ui.add_space(8.0);
                ui.label(RichText::new("For PDF, choose Print / Save as PDF in the note menu and print the styled page.").size(theme::UI_HELP).color(p.text_tertiary));
            });
        if modal.backdrop_response.clicked() {
            self.export_open = false;
        }
    }

    fn dialog_modal(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        dialog: Dialog,
        _actions: &mut Vec<Action>,
    ) {
        let mut dlg = self.dialog.take().unwrap_or(dialog);
        let mut keep = true;
        let close_after = std::cell::Cell::new(false);
        let modal = egui::Modal::new(egui::Id::new("boar-dialog"))
            .frame(theme::dialog_frame(ctx, p))
            .show(ctx, |ui| {
                ui.set_width(466.0);
                ui.spacing_mut().item_spacing = theme::FORM_SPACING;
                match &mut dlg {
                    Dialog::CreatePassword {
                        note_id,
                        password,
                        confirm,
                        error,
                    } => {
                        dialog_title(
                            ui,
                            p,
                            "Lock note",
                            "Choose a password. It cannot be recovered if you forget it.",
                        );
                        ui.add_space(8.0);
                        ui.label(RichText::new("Password").size(theme::UI_BODY).color(p.text_secondary));
                        ui.add(
                            TextEdit::singleline(password)
                                .password(true)
                                .margin(Margin::symmetric(10, 7))
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Repeat password")
                                .size(theme::UI_BODY)
                                .color(p.text_secondary),
                        );
                        ui.add(
                            TextEdit::singleline(confirm)
                                .password(true)
                                .margin(Margin::symmetric(10, 7))
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(6.0);
                        let (score, label) = model::password_strength(password);
                        let (bar, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 5.0),
                            Sense::hover(),
                        );
                        ui.painter()
                            .rect_filled(bar, CornerRadius::same(2), p.bg_tertiary);
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                bar.min,
                                Vec2::new(bar.width() * (score as f32 / 4.0), bar.height()),
                            ),
                            CornerRadius::same(2),
                            match score {
                                0..=1 => p.accent,
                                2 => Color32::from_rgb(0xE0, 0xA5, 0x3A),
                                3 => Color32::from_rgb(0xB8, 0xC1, 0x4A),
                                _ => Color32::from_rgb(0x5B, 0xA8, 0x72),
                            },
                        );
                        ui.label(RichText::new(label).size(theme::UI_HELP).color(p.text_secondary));
                        if !error.is_empty() {
                            ui.label(RichText::new(error.clone()).size(theme::UI_HELP).color(p.accent));
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Lock note").size(theme::UI_HELP).color(p.accent_text()),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                            {
                                if password.is_empty() {
                                    *error = "Please enter a new password.".into();
                                } else if password != confirm {
                                    *error = "The new passwords do not match. Please try again.".into();
                                } else {
                                    let pw = password.clone();
                                    if let Some(note) = self.store.note_mut(note_id) {
                                        match note.seal(&pw) {
                                            Ok(()) => {
                                                self.passwords.insert(note_id.clone(), pw);
                                                self.mark_dirty();
                                                self.toast("Note locked");
                                                close_after.set(true);
                                            }
                                            Err(err) => *error = err,
                                        }
                                    }
                                }
                            }
                            if ui.button("Cancel").clicked() {
                                close_after.set(true);
                            }
                        });
                    }
                    Dialog::Unlock {
                        note_id,
                        password,
                        error,
                    } => {
                        dialog_title(ui, p, "Unlock note", "Enter the password for this note.");
                        ui.add_space(8.0);
                        let enter = ui.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                        });
                        let response = ui.add(
                            TextEdit::singleline(password)
                                .password(true)
                                .margin(Margin::symmetric(10, 7))
                                .desired_width(f32::INFINITY)
                                .return_key(None)
                                .hint_text("Password"),
                        );
                        response.request_focus();
                        if !error.is_empty() {
                            ui.label(RichText::new(error.clone()).size(theme::UI_HELP).color(p.accent));
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Unlock").size(theme::UI_HELP).color(p.accent_text()),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                                || enter
                            {
                                let pw = password.clone();
                                match self.store.note_mut(note_id).map(|n| n.unlock(&pw)) {
                                    Some(Ok(())) => {
                                        self.passwords.insert(note_id.clone(), pw);
                                        self.toast("Note unlocked");
                                        close_after.set(true);
                                    }
                                    Some(Err(err)) => *error = err,
                                    None => *error = "The note is no longer here.".to_string(),
                                }
                            }
                            if ui.button("Cancel").clicked() {
                                close_after.set(true);
                            }
                        });
                    }
                    Dialog::RenameNote { note_id, title, select_all } => {
                        ui.label(RichText::new("Rename note").size(theme::UI_TITLE).strong().color(p.heading()));
                        let enter = ui.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                        });
                        let mut field = TextEdit::singleline(title).hint_text("Title")
                            .margin(Margin::symmetric(10, 7)).desired_width(f32::INFINITY).return_key(None).show(ui);
                        if std::mem::take(select_all) {
                            field.response.request_focus();
                            field.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0), egui::text::CCursor::new(title.chars().count()),
                            )));
                            field.state.store(ctx, field.response.id);
                        }
                        ui.horizontal(|ui| {
                            let enabled = !title.trim().is_empty();
                            if ui.add_enabled(enabled, egui::Button::new("Rename")).clicked() || (enter && enabled) {
                                if let Some(note) = self.store.note_mut(note_id).filter(|note| can_rename_note(note)) {
                                    if rename_note_heading(note, title) {
                                        note.touch();
                                        self.mark_dirty();
                                    }
                                } else {
                                    self.toast("This note can no longer be renamed");
                                }
                                close_after.set(true);
                            }
                            if ui.button("Cancel").clicked() { close_after.set(true); }
                        });
                    }
                    Dialog::RenameTag { old, new, error } => {
                        dialog_title(
                            ui,
                            p,
                            "Rename tag",
                            "The tag changes everywhere it is used.",
                        );
                        ui.add_space(8.0);
                        let resp = ui.add(TextEdit::singleline(new).margin(Margin::symmetric(10, 7)).desired_width(f32::INFINITY));
                        resp.request_focus();
                        if !error.is_empty() {
                            ui.label(RichText::new(error.clone()).size(theme::UI_HELP).color(p.accent));
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.button("Rename tag").clicked() {
                                match self.rename_tag(&old.clone(), &new.clone()) {
                                    Ok(()) => {
                                        self.toast("Tag renamed");
                                        close_after.set(true);
                                    }
                                    Err(err) => *error = err,
                                }
                            }
                            if ui.button("Cancel").clicked() {
                                close_after.set(true);
                            }
                        });
                    }
                    Dialog::DeleteTag { tag } => {
                        dialog_title(
                            ui,
                            p,
                            "Delete tag",
                            "Are you sure you want to permanently delete the selected tag?",
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("All the child tags will also be deleted.")
                                .size(theme::UI_BODY)
                                .color(p.text_secondary),
                        );
                        ui.add_space(8.0);
                        ui.label(RichText::new(format!("#{tag}")).size(theme::UI_BODY).color(p.accent));
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("Delete").size(theme::UI_HELP).color(p.accent_text()))
                                        .fill(p.accent),
                                )
                                .clicked()
                            {
                                self.delete_tag(&tag.clone());
                                close_after.set(true);
                            }
                            if ui.button("Cancel").clicked() {
                                close_after.set(true);
                            }
                        });
                    }
                    Dialog::DeleteForever { note_ids } => {
                        dialog_title(
                            ui,
                            p,
                            "Delete notes",
                            &format!("Permanently delete {} {}?", note_ids.len(), if note_ids.len() == 1 { "note" } else { "notes" }),
                        );
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Delete permanently").size(theme::UI_HELP).color(p.accent_text()),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                            {
                                match self.delete_notes_with_attachments(note_ids) {
                                    Ok(()) => {
                                        self.note_selection = None;
                                        close_after.set(true);
                                    }
                                    Err(error) => self.toast(format!("Could not delete the notes: {error}")),
                                }
                            }
                            if ui.button("Cancel").clicked() {
                                close_after.set(true);
                            }
                        });
                    }
                    Dialog::DeleteTheme(name) => {
                        dialog_title(ui, p, "Delete custom theme", &format!("Delete {name}?"));
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui.button("Delete theme").clicked() {
                                if self.store.settings.delete_custom_theme(name) {
                                    self.prefs_theme_dark = self.palette(ctx).dark;
                                    self.mark_dirty();
                                }
                                close_after.set(true);
                            }
                            if ui.button("Cancel").clicked() {
                                close_after.set(true);
                            }
                        });
                    }
                    Dialog::Workspace(workspace, operation) => {
                        let (title, detail, button) = match operation {
                            WorkspaceConfirmation::DeleteLocal => (
                                "Delete workspace from this device?",
                                format!("This deletes the local notes and attachments in “{}”. The cloud copy stays available.", workspace.name),
                                "Delete workspace",
                            ),
                            WorkspaceConfirmation::DeleteICloud => (
                                "Delete workspace from iCloud?",
                                format!("This permanently deletes the cloud notes and attachments in “{}” and ends sharing. Copies on devices stay available.", workspace.name),
                                "Delete from iCloud",
                            ),
                            WorkspaceConfirmation::Disconnect => (
                                "Disconnect workspace?",
                                format!("“{}” will stop syncing. The local and cloud copies stay available.", workspace.name),
                                "Disconnect",
                            ),
                        };
                        dialog_title(ui, p, title, &detail);
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() { close_after.set(true); }
                            let response = if matches!(operation, WorkspaceConfirmation::Disconnect) {
                                ui.button(button)
                            } else {
                                ui.add(egui::Button::new(RichText::new(button).color(Color32::WHITE))
                                    .fill(Color32::from_rgb(0x9E, 0x26, 0x32)))
                            };
                            if response.clicked() {
                                let outcome = match operation {
                                    WorkspaceConfirmation::DeleteLocal => self.remove_local_workspace(workspace),
                                    WorkspaceConfirmation::DeleteICloud => self.begin_icloud_deletion(workspace),
                                    WorkspaceConfirmation::Disconnect => self.disconnect_current_workspace(),
                                };
                                if let Err(error) = outcome { self.toast(error); }
                                else { close_after.set(true); }
                            }
                        });
                    }
                    Dialog::RestoreWelcome => {
                        dialog_title(ui, p, "Restore Welcome Note",
                            "Replace the saved welcome note with the current built-in guide?");
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui.button("Restore Welcome Note").clicked() {
                                self.restore_welcome();
                                close_after.set(true);
                            }
                            if ui.button("Cancel").clicked() {
                                close_after.set(true);
                            }
                        });
                    }
                    Dialog::EmptyTrash => {
                        dialog_title(
                            ui,
                            p,
                            "Empty Trash",
                            "Are you sure you want to delete all the notes in the Trash?",
                        );
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Empty Trash").size(theme::UI_HELP).color(p.accent_text()),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                            {
                                let ids: Vec<String> = self
                                    .store
                                    .notes
                                    .iter()
                                    .filter(|n| n.trashed)
                                    .map(|n| n.id.clone())
                                    .collect();
                                match self.delete_notes_with_attachments(&ids) {
                                    Ok(()) => {
                                        self.note_selection = None;
                                        self.toast("Trash emptied");
                                        close_after.set(true);
                                    }
                                    Err(error) => self.toast(format!("Could not empty the Trash: {error}")),
                                }
                            }
                            if ui.button("Cancel").clicked() {
                                close_after.set(true);
                            }
                        });
                    }
                    Dialog::Shortcuts => {
                        dialog_title(
                            ui,
                            p,
                            "Keyboard shortcuts",
                            "A few ways to keep your hands on the keyboard.",
                        );
                        ui.add_space(8.0);
                        for (keys, what) in [
                            #[cfg(target_os = "linux")]
                            ("Tap Alt or F10", "Show or hide the menu bar"),
                            #[cfg(target_os = "macos")]
                            ("Cmd+Option+1", "Show or hide the sidebar"),
                            #[cfg(not(target_os = "macos"))]
                            ("Ctrl+Alt+1", "Show or hide the sidebar"),
                            #[cfg(target_os = "macos")]
                            ("Cmd+Option+2", "Show or hide the note list"),
                            #[cfg(not(target_os = "macos"))]
                            ("Ctrl+Alt+2", "Show or hide the note list"),
                            ("Cmd/Ctrl+N", "New note"),
                            ("Cmd/Ctrl+O", "Quick open"),
                            ("Cmd/Ctrl+F", "Find in note"),
                            ("Shift+Cmd/Ctrl+F", "Search all notes"),
                            ("Cmd/Ctrl+B / I / U", "Bold / italic / underline"),
                            ("Shift+Cmd/Ctrl+H", "Highlight"),
                            ("Cmd/Ctrl+1…3", "Heading level"),
                            ("Cmd/Ctrl+0", "Body text"),
                            ("Cmd/Ctrl+'", "Fold / unfold this section"),
                            ("Shift+Cmd/Ctrl+L", "To-do list"),
                            ("Shift+Cmd/Ctrl+P", "Pin note"),
                            ("Shift+Cmd/Ctrl+A", "Archive note"),
                            ("Cmd/Ctrl+Delete", "Move note to Trash"),
                            ("Ctrl+Cmd+F", "Focus mode"),
                            ("Ctrl+Cmd+T", "Typewriter mode"),
                            ("Cmd/Ctrl+,", "Preferences"),
                        ] {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(keys).size(theme::UI_BODY).color(p.accent).strong());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(what).size(theme::UI_BODY).color(p.text_secondary),
                                    );
                                });
                            });
                        }
                        ui.add_space(10.0);
                        if ui.button("Close").clicked() {
                            close_after.set(true);
                        }
                    }
                    Dialog::About => {
                        self.about_content(ui, p);
                        ui.add_space(8.0);
                        if ui.button("Close").clicked() {
                            close_after.set(true);
                        }
                    }
                    Dialog::TagIcon { tag } => {
                        ui.set_width(566.0);
                        dialog_title(
                            ui,
                            p,
                            "Tag icon",
                            &format!("Choose a mark for #{}. It appears in the sidebar beside the tag name.", tag),
                        );
                        ui.add_space(12.0);
                        let current = self
                            .store
                            .tag_icons
                            .get(&tag.to_lowercase())
                            .cloned()
                            .unwrap_or_else(|| "tag".to_string());
                        egui::Grid::new("tag-icon-grid")
                            .spacing(Vec2::new(6.0, 6.0))
                            .show(ui, |ui| {
                                for (i, name) in crate::tag_icons::NAMES.iter().enumerate() {
                                    let selected = current == *name;
                                    let (rect, resp) =
                                        ui.allocate_exact_size(Vec2::splat(48.0), Sense::click());
                                    if selected {
                                        ui.painter().rect_filled(
                                            rect,
                                            CornerRadius::same(8),
                                            p.bg_secondary,
                                        );
                                        ui.painter().rect_stroke(
                                            rect,
                                            CornerRadius::same(8),
                                            Stroke::new(1.5, p.accent),
                                            egui::StrokeKind::Inside,
                                        );
                                    } else if resp.hovered() {
                                        ui.painter().rect_filled(
                                            rect,
                                            CornerRadius::same(8),
                                            p.bg_secondary,
                                        );
                                    }
                                    crate::tag_icons::paint(
                                        ui.painter(),
                                        Rect::from_center_size(rect.center(), Vec2::splat(26.0)),
                                        name,
                                        if selected { p.accent } else { p.text_secondary },
                                    );
                                    let resp = resp.on_hover_text(crate::tag_icons::name_label(name));
                                    if resp.clicked() {
                                        self.store
                                            .tag_icons
                                            .insert(tag.to_lowercase(), name.to_string());
                                        self.mark_dirty();
                                    }
                                    if (i + 1) % 10 == 0 {
                                        ui.end_row();
                                    }
                                }
                            });
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if ui.button("Remove icon").clicked() {
                                self.store.tag_icons.remove(&tag.to_lowercase());
                                self.mark_dirty();
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Done").size(theme::UI_BODY).color(p.accent_text()),
                                        )
                                        .fill(p.accent)
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .clicked()
                                {
                                    close_after.set(true);
                                }
                            });
                        });
                    }
                }
            });
        let _ = modal;
        if close_after.get() {
            keep = false;
        }
        if keep {
            self.dialog = Some(dlg);
        }
    }

    fn new_tag_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.show_tag_editor {
            return;
        }
        let modal = egui::Modal::new(egui::Id::new("new-tag"))
            .frame(theme::dialog_frame(ctx, p))
            .show(ctx, |ui| {
                ui.set_width(360.0);
                dialog_title(
                    ui,
                    p,
                    "New tag",
                    "A tag is a word inside a note. Use slashes to nest.",
                );
                ui.add_space(8.0);
                let resp = ui.add(
                    TextEdit::singleline(&mut self.new_tag_name).margin(Margin::symmetric(10, 7))
                        .hint_text("projects/garden")
                        .desired_width(f32::INFINITY),
                );
                resp.request_focus();
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Create tag").clicked() {
                        let tag = markdown::normalize_tag(&self.new_tag_name);
                        if tag.is_empty() || tag.contains(' ') {
                            self.toast("Use a single tag word");
                        } else if self.selected_note().is_some_and(Note::is_read_only) {
                            self.toast("This note is read-only");
                        } else {
                            if let Some(note) = self.selected_note_mut() {
                                if !note.body.ends_with('\n') {
                                    note.body.push('\n');
                                }
                                note.body.push_str(&format!("\n#{tag}\n"));
                                note.touch();
                            } else {
                                let mut n = Note::new();
                                n.body = format!("# {tag}\n\n#{tag}\n");
                                self.selected = Some(n.id.clone());
                                self.store.notes.push(n);
                            }
                            self.collection = Collection::Tag(tag.clone());
                            self.mark_dirty();
                            self.toast(format!("Added #{tag}"));
                            self.show_tag_editor = false;
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        self.show_tag_editor = false;
                    }
                });
            });
        if modal.backdrop_response.clicked() {
            self.show_tag_editor = false;
        }
    }

    fn toast_layer(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some((text, when)) = self.toast.clone() else {
            return;
        };
        if when.elapsed() > Duration::from_secs(4) {
            self.toast = None;
            return;
        }
        egui::Area::new(egui::Id::new("toast"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -44.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(p.text)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.label(RichText::new(text).size(theme::UI_HELP).color(p.bg));
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(150));
    }
}

fn dialog_title(ui: &mut Ui, p: &Palette, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(theme::UI_TITLE).strong().color(p.heading()));
    ui.add_space(3.0);
    ui.label(
        RichText::new(subtitle)
            .size(theme::UI_BODY)
            .color(p.text_secondary),
    );
    ui.add_space(4.0);
}

fn can_rename_note(note: &Note) -> bool {
    !note.trashed && !note.is_read_only() && (!note.encrypted || note.unlocked)
}

fn heading_title_range(body: &str) -> Option<std::ops::Range<usize>> {
    let start = body.trim_start();
    let (marker, title) = start.lines().next()?.split_once(' ')?;
    if marker.is_empty() || marker.len() > 6 || !marker.bytes().all(|byte| byte == b'#') {
        return None;
    }
    let offset = body.len() - start.len() + marker.len() + 1;
    Some(offset..offset + title.len())
}

fn rename_note_heading(note: &mut Note, title: &str) -> bool {
    let title = title.replace(['\n', '\r'], " ");
    let title = title.trim();
    if let Some(range) = heading_title_range(&note.body) {
        if note.body[range.clone()].trim() == title { return false; }
        note.body.replace_range(range, title);
    } else {
        if note.title() == title { return false; }
        note.body.insert_str(0, &format!("# {title}\n\n"));
    }
    true
}

fn find_positions(body: &str, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let lower = body.to_lowercase();
    let q = query.to_lowercase();
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(pos) = lower[from..].find(&q) {
        let start = from + pos;
        let end = start + q.len();
        let cs = body[..start].chars().count();
        let ce = body[..end].chars().count();
        out.push((cs, ce));
        from = end;
    }
    out
}

fn attachments(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for block in markdown::blocks(body) {
        if let BlockKind::Image { alt, src } = block.kind {
            let name = if alt.is_empty() {
                src.rsplit('/').next().unwrap_or(&src).to_string()
            } else {
                alt
            };
            out.push((name, src));
        }
    }
    // Ordinary file links with a recognisable extension.
    let mut rest = body;
    while let Some(pos) = rest.find("](") {
        let label = rest[..pos].rsplit_once('[').map(|(_, label)| label);
        rest = &rest[pos + 2..];
        if let Some(end) = rest.find(')') {
            let target = &rest[..end];
            if crate::attachments::owner(target).is_some() {
                let name = label.filter(|label| !label.is_empty())
                    .unwrap_or_else(|| target.rsplit('/').next().unwrap_or(target));
                out.push((name.to_owned(), target.to_owned()));
            } else if !target.starts_with("http") && !target.starts_with('#') && target.contains('.') {
                if let Some(ext) = target.rsplit('.').next() {
                    if matches!(
                        ext.to_lowercase().as_str(),
                        "png"
                            | "jpg"
                            | "jpeg"
                            | "gif"
                            | "pdf"
                            | "txt"
                            | "md"
                            | "zip"
                            | "mp3"
                            | "wav"
                            | "mov"
                            | "mp4"
                    ) {
                        out.push((
                            target.rsplit('/').next().unwrap_or(target).to_string(),
                            target.to_string(),
                        ));
                    }
                }
            }
            rest = &rest[end + 1..];
        } else {
            break;
        }
    }
    let mut seen = HashSet::new();
    out.retain(|(_, path)| seen.insert(path.clone()));
    out
}


#[cfg(test)]
mod dialog_tests {
    use super::*;

    #[cfg(feature = "excalidraw")]
    #[test]
    fn standalone_drawing_opens_while_an_embedded_draft_is_suspended() {
        let creation = eframe::CreationContext::_new_kittest(egui::Context::default());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.store.notes = vec![
            Note::from_seed("draft", "# Draft", 0, 0),
            Note::from_seed("canvas", crate::drawing::EMPTY_NOTE, 0, 0),
        ];
        let id = app.store.notes[0].id.clone();
        app.selected = Some(id.clone());
        app.open_drawing(None).unwrap();
        app.selected = Some("canvas".into());
        app.route_drawing_for_selection(true);
        app.open_drawing(None).unwrap();

        assert!(app.drawing.as_ref().is_some_and(|drawing| drawing.standalone));
        assert!(app.suspended_drawing.as_ref().is_some_and(|drawing| drawing.note == id));
        app.drawing = None; // The standalone canvas completed its save on leaving.
        app.selected = Some(id.clone());
        app.route_drawing_for_selection(false);
        assert!(app.drawing.as_ref().is_some_and(|drawing| drawing.note == id));
        assert!(app.suspended_drawing.is_none());
    }

    #[cfg(feature = "excalidraw")]
    #[test]
    fn new_drawing_reveals_the_existing_draft_before_creating_a_note() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx);
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let draft = Note::from_seed("draft", "# Draft", 0, 0);
        let modified = draft.modified;
        app.store.notes = vec![draft, Note::from_seed("other", "# Other", 0, 0)];
        app.selected = Some("other".into());
        app.drawing = Some(crate::drawing::Drawing::new(
            app.workspaces.active.clone(), "draft".into(), None, None, false, (0, modified),
        ));

        app.drawing.as_mut().unwrap().dirty = true;
        app.request_new_drawing(&egui::Context::default()).unwrap();

        assert_eq!(app.selected.as_deref(), Some("draft"));
        assert_eq!(app.store.notes.len(), 2);
        assert!(app.drawing.as_ref().is_some_and(|drawing|
            drawing.prompt == Some(crate::drawing::DrawingPrompt::Reveal(crate::drawing::DrawingAfter::NewDrawing))
        ));
    }

    #[test]
    fn cloud_workspace_rows_disable_only_ids_already_on_device() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.workspaces = model::Workspaces::default();
        let mut installed = app.workspaces.current().clone();
        installed.name = "Renamed in cloud".into();
        let new = model::Workspace { id: model::new_workspace_id(), name: "Default".into() };
        app.cloud_open.catalog = Some(Box::new(sync::CloudCatalog::for_test(vec![installed, new])));
        let palette = theme::by_name("Moss");
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.prefs_open_cloud(ui, &palette));
        });
        let update = output.platform_output.accesskit_update.unwrap();
        let disabled = |label| update.nodes.iter().find(|(_, node)| node.label() == Some(label)).unwrap().1.is_disabled();
        assert!(disabled("Renamed in cloud"));
        assert!(!disabled("Default"));
        let row_y = |label| output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos.y),
            _ => None,
        }).unwrap();
        assert!((row_y("Default") - row_y("Renamed in cloud")).abs() < 70.0);
    }

    #[test]
    fn sync_settings_cancel_dropbox_sign_in_and_clear_the_pending_job() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.store.settings.sync = model::SyncSettings::default();
        let (send, done) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        app.cloud_connect = Some(CloudJob { done, cancelled: cancelled.clone() });
        let palette = theme::by_name("Moss");
        let mut render = |events| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 480.0))),
            events, ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.prefs_sync(ui, &palette, &mut Vec::new()));
        });
        let pos = render(vec![]).shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Cancel" => {
                Some(Rect::from_min_size(text.pos, text.galley.size()).center())
            }
            _ => None,
        }).expect("Cancel button");
        render(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            render(vec![egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(cancelled.load(Ordering::Relaxed));

        send.send(Err("Late sign-in error".into())).unwrap();
        app.poll_cloud_connect(&ctx);
        assert!(app.cloud_connect.is_none());
        assert!(!app.store.settings.sync.connected);
        assert!(app.store.settings.sync.last_message.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn import_accepts_a_pasted_file_path_and_enter() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("A local note.html");
        std::fs::write(&path, "<h1>A local note</h1><p>Imported by path.</p>").unwrap();
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let frame = eframe::Frame::_new_kittest();
        let palette = theme::by_name("Moss");
        app.apply_action(Action::Import, &ctx);
        for events in [vec![], vec![egui::Event::Paste(path.to_string_lossy().into_owned())], vec![
            egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true,
                repeat: false, modifiers: egui::Modifiers::NONE },
        ]] {
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                app.show_import_dialog(ctx, &palette, &frame);
            });
        }
        let note = app.selected_note().unwrap();
        assert_eq!(note.title(), "A local note");
        assert!(note.is_read_only());
        assert!(app.import_dialog.is_none());
        let file_url = url::Url::from_file_path(&path).unwrap();
        assert_eq!(BoarNoteApp::import_path(file_url.as_str()).unwrap(), path);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn import_keeps_drawing_while_the_picker_waits_and_consumes_its_result() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Selected.md");
        std::fs::write(&path, "# Selected note").unwrap();
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let frame = eframe::Frame::_new_kittest();
        let palette = theme::by_name("Moss");
        let (send, receive) = mpsc::channel();
        app.import_dialog = Some(ImportDialog { picker: Some(receive), ..Default::default() });

        let output = ctx.run(egui::RawInput::default(), |ctx| app.show_import_dialog(ctx, &palette, &frame));
        assert!(!output.shapes.is_empty());
        assert!(app.import_dialog.as_ref().unwrap().picker.is_some());
        assert!(app.store.notes.iter().all(|note| note.title() != "Selected note"));

        send.send(Some(vec![path])).unwrap();
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.show_import_dialog(ctx, &palette, &frame));
        assert!(app.import_dialog.is_none());
        assert_eq!(app.selected_note().unwrap().title(), "Selected note");
    }

    #[test]
    fn max_line_width_fills_the_note_pane_in_editing_and_reading() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let note = Note::from_seed("max-width", "# Note\n\n| Heading |\n| --- |\n| Entry |", 0, 0);
        app.selected = Some(note.id.clone());
        app.store.notes = vec![note];
        app.store.settings.live_preview = true;
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1450.0, 800.0));

        for theme in ["Moss", "Moss Dark"] {
            let palette = theme::by_name(theme);
            ctx.set_visuals(theme::visuals(&palette));
            app.store.settings.line_width = "Wide".into();
            let mut render = |events| ctx.run(egui::RawInput {
                screen_rect: Some(screen), events, ..Default::default()
            }, |ctx| app.preferences(ctx, &palette, &mut Vec::new()));
            let _ = render(vec![]);
            let settings = render(vec![]);
            let max = settings.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Max" => {
                    let center = text.pos + text.galley.size() * 0.5;
                    shape.clip_rect.contains(center).then_some(center)
                }
                _ => None,
            }).expect("visible Max option");
            assert!(settings.shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::LineSegment { points, stroke } =>
                    (points[1].x - points[0].x - 64.0).abs() < 1.0
                        && (points[0].y - max.y - 16.0).abs() < 4.0
                        && points.iter().all(|point| shape.clip_rect.contains(*point))
                        && stroke.color.a() > 0,
                _ => false,
            }));
            for pressed in [true, false] {
                let _ = render(vec![egui::Event::PointerMoved(max), egui::Event::PointerButton {
                    pos: max, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert_eq!(app.store.settings.line_width, "Max");
        }

        let palette = theme::by_name("Moss");
        for preview in [false, true] {
            app.store.settings.preview = preview;
            let mut pane_left = 0.0;
            let output = ctx.run(egui::RawInput {
                screen_rect: Some(screen), events: vec![egui::Event::PointerMoved(egui::pos2(350.0, 65.0))],
                ..Default::default()
            }, |ctx| {
                pane_left = egui::SidePanel::left("test-sidebar").exact_width(264.0)
                    .show(ctx, |_| {}).response.rect.right();
                app.editor_panel(ctx, &palette, &mut Vec::new());
            });
            let header = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == palette.bg_secondary && rect.rect.width() > 820.0 => Some(rect.rect),
                _ => None,
            }).expect("table spanning the note pane");
            if !preview {
                assert!(output.shapes.iter().any(|shape| match &shape.shape {
                    egui::Shape::LineSegment { points, stroke } =>
                        (points[1].x - points[0].x - 14.0).abs() < 0.1
                            && stroke.width == 1.5
                            && points.iter().all(|point| {
                                point.x >= pane_left && point.x < header.left() && shape.clip_rect.contains(*point)
                            }),
                    _ => false,
                }), "the heading selector is fully visible inside the note pane");
            }
            let left_margin = if preview { 16.0 } else { 56.0 };
            assert!((header.left() - pane_left - left_margin).abs() <= 2.0);
            assert!((screen.right() - header.right() - 16.0).abs() <= 2.0);
        }
    }

    #[test]
    fn html_preview_fills_the_reading_pane_with_narrow_text_settings() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let mut note = Note::from_seed("wide-html", "<h1>A wide HTML page</h1>", 0, 0);
        note.html_filename = Some("Wide page".into());
        app.selected = Some(note.id.clone());
        app.store.notes = vec![note];
        app.store.settings.line_width = "Narrow".into();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 700.0));
        let palette = theme::by_name("Moss");
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut pane_left = 0.0;

        loop {
            let frame = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                pane_left = egui::SidePanel::left("test-sidebar").exact_width(264.0)
                    .show(ctx, |_| {}).response.rect.right();
                app.editor_panel(ctx, &palette, &mut Vec::new());
            });
            if let Some(rect) = frame.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.brush.is_some() => {
                    (rect.rect.width() > 300.0).then_some(rect.rect)
                }
                _ => None,
            }) {
                assert!((rect.left() - pane_left).abs() <= 2.0);
                assert!((rect.right() - screen.right()).abs() <= 2.0);
                break;
            }
            assert!(Instant::now() < deadline, "the HTML preview was never painted");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn imported_html_is_read_only_but_can_be_trashed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Documento.HTM");
        std::fs::write(&path, r#"
            <!doctype html><title>Metadati</title>
            <h1>Riepilogo</h1>
            <p>Un <strong>testo</strong> &amp; un <a href="https://example.org">link</a>.</p>
            <script>script_content</script>
            <img src="local.png"><a href="file:///private.txt">Documento locale</a>
        "#).unwrap();
        let note = export::import_file(&path).unwrap();
        assert_eq!(note.title(), "Riepilogo");
        assert!(note.markdown().contains("**testo** & un [link](https://example.org)"));
        assert!(note.markdown().contains("Documento locale"));
        for discarded in ["Metadati", "script_content", "local.png", "file:///"] {
            assert!(!note.markdown().contains(discarded), "{discarded}");
        }
        let source = note.body.clone();
        let id = note.id.clone();
        let note: Note = serde_json::from_slice(&serde_json::to_vec(&note).unwrap()).unwrap();

        let exported = directory.path().join("Export.html");
        export::export_note(&note, ExportFormat::Html, &exported).unwrap();
        assert_eq!(std::fs::read_to_string(exported).unwrap(), source);
        assert!(source.contains("<h1>Riepilogo</h1>"));
        let mut protected = note.clone();
        protected.seal("a test password").unwrap();
        assert!(protected.markdown().is_empty());
        assert!(!serde_json::to_string(&protected).unwrap().contains("<h1>"));
        protected.unlock("a test password").unwrap();
        assert_eq!(protected.body, source);

        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.store.notes = vec![note];
        app.selected = Some(id.clone());
        app.apply_action(Action::ToggleReadOnly, &ctx);
        app.apply_action(Action::Format(FormatKind::Bold), &ctx);
        assert!(app.store.note(&id).unwrap().is_read_only());
        assert_eq!(app.store.note(&id).unwrap().body, source);

        app.apply_action(Action::MoveTrash, &ctx);
        assert!(app.store.note(&id).unwrap().trashed);
        app.delete_notes_with_attachments(&[id.clone()]);
        assert!(app.store.note(&id).is_none());
        assert!(app.store.deleted.iter().any(|entry| entry.id == id));
    }

    #[test]
    fn clicking_a_trash_result_keeps_the_collection_and_search() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let mut note = Note::from_seed("trashed", "# Scartata", 0, 0);
        note.trashed = true;
        app.store.notes = vec![note];
        app.collection = Collection::Trash;
        app.search = "Scart".into();
        let mut frame = |events| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 650.0))),
            events,
            ..Default::default()
        }, |ctx| {
            let mut actions = Vec::new();
            app.note_list(ctx, &theme::by_name("Moss"), &mut actions);
            for action in actions { app.apply_action(action, ctx); }
        });
        frame(vec![]);
        let pos = frame(vec![]).shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Scartata" => Some(text.pos + Vec2::splat(3.0)),
            _ => None,
        }).expect("the trashed note is listed");
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert_eq!(app.selected.as_deref(), Some("trashed"));
        assert!(app.collection == Collection::Trash);
        assert_eq!(app.search, "Scart");
    }

    #[test]
    fn formatting_bar_keeps_the_selection_and_opens_the_first_table_cell() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let id = "format-bar";
        app.store.notes = vec![Note::from_seed(id, "Caffè", 0, 0)];
        app.selected = Some(id.into());
        let editor_id = egui::Id::new(("note-editor", id));
        let mut state = egui::text_edit::TextEditState::default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0), egui::text::CCursor::new(5),
        )));
        state.store(&ctx, editor_id);
        ctx.memory_mut(|memory| memory.request_focus(editor_id));
        let palette = theme::by_name("Moss");
        let render = |app: &mut BoarNoteApp, events| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 650.0))),
            events,
            ..Default::default()
        }, |ctx| {
            let mut actions = Vec::new();
            app.editor_panel(ctx, &palette, &mut actions);
            for action in actions { app.apply_action(action, ctx); }
        });
        let button = |output: &egui::FullOutput, label| {
            let update = output.platform_output.accesskit_update.as_ref().unwrap();
            let bounds = update.nodes.iter().find_map(|(_, node)| {
                (node.label() == Some(label)).then(|| node.bounds()).flatten()
            }).expect("formatting dock button");
            egui::pos2((bounds.x0 + bounds.x1) as f32 / 2.0, (bounds.y0 + bounds.y1) as f32 / 2.0)
        };
        let click = |app: &mut BoarNoteApp, pos| {
            render(app, vec![egui::Event::PointerMoved(pos)]);
            let mut output = None;
            for pressed in [true, false] {
                output = Some(render(app, vec![egui::Event::PointerButton {
                    pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
                }]));
            }
            output.unwrap()
        };
        render(&mut app, vec![]);
        let hidden = render(&mut app, vec![]);
        let has_bold = |output: &egui::FullOutput| {
            output.platform_output.accesskit_update.as_ref().unwrap()
                .nodes.iter().any(|(_, node)| node.label() == Some("Bold"))
        };
        assert!(!has_bold(&hidden));
        let toggle = button(&hidden, "Formatting toolbar");
        click(&mut app, toggle);
        let output = render(&mut app, vec![]);
        assert!(has_bold(&output));
        click(&mut app, button(&output, "Bold"));
        assert_eq!(app.store.notes[0].body, "**Caffè**");
        assert_eq!(app.last_cursor, (2, 7));
        render(&mut app, vec![egui::Event::Key {
            key: egui::Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND,
        }]);
        assert_eq!(app.store.notes[0].body, "Caffè");

        click(&mut app, button(&output, "Lists and blocks"));
        let list = render(&mut app, vec![]);
        let bullet = button(&list, "Bullet List");
        click(&mut app, bullet);
        assert_eq!(app.store.notes[0].body, "- Caffè");

        app.store.settings.live_preview = false;
        click(&mut app, button(&output, "Insert Table"));
        let table = ctx.data(|data| data.get_temp::<Option<crate::table_editor::TableEditor>>(
            egui::Id::new(("inline-table", id)),
        )).flatten().expect("new table editor");
        assert_eq!((table.start, table.row, table.column), (9, 0, 0));
        render(&mut app, vec![]);
        render(&mut app, vec![egui::Event::Text("First column".into())]);
        assert!(app.store.notes[0].body.starts_with("- Caffè\n\n| First column |"));
        click(&mut app, toggle);
        assert!(!has_bold(&render(&mut app, vec![])));
    }

    #[test]
    fn clicking_below_the_note_restores_the_caret_at_the_end() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let source = "# Titolo\n\nUltima riga con caffè.";
        let id = "click-below-note";
        app.store.notes = vec![Note::from_seed(id, source, 0, 0)];
        app.selected = Some(id.into());
        let editor_id = egui::Id::new(("note-editor", id));
        let palette = theme::by_name("Moss");
        let mut frame = |events| {
            let _ = ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 650.0))),
                events,
                ..Default::default()
            }, |ctx| app.editor_panel(ctx, &palette, &mut Vec::new()));
        };
        frame(vec![]);
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("shot-scroll"), 10000.0_f32));
        frame(vec![]);
        frame(vec![]);

        let pos = egui::pos2(430.0, 580.0);
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(ctx.memory(|memory| memory.has_focus(editor_id)));
        frame(vec![egui::Event::Text(" Testo".into())]);
        assert_eq!(app.store.notes[0].body, format!("{source} Testo"));
    }

    #[test]
    fn open_library_reloads_cli_edits_and_preserves_them_on_save() {
        if std::env::var_os("BOARNOTE_TEST_LIVE_EDIT").is_none() {
            let directory = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "app::dialog_tests::open_library_reloads_cli_edits_and_preserves_them_on_save"])
                .env("BOARNOTE_TEST_LIVE_EDIT", "1")
                .env("DEN_DATA_DIR", directory.path())
                .status().unwrap();
            assert!(status.success());
            return;
        }

        let mut initial = Store::default();
        initial.notes.push(Note::from_seed("cli", "# Original", 1, 0));
        initial.notes.push(Note::from_seed("gui", "# Other", 1, 0));
        initial.try_save().unwrap();
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx);
        let mut app = BoarNoteApp::new(&creation, None, None);
        let local = app.store.note_mut("gui").unwrap();
        local.body = "# Unsaved GUI edit".into();
        local.touch();

        let edited = initial.note_mut("cli").unwrap();
        edited.body = "# CLI edit while Boar Note is open".into();
        edited.touch();
        initial.try_save().unwrap();
        app.reload_library_edits().unwrap();
        assert_eq!(app.store.note("cli").unwrap().body, "# CLI edit while Boar Note is open");
        assert_eq!(app.store.note("gui").unwrap().body, "# Unsaved GUI edit");

        let edited = initial.note_mut("cli").unwrap();
        edited.body = "# Another CLI edit before the GUI polls".into();
        edited.modified += chrono::Duration::nanoseconds(1);
        initial.try_save().unwrap();
        app.save_library().unwrap();
        let saved = BoarNoteApp::read_workspace_library(&model::store_path()).unwrap().unwrap();
        assert_eq!(saved.note("cli").unwrap().body, "# Another CLI edit before the GUI polls");
        assert_eq!(saved.note("gui").unwrap().body, "# Unsaved GUI edit");
    }

    #[test]
    fn selection_snapshot_uses_unicode_source_coordinates_for_folded_notes() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let id = "selection";
        let body = "## Caffè 🐗\nHidden\n## Dopo\n**è**";
        app.store.notes = vec![Note::from_seed(id, body, 0, 0)];
        app.selected = Some(id.into());
        let folds = BTreeSet::from([0]);
        let projected = crate::fold::project(body, &folds);
        app.folds_by_note.insert(id.into(), folds);
        let start = projected.text[..projected.text.find('🐗').unwrap()].chars().count();
        let end = projected.text[..projected.text.find("**è").unwrap()].chars().count() + 3;
        let editor_id = egui::Id::new(("note-editor", id));
        let mut state = TextEdit::load_state(&ctx, editor_id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(end), egui::text::CCursor::new(start),
        )));
        state.store(&ctx, editor_id);

        let snapshot = app.selection_snapshot(&ctx).unwrap().selection;
        assert_eq!(snapshot.id, id);
        assert_eq!(snapshot.start, crate::selection::Position { line: 1, column: 10 });
        assert_eq!(snapshot.end, crate::selection::Position { line: 4, column: 4 });
        assert_eq!(snapshot.text, "🐗\nHidden\n## Dopo\n**è");

        let mut state = TextEdit::load_state(&ctx, editor_id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(end))));
        state.store(&ctx, editor_id);
        let caret = app.selection_snapshot(&ctx).unwrap().selection;
        assert_eq!(caret.start, caret.end);
        assert!(caret.text.is_empty());
    }

    #[test]
    fn desktop_restores_the_last_open_note_in_each_workspace() {
        if std::env::var_os("BOARNOTE_TEST_LAST_OPEN_NOTE").is_none() {
            let directory = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "app::dialog_tests::desktop_restores_the_last_open_note_in_each_workspace"])
                .env("BOARNOTE_TEST_LAST_OPEN_NOTE", "1")
                .env("DEN_DATA_DIR", directory.path())
                .status().unwrap();
            assert!(status.success());
            return;
        }

        let default = model::DEFAULT_WORKSPACE;
        let other = model::new_workspace_id();
        let mut workspaces = model::Workspaces::default();
        workspaces.entries.push(model::Workspace { id: other.clone(), name: "Other".into() });
        workspaces.save().unwrap();
        let first = Note::from_seed("first", "# First", 0, 0);
        let recent = Note::from_seed("recent", "# Recent", 0, 0);
        let mut archived = Note::from_seed("archived", "# Archived", 0, 0);
        archived.archived = true;
        let library = |id| model::workspace_directory(id).join("library.json");
        Store { notes: vec![first.clone(), recent], ..Store::default() }
            .try_save_to(&library(default)).unwrap();
        Store { notes: vec![first, archived], ..Store::default() }
            .try_save_to(&library(&other)).unwrap();

        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let link = |id: &str| crate::note_link::NoteLink { id: id.into(), workspace: None };
        let mut app = BoarNoteApp::new(&creation, None, None);
        assert_eq!(app.selected.as_deref(), Some("first"));
        app.apply_action(Action::SelectNote("recent".into()), &ctx);
        app.follow_note_link(crate::note_link::NoteLink { workspace: Some(other.clone()), ..link("archived") }, app.note_location());
        app.apply_action(Action::NavigateHistory { forward: false }, &ctx);
        assert_eq!(app.workspaces.active, default);
        assert_eq!(app.selected.as_deref(), Some("recent"));
        app.apply_action(Action::NavigateHistory { forward: true }, &ctx);
        assert_eq!(app.workspaces.active, other);
        assert_eq!(app.selected.as_deref(), Some("archived"));
        eframe::App::on_exit(&mut app, None);

        let mut reopened = BoarNoteApp::new(&creation, None, None);
        reopened.ensure_selection();
        assert_eq!(reopened.workspaces.active, other);
        assert_eq!(reopened.selected.as_deref(), Some("archived"));
        assert_eq!(reopened.collection, Collection::Archive);
        reopened.open_workspace(default).unwrap();
        assert_eq!(reopened.selected.as_deref(), Some("recent"));
        reopened.follow_note_link(link("first"), reopened.note_location());
        assert_eq!(reopened.selected.as_deref(), Some("first"));

        eframe::App::on_exit(&mut reopened, None);
        reopened.store.remove_note("first");
        reopened.save_library().unwrap();
        let fallback = BoarNoteApp::new(&creation, None, None);
        assert_eq!(fallback.selected.as_deref(), Some("recent"));
    }

    #[test]
    fn switching_workspaces_preserves_in_flight_sync() {
        // Use a separate process because the app's library directory is process-wide.
        if std::env::var_os("BOARNOTE_TEST_WORKSPACE_SWITCH").is_none() {
            let directory = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "app::dialog_tests::switching_workspaces_preserves_in_flight_sync"])
                .env("BOARNOTE_TEST_WORKSPACE_SWITCH", "1")
                .env("DEN_DATA_DIR", directory.path())
                .status().unwrap();
            assert!(status.success());
            return;
        }

        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.saving_enabled = true;
        let source = model::DEFAULT_WORKSPACE;
        let destination = model::new_workspace_id();
        app.workspaces.entries.push(model::Workspace { id: destination.clone(), name: "Other workspace".into() });

        let mut edited = Note::from_seed("draft", "# Local edit", 0, 0);
        let mut snapshot = Store::default();
        snapshot.notes.push(edited.clone());
        snapshot.notes.push(Note::from_seed("downloaded", "# Downloaded", 0, 0));
        snapshot.settings.sync.last_sync = Some(chrono::Utc::now());
        let (tx, rx) = mpsc::channel();
        app.sync_workers.insert(source.into(), WorkspaceSync { done: rx, eligible: app.attachment_cleanup.clone() });

        app.open_workspace(&destination).unwrap();
        app.store.notes.push(Note::from_seed("other", "# Other workspace", 0, 0));
        app.mark_dirty();
        app.open_workspace(source).unwrap();
        assert!(app.syncing_current_workspace());

        edited.body = "# Newer local edit".into();
        edited.modified += chrono::Duration::seconds(1);
        app.store.notes = vec![edited];
        app.mark_dirty();
        app.open_workspace(&destination).unwrap();
        assert!(!app.syncing_current_workspace());
        tx.send((sync::SyncCache::default(), Err("Network unavailable".into()))).unwrap();
        app.poll_cloud_sync(&ctx);
        assert!(app.inactive_sync_errors.contains(source));
        assert!(!app.current_workspace_has_sync_error());
        app.open_workspace(source).unwrap();
        assert!(app.current_workspace_has_sync_error());
        app.open_workspace(&destination).unwrap();
        assert!(!app.current_workspace_has_sync_error());

        app.store.settings.sync.last_message = "Another sync error".into();
        let (tx, rx) = mpsc::channel();
        app.sync_workers.insert(destination.clone(), WorkspaceSync { done: rx, eligible: Default::default() });
        tx.send((sync::SyncCache::default(), Ok(Store::default()))).unwrap();
        app.poll_cloud_sync(&ctx);
        assert!(!app.current_workspace_has_sync_error());
        assert!(app.inactive_sync_errors.contains(source));

        let (tx, rx) = mpsc::channel();
        app.sync_workers.insert(source.into(), WorkspaceSync { done: rx, eligible: Default::default() });
        tx.send((sync::SyncCache::default(), Ok(snapshot))).unwrap();
        app.poll_cloud_sync(&ctx);

        assert!(!app.sync_workers.contains_key(source));
        assert!(app.inactive_sync_errors.is_empty());
        assert_eq!(app.store.notes.len(), 1);
        assert!(app.store.note("other").is_some());
        assert!(model::load_workspace_sync_settings(source).last_sync.is_some());

        app.open_workspace(source).unwrap();
        assert_eq!(app.store.note("draft").unwrap().body, "# Newer local edit");
        assert!(app.store.note("downloaded").is_some());
        assert!(app.store.note("other").is_none());
    }

    #[test]
    fn workspace_backup_import_creates_an_offline_copy_and_rejects_duplicates() {
        if std::env::var_os("BOARNOTE_TEST_WORKSPACE_BACKUP").is_none() {
            let directory = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "app::dialog_tests::workspace_backup_import_creates_an_offline_copy_and_rejects_duplicates"])
                .env("BOARNOTE_TEST_WORKSPACE_BACKUP", "1")
                .env("DEN_DATA_DIR", directory.path())
                .status().unwrap();
            assert!(status.success());
            return;
        }
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx);
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let workspace = model::Workspace { id: model::new_workspace_id(), name: "Research".into() };
        let archive = model::data_dir().join("research.workspace.zip");
        let asset = Path::new("assets/draft/photo.png");
        std::fs::create_dir_all(model::data_dir().join(asset.parent().unwrap())).unwrap();
        std::fs::write(model::data_dir().join(asset), [1, 2, 3]).unwrap();
        let mut source = Store::default();
        source.notes = vec![Note::from_seed("draft", "![Photo](assets/draft/photo.png)", 0, 0)];
        source.settings.sync.connected = true;
        export::backup_workspace(&source, &archive, &workspace).unwrap();
        assert!(export::restore_store(&app.store, &archive).is_err());
        app.import_workspace(&archive).unwrap();
        assert_eq!(app.workspaces.active, model::DEFAULT_WORKSPACE);
        let imported = app.workspaces.entries.iter().find(|entry| entry.name == workspace.name).unwrap();
        assert_ne!(imported.id, workspace.id);
        let target = model::workspace_directory(&imported.id);
        assert_eq!(std::fs::read(target.join(asset)).unwrap(), [1, 2, 3]);
        assert!(BoarNoteApp::read_workspace_library(&target.join("library.json")).unwrap().unwrap().note("draft").is_some());
        assert!(!model::load_workspace_sync_settings(&imported.id).connected);
        assert!(app.import_workspace(&archive).unwrap_err().contains("already exists"));
        assert_eq!(std::fs::read_dir(model::data_dir().join("workspaces")).unwrap().count(), 1);
    }

    #[test]
    fn managed_attachments_keep_original_names_without_an_extension_allowlist() {
        let path = "assets/note/opaque.csv";
        assert_eq!(attachments(&format!("[Sales.csv]({path})")),
                   vec![("Sales.csv".into(), path.into())]);
        assert_eq!(attachments("[Readme](assets/note/opaque.bin)"),
                   vec![("Readme".into(), "assets/note/opaque.bin".into())]);
    }

    #[test]
    fn attachment_list_keeps_one_entry_per_path_and_prefers_image_alt_text() {
        let body = "![Image](assets/note/photo.png)\n\n![Again](assets/note/photo.png)\n\n[Read](report.pdf)";
        assert_eq!(
            attachments(body),
            vec![
                ("Image".to_string(), "assets/note/photo.png".to_string()),
                ("report.pdf".to_string(), "report.pdf".to_string()),
            ]
        );
    }


    #[test]
    fn following_an_internal_link_returns_to_its_visible_label() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let frame = |app: &mut BoarNoteApp, events| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 800.0))),
            events,
            ..Default::default()
        }, |ctx| {
            let mut actions = Vec::new();
            app.editor_panel(ctx, &theme::by_name("Moss"), &mut actions);
            for action in actions {
                app.apply_action(action, ctx);
            }
        });
        for (link, target) in [("[[Another note|Go there]]", "target"), ("[Go there](#section)", "source")] {
            let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
            let mut app = BoarNoteApp::new(&creation, Some(shot), None);
            let source = format!("Caffè e appunti\n\n{link}\n\n## Section\n\nDestination");
            app.store.notes = vec![
                Note::from_seed("source", &source, 0, 0),
                Note::from_seed("target", "# Another note", 0, 0),
            ];
            app.selected = Some("source".into());
            editor::jump_to_source(&ctx, "source", (3, 3), false);
            frame(&mut app, vec![]);
            let shown = frame(&mut app, vec![]);
            let label = source[..source.find("Go there").unwrap()].chars().count();
            let hit = shown.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == source => {
                    let caret = text.galley.pos_from_cursor(egui::text::CCursor::new(label + 3));
                    Some(text.pos + caret.center().to_vec2())
                }
                _ => None,
            }).expect("the source note is painted");
            for pressed in [true, false] {
                frame(&mut app, vec![egui::Event::PointerButton {
                    pos: hit, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                }]);
            }
            frame(&mut app, vec![]);
            assert_eq!(app.selected.as_deref(), Some(target));
            let destination = app.page_caret.clone();
            if target == "source" {
                let heading = source[..source.find("Section").unwrap()].chars().count();
                assert_eq!(destination, Some(("source".into(), heading)));
            }
            app.apply_action(Action::NavigateHistory { forward: false }, &ctx);
            frame(&mut app, vec![]);
            assert_eq!(app.page_caret, Some(("source".into(), label)));
            app.apply_action(Action::NavigateHistory { forward: true }, &ctx);
            frame(&mut app, vec![]);
            assert_eq!(app.selected.as_deref(), Some(target));
            assert_eq!(app.page_caret, destination);
        }
    }

    #[test]
    fn mouse_note_history_restores_scroll_skips_deleted_notes_and_clears_forward() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.store.notes = ["a", "b", "c", "d"].map(|id| {
            Note::from_seed(id, &format!("# {id}\n\n{}", "A line of text.\n".repeat(100)), 0, 0)
        }).into();
        app.selected = Some("a".into());
        let frame = |app: &mut BoarNoteApp, events| {
            let _ = ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
                events,
                ..Default::default()
            }, |ctx| {
                let mut actions = Vec::new();
                app.note_history_mouse(ctx, &mut actions);
                app.editor_panel(ctx, &theme::by_name("Moss"), &mut actions);
                for action in actions { app.apply_action(action, ctx); }
            });
        };
        let scroll = |offset| ctx.data_mut(|data| data.insert_temp(egui::Id::new("shot-scroll"), offset));
        let mouse = |app: &mut BoarNoteApp, button| {
            for pressed in [true, false] {
                frame(app, vec![egui::Event::PointerButton {
                    pos: egui::pos2(450.0, 300.0), button, pressed, modifiers: egui::Modifiers::NONE,
                }]);
            }
        };
        scroll(240.0_f32);
        frame(&mut app, vec![]);
        app.apply_action(Action::SelectNote("b".into()), &ctx);
        app.apply_action(Action::SelectNote("c".into()), &ctx);
        app.store.remove_note("b");
        scroll(120.0_f32);
        mouse(&mut app, egui::PointerButton::Extra1);
        assert_eq!(app.page_scroll, Some(("a".into(), 240.0)));
        mouse(&mut app, egui::PointerButton::Extra2);
        assert_eq!(app.page_scroll, Some(("c".into(), 120.0)));
        mouse(&mut app, egui::PointerButton::Extra1);
        app.apply_action(Action::SelectNote("d".into()), &ctx);
        mouse(&mut app, egui::PointerButton::Extra2);
        assert_eq!(app.selected.as_deref(), Some("d"));
    }

    #[test]
    fn mouse_history_replays_caret_clicks_without_recording_typing_or_arrow_keys() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let source = "First paragraph\n\nSecond paragraph\n\nThird paragraph";
        app.store.notes = vec![Note::from_seed("caret", source, 0, 0)];
        app.selected = Some("caret".into());
        let frame = |app: &mut BoarNoteApp, events| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
            events,
            ..Default::default()
        }, |ctx| {
            let mut actions = Vec::new();
            app.note_history_mouse(ctx, &mut actions);
            app.editor_panel(ctx, &theme::by_name("Moss"), &mut actions);
            for action in actions { app.apply_action(action, ctx); }
        });
        editor::jump_to_source(&ctx, "caret", (3, 3), true);
        frame(&mut app, vec![]);
        let display = frame(&mut app, vec![]);
        let destination = source.find("Second").unwrap() + 4;
        let hit = display.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == source => Some(text.pos
                + text.galley.pos_from_cursor(egui::text::CCursor::new(destination)).center().to_vec2()),
            _ => None,
        }).expect("note text is painted");
        let click = |app: &mut BoarNoteApp, button| {
            for pressed in [true, false] {
                frame(app, vec![egui::Event::PointerButton { pos: hit, button, pressed, modifiers: egui::Modifiers::NONE }]);
            }
        };
        click(&mut app, egui::PointerButton::Primary);
        assert_eq!(app.page_caret, Some(("caret".into(), destination)));
        frame(&mut app, vec![egui::Event::Key {
            key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE,
        }, egui::Event::Text("!".into())]);
        assert_eq!(app.page_caret, Some(("caret".into(), destination + 2)));
        click(&mut app, egui::PointerButton::Extra1);
        assert_eq!(app.page_caret, Some(("caret".into(), 3)));
        assert!(app.note_back.is_empty());
        click(&mut app, egui::PointerButton::Extra2);
        assert_eq!(app.page_caret, Some(("caret".into(), destination)));
        assert!(app.note_forward.is_empty());
    }

    #[test]
    fn selection_colors_the_last_character_of_each_selected_row() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let source = "# Alpha\nText wraps repeatedly across a narrow page with more words along the way.\nLast line.";
        let id = "selection-color";
        app.store.notes = vec![Note::from_seed(id, source, 0, 0)];
        app.selected = Some(id.into());
        let editor_id = egui::Id::new(("note-editor", id));
        let palette = theme::by_name("Moss");
        theme::apply_context(&ctx, &palette, app.store.settings.font_size);
        let mut render = || ctx.run_ui(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 600.0))),
            ..Default::default()
        }, |ui| app.editor_panel(ui.ctx(), &palette, &mut Vec::new()));
        render();

        let start = source.find("Alpha").unwrap() + 1;
        let end = source.find("Last").unwrap() + 2;
        let cursor = egui::text::CCursor::new;
        let mut state = TextEdit::load_state(&ctx, editor_id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(cursor(start), cursor(end))));
        state.store(&ctx, editor_id);
        ctx.memory_mut(|memory| memory.request_focus(editor_id));

        let output = render();
        let galley = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == source => Some(&text.galley),
            _ => None,
        }).expect("the selected note is painted");
        let end_row = galley.layout_from_cursor(cursor(end)).row;
        assert!(galley.rows[..end_row].iter().any(|row| row.ends_with_newline));
        assert!(galley.rows[..end_row].iter().any(|row| !row.ends_with_newline));
        for row in &galley.rows[..end_row] {
            let last = row.glyphs.last().unwrap().first_vertex as usize;
            let vertices = &row.visuals.mesh.vertices[last..row.visuals.glyph_vertex_range.end];
            if !row.glyphs.last().unwrap().chr.is_whitespace() {
                assert!(!vertices.is_empty());
                assert!(vertices.iter().all(|vertex| vertex.color == palette.accent));
            }
        }
        let row = &galley.rows[end_row];
        let unselected = row.glyphs[2].first_vertex as usize;
        assert_eq!(row.visuals.mesh.vertices[unselected].color, palette.text);
    }

    #[test]
    fn bulk_note_selection_trashes_restores_and_permanently_deletes_only_selected_notes() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.store.notes = ["a", "b", "c"].map(|id| Note::from_seed(id, &format!("# {id}"), 0, 0)).into();
        app.store.notes[0].attachments.insert("assets/a/photo.png".into(), Default::default());
        app.selected = Some("c".into());
        let select = |app: &mut BoarNoteApp| {
            for id in ["a", "b"] { app.apply_action(Action::ToggleNoteSelection(id.into()), &ctx); }
        };
        select(&mut app);
        app.apply_action(Action::PinSelectedNotes, &ctx);
        assert!(app.store.notes.iter().filter(|note| note.pinned).all(|note| note.id != "c"));
        assert_eq!(app.store.notes.iter().filter(|note| note.pinned).count(), 2);
        select(&mut app);
        app.apply_action(Action::MakeSelectedNotesReadOnly, &ctx);
        assert_eq!(app.store.notes.iter().filter(|note| note.is_read_only()).count(), 2);
        select(&mut app);
        app.apply_action(Action::MoveSelectedNotesToTrash, &ctx);
        assert_eq!(app.filtered_ids(), ["c"]);
        assert!(app.note_selection.is_none());
        assert!(!app.store.note("a").unwrap().pinned);
        assert!(app.store.deleted.is_empty());

        app.apply_action(Action::SetCollection(Collection::Trash), &ctx);
        select(&mut app);
        app.apply_action(Action::ToggleNoteSelection("c".into()), &ctx);
        assert_eq!(app.note_selection.as_ref().unwrap().len(), 2);
        app.apply_action(Action::CopyLink, &ctx);
        app.apply_action(Action::Pin, &ctx);
        app.apply_action(Action::PinSelectedNotes, &ctx);
        app.apply_action(Action::Duplicate, &ctx);
        assert_eq!(app.store.notes.len(), 3);
        assert!(app.store.notes.iter().all(|note| !note.pinned));
        app.apply_action(Action::RestoreSelectedNotes, &ctx);
        assert!(app.filtered_ids().is_empty());

        app.apply_action(Action::SetCollection(Collection::All), &ctx);
        select(&mut app);
        app.apply_action(Action::ArchiveSelectedNotes, &ctx);
        assert_eq!(app.filtered_ids(), ["c"]);
        app.apply_action(Action::SetCollection(Collection::Archive), &ctx);
        assert_eq!(app.filtered_ids().len(), 2);
        select(&mut app);
        app.apply_action(Action::MoveSelectedNotesToTrash, &ctx);
        app.apply_action(Action::SetCollection(Collection::Trash), &ctx);
        select(&mut app);
        app.apply_action(Action::DeleteSelectedNotes, &ctx);
        let Some(Dialog::DeleteForever { note_ids }) = app.dialog.take() else { panic!("expected confirmation") };
        assert_eq!(note_ids.len(), 2);
        assert!(app.store.note("b").is_some());
        app.delete_notes_with_attachments(&note_ids).unwrap();
        assert_eq!(app.store.notes.iter().map(|note| note.id.as_str()).collect::<Vec<_>>(), ["c"]);
        assert!(app.store.deleted.iter().any(|entry| entry.id == "assets/a/photo.png"));
        assert!(app.selected.is_none());
    }

    #[test]
    #[cfg(feature = "excalidraw")]
    fn note_list_context_menu_fits_beside_a_canvas() {
        let ctx = egui::Context::default();
        let palette = theme::by_name("Moss");
        let pointer = egui::pos2(230.0, 40.0);
        let frame = |events| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(980.0, 600.0))),
            events, ..Default::default()
        }, |ctx| {
            egui::SidePanel::left("test-note-list")
                .exact_width(240.0)
                .frame(Frame::NONE)
                .show(ctx, |ui| {
                    let (_, row) = ui.allocate_exact_size(Vec2::new(240.0, 70.0), Sense::click());
                    note_list_context_menu(ui, &palette, &row, true, |ui| {
                        ui.button("Rename");
                        ui.button("Move to Trash");
                    });
                });
            egui::CentralPanel::default().show(ctx, |ui| {
                if ctx.any_popup_open() {
                    assert!(note_list_menu_avoids_canvas(ctx, ui.max_rect().left()));
                }
            });
        });
        frame(Vec::new());
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(pointer), egui::Event::PointerButton {
                pos: pointer, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        let output = frame(Vec::new());
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Text(text) if text.galley.text() == "Rename" && text.pos.x < 240.0
        )));
    }

    #[test]
    fn note_row_context_menu_offers_actions_for_the_current_selection() {
        for (theme_name, trashed) in [("Moss", true), ("Moss Dark", false)] {
            let ctx = egui::Context::default();
            let creation = eframe::CreationContext::_new_kittest(ctx.clone());
            let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
            let mut app = BoarNoteApp::new(&creation, Some(shot), None);
            let mut note = Note::from_seed("trash", "# Trashed note", 0, 0);
            note.trashed = trashed;
            app.store.notes = vec![note];
            app.collection = if trashed { Collection::Trash } else { Collection::All };
            let row = app.rows().pop().unwrap();
            let palette = theme::by_name(theme_name);
            theme::apply_context(&ctx, &palette, app.store.settings.font_size);
            let frame = |app: &mut BoarNoteApp, events| ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(460.0, 450.0))),
                events,
                ..Default::default()
            }, |ctx| {
                let mut actions = Vec::new();
                egui::CentralPanel::default().show(ctx, |ui| app.note_row(ui, &palette, &row, &mut actions));
                for action in actions { app.apply_action(action, ctx); }
            });
            let click = |app: &mut BoarNoteApp, pos, button| {
                for pressed in [true, false] {
                    frame(app, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                        pos, button, pressed, modifiers: egui::Modifiers::NONE,
                    }]);
                }
            };
            frame(&mut app, vec![]);
            click(&mut app, egui::pos2(90.0, 40.0), egui::PointerButton::Secondary);
            let menu = frame(&mut app, vec![]);
            let entries: HashMap<_, _> = menu.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((text.galley.text(), text.pos + text.galley.size() * 0.5)),
                _ => None,
            }).collect();
            if trashed {
                assert!(entries.contains_key("Restore from Trash"));
                assert!(entries.contains_key("Delete permanently"));
                assert!(!entries.contains_key("Duplicate note"));
                assert!(!entries.contains_key("Copy link to note"));
            }
            click(&mut app, entries["Select"], egui::PointerButton::Primary);
            assert!(app.note_selection.as_ref().unwrap().contains(&row.id));
            let selected = frame(&mut app, vec![]);
            assert!(selected.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Rect(rect) if rect.rect.size() == Vec2::splat(18.0) && rect.stroke.color == palette.accent
            )));
            if !trashed {
                click(&mut app, egui::pos2(90.0, 40.0), egui::PointerButton::Secondary);
                let menu = frame(&mut app, vec![]);
                let labels: HashSet<_> = menu.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text()),
                    _ => None,
                }).collect();
                for label in ["Move to Trash", "Pin to top", "Make read-only", "Archive"] {
                    assert!(labels.contains(label), "missing {label}");
                }
                assert!(!labels.contains("Duplicate note"));
            }
        }
    }

    #[test]
    fn typewriter_centers_the_caret_after_typing() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let id = "typewriter";
        let line = "A line of text.\n";
        let source = line.repeat(100);
        app.store.notes = vec![Note::from_seed(id, &source, 0, 0)];
        app.selected = Some(id.into());
        app.store.settings.typewriter = true;
        let caret = line.len() * 40 + 4;
        let frame = |app: &mut BoarNoteApp, events, caret| {
            let output = ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
                events,
                ..Default::default()
            }, |ctx| app.editor_panel(ctx, &theme::by_name("Moss"), &mut Vec::new()));
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().len() >= source.len() => Some(
                    text.pos.y + text.galley.pos_from_cursor(egui::text::CCursor::new(caret)).center().y,
                ),
                _ => None,
            }).expect("the long note is painted")
        };
        let initial_y = frame(&mut app, vec![], caret);
        let editor_id = egui::Id::new(("note-editor", id));
        let mut state = TextEdit::load_state(&ctx, editor_id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(caret))));
        state.store(&ctx, editor_id);
        ctx.memory_mut(|memory| memory.request_focus(editor_id));
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("shot-scroll"), initial_y - 460.0));
        assert!((frame(&mut app, vec![], caret) - 460.0).abs() < 12.0);
        frame(&mut app, vec![egui::Event::Text("!".into())], caret + 1);
        assert_eq!(app.selected_note().unwrap().body.len(), source.len() + 1);
        let y = frame(&mut app, vec![], caret + 1);
        assert!((y - 300.0).abs() < 12.0, "caret y = {y}");
    }

    #[test]
    fn page_keys_scroll_the_note_in_editing_and_reading_views() {
        for preview in [false, true] {
            let ctx = egui::Context::default();
            let creation = eframe::CreationContext::_new_kittest(ctx.clone());
            let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
            let mut app = BoarNoteApp::new(&creation, Some(shot), None);
            let title = "Long note";
            let id = "page-keys";
            let source = format!("# {title}\n\n{}", "A line of text.\n".repeat(100));
            app.store.notes = vec![Note::from_seed(id, &source, 0, 0)];
            app.selected = Some(id.into());
            app.store.settings.preview = preview;
            let mut frame = |events| {
                let output = ctx.run(egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
                    events,
                    ..Default::default()
                }, |ctx| app.editor_panel(ctx, &theme::by_name("Moss"), &mut Vec::new()));
                output.shapes.iter().any(|shape| matches!(
                    &shape.shape, egui::Shape::Text(text)
                        if text.galley.text() == title && (0.0..44.0).contains(&text.pos.y)
                ))
            };
            let key = |key| egui::Event::Key {
                key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE,
            };
            assert!(!frame(vec![]));
            if !preview {
                ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("note-editor", id))));
            }
            frame(vec![key(egui::Key::PageDown)]);
            assert!(frame(vec![]), "Page Down should scroll with preview={preview}");
            frame(vec![key(egui::Key::PageUp)]);
            assert!(!frame(vec![]), "Page Up should return to the top with preview={preview}");
        }
    }

    #[test]
    fn dragging_a_selection_at_either_page_edge_scrolls_until_release() {
        for (edge_y, down) in [(590.0, true), (50.0, false)] {
            let ctx = egui::Context::default();
            let creation = eframe::CreationContext::_new_kittest(ctx.clone());
            let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
            let mut app = BoarNoteApp::new(&creation, Some(shot), None);
            let source = "# Long note\n\n".to_string() + &"A line of text to select.\n".repeat(100);
            let id = "selection-scroll";
            let mut note = Note::from_seed(id, &source, 0, 0);
            note.read_only = !down;
            app.store.notes = vec![note];
            app.selected = Some(id.into());
            ctx.data_mut(|data| data.insert_temp(egui::Id::new("shot-scroll"), 400.0_f32));
            let editor_id = egui::Id::new(("note-editor", id));
            let selection = || TextEdit::load_state(&ctx, editor_id).unwrap().cursor.char_range().unwrap();
            let mut time = 0.0;
            let mut frame = |events| {
                time += 1.0 / 60.0;
                let output = ctx.run(egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                }, |ctx| app.editor_panel(ctx, &theme::by_name("Moss"), &mut Vec::new()));
                output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == source => Some(text.pos),
                    _ => None,
                }).expect("the long note is painted")
            };
            frame(vec![]);
            let origin = frame(vec![]);
            let start = egui::pos2(origin.x + 18.0, 250.0);
            let edge = egui::pos2(start.x, edge_y);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(start)]);
            frame(vec![button(start, true)]);
            let anchor = selection().secondary.index;
            frame(vec![egui::Event::PointerMoved(egui::pos2(start.x, 300.0))]);
            assert_eq!(frame(vec![]).y, origin.y);

            let at_edge = frame(vec![egui::Event::PointerMoved(edge)]);
            let initial = selection().primary.index;
            let mut scrolled = at_edge;
            for _ in 0..20 {
                scrolled = frame(vec![]);
            }
            if down {
                assert!(scrolled.y < at_edge.y);
                assert!(selection().primary.index > initial);
            } else {
                assert!(scrolled.y > at_edge.y);
                assert!(selection().primary.index < initial);
            }
            assert_eq!(selection().secondary.index, anchor);

            frame(vec![button(edge, false)]);
            let settled = frame(vec![]);
            for _ in 0..5 {
                assert_eq!(frame(vec![]).y, settled.y);
            }
        }
    }

    #[test]
    fn opening_a_note_link_selects_its_archived_note_and_clears_search() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let mut note = Note::from_seed("linked-note", "# Linked note", 0, 0);
        note.archived = true;
        app.store.notes.push(note);
        app.search = "would hide the note".into();

        let url = crate::note_link::NoteLink::url("linked-note", model::DEFAULT_WORKSPACE);
        app.apply_action(Action::FollowLink(editor::LinkTarget::Web(url)), &ctx);

        assert_eq!(app.selected.as_deref(), Some("linked-note"));
        assert!(app.collection == Collection::Archive);
        assert!(app.search.is_empty());
    }

    #[test]
    fn opening_a_wiki_link_prefers_the_full_title_and_avoids_ambiguous_names() {
        let nested = Note::from_seed("nested", "# Guide/Writing", 0, 0);
        let short = Note::from_seed("short", "# Writing", 0, 0);
        let mut notes = vec![nested, short.clone()];
        assert_eq!(wiki_note_id(&notes, "Guide/Writing"), Some("nested"));
        assert_eq!(wiki_note_id(&notes, "Imported/Writing"), Some("short"));
        notes.push(short);
        assert_eq!(wiki_note_id(&notes, "Imported/Writing"), None);
    }

    #[test]
    fn customize_opens_the_editor_and_lists_the_copy_after_the_presets() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.apply_action(Action::ThemeSettings, &ctx);
        let mut render = |events| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 800.0))),
            events, ..Default::default()
        }, |ctx| {
            let palette = app.palette(ctx);
            app.preferences(ctx, &palette, &mut Vec::new());
            if let Some(dialog) = app.dialog.clone() {
                app.dialog_modal(ctx, &palette, dialog, &mut Vec::new());
            }
        });
        let position = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                _ => None,
            })
        };
        // First warm up the modal so its tracked rectangle can receive input.
        render(Vec::new());
        let list = render(Vec::new());
        let using = position(&list, "Using Moss").unwrap();
        let customize = position(&list, "Customize").unwrap();
        assert!(customize.x > using.x);
        assert!((customize.y - using.y).abs() < 4.0);
        assert!(position(&list, "Delete").is_none());

        let mut click = |pos| {
            render(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                render(vec![egui::Event::PointerButton {
                    pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                }]);
            }
            render(Vec::new())
        };
        let editor = click(customize);
        assert!(position(&editor, "Custom 1").is_some());
        assert!(position(&editor, "Sidebar background").is_some());
        let list = click(position(&editor, "Back to themes").unwrap());
        assert!(position(&list, "Using Custom 1").is_some());
        let custom = position(&list, "Custom 1").unwrap();
        let first_preset = position(&list, "Moss").unwrap();
        assert!(custom.y > first_preset.y);
        assert!(position(&list, "Delete").is_some());
        let editor = click(position(&list, "Customize").unwrap());
        assert!(position(&editor, "Custom 1").is_some());
        assert!(position(&editor, "Custom 2").is_none());
        let list = click(position(&editor, "Back to themes").unwrap());
        let confirm = click(position(&list, "Delete").unwrap());
        assert!(position(&confirm, "Delete custom theme").is_some());
        let list = click(position(&confirm, "Delete theme").unwrap());
        assert!(position(&list, "Using Moss").is_some());
        assert!(position(&list, "Delete").is_none());
    }

    #[test]
    fn restoring_welcome_selects_it_and_asks_before_replacing_edits() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState {
            path: PathBuf::new(),
            frame: 0,
            requested: false,
            finished: false,
            photo: false,
        };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.store.notes.retain(|note| note.id != model::WELCOME_NOTE_ID);
        app.search = "old search".into();
        app.apply_action(Action::RestoreWelcome, &ctx);
        assert_eq!(app.selected.as_deref(), Some(model::WELCOME_NOTE_ID));
        assert!(app.search.is_empty());

        app.store.note_mut(model::WELCOME_NOTE_ID).unwrap().body = "My edits".into();
        app.apply_action(Action::RestoreWelcome, &ctx);
        assert!(matches!(app.dialog, Some(Dialog::RestoreWelcome)));
        assert_eq!(app.store.note(model::WELCOME_NOTE_ID).unwrap().body, "My edits");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_menu_reveals_on_alt_alone_and_f10() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let mut frame = eframe::Frame::_new_kittest();
        let mut show_menu = |modifiers, events, focused| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(980.0, 620.0))),
                modifiers, events, focused, ..Default::default()
            };
            eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
            let output = ctx.run_ui(input, |ui| eframe::App::ui(&mut app, ui, &mut frame));
            output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "File"))
        };
        let none = egui::Modifiers::NONE;
        let alt = egui::Modifiers::ALT;
        let shift = egui::Modifiers::SHIFT;
        let key = |key, modifiers, pressed| egui::Event::Key {
            key, physical_key: None, pressed, repeat: false, modifiers,
        };

        assert!(!show_menu(none, vec![], true));
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("note-editor", model::WELCOME_NOTE_ID))));
        assert!(!show_menu(alt, vec![egui::Event::Ime(egui::ImeEvent::Enabled)], true));
        assert!(show_menu(none, vec![egui::Event::Ime(egui::ImeEvent::Disabled)], true));
        assert!(!show_menu(none, vec![key(egui::Key::Escape, none, true)], true));
        assert!(ctx.memory(|memory| memory.has_focus(egui::Id::new(("note-editor", model::WELCOME_NOTE_ID)))));

        assert!(!show_menu(alt, vec![], true));
        assert!(!show_menu(alt, vec![key(egui::Key::ArrowLeft, alt, true)], true));
        assert!(!show_menu(none, vec![], true));
        assert!(!show_menu(alt, vec![], true));
        assert!(!show_menu(none, vec![egui::Event::Ime(egui::ImeEvent::Commit("è".into()))], true));
        assert!(!show_menu(alt, vec![], true));
        assert!(!show_menu(none, vec![key(egui::Key::ArrowLeft, alt, false)], true));
        assert!(!show_menu(alt, vec![], true));
        assert!(!show_menu(none, vec![egui::Event::WindowFocused(false)], false));
        assert!(!show_menu(none, vec![egui::Event::WindowFocused(true)], true));

        assert!(!show_menu(shift, vec![key(egui::Key::F10, shift, true)], true));
        assert!(!show_menu(none, vec![key(egui::Key::F10, none, false)], true));
        assert!(show_menu(none, vec![key(egui::Key::F10, none, true)], true));

        let pos = egui::pos2(970.0, 600.0);
        show_menu(none, vec![egui::Event::PointerMoved(pos)], true);
        let button = |pressed| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: none,
        };
        show_menu(none, vec![button(true)], true);
        show_menu(none, vec![button(false)], true);
        assert!(!show_menu(none, vec![], true));
    }

    #[test]
    fn pane_shortcuts_toggle_independently_and_leave_heading_shortcuts_alone() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let command = egui::Modifiers::COMMAND;
        let alt_command = command | egui::Modifiers::ALT;
        for (key, modifiers, repeat, expected) in [
            (egui::Key::Num1, command, false, (true, true)),
            (egui::Key::Num1, alt_command, false, (false, true)),
            (egui::Key::Num1, alt_command, true, (false, true)),
            (egui::Key::Num2, alt_command, false, (false, false)),
            (egui::Key::Num1, alt_command, false, (true, false)),
            (egui::Key::Num2, alt_command, false, (true, true)),
        ] {
            let event = |pressed| egui::Event::Key {
                key, modifiers, pressed, repeat: false, physical_key: None,
            };
            let _ = ctx.run(egui::RawInput {
                modifiers,
                events: if repeat { vec![event(true)] } else { vec![event(false), event(true)] },
                ..Default::default()
            }, |ctx| app.global_shortcuts(ctx));
            assert_eq!((app.show_sidebar, app.show_notes), expected);
        }
    }

    #[test]
    fn desktop_menu_opens_and_dispatches_a_menu_action() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let palette = theme::by_name("Moss");
        theme::apply_context(&ctx, &palette, 13.0);
        let text_rect = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
        };
        let mut actions = Vec::new();
        let mut frame = |events| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(980.0, 620.0))),
            events, ..Default::default()
        }, |ctx| app.menu_bar(ctx, &palette, &mut actions));
        let mut click = |pos| {
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                }]);
            }
            frame(Vec::new())
        };
        // The first button is drawn inside the left padding of the bar.
        let output = click(egui::pos2(32.0, 19.0));
        let note = text_rect(&output, "New Note").expect("File menu opened");
        let shortcut = text_rect(&output, "Ctrl+N").expect("New Note displays its shortcut");
        assert!(shortcut.left() > note.right());
        assert!((shortcut.center().y - note.center().y).abs() < 1.0);
        let output = click(note.center());
        assert!(text_rect(&output, "New Note").is_none());
        assert!(matches!(actions.as_slice(), [Action::NewNote]));
    }

    #[test]
    fn more_button_opens_the_note_menu() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState {
            path: PathBuf::new(),
            frame: 0,
            requested: false,
            finished: false,
            photo: false,
        };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let palette = theme::by_name("Moss");
        let mut frame = |events| {
            ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1440.0, 900.0))),
                events,
                ..Default::default()
            }, |ctx| app.editor_panel(ctx, &palette, &mut Vec::new()))
        };
        for _ in 0..3 {
            frame(Vec::new());
        }
        let pos = egui::pos2(1413.0, 24.0);
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        let output = frame(Vec::new());
        assert!(ctx.memory(|memory| memory.any_popup_open()));
        let label = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Export note" => Some(text),
            _ => None,
        }).expect("the first menu action is visible");
        assert_eq!(label.galley.rows.len(), 1);
        assert!(label.pos.x < pos.x - 100.0 && label.pos.y > pos.y);
    }

    #[test]
    fn standalone_drawing_row_shows_only_its_title_and_label() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let mut note = Note::from_seed("diagram", "# Diagram\n\n![Drawing canvas]()\n", 0, 0);
        note.pinned = true;
        let row = RowData::from(&note);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.note_row(ui, &theme::by_name("Moss"), &row, &mut Vec::new());
            });
        });
        let labels: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        }).collect();
        assert_eq!(labels, ["Diagram", "Excalidraw drawing"]);
        note.body.push_str("\nSome Markdown.");
        assert!(!RowData::from(&note).standalone_drawing);
    }

    #[test]
    fn renaming_a_note_preserves_its_content() {
        let mut note = Note::from_seed("draft", "## Old title\r\n\r\nNote content.\r\n", 0, 0);
        assert!(rename_note_heading(&mut note, "New title"));
        assert_eq!(note.body, "## New title\r\n\r\nNote content.\r\n");
        assert!(!rename_note_heading(&mut note, "New title"));

        note.body = "- First list item\n- Second list item".into();
        assert!(rename_note_heading(&mut note, "List"));
        assert_eq!(note.body, "# List\n\n- First list item\n- Second list item");

        #[cfg(feature = "excalidraw")]
        {
            note.body = crate::drawing::EMPTY_NOTE.into();
            assert!(rename_note_heading(&mut note, "Diagram"));
            assert_eq!(note.title(), "Diagram");
            assert_eq!(note.standalone_drawing_path(), Some(""));
        }
    }

    #[test]
    fn date_filters_use_calendar_periods() {
        let date = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
        let today = date(2026, 1, 2);
        let same_week = date(2025, 12, 31);
        let next_week = date(2026, 1, 5);
        assert!(Collection::Today.includes_date(today, today));
        assert!(!Collection::Today.includes_date(same_week, today));
        assert!(Collection::ThisWeek.includes_date(same_week, today));
        assert!(!Collection::ThisWeek.includes_date(next_week, today));
        assert!(Collection::ThisMonth.includes_date(next_week, today));
        assert!(!Collection::ThisMonth.includes_date(same_week, today));
        assert!(!Collection::ThisMonth.includes_date(date(2025, 1, 2), today));
        assert!(Collection::ThisYear.includes_date(date(2026, 12, 31), today));
        assert!(!Collection::ThisYear.includes_date(same_week, today));
    }

    #[test]
    fn sidebar_shows_workspace_tags_and_keeps_trash_outside() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState { path: PathBuf::new(), frame: 0, requested: false, finished: false, photo: false };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        app.workspaces.entries.push(model::Workspace { id: "research".into(), name: "Research".into() });
        let mut note = Note::new();
        note.body = "#travel/coast".into();
        app.store.notes.push(note);
        let palette = theme::by_name("Moss");
        let mut actions = Vec::new();
        let mut render = |events| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 800.0))),
            events, ..Default::default()
        }, |ctx| app.sidebar(ctx, &palette, &mut actions));
        let output = render(Vec::new());
        let position = |output: &egui::FullOutput, label: &str| output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos),
            _ => None,
        });
        let workspace = position(&output, "Default").unwrap();
        let tag = position(&output, "travel").unwrap();
        let child = position(&output, "coast").unwrap();
        assert!(child.x > tag.x && tag.x > workspace.x);
        assert!(position(&output, "Research").unwrap().y > child.y);
        let sections = ["Default", "Today", "This Week", "Locked", "Pinned", "Tags", "travel"];
        assert!(sections.windows(2).all(|pair| position(&output, pair[0]).unwrap().y < position(&output, pair[1]).unwrap().y));
        for filter in ["This Month", "This Year", "Untagged", "Todo"] {
            assert!(position(&output, filter).is_none());
        }
        let click = egui::pos2(12.0, workspace.y + 6.0);
        let pointer = |pressed| egui::Event::PointerButton {
            pos: click, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        };
        render(vec![egui::Event::PointerMoved(click), pointer(true)]);
        render(vec![pointer(false)]);
        let collapsed = render(Vec::new());
        for label in &sections[1..] {
            assert!(position(&collapsed, label).is_none());
        }
        assert!(position(&collapsed, "Research").is_some());
        assert!(position(&collapsed, "Trash").is_some());
        assert!(position(&collapsed, "Settings").unwrap().y > position(&output, "Trash").unwrap().y);
        drop(render);
        app.workspace_expanded = true;
        app.store.settings.sidebar_filters.remove(&SidebarFilter::Today);
        app.store.settings.sidebar_filters.insert(SidebarFilter::ThisYear);
        app.store.settings.sidebar_filters.remove(&SidebarFilter::Locked);
        let output = ctx.run(egui::RawInput::default(), |ctx| app.sidebar(ctx, &palette, &mut actions));
        assert!(position(&output, "Today").is_none());
        assert!(position(&output, "This Year").is_some());
        assert!(position(&output, "Locked").is_none());
        assert!(position(&output, "This Year").unwrap().y < position(&output, "Tags").unwrap().y);
    }

    #[test]
    fn enter_submits_the_unlock_password() {
        let ctx = egui::Context::default();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let shot = ShotState {
            path: PathBuf::new(),
            frame: 0,
            requested: false,
            finished: false,
            photo: false,
        };
        let mut app = BoarNoteApp::new(&creation, Some(shot), None);
        let id = app.selected.clone().unwrap();
        app.store.note_mut(&id).unwrap().seal("a test password").unwrap();
        app.dialog = Some(Dialog::Unlock {
            note_id: id.clone(),
            password: "a test password".to_owned(),
            error: String::new(),
        });
        let palette = theme::by_name("Moss");
        let mut render = |ctx: &egui::Context| {
            let dialog = app.dialog.clone().unwrap();
            app.dialog_modal(ctx, &palette, dialog, &mut Vec::new());
        };
        let _ = ctx.run(egui::RawInput::default(), &mut render);
        let _ = ctx.run(egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: Some(egui::Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        }, &mut render);
        assert!(app.dialog.is_none());
        assert!(app.store.note(&id).unwrap().unlocked);
    }
}
