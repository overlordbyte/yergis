//! Yig'ish vazifalari: `cargo xtask web` yoki `cargo xtask build`.

use std::{
    env,
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const WASM_TARGET: &str = "wasm32-unknown-unknown";
const WASM_PROFILE: &str = "wasm";

fn main() -> ExitCode {
    let outcome = match env::args().nth(1).as_deref() {
        Some("web") => build_web(),
        Some("build") => build_web().and_then(|()| build_server()),
        _ => Err("foydalanish: cargo xtask <web|build>".into()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xato: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Frontend'ni WebAssembly'ga yig'ib, statik fayllar bilan `dist/` ga joylaydi.
fn build_web() -> Result<()> {
    let root = workspace_root()?;
    cargo(&root, &["build", "-p", "yergis-web", "--target", WASM_TARGET, "--profile", WASM_PROFILE])?;

    let dist = root.join("dist");
    if dist.exists() {
        fs::remove_dir_all(&dist)?;
    }
    copy_dir(&root.join("crates/web/static"), &dist)?;

    let target = env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    wasm_bindgen_cli_support::Bindgen::new()
        .input_path(target.join(WASM_TARGET).join(WASM_PROFILE).join("yergis_web.wasm"))
        .web(true)?
        .typescript(false)
        .remove_name_section(true)
        .remove_producers_section(true)
        .generate(&dist)?;
    println!("frontend tayyor: {}", dist.display());
    Ok(())
}

/// `dist/` ichidagi frontend joylangan yakuniy binarni yig'adi.
fn build_server() -> Result<()> {
    let root = workspace_root()?;
    cargo(&root, &["build", "-p", "yergis-server", "--release"])?;
    println!("binar tayyor: target/release/yergis");
    Ok(())
}

fn workspace_root() -> Result<PathBuf> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    Ok(manifest.parent().ok_or("workspace ildizi topilmadi")?.to_path_buf())
}

fn cargo(root: &Path, args: &[&str]) -> Result<()> {
    let program = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(program).args(args).current_dir(root).status()?;
    if status.success() { Ok(()) } else { Err(format!("cargo {} bajarilmadi", args.join(" ")).into()) }
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
