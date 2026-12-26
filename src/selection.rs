use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

const ENDPOINT_FILE: &str = "selection-endpoint.json";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    pub fn at(prefix: &str) -> Self {
        Self {
            line: prefix.bytes().filter(|&byte| byte == b'\n').count() + 1,
            column: prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub workspace: String,
    pub id: String,
    pub title: String,
    pub start: Position,
    pub end: Position,
    pub text: String,
}

pub struct Snapshot {
    pub selection: Selection,
    pub password: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub enum Reply {
    Selection(Selection),
    Encrypted(String),
    Error(String),
}

#[derive(Serialize, Deserialize)]
struct Endpoint {
    port: u16,
    token: [u8; 32],
}

type Request = mpsc::Sender<Result<Snapshot, String>>;

pub struct Server {
    requests: mpsc::Receiver<Request>,
    endpoint_file: PathBuf,
    _shutdown: mpsc::Sender<()>,
}

impl Server {
    pub fn start(directory: &Path, ctx: egui::Context) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let endpoint = Endpoint {
            port: listener.local_addr()?.port(),
            token: rand::random(),
        };
        let endpoint_file = directory.join(ENDPOINT_FILE);
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut file, &endpoint).map_err(io::Error::other)?;
        file.persist(&endpoint_file)?;

        let (send_request, requests) = mpsc::channel();
        let (_shutdown, shutdown) = mpsc::channel();
        let server = Self {
            requests,
            endpoint_file,
            _shutdown,
        };
        std::thread::Builder::new()
            .name("boar-selection".into())
            .spawn(move || {
                while matches!(shutdown.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = serve(stream, &endpoint.token, &send_request, &ctx);
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            if !matches!(
                                shutdown.recv_timeout(Duration::from_millis(50)),
                                Err(mpsc::RecvTimeoutError::Timeout)
                            ) {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            })?;
        Ok(server)
    }

    pub fn take(&self) -> Option<Request> {
        self.requests.try_recv().ok()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.endpoint_file);
    }
}

fn serve(
    mut stream: TcpStream,
    token: &[u8; 32],
    requests: &mpsc::Sender<Request>,
    ctx: &egui::Context,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut supplied = [0; 32];
    stream.read_exact(&mut supplied)?;
    if &supplied != token {
        return Ok(());
    }

    let (respond, response) = mpsc::channel();
    requests.send(respond).map_err(io::Error::other)?;
    ctx.request_repaint();
    let reply = match response.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(Snapshot {
            selection,
            password: Some(password),
        })) => {
            let json = serde_json::to_string(&selection).map_err(io::Error::other)?;
            match crate::model::encrypt_body(&password, &json) {
                Ok(cipher) => Reply::Encrypted(cipher),
                Err(error) => Reply::Error(error),
            }
        }
        Ok(Ok(Snapshot {
            selection,
            password: None,
        })) => Reply::Selection(selection),
        Ok(Err(error)) => Reply::Error(error),
        Err(_) => Reply::Error("Boar Note did not return an editor selection.".into()),
    };
    serde_json::to_writer(stream, &reply).map_err(io::Error::other)
}

pub fn read(directory: &Path) -> Result<Reply, String> {
    let offline = "Open Boar Note on this library before using boar selection.";
    let metadata = std::fs::read(directory.join(ENDPOINT_FILE)).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            offline.into()
        } else {
            error.to_string()
        }
    })?;
    let endpoint: Endpoint =
        serde_json::from_slice(&metadata).map_err(|error| error.to_string())?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))
        .map_err(|_| offline.to_owned())?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(TIMEOUT))
        .map_err(|error| error.to_string())?;
    stream
        .write_all(&endpoint.token)
        .map_err(|error| error.to_string())?;
    serde_json::from_reader(stream)
        .map_err(|error| format!("Could not read the open editor selection: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_transport_seals_a_protected_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let server = Server::start(directory.path(), egui::Context::default()).unwrap();
        let endpoint: Endpoint =
            serde_json::from_slice(&std::fs::read(directory.path().join(ENDPOINT_FILE)).unwrap())
                .unwrap();
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
        let mut unauthorized = TcpStream::connect(address).unwrap();
        unauthorized.set_read_timeout(Some(TIMEOUT)).unwrap();
        let mut wrong_token = endpoint.token;
        wrong_token[0] ^= 1;
        unauthorized.write_all(&wrong_token).unwrap();
        assert_eq!(unauthorized.read(&mut [0]).unwrap(), 0);

        let path = directory.path().to_owned();
        let client = std::thread::spawn(move || read(&path).unwrap());
        let request = server.requests.recv_timeout(TIMEOUT).unwrap();
        let selection = Selection {
            workspace: "default".into(),
            id: "note".into(),
            title: "Test".into(),
            start: Position { line: 2, column: 1 },
            end: Position { line: 2, column: 2 },
            text: "è".into(),
        };
        let expected = serde_json::to_string(&selection).unwrap();
        request
            .send(Ok(Snapshot {
                selection,
                password: Some("fixture-password".into()),
            }))
            .map_err(|_| "selection client disconnected")
            .unwrap();
        let Reply::Encrypted(cipher) = client.join().unwrap() else {
            panic!("protected reply")
        };
        assert!(crate::model::decrypt_body("wrong", &cipher).is_err());
        assert_eq!(
            crate::model::decrypt_body("fixture-password", &cipher).unwrap(),
            expected
        );
        drop(server);
        assert!(read(directory.path()).is_err());
    }
}
