//! Apoio dos testes de serialização: leitura das fixtures e a ida e volta comparada como
//! `serde_json::Value` (as fixtures trazem `<`, `>` e `&` escapados, então o texto difere).

use std::path::PathBuf;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Lê o texto de uma fixture de `tests/fixtures/`.
pub(crate) fn texto_da_fixture(nome: &str) -> String {
    let caminho: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", nome]
        .iter()
        .collect();
    std::fs::read_to_string(&caminho)
        .unwrap_or_else(|e| panic!("fixture {} ilegível: {e}", caminho.display()))
}

/// Lê uma fixture como `Value`.
pub(crate) fn fixture(nome: &str) -> Value {
    let texto = texto_da_fixture(nome);
    serde_json::from_str(&texto).unwrap_or_else(|e| panic!("fixture {nome} não é JSON: {e}"))
}

/// Desserializa a fixture em `T`, serializa de volta e compara com a fixture.
pub(crate) fn ida_e_volta<T: DeserializeOwned + Serialize>(nome: &str) {
    let esperado = fixture(nome);
    let volta = volta_de::<T>(&texto_da_fixture(nome), nome);
    assert_eq!(volta, esperado, "{nome}: a volta difere da fixture");
}

/// Ida e volta de um JSON escrito no teste (corpos de pedido que não têm fixture).
pub(crate) fn ida_e_volta_literal<T: DeserializeOwned + Serialize>(json: &str) {
    let esperado: Value = serde_json::from_str(json).expect("literal do teste é JSON");
    let volta = volta_de::<T>(json, "literal");
    assert_eq!(volta, esperado, "a volta difere do literal");
}

/// Desserializa `texto` em `T` e devolve a serialização de volta como `Value`.
pub(crate) fn volta_de<T: DeserializeOwned + Serialize>(texto: &str, origem: &str) -> Value {
    let tipo: T = serde_json::from_str(texto)
        .unwrap_or_else(|e| panic!("{origem}: não desserializa no tipo: {e}"));
    serde_json::to_value(&tipo).unwrap_or_else(|e| panic!("{origem}: não serializa: {e}"))
}

/// Gera um teste de ida e volta de um tipo contra uma fixture.
macro_rules! ida_e_volta {
    ($nome:ident: $tipo:ty = $fixture:literal) => {
        #[test]
        fn $nome() {
            $crate::apoio::ida_e_volta::<$tipo>($fixture);
        }
    };
}
