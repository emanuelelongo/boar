use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::dropbox::Dropbox;
use crate::{dropbox, icloud, s3};
use crate::model::{self, DeletedNote, Note, Store, SyncProvider};

pub struct Connection {
    pub account: String,
}

#[derive(Serialize, Deserialize)]
pub struct RemoteFile {
    pub id: String,
    pub name: String,
    pub modified: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Default)]
pub struct SyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub conflicts: usize,
    pub removed: usize,
    pub assets: usize,
}

#[derive(Serialize, Deserialize)]
struct RemoteNote {
    version: u32,
    note: Note,
}

#[derive(Serialize, Deserialize)]
struct RemoteTombstone {
    version: u32,
    id: String,
    modified: DateTime<Utc>,
}

#[derive(Default)]
pub struct SyncCache {
    records: HashMap<String, Vec<u8>>,
    dropbox_session: Option<(Dropbox, Instant)>,
    dropbox_folders: Option<(String, String, String)>,
    published_workspace: bool,
}

impl SyncCache {
    pub fn invalidate_connection(&mut self) {
        self.dropbox_session = None;
        self.dropbox_folders = None;
        self.published_workspace = false;
    }
}

fn parallel_folders<T: Send>(
    folders: [&str; 3],
    operation: impl Fn(&str) -> Result<T, String> + Sync,
) -> Result<[T; 3], String> {
    std::thread::scope(|scope| {
        let [notes, tombstones, assets] = folders;
        let notes = scope.spawn(|| operation(notes));
        let tombstones = scope.spawn(|| operation(tombstones));
        let assets = operation(assets);
        Ok([notes.join().unwrap()?, tombstones.join().unwrap()?, assets?])
    })
}

fn download_missing_records<'a>(
    ids: impl Iterator<Item = &'a str>,
    cache: &mut HashMap<String, Vec<u8>>,
    download: impl Fn(&str) -> Result<Vec<u8>, String> + Sync,
) -> Result<(), String> {
    let missing: Vec<_> = ids.filter(|id| !cache.contains_key(*id)).collect();
    for batch in missing.chunks(4) {
        std::thread::scope(|scope| {
            let download = &download;
            let requests: Vec<_> = batch.iter().map(|&id| {
                (id, scope.spawn(move || download(id)))
            }).collect();
            for (id, request) in requests {
                cache.insert(id.to_owned(), request.join().unwrap()?);
            }
            Ok::<_, String>(())
        })?;
    }
    Ok(())
}

struct RemoteState {
    notes: HashMap<String, Note>,
    note_files: HashMap<String, String>,
    tombstones: HashMap<String, DeletedNote>,
    tomb_files: HashMap<String, String>,
    assets: Vec<RemoteFile>,
}

enum RemoteStorage<'a> {
    Dropbox(Dropbox),
    S3(s3::S3),
    ICloud(icloud::Drive<'a>),
}

impl RemoteStorage<'_> {
    fn ensure_folder(&self, name: &str, parent: &str) -> Result<String, String> {
        match self {
            Self::Dropbox(dropbox) => dropbox.ensure_folder(name, parent),
            Self::S3(_) => Ok(format!("{parent}/{name}")),
            Self::ICloud(_) => Ok(name.into()),
        }
    }

    fn list(&self, folder: &str) -> Result<Vec<RemoteFile>, String> {
        match self {
            Self::Dropbox(dropbox) => dropbox.list(folder),
            Self::S3(storage) => storage.list(folder),
            Self::ICloud(drive) => serde_json::from_slice(&drive.request("list", folder, "", None, &[])?)
                .map_err(|error| error.to_string()),
        }
    }

    fn download(&self, file: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Dropbox(dropbox) => dropbox.download(file),
            Self::S3(storage) => storage.download(file),
            Self::ICloud(drive) => drive.request("download", "", file, None, &[]),
        }
    }

    fn delete(&self, file: &str) -> Result<(), String> {
        match self {
            Self::Dropbox(dropbox) => dropbox.delete(file),
            Self::S3(storage) => storage.delete(file),
            Self::ICloud(drive) => drive.request("delete", "", file, None, &[]).map(|_| ()),
        }
    }

    fn upload(&self, folder: &str, name: &str, _mime: &str, bytes: &[u8], existing: Option<&str>) -> Result<String, String> {
        match self {
            Self::Dropbox(dropbox) => dropbox.upload(folder, name, bytes, existing),
            Self::S3(storage) => storage.upload(folder, name, bytes, existing),
            Self::ICloud(drive) => String::from_utf8(drive.request("upload", folder, name, existing, bytes)?)
                .map_err(|error| error.to_string()),
        }
    }
}

pub fn forget_token(provider: SyncProvider) -> Result<(), String> {
    match provider {
        SyncProvider::Dropbox => dropbox::forget_token(),
        SyncProvider::S3 => s3::forget_keys(),
        SyncProvider::ICloud => Ok(()),
    }
}

pub fn connect(settings: &model::SyncSettings, workspace: &str, keys: s3::Keys, cancelled: &AtomicBool) -> Result<(Connection, Option<String>), String> {
    match settings.provider {
        SyncProvider::Dropbox => {
            let (connection, token, _) = dropbox::authorize(settings.dropbox_folder.as_deref(), cancelled)?;
            Ok((connection, Some(token)))
        }
        SyncProvider::S3 => s3::connect(&settings.s3, keys).map(|connection| (connection, None)),
        SyncProvider::ICloud => {
            let account = icloud::account()?;
            icloud::Drive { account: &account, workspace, owner: "" }.request("create", "", "", None, &[])?;
            Ok((Connection { account }, None))
        }
    }
}

const CATALOG_FOLDER: &str = "workspaces";
const DESCRIPTOR_SUFFIX: &str = ".workspace.json";

#[derive(Clone)]
pub struct CloudCatalog {
    pub entries: Vec<model::Workspace>,
    pub settings: model::SyncSettings,
    dropbox_token: Option<String>,
    s3_keys: s3::Keys,
    icloud_locations: HashMap<String, icloud::Location>,
}

impl CloudCatalog {
    pub fn can_delete(&self, id: &str) -> bool {
        self.settings.provider == SyncProvider::ICloud
            && self.icloud_locations.get(id).is_some_and(|location| location.owner.is_empty())
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let location = self.icloud_locations.get(id).filter(|_| self.can_delete(id))
            .ok_or("Only the iCloud workspace owner can delete it.")?;
        icloud::Drive { account: &self.settings.account, workspace: &location.workspace, owner: "" }
            .request("delete_workspace", "", "", None, &[])?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn for_test(entries: Vec<model::Workspace>) -> Self {
        Self { entries, settings: model::SyncSettings::default(), dropbox_token: None, s3_keys: s3::Keys::default(), icloud_locations: HashMap::new() }
    }

    pub fn link(&self, workspace: &model::Workspace) -> Result<model::SyncSettings, String> {
        let mut settings = self.settings.clone();
        match self.settings.provider {
            SyncProvider::Dropbox => dropbox::save_token(&workspace.id, self.dropbox_token.as_ref().ok_or("Missing Dropbox authorization.")?.as_bytes()),
            SyncProvider::S3 => {
                let mut client = s3::S3::new(&self.settings.s3, self.s3_keys.clone())?;
                if workspace.id != model::DEFAULT_WORKSPACE {
                    client.root = format!("{}/workspaces/{}", client.root, workspace.id);
                }
                client.probe_conditional_writes()?;
                s3::save_keys(&workspace.id, &self.s3_keys)
            }
            SyncProvider::ICloud => {
                let location = self.icloud_locations.get(&workspace.id).ok_or("The iCloud workspace is unavailable.")?;
                let drive = icloud::Drive { account: &settings.account, workspace: &location.workspace, owner: &location.owner };
                drive.request("prepare", "", "", None, &[])?;
                settings.icloud_location = Some(location.clone());
                Ok(())
            }
        }?;
        Ok(settings)
    }
}

fn catalog_folder(root: &str) -> String { format!("{root}/{CATALOG_FOLDER}") }

fn dropbox_root(settings: &model::SyncSettings) -> Result<String, String> {
    let parent = settings.dropbox_folder.as_deref().map(dropbox::shared_folder).transpose()?.unwrap_or("");
    Ok(format!("{parent}/BoarNote"))
}

fn parse_descriptor(name: &str, content: &[u8]) -> Option<model::Workspace> {
    let id = name.strip_suffix(DESCRIPTOR_SUFFIX)?;
    if !model::valid_workspace_id(id) { return None; }
    let workspace: model::Workspace = serde_json::from_slice(content).ok()?;
    (workspace.id == id && !workspace.name.trim().is_empty()).then_some(workspace)
}

pub fn discover_icloud(mut settings: model::SyncSettings, invitation: &str) -> Result<CloudCatalog, String> {
    settings.account = icloud::account()?;
    settings.connected = true;
    let mut entries = Vec::new();
    let mut icloud_locations = HashMap::new();
    for entry in icloud::discover(&settings.account, invitation)? {
        if !model::valid_workspace_id(&entry.id) || !model::valid_workspace_id(&entry.location.workspace)
            || entry.name.trim().is_empty() || icloud_locations.contains_key(&entry.id) { continue; }
        icloud_locations.insert(entry.id.clone(), entry.location);
        entries.push(model::Workspace { id: entry.id, name: entry.name });
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
    Ok(CloudCatalog { entries, settings, dropbox_token: None, s3_keys: s3::Keys::default(), icloud_locations })
}

pub fn discover(mut settings: model::SyncSettings, keys: s3::Keys, cancelled: &AtomicBool) -> Result<CloudCatalog, String> {
    let (drive, files, dropbox_token) = match settings.provider {
        SyncProvider::Dropbox => {
            let (connection, token, drive) = dropbox::authorize(settings.dropbox_folder.as_deref(), cancelled)?;
            settings.account = connection.account;
            let files = drive.list_optional(&catalog_folder(&dropbox_root(&settings)?))?;
            (RemoteStorage::Dropbox(drive), files, Some(token))
        }
        SyncProvider::S3 => {
            let drive = s3::S3::new(&settings.s3, keys.clone())?;
            settings.account = settings.s3.bucket.trim().to_owned();
            let files = drive.list(&catalog_folder(&drive.root))?;
            (RemoteStorage::S3(drive), files, None)
        }
        SyncProvider::ICloud => return discover_icloud(settings, ""),
    };
    let mut entries = Vec::new();
    for file in files.iter().filter(|file| file.name.strip_suffix(DESCRIPTOR_SUFFIX).is_some_and(model::valid_workspace_id)) {
        if cancelled.load(Ordering::Relaxed) {
            return Err("Cloud sign-in was cancelled.".into());
        }
        if let Some(workspace) = parse_descriptor(&file.name, &drive.download(&file.id)?) {
            entries.push(workspace);
        }
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
    settings.connected = true;
    Ok(CloudCatalog { entries, settings, dropbox_token, s3_keys: keys, icloud_locations: HashMap::new() })
}

/// Merge the remote notes and tombstones before publishing local changes.
pub fn sync(store: &mut Store, workspace: &model::Workspace, allow_prompt: bool, cache: &mut SyncCache, cleanup: &[crate::attachments::Cleanup], still_eligible: impl Fn(&crate::attachments::Cleanup) -> bool) -> Result<SyncReport, String> {
    let started = Instant::now();
    let mut phase = started;
    let trace = std::env::var_os("BOARNOTE_SYNC_TIMING").is_some();
    let mut timing = |label| {
        let now = Instant::now();
        if trace {
            eprintln!("Sync {label}: {} ms ({} ms total)", (now - phase).as_millis(), (now - started).as_millis());
        }
        phase = now;
    };
    let settings = store.settings.sync.clone();
    if !settings.connected {
        return Err(format!("Connect {} in Settings → Sync first.", settings.provider.label()));
    }
    let (drive, parent) = match settings.provider {
        SyncProvider::Dropbox => (
            RemoteStorage::Dropbox(Dropbox::new(settings.dropbox_folder.is_some(), allow_prompt, &mut cache.dropbox_session)?),
            settings.dropbox_folder.as_deref().map(dropbox::shared_folder).transpose()?.unwrap_or("").to_owned(),
        ),
        SyncProvider::S3 => {
            let storage = s3::S3::from_saved(&settings.s3, allow_prompt)?;
            let root = storage.root.clone();
            (RemoteStorage::S3(storage), root)
        }
        SyncProvider::ICloud => {
            let location = settings.icloud_location.as_ref();
            let drive = icloud::Drive {
                account: &settings.account,
                workspace: location.map_or(workspace.id.as_str(), |location| location.workspace.as_str()),
                owner: location.map_or("", |location| location.owner.as_str()),
            };
            drive.request("prepare", "", "", None, &[])?;
            (RemoteStorage::ICloud(drive), String::new())
        }
    };
    timing("authentication");
    let catalog_root = if matches!(drive, RemoteStorage::Dropbox(_)) { dropbox_root(&settings)? } else { parent.clone() };
    let (notes_dir, tombstones_dir, assets_dir) = match (&drive, &cache.dropbox_folders) {
        (RemoteStorage::Dropbox(_), Some(folders)) => folders.clone(),
        (RemoteStorage::ICloud(_), _) => ("notes".into(), "tombstones".into(), "assets".into()),
        _ => {
            let mut root = if matches!(drive, RemoteStorage::S3(_)) { parent } else { drive.ensure_folder("BoarNote", &parent)? };
            if workspace.id != model::DEFAULT_WORKSPACE {
                let workspaces = drive.ensure_folder("workspaces", &root)?;
                root = drive.ensure_folder(&workspace.id, &workspaces)?;
            }
            let [notes, tombstones, assets] = parallel_folders(["notes", "tombstones", "assets"], |name| {
                drive.ensure_folder(name, &root)
            })?;
            let folders = (notes, tombstones, assets);
            if matches!(drive, RemoteStorage::Dropbox(_)) { cache.dropbox_folders = Some(folders.clone()); }
            folders
        }
    };
    timing("folders");

    let [note_files, tomb_files, assets] = parallel_folders([&notes_dir, &tombstones_dir, &assets_dir], |folder| {
        drive.list(folder)
    })?;
    let mut remote = RemoteState {
        notes: HashMap::new(),
        note_files: HashMap::new(),
        tombstones: HashMap::new(),
        tomb_files: HashMap::new(),
        assets,
    };
    timing("listing");
    let revisions: HashSet<_> = note_files.iter().chain(&tomb_files).map(|file| file.id.as_str()).collect();
    cache.records.retain(|revision, _| revisions.contains(revision.as_str()));

    let note_files: Vec<_> = note_files.into_iter().filter(|file| file.name != "manifest.json" && file.name.ends_with(".json")).collect();
    let tomb_files: Vec<_> = tomb_files.into_iter().filter(|file| file.name.ends_with(".json")).collect();
    download_missing_records(
        note_files.iter().chain(&tomb_files).map(|file| file.id.as_str()),
        &mut cache.records,
        |id| drive.download(id),
    )?;

    for file in note_files {
        let payload: RemoteNote = serde_json::from_slice(&cache.records[&file.id])
            .map_err(|error| format!("Could not read cloud note {}: {error}", file.name))?;
        let mut note = payload.note;
        note.unlocked = false;
        if note.encrypted {
            if note.cipher.is_none() {
                return Err(format!("Cloud note {} is missing its encrypted content.", file.name));
            }
            note.clear_body();
        }
        remote.note_files.insert(note.id.clone(), file.id);
        remote.notes.insert(note.id.clone(), note);
    }

    for file in tomb_files {
        let payload: RemoteTombstone = serde_json::from_slice(&cache.records[&file.id])
            .map_err(|error| format!("Could not read cloud deletion {}: {error}", file.name))?;
        remote.tomb_files.insert(payload.id.clone(), file.id);
        remote.tombstones.insert(
            payload.id.clone(),
            DeletedNote { id: payload.id, modified: payload.modified },
        );
    }

    timing("record downloads");
    let merge = apply_remote(store, &remote.notes, &remote.tombstones);
    for (id, revision, entries) in cleanup.iter().filter(|request| still_eligible(request)) {
        let Some(note) = store.note_mut(id) else { continue };
        // A newer sync revision may have restored the reference.
        if note.modified != *revision || note.trashed { continue; }
        let mut retired = Vec::new();
        for entry in entries {
            if let Some(asset) = note.attachments.get(&entry.id) {
                if (!note.encrypted && note.body.contains(&entry.id)) ||
                    asset.orphaned_at.is_none_or(|date| Utc::now() - date < chrono::Duration::hours(24)) { continue; }
                note.attachments.remove(&entry.id);
                retired.push(entry.clone());
            }
        }
        store.deleted.extend(retired);
    }
    timing("merge");
    let mut report = SyncReport {
        downloaded: merge.downloaded,
        conflicts: merge.conflicts,
        removed: merge.removed,
        ..Default::default()
    };

    // Leave the previous remote revision intact. The timestamped tombstone
    // suppresses it, and an edit newer than the tombstone can still surface.
    for tomb in &store.deleted {
        if remote.tombstones.get(&tomb.id).is_some_and(|old| old.modified >= tomb.modified) {
            continue;
        }
        let payload = RemoteTombstone { version: 1, id: tomb.id.clone(), modified: tomb.modified };
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|error| error.to_string())?;
        let suffix = if crate::attachments::owner(&tomb.id).is_some() { ".asset.json" } else { ".json" };
        let revision = drive.upload(
            &tombstones_dir,
            &format!("{}{suffix}", safe_id(&tomb.id)),
            "application/json",
            &bytes,
            remote.tomb_files.get(&tomb.id).map(String::as_str),
        )?;
        cache.records.insert(revision, bytes);
    }

    report.assets = sync_assets(&drive, &assets_dir, &remote.assets, &store.deleted)?;

    timing("attachments and deletions");

    // Publish note revisions only after their attachments are available.
    for note in &store.notes {
        if store.deleted.iter().any(|d| d.id == note.id && d.modified >= note.modified) {
            continue;
        }
        let mut payload = RemoteNote { version: 1, note: note.clone() };
        if note.encrypted {
            payload.note.clear_body();
            payload.note.unlocked = false;
        }
        let previous = remote.notes.get(&note.id);
        let upload = previous.is_none_or(|old| {
            note.modified > old.modified
                || note.attachments != old.attachments
                || (note.modified == old.modified && !note.encrypted && note.body != old.body)
        });
        if upload {
            let bytes = serde_json::to_vec_pretty(&payload).map_err(|error| error.to_string())?;
            let revision = drive.upload(
                &notes_dir,
                &format!("{}.json", safe_id(&note.id)),
                "application/json",
                &bytes,
                remote.note_files.get(&note.id).map(String::as_str),
            )?;
            cache.records.insert(revision, bytes);
            report.uploaded += 1;
        }
    }

    if !cache.published_workspace {
        if let RemoteStorage::ICloud(icloud) = &drive {
            if icloud.owner.is_empty() {
                icloud.request("publish", "", &workspace.name, None, &[])?;
            }
        } else {
            let folder = drive.ensure_folder(CATALOG_FOLDER, &catalog_root)?;
            let name = format!("{}{DESCRIPTOR_SUFFIX}", workspace.id);
            if !drive.list(&folder)?.iter().any(|file| file.name.eq_ignore_ascii_case(&name)) {
                let bytes = serde_json::to_vec(workspace).map_err(|error| error.to_string())?;
                drive.upload(&folder, &name, "application/json", &bytes, None)?;
            }
        }
        cache.published_workspace = true;
    }
    timing("note uploads");
    let now = Utc::now();
    store.settings.sync.last_sync = Some(now);
    store.settings.sync.last_message.clear();
    Ok(report)
}

pub fn merge_completed_sync(store: &mut Store, snapshot: Store) {
    let notes = snapshot.notes.into_iter().map(|note| (note.id.clone(), note)).collect();
    let deleted = snapshot.deleted.into_iter().map(|tomb| (tomb.id.clone(), tomb)).collect();
    apply_remote(store, &notes, &deleted);
    store.settings.sync.last_sync = snapshot.settings.sync.last_sync;
    store.settings.sync.last_message = snapshot.settings.sync.last_message;
}

pub fn merge_backup(store: &mut Store, notes: &HashMap<String, Note>, deleted: &HashMap<String, DeletedNote>) {
    apply_remote(store, notes, deleted);
}

struct MergeResult {
    downloaded: usize,
    conflicts: usize,
    removed: usize,
}

fn apply_remote(
    store: &mut Store,
    remote_notes: &HashMap<String, Note>,
    remote_tombstones: &HashMap<String, DeletedNote>,
) -> MergeResult {
    let mut result = MergeResult {
        downloaded: 0,
        conflicts: 0,
        removed: 0,
    };

    // Deletions win only when they are newer than the local edit.
    for (id, tomb) in remote_tombstones {
        let local_time = store.note(id).map(|n| n.modified);
        if local_time.map(|t| tomb.modified > t).unwrap_or(true) {
            if store.notes.iter().any(|n| &n.id == id) {
                store.notes.retain(|n| &n.id != id);
                result.removed += 1;
            }
            if let Some(existing) = store.deleted.iter_mut().find(|d| &d.id == id) {
                if tomb.modified > existing.modified {
                    *existing = tomb.clone();
                }
            } else {
                store.deleted.push(tomb.clone());
            }
        }
    }

    let mut existing_ids: HashSet<_> = store.notes.iter().map(|note| note.id.clone())
        .chain(store.deleted.iter().map(|tomb| tomb.id.clone()))
        .collect();
    for (id, remote) in remote_notes {
        if model::is_retired_sample(remote) {
            continue;
        }
        if store
            .deleted
            .iter()
            .any(|d| &d.id == id && d.modified >= remote.modified)
        {
            continue;
        }
        // A remote note newer than a local deletion resurrects it.
        store
            .deleted
            .retain(|d| !(&d.id == id && d.modified < remote.modified));
        match store.notes.iter_mut().find(|n| &n.id == id) {
            None => {
                store.notes.push(remote.clone());
                result.downloaded += 1;
            }
            Some(local) => {
                crate::attachments::merge(local, &remote.attachments);
                let remote_newer = remote.modified > local.modified;
                let local_newer = local.modified > remote.modified;
                if remote_newer {
                    let prior = std::mem::take(&mut local.attachments);
                    *local = remote.clone();
                    crate::attachments::merge(local, &prior);
                    local.unlocked = false;
                    result.downloaded += 1;
                } else if !local_newer && !local.encrypted && !remote.encrypted && local.body != remote.body {
                    // Both sides changed around the same time: keep this copy and
                    // give the remote version a clearly named duplicate.
                    let mut copy = remote.clone();
                    let identity = format!("{}\n{}\n{}", remote.id, remote.modified, remote.body);
                    copy.id = format!("conflict-{:x}", Sha256::digest(identity.as_bytes()));
                    copy.attachments.clear();
                    if !existing_ids.insert(copy.id.clone()) {
                        continue;
                    }
                    copy.modified = Utc::now();
                    copy.pinned = false;
                    copy.trashed = false;
                    copy.archived = false;
                    copy.body = add_conflict_suffix(&copy.body);
                    store.notes.push(copy);
                    result.conflicts += 1;
                }
            }
        }
    }
    let deleted: HashSet<_> = store.deleted.iter().map(|entry| entry.id.as_str()).collect();
    for note in &mut store.notes {
        note.attachments.retain(|path, _| !deleted.contains(path.as_str()));
    }
    result
}

fn sync_assets(drive: &RemoteStorage<'_>, folder: &str, remote_files: &[RemoteFile], deleted: &[DeletedNote]) -> Result<usize, String> {
    let retired: HashSet<_> = deleted.iter().map(|entry| entry.id.as_str()).collect();
    let is_retired = |rel: &Path| {
        let path = format!("assets/{}", rel.to_string_lossy().replace('\\', "/"));
        crate::attachments::owner(&path).is_some_and(|id| retired.contains(path.as_str()) || retired.contains(id))
    };
    let local_root = model::data_dir().join("assets");
    if !local_root.is_dir() && remote_files.is_empty() {
        return Ok(0);
    }
    fs::create_dir_all(&local_root).map_err(|e| e.to_string())?;

    let mut moved = 0usize;
    let mut remote_by_name: HashMap<String, &RemoteFile> = HashMap::new();
    for file in remote_files {
        remote_by_name.insert(file.name.clone(), file);
    }

    for src in walk(&local_root) {
        let rel = match src.strip_prefix(&local_root) {
            Ok(r) => r,
            Err(_) => continue,
        };
        if is_retired(rel) {
            let path = format!("assets/{}", rel.to_string_lossy().replace('\\', "/"));
            crate::attachments::remove(&model::data_dir(), &path).map_err(|error| error.to_string())?;
            continue;
        }
        let name = asset_name(rel);
        let remote_time = remote_by_name.get(&name).and_then(|f| f.modified);
        let local_time = local_mtime(&src);
        let upload = match (remote_time, local_time) {
            (None, _) => true,
            (Some(remote), Some(local)) => local > remote + chrono::Duration::seconds(1),
            _ => false,
        };
        if upload {
            let bytes = fs::read(&src).map_err(|error| error.to_string())?;
            let mime = mime_for(&src);
            let existing = remote_by_name.get(&name).map(|f| f.id.as_str());
            drive.upload(folder, &name, mime, &bytes, existing)?;
            moved += 1;
        }
    }

    for file in remote_files {
        let rel = match asset_rel(&file.name) {
            Some(r) => r,
            None => continue,
        };
        if is_retired(&rel) {
            drive.delete(&file.id)?;
            moved += 1;
            continue;
        }
        let dst = local_root.join(&rel);
        let local_time = fs::metadata(&dst)
            .and_then(|m| m.modified())
            .ok()
            .map(DateTime::<Utc>::from);
        let download = match (file.modified, local_time) {
            (_, None) => true,
            (Some(remote), Some(local)) => remote > local + chrono::Duration::seconds(1),
            _ => false,
        };
        if download {
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            let bytes = drive.download(&file.id)?;
            fs::write(&dst, bytes).map_err(|error| error.to_string())?;
            if let Some(modified) = file.modified {
                fs::File::options().write(true).open(&dst)
                    .and_then(|file| file.set_modified(modified.into()))
                    .map_err(|error| error.to_string())?;
            }
            moved += 1;
        }
    }
    Ok(moved)
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with('.') { continue; }
                let path = entry.path();
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    stack.push(path);
                } else if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    out.push(path);
                }
            }
        }
    }
    out
}

fn asset_name(rel: &Path) -> String {
    rel.to_string_lossy().replace(['/', '\\'], "__")
}

fn asset_rel(name: &str) -> Option<PathBuf> {
    let rel = name.replace("__", "/");
    let path = PathBuf::from(rel);
    if path
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        Some(path)
    } else {
        None
    }
}

fn local_mtime(path: &Path) -> Option<DateTime<Utc>> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(DateTime::<Utc>::from)
}

fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "svg" => "image/svg+xml",
        "txt" | "md" => "text/plain",
        _ => "application/octet-stream",
    }
}

fn add_conflict_suffix(body: &str) -> String {
    if body.trim().is_empty() {
        return "# Conflict copy\n".to_string();
    }
    let mut lines: Vec<String> = body.lines().map(|s| s.to_string()).collect();
    if let Some(first) = lines.first_mut() {
        if first.trim_start().starts_with('#') {
            first.push_str(" (conflict copy)");
            return lines.join("\n");
        }
    }
    format!("# Conflict copy\n\n{body}")
}

fn safe_id(id: &str) -> String {
    if model::is_safe_file(id) {
        id.to_string()
    } else {
        id.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_dropbox_keeps_the_catalog_inside_the_chosen_folder() {
        let mut settings = model::SyncSettings::default();
        assert_eq!(catalog_folder(&dropbox_root(&settings).unwrap()), "/BoarNote/workspaces");
        settings.dropbox_folder = Some("/Shared/Team notes/".into());
        assert_eq!(catalog_folder(&dropbox_root(&settings).unwrap()), "/Shared/Team notes/BoarNote/workspaces");
        for path in ["", "/", "https://dropbox.com/s/example", "/Shared/../Elsewhere", "/Shared//Team"] {
            settings.dropbox_folder = Some(path.into());
            assert!(dropbox_root(&settings).is_err());
        }
    }

    #[test]
    fn cloud_workspace_deletion_requires_icloud_ownership() {
        let mut catalog = CloudCatalog::for_test(Vec::new());
        catalog.icloud_locations.insert("own".into(), icloud::Location {
            workspace: model::DEFAULT_WORKSPACE.into(), owner: String::new(),
        });
        catalog.icloud_locations.insert("shared".into(), icloud::Location {
            workspace: model::DEFAULT_WORKSPACE.into(), owner: "another-account".into(),
        });
        assert!(!catalog.can_delete("own"));
        catalog.settings.provider = SyncProvider::ICloud;
        assert!(catalog.can_delete("own"));
        assert!(!catalog.can_delete("shared"));
        assert!(!catalog.can_delete("missing"));
        assert!(catalog.delete("shared").is_err());
    }

    #[test]
    fn independent_folder_operations_run_together_and_keep_their_order() {
        let caller = std::thread::current().id();
        let folders = parallel_folders(["notes", "tombstones", "assets"], |folder| {
            Ok((folder.to_owned(), std::thread::current().id()))
        }).unwrap();
        let [(notes, notes_thread), (tombstones, tombstones_thread), (assets, assets_thread)] = folders;
        assert_eq!([notes.as_str(), tombstones.as_str(), assets.as_str()], ["notes", "tombstones", "assets"]);
        assert_ne!(notes_thread, caller);
        assert_ne!(tombstones_thread, caller);
        assert_ne!(notes_thread, tombstones_thread);
        assert_eq!(assets_thread, caller);
    }

    #[test]
    fn record_downloads_skip_cached_revisions_and_keep_successes_before_a_failure() {
        let ids = ["cached", "a", "missing", "b", "c", "next-batch"];
        let mut cache = HashMap::from([("cached".to_owned(), vec![0])]);
        let calls = std::sync::Mutex::new(Vec::new());
        let error = download_missing_records(ids.into_iter(), &mut cache, |id| {
            calls.lock().unwrap().push((id.to_owned(), std::thread::current().id()));
            if id == "missing" { return Err("unavailable".into()); }
            Ok(id.as_bytes().to_vec())
        }).unwrap_err();
        assert_eq!(error, "unavailable");
        assert_eq!(cache["cached"], vec![0]);
        assert_eq!(cache["a"], b"a");
        assert_eq!(cache.len(), 2);
        let calls = calls.into_inner().unwrap();
        assert_eq!(calls.iter().map(|(id, _)| id.as_str()).collect::<HashSet<_>>(),
            HashSet::from(["a", "missing", "b", "c"]));
        assert_eq!(calls.iter().map(|(_, thread)| thread).collect::<HashSet<_>>().len(), 4);

        download_missing_records(ids.into_iter(), &mut cache, |id| {
            assert_ne!(id, "cached");
            assert_ne!(id, "a");
            Ok(id.as_bytes().to_vec())
        }).unwrap();
        assert_eq!(cache.len(), ids.len());
        assert_eq!(cache["next-batch"], b"next-batch");
    }

    fn note(id: &str, body: &str, seconds: i64) -> Note {
        let mut note = Note::new();
        note.id = id.into();
        note.body = body.into();
        note.modified = DateTime::from_timestamp(seconds, 0).unwrap();
        note
    }

    #[test]
    fn discovers_workspace_names_from_s3_catalog() {
        use std::{io::{BufRead, BufReader, Write}, net::TcpListener};
        let id = "0123456789abcdef0123456789abcdef";
        let file_name = format!("{id}{DESCRIPTOR_SUFFIX}");
        let listing = format!(
            "<ListBucketResult><Contents><Key>boarnote/workspaces/{file_name}</Key><LastModified>2026-01-01T00:00:00Z</LastModified><ETag>&quot;revision&quot;</ETag></Contents></ListBucketResult>"
        );
        let descriptor = serde_json::to_string(&model::Workspace { id: id.into(), name: "Travel".into() }).unwrap();
        assert!(parse_descriptor("default.workspace.json", descriptor.as_bytes()).is_none());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let mock = std::thread::spawn(move || {
            for (expected, body, extra) in [
                ("prefix=boarnote%2Fworkspaces%2F".to_owned(), listing, ""),
                (format!("/test-bucket/boarnote/workspaces/{file_name}"), descriptor, "ETag: \"revision\"\r\n"),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
                let mut reader = BufReader::new(&mut socket);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("GET ") && line.contains(&expected), "{line}");
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                }
                write!(socket, "HTTP/1.1 200 OK\r\n{extra}Connection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let result = discover(model::SyncSettings {
            provider: SyncProvider::S3,
            s3: s3::Settings { endpoint: format!("http://{address}"), bucket: "test-bucket".into(), ..Default::default() },
            ..Default::default()
        }, s3::Keys { access: "fixture".into(), secret: "fixture".into() }, &AtomicBool::default()).unwrap();
        mock.join().unwrap();
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].name, "Travel");
        assert_eq!(result.entries[0].id, id);
    }

    #[test]
    fn newer_remote_note_wins() {
        let mut store = Store::default();
        store.notes.push(note("a", "# Local", 0));
        let mut remote = HashMap::new();
        remote.insert("a".to_string(), note("a", "# Remote", 5));
        let result = apply_remote(&mut store, &remote, &HashMap::new());
        assert_eq!(result.downloaded, 1);
        assert_eq!(store.notes[0].body, "# Remote");
    }

    #[test]
    fn tombstone_removes_local_note() {
        let mut store = Store::default();
        store.notes.push(note("a", "# Gone", 0));
        let mut tombs = HashMap::new();
        tombs.insert(
            "a".to_string(),
            DeletedNote {
                id: "a".into(),
                modified: Utc::now() + chrono::Duration::minutes(1),
            },
        );
        let result = apply_remote(&mut store, &HashMap::new(), &tombs);
        assert_eq!(result.removed, 1);
        assert!(store.notes.is_empty());
        assert_eq!(store.deleted.len(), 1);
    }

    #[test]
    fn same_time_edit_makes_conflict_copy() {
        let mut store = Store::default();
        let mut local = note("a", "# Local", 0);
        let stamp = local.modified;
        local.modified = stamp;
        store.notes.push(local);
        let mut remote = HashMap::new();
        let mut remote_note = note("a", "# Remote", 0);
        remote_note.modified = stamp;
        remote.insert("a".to_string(), remote_note);
        let result = apply_remote(&mut store, &remote, &HashMap::new());
        assert_eq!(result.conflicts, 1);
        assert_eq!(store.notes.len(), 2);
    }

    #[test]
    fn new_remote_tombstone_is_kept() {
        let tomb = DeletedNote {
            id: "a".into(),
            modified: Utc::now(),
        };
        let mut store = Store {
            deleted: vec![tomb.clone()],
            ..Store::default()
        };
        apply_remote(&mut store, &HashMap::new(), &HashMap::from([("a".into(), tomb)]));
        assert_eq!(store.deleted.len(), 1);
    }
}
