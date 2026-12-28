fn main() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("verifier.o");
    println!("cargo:rerun-if-changed={}", p.display());
    println!("cargo:rustc-link-arg={}", p.display());
}
