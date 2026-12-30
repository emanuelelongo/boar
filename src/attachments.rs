use std::{collections::BTreeMap, fs, io, path::Path};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::model::{DeletedNote, Note};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub orphaned_at: Option<DateTime<Utc>>,
    pub reset_at: Option<DateTime<Utc>>,
}

pub fn owner(path: &str) -> Option<&str> {
    let (id, name) = path.strip_prefix("assets/")?.split_once('/')?;
    (!id.is_empty()
        && !id.contains("__")
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        && !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
        && name != "."
        && name != "..")
        .then_some(id)
}

pub fn new_path(id: &str, ext: &str) -> Result<String, String> {
    let path = format!("assets/{id}/{}.{}", crate::model::new_id(), ext);
    (owner(&path) == Some(id))
        .then_some(path)
        .ok_or("Invalid attachment path.".into())
}

pub fn resolve(path: &str) -> std::path::PathBuf {
    let workspace_path = crate::model::data_dir().join(path);
    if path.starts_with("assets/") { return workspace_path; }
    let external = crate::model::expand_tilde(path);
    if external.is_file() { external } else { workspace_path }
}

fn checked_path(root: &Path, path: &str) -> io::Result<std::path::PathBuf> {
    let id = owner(path).ok_or_else(|| io::Error::other("Invalid attachment path."))?;
    let assets = root.join("assets");
    let folder = assets.join(id);
    for dir in [&assets, &folder] {
        if !fs::symlink_metadata(dir)?.is_dir() {
            return Err(io::Error::other("Invalid attachment directory."));
        }
    }
    Ok(root.join(path))
}

pub fn import(root: &Path, source: &Path, id: &str, extension: &str) -> Result<String, String> {
    let path = new_path(id, extension)?;
    for folder in [root.join("assets"), root.join("assets").join(id)] {
        match fs::create_dir(&folder) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
        if !fs::symlink_metadata(folder).map_err(|error| error.to_string())?.is_dir() {
            return Err("Invalid attachment directory.".into());
        }
    }
    let target = root.join(&path);
    let mut temporary = tempfile::NamedTempFile::new_in(target.parent().unwrap())
        .map_err(|error| error.to_string())?;
    io::copy(&mut fs::File::open(source).map_err(|error| error.to_string())?, temporary.as_file_mut())
        .map_err(|error| error.to_string())?;
    temporary.as_file().sync_all().map_err(|error| error.to_string())?;
    temporary.persist_noclobber(target).map_err(|error| error.to_string())?;
    Ok(path)
}

pub fn size(root: &Path, path: &str) -> io::Result<u64> {
    match checked_path(root, path).and_then(fs::symlink_metadata) {
        Ok(metadata) if metadata.is_file() => Ok(metadata.len()),
        Ok(_) => Err(io::Error::other("Invalid attachment file.")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

pub fn remove(root: &Path, path: &str) -> io::Result<()> {
    match checked_path(root, path).and_then(fs::remove_file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn reset_restored(note: &mut Note, now: DateTime<Utc>) {
    if note.encrypted && !note.unlocked {
        return;
    }
    for (path, file) in &mut note.attachments {
        if file.orphaned_at.is_some() && note.body.contains(path) {
            file.orphaned_at = None;
            file.reset_at = Some(now);
        }
    }
}

pub fn scan(note: &Note, now: DateTime<Utc>) -> BTreeMap<String, Attachment> {
    let mut files = note.attachments.clone();
    if note.trashed || (note.encrypted && !note.unlocked) {
        return files;
    }
    for (path, file) in &mut files {
        if owner(path) != Some(note.id.as_str()) {
            continue;
        }
        if note.body.contains(path) {
            if file.orphaned_at.take().is_some() {
                file.reset_at = Some(now);
            }
        } else {
            file.orphaned_at.get_or_insert(now);
        }
    }
    files
}

pub fn merge(note: &mut Note, other: &BTreeMap<String, Attachment>) {
    for (path, file) in other {
        if owner(path) != Some(note.id.as_str()) {
            continue;
        }
        let current = note.attachments.entry(path.clone()).or_default();
        current.reset_at = current.reset_at.max(file.reset_at);
        current.orphaned_at = [current.orphaned_at, file.orphaned_at]
            .into_iter()
            .flatten()
            .filter(|date| current.reset_at.is_none_or(|reset| *date >= reset))
            .min();
    }
    reset_restored(note, Utc::now());
}

pub fn expire(note: &mut Note, now: DateTime<Utc>) -> Vec<DeletedNote> {
    if note.trashed || (note.encrypted && !note.unlocked) {
        return Vec::new();
    }
    let mut retired = Vec::new();
    note.attachments.retain(|path, file| {
        if owner(path) == Some(note.id.as_str())
            && !note.body.contains(path)
            && file
                .orphaned_at
                .is_some_and(|date| now - date >= chrono::Duration::hours(24))
        {
            retired.push(DeletedNote {
                id: path.clone(),
                modified: now,
            });
            false
        } else {
            true
        }
    });
    retired
}

pub type Cleanup = (String, DateTime<Utc>, Vec<DeletedNote>);

pub struct Scan {
    pub id: String,
    pub revision: DateTime<Utc>,
    pub prior: BTreeMap<String, Attachment>,
    pub checked: BTreeMap<String, Attachment>,
    pub retired: Vec<DeletedNote>,
}

pub fn check(mut note: Note, now: DateTime<Utc>) -> Scan {
    let checked = scan(&note, now);
    let prior = std::mem::replace(&mut note.attachments, checked.clone());
    let retired = expire(&mut note, now);
    Scan {
        id: note.id,
        revision: note.modified,
        prior,
        checked,
        retired,
    }
}

pub fn copy_owned(source: &Note, destination: &mut Note, root: &Path) -> Result<(), String> {
    destination.attachments.clear();
    let mut copied = Vec::new();
    let result = (|| {
        for path in source.attachments.keys() {
            if owner(path) != Some(source.id.as_str()) || !source.body.contains(path) {
                continue;
            }
            let ext = if path.ends_with(".excalidraw.png") {
                "excalidraw.png"
            } else {
                Path::new(path).extension().and_then(|ext| ext.to_str()).unwrap_or("bin")
            };
            let new = new_path(&destination.id, ext)?;
            let target = root.join(&new);
            fs::create_dir_all(target.parent().unwrap()).map_err(|error| error.to_string())?;
            let source = checked_path(root, path).map_err(|error| error.to_string())?;
            if !fs::symlink_metadata(&source)
                .map_err(|error| error.to_string())?
                .is_file()
            {
                return Err("Invalid attachment file.".into());
            }
            fs::copy(source, target).map_err(|error| error.to_string())?;
            copied.push(new.clone());
            destination.body = destination.body.replace(path, &new);
            destination.attachments.insert(new, Attachment::default());
        }
        Ok(())
    })();
    if result.is_err() {
        for path in copied {
            let _ = remove(root, &path);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn restored_reference_restarts_the_full_grace_period() {
        let start = DateTime::UNIX_EPOCH;
        let path = "assets/owner/photo.png";
        let mut note = Note::from_seed("owner", "", 0, 0);
        note.attachments.insert(path.into(), Attachment::default());
        note.attachments = scan(&note, start);
        let old_snapshot = note.attachments.clone();
        assert!(expire(&mut note, start + Duration::hours(23)).is_empty());

        note.body = format!("![Photo]({path})");
        reset_restored(&mut note, start + Duration::hours(23));
        note.body.clear();
        merge(&mut note, &old_snapshot);
        assert!(note.attachments[path].orphaned_at.is_none());
        note.attachments = scan(&note, start + Duration::hours(23));
        assert!(expire(&mut note, start + Duration::hours(24)).is_empty());
        assert_eq!(expire(&mut note, start + Duration::hours(47))[0].id, path);
    }

    #[test]
    fn duplicate_copies_only_attachments_owned_by_the_source() {
        let root = tempfile::tempdir().unwrap();
        let owned = "assets/owner/photo.png";
        let cross_link = "assets/other/photo.png";
        let mut source = Note::from_seed("owner", &format!("![]({owned}) ![]({cross_link})"), 0, 0);
        source
            .attachments
            .insert(owned.into(), Attachment::default());
        fs::create_dir_all(root.path().join("assets/owner")).unwrap();
        fs::write(root.path().join(owned), b"photo").unwrap();

        let mut copy = source.clone();
        copy.id = "copy".into();
        copy_owned(&source, &mut copy, root.path()).unwrap();
        let copied = copy.attachments.keys().next().unwrap();
        assert_eq!(owner(copied), Some("copy"));
        assert!(copy.body.contains(copied));
        assert!(copy.body.contains(cross_link));
        remove(root.path(), owned).unwrap();
        assert_eq!(fs::read(root.path().join(copied)).unwrap(), b"photo");
    }

    #[test]
    fn duplicate_preserves_the_editable_drawing_suffix() {
        let root = tempfile::tempdir().unwrap();
        let path = "assets/owner/sketch.excalidraw.png";
        fs::create_dir_all(root.path().join("assets/owner")).unwrap();
        fs::write(root.path().join(path), b"scene").unwrap();
        let mut source = Note::from_seed("owner", &format!("# Drawing\n\n![Drawing canvas]({path})"), 0, 0);
        source.attachments.insert(path.into(), Attachment::default());
        let mut copy = source.clone();
        copy.id = "copy".into();
        copy_owned(&source, &mut copy, root.path()).unwrap();
        let copied = copy.attachments.keys().next().unwrap();
        assert!(copied.ends_with(".excalidraw.png"));
        assert!(copy.body.contains(copied));
    }
}
