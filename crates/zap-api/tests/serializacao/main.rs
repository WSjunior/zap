//! Serialização dos tipos do `zap-api` contra o JSON das fixtures.
//!
//! Cada tipo lê a fixture (`tests/fixtures/`, rota de origem no `LEIAME.md` de lá), serializa
//! de volta e compara como `serde_json::Value`. Corpos de pedido sem fixture comparam com um
//! literal escrito com os nomes de campo da rota.

#[macro_use]
mod apoio;

mod corpos;
mod eventos;
mod rotas;
