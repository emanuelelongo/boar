use std::{env, fs, io, path::Path, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=apple/CloudWorkspace.h");
    println!("cargo:rerun-if-changed=apple/CloudWorkspace.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("apple/CloudWorkspace.m")
            .flag("-fobjc-arc")
            .compile("boar_cloudkit");
        for framework in ["AppKit", "CloudKit", "Foundation", "Security"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
    if env::var_os("CARGO_FEATURE_EXCALIDRAW").is_some() {
        build_drawing().expect(
            "Could not build the Excalidraw editor. Install Node.js 22.12 or later and npm.",
        );
    }
}

fn build_drawing() -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo provides OUT_DIR"));
    let project = out.join("drawing");
    fs::create_dir_all(&project)?;
    for file in [
        "package.json",
        "package-lock.json",
        "index.html",
        "src.jsx",
        "vite.config.js",
    ] {
        println!("cargo:rerun-if-changed=drawing/{file}");
        fs::copy(Path::new("drawing").join(file), project.join(file))?;
    }

    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    for args in [
        &["ci", "--include=dev", "--no-audit", "--no-fund"][..],
        &["run", "build"][..],
    ] {
        let status = Command::new(npm)
            .args(args)
            .current_dir(&project)
            .status()?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "npm {} exited with {status}",
                args.join(" ")
            )));
        }
    }

    let mut files = Vec::new();
    drawing_assets(&project.join("dist"), "", &mut files)?;
    files.sort_unstable();
    let mut source =
        String::from("fn drawing_asset(path: &str) -> Option<&'static [u8]> {\n    match path {\n");
    for file in files {
        source.push_str(&format!(
            "        {file:?} => Some(include_bytes!({:?})),\n",
            format!("drawing/dist/{file}")
        ));
    }
    source.push_str("        _ => None,\n    }\n}\n");
    fs::write(out.join("drawing_assets.rs"), source)
}

fn drawing_assets(dir: &Path, prefix: &str, paths: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| io::Error::other("Non-UTF-8 drawing asset name"))?;
        let path = format!("{prefix}{name}");
        if entry.file_type()?.is_dir() {
            drawing_assets(&entry.path(), &format!("{path}/"), paths)?;
        } else {
            paths.push(path);
        }
    }
    Ok(())
}
