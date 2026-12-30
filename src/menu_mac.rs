//! The Mac's own top-of-screen menu bar. On macOS the menus live outside
//! the window, in NSApp's main menu, exactly like the original; the other
//! platforms keep Boar Note's in-window menu strip.
//!
//! Items post into a channel the app drains each frame; clipboard and undo
//! items inject the events the focused text field understands. Every item
//! with a key equivalent owns that shortcut: macOS hands the press to the
//! menu instead of the window, so nothing is handled twice.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{define_class, msg_send, sel, ClassType, MainThreadOnly};

use eframe::egui;

use crate::app::{Action, CopyKind, FormatKind};

#[derive(Clone, Debug)]
pub enum MenuEvent {
    Action(Action),
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    SelectAll,
}

#[derive(Clone, Copy)]
enum Mods {
    Cmd,
    ShiftCmd,
    CtrlCmd,
    AltCmd,
    Plain,
}

#[derive(Clone)]
struct Spec {
    title: &'static str,
    key: &'static str,
    mods: Mods,
    ev: MenuEvent,
}

fn act(title: &'static str, key: &'static str, mods: Mods, action: Action) -> Spec {
    Spec {
        title,
        key,
        mods,
        ev: MenuEvent::Action(action),
    }
}

fn cmd(title: &'static str, key: &'static str, mods: Mods, ev: MenuEvent) -> Spec {
    Spec {
        title,
        key,
        mods,
        ev,
    }
}

/// Every menu item ever created, in creation order; an item's tag is its
/// index plus one, so the table maps a tag back to its event.
static TABLE: OnceLock<Vec<Spec>> = OnceLock::new();
static CHANNEL: OnceLock<Mutex<Sender<MenuEvent>>> = OnceLock::new();
static RX: OnceLock<Mutex<Receiver<MenuEvent>>> = OnceLock::new();
static EGUI_CTX: OnceLock<egui::Context> = OnceLock::new();
static TRASH_CONTEXT: AtomicBool = AtomicBool::new(false);

pub fn set_trash_context(trashed: bool) {
    TRASH_CONTEXT.store(trashed, Ordering::Relaxed);
}

fn tag_to_event(tag: isize) -> Option<MenuEvent> {
    let t = TABLE.get()?;
    t.get((tag - 1) as usize).map(|spec| spec.ev.clone())
}

define_class!(
    // SAFETY:
    // - The superclass NSObject has no subclassing requirements.
    // - `MenuTarget` does not implement `Drop`.
    #[unsafe(super = NSObject)]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &objc2_app_kit::NSMenuItem) -> objc2::runtime::Bool {
            let restricted = matches!(tag_to_event(item.tag()), Some(MenuEvent::Action(action)) if action.unavailable_in_trash());
            objc2::runtime::Bool::new(!restricted || !TRASH_CONTEXT.load(Ordering::Relaxed))
        }

        // SAFETY: the selector exists and the signature is correct.
        #[unsafe(method(denAction:))]
        fn den_action(&self, sender: &AnyObject) {
            // SAFETY: NSMenuItem always answers `tag`.
            let tag: isize = unsafe { msg_send![sender, tag] };
            if let Some(ev) = tag_to_event(tag) {
                if let Some(tx) = CHANNEL.get() {
                    let _ = tx.lock().unwrap().send(ev);
                }
                // The menu fires outside egui's input: wake the UI up.
                if let Some(ctx) = EGUI_CTX.get() {
                    ctx.request_repaint();
                }
            }
        }
    }
);

fn ns(s: &str) -> Retained<objc2_foundation::NSString> {
    objc2_foundation::NSString::from_str(s)
}

fn make_item(
    mtm: objc2_foundation::MainThreadMarker,
    spec: &Spec,
    tag: isize,
    target: &MenuTarget,
) -> Retained<objc2_app_kit::NSMenuItem> {
    use objc2_app_kit::{NSEventModifierFlags, NSMenuItem};
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &ns(spec.title),
            Some(sel!(denAction:)),
            &ns(spec.key),
        )
    };
    item.setTag(tag);
    let mask = match spec.mods {
        // The menu routes clipboard commands to the focused editor, including image pastes.
        Mods::Cmd if spec.ev.clipboard_selector().is_some() => NSEventModifierFlags::Command,
        Mods::Cmd | Mods::Plain => NSEventModifierFlags::empty(),
        Mods::ShiftCmd => NSEventModifierFlags::Shift | NSEventModifierFlags::Command,
        Mods::CtrlCmd => NSEventModifierFlags::Control | NSEventModifierFlags::Command,
        Mods::AltCmd => NSEventModifierFlags::Option | NSEventModifierFlags::Command,
    };
    item.setKeyEquivalentModifierMask(mask);
    // SAFETY: the target is leaked in `install` and outlives the menu.
    unsafe { item.setTarget(Some(target)) };
    item
}

fn system_item(
    mtm: objc2_foundation::MainThreadMarker,
    title: &str,
    action: Sel,
    key: &str,
) -> Retained<objc2_app_kit::NSMenuItem> {
    use objc2_app_kit::NSMenuItem;
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &ns(title),
            Some(action),
            &ns(key),
        )
    };
    // A nil target lets the responder chain find the standard handler.
    unsafe { item.setTarget(None::<&AnyObject>) };
    item
}

fn submenu(
    mtm: objc2_foundation::MainThreadMarker,
    title: &str,
) -> (Retained<objc2_app_kit::NSMenu>, Retained<objc2_app_kit::NSMenuItem>) {
    use objc2_app_kit::{NSMenu, NSMenuItem};
    let menu = NSMenu::new(mtm);
    menu.setTitle(&ns(title));
    let parent = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &ns(title),
            None,
            &ns(""),
        )
    };
    parent.setSubmenu(Some(&menu));
    (menu, parent)
}

/// Add one item, remembering its tag for the dispatch table.
fn add(
    mtm: objc2_foundation::MainThreadMarker,
    menu: &objc2_app_kit::NSMenu,
    flat: &mut Vec<Spec>,
    spec: Spec,
    target: &MenuTarget,
) {
    let tag = flat.len() as isize + 1;
    flat.push(spec.clone());
    menu.addItem(&make_item(mtm, &spec, tag, target));
}

fn add_specs(
    mtm: objc2_foundation::MainThreadMarker,
    menu: &objc2_app_kit::NSMenu,
    flat: &mut Vec<Spec>,
    specs: Vec<Spec>,
    target: &MenuTarget,
) {
    for spec in specs {
        add(mtm, menu, flat, spec, target);
    }
}

fn separator(mtm: objc2_foundation::MainThreadMarker, menu: &objc2_app_kit::NSMenu) {
    menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
}

/// Build the native menu bar once. Calling it again does nothing.
pub fn install(ctx: &egui::Context) {
    if EGUI_CTX.set(ctx.clone()).is_err() {
        return; // Already installed.
    }
    let (tx, rx) = channel::<MenuEvent>();
    let _ = CHANNEL.set(Mutex::new(tx));
    RX.get_or_init(|| Mutex::new(rx));

    let swipe = block2::RcBlock::new(|event: std::ptr::NonNull<objc2_app_kit::NSEvent>| {
        // AppKit passes a live event for the duration of this callback.
        let delta = unsafe { event.as_ref() }.deltaX();
        if delta != 0.0 {
            if let Some(tx) = CHANNEL.get() {
                let _ = tx.lock().unwrap().send(MenuEvent::Action(Action::NavigateHistory { forward: delta < 0.0 }));
            }
            if let Some(ctx) = EGUI_CTX.get() {
                ctx.request_repaint();
            }
        }
        event.as_ptr()
    });
    // The local monitor and its retained token live for the application session.
    let monitor = unsafe {
        objc2_app_kit::NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            objc2_app_kit::NSEventMask::Swipe, &swipe,
        )
    };
    std::mem::forget(monitor);

    let mtm = objc2_foundation::MainThreadMarker::new()
        .expect("the menu bar must be built on the main thread");
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);

    // SAFETY: the class registers on first use and `new` is NSObject's
    // plain allocator.
    let target: Retained<MenuTarget> = unsafe { msg_send![MenuTarget::class(), new] };

    let mut flat: Vec<Spec> = Vec::new();
    let main = objc2_app_kit::NSMenu::new(mtm);

    // The app menu: the first item of the main menu carries the app submenu.
    let (app_menu, app_item) = submenu(mtm, "Boar");
    add(mtm, &app_menu, &mut flat, act("About Boar Note", "", Mods::Plain, Action::About), &target);
    add(mtm, &app_menu, &mut flat, act("Preferences", ",", Mods::Cmd, Action::Prefs), &target);
    add(mtm, &app_menu, &mut flat, act("Quit Boar", "q", Mods::Cmd, Action::Quit), &target);
    separator(mtm, &app_menu);
    app_menu.addItem(&system_item(mtm, "Hide Boar", sel!(hide:), "h"));
    app_menu.addItem(&system_item(mtm, "Quit Boar", sel!(terminate:), "q"));
    main.addItem(&app_item);

    // File.
    let (menu, parent) = submenu(mtm, "File");
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("New Note", "n", Mods::Cmd, Action::NewNote),
            act("New Tag", "n", Mods::ShiftCmd, Action::NewTag),
            act("Quick Open", "o", Mods::Cmd, Action::QuickOpen),
            act("Import Notes or Backup", "", Mods::Plain, Action::Import),
            act("Add Files", "", Mods::Plain, Action::AttachFile),
            act("Export Note", "e", Mods::ShiftCmd, Action::ExportNote),
            act("Backup Notes", "b", Mods::ShiftCmd, Action::Backup),
        ],
        &target,
    );
    separator(mtm, &menu);
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("Move to Trash", "", Mods::Plain, Action::MoveTrash),
            act("Empty Trash", "", Mods::Plain, Action::EmptyTrash),
        ],
        &target,
    );
    separator(mtm, &menu);
    menu.addItem(&system_item(mtm, "Close", sel!(performClose:), "w"));
    main.addItem(&parent);

    // Edit.
    let (menu, parent) = submenu(mtm, "Edit");
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            cmd("Undo", "z", Mods::Cmd, MenuEvent::Undo),
            cmd("Redo", "z", Mods::ShiftCmd, MenuEvent::Redo),
        ],
        &target,
    );
    separator(mtm, &menu);
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            cmd("Cut", "x", Mods::Cmd, MenuEvent::Cut),
            cmd("Copy", "c", Mods::Cmd, MenuEvent::Copy),
            cmd("Paste", "v", Mods::Cmd, MenuEvent::Paste),
            cmd("Select All", "a", Mods::Cmd, MenuEvent::SelectAll),
        ],
        &target,
    );
    separator(mtm, &menu);
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("Find", "f", Mods::Cmd, Action::Find),
            act(
                "Find and Replace",
                "f",
                Mods::ShiftCmd,
                Action::FindReplace,
            ),
        ],
        &target,
    );
    separator(mtm, &menu);
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("Duplicate Note", "d", Mods::ShiftCmd, Action::Duplicate),
            act("Copy Link to Note", "", Mods::Plain, Action::CopyLink),
            act(
                "Copy as Markdown",
                "c",
                Mods::AltCmd,
                Action::CopyAs(CopyKind::Markdown),
            ),
            act("Copy as HTML", "", Mods::Plain, Action::CopyAs(CopyKind::Html)),
            act(
                "Copy as Plain Text",
                "",
                Mods::Plain,
                Action::CopyAs(CopyKind::Plain),
            ),
        ],
        &target,
    );
    separator(mtm, &menu);
    let emoji = system_item(mtm, "Emoji & Symbols", sel!(orderFrontCharacterPalette:), " ");
    emoji.setKeyEquivalentModifierMask(
        objc2_app_kit::NSEventModifierFlags::Control | objc2_app_kit::NSEventModifierFlags::Command,
    );
    menu.addItem(&emoji);
    main.addItem(&parent);

    // Note.
    let (menu, parent) = submenu(mtm, "Note");
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("Pin Note", "p", Mods::ShiftCmd, Action::Pin),
            act("Archive Note", "a", Mods::ShiftCmd, Action::ArchiveNote),
            act("Lock Note", "", Mods::Plain, Action::Lock),
            act(
                "Make Read-Only / Allow Editing",
                "",
                Mods::Plain,
                Action::ToggleReadOnly,
            ),
        ],
        &target,
    );
    main.addItem(&parent);

    // Format.
    let (menu, parent) = submenu(mtm, "Format");
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("Bold", "b", Mods::Cmd, Action::Format(FormatKind::Bold)),
            act(
                "Italic",
                "i",
                Mods::Cmd,
                Action::Format(FormatKind::Italic),
            ),
            act(
                "Underline",
                "u",
                Mods::Cmd,
                Action::Format(FormatKind::Underline),
            ),
            act(
                "Strikethrough",
                "s",
                Mods::ShiftCmd,
                Action::Format(FormatKind::Strike),
            ),
            act(
                "Highlight",
                "h",
                Mods::ShiftCmd,
                Action::Format(FormatKind::Highlight),
            ),
            act("Code", "e", Mods::Cmd, Action::Format(FormatKind::Code)),
            act(
                "Code Block",
                "",
                Mods::Plain,
                Action::Format(FormatKind::CodeBlock),
            ),
        ],
        &target,
    );
    separator(mtm, &menu);
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act(
                "Heading 1",
                "1",
                Mods::Cmd,
                Action::Format(FormatKind::Heading(1)),
            ),
            act(
                "Heading 2",
                "2",
                Mods::Cmd,
                Action::Format(FormatKind::Heading(2)),
            ),
            act(
                "Heading 3",
                "3",
                Mods::Cmd,
                Action::Format(FormatKind::Heading(3)),
            ),
            act(
                "Body Text",
                "0",
                Mods::Cmd,
                Action::Format(FormatKind::Heading(0)),
            ),
        ],
        &target,
    );
    separator(mtm, &menu);
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act(
                "Bulleted List",
                "u",
                Mods::ShiftCmd,
                Action::Format(FormatKind::Bullet),
            ),
            act(
                "Numbered List",
                "o",
                Mods::ShiftCmd,
                Action::Format(FormatKind::Numbered),
            ),
            act("To-Do", "l", Mods::ShiftCmd, Action::Format(FormatKind::Todo)),
            act("Quote", "", Mods::Plain, Action::Format(FormatKind::Quote)),
            act(
                "Link",
                "k",
                Mods::ShiftCmd,
                Action::Format(FormatKind::Link),
            ),
            act(
                "Line Separator",
                "",
                Mods::Plain,
                Action::Format(FormatKind::Separator),
            ),
            act(
                "Clear Inline Style",
                "",
                Mods::Plain,
                Action::Format(FormatKind::Clear),
            ),
        ],
        &target,
    );
    main.addItem(&parent);

    // View.
    let (menu, parent) = submenu(mtm, "View");
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("Toggle Sidebar", "1", Mods::AltCmd, Action::ToggleSidebar),
            act("Toggle Note List", "2", Mods::AltCmd, Action::ToggleNotes),
            act("Show Information", "", Mods::Plain, Action::ToggleInfo),
        ],
        &target,
    );
    separator(mtm, &menu);
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("Focus Mode", "f", Mods::CtrlCmd, Action::ToggleFocus),
            act(
                "Typewriter Mode",
                "t",
                Mods::CtrlCmd,
                Action::ToggleTypewriter,
            ),
            act("Reading View", "", Mods::Plain, Action::TogglePreview),
        ],
        &target,
    );
    separator(mtm, &menu);
    // Theme submenu: every palette, as in the in-window menu.
    let (theme_menu, theme_item) = submenu(mtm, "Theme");
    for palette in crate::theme::THEMES {
        add(
            mtm,
            &theme_menu,
            &mut flat,
            act("theme", "", Mods::Plain, Action::Theme(palette.name.to_string())),
            &target,
        );
    }
    separator(mtm, &theme_menu);
    add(mtm, &theme_menu, &mut flat, act("Theme Settings", "", Mods::Plain, Action::ThemeSettings), &target);
    menu.addItem(&theme_item);
    // Text Size submenu.
    let (size_menu, size_item) = submenu(mtm, "Text Size");
    for (label, size) in [
        ("Small", 14.0),
        ("Default", 16.0),
        ("Large", 18.0),
        ("Extra Large", 21.0),
    ] {
        add(
            mtm,
            &size_menu,
            &mut flat,
            act(label, "", Mods::Plain, Action::FontSize(size)),
            &target,
        );
    }
    menu.addItem(&size_item);
    separator(mtm, &menu);
    add(
        mtm,
        &menu,
        &mut flat,
        act("Archived Notes", "", Mods::Plain, Action::SetCollection(crate::app::Collection::Archive)),
        &target,
    );
    main.addItem(&parent);

    // Sync.
    let (menu, parent) = submenu(mtm, "Sync");
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("Sync Now", "", Mods::Plain, Action::SyncNow),
            act("Sync Settings", "", Mods::Plain, Action::SyncSettings),
        ],
        &target,
    );
    main.addItem(&parent);

    // Window: the standard items, so the bar feels like the Mac's own.
    let (menu, parent) = submenu(mtm, "Window");
    menu.addItem(&system_item(
        mtm,
        "Minimize",
        sel!(performMiniaturize:),
        "m",
    ));
    menu.addItem(&system_item(mtm, "Zoom", sel!(performZoom:), ""));
    main.addItem(&parent);

    // Help.
    let (menu, parent) = submenu(mtm, "Help");
    add_specs(
        mtm,
        &menu,
        &mut flat,
        vec![
            act("Restore Welcome Note", "", Mods::Plain, Action::RestoreWelcome),
            act("Keyboard Shortcuts", "", Mods::Plain, Action::Shortcuts),
            act("About Boar Note", "", Mods::Plain, Action::About),
        ],
        &target,
    );
    main.addItem(&parent);

    app.setMainMenu(Some(&main));
    let _ = TABLE.set(flat);

    // The target must outlive the menu: NSMenu does not retain its target.
    std::mem::forget(target);
}

/// Hand the menu's events to the app, and inject clipboard and undo events
/// into egui's input for the focused text field.
pub fn poll(
    ctx: &egui::Context,
    actions: &mut Vec<Action>,
    #[cfg(feature = "excalidraw")] drawing: Option<&crate::drawing::Drawing>,
) {
    let Some(rx) = RX.get() else { return };
    let rx = rx.lock().unwrap();
    while let Ok(ev) = rx.try_recv() {
        #[cfg(feature = "excalidraw")]
        if ev.clipboard_selector().is_some_and(|selector| {
            drawing.is_some_and(|drawing| drawing.perform_clipboard_action(selector))
        }) {
            continue;
        }
        match ev {
            MenuEvent::Action(a) => actions.push(a),
            MenuEvent::Copy => push_event(ctx, egui::Event::Copy),
            MenuEvent::Cut => push_event(ctx, egui::Event::Cut),
            MenuEvent::Paste => push_event(ctx, crate::editor::clipboard_paste_event()),
            MenuEvent::Undo => key_event(ctx, egui::Key::Z, egui::Modifiers::COMMAND),
            MenuEvent::Redo => key_event(
                ctx,
                egui::Key::Z,
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            ),
            MenuEvent::SelectAll => key_event(ctx, egui::Key::A, egui::Modifiers::COMMAND),
        }
    }
}

impl MenuEvent {
    fn clipboard_selector(&self) -> Option<Sel> {
        match self {
            Self::Copy => Some(sel!(copy:)),
            Self::Cut => Some(sel!(cut:)),
            Self::Paste => Some(sel!(paste:)),
            _ => None,
        }
    }
}

fn push_event(ctx: &egui::Context, event: egui::Event) {
    ctx.input_mut(|i| i.events.push(event));
}

fn key_event(ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
    ctx.input_mut(|i| {
        i.events.push(egui::Event::Key {
            key,
            pressed: true,
            repeat: false,
            modifiers,
            physical_key: None,
        })
    });
}
