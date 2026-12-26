// SPDX-License-Identifier: LGPL-3.0-only

//! Embeds the console interface built in `console/dist`, when there is one.

use std::{env, ffi::OsStr, fmt::Write, fs, path::Path};

const CONSOLE: &str = "../console";
const DIST: &str = "../console/dist";

fn main() {
    let built = Path::new(DIST).join("index.html").is_file();
    assert!(
        built || env::var("PXE_TOOLS_REQUIRE_CONSOLE").as_deref() != Ok("1"),
        "console/dist is missing: run `npm ci && npm run build` in console/"
    );
    // Cargo recompiles the server on every build while a watched path is missing, so watch the
    // parent directory until the interface is built.
    println!(
        "cargo::rerun-if-changed={}",
        if built { DIST } else { CONSOLE }
    );
    println!("cargo::rerun-if-env-changed=PXE_TOOLS_REQUIRE_CONSOLE");
    let app = if built { embed() } else { "None".to_owned() };
    let output = env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo");
    fs::write(Path::new(&output).join("console.rs"), app).expect("write the embedded files");
}

fn embed() -> String {
    let mut names: Vec<_> = fs::read_dir(Path::new(DIST).join("assets"))
        .expect("read console/dist/assets")
        .map(|entry| entry.expect("read console/dist/assets").file_name())
        .collect();
    names.sort();
    let mut app = format!(
        "Some(App {{ page: {}, entrance: {}, assets: &[",
        include("index.html"),
        include("entree.html")
    );
    for name in names {
        let name = name.to_str().expect("file name in UTF-8");
        let kind = match Path::new(name).extension().and_then(OsStr::to_str) {
            Some("css") => "text/css; charset=utf-8",
            Some("js") => "text/javascript; charset=utf-8",
            Some("png") => "image/png",
            Some("svg") => "image/svg+xml",
            Some("woff2") => "font/woff2",
            _ => panic!("console/dist/assets/{name}: add the media type of this file to build.rs"),
        };
        let data = include(&format!("assets/{name}"));
        write!(app, "({name:?}, {kind:?}, {data}),").expect("write to String");
    }
    app + "] })"
}

fn include(file: &str) -> String {
    let path = format!("/{DIST}/{file}");
    format!(r#"include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), {path:?}))"#)
}
