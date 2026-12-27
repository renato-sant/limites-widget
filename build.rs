// Linka o recurso do icone (gerado por tools/make_icon.py) no .exe.
// O toolchain GNU do rustup nao inclui windres, entao o recurso vem pronto como objeto COFF.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon_res.o");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bins={dir}/assets/icon_res.o");
    }
}
