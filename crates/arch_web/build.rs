use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR"))?);
    let mut names = Vec::new();
    for folder in ["cmaps", "standard_fonts"] {
        let path = format!("assets/pdfjs/{folder}");
        println!("cargo:rerun-if-changed={path}");
        for item in fs::read_dir(&path)? {
            let item = item?;
            let name = item.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".bcmap") || name.ends_with(".pfb") || name.ends_with(".ttf") {
                names.push(format!("{folder}/{name}"));
            }
        }
    }
    names.sort();
    let mut table = String::from("match path.as_str() {\n");
    for name in names {
        table.push_str(&format!(
            "{name:?} => asset_response(include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/assets/pdfjs/\", {name:?})), \"application/octet-stream\"),\n"
        ));
    }
    table.push_str("_ => StatusCode::NOT_FOUND.into_response(),\n}\n");
    fs::write(out.join("pdf_resources.rs"), table)
}
