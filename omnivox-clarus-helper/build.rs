use std::{env, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let prefix = manifest
        .parent()
        .unwrap()
        .join("target/clarus-inputs")
        .join(env::var("TARGET").unwrap());
    let lib = prefix.join("lib");
    let header = prefix.join("include/clarus.h");
    let lock = prefix.join("source-inputs.json");
    assert!(
        header.is_file()
            && std::fs::read(&lock)
                .is_ok_and(|bytes| bytes == include_bytes!("source-inputs.json")),
        "run make prepare-clarus for the target before building the Clarus helper"
    );
    println!("cargo:rerun-if-changed={}", header.display());
    println!("cargo:rerun-if-changed={}", lock.display());
    println!("cargo:rerun-if-changed={}", lib.display());
    println!("cargo:rerun-if-changed=source-inputs.json");
    println!("cargo:rerun-if-changed=bridge.c");
    cc::Build::new()
        .include(prefix.join("include"))
        .define("CLARUS_STATIC", None)
        .file("bridge.c")
        .compile("clarus_bridge");
    println!("cargo:rustc-link-search=native={}", lib.display());
    println!("cargo:rustc-link-lib=static=clarus-static");
}
