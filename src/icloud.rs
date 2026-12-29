use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
pub(crate) struct Location {
    pub workspace: String,
    pub owner: String,
}

#[derive(Deserialize)]
pub(crate) struct Entry {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub location: Location,
}

pub(crate) struct Drive<'a> {
    pub account: &'a str,
    pub workspace: &'a str,
    pub owner: &'a str,
}

impl Drive<'_> {
    pub fn request(&self, action: &str, folder: &str, name: &str, existing: Option<&str>, bytes: &[u8]) -> Result<Vec<u8>, String> {
        request(serde_json::json!({
            "account": self.account, "workspace": self.workspace, "owner": self.owner,
            "action": action, "folder": folder, "name": name, "existing": existing.unwrap_or_default(),
        }), bytes)
    }
}

pub(crate) fn account() -> Result<String, String> {
    String::from_utf8(request(serde_json::json!({ "action": "account" }), &[])?).map_err(|error| error.to_string())
}

pub(crate) fn discover(account: &str, invitation: &str) -> Result<Vec<Entry>, String> {
    if !invitation.is_empty() {
        request(serde_json::json!({ "action": "accept", "account": account, "name": invitation }), &[])?;
    }
    let bytes = request(serde_json::json!({ "action": "catalog", "account": account }), &[])?;
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

#[cfg(not(target_os = "macos"))]
fn request(_: serde_json::Value, _: &[u8]) -> Result<Vec<u8>, String> {
    Err("iCloud synchronization is available on Apple devices.".into())
}

#[cfg(target_os = "macos")]
use native::{call, Callback};

#[cfg(target_os = "macos")]
fn request(parameters: serde_json::Value, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec(&parameters).map_err(|error| error.to_string())?;
    unsafe extern "C" {
        fn boar_cloud_request(json: *const u8, json_len: usize, bytes: *const u8, length: usize,
                              context: *mut std::ffi::c_void, callback: Callback);
    }
    call(|context, callback| unsafe {
        boar_cloud_request(json.as_ptr(), json.len(), bytes.as_ptr(), bytes.len(), context, callback);
    })
}

#[cfg(target_os = "macos")]
pub(crate) use native::{install_invite_handler, show_sharing, take_invitation};

#[cfg(target_os = "macos")]
mod native {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::sync::mpsc;

    pub(super) type Callback = extern "C" fn(*mut c_void, *const u8, usize, *const c_char);

    unsafe extern "C" {
        fn boar_cloud_show_sharing(account: *const c_char, workspace: *const c_char, title: *const c_char,
                                   context: *mut c_void, callback: Callback);
        fn boar_cloud_install_invite_handler();
        fn boar_cloud_take_invitation() -> *mut c_char;
        fn free(pointer: *mut c_void);
    }

    pub(super) fn call(start: impl FnOnce(*mut c_void, Callback)) -> Result<Vec<u8>, String> {
        extern "C" fn complete(context: *mut c_void, bytes: *const u8, length: usize, error: *const c_char) {
            type Reply = Result<Vec<u8>, String>;
            let sender = unsafe { Box::from_raw(context.cast::<mpsc::Sender<Reply>>()) };
            let reply = if !error.is_null() {
                Err(unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned())
            } else if length > 0 && !bytes.is_null() {
                Ok(unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec())
            } else {
                Ok(Vec::new())
            };
            let _ = sender.send(reply);
        }

        let (sender, receiver) = mpsc::channel::<Result<Vec<u8>, String>>();
        start(Box::into_raw(Box::new(sender)).cast(), complete);
        receiver.recv().map_err(|_| "The iCloud request ended unexpectedly.".to_owned())?
    }

    pub(crate) fn show_sharing(account: &str, workspace: &str, title: &str) -> Result<(), String> {
        let cstring = |value: &str| CString::new(value).map_err(|_| "Invalid iCloud workspace details.".to_owned());
        let (account, workspace, title) = (cstring(account)?, cstring(workspace)?, cstring(title)?);
        call(|context, callback| unsafe {
            boar_cloud_show_sharing(account.as_ptr(), workspace.as_ptr(), title.as_ptr(), context, callback);
        }).map(|_| ())
    }

    pub(crate) fn install_invite_handler() {
        unsafe { boar_cloud_install_invite_handler() }
    }

    pub(crate) fn take_invitation() -> Option<Result<(), String>> {
        let pointer = unsafe { boar_cloud_take_invitation() };
        if pointer.is_null() { return None; }
        let message = unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned();
        unsafe { free(pointer.cast()) };
        Some(if message.is_empty() { Ok(()) } else { Err(message) })
    }
}
