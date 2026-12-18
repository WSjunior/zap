//! O ícone e a descrição do executável no Windows; nos outros sistemas, nada.

fn main() {
    println!("cargo:rerun-if-changed=../../desktop/zap.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut recurso = winresource::WindowsResource::new();
    recurso
        .set_icon("../../desktop/zap.ico")
        .set("FileDescription", "zap")
        .set("ProductName", "zap");
    if let Err(erro) = recurso.compile() {
        panic!("não foi possível embutir o ícone no executável: {erro}");
    }
}
