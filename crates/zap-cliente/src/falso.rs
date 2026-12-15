//! Dublê do transporte para os testes: respostas por rota, na ordem em que foram dadas, e o
//! registro das chamadas feitas.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use serde::de::DeserializeOwned;
use zap_sock::ErroSock;

use crate::api::{Resultado, Transporte};

/// Uma chamada feita ao dublê: método, rota e o corpo JSON do `POST`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Chamada {
    pub metodo: &'static str,
    pub rota: String,
    pub corpo: Option<serde_json::Value>,
}

type Resposta = Result<Vec<u8>, (u16, String)>;

#[derive(Default)]
pub(crate) struct TransporteFalso {
    respostas: RefCell<HashMap<String, VecDeque<Resposta>>>,
    chamadas: RefCell<Vec<Chamada>>,
}

impl TransporteFalso {
    /// Próxima resposta de `rota` (método e caminho, como `"GET /conta"`): o corpo cru.
    pub(crate) fn responde(&self, rota: &str, corpo: &str) -> &Self {
        self.fila(rota).push_back(Ok(corpo.as_bytes().to_vec()));
        self
    }

    /// Próxima resposta de `rota` é uma recusa com o código e o `{"erro": ...}` do serviço.
    pub(crate) fn recusa(&self, rota: &str, codigo: u16, erro: &str) -> &Self {
        self.fila(rota).push_back(Err((codigo, erro.to_owned())));
        self
    }

    pub(crate) fn chamadas(&self) -> Vec<Chamada> {
        self.chamadas.borrow().clone()
    }

    /// Método e rota de cada chamada, na ordem.
    pub(crate) fn rotas(&self) -> Vec<String> {
        self.chamadas
            .borrow()
            .iter()
            .map(|c| format!("{} {}", c.metodo, c.rota))
            .collect()
    }

    fn fila(&self, rota: &str) -> std::cell::RefMut<'_, VecDeque<Resposta>> {
        std::cell::RefMut::map(self.respostas.borrow_mut(), |m| {
            m.entry(rota.to_owned()).or_default()
        })
    }

    fn responder(
        &self,
        metodo: &'static str,
        rota: &str,
        corpo: Option<serde_json::Value>,
    ) -> Resultado<Vec<u8>> {
        self.chamadas.borrow_mut().push(Chamada {
            metodo,
            rota: rota.to_owned(),
            corpo,
        });
        let chave = format!("{metodo} {rota}");
        let resposta = self
            .respostas
            .borrow_mut()
            .get_mut(&chave)
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| panic!("rota sem resposta no dublê: {chave}"));
        Ok(resposta.map_err(|(status, erro)| ErroSock::Servidor { status, erro })?)
    }
}

impl Transporte for TransporteFalso {
    fn obter<T: DeserializeOwned>(&self, rota: &str) -> Resultado<T> {
        let corpo = self.responder("GET", rota, None)?;
        Ok(serde_json::from_slice(&corpo).map_err(ErroSock::Json)?)
    }

    fn enviar<T: DeserializeOwned>(
        &self,
        rota: &str,
        corpo: &impl serde::Serialize,
    ) -> Resultado<T> {
        let valor = serde_json::to_value(corpo).map_err(ErroSock::Json)?;
        let resposta = self.responder("POST", rota, Some(valor))?;
        Ok(serde_json::from_slice(&resposta).map_err(ErroSock::Json)?)
    }

    fn bytes(&self, rota: &str) -> Resultado<Vec<u8>> {
        self.responder("GET", rota, None)
    }
}
