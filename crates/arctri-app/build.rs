//! Embeds the file-type icons the file panel draws. They live with the React app until it is removed.
use std::{env, fs, path::PathBuf};

fn main() {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../src/renderer/public/file-icons");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("the file icons")
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "svg"))
        .collect();
    files.sort();
    let mut table = String::from("static FILE_ICONS: &[(&str, &[u8])] = &[\n");
    for path in files {
        let name = path.file_name().unwrap().to_str().expect("an ASCII name");
        table.push_str(&format!("    ({name:?}, include_bytes!({path:?})),\n"));
    }
    table.push_str("];\n");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("file_icons.rs");
    fs::write(out, table).expect("the icon table");
}
