use std::collections::BTreeMap;
#[cfg(not(target_os = "ios"))]
use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ureq::http::Request;
use url::{Host, Url};

use crate::sync::RemoteFile;
#[cfg(not(target_os = "ios"))]
use crate::sync::Connection;
use crate::oauth;
#[cfg(not(target_os = "ios"))]
use crate::model;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub path_style: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            region: "us-east-1".to_owned(),
            bucket: String::new(),
            prefix: "boarnote".to_owned(),
            path_style: true,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Keys {
    pub access: String,
    pub secret: String,
}

#[cfg(not(target_os = "ios"))]
fn key_path() -> PathBuf {
    model::data_dir().join("s3_keys.json")
}

#[cfg(not(target_os = "ios"))]
pub fn forget_keys() -> Result<(), String> {
    oauth::forget_secret(&key_path())
}

#[cfg(not(target_os = "ios"))]
pub fn connect(settings: &Settings, keys: Keys) -> Result<Connection, String> {
    let mut store = S3::new(settings, keys)?;
    let id = model::workspace_id();
    if id != model::DEFAULT_WORKSPACE { store.root = format!("{}/workspaces/{id}", store.root); }
    store.list(&store.root)?;
    store.probe_conditional_writes()?;
    save_keys(&id, &store.keys)?;
    Ok(Connection {
        account: settings.bucket.trim().to_owned(),
    })
}

#[cfg(not(target_os = "ios"))]
pub fn save_keys(workspace: &str, keys: &Keys) -> Result<(), String> {
    let data = serde_json::to_vec(keys).map_err(|error| error.to_string())?;
    oauth::save_secret(&model::workspace_directory(workspace).join("s3_keys.json"), &data, true)
        .map_err(|error| format!("Could not store S3 sign-in: {error}"))
}

type Response = ureq::http::Response<ureq::Body>;

pub struct S3 {
    agent: ureq::Agent,
    origin: String,
    host: String,
    path: String,
    region: String,
    keys: Keys,
    pub root: String,
}

impl S3 {
    #[cfg(not(target_os = "ios"))]
    pub fn from_saved(settings: &Settings, allow_prompt: bool) -> Result<Self, String> {
        let bytes = oauth::load_secret(&key_path(), allow_prompt)
            .map_err(|_| "S3 credentials unavailable. Use Sync Now to authorize access or reconnect in Settings → Sync.")?;
        let keys = serde_json::from_slice(&bytes)
            .map_err(|_| "Saved S3 credentials could not be read.")?;
        Self::new(settings, keys)
    }

    pub fn new(settings: &Settings, keys: Keys) -> Result<Self, String> {
        let endpoint = settings.endpoint.trim();
        let endpoint = if endpoint.contains("://") {
            endpoint.to_owned()
        } else {
            format!("https://{endpoint}")
        };
        let url = Url::parse(&endpoint).map_err(|_| "Enter a valid S3 endpoint.")?;
        let local = match url.host() {
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            Some(Host::Domain("localhost")) => true,
            _ => false,
        };
        if !(url.scheme() == "https" || (url.scheme() == "http" && local))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err("Use an HTTPS S3 endpoint without a path, credentials or query. HTTP is allowed for localhost.".to_owned());
        }
        let bucket = settings.bucket.trim();
        if bucket.is_empty()
            || !bucket
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
        {
            return Err("Enter the name of an existing S3 bucket.".to_owned());
        }
        if keys.access.trim().is_empty() || keys.secret.trim().is_empty() {
            return Err("Enter both S3 access keys.".to_owned());
        }
        let mut host = url
            .host_str()
            .ok_or("The S3 endpoint has no host.")?
            .to_owned();
        if let Some(port) = url.port() {
            host.push_str(&format!(":{port}"));
        }
        let path = if settings.path_style {
            format!("/{bucket}")
        } else {
            host = format!("{bucket}.{host}");
            String::new()
        };
        let prefix = settings.prefix.trim().trim_matches('/');
        if prefix.split('/').any(|part| matches!(part, "." | "..")) || prefix.contains('\n') {
            return Err("Enter a valid S3 object prefix.".to_owned());
        }
        static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| {
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(60)))
                .http_status_as_error(false)
                .max_redirects(0)
                .build()
                .into()
        });
        Ok(Self {
            agent: AGENT.clone(),
            origin: format!("{}://{host}", url.scheme()),
            host,
            path,
            region: if settings.region.trim().is_empty() {
                "us-east-1"
            } else {
                settings.region.trim()
            }
            .to_owned(),
            keys,
            root: if prefix.is_empty() {
                "boarnote"
            } else {
                prefix
            }
            .to_owned(),
        })
    }

    fn request(
        &self,
        method: &str,
        key: &str,
        query: &str,
        headers: BTreeMap<&str, &str>,
        body: &[u8],
    ) -> Result<Response, String> {
        let uri = format!("{}/{}", self.path, encode_key(key));
        let suffix = if query.is_empty() {
            String::new()
        } else {
            format!("?{query}")
        };
        let date = Utc::now();
        let amz_date = date.format("%Y%m%dT%H%M%SZ").to_string();
        let day = date.format("%Y%m%d").to_string();
        let payload = format!("{:x}", Sha256::digest(body));
        let mut headers: BTreeMap<_, _> = headers
            .into_iter()
            .map(|(key, value)| (key, value.to_owned()))
            .collect();
        headers.insert("host", self.host.clone());
        headers.insert("x-amz-content-sha256", payload.clone());
        headers.insert("x-amz-date", amz_date.clone());
        let canonical_headers = headers
            .iter()
            .map(|(key, value)| format!("{key}:{value}\n"))
            .collect::<String>();
        let signed_headers = headers.keys().copied().collect::<Vec<_>>().join(";");
        let canonical =
            format!("{method}\n{uri}\n{query}\n{canonical_headers}\n{signed_headers}\n{payload}");
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{:x}",
            Sha256::digest(canonical)
        );
        let mut signing_key = format!("AWS4{}", self.keys.secret.trim()).into_bytes();
        for part in [day.as_str(), self.region.as_str(), "s3", "aws4_request"] {
            signing_key = hmac(&signing_key, part).to_vec();
        }
        let signature = format!("{:x}", hmac(&signing_key, &string_to_sign));
        let authorization = format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}", self.keys.access.trim());
        let mut request = Request::builder()
            .method(method)
            .uri(format!("{}{uri}{suffix}", self.origin))
            .header("Authorization", authorization);
        for (key, value) in headers {
            request = request.header(key, value);
        }
        let request = request
            .body(body)
            .map_err(|error| format!("Invalid S3 request: {error}"))?;
        self.agent
            .run(request)
            .map_err(|error| format!("Could not reach S3: {error}"))
    }

    pub fn list(&self, folder: &str) -> Result<Vec<RemoteFile>, String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Page {
            #[serde(default)]
            contents: Vec<Object>,
            next_continuation_token: Option<String>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Object {
            key: String,
            #[serde(rename = "ETag")]
            etag: String,
            last_modified: DateTime<Utc>,
        }
        let prefix = format!("{folder}/");
        let suffix = format!("delimiter=%2F&list-type=2&prefix={}", oauth::pct(&prefix));
        let mut query = suffix.clone();
        let mut files = Vec::new();
        loop {
            let mut response = self.request("GET", "", &query, BTreeMap::new(), &[])?;
            check(&response)?;
            let text = response
                .body_mut()
                .read_to_string()
                .map_err(|error| error.to_string())?;
            let page: Page = quick_xml::de::from_str(&text)
                .map_err(|error| format!("Invalid S3 listing: {error}"))?;
            for entry in page.contents {
                let Some(name) = entry.key.strip_prefix(&prefix) else {
                    continue;
                };
                if !name.is_empty() && !name.contains('/') && !entry.key.contains('\n') {
                    files.push(RemoteFile {
                        id: format!("{}\n{}", entry.key, entry.etag),
                        name: name.to_owned(),
                        modified: Some(entry.last_modified),
                    });
                }
            }
            let Some(token) = page.next_continuation_token else {
                return Ok(files);
            };
            query = format!("continuation-token={}&{suffix}", oauth::pct(&token));
        }
    }

    pub fn download(&self, reference: &str) -> Result<Vec<u8>, String> {
        let (key, etag) = split_ref(reference)?;
        let mut response =
            self.request("GET", key, "", BTreeMap::from([("if-match", etag)]), &[])?;
        check(&response)?;
        if response
            .headers()
            .get("ETag")
            .and_then(|value| value.to_str().ok())
            != Some(etag)
        {
            return Err("The S3 object revision changed during sync.".to_owned());
        }
        response
            .body_mut()
            .read_to_vec()
            .map_err(|error| format!("Could not read the S3 object: {error}"))
    }

    pub fn delete(&self, reference: &str) -> Result<(), String> {
        let (key, etag) = split_ref(reference)?;
        let response = self.request("DELETE", key, "", BTreeMap::from([("if-match", etag)]), &[])?;
        if response.status().as_u16() == 404 { Ok(()) } else { check(&response) }
    }

    pub fn upload(
        &self,
        folder: &str,
        name: &str,
        data: &[u8],
        existing: Option<&str>,
    ) -> Result<String, String> {
        let key = format!("{folder}/{name}");
        let replacement = existing.map(split_ref).transpose()?.map(|(_, etag)| etag);
        let response = self.put(&key, data, replacement)?;
        check(&response)?;
        let etag = response
            .headers()
            .get("ETag")
            .and_then(|value| value.to_str().ok())
            .ok_or("S3 did not return an ETag for the uploaded object.")?;
        Ok(format!("{key}\n{etag}"))
    }

    fn put(&self, key: &str, data: &[u8], etag: Option<&str>) -> Result<Response, String> {
        let condition = match etag {
            Some(value) => ("if-match", value),
            None => ("if-none-match", "*"),
        };
        self.request("PUT", key, "", BTreeMap::from([condition]), data)
    }

    pub fn probe_conditional_writes(&self) -> Result<(), String> {
        let key = format!("{}/.boarnote-check-{}", self.root, oauth::random_state());
        check(&self.put(&key, b"", None)?)?;
        let result = (|| {
            let repeated = self.put(&key, b"", None)?.status().as_u16();
            let stale = self
                .put(&key, b"", Some("\"stale-etag\""))?
                .status()
                .as_u16();
            if repeated != 412 || stale != 412 {
                return Err("This S3 endpoint does not enforce conditional writes.".to_owned());
            }
            Ok(())
        })();
        let cleanup = self.request("DELETE", &key, "", BTreeMap::new(), &[]);
        result?;
        check(&cleanup?).map_err(|_| {
            "S3 requires permission to delete its temporary connection check object.".to_owned()
        })
    }
}

fn encode_key(key: &str) -> String {
    key.split('/').map(oauth::pct).collect::<Vec<_>>().join("/")
}

fn split_ref(reference: &str) -> Result<(&str, &str), String> {
    reference
        .rsplit_once('\n')
        .ok_or("Invalid S3 object reference.".to_owned())
}

fn hmac(key: &[u8], message: &str) -> hmac::digest::Output<Hmac<Sha256>> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts keys of any size");
    mac.update(message.as_bytes());
    mac.finalize().into_bytes()
}

fn check(response: &Response) -> Result<(), String> {
    match response.status().as_u16() {
        200..=299 => Ok(()),
        401 | 403 => {
            Err("S3 denied the request. Check the credentials and bucket permissions.".to_owned())
        }
        409 | 412 => Err("An S3 object changed during sync. Try again.".to_owned()),
        status => Err(format!("S3 request failed ({status}).")),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn uses_sigv4_and_conditional_writes_against_s3() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for (method, condition, status, extra) in [
                ("GET", "list-type=2", "200 OK", ""),
                ("PUT", "if-none-match: *", "200 OK", ""),
                ("PUT", "if-none-match: *", "412 Precondition Failed", ""),
                (
                    "PUT",
                    "if-match: \"stale-etag\"",
                    "412 Precondition Failed",
                    "",
                ),
                ("DELETE", "", "204 No Content", ""),
                (
                    "PUT",
                    "if-none-match: *",
                    "200 OK",
                    "ETag: \"test-tag\"\r\n",
                ),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&mut socket);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(
                    line.starts_with(&format!("{method} /test-bucket/")),
                    "{line}"
                );
                let mut request = line.to_lowercase();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    request.push_str(&line.to_lowercase());
                }
                assert!(request.contains("authorization: aws4-hmac-sha256 credential=test-id/"));
                assert!(request.contains(condition));
                let body = if method == "GET" {
                    "<ListBucketResult><Contents><Key>boarnote/one.json</Key><LastModified>2026-01-01T00:00:00Z</LastModified><ETag>&quot;old&quot;</ETag></Contents></ListBucketResult>"
                } else {
                    ""
                };
                write!(socket, "HTTP/1.1 {status}\r\n{extra}Connection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let client = S3::new(
            &Settings {
                endpoint: format!("http://{address}"),
                bucket: "test-bucket".to_owned(),
                ..Default::default()
            },
            Keys {
                access: "test-id".to_owned(),
                secret: "test-secret".to_owned(),
            },
        )
        .unwrap();
        let files = client.list(&client.root).unwrap();
        assert_eq!(files[0].id, "boarnote/one.json\n\"old\"");
        client.probe_conditional_writes().unwrap();
        assert_eq!(
            client.upload(&client.root, "two.json", b"", None).unwrap(),
            "boarnote/two.json\n\"test-tag\""
        );
        server.join().unwrap();
    }
}
