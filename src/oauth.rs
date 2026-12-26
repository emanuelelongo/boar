use std::fs;
#[cfg(not(target_os = "macos"))]
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use rand::RngCore;
use sha2::{Digest, Sha256};

pub fn pkce() -> (String, String) {
    let mut random = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut random);
    let codec = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let verifier = codec.encode(random);
    let challenge = codec.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

#[cfg(target_os = "macos")]
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

#[cfg(target_os = "macos")]
type SecretCache = BTreeMap<PathBuf, Vec<u8>>;

#[cfg(target_os = "macos")]
static SECRETS: Mutex<SecretCache> = Mutex::new(BTreeMap::new());

#[cfg(target_os = "macos")]
fn cached_secret(
    cache: &mut SecretCache,
    path: &Path,
    load: impl FnOnce() -> std::io::Result<Vec<u8>>,
) -> std::io::Result<Vec<u8>> {
    if let Some(secret) = cache.get(path) {
        return Ok(secret.clone());
    }
    // Keychain can be locked at launch and become available later in the session.
    let secret = load()?;
    cache.insert(path.to_owned(), secret.clone());
    Ok(secret)
}

#[cfg(target_os = "macos")]
fn keychain_access<T>(
    allow_prompt: bool,
    operation: impl FnOnce() -> security_framework::base::Result<T>,
) -> std::io::Result<T> {
    use security_framework::os::macos::keychain::SecKeychain;
    // The credential cache mutex serializes all Keychain operations in this process.
    let _silent = if !allow_prompt && SecKeychain::user_interaction_allowed().map_err(std::io::Error::other)? {
        Some(SecKeychain::disable_user_interaction().map_err(std::io::Error::other)?)
    } else {
        None
    };
    operation().map_err(std::io::Error::other)
}

#[cfg(target_os = "macos")]
fn keychain_account(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}

pub fn load_secret(path: &Path, allow_prompt: bool) -> std::io::Result<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        let mut cache = SECRETS.lock().unwrap();
        cached_secret(&mut cache, path, || keychain_access(allow_prompt, || {
            security_framework::passwords::get_generic_password("BoarNote Cloud", &keychain_account(path))
        }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = allow_prompt;
        fs::read(path)
    }
}

pub fn save_secret(path: &Path, contents: &[u8], allow_prompt: bool) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let mut cache = SECRETS.lock().unwrap();
        keychain_access(allow_prompt, || security_framework::passwords::set_generic_password(
            "BoarNote Cloud", &keychain_account(path), contents,
        ))?;
        let _ = fs::remove_file(path);
        cache.insert(path.to_owned(), contents.to_vec());
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = allow_prompt;
        save_private(path, contents)
    }
}

pub fn forget_secret(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut cache = SECRETS.lock().unwrap();
    #[cfg(target_os = "macos")]
    if let Err(error) = security_framework::passwords::delete_generic_password(
        "BoarNote Cloud",
        &keychain_account(path),
    ) {
        const NOT_FOUND: i32 = -25300;
        if error.code() != NOT_FOUND {
            return Err(format!("Could not remove the Keychain credential: {error}"));
        }
    }
    #[cfg(target_os = "macos")]
    cache.remove(path);
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not remove the saved sign-in: {error}")),
    }
}

#[cfg(not(target_os = "macos"))]
fn save_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().expect("token file has a parent");
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".oauth-{}.tmp", random_state()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = file.write_all(contents);
    drop(file);
    let result = result.and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    callback_path: &str,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err("Cloud sign-in was cancelled.".into());
        }
        if Instant::now() >= deadline {
            return Err("Cloud sign-in timed out. Press Connect and try again.".to_string());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                let read_deadline = Instant::now() + Duration::from_secs(5);
                let mut buf = [0u8; 8192];
                let n = loop {
                    if cancelled.load(Ordering::Relaxed) {
                        return Err("Cloud sign-in was cancelled.".into());
                    }
                    match stream.read(&mut buf) {
                        Ok(n) => break n,
                        Err(error)
                            if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
                                && Instant::now() < read_deadline => {}
                        Err(_) => break 0,
                    }
                };
                let request = String::from_utf8_lossy(&buf[..n]);
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("");
                let (route, query) = path.split_once('?').unwrap_or((path, ""));
                if route != callback_path {
                    let _ = respond(&mut stream, 400, "Invalid callback path.");
                    continue;
                }
                let params = parse_query(query);
                let got_state = params
                    .iter()
                    .find(|(k, _)| k == "state")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("");
                if got_state != state {
                    let _ = respond(&mut stream, 400, "Boar Note could not verify this sign-in.");
                    continue;
                }
                if let Some(err) = params
                    .iter()
                    .find(|(k, _)| k == "error")
                    .map(|(_, v)| v.as_str())
                {
                    let _ = respond(
                        &mut stream,
                        400,
                        "Cloud sign-in was cancelled. You can close this tab and try again in Boar Note.",
                    );
                    return Err(format!("Cloud sign-in was cancelled ({err})."));
                }
                if let Some((_, code)) = params.iter().find(|(k, _)| k == "code") {
                    let _ = respond(
                        &mut stream,
                        200,
                        "Boar Note received the authorization. You can close this tab and return to Boar Note.",
                    );
                    return Ok(code.clone());
                }
                let _ = respond(&mut stream, 400, "Boar Note did not receive a sign-in code.");
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(err) => return Err(format!("The sign-in callback stopped: {err}")),
        }
    }
}

fn respond(stream: &mut std::net::TcpStream, status: u16, message: &str) -> std::io::Result<()> {
    let page = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Boar Note</title></head>\
         <body style=\"font-family:-apple-system,Segoe UI,sans-serif;background:#f7f3ea;color:#2c2a27;display:flex;align-items:center;justify-content:center;height:100vh;margin:0\">\
         <div style=\"max-width:460px;text-align:center;padding:32px\"><h1 style=\"font-size:20px;font-weight:600\">Boar Note</h1>\
         <p style=\"font-size:15px;line-height:1.5\">{message}</p></div></body></html>"
    );
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        _ => "Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.as_bytes().len()
    )
}

fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(k), decode(v))
        })
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Ok(v) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn pct(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn random_state() -> String {
    let mut bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub fn open_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let child = Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let child = Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let child = Command::new("xdg-open").arg(url).spawn();
    child
        .map(|_| ())
        .map_err(|error| format!("Could not open the browser: {error}"))
}

#[cfg(test)]
#[test]
fn cancelling_sign_in_releases_the_callback_port() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let cancelled = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let cancelled = &cancelled;
        let (done, result) = std::sync::mpsc::channel();
        scope.spawn(move || {
            let outcome = wait_for_code(&listener, "state", "/callback", Duration::from_secs(3), cancelled);
            drop(listener);
            done.send(outcome).unwrap();
        });

        // A browser can open the socket without ever sending its request.
        let _browser = std::net::TcpStream::connect(address).unwrap();
        cancelled.store(true, Ordering::Relaxed);
        assert_eq!(
            result.recv_timeout(Duration::from_secs(1)).unwrap().unwrap_err(),
            "Cloud sign-in was cancelled."
        );
    });
    TcpListener::bind(address).unwrap();
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::io::ErrorKind;

    #[test]
    fn background_keychain_operations_disable_dialogs_only_during_the_operation() {
        use security_framework::os::macos::keychain::SecKeychain;
        let _cache = SECRETS.lock().unwrap();
        let initial = SecKeychain::user_interaction_allowed().unwrap();
        keychain_access(false, || {
            assert!(!SecKeychain::user_interaction_allowed()?);
            Ok(())
        }).unwrap();
        assert_eq!(SecKeychain::user_interaction_allowed().unwrap(), initial);
        keychain_access(true, || {
            assert_eq!(SecKeychain::user_interaction_allowed()?, initial);
            Ok(())
        }).unwrap();
    }

    #[test]
    fn scheduled_sync_reuses_credentials_and_retries_after_keychain_unlock() {
        let mut cache = SecretCache::new();
        let allowed = Path::new("allowed");
        let denied = Path::new("denied");
        assert_eq!(cached_secret(&mut cache, allowed, || Ok(vec![1])).unwrap(), [1]);
        assert_eq!(cached_secret(&mut cache, allowed, || panic!("duplicate read")).unwrap(), [1]);
        let result = cached_secret(&mut cache, denied, || Err(ErrorKind::PermissionDenied.into()));
        assert_eq!(result.unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(cached_secret(&mut cache, denied, || Ok(vec![2])).unwrap(), [2]);
        assert_eq!(cached_secret(&mut cache, denied, || panic!("duplicate read")).unwrap(), [2]);
    }
}
