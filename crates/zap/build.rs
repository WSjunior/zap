//! No Windows, o ícone e a descrição do executável e o runtime do VC++ embutido, para o zap.exe
//! rodar sem DLL ao lado; nos outros sistemas, nada.

fn main() {
    println!("cargo:rerun-if-changed=../../desktop/zap.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    static_vcruntime::metabuild();
    let mut recurso = winresource::WindowsResource::new();
    recurso
        .set_icon("../../desktop/zap.ico")
        .set("FileDescription", "zap")
        .set("ProductName", "zap");
    if let Err(erro) = recurso.compile() {
        panic!("não foi possível embutir o ícone no executável: {erro}");
    }
}
