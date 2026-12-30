mod app;
mod cli;
mod dropbox;
#[cfg(feature = "excalidraw")]
mod drawing;
mod editor;
mod formatting;
mod emoji;
mod export;
mod fold;
mod html_import;
mod html_preview;
mod icons;
#[cfg(target_os = "macos")]
mod menu_mac;
mod markdown;
mod model;
mod note_link;
#[cfg(debug_assertions)]
mod panic_report;
mod attachments;
mod oauth;
mod selection;
mod rich_content;
mod s3;
mod icloud;
mod sync;
mod table_editor;
mod tag_icons;
mod theme;
mod zip;
mod backup;

use eframe::egui;
use std::path::PathBuf;

use app::{BoarNoteApp, ShotState};

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(result) = cli::run(&args[1..]) {
        if let Err(error) = result {
            eprintln!("boar: {error}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let link_index = match args.get(1).map(String::as_str) {
        Some("--open-note-link") => Some(2),
        Some(url) if url.starts_with("boar:") => Some(1),
        _ => None,
    };
    let note_url = if let Some(index) = link_index {
        match args.get(index).filter(|url| args.len() == index + 1 && note_link::NoteLink::parse(url).is_some()) {
            Some(url) => Some(url.as_str()),
            None => return Err(eframe::Error::AppCreation("Invalid Boar Note link.".into())),
        }
    } else {
        None
    };
    let mut shot_path: Option<PathBuf> = None;
    let mut start_view: Option<String> = None;
    let mut icon_path: Option<PathBuf> = None;
    let mut i = if note_url.is_some() { args.len() } else { 1 };
    while i < args.len() {
        match args[i].as_str() {
            "--export-icon" if i + 1 < args.len() => {
                icon_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--screenshot" if i + 1 < args.len() => {
                shot_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--view" if i + 1 < args.len() => {
                start_view = Some(args[i + 1].clone());
                i += 2;
            }
            "--help" | "-h" => return cli::help()
                .map_err(|error| eframe::Error::AppCreation(error.into())),
            "--version" | "-V" => {
                println!("{} {}", model::APP_NAME, model::VERSION);
                return Ok(());
            }
            other => {
                if other.starts_with('-') {
                    eprintln!("Unknown option: {other}");
                }
                i += 1;
            }
        }
    }
    if let Some(path) = icon_path {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let icon = render_icon(1024);
        if let Err(err) = image::save_buffer(&path, &icon.rgba, icon.width, icon.height,
            image::ColorType::Rgba8) {
            eprintln!("could not write the icon: {err}");
        } else {
            println!("icon written to {}", path.display());
        }
        return Ok(());
    }
    if let Some(path) = &shot_path {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let is_shot = shot_path.is_some();
    let inbox = if is_shot {
        None
    } else {
        let directory = model::workspace_directory(model::DEFAULT_WORKSPACE);
        #[cfg(debug_assertions)]
        panic_report::install(directory.join("panic-reports"));
        let Some(inbox) = note_link::Inbox::start(directory, note_url)
            .map_err(|error| eframe::Error::AppCreation(error.into()))?
        else {
            return Ok(());
        };
        Some(inbox)
    };
    #[cfg(target_os = "macos")]
    let _url_handler = inbox.as_ref().map(note_link::mac::install);
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1108.0, 900.0])
        .with_min_inner_size([980.0, 620.0])
        .with_title("Boar")
        .with_icon(std::sync::Arc::new(window_icon()));
    #[cfg(target_os = "macos")]
    {
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_title_shown(false)
            .with_titlebar_shown(false);
    }
    if is_shot {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    if is_shot {
        options.event_loop_builder = Some(Box::new(
            |builder: &mut eframe::EventLoopBuilder<eframe::UserEvent>| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            },
        ));
    }

    // Keep the existing eframe storage identifier for window settings.
    eframe::run_native(
        "Boar",
        options,
        Box::new(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            // `--view photo` turns the window picture into the JPG export
            // path: the note page alone, cropped and saved as a picture.
            let photo = start_view.as_deref() == Some("photo");
            let shot = shot_path.map(|path| ShotState {
                path,
                frame: 0,
                requested: false,
                finished: false,
                photo,
            });
            let _lock = inbox.as_ref().map(|_| model::lock_library()).transpose()?;
            let mut app = BoarNoteApp::new(cc, shot, start_view);
            if inbox.is_some() {
                match selection::Server::start(&model::workspace_directory(model::DEFAULT_WORKSPACE), cc.egui_ctx.clone()) {
                    Ok(server) => app.selection_server = Some(server),
                    Err(error) => eprintln!("Could not enable boar selection: {error}"),
                }
            }
            app.note_link_inbox = inbox;
            Ok(Box::new(app))
        }),
    )
}

fn render_icon(size: u32) -> egui::IconData {
    let image = image::load_from_memory(include_bytes!("../assets/boar-1024.png"))
        .expect("Boar Note icon asset must be a valid image")
        .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    egui::IconData { rgba: image.into_raw(), width: size, height: size }
}

fn window_icon() -> egui::IconData {
    render_icon(256)
}
