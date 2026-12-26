//! Shared Boar Note backup container for desktop and iOS.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

pub const LIBRARY: &str = "library.json";
const MAX_LIBRARY: u64 = 256 * 1024 * 1024;
const MAX_BACKUP: u64 = 16 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn asset_paths(root: &Path) -> Result<Vec<PathBuf>> {
    let assets = root.join("assets");
    match fs::symlink_metadata(&assets) {
        Ok(meta) if !meta.is_dir() => return Err("The assets path is not a directory.".into()),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    }
    let mut files = Vec::new();
    let mut directories = vec![assets];
    while let Some(dir) = directories.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                directories.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path().strip_prefix(root)?.to_owned());
            } else {
                return Err("The assets directory contains a link or unsupported file.".into());
            }
        }
    }
    files.sort();
    Ok(files)
}

fn valid_name(name: &str) -> bool {
    name == LIBRARY
        || (name.starts_with("assets/")
            && name
                .split('/')
                .all(|part| !matches!(part, "" | "." | "..") && !part.contains(['\\', ':', '\0'])))
}

pub fn write_archive(destination: &Path, library: &[u8], root: &Path) -> Result<()> {
    let paths = asset_paths(root)?;
    if paths.len() >= MAX_ENTRIES || library.len() as u64 > MAX_LIBRARY {
        return Err("The library exceeds the backup size limit.".into());
    }
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let mut zip = ZipWriter::new(temp.as_file_mut());
    let json_options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(LIBRARY, json_options)?;
    zip.write_all(library)?;
    let mut remaining = MAX_BACKUP - library.len() as u64;
    for path in paths {
        let name = path
            .iter()
            .map(|part| part.to_str().ok_or("An asset filename is not UTF-8."))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .join("/");
        if !valid_name(&name) {
            return Err(format!("Invalid asset path: {name}").into());
        }
        let source = File::open(root.join(path))?;
        let size = source.metadata()?.len();
        if size > remaining {
            return Err("The library exceeds the backup size limit.".into());
        }
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .large_file(size >= u32::MAX as u64);
        zip.start_file(&name, options)?;
        let copied = io::copy(&mut source.take(size + 1), &mut zip)?;
        if copied != size {
            return Err(format!("The asset changed during backup: {name}").into());
        }
        remaining -= copied;
    }
    zip.finish()?;
    temp.as_file().sync_all()?;
    temp.persist(destination)?;
    Ok(())
}

/// Extract only regular library and asset files into a private, empty directory.
pub fn unpack(archive: &Path, stage: &Path) -> Result<()> {
    let mut zip = ZipArchive::new(File::open(archive)?)?;
    if zip.len() > MAX_ENTRIES {
        return Err("The archive contains too many files.".into());
    }
    let mut remaining = MAX_BACKUP;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name();
        if !entry.is_file() || entry.is_symlink() || !valid_name(name) {
            return Err(format!("Unexpected file in the backup: {name}").into());
        }
        let size = entry.size();
        if size > remaining || (name == LIBRARY && size > MAX_LIBRARY) {
            return Err("The archive exceeds the backup size limit.".into());
        }
        let path = stage.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        if io::copy(&mut (&mut entry).take(size + 1), &mut file)? != size {
            return Err("A file in the backup has an invalid size.".into());
        }
        remaining -= size;
    }
    if !stage.join(LIBRARY).is_file() {
        return Err("The ZIP does not contain a Boar Note library.".into());
    }
    Ok(())
}

/// Check all collisions before publishing any imported asset.
pub fn install_assets(stage: &Path, root: &Path) -> Result<()> {
    let mut pending = Vec::new();
    for path in asset_paths(stage)? {
        for parent in path
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
        {
            match fs::symlink_metadata(root.join(parent)) {
                Ok(meta) if !meta.is_dir() => {
                    return Err(format!("Invalid asset folder: {}", parent.display()).into())
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        let source = stage.join(&path);
        let target = root.join(&path);
        match fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_file() && same_contents(&source, &target)? => {}
            Ok(_) => {
                return Err(format!(
                    "An attachment already exists with different contents: {}",
                    path.display()
                )
                .into())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => pending.push((source, target)),
            Err(error) => return Err(error.into()),
        }
    }
    for (source, target) in pending {
        let parent = target.parent().unwrap();
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        io::copy(&mut File::open(source)?, temp.as_file_mut())?;
        temp.persist_noclobber(target)?;
    }
    Ok(())
}

fn same_contents(first: &Path, second: &Path) -> io::Result<bool> {
    let mut first = File::open(first)?;
    let mut second = File::open(second)?;
    let mut remaining = first.metadata()?.len();
    if remaining != second.metadata()?.len() {
        return Ok(false);
    }
    let mut a = [0; 8192];
    let mut b = [0; 8192];
    while remaining > 0 {
        let count = remaining.min(a.len() as u64) as usize;
        first.read_exact(&mut a[..count])?;
        second.read_exact(&mut b[..count])?;
        if a[..count] != b[..count] {
            return Ok(false);
        }
        remaining -= count as u64;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_round_trip_keeps_nested_assets_and_refuses_collisions() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        let target = temp.path().join("target");
        let stage = temp.path().join("stage");
        let archive = temp.path().join("backup.zip");
        let asset = Path::new("assets/note-1/foto è.png");
        fs::create_dir_all(source.join(asset.parent().unwrap()))?;
        fs::write(source.join(asset), [0, 3, 255])?;

        write_archive(&archive, b"{\"version\":1}", &source)?;
        unpack(&archive, &stage)?;
        assert_eq!(fs::read(stage.join(LIBRARY))?, b"{\"version\":1}");
        install_assets(&stage, &target)?;
        install_assets(&stage, &target)?;
        assert_eq!(fs::read(target.join(asset))?, [0, 3, 255]);

        fs::write(target.join(asset), b"local edit")?;
        assert!(install_assets(&stage, &target).is_err());
        assert_eq!(fs::read(target.join(asset))?, b"local edit");
        Ok(())
    }

    #[test]
    fn backup_rejects_paths_outside_the_asset_directory() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join("invalid.zip");
        let mut zip = ZipWriter::new(File::create(&archive)?);
        zip.start_file("assets/../../escape", SimpleFileOptions::default())?;
        zip.write_all(b"unexpected")?;
        zip.finish()?;
        assert!(unpack(&archive, &temp.path().join("stage")).is_err());
        assert!(!temp.path().join("escape").exists());
        Ok(())
    }
}
