//! Cliente da API local do `zap serve`, pelo socket Unix da conta.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;
use zap_sock::{
    Cliente, EnvioMidia, ErroSock, FOLGA_ENVIO, Notificacao, PRAZO_ENVIO, PRAZO_ENVIO_MIDIA, Parada,
};

/// Nomes que o cliente usa para os DTOs do `zap-api` mais citados no código: a mensagem
/// (`MensagemUI`) e o resumo da conversa (`ResumoConversa`). Os demais tipos vêm do `zap-api`
/// com o próprio nome.
pub(crate) use zap_api::{MensagemUI as Mensagem, ResumoConversa as Conversa};
pub(crate) use zap_sock::codificar;

/// Falhas ao falar com o `zap serve`.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErroApi {
    /// A mensagem pode ter saído: repetir pode duplicá-la.
    #[error("não deu para confirmar o envio; confira na conversa antes de repetir ({0})")]
    EnvioIncerto(Box<ErroSock>),
    #[error(transparent)]
    Servico(ErroSock),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub(crate) type Resultado<T> = Result<T, ErroApi>;

impl From<ErroSock> for ErroApi {
    fn from(erro: ErroSock) -> Self {
        match erro {
            ErroSock::EnvioIncerto(origem) => Self::EnvioIncerto(origem),
            erro => Self::Servico(erro),
        }
    }
}

impl ErroApi {
    /// Código HTTP da resposta recusada (410, 502...); `None` quando a falha não veio de uma
    /// resposta (rede, JSON).
    pub(crate) fn codigo(&self) -> Option<u16> {
        match self {
            Self::Servico(ErroSock::Servidor { status, .. }) => Some(*status),
            Self::EnvioIncerto(origem) => match **origem {
                ErroSock::Servidor { status, .. } => Some(status),
                _ => None,
            },
            _ => None,
        }
    }

    /// Aviso de uma falha de envio: `nao_enviada` ("Mensagem não enviada") só abre o texto
    /// quando é certo que ela não saiu.
    pub(crate) fn aviso_de_envio(&self, nao_enviada: &str) -> String {
        match self {
            Self::EnvioIncerto(_) => self.to_string(),
            _ => format!("{nao_enviada}: {self}"),
        }
    }
}

/// Fronteira com o serviço: as rotas JSON e de bytes que as telas chamam. A [`Sessao`] fala
/// com o `zap serve`; os testes usam um dublê.
pub(crate) trait Transporte {
    /// `GET` numa rota da API, devolvendo o JSON decodificado.
    fn obter<T: DeserializeOwned>(&self, rota: &str) -> Resultado<T>;
    /// `POST` com corpo JSON.
    fn enviar<T: DeserializeOwned>(
        &self,
        rota: &str,
        corpo: &impl serde::Serialize,
    ) -> Resultado<T>;
    /// `GET` de bytes (mídia, foto).
    fn bytes(&self, rota: &str) -> Resultado<Vec<u8>>;
}

/// Ligação com a API de uma conta.
#[derive(Clone)]
pub(crate) struct Sessao {
    cliente: Cliente,
}

/// Regras da lista que o cliente aplica sobre o resumo da conversa.
pub(crate) trait ConversaExt {
    fn eh_grupo(&self) -> bool;
    fn nao_lida(&self) -> bool;
    fn silenciada(&self, agora: i64) -> bool;
}

impl Sessao {
    /// Liga ao socket da conta, conferindo que o `zap serve` atende.
    pub(crate) fn abrir(socket: PathBuf) -> Resultado<Self> {
        // O prazo da mídia vale para tudo: baixar um vídeo e trocar a foto do grupo passam do
        // minuto das consultas, e nenhuma tela trava esperando.
        let cliente = Cliente::new(socket).com_prazo(PRAZO_ENVIO_MIDIA + FOLGA_ENVIO);
        cliente.status()?;
        Ok(Self { cliente })
    }

    /// O socket de uma conta que pode estar fora do ar: quem usa trata a falha de cada chamada.
    pub(crate) fn nova(socket: PathBuf) -> Self {
        Self {
            cliente: Cliente::new(socket),
        }
    }

    /// O socket da conta.
    pub(crate) fn socket(&self) -> &Path {
        self.cliente.socket()
    }

    /// `GET` numa rota da API, devolvendo o JSON decodificado.
    pub(crate) fn obter<T: DeserializeOwned>(&self, rota: &str) -> Resultado<T> {
        Ok(self.cliente.obter(rota)?)
    }

    /// Acompanha os eventos do serviço até a `parada`, reconectando a cada queda.
    pub(crate) fn escutar(&self, parada: &Parada, ao_notificar: impl FnMut(Notificacao)) {
        self.cliente.escutar(parada, ao_notificar);
    }

    /// `POST` com corpo JSON. A rota que envia mensagem usa o prazo do envio, e a falha que não
    /// prova que a mensagem ficou volta como [`ErroApi::EnvioIncerto`].
    pub(crate) fn enviar<T: DeserializeOwned>(
        &self,
        rota: &str,
        corpo: &impl serde::Serialize,
    ) -> Resultado<T> {
        let corpo = serde_json::to_value(corpo).map_err(ErroSock::Json)?;
        Ok(match prazo_de_envio(rota, &corpo) {
            Some(prazo) => self.cliente.postar_envio(rota, &corpo, prazo)?,
            None => self.cliente.postar(rota, &corpo)?,
        })
    }

    /// Envia um arquivo à conversa.
    pub(crate) fn enviar_midia(&self, envio: &EnvioMidia<'_>) -> Resultado<Mensagem> {
        Ok(self.cliente.enviar_midia(envio)?)
    }

    /// `POST` de uma foto (do perfil ou de um grupo).
    pub(crate) fn enviar_foto(&self, rota: &str, mime: &str, dados: &[u8]) -> Resultado<()> {
        self.cliente
            .postar_bytes::<zap_api::RespostaOk>(rota, mime, dados)?;
        Ok(())
    }

    /// `GET` de bytes (foto, mídia, miniatura).
    pub(crate) fn bytes(&self, rota: &str) -> Resultado<Vec<u8>> {
        Ok(self.cliente.obter_bytes(rota)?)
    }
}

/// Quanto o serviço pode levar na rota que envia mensagem ao WhatsApp (a tabela do
/// [`Cliente::postar_envio`]); `None` nas outras.
fn prazo_de_envio(rota: &str, corpo: &serde_json::Value) -> Option<Duration> {
    let partes: Vec<&str> = rota.trim_start_matches('/').split('/').collect();
    match partes.as_slice() {
        ["api", "conversas", _, "mensagens" | "enquete" | "contatos"] => Some(PRAZO_ENVIO),
        ["api", "conversas", _, "mensagens", _, acao] => match *acao {
            "reagir" | "editar" | "apagar" | "votar" | "interacao" => Some(PRAZO_ENVIO),
            // Um envio por destino, um depois do outro.
            "encaminhar" => {
                let destinos = corpo["destinos"].as_array().map_or(1, |d| d.len().max(1));
                Some(PRAZO_ENVIO.saturating_mul(u32::try_from(destinos).unwrap_or(u32::MAX)))
            }
            _ => None,
        },
        // O serviço pessoal repassa ao dos agentes, que tem o próprio prazo de envio.
        ["api", "agendamentos", _, "enviar"] => Some(PRAZO_ENVIO + FOLGA_ENVIO),
        _ => None,
    }
}

impl Transporte for Sessao {
    fn obter<T: DeserializeOwned>(&self, rota: &str) -> Resultado<T> {
        Sessao::obter(self, rota)
    }

    fn enviar<T: DeserializeOwned>(
        &self,
        rota: &str,
        corpo: &impl serde::Serialize,
    ) -> Resultado<T> {
        Sessao::enviar(self, rota, corpo)
    }

    fn bytes(&self, rota: &str) -> Resultado<Vec<u8>> {
        Sessao::bytes(self, rota)
    }
}

impl ConversaExt for Conversa {
    fn eh_grupo(&self) -> bool {
        self.tipo == "grupo" || self.jid.ends_with("@g.us")
    }

    fn nao_lida(&self) -> bool {
        self.nao_lidas > 0 || self.marcada_nao_lida
    }

    fn silenciada(&self, agora: i64) -> bool {
        self.silenciada_ate == -1 || self.silenciada_ate > agora
    }
}

#[cfg(test)]
mod testes {
    use serde_json::json;
    use zap_api::ListaConversas;

    use super::*;

    fn recusa(status: u16) -> ErroSock {
        ErroSock::Servidor {
            status,
            erro: "falhou".into(),
        }
    }

    #[test]
    fn codigo_vem_da_recusa_e_do_envio_incerto() {
        assert_eq!(ErroApi::from(recusa(410)).codigo(), Some(410));
        let incerto = ErroSock::EnvioIncerto(Box::new(recusa(409)));
        assert_eq!(ErroApi::from(incerto).codigo(), Some(409));
        let sem_resposta = ErroSock::Prazo {
            prazo: Duration::from_secs(60),
        };
        assert_eq!(ErroApi::from(sem_resposta).codigo(), None);
    }

    #[test]
    fn aviso_so_diz_que_nao_enviou_quando_e_certo() {
        assert_eq!(
            ErroApi::from(recusa(400)).aviso_de_envio("Mensagem não enviada"),
            "Mensagem não enviada: falhou"
        );
        let incerto = ErroApi::from(ErroSock::EnvioIncerto(Box::new(recusa(502))))
            .aviso_de_envio("Mensagem não enviada");
        assert!(!incerto.contains("não enviada"), "{incerto}");
        assert!(incerto.contains("falhou"), "{incerto}");
    }

    #[test]
    fn rota_que_envia_mensagem_tem_o_prazo_do_envio() {
        let vazio = json!({});
        for rota in [
            "/api/conversas/1%40g.us/mensagens",
            "/api/conversas/1%40g.us/enquete",
            "/api/conversas/1%40g.us/contatos",
            "/api/conversas/1%40g.us/mensagens/A1/reagir",
            "/api/conversas/1%40g.us/mensagens/A1/editar",
            "/api/conversas/1%40g.us/mensagens/A1/apagar",
            "/api/conversas/1%40g.us/mensagens/A1/votar",
            "/api/conversas/1%40g.us/mensagens/A1/interacao",
        ] {
            assert_eq!(
                prazo_de_envio(rota, &vazio),
                Some(Duration::from_secs(45)),
                "{rota}"
            );
        }
        assert_eq!(
            prazo_de_envio("/api/agendamentos/7/enviar", &vazio),
            Some(Duration::from_secs(60))
        );
    }

    #[test]
    fn encaminhar_soma_o_prazo_de_cada_destino() {
        assert_eq!(
            prazo_de_envio(
                "/api/conversas/1%40g.us/mensagens/A1/encaminhar",
                &json!({"destinos": ["2@g.us", "3@g.us", "4@g.us"]})
            ),
            Some(Duration::from_secs(135))
        );
    }

    #[test]
    fn rota_que_nao_envia_mensagem_fica_com_o_prazo_das_consultas() {
        for rota in [
            "/api/agendamentos",
            "/api/agendamentos/7/apagar",
            "/api/conversas/1%40g.us/lida",
            "/api/conversas/1%40g.us/digitando",
            "/api/conversas/1%40g.us/mensagens/A1/favoritar",
            "/api/conversas/1%40g.us/grupo/nome",
            "/api/grupos",
        ] {
            assert_eq!(prazo_de_envio(rota, &json!({})), None, "{rota}");
        }
    }

    #[test]
    fn le_mensagem_com_enquete_e_votos() {
        let corpo = r#"{"seq":5,"conversa":"1@g.us","id":"A","tipo":"enquete","texto":"Qual?",
            "midia":{"tipo":"enquete","enquete":{"pergunta":"Qual?","opcoes":["a","b"],"multipla":false}},
            "votos":[{"votante":"9@s.whatsapp.net","nome":"Ana","opcoes":["a"],"em":3}],
            "mencoes":{"5564":"Junior"},"mencionaTodos":true}"#;
        let m: Mensagem = serde_json::from_str(corpo).unwrap();
        assert_eq!(m.midia.unwrap().enquete.unwrap().opcoes, vec!["a", "b"]);
        assert_eq!(m.votos[0].nome, "Ana");
        assert_eq!(m.mencoes["5564"], "Junior");
        assert!(m.menciona_todos);
    }

    #[test]
    fn le_lista_de_conversas_do_serve() {
        let corpo = r#"{"conversas":[{"jid":"123@g.us","nome":"Teste","tipo":"grupo","numero":"",
            "fotoId":"f1","ultimaEm":1765630000,"ultimaTexto":"oi","ultimaTipo":"texto",
            "ultimaAutor":"Você","ultimaEstado":"lida","ultimaDeMim":true,"ultimaApagada":false,
            "naoLidas":2,"marcadaNaoLida":false,"arquivada":false,"favorita":true,"fixadaEm":10,
            "silenciadaAte":0,"comunidade":"c@g.us"}],"arquivadas":3}"#;
        let lista: ListaConversas = serde_json::from_str(corpo).unwrap();
        assert_eq!(lista.arquivadas, 3);
        let c = &lista.conversas[0];
        assert_eq!(c.jid, "123@g.us");
        assert_eq!(c.nome, "Teste");
        assert_eq!(c.nao_lidas, 2);
        assert!(c.favorita);
        assert_eq!(c.fixada_em, 10);
        assert_eq!(c.ultima_estado, "lida");
    }
}
