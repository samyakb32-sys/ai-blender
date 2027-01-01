//! Links libstdc++ statically into Manifold builds on Linux (GNU).
//!
//! manifold3d-sys asks for `-lstdc++`, which links the shared library, and loading it
//! costs about 0.3 ms at every process start. A directory holding only `libstdc++.a`,
//! searched before the system directories, makes the linker take the static archive.
//! (Allowed by the GCC Runtime Library Exception.) Skipped when the archive is not
//! found or `E3_DYNAMIC_LIBSTDCXX` is set.

use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=E3_DYNAMIC_LIBSTDCXX");
    let manifold = env::var_os("CARGO_FEATURE_MANIFOLD").is_some()
        || env::var_os("CARGO_FEATURE_MANIFOLD_PARALLEL").is_some();
    let target = env::var("TARGET").unwrap_or_default();
    if !manifold || !target.contains("linux-gnu") || env::var_os("E3_DYNAMIC_LIBSTDCXX").is_some() {
        return;
    }
    let cxx = env::var("CXX").unwrap_or_else(|_| "g++".into());
    let Ok(out) = Command::new(&cxx)
        .arg("-print-file-name=libstdc++.a")
        .output()
    else {
        return;
    };
    let archive = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    if !archive.is_absolute() || !archive.exists() {
        return; // g++ prints the bare name when it has no static archive
    }
    let dir = PathBuf::from(env::var("OUT_DIR").unwrap()).join("static-libstdcxx");
    std::fs::create_dir_all(&dir).unwrap();
    let link = dir.join("libstdc++.a");
    let _ = std::fs::remove_file(&link);
    // A copy, not a link: this must compile on Windows too.
    if std::fs::copy(&archive, &link).is_err() {
        return;
    }
    println!("cargo:rustc-link-search=native={}", dir.display());
}
