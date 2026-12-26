use std::fs::{self, TryLockError};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::Path;

use serde_json::json;

use crate::attachments;
use crate::model::{self, Note, Store, Workspace, Workspaces};

const HELP: &str = "Boar Note — a local-first Markdown notebook

Usage
  boar
  boar workspaces
  boar list [--workspace ID]
  boar selection
  boar read ID [--workspace ID] [--start-line N --line-count N]
  boar update ID [--workspace ID] [--start-line N --line-count N] [--force] < FILE
  boar assets add ID FILE [--workspace ID]
  boar assets list ID [--workspace ID]
  boar assets remove ID ASSET_PATH [--workspace ID]
  boar assets gc [--workspace ID] [--dry-run]
  boar markdown
  boar help

workspaces prints a JSON object with the active workspace and the available
workspace IDs and names. list prints a JSON array with IDs, titles, formats,
and note flags, including archived and trashed notes. The active workspace
is used by default.

selection prints the open Markdown note's ID, workspace, title, source
range and selected text as JSON. It requires the desktop editor to be open.

read writes the exact Markdown or HTML source to stdout. update replaces
the entire source with UTF-8 from stdin while Boar Note is open or closed.
Pass --start-line and --line-count together to read or replace a range of
existing lines. The first line is 1 and the count must be positive.
Empty input deletes the selected lines. If replacement text has no final
line ending and more lines follow, update adds the original line ending.
Use --force to update a read-only note, including imported HTML.
For an encrypted note, supply its password in BOARNOTE_NOTE_PASSWORD.

assets add imports an image, appends its Markdown reference and prints its
asset path. assets list prints the note's registered attachments as JSON.
assets remove removes standalone Markdown image references to the given path.
assets gc reclaims registered attachments that have been unreferenced for at
least 24 hours. Use --dry-run to list candidates and local bytes without
writing or syncing. On a connected workspace, gc runs a sync to confirm and
propagate deletions. Trashed and unreadable encrypted notes are skipped.

Run boar markdown for supported syntax and copyable examples.

Desktop options
  boar --open-note-link URL
  boar --screenshot FILE [--view STATE]
  boar --export-icon FILE
  boar --version
";

const MARKDOWN_GUIDE: &str = include_str!("../docs/markdown.md");

pub fn help() -> Result<(), String> {
    write_output(HELP.as_bytes())
}

pub fn run(args: &[String]) -> Option<Result<(), String>> {
    let (command, args) = args.split_first()?;
    match command.as_str() {
        "help" | "--help" | "-h" => Some(help()),
        "markdown" => Some(match args {
            [] => write_output(MARKDOWN_GUIDE.as_bytes()),
            [flag] if flag == "--help" || flag == "-h" => write_output(MARKDOWN_GUIDE.as_bytes()),
            _ => Err("Usage: boar markdown".into()),
        }),
        "workspaces" if args.is_empty() => Some(Workspaces::try_load().and_then(write_json)),
        "workspaces" if matches!(args, [arg] if arg == "--help" || arg == "-h") => Some(help()),
        "workspaces" => Some(Err("Usage: boar workspaces".into())),
        "selection" if args.is_empty() => Some(read_selection()),
        "selection" if matches!(args, [arg] if arg == "--help" || arg == "-h") => Some(help()),
        "selection" => Some(Err("Usage: boar selection".into())),
        "list" | "read" | "update" => Some(run_note_command(command, args)),
        "assets" => Some(run_assets(args)),
        _ => None,
    }
}

fn read_selection() -> Result<(), String> {
    use crate::selection::Reply;
    let reply = crate::selection::read(&model::workspace_directory(model::DEFAULT_WORKSPACE))?;
    let selection = match reply {
        Reply::Selection(selection) => selection,
        Reply::Encrypted(cipher) => {
            let json = model::decrypt_body(&note_password()?, &cipher)?;
            serde_json::from_str(&json).map_err(|error| error.to_string())?
        }
        Reply::Error(error) => return Err(error),
    };
    write_json(selection)
}

fn run_note_command(command: &str, args: &[String]) -> Result<(), String> {
    let (mut id, mut workspace, mut force) = (None, None, false);
    let (mut start_line, mut line_count) = (None, None);
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--help" | "-h" => return help(),
            "--workspace" if workspace.is_none() => {
                workspace = Some(
                    args.next()
                        .filter(|id| model::valid_workspace_id(id))
                        .ok_or("--workspace requires a workspace ID. See boar workspaces.")?,
                );
            }
            "--force" if command == "update" && !force => force = true,
            "--start-line" if command != "list" && start_line.is_none() => {
                start_line = Some(positive_number(arg, args.next())?);
            }
            "--line-count" if command != "list" && line_count.is_none() => {
                line_count = Some(positive_number(arg, args.next())?);
            }
            id_arg if !id_arg.starts_with('-') && command != "list" && id.is_none() => {
                id = Some(id_arg);
            }
            _ => return Err(format!("Unexpected argument {arg}. See boar help.")),
        }
    }

    let id = match (command, id) {
        ("list", _) => "",
        (_, Some(id)) => id,
        _ => return Err(format!("{command} requires a note ID. See boar list.")),
    };
    let lines = match (start_line, line_count) {
        (None, None) => None,
        (Some(start), Some(count)) => Some((start, count)),
        _ => return Err("Use --start-line and --line-count together.".into()),
    };

    let (replacement, _lock) = if command == "update" {
        let mut source = String::new();
        io::stdin()
            .read_to_string(&mut source)
            .map_err(|error| format!("Could not read UTF-8 from stdin: {error}"))?;
        (Some(source), Some(lock_library()?))
    } else {
        (None, None)
    };

    let workspace = resolve_workspace(workspace)?;
    let path = model::workspace_directory(&workspace.id).join("library.json");
    let mut store = read_library(&path)?;

    match command {
        "list" => {
            let notes: Vec<_> = store
                .notes
                .iter()
                .map(|note| {
                    json!({
                        "id": note.id,
                        "title": note.title(),
                        "format": if note.html_filename.is_some() { "html" } else { "markdown" },
                        "encrypted": note.encrypted,
                        "read_only": note.is_read_only(),
                        "archived": note.archived,
                        "trashed": note.trashed,
                        "pinned": note.pinned,
                        "modified": note.modified,
                    })
                })
                .collect();
            write_json(notes)
        }
        "read" => {
            let note = store
                .note_mut(id)
                .ok_or("Note not found in this workspace.")?;
            unlock(note)?;
            let range = match lines {
                Some((start, count)) => line_range(&note.body, start, count)?,
                None => 0..note.body.len(),
            };
            write_output(&note.body.as_bytes()[range])
        }
        "update" => {
            let note = store
                .note_mut(id)
                .ok_or("Note not found in this workspace.")?;
            update_note(note, replacement.expect("update reads stdin"), force, lines)?;
            store.try_save_to(&path)
        }
        _ => unreachable!("only note commands are dispatched here"),
    }
}

fn resolve_workspace(id: Option<&str>) -> Result<Workspace, String> {
    let workspaces = Workspaces::try_load()?;
    let id = id.unwrap_or(&workspaces.active);
    workspaces
        .entries
        .into_iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| format!("Workspace {id} not found. See boar workspaces."))
}

fn lock_library() -> Result<fs::File, String> {
    let lock = model::open_library_lock()
        .map_err(|error| format!("Could not open library lock: {error}"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(
                    "The library is being saved by another process. Retry the command.".into(),
                );
            }
            Err(TryLockError::Error(error)) => {
                return Err(format!("Could not lock library: {error}"))
            }
        }
    }
}

fn run_assets(args: &[String]) -> Result<(), String> {
    let Some((command, args)) = args.split_first() else {
        return help();
    };
    if matches!(command.as_str(), "help" | "--help" | "-h") {
        return help();
    }
    let mut args = args.iter().map(String::as_str);
    let mut positionals = Vec::new();
    let mut workspace = None;
    let mut dry_run = false;
    while let Some(arg) = args.next() {
        match arg {
            "--help" | "-h" => return help(),
            "--workspace" if workspace.is_none() => {
                workspace = Some(
                    args.next()
                        .filter(|id| model::valid_workspace_id(id))
                        .ok_or("--workspace requires a workspace ID. See boar workspaces.")?,
                );
            }
            "--dry-run" if command == "gc" && !dry_run => dry_run = true,
            _ if !arg.starts_with('-') => positionals.push(arg),
            _ => return Err(format!("Unexpected argument {arg}. See boar help.")),
        }
    }
    let (id, value) = match (command.as_str(), positionals.as_slice()) {
        ("gc", []) => ("", ""),
        ("list", [id]) => (*id, ""),
        ("add" | "remove", [id, value]) => (*id, *value),
        _ => return Err("Invalid assets command or arguments. See boar help.".into()),
    };
    let _lock = if command == "list" || dry_run {
        None
    } else {
        Some(lock_library()?)
    };
    let workspace = resolve_workspace(workspace)?;
    let root = model::workspace_directory(&workspace.id);
    let library = root.join("library.json");
    let mut store = read_library(&library)?;
    if command == "gc" {
        return collect_assets(&mut store, &workspace, &root, dry_run);
    }
    let note = store
        .note_mut(id)
        .ok_or("Note not found in this workspace.")?;
    if command == "list" {
        let files: Vec<_> = note
            .attachments
            .iter()
            .filter(|(path, _)| attachments::owner(path) == Some(id))
            .map(|(path, file)| json!({ "path": path, "orphaned_at": file.orphaned_at }))
            .collect();
        return write_json(files);
    }
    if note.trashed || note.is_read_only() || note.html_filename.is_some() {
        return Err("Choose an editable Markdown note outside the Trash.".into());
    }
    let password = unlock(note)?;
    if command == "remove" {
        if attachments::owner(value) != Some(id) || !note.attachments.contains_key(value) {
            return Err("The attachment is not registered to this note.".into());
        }
        let mut lines = crate::markdown::blocks(&note.body)
            .into_iter()
            .filter_map(|block| match block.kind {
                crate::markdown::BlockKind::Image { src, .. } if src == value => Some(block.line),
                _ => None,
            })
            .peekable();
        if lines.peek().is_none() {
            return Err("No standalone image reference found for this attachment.".into());
        }
        let source = note
            .body
            .split_inclusive('\n')
            .enumerate()
            .filter_map(|(line, text)| {
                if lines.peek() == Some(&line) {
                    lines.next();
                    None
                } else {
                    Some(text)
                }
            })
            .collect();
        save_note_source(note, source, password.as_deref())?;
        return store.try_save_to(&library);
    }

    let source_file = Path::new(value);
    if !source_file.is_file() {
        return Err("Choose an image file.".into());
    }
    let image = image::ImageReader::open(source_file)
        .and_then(|image| image.with_guessed_format())
        .map_err(|error| error.to_string())?;
    let extension = match image.format() {
        Some(image::ImageFormat::Png) => "png",
        Some(image::ImageFormat::Jpeg) => "jpg",
        Some(image::ImageFormat::Gif) => "gif",
        Some(image::ImageFormat::WebP) => "webp",
        Some(image::ImageFormat::Bmp) => "bmp",
        _ => return Err("Choose a PNG, JPEG, GIF, WebP or BMP image.".into()),
    };
    image
        .into_dimensions()
        .map_err(|error| format!("Invalid image: {error}"))?;
    let path = attachments::import(&root, source_file, id, extension)?;
    let newline = if note.body.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let source = if note.body.is_empty() {
        format!("![]({path}){newline}")
    } else {
        format!("{}{newline}{newline}![]({path}){newline}", note.body)
    };
    note.attachments.insert(path.clone(), Default::default());
    if let Err(error) = save_note_source(note, source, password.as_deref())
        .and_then(|()| store.try_save_to(&library))
    {
        return match attachments::remove(&root, &path) {
            Ok(()) => Err(error),
            Err(cleanup) => Err(format!("{error}. Could not remove {path}: {cleanup}")),
        };
    }
    write_output(format!("{path}\n").as_bytes())
}

fn collect_assets(
    store: &mut Store,
    workspace: &Workspace,
    root: &Path,
    dry_run: bool,
) -> Result<(), String> {
    let now = chrono::Utc::now();
    let mut cleanup: Vec<attachments::Cleanup> = Vec::new();
    let mut changed = false;
    let mut candidates = Vec::new();
    for note in &mut store.notes {
        if note.trashed || note.attachments.is_empty() {
            continue;
        }
        if note.encrypted && unlock(note).is_err() {
            continue;
        }
        let scan = attachments::check(note.clone(), now);
        changed |= note.attachments != scan.checked;
        note.attachments = scan.checked;
        if scan.retired.is_empty() {
            continue;
        }
        for entry in &scan.retired {
            let size = attachments::size(root, &entry.id)
                .map_err(|error| format!("Could not inspect {}: {error}", entry.id))?;
            candidates.push((entry.id.clone(), size));
        }
        cleanup.push((scan.id, scan.revision, scan.retired));
    }

    let mut files = Vec::new();
    if dry_run {
        files = candidates;
    } else {
        let library = root.join("library.json");
        let settings_path = root.join("sync.json");
        let settings: model::SyncSettings = match fs::read(&settings_path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| format!("Could not read sync settings: {error}"))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Default::default(),
            Err(error) => return Err(format!("Could not read sync settings: {error}")),
        };
        if settings.connected && !cleanup.is_empty() {
            model::set_workspace(&workspace.id);
            let mut snapshot = store.disk_copy();
            snapshot.settings.sync = settings;
            crate::sync::sync(
                &mut snapshot,
                workspace,
                false,
                &mut Default::default(),
                &cleanup,
                |_| true,
            )?;
            snapshot.try_save_to(&library)?;
            model::save_workspace_sync_settings(&workspace.id, &snapshot.settings.sync)?;
            files.extend(
                candidates
                    .into_iter()
                    .filter(|(path, _)| snapshot.deleted.iter().any(|entry| entry.id == *path)),
            );
        } else if !settings.connected {
            for (id, _, retired) in cleanup {
                let note = store
                    .note_mut(&id)
                    .expect("cleanup uses the current library");
                for entry in &retired {
                    note.attachments.remove(&entry.id);
                }
                store.deleted.extend(retired);
            }
            if changed || !candidates.is_empty() {
                store.try_save_to(&library)?;
            }
            // Retry file removals that were interrupted after saving the deletion records.
            for entry in &store.deleted {
                if attachments::owner(&entry.id).is_none() {
                    continue;
                }
                let size = attachments::size(root, &entry.id)
                    .map_err(|error| format!("Could not inspect {}: {error}", entry.id))?;
                attachments::remove(root, &entry.id)
                    .map_err(|error| format!("Could not remove {}: {error}", entry.id))?;
                if size > 0 {
                    files.push((entry.id.clone(), size));
                }
            }
        } else if changed {
            store.try_save_to(&library)?;
        }
    }
    write_json(json!({
        "dry_run": dry_run,
        "bytes": files.iter().map(|(_, size)| *size).sum::<u64>(),
        "assets": files.iter().map(|(path, size)| json!({ "path": path, "bytes": size })).collect::<Vec<_>>(),
    }))
}

fn positive_number(option: &str, value: Option<&str>) -> Result<usize, String> {
    value
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|&value| value > 0)
        .ok_or_else(|| format!("{option} requires a positive integer."))
}

fn line_range(source: &str, start_line: usize, count: usize) -> Result<Range<usize>, String> {
    let mut lines = source.split_inclusive('\n');
    let start = lines.by_ref().take(start_line - 1).map(str::len).sum();
    let mut end = start;
    for _ in 0..count {
        end += lines
            .next()
            .ok_or("The line range extends beyond the end of the note.")?
            .len();
    }
    Ok(start..end)
}

fn read_library(path: &Path) -> Result<Store, String> {
    let read_error = |error| format!("Could not read {}: {error}", path.display());
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Store::default()),
        Err(error) => return Err(read_error(error.to_string())),
    };
    let mut store: Store =
        serde_json::from_slice(&bytes).map_err(|error| read_error(error.to_string()))?;
    if store.version != Store::default().version {
        return Err("Unsupported Boar Note library version.".into());
    }
    let mut ids = std::collections::HashSet::new();
    if store.notes.iter().any(|note| !ids.insert(&note.id)) {
        return Err("The library contains duplicate note identifiers.".into());
    }
    for note in store.notes.iter_mut().filter(|note| note.encrypted) {
        note.clear_body();
    }
    Ok(store)
}

fn unlock(note: &mut Note) -> Result<Option<String>, String> {
    if !note.encrypted {
        return Ok(None);
    }
    let password = note_password()?;
    note.unlock(&password)?;
    Ok(Some(password))
}

fn note_password() -> Result<String, String> {
    std::env::var("BOARNOTE_NOTE_PASSWORD")
        .map_err(|_| "Set BOARNOTE_NOTE_PASSWORD to open this encrypted note.".into())
}

fn update_note(
    note: &mut Note,
    mut source: String,
    force: bool,
    lines: Option<(usize, usize)>,
) -> Result<(), String> {
    if note.is_read_only() && !force {
        return Err("This note is read-only. Use --force to replace its source.".into());
    }
    let password = unlock(note)?;
    if let Some((start, count)) = lines {
        let range = line_range(&note.body, start, count)?;
        if range.end < note.body.len() && !source.is_empty() && !source.ends_with('\n') {
            let ending = if note.body[range.clone()].ends_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            source.push_str(ending);
        }
        source = format!(
            "{}{source}{}",
            &note.body[..range.start],
            &note.body[range.end..]
        );
    }
    save_note_source(note, source, password.as_deref())
}

fn save_note_source(note: &mut Note, source: String, password: Option<&str>) -> Result<(), String> {
    let next_revision = note
        .modified
        .checked_add_signed(chrono::Duration::nanoseconds(1))
        .ok_or("The note's modification timestamp is out of range.")?;
    note.clear_body();
    note.body = source;
    note.modified = chrono::Utc::now().max(next_revision);
    note.attachments = crate::attachments::scan(note, note.modified);
    if let Some(password) = password {
        let modified = note.modified;
        note.seal(password)?;
        note.modified = modified;
    }
    Ok(())
}

fn write_json(value: impl serde::Serialize) -> Result<(), String> {
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, &value).map_err(|error| error.to_string())?;
    output.write_all(b"\n").map_err(|error| error.to_string())
}

fn write_output(bytes: &[u8]) -> Result<(), String> {
    io::stdout()
        .lock()
        .write_all(bytes)
        .map_err(|error| error.to_string())
}
