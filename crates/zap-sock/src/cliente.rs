//! Chamadas da API pelo socket: o envio, as rotas próprias do socket e os pedidos genéricos
//! que o cliente GPUI e o serviço pessoal usam para as rotas `/api/*`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use zap_api::{
    Automacao, Contato, CorpoConversa, DefinirAnonimo, EstadoAutomacao, ListaContatos, ModoAnonimo,
    PedidoEnvio, RespostaEnvio, RespostaOk, ResumoEnvios, StatusConexao,
};

use crate::erro::ErroSock;
use crate::escuta::{self, Notificacao, Parada};
use crate::http::{Pedido, Resposta};
use crate::transporte::{self, Conector, ConectorConta, Relogio, RelogioSistema};

/// Prazo das chamadas sem prazo próprio.
pub const PRAZO_PADRAO: Duration = Duration::from_secs(60);
/// Quanto o cliente espera além do prazo do envio, para receber a resposta do serviço.
pub const FOLGA_ENVIO: Duration = Duration::from_secs(15);
/// Prazo do envio de uma mensagem sem arquivo no serviço.
pub const PRAZO_ENVIO: Duration = Duration::from_secs(45);
/// Prazo do envio de mídia no serviço, que sobe o arquivo antes.
pub const PRAZO_ENVIO_MIDIA: Duration = Duration::from_secs(180);

const JSON: &str = "application/json";

/// Cliente da API de uma conta, pelo socket Unix dela.
///
/// Síncrono: cada chamada abre uma conexão, faz um pedido e bloqueia a thread até a resposta
/// ou o prazo. O cliente GPUI, o tray e a CLI chamam de uma thread própria; o serviço
/// pessoal, que roda no tokio, chama por `tokio::task::spawn_blocking`. Um núcleo só serve
/// aos quatro, sem duplicar o protocolo numa versão async; as chamadas são poucas e curtas, e
/// a escuta do SSE já ocupa uma thread de qualquer jeito.
///
/// É barato de clonar e pode ser compartilhado entre threads.
#[derive(Debug, Clone)]
pub struct Cliente {
    nucleo: Nucleo<ConectorConta, RelogioSistema>,
}

/// Arquivo para `POST /api/conversas/{conversa}/midia`: os campos de texto vão na query,
/// codificados pelo [`Cliente::enviar_midia`], e os bytes no corpo.
#[derive(Debug, Clone, Copy, Default)]
pub struct EnvioMidia<'a> {
    /// JID da conversa.
    pub conversa: &'a str,
    /// `imagem`, `video`, `documento`, `audio` ou `voz`.
    pub tipo: &'a str,
    /// Tipo MIME do arquivo; vai também no `Content-Type`.
    pub mime: &'a str,
    pub nome: &'a str,
    pub legenda: &'a str,
    /// ID da mensagem citada; vazio sem citação.
    pub cita_id: &'a str,
    pub dados: &'a [u8],
}

/// O cliente sobre um conector e um relógio quaisquer: os testes trocam os dois.
#[derive(Debug, Clone)]
struct Nucleo<K, R> {
    conector: K,
    relogio: R,
    espera: Duration,
    prazo: Duration,
}

impl Cliente {
    /// Cliente do socket em `socket`, sem espera e com [`PRAZO_PADRAO`].
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            nucleo: Nucleo {
                conector: ConectorConta {
                    caminho: socket.into(),
                },
                relogio: RelogioSistema,
                espera: Duration::ZERO,
                prazo: PRAZO_PADRAO,
            },
        }
    }

    /// Quanto cada chamada espera o serviço aparecer no socket (logo depois do boot, por
    /// exemplo), tentando conectar a cada 200 ms. Só a conexão se repete, nunca o pedido. Sem
    /// espera, a chamada tenta conectar uma vez.
    #[must_use]
    pub fn com_espera(mut self, espera: Duration) -> Self {
        self.nucleo.espera = espera;
        self
    }

    /// Prazo das chamadas, contado da conexão até o fim da resposta. Não vale para o
    /// [`Cliente::enviar`], que tem o prazo do envio, nem para a [`Cliente::escutar`].
    #[must_use]
    pub fn com_prazo(mut self, prazo: Duration) -> Self {
        self.nucleo.prazo = prazo;
        self
    }

    /// Caminho do socket.
    pub fn socket(&self) -> &Path {
        self.nucleo.conector.endereco()
    }

    /// `POST /enviar`: pede o envio e devolve o ID e o horário da mensagem.
    ///
    /// O prazo é [`prazo_envio`] mais [`FOLGA_ENVIO`]: 60 s para texto e enquete, 195 s para
    /// mídia.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::postar_envio`]: só [`ErroSock::ServicoFora`] e o
    /// [`ErroSock::Servidor`] com 4xx dizem que a mensagem não saiu.
    pub fn enviar(&self, pedido: &PedidoEnvio) -> Result<RespostaEnvio, ErroSock> {
        self.nucleo.enviar(pedido)
    }

    /// `POST /api/conversas/{jid}/midia`: envia um arquivo à conversa, com os campos de texto
    /// codificados na query. O prazo é [`PRAZO_ENVIO_MIDIA`] mais [`FOLGA_ENVIO`] (195 s),
    /// contado também para subir o arquivo ao serviço.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::postar_envio`].
    pub fn enviar_midia<T: DeserializeOwned>(&self, envio: &EnvioMidia<'_>) -> Result<T, ErroSock> {
        self.nucleo.enviar_midia(envio)
    }

    /// `POST` com corpo JSON numa rota que envia mensagem ao WhatsApp. `prazo` é quanto o
    /// serviço pode levar para enviar; o cliente espera [`FOLGA_ENVIO`] a mais.
    ///
    /// | Rota | `prazo` |
    /// |---|---|
    /// | `POST /api/conversas/{jid}/mensagens` (texto) | [`PRAZO_ENVIO`] |
    /// | `POST /api/conversas/{jid}/enquete` | [`PRAZO_ENVIO`] |
    /// | `POST /api/conversas/{jid}/contatos` (cartão de contato) | [`PRAZO_ENVIO`] |
    /// | `POST /api/conversas/{jid}/mensagens/{id}/encaminhar` | [`PRAZO_ENVIO`] vezes o número de destinos (um envio por destino; a mídia reaproveita o arquivo já enviado) |
    /// | `POST /api/conversas/{jid}/mensagens/{id}/reagir` | [`PRAZO_ENVIO`] |
    /// | `POST /api/conversas/{jid}/mensagens/{id}/editar` | [`PRAZO_ENVIO`] |
    /// | `POST /api/conversas/{jid}/mensagens/{id}/apagar` | [`PRAZO_ENVIO`] |
    /// | `POST /api/conversas/{jid}/mensagens/{id}/votar` | [`PRAZO_ENVIO`] |
    /// | `POST /api/conversas/{jid}/mensagens/{id}/interacao` | [`PRAZO_ENVIO`] (o serviço responde 409 a "decisão encerrada ou envio não confirmado"; por isso o 409 fica incerto) |
    /// | `POST /api/agendamentos/{id}/enviar` | [`PRAZO_ENVIO`] + [`FOLGA_ENVIO`] (o serviço pessoal repassa ao socket dos agentes, que tem o próprio prazo de envio) |
    ///
    /// A mídia vai pelo [`Cliente::enviar_midia`], e o `/enviar` do socket, pelo
    /// [`Cliente::enviar`].
    ///
    /// # Errors
    ///
    /// Certeza de que a mensagem não saiu só há em [`ErroSock::ServicoFora`] (nenhum pedido
    /// enviado) e em [`ErroSock::Servidor`] com status 4xx exceto 409 (pedido recusado). Toda outra falha
    /// vem dentro de [`ErroSock::EnvioIncerto`] e não deve ser repetida automaticamente:
    /// prazo vencido, conexão que caiu, resposta ilegível, 409 e status 5xx, porque o serviço
    /// responde 502 também quando o prazo do envio vence com a mensagem talvez já enviada e 409
    /// quando a decisão de uma interação pode ter saído. O servidor da Tarefa 5.4 mantém esse
    /// contrato: 4xx (fora o 409) só quando a mensagem com certeza não saiu, e prazo vencido ou
    /// falha do motor em 5xx.
    pub fn postar_envio<C: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        rota: &str,
        corpo: &C,
        prazo: Duration,
    ) -> Result<T, ErroSock> {
        self.nucleo.postar_envio(rota, corpo, prazo)
    }

    /// `GET /status`: se a conta está conectada ao WhatsApp.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::obter`].
    pub fn status(&self) -> Result<bool, ErroSock> {
        Ok(self.obter::<StatusConexao>("/status")?.conectado)
    }

    /// `GET /estatisticas`: contagem dos envios da conta dos agentes.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::obter`].
    pub fn estatisticas(&self) -> Result<ResumoEnvios, ErroSock> {
        self.obter("/estatisticas")
    }

    /// `GET /contatos?q=`: contatos da conta que casam com a busca.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::obter`].
    pub fn contatos(&self, busca: &str) -> Result<Vec<Contato>, ErroSock> {
        let rota = format!("/contatos?q={}", codificar(busca));
        Ok(self.obter::<ListaContatos>(&rota)?.contatos)
    }

    /// `POST /lida`: marca a conversa como lida (botão da notificação).
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::postar`].
    pub fn lida(&self, conversa: &str) -> Result<(), ErroSock> {
        self.postar::<_, RespostaOk>("/lida", &corpo_conversa(conversa))?;
        Ok(())
    }

    /// `POST /abrir`: pede à interface que abra a conversa (clique na notificação).
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::postar`].
    pub fn abrir(&self, conversa: &str) -> Result<(), ErroSock> {
        self.postar::<_, RespostaOk>("/abrir", &corpo_conversa(conversa))?;
        Ok(())
    }

    /// `GET /anonimo`: se o modo anônimo está ligado.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::obter`].
    pub fn modo_anonimo(&self) -> Result<bool, ErroSock> {
        Ok(self.obter::<ModoAnonimo>("/anonimo")?.ligado)
    }

    /// `POST /anonimo`: liga ou desliga o modo anônimo e devolve o modo que o serviço
    /// confirmou.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::postar`].
    pub fn definir_modo_anonimo(&self, ligado: bool) -> Result<bool, ErroSock> {
        let corpo = DefinirAnonimo {
            ligado: Some(ligado),
        };
        Ok(self.postar::<_, ModoAnonimo>("/anonimo", &corpo)?.ligado)
    }

    /// `GET /automacao`: configuração da automação e, numa conta de agente, o estado da fila.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::obter`].
    pub fn automacao(&self) -> Result<EstadoAutomacao, ErroSock> {
        self.obter("/automacao")
    }

    /// `POST /automacao`: grava a configuração da automação.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::postar`]; a configuração recusada vem em [`ErroSock::Servidor`].
    pub fn salvar_automacao(&self, config: &Automacao) -> Result<(), ErroSock> {
        self.postar::<_, RespostaOk>("/automacao", config)?;
        Ok(())
    }

    /// `GET` numa rota (com a query já codificada), devolvendo o JSON lido como `T`.
    ///
    /// # Errors
    ///
    /// [`ErroSock::ServicoFora`] quando ninguém atende o socket; [`ErroSock::Servidor`] para
    /// status fora de 2xx; [`ErroSock::Prazo`], [`ErroSock::Conexao`] e [`ErroSock::Json`]
    /// para resposta atrasada, cortada ou fora do formato.
    pub fn obter<T: DeserializeOwned>(&self, rota: &str) -> Result<T, ErroSock> {
        self.nucleo.obter(rota)
    }

    /// `GET` de bytes (foto, mídia, miniatura).
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::obter`], menos o [`ErroSock::Json`].
    pub fn obter_bytes(&self, rota: &str) -> Result<Vec<u8>, ErroSock> {
        self.nucleo.obter_bytes(rota)
    }

    /// `POST` com corpo JSON, devolvendo o JSON da resposta lido como `T`, no prazo das
    /// consultas. Para rota que envia mensagem, use o [`Cliente::postar_envio`].
    ///
    /// Nunca classifica o resultado como incerto: o prazo vencido ou a conexão que caiu depois
    /// de o pedido sair voltam como [`ErroSock::Prazo`] e [`ErroSock::Conexao`], embora o
    /// serviço possa ter executado o pedido. Quem repete um `POST` por conta própria responde
    /// pela duplicação.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::obter`].
    pub fn postar<C: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        rota: &str,
        corpo: &C,
    ) -> Result<T, ErroSock> {
        self.nucleo.postar(rota, corpo)
    }

    /// `POST` de bytes com o `Content-Type` `tipo` (foto de perfil ou de grupo), no prazo das
    /// consultas. Para mídia de conversa, use o [`Cliente::enviar_midia`].
    ///
    /// Como o [`Cliente::postar`], nunca classifica o resultado como incerto: quem repete o
    /// `POST` por conta própria responde pela duplicação.
    ///
    /// # Errors
    ///
    /// Os de [`Cliente::obter`].
    pub fn postar_bytes<T: DeserializeOwned>(
        &self,
        rota: &str,
        tipo: &str,
        dados: &[u8],
    ) -> Result<T, ErroSock> {
        self.nucleo.postar_bytes(rota, tipo, dados)
    }

    /// Acompanha os eventos de `GET /eventos` até a `parada`, reconectando 5 s depois de cada
    /// queda. Bloqueia a thread; veja [`Notificacao`] para o que chega a `ao_notificar`.
    pub fn escutar(&self, parada: &Parada, ao_notificar: impl FnMut(Notificacao)) {
        escuta::escutar(
            &self.nucleo.conector,
            &self.nucleo.relogio,
            parada,
            ao_notificar,
        );
    }
}

impl<K: Conector, R: Relogio> Nucleo<K, R> {
    fn enviar(&self, pedido: &PedidoEnvio) -> Result<RespostaEnvio, ErroSock> {
        self.postar_envio("/enviar", pedido, prazo_envio(pedido))
    }

    fn enviar_midia<T: DeserializeOwned>(&self, envio: &EnvioMidia<'_>) -> Result<T, ErroSock> {
        let rota = format!(
            "/api/conversas/{}/midia?tipo={}&mime={}&nome={}&legenda={}&citaId={}",
            codificar(envio.conversa),
            codificar(envio.tipo),
            codificar(envio.mime),
            codificar(envio.nome),
            codificar(envio.legenda),
            codificar(envio.cita_id),
        );
        self.postar_bytes_envio(&rota, envio.mime, envio.dados, PRAZO_ENVIO_MIDIA)
    }

    fn postar_envio<C: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        rota: &str,
        corpo: &C,
        prazo_servico: Duration,
    ) -> Result<T, ErroSock> {
        let corpo = serde_json::to_vec(corpo)?;
        self.postar_bytes_envio(rota, JSON, &corpo, prazo_servico)
    }

    /// `POST` que envia mensagem: espera o prazo do serviço mais [`FOLGA_ENVIO`] e marca como
    /// incerta toda falha que não prova que a mensagem não saiu.
    fn postar_bytes_envio<T: DeserializeOwned>(
        &self,
        rota: &str,
        tipo: &str,
        dados: &[u8],
        prazo_servico: Duration,
    ) -> Result<T, ErroSock> {
        let pedido = Pedido::post(rota, tipo, dados);
        let resposta = self
            .chamar(prazo_servico + FOLGA_ENVIO, &pedido)
            .map_err(incerto)?;
        ler_json(resposta).map_err(incerto)
    }

    fn obter<T: DeserializeOwned>(&self, rota: &str) -> Result<T, ErroSock> {
        ler_json(self.chamar(self.prazo, &Pedido::get(rota))?)
    }

    fn obter_bytes(&self, rota: &str) -> Result<Vec<u8>, ErroSock> {
        conferir_status(self.chamar(self.prazo, &Pedido::get(rota))?)
    }

    fn postar<C: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        rota: &str,
        corpo: &C,
    ) -> Result<T, ErroSock> {
        self.postar_bytes(rota, JSON, &serde_json::to_vec(corpo)?)
    }

    fn postar_bytes<T: DeserializeOwned>(
        &self,
        rota: &str,
        tipo: &str,
        dados: &[u8],
    ) -> Result<T, ErroSock> {
        ler_json(self.chamar(self.prazo, &Pedido::post(rota, tipo, dados))?)
    }

    fn chamar(&self, prazo: Duration, pedido: &Pedido<'_>) -> Result<Resposta, ErroSock> {
        transporte::pedir(&self.conector, &self.relogio, self.espera, prazo, pedido)
    }
}

/// Quanto o serviço espera o WhatsApp aceitar o pedido: 3 min para mídia, que precisa subir
/// o arquivo antes, e 45 s para o resto. O cliente espera [`FOLGA_ENVIO`] a mais.
pub fn prazo_envio(pedido: &PedidoEnvio) -> Duration {
    match pedido.tipo.as_str() {
        "imagem" | "video" | "audio" | "documento" => PRAZO_ENVIO_MIDIA,
        _ => PRAZO_ENVIO,
    }
}

/// Codifica um componente de rota ou de query (JID, busca, nome, legenda): só letras, dígitos
/// e `-_.~` ficam como estão; o resto vira `%XX` de cada byte UTF-8.
pub fn codificar(componente: &str) -> String {
    let mut saida = String::with_capacity(componente.len());
    for byte in componente.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                saida.push(char::from(byte));
            }
            _ => saida.push_str(&format!("%{byte:02X}")),
        }
    }
    saida
}

fn corpo_conversa(conversa: &str) -> CorpoConversa {
    CorpoConversa {
        conversa: conversa.to_owned(),
    }
}

/// Falha do envio: só a recusa antes de o pedido sair ([`ErroSock::ServicoFora`]) e a recusa
/// do pedido pelo serviço (4xx, fora o 409) provam que a mensagem não saiu. O 5xx fica incerto:
/// o serviço responde 502 também quando o prazo do envio vence com a mensagem talvez já
/// enviada. O 409 também: é a resposta da interação quando a decisão pode ter saído.
fn incerto(erro: ErroSock) -> ErroSock {
    match erro {
        ErroSock::ServicoFora { .. } => erro,
        ErroSock::Servidor { status, .. } if (400..500).contains(&status) && status != 409 => erro,
        _ => ErroSock::EnvioIncerto(Box::new(erro)),
    }
}

fn ler_json<T: DeserializeOwned>(resposta: Resposta) -> Result<T, ErroSock> {
    Ok(serde_json::from_slice(&conferir_status(resposta)?)?)
}

/// Devolve o corpo da resposta 2xx; as outras viram [`ErroSock::Servidor`].
pub(crate) fn conferir_status(resposta: Resposta) -> Result<Vec<u8>, ErroSock> {
    if (200..300).contains(&resposta.status) {
        return Ok(resposta.corpo);
    }
    Err(ErroSock::Servidor {
        status: resposta.status,
        erro: mensagem_de_erro(&resposta),
    })
}

/// Texto do `{"erro": ...}` do corpo; sem esse JSON, o corpo cru, ou o status quando ele vem
/// vazio.
fn mensagem_de_erro(resposta: &Resposta) -> String {
    if let Ok(corpo) = serde_json::from_slice::<zap_api::Erro>(&resposta.corpo)
        && !corpo.erro.is_empty()
    {
        return corpo.erro;
    }
    let cru = String::from_utf8_lossy(&resposta.corpo).trim().to_owned();
    if cru.is_empty() {
        format!("HTTP {}", resposta.status)
    } else {
        cru
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::falsos::{Comportamento, ConectorFalso, Passo, RelogioFalso, resposta, resposta_ok};

    fn nucleo(relogio: &RelogioFalso, roteiro: Vec<Passo>) -> Nucleo<ConectorFalso, RelogioFalso> {
        Nucleo {
            conector: ConectorFalso::new(relogio, roteiro),
            relogio: relogio.clone(),
            espera: Duration::ZERO,
            prazo: PRAZO_PADRAO,
        }
    }

    fn pedido(tipo: &str) -> PedidoEnvio {
        PedidoEnvio {
            para: "g1@g.us".to_owned(),
            texto: "oi".to_owned(),
            tipo: tipo.to_owned(),
            ..PedidoEnvio::default()
        }
    }

    #[test]
    fn prazo_do_envio_e_o_do_go() {
        for tipo in ["", "texto", "enquete"] {
            assert_eq!(
                prazo_envio(&pedido(tipo)),
                Duration::from_secs(45),
                "{tipo}"
            );
        }
        for tipo in ["imagem", "video", "audio", "documento"] {
            assert_eq!(
                prazo_envio(&pedido(tipo)),
                Duration::from_secs(180),
                "{tipo}"
            );
        }
    }

    #[test]
    fn envio_de_texto_espera_60_s_e_o_atraso_fica_incerto() {
        let relogio = RelogioFalso::default();
        let n = nucleo(&relogio, vec![Ok((Vec::new(), Comportamento::Travado))]);
        let erro = n.enviar(&pedido("texto")).unwrap_err();
        assert!(
            matches!(&erro, ErroSock::EnvioIncerto(origem)
                if matches!(**origem, ErroSock::Prazo { prazo } if prazo == Duration::from_secs(60))),
            "{erro:?}"
        );
        assert!(
            erro.to_string().contains("não repita automaticamente"),
            "{erro}"
        );
        assert_eq!(n.conector.prazos()[0], Some(Duration::from_secs(60)));
    }

    #[test]
    fn envio_de_midia_espera_195_s() {
        let relogio = RelogioFalso::default();
        let n = nucleo(&relogio, vec![Ok((Vec::new(), Comportamento::Travado))]);
        n.enviar(&pedido("imagem")).unwrap_err();
        assert_eq!(n.conector.prazos()[0], Some(Duration::from_secs(195)));
    }

    #[test]
    fn envio_vai_inteiro_e_le_a_resposta() {
        let relogio = RelogioFalso::default();
        let n = nucleo(
            &relogio,
            vec![Ok((
                resposta_ok(r#"{"id":"ID123","em":"2023-11-14T19:13:20-03:00"}"#),
                Comportamento::Normal,
            ))],
        );
        let mut p = pedido("texto");
        p.texto = "Olá, \"mundo\"!\nSegunda linha com ação e 'aspas'.\n\tfim".to_owned();
        let r = n.enviar(&p).unwrap();
        assert_eq!(r.id, "ID123");
        assert_eq!(r.em, "2023-11-14T19:13:20-03:00");
        let escrito = n.conector.escrito();
        assert!(
            escrito.starts_with("POST /enviar HTTP/1.1\r\n"),
            "{escrito}"
        );
        assert!(
            escrito.ends_with(&serde_json::to_string(&p).unwrap()),
            "{escrito}"
        );
    }

    #[test]
    fn envio_com_5xx_fica_incerto_e_com_4xx_fica_certo() {
        let relogio = RelogioFalso::default();
        let n = nucleo(
            &relogio,
            vec![
                Ok((
                    resposta(502, r#"{"erro":"context deadline exceeded"}"#),
                    Comportamento::Normal,
                )),
                Ok((
                    resposta(400, r#"{"erro":"pedido de envio inválido"}"#),
                    Comportamento::Normal,
                )),
            ],
        );
        let erro = n.enviar(&pedido("texto")).unwrap_err();
        assert!(
            matches!(&erro, ErroSock::EnvioIncerto(origem)
                if matches!(&**origem, ErroSock::Servidor { status: 502, erro } if erro == "context deadline exceeded")),
            "{erro:?}"
        );
        let erro = n.enviar(&pedido("texto")).unwrap_err();
        assert!(
            matches!(&erro, ErroSock::Servidor { status: 400, erro } if erro == "pedido de envio inválido"),
            "{erro:?}"
        );
        assert_eq!(erro.to_string(), "pedido de envio inválido");
    }

    #[test]
    fn interacao_com_409_fica_incerta() {
        let relogio = RelogioFalso::default();
        let n = nucleo(
            &relogio,
            vec![Ok((
                resposta(
                    409,
                    r#"{"erro":"Decisão encerrada ou envio não confirmado. Não reenvie automaticamente."}"#,
                ),
                Comportamento::Normal,
            ))],
        );
        let erro = n.enviar(&pedido("texto")).unwrap_err();
        assert!(
            matches!(&erro, ErroSock::EnvioIncerto(origem)
                if matches!(&**origem, ErroSock::Servidor { status: 409, .. })),
            "{erro:?}"
        );
    }

    #[test]
    fn midia_vai_com_a_query_codificada_e_espera_195_s() {
        let relogio = RelogioFalso::default();
        let n = nucleo(&relogio, vec![Ok((Vec::new(), Comportamento::Travado))]);
        let envio = EnvioMidia {
            conversa: "123@g.us",
            tipo: "imagem",
            mime: "image/png",
            nome: "foto da praia.png",
            legenda: "olá & até",
            cita_id: "ABC",
            dados: b"\x89PNG",
        };
        let erro = n.enviar_midia::<RespostaOk>(&envio).unwrap_err();
        assert!(
            matches!(&erro, ErroSock::EnvioIncerto(origem)
                if matches!(**origem, ErroSock::Prazo { prazo } if prazo == Duration::from_secs(195))),
            "{erro:?}"
        );
        assert_eq!(n.conector.prazos()[0], Some(Duration::from_secs(195)));
        let escrito = n.conector.escrito();
        assert!(
            escrito.starts_with(
                "POST /api/conversas/123%40g.us/midia?tipo=imagem&mime=image%2Fpng&nome=foto%20da%20praia.png&legenda=ol%C3%A1%20%26%20at%C3%A9&citaId=ABC HTTP/1.1\r\n"
            ),
            "{escrito}"
        );
        assert!(escrito.contains("Content-Type: image/png\r\n"), "{escrito}");
    }

    #[test]
    fn rota_de_envio_espera_o_prazo_mais_a_folga_e_5xx_fica_incerto() {
        let relogio = RelogioFalso::default();
        let n = nucleo(
            &relogio,
            vec![
                Ok((Vec::new(), Comportamento::Travado)),
                Ok((resposta(502, r#"{"erro":"falhou"}"#), Comportamento::Normal)),
            ],
        );
        let corpo = serde_json::json!({"texto": "oi"});
        let erro = n
            .postar_envio::<_, RespostaOk>("/api/conversas/1%40g.us/mensagens", &corpo, PRAZO_ENVIO)
            .unwrap_err();
        assert!(
            matches!(&erro, ErroSock::EnvioIncerto(origem) if matches!(**origem, ErroSock::Prazo { .. })),
            "{erro:?}"
        );
        assert_eq!(n.conector.prazos()[0], Some(Duration::from_secs(60)));
        let erro = n
            .postar_envio::<_, RespostaOk>("/api/conversas/1%40g.us/enquete", &corpo, PRAZO_ENVIO)
            .unwrap_err();
        assert!(matches!(&erro, ErroSock::EnvioIncerto(_)), "{erro:?}");
    }

    #[test]
    fn postar_comum_nunca_fica_incerto() {
        let relogio = RelogioFalso::default();
        let n = nucleo(
            &relogio,
            vec![
                Ok((resposta(502, r#"{"erro":"falhou"}"#), Comportamento::Normal)),
                Ok((Vec::new(), Comportamento::Travado)),
            ],
        );
        let erro = n
            .postar::<_, RespostaOk>("/lida", &CorpoConversa::default())
            .unwrap_err();
        assert!(
            matches!(erro, ErroSock::Servidor { status: 502, .. }),
            "{erro:?}"
        );
        let erro = n
            .postar_bytes::<RespostaOk>("/api/perfil/foto", "image/png", b"x")
            .unwrap_err();
        assert!(matches!(erro, ErroSock::Prazo { .. }), "{erro:?}");
    }

    #[test]
    fn servico_fora_no_envio_nao_fica_incerto() {
        let relogio = RelogioFalso::default();
        let erro = nucleo(&relogio, vec![])
            .enviar(&pedido("texto"))
            .unwrap_err();
        assert!(matches!(erro, ErroSock::ServicoFora { .. }), "{erro:?}");
    }

    #[test]
    fn erro_sem_json_usa_o_corpo_ou_o_status() {
        let relogio = RelogioFalso::default();
        let n = nucleo(
            &relogio,
            vec![
                Ok((
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 19\r\n\r\n404 page not found\n"
                        .to_vec(),
                    Comportamento::Normal,
                )),
                Ok((
                    b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\n\r\n".to_vec(),
                    Comportamento::Normal,
                )),
            ],
        );
        let erro = n.obter::<RespostaOk>("/x").unwrap_err();
        assert!(
            matches!(&erro, ErroSock::Servidor { status: 404, erro } if erro == "404 page not found"),
            "{erro:?}"
        );
        let erro = n.obter_bytes("/y").unwrap_err();
        assert_eq!(erro.to_string(), "HTTP 413");
    }

    #[test]
    fn consulta_usa_o_prazo_padrao_de_60_s() {
        let relogio = RelogioFalso::default();
        let n = nucleo(&relogio, vec![Ok((Vec::new(), Comportamento::Travado))]);
        let erro = n.obter::<StatusConexao>("/status").unwrap_err();
        assert!(
            matches!(erro, ErroSock::Prazo { prazo } if prazo == Duration::from_secs(60)),
            "{erro:?}"
        );
    }

    #[test]
    fn codifica_a_busca_na_query() {
        assert_eq!(codificar("ana maria"), "ana%20maria");
        assert_eq!(codificar("olá@g.us"), "ol%C3%A1%40g.us");
    }
}
