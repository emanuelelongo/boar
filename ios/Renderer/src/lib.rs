#[path = "../../../src/markdown_graphic.rs"]
mod markdown_graphic;

use markdown_graphic::Graphic;
use std::ffi::c_char;

#[no_mangle]
pub unsafe extern "C" fn boarnote_render_graphic(
    source: *const c_char,
    kind: *const c_char,
    dark: bool,
    size: u32,
    sink: extern "C" fn(*mut std::ffi::c_void, *const u8, usize, u32, u32),
    context: *mut std::ffi::c_void,
) -> bool {
    let Ok(source) = std::ffi::CStr::from_ptr(source).to_str() else {
        return false;
    };
    let Ok(kind) = std::ffi::CStr::from_ptr(kind).to_str() else {
        return false;
    };
    let kind = if kind == "inline" {
        Graphic::InlineMath
    } else if let Some(kind) = Graphic::from_language(kind) {
        kind
    } else {
        return false;
    };
    let color = if dark { [235; 3] } else { [24; 3] };
    let rendered = std::panic::catch_unwind(|| kind.render(source, color, size));
    let Ok(Some(image)) = rendered else {
        return false;
    };
    sink(
        context,
        image.data().as_ptr(),
        image.data().len(),
        image.width(),
        image.height(),
    );
    true
}

#[no_mangle]
pub unsafe extern "C" fn boarnote_derive_note_key(
    password: *const u8,
    password_length: usize,
    salt: *const u8,
    salt_length: usize,
    key: *mut u8,
) -> bool {
    argon2::Argon2::default()
        .hash_password_into(
            std::slice::from_raw_parts(password, password_length),
            std::slice::from_raw_parts(salt, salt_length),
            std::slice::from_raw_parts_mut(key, 32),
        )
        .is_ok()
}

#[path = "../../../src/backup.rs"]
mod backup;

use std::ffi::{CStr, CString};
use std::path::Path;

fn backup_result(action: impl FnOnce() -> backup::Result<()> + std::panic::UnwindSafe) -> *mut c_char {
    let message = match std::panic::catch_unwind(action) {
        Ok(Ok(())) => return std::ptr::null_mut(),
        Ok(Err(error)) => error.to_string(),
        Err(_) => "The backup operation failed.".into(),
    };
    CString::new(message.replace('\0', "�")).unwrap().into_raw()
}

#[no_mangle]
pub unsafe extern "C" fn boarnote_backup_write(
    archive: *const c_char, library: *const c_char, root: *const c_char,
) -> *mut c_char {
    backup_result(|| {
        let json = std::fs::read(CStr::from_ptr(library).to_str()?)?;
        backup::write_archive(
            Path::new(CStr::from_ptr(archive).to_str()?), &json,
            Path::new(CStr::from_ptr(root).to_str()?),
        )
    })
}

#[no_mangle]
pub unsafe extern "C" fn boarnote_backup_unpack(archive: *const c_char, stage: *const c_char) -> *mut c_char {
    backup_result(|| backup::unpack(
        Path::new(CStr::from_ptr(archive).to_str()?), Path::new(CStr::from_ptr(stage).to_str()?),
    ))
}

#[no_mangle]
pub unsafe extern "C" fn boarnote_backup_install(stage: *const c_char, root: *const c_char) -> *mut c_char {
    backup_result(|| backup::install_assets(
        Path::new(CStr::from_ptr(stage).to_str()?), Path::new(CStr::from_ptr(root).to_str()?),
    ))
}

#[no_mangle]
pub unsafe extern "C" fn boarnote_backup_free_error(message: *mut c_char) {
    drop(CString::from_raw(message));
}

#[cfg(target_os = "ios")]
#[path = "../../../src/dropbox.rs"]
mod dropbox;
#[cfg(target_os = "ios")]
#[path = "../../../src/s3.rs"]
mod s3;
#[cfg(target_os = "ios")]
#[path = "../../../src/oauth.rs"]
mod oauth;
#[cfg(target_os = "ios")]
mod sync {
    #[derive(serde::Serialize)]
    pub struct RemoteFile {
        pub id: String,
        pub name: String,
        pub modified: Option<chrono::DateTime<chrono::Utc>>,
    }
}

#[cfg(target_os = "ios")]
#[derive(serde::Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
enum CloudCredentials {
    Dropbox { access: String, app_key: Option<String> },
    S3 { settings: s3::Settings, keys: s3::Keys },
}

#[cfg(target_os = "ios")]
#[derive(serde::Deserialize)]
struct CloudRequest {
    credentials: CloudCredentials,
    action: String,
    folder: String,
    name: String,
    existing: Option<String>,
}

#[cfg(target_os = "ios")]
fn cloud_request(req: CloudRequest, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let CloudRequest { credentials, action, folder, name, existing } = req;
    match credentials {
        CloudCredentials::Dropbox { access, app_key } => {
            if action == "refresh" {
                return dropbox::Dropbox::refresh_access(&access, app_key.as_deref()).map(String::into_bytes);
            }
            let drive = dropbox::Dropbox::with_access_token(access);
            match action.as_str() {
                "check_folder" => {
                    let folder = dropbox::shared_folder(&folder)?;
                    drive.check_folder(folder)?;
                    Ok(folder.as_bytes().to_vec())
                }
                "folder" => drive.ensure_folder(&name, &folder).map(String::into_bytes),
                "list" => serde_json::to_vec(&drive.list(&folder)?).map_err(|error| error.to_string()),
                "list_optional" => serde_json::to_vec(&drive.list_optional(&folder)?).map_err(|error| error.to_string()),
                "download" => drive.download(&name),
                "delete" => drive.delete(&name).map(|()| Vec::new()),
                "upload" => drive.upload(&folder, &name, bytes, existing.as_deref()).map(String::into_bytes),
                _ => Err("Invalid Dropbox operation.".into()),
            }
        }
        CloudCredentials::S3 { settings, keys } => {
            let mut drive = s3::S3::new(&settings, keys)?;
            match action.as_str() {
                "check" => {
                    if !name.is_empty() { drive.root = format!("{}/workspaces/{name}", drive.root); }
                    drive.list(&drive.root)?;
                    drive.probe_conditional_writes()?;
                    Ok(Vec::new())
                }
                "folder" if folder.is_empty() => Ok(drive.root.into_bytes()),
                "folder" => Ok(format!("{folder}/{name}").into_bytes()),
                "list" => serde_json::to_vec(&drive.list(&folder)?).map_err(|error| error.to_string()),
                "download" => drive.download(&name),
                "delete" => drive.delete(&name).map(|()| Vec::new()),
                "upload" => drive.upload(&folder, &name, bytes, existing.as_deref()).map(String::into_bytes),
                _ => Err("Invalid S3 operation.".into()),
            }
        }
    }
}

#[cfg(target_os = "ios")]
#[no_mangle]
pub unsafe extern "C" fn boarnote_cloud_request(
    request: *const c_char, bytes: *const u8, length: usize,
    sink: extern "C" fn(*mut std::ffi::c_void, *const u8, usize),
    context: *mut std::ffi::c_void,
) -> *mut c_char {
    backup_result(|| {
        let req = serde_json::from_slice(CStr::from_ptr(request).to_bytes())?;
        let bytes = if length == 0 { &[] } else { std::slice::from_raw_parts(bytes, length) };
        let response = cloud_request(req, bytes)?;
        sink(context, response.as_ptr(), response.len());
        Ok(())
    })
}
