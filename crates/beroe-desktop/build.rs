// Some Linux distributions install runtime libSDL2-2.0.so.0 without an unversioned libSDL2.so linker symlink.

use std::env;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=LIBRARY_PATH");
    println!("cargo:rerun-if-env-changed=SDL2_LIB_DIR");

    if let Ok(custom_dir) = env::var("SDL2_LIB_DIR") {
        if !custom_dir.trim().is_empty() {
            println!("cargo:rustc-link-search=native={custom_dir}");
            return;
        }
    }

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let host = env::var("HOST").unwrap_or_default();
    let target = env::var("TARGET").unwrap_or_default();
    if target_os != "linux" || host != target {
        return;
    }

    let unversioned_dirs = [
        "/usr/lib64",
        "/usr/lib",
        "/usr/local/lib64",
        "/usr/local/lib",
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
    ];
    for dir in unversioned_dirs {
        if Path::new(dir).join("libSDL2.so").exists() {
            return;
        }
    }

    if let Ok(lib_path) = env::var("LIBRARY_PATH") {
        for dir in env::split_paths(&lib_path) {
            if dir.join("libSDL2.so").exists() {
                return;
            }
        }
    }

    let runtime_candidates = [
        "/usr/lib64/libSDL2-2.0.so.0",
        "/usr/lib/x86_64-linux-gnu/libSDL2-2.0.so.0",
        "/usr/lib/aarch64-linux-gnu/libSDL2-2.0.so.0",
        "/usr/lib/libSDL2-2.0.so.0",
    ];

    if let Some(found) = runtime_candidates.iter().find(|p| Path::new(p).exists()) {
        if let Ok(out_dir) = env::var("OUT_DIR") {
            let out_path = PathBuf::from(out_dir);
            let link_path = out_path.join("libSDL2.so");
            let _ = std::fs::remove_file(&link_path);
            #[cfg(unix)]
            {
                if std::os::unix::fs::symlink(found, &link_path).is_ok() {
                    println!("cargo:rustc-link-search=native={}", out_path.display());
                }
            }
        }
    }
}
