use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn collect_remote_script_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    children.sort();
    for path in children {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name == "__pycache__" {
            continue;
        }
        if path.is_dir() {
            collect_remote_script_files(root, &path, out);
        } else if path.is_file() {
            if name.ends_with(".pyc") || name == "remote_config.json" {
                continue;
            }
            println!("cargo:rerun-if-changed={}", path.display());
            let rel = path
                .strip_prefix(root)
                .expect("file is inside root")
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("rust/app sits two levels under repo root");

    let remote_root = repo_root.join("remote_script").join("AbletonCliRemote");
    let skill_file = repo_root
        .join("skills")
        .join("ableton-cli")
        .join("SKILL.md");

    let mut remote_files = Vec::new();
    if remote_root.exists() {
        collect_remote_script_files(&remote_root, &remote_root, &mut remote_files);
    }
    remote_files.sort_by(|a, b| a.0.cmp(&b.0));

    println!("cargo:rerun-if-changed={}", skill_file.display());

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let mut code = String::new();
    code.push_str(&format!(
        "#[cfg(debug_assertions)]\npub const REPO_SKILL_PATH: &str = {:?};\n",
        skill_file.to_string_lossy()
    ));
    code.push_str(&format!(
        "pub const SKILL_MD_BYTES: &[u8] = include_bytes!({:?});\n",
        skill_file.to_string_lossy()
    ));
    code.push_str("pub const REMOTE_SCRIPT_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, abs) in &remote_files {
        code.push_str(&format!(
            "    ({:?}, include_bytes!({:?})),\n",
            rel,
            abs.to_string_lossy()
        ));
    }
    code.push_str("];\n");

    fs::write(out_dir.join("bundled_assets.rs"), code).expect("write bundled_assets.rs");
}
