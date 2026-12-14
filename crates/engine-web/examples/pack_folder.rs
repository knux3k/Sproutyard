//! Writes a pack of a game folder: `cargo run -p engine-web --example pack_folder -- <dir> <out>`.

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(dir), Some(out)) = (args.get(1), args.get(2)) else {
        return Err("usage: pack_folder <dir> <out>".into());
    };
    let bytes = engine_web::pack_folder(std::path::Path::new(dir))?;
    std::fs::write(out, bytes).map_err(|e| e.to_string())
}
