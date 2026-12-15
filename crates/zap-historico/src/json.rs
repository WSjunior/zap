//! JSON gravado no banco (`meta`, opções e dias da agenda, votos).
//!
//! Os bancos de versões anteriores têm lista vazia gravada como `null`. O `serde` não aplica o
//! `#[serde(default)]` a um `null` explícito, então a leitura tira os nulos dos objetos antes de
//! decodificar: o campo fica com o valor padrão.

use serde::de::DeserializeOwned;
use serde_json::Value;

/// Decodifica o texto, com os campos `null` tratados como ausentes.
pub(crate) fn ler<T: DeserializeOwned>(texto: &str) -> Result<T, serde_json::Error> {
    let mut valor: Value = serde_json::from_str(texto)?;
    tirar_nulos(&mut valor);
    serde_json::from_value(valor)
}

fn tirar_nulos(valor: &mut Value) {
    match valor {
        Value::Object(campos) => {
            campos.retain(|_, v| !v.is_null());
            for v in campos.values_mut() {
                tirar_nulos(v);
            }
        }
        Value::Array(itens) => {
            for v in itens {
                tirar_nulos(v);
            }
        }
        _ => {}
    }
}
