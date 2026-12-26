use std::fmt::Write;
use std::io::Read;
#[cfg(not(target_os = "ios"))]
use std::net::TcpListener;
#[cfg(not(target_os = "ios"))]
use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use ureq::Agent;

use crate::sync::RemoteFile;
#[cfg(not(target_os = "ios"))]
use crate::sync::Connection;
use crate::oauth;
#[cfg(not(target_os = "ios"))]
use crate::model;

const APP_KEY: &str = "59qh3xe6m24i4i0";
const FULL_APP_KEY: &str = "uchhucf73fogjea";
#[cfg(not(target_os = "ios"))]
const CALLBACK_PATH: &str = "/oauth/dropbox/callback";
#[cfg(not(target_os = "ios"))]
const REDIRECT: &str = "http://localhost:53682/oauth/dropbox/callback";
const TOKEN_URL: &str = "https://api.dropboxapi.com/oauth2/token";
const API: &str = "https://api.dropboxapi.com/2";
const CONTENT: &str = "https://content.dropboxapi.com/2";

fn agent() -> Agent {
    static AGENT: std::sync::LazyLock<Agent> = std::sync::LazyLock::new(|| {
        Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(45)))
            .http_status_as_error(false)
            .max_redirects(0)
            .build()
            .into()
    });
    AGENT.clone()
}

fn app_key(full: bool) -> Result<String, String> {
    if full {
        let key = std::env::var("BOARNOTE_DROPBOX_FULL_APP_KEY").unwrap_or_else(|_|
            option_env!("BOARNOTE_DROPBOX_FULL_APP_KEY").unwrap_or(FULL_APP_KEY).to_owned());
        if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err("The Full Dropbox app key is invalid.".into());
        }
        return Ok(key);
    }
    Ok(std::env::var("BOARNOTE_DROPBOX_APP_KEY").unwrap_or_else(|_| APP_KEY.to_owned()))
}

pub fn shared_folder(path: &str) -> Result<&str, String> {
    let path = path.trim().trim_end_matches('/');
    let valid = path.strip_prefix('/').is_some_and(|parts|
        parts.split('/').all(|part| !matches!(part, "" | "." | "..")
            && !part.contains(['\\', '\0', '\n', '\r'])));
    valid.then_some(path).ok_or_else(|| "Enter a Dropbox folder path such as /Shared/Team.".into())
}

#[cfg(not(target_os = "ios"))]
fn token_path() -> PathBuf {
    model::data_dir().join("dropbox_token.json")
}

#[cfg(not(target_os = "ios"))]
pub fn forget_token() -> Result<(), String> {
    oauth::forget_secret(&token_path())
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
}

fn token_request(params: &[(&str, &str)]) -> Result<Token, String> {
    let mut response = agent()
        .post(TOKEN_URL)
        .send_form(params.iter().copied())
        .map_err(|error| format!("Could not reach Dropbox sign-in: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Dropbox sign-in failed ({}). Reconnect in Settings.",
            response.status()
        ));
    }
    response
        .body_mut()
        .read_json()
        .map_err(|error| format!("Invalid Dropbox token response: {error}"))
}

#[cfg(not(target_os = "ios"))]
pub fn save_token(workspace: &str, token: &[u8]) -> Result<(), String> {
    oauth::save_secret(&model::workspace_directory(workspace).join("dropbox_token.json"), token, true)
        .map_err(|error| format!("Could not save Dropbox sign-in: {error}"))
}

#[cfg(not(target_os = "ios"))]
pub fn authorize(folder: Option<&str>, cancelled: &std::sync::atomic::AtomicBool) -> Result<(Connection, String, Dropbox), String> {
    use std::sync::atomic::Ordering;

    let folder = folder.map(shared_folder).transpose()?;
    let key = app_key(folder.is_some())?;
    let listener = TcpListener::bind(("127.0.0.1", 53682))
        .map_err(|error| format!("Could not open the Dropbox callback: {error}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let state = oauth::random_state();
    let (verifier, challenge) = oauth::pkce();
    oauth::open_browser(&format!(
        "https://www.dropbox.com/oauth2/authorize?client_id={}&response_type=code&token_access_type=offline&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
        oauth::pct(&key), oauth::pct(REDIRECT), oauth::pct(&state), oauth::pct(&challenge),
    ))?;
    let code = oauth::wait_for_code(&listener, &state, CALLBACK_PATH, Duration::from_secs(300), cancelled)?;
    drop(listener);
    if cancelled.load(Ordering::Relaxed) {
        return Err("Cloud sign-in was cancelled.".into());
    }
    let token = token_request(&[
        ("grant_type", "authorization_code"),
        ("client_id", &key),
        ("code", &code),
        ("code_verifier", &verifier),
        ("redirect_uri", REDIRECT),
    ])?;
    if cancelled.load(Ordering::Relaxed) {
        return Err("Cloud sign-in was cancelled.".into());
    }
    let refresh_token = token
        .refresh_token
        .ok_or("Dropbox did not grant offline access.")?;
    let dropbox = Dropbox {
        agent: agent(),
        bearer: format!("Bearer {}", token.access_token),
    };
    let account = dropbox.rpc("users/get_current_account", &Value::Null)?;
    if let Some(folder) = folder { dropbox.check_folder(folder)?; }
    let email = account["email"].as_str().unwrap_or("Dropbox").to_owned();
    Ok((Connection { account: email }, refresh_token, dropbox))
}

#[derive(Clone)]
pub struct Dropbox {
    agent: Agent,
    bearer: String,
}

impl Dropbox {
    #[cfg(not(target_os = "ios"))]
    pub fn new(full: bool, allow_prompt: bool, cached: &mut Option<(Self, std::time::Instant)>) -> Result<Self, String> {
        let started = std::time::Instant::now();
        if let Some((client, expires)) = cached.as_ref() {
            if started < *expires { return Ok(client.clone()); }
        }
        let bytes = oauth::load_secret(&token_path(), allow_prompt)
            .map_err(|error| format!("Could not read the Dropbox sign-in: {error}. Use Sync Now to authorize access."))?;
        let refresh_token = String::from_utf8(bytes)
            .map_err(|_| "The saved Dropbox sign-in is invalid. Reconnect in Settings.")?;
        let token = Self::refresh(&refresh_token, &app_key(full)?)?;
        let client = Self::with_access_token(token.access_token);
        *cached = Some((client.clone(), started + Duration::from_secs(token.expires_in.saturating_sub(60))));
        Ok(client)
    }

    pub fn refresh_access(refresh_token: &str, client_id: Option<&str>) -> Result<String, String> {
        let fallback;
        let key = match client_id {
            Some(key) => key,
            None => { fallback = app_key(false)?; &fallback }
        };
        Self::refresh(refresh_token, key).map(|token| token.access_token)
    }

    fn refresh(refresh_token: &str, client_id: &str) -> Result<Token, String> {
        token_request(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
        ])
    }

    pub fn with_access_token(access_token: String) -> Self {
        Self { agent: agent(), bearer: format!("Bearer {access_token}") }
    }

    fn rpc_response(&self, route: &str, body: &Value) -> Result<(u16, Value), String> {
        let mut response = self
            .agent
            .post(&format!("{API}/{route}"))
            .header("Authorization", &self.bearer)
            .send_json(body)
            .map_err(|error| format!("Could not reach Dropbox: {error}"))?;
        let status = response.status().as_u16();
        let data = response.body_mut().read_json().unwrap_or(Value::Null);
        Ok((status, data))
    }

    fn rpc(&self, route: &str, body: &Value) -> Result<Value, String> {
        let (status, data) = self.rpc_response(route, body)?;
        if status == 200 {
            Ok(data)
        } else {
            Err(api_error(status, &data))
        }
    }

    pub fn ensure_folder(&self, name: &str, parent: &str) -> Result<String, String> {
        let path = format!("{parent}/{name}");
        let (status, data) = self.rpc_response(
            "files/create_folder_v2",
            &json!({
                "path": path, "autorename": false
            }),
        )?;
        if status == 200
            || (status == 409
                && data
                    .pointer("/error/path/conflict/.tag")
                    .and_then(Value::as_str)
                    == Some("folder"))
        {
            return Ok(path);
        }
        Err(api_error(status, &data))
    }

    pub fn check_folder(&self, path: &str) -> Result<(), String> {
        let entry = self.rpc("files/get_metadata", &json!({ "path": path }))?;
        if entry[".tag"] == "folder" { Ok(()) } else { Err("Choose an existing Dropbox folder.".into()) }
    }

    pub fn list(&self, folder: &str) -> Result<Vec<RemoteFile>, String> {
        self.list_folder(folder, false)
    }

    pub fn list_optional(&self, folder: &str) -> Result<Vec<RemoteFile>, String> {
        self.list_folder(folder, true)
    }

    fn list_folder(&self, folder: &str, optional: bool) -> Result<Vec<RemoteFile>, String> {
        let (status, mut page) = self.rpc_response("files/list_folder", &json!({"path": folder}))?;
        if optional && status == 409 && page.pointer("/error/path/.tag").and_then(Value::as_str) == Some("not_found") {
            return Ok(Vec::new());
        }
        if status != 200 { return Err(api_error(status, &page)); }
        let mut files = Vec::new();
        loop {
            let entries = page["entries"]
                .as_array()
                .ok_or("Dropbox did not return a file list.")?;
            for entry in entries.iter().filter(|entry| entry[".tag"] == "file") {
                files.push(RemoteFile {
                    id: file_ref(entry)?,
                    name: entry["name"]
                        .as_str()
                        .ok_or("Dropbox did not return a file name.")?
                        .to_owned(),
                    modified: entry["server_modified"]
                        .as_str()
                        .and_then(|date| date.parse::<DateTime<Utc>>().ok()),
                });
            }
            if page["has_more"].as_bool() != Some(true) {
                return Ok(files);
            }
            let cursor = page["cursor"]
                .as_str()
                .ok_or("Dropbox did not return a list cursor.")?;
            page = self.rpc("files/list_folder/continue", &json!({"cursor": cursor}))?;
        }
    }

    pub fn download(&self, id: &str) -> Result<Vec<u8>, String> {
        let (path, revision) = split_ref(id)?;
        let mut response = self
            .agent
            .post(&format!("{CONTENT}/files/download"))
            .header("Authorization", &self.bearer)
            .header("Dropbox-API-Arg", header_json(&json!({"path": path})))
            .send_empty()
            .map_err(|error| format!("Could not download from Dropbox: {error}"))?;
        check_response(&mut response)?;
        let metadata: Value = response
            .headers()
            .get("Dropbox-API-Result")
            .and_then(|value| serde_json::from_slice(value.as_bytes()).ok())
            .ok_or("Dropbox did not return download metadata.")?;
        if metadata["rev"].as_str() != Some(revision) {
            return Err("A Dropbox file changed during sync. Try again.".to_owned());
        }
        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .read_to_end(&mut bytes)
            .map_err(|error| format!("Could not read Dropbox download: {error}"))?;
        Ok(bytes)
    }

    pub fn delete(&self, reference: &str) -> Result<(), String> {
        let (path, revision) = split_ref(reference)?;
        let (status, body) = self.rpc_response("files/delete_v2", &json!({"path": path, "parent_rev": revision}))?;
        let missing = ["/error/path_lookup/.tag", "/error/path_lookup"].iter()
            .any(|pointer| body.pointer(pointer).and_then(Value::as_str) == Some("not_found"));
        if status == 200 || (status == 409 && missing) {
            Ok(())
        } else { Err(api_error(status, &body)) }
    }

    pub fn upload(
        &self,
        folder: &str,
        name: &str,
        data: &[u8],
        existing: Option<&str>,
    ) -> Result<String, String> {
        let path = format!("{folder}/{name}");
        let mode = match existing {
            Some(id) => json!({".tag": "update", "update": split_ref(id)?.1}),
            None => json!("add"),
        };
        let mut response = self
            .agent
            .post(&format!("{CONTENT}/files/upload"))
            .header("Authorization", &self.bearer)
            .header("Content-Type", "application/octet-stream")
            .header(
                "Dropbox-API-Arg",
                header_json(&json!({
                    "path": path, "mode": mode, "autorename": false, "strict_conflict": true,
                })),
            )
            .send(data)
            .map_err(|error| format!("Could not upload to Dropbox: {error}"))?;
        check_response(&mut response)?;
        let metadata = response
            .body_mut()
            .read_json::<Value>()
            .map_err(|error| format!("Invalid Dropbox upload response: {error}"))?;
        file_ref(&metadata)
    }
}

fn file_ref(metadata: &Value) -> Result<String, String> {
    let path = metadata["path_lower"]
        .as_str()
        .ok_or("Dropbox did not return a file path.")?;
    let revision = metadata["rev"]
        .as_str()
        .ok_or("Dropbox did not return a revision.")?;
    Ok(format!("{path}\n{revision}"))
}

fn split_ref(id: &str) -> Result<(&str, &str), String> {
    id.rsplit_once('\n')
        .ok_or_else(|| "Invalid Dropbox file reference.".to_owned())
}

// Dropbox's JSON argument header accepts ASCII only.
fn header_json(value: &Value) -> String {
    let mut ascii = String::new();
    for ch in value.to_string().chars() {
        if ch.is_ascii() {
            ascii.push(ch);
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                let _ = write!(ascii, "\\u{unit:04x}");
            }
        }
    }
    ascii
}

fn check_response(response: &mut ureq::http::Response<ureq::Body>) -> Result<(), String> {
    let status = response.status().as_u16();
    if status == 200 {
        return Ok(());
    }
    let data = response.body_mut().read_json().unwrap_or(Value::Null);
    Err(api_error(status, &data))
}

fn api_error(status: u16, data: &Value) -> String {
    if status == 409 {
        return "A Dropbox file changed during sync, or the destination could not be opened. Try again.".to_owned();
    }
    match data["error_summary"].as_str() {
        Some(summary) => format!("Dropbox request failed ({status}): {summary}"),
        None => format!("Dropbox request failed ({status})."),
    }
}
