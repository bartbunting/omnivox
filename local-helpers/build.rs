fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(feature = "keynote")]
    build_keynote();
}

#[cfg(feature = "keynote")]
fn build_keynote() {
    use std::{env, fs, path::PathBuf};

    println!("cargo:rerun-if-env-changed=OMNIVOX_KEYNOTE_SOURCE");
    let source = PathBuf::from(
        env::var_os("OMNIVOX_KEYNOTE_SOURCE")
            .expect("use make local-helpers to prepare the pinned BeSTspeech sources"),
    );
    println!("cargo:rerun-if-changed={}", source.display());
    let mut files: Vec<_> = fs::read_dir(source)
        .expect("missing BeSTspeech sources")
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "c"))
        .collect();
    files.sort();
    // The upstream Makefile builds every src/*.c as C89. Only the Keynote
    // binary requests the resulting library in its extern block.
    cc::Build::new()
        .cargo_metadata(false)
        .files(files)
        .std("c89")
        .opt_level(2)
        .compile("bst");
    println!(
        "cargo:rustc-link-search=native={}",
        env::var("OUT_DIR").unwrap()
    );
}
