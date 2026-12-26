use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const WORKSPACE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PASSWORD: &str = "fixture-password";

fn run(root: &Path, args: &[&str], input: Option<&[u8]>, password: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_boar"));
    command
        .args(args)
        .env("DEN_DATA_DIR", root)
        .env_remove("BOARNOTE_NOTE_PASSWORD");
    if let Some(password) = password {
        command.env("BOARNOTE_NOTE_PASSWORD", password);
    }
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = input {
        child.stdin.take().unwrap().write_all(input).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn cli_selection_requires_a_running_editor_and_prints_plain_json() {
    use std::io::Read;
    use std::net::{Ipv4Addr, TcpListener};
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let offline = run(root, &["selection"], None, None);
    assert!(!offline.status.success());
    assert!(offline.stdout.is_empty());
    assert!(String::from_utf8_lossy(&offline.stderr).contains("Open Boar Note"));

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let token = [5u8; 32];
    fs::write(root.join("selection-endpoint.json"), json!({
        "port": listener.local_addr().unwrap().port(), "token": token,
    }).to_string()).unwrap();
    let expected = json!({
        "workspace": WORKSPACE, "id": "md", "title": "Caffè",
        "start": {"line": 2, "column": 1}, "end": {"line": 2, "column": 2}, "text": "è",
    });
    let reply = json!({ "Selection": &expected });
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut supplied = [0; 32];
        stream.read_exact(&mut supplied).unwrap();
        assert_eq!(supplied, token);
        serde_json::to_writer(stream, &reply).unwrap();
    });
    let selection: Value = serde_json::from_slice(&success(run(root, &["selection"], None, None))).unwrap();
    assert_eq!(selection, expected);
    worker.join().unwrap();
}

#[test]
fn cli_documents_markdown_without_a_workspace() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("missing-workspace");
    let help = success(run(&root, &["help"], None, None));
    assert!(String::from_utf8(help).unwrap().contains("boar markdown"));
    let output = run(&root, &["markdown"], None, None);
    assert!(output.stderr.is_empty());
    assert_eq!(success(output), include_bytes!("../docs/markdown.md"));
    assert!(!root.exists());

    let invalid = run(&root, &["markdown", "--unknown"], None, None);
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
}

#[test]
fn cli_imports_lists_detaches_and_collects_images() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let library = root.join("library.json");
    let old = "2000-01-01T00:00:00Z";
    let trashed = "assets/trashed/old.png";
    let locked = "assets/locked/old.png";
    let restored = "assets/md/restored.png";
    fs::write(&library, json!({
        "version": 1,
        "notes": [
            {"id": "md", "body": "Title\r\n\r\n![](assets/md/restored.png)", "attachments": {restored: {"orphaned_at": old}}},
            {"id": "trashed", "body": "", "trashed": true, "attachments": {trashed: {"orphaned_at": old}}},
            {"id": "locked", "body": "", "encrypted": true, "attachments": {locked: {"orphaned_at": old}}}
        ]
    }).to_string()).unwrap();
    for path in [trashed, locked, restored] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), b"fixture").unwrap();
    }

    let help = String::from_utf8(success(run(root, &["help"], None, None))).unwrap();
    for command in ["add", "list", "remove", "gc"] {
        assert!(help.contains(&format!("boar assets {command}")));
    }
    let image = root.join("photo.png");
    image::RgbImage::new(1, 1).save(&image).unwrap();
    let added = success(run(root, &["assets", "add", "md", image.to_str().unwrap()], None, None));
    let path = std::str::from_utf8(&added).unwrap().trim();
    assert!(path.starts_with("assets/md/"));
    assert_eq!(fs::read(root.join(path)).unwrap(), fs::read(image).unwrap());
    let source = success(run(root, &["read", "md"], None, None));
    assert!(String::from_utf8(source).unwrap().ends_with(&format!("\r\n\r\n![]({path})\r\n")));
    let json_output = |args: &[&str]| -> Value {
        serde_json::from_slice(&success(run(root, args, None, None))).unwrap()
    };
    let list = json_output(&["assets", "list", "md"]);
    assert!(list.as_array().unwrap().iter().any(|entry| entry["path"] == path && entry["orphaned_at"].is_null()));
    assert!(!run(root, &["assets", "remove", "md", trashed], None, None).status.success());
    success(run(root, &["assets", "remove", "md", path], None, None));
    assert!(root.join(path).is_file());
    assert_eq!(json_output(&["assets", "gc"])["assets"], json!([]));

    let mut aged: Value = serde_json::from_slice(&fs::read(&library).unwrap()).unwrap();
    assert!(aged["notes"][0]["attachments"][path]["orphaned_at"].is_string());
    aged["notes"][0]["attachments"][path]["orphaned_at"] = json!(old);
    let stored = aged.to_string();
    fs::write(&library, &stored).unwrap();
    let preview = json_output(&["assets", "gc", "--dry-run"]);
    let size = fs::metadata(root.join(path)).unwrap().len();
    assert_eq!(preview, json!({"dry_run": true, "bytes": size, "assets": [{"path": path, "bytes": size}]}));
    assert_eq!(fs::read_to_string(&library).unwrap(), stored);
    assert!(root.join(path).exists());
    assert!(!run(root, &["assets", "gc", "--apply"], None, None).status.success());

    let sync = root.join("sync.json");
    fs::write(&sync, br#"{"connected":true,"provider":"s3"}"#).unwrap();
    assert_eq!(json_output(&["assets", "gc", "--dry-run"]), preview);
    let offline_gc = run(root, &["assets", "gc"], None, None);
    assert!(!offline_gc.status.success());
    assert!(String::from_utf8_lossy(&offline_gc.stderr).contains("S3 credentials unavailable"));
    assert_eq!(fs::read_to_string(&library).unwrap(), stored);
    assert!(root.join(path).is_file());
    fs::remove_file(sync).unwrap();

    let collected = json_output(&["assets", "gc"]);
    assert_eq!(collected["assets"], preview["assets"]);
    assert!(!root.join(path).exists());
    assert!([trashed, locked, restored].iter().all(|asset| root.join(asset).is_file()));
    let library: Value = serde_json::from_slice(&fs::read(library).unwrap()).unwrap();
    assert_eq!(library["deleted"][0]["id"], path);
    assert!(library["notes"][0]["attachments"].get(path).is_none());
    assert_eq!(json_output(&["assets", "gc"])["assets"], json!([]));
}

#[test]
fn cli_lists_reads_and_updates_workspace_notes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let workspace = root.join("workspaces").join(WORKSPACE);
    fs::create_dir_all(&workspace).unwrap();
    fs::write(
        root.join("workspaces.json"),
        json!({
            "active": WORKSPACE,
            "entries": [{"id": WORKSPACE, "name": "Test"}]
        })
        .to_string(),
    )
    .unwrap();
    let library = workspace.join("library.json");
    fs::write(&library, json!({
        "version": 1,
        "notes": [
            {"id": "md", "body": "# Original\r\n\r\ncaffè\r\nFine", "archived": true, "modified": "2090-01-01T00:00:00Z"},
            {"id": "html", "body": "<h1>Original</h1>", "html_filename": "original", "imported_html": true, "trashed": true},
            {"id": "secret", "body": "", "encrypted": true, "locked_title": "Private",
             "cipher": "AAECAwQFBgcICQoLDA0ODw==.AAECAwQFBgcICQoL.nFFsIY0J6qQMTk+IcaIPz1TSb7w3CN+nf3I="}
        ],
        "tag_icons": {"test": "star"}
    }).to_string()).unwrap();

    let help = success(run(root, &["help"], None, None));
    assert!(String::from_utf8(help).unwrap().contains("boar update"));
    let registry: Value =
        serde_json::from_slice(&success(run(root, &["workspaces"], None, None))).unwrap();
    assert_eq!(registry["active"], WORKSPACE);
    let list: Value = serde_json::from_slice(&success(run(
        root,
        &["list", "--workspace", WORKSPACE],
        None,
        None,
    )))
    .unwrap();
    assert_eq!(list[0]["archived"], true);
    assert_eq!(list[1]["format"], "html");
    assert_eq!(list[1]["trashed"], true);
    assert_eq!(list[2]["encrypted"], true);
    assert_eq!(
        success(run(root, &["read", "html"], None, None)),
        b"<h1>Original</h1>"
    );
    assert_eq!(
        success(run(root, &["read", "secret"], None, Some(PASSWORD))),
        b"# Private\n"
    );
    assert_eq!(
        success(run(
            root,
            &["read", "md", "--start-line", "2", "--line-count", "2"],
            None,
            None
        )),
        "\r\ncaffè\r\n".as_bytes()
    );
    assert_eq!(
        success(run(
            root,
            &["read", "md", "--start-line", "4", "--line-count", "1"],
            None,
            None
        )),
        b"Fine"
    );
    for args in [
        &["read", "md", "--start-line", "2"][..],
        &["read", "md", "--start-line", "0", "--line-count", "1"],
        &["read", "md", "--start-line", "4", "--line-count", "2"],
        &["read", "md", "--start-line", "5", "--line-count", "1"],
    ] {
        let output = run(root, args, None, None);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }

    let lock = File::create(root.join("library.lock")).unwrap();
    lock.lock().unwrap();
    let original = fs::read(&library).unwrap();
    assert!(!run(root, &["update", "md"], Some(b"Blocked"), None)
        .status
        .success());
    drop(lock);
    assert!(!run(
        root,
        &["update", "html", "--start-line", "1", "--line-count", "1"],
        Some(b"Blocked"),
        None
    )
    .status
    .success());
    assert!(
        !run(root, &["update", "secret"], Some(b"Blocked"), Some("wrong"))
            .status
            .success()
    );
    assert!(!run(
        root,
        &["update", "md", "--start-line", "4", "--line-count", "2"],
        Some(b"Blocked"),
        None
    )
    .status
    .success());
    assert_eq!(fs::read(&library).unwrap(), original);

    success(run(
        root,
        &["update", "md", "--start-line", "2", "--line-count", "2"],
        Some("Tè\r\nLatte\r\nAcqua".as_bytes()),
        None,
    ));
    assert_eq!(
        success(run(root, &["read", "md"], None, None)),
        "# Original\r\nTè\r\nLatte\r\nAcqua\r\nFine".as_bytes()
    );
    success(run(
        root,
        &["update", "md", "--start-line", "3", "--line-count", "1"],
        Some(b""),
        None,
    ));
    assert_eq!(
        success(run(root, &["read", "md"], None, None)),
        "# Original\r\nTè\r\nAcqua\r\nFine".as_bytes()
    );

    success(run(root, &["update", "md"], Some(b"# New Markdown"), None));
    success(run(
        root,
        &["update", "html", "--force"],
        Some(b"<h1>New HTML</h1>"),
        None,
    ));
    success(run(
        root,
        &["update", "secret", "--start-line", "1", "--line-count", "1"],
        Some(b"# New private text"),
        Some(PASSWORD),
    ));
    assert_eq!(
        success(run(root, &["read", "md"], None, None)),
        b"# New Markdown"
    );
    assert_eq!(
        success(run(root, &["read", "html"], None, None)),
        b"<h1>New HTML</h1>"
    );
    assert_eq!(
        success(run(root, &["read", "secret"], None, Some(PASSWORD))),
        b"# New private text"
    );

    let saved: Value = serde_json::from_slice(&fs::read(library).unwrap()).unwrap();
    let modified =
        chrono::DateTime::parse_from_rfc3339(saved["notes"][0]["modified"].as_str().unwrap())
            .unwrap();
    assert!(modified > chrono::DateTime::parse_from_rfc3339("2090-01-01T00:00:00Z").unwrap());
    assert_eq!(saved["notes"][1]["html_filename"], "original");
    assert_eq!(saved["notes"][2]["body"], "");
    assert_eq!(saved["tag_icons"]["test"], "star");
}
