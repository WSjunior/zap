//! Notificações do desktop por D-Bus: uma por conversa, com as ações "Abrir" (`default`) e
//! "Marcar como lida" (`lida`), e a da chamada que toca, residente, com "Recusar" (`recusar`) e
//! "Atender" (`atender`).
//!
//! O pedido (`Notify`) e o mapa entre notificação e conversa são puros e testados aqui; a
//! conversa com o servidor de notificações fica no [`Notificador`], fino, sobre o `zbus`.

use std::collections::HashMap;
use std::sync::mpsc::Sender;

use futures_util::StreamExt;
use tokio::sync::mpsc::UnboundedReceiver;
use zbus::zvariant::Value;

use crate::nucleo::Entrada;

const SERVICO: &str = "org.freedesktop.Notifications";
const CAMINHO: &str = "/org/freedesktop/Notifications";

/// Chave da ação do clique no corpo da notificação.
pub(crate) const ACAO_ABRIR: &str = "default";
/// Chave da ação "Marcar como lida".
pub(crate) const ACAO_LIDA: &str = "lida";
/// Chave da ação "Atender" da chamada.
pub(crate) const ACAO_ATENDER: &str = "atender";
/// Chave da ação "Recusar" da chamada.
pub(crate) const ACAO_RECUSAR: &str = "recusar";
/// Corpo da notificação da chamada de voz: o tray é o da conta pessoal.
pub(crate) const CORPO_CHAMADA: &str = "Chamada de voz · conta pessoal";
/// Corpo da notificação da chamada de vídeo.
pub(crate) const CORPO_CHAMADA_VIDEO: &str = "Chamada de vídeo · conta pessoal";
/// Urgência `critical` da especificação: a notificação fica até sair.
const URGENCIA_CRITICA: u8 = 2;

/// Uma notificação a mostrar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Aviso {
    pub(crate) conversa: String,
    pub(crate) titulo: String,
    pub(crate) corpo: String,
    /// Inclui o botão "Marcar como lida" (fora do modo anônimo).
    pub(crate) com_lida: bool,
    /// O ID da chamada que toca: a notificação é a da chamada, não a da conversa.
    pub(crate) chamada: Option<String>,
}

/// O clique numa notificação: [`ACAO_ABRIR`] ou [`ACAO_LIDA`]; na da chamada, [`ACAO_ABRIR`],
/// [`ACAO_ATENDER`] ou [`ACAO_RECUSAR`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Acao {
    pub(crate) conversa: String,
    pub(crate) chave: String,
    pub(crate) chamada: Option<String>,
}

/// Os argumentos do `org.freedesktop.Notifications.Notify`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PedidoNotify {
    pub(crate) app: &'static str,
    /// Notificação substituída (`0` = nova).
    pub(crate) substitui: u32,
    pub(crate) icone: String,
    pub(crate) titulo: String,
    pub(crate) corpo: String,
    pub(crate) acoes: Vec<&'static str>,
    pub(crate) categoria: &'static str,
    pub(crate) entrada_desktop: &'static str,
    /// A dica `urgency`; sem ela, a normal.
    pub(crate) urgencia: Option<u8>,
    /// `-1`: o servidor decide quanto tempo a notificação fica; `0`: fica até sair.
    pub(crate) prazo: i32,
}

/// O que o laço pede às notificações.
#[derive(Debug)]
pub(crate) enum ComandoAviso {
    Notificar(Aviso),
    /// Tira a notificação da conversa (foi lida em outro lugar).
    Fechar(String),
    /// Tira a notificação da chamada (parou de tocar).
    FecharChamada(String),
}

/// Fala com o servidor de notificações do desktop (o do end-4) pela sessão do D-Bus.
pub(crate) struct Notificador {
    proxy: zbus::Proxy<'static>,
    icone: String,
    registro: Registro,
}

impl Notificador {
    /// Liga ao servidor de notificações da sessão.
    pub(crate) async fn conectar(icone: String) -> zbus::Result<Self> {
        let conexao = zbus::Connection::session().await?;
        let proxy = zbus::Proxy::new(&conexao, SERVICO, CAMINHO, SERVICO).await?;
        Ok(Self {
            proxy,
            icone,
            registro: Registro::default(),
        })
    }

    /// Atende os comandos do laço e os cliques nas notificações até o canal de comandos
    /// fechar; cada clique de uma conversa vira [`Entrada::Acao`].
    pub(crate) async fn atender(
        mut self,
        mut comandos: UnboundedReceiver<ComandoAviso>,
        entradas: Sender<Entrada>,
    ) -> zbus::Result<()> {
        let mut invocadas = self.proxy.receive_signal("ActionInvoked").await?;
        let mut fechadas = self.proxy.receive_signal("NotificationClosed").await?;
        loop {
            tokio::select! {
                comando = comandos.recv() => match comando {
                    Some(ComandoAviso::Notificar(aviso)) => self.notificar(&aviso).await,
                    Some(ComandoAviso::Fechar(conversa)) => self.fechar(&conversa).await,
                    Some(ComandoAviso::FecharChamada(id)) => {
                        self.fechar(&alvo_chamada(&id)).await;
                    }
                    None => return Ok(()),
                },
                Some(sinal) = invocadas.next() => {
                    if let Ok((id, chave)) = sinal.body().deserialize::<(u32, String)>()
                        && let Some(acao) = self.registro.acao(id, &chave)
                    {
                        // O laço já saiu: o tray está fechando.
                        let _ = entradas.send(Entrada::Acao(acao));
                    }
                }
                Some(sinal) = fechadas.next() => {
                    if let Ok((id, _motivo)) = sinal.body().deserialize::<(u32, u32)>() {
                        self.registro.fechada(id);
                    }
                }
            }
        }
    }

    async fn notificar(&mut self, aviso: &Aviso) {
        let pedido = self.registro.pedido(aviso, &self.icone);
        let mut dicas = HashMap::from([
            ("category", Value::from(pedido.categoria)),
            ("desktop-entry", Value::from(pedido.entrada_desktop)),
        ]);
        if let Some(urgencia) = pedido.urgencia {
            dicas.insert("urgency", Value::from(urgencia));
        }
        let corpo = (
            pedido.app,
            pedido.substitui,
            pedido.icone.as_str(),
            pedido.titulo.as_str(),
            pedido.corpo.as_str(),
            pedido.acoes.as_slice(),
            dicas,
            pedido.prazo,
        );
        match self.proxy.call::<_, _, u32>("Notify", &corpo).await {
            Ok(id) => self.registro.gravar(aviso, id),
            Err(erro) => log::warn!("notificação falhou: {erro}"),
        }
    }

    /// Fecha a notificação do `alvo` (o JID da conversa ou o [`alvo`] da chamada).
    async fn fechar(&self, alvo: &str) {
        if let Some(id) = self.registro.id_de(alvo) {
            // A notificação pode já ter sumido, então a falha ao fechar é ignorada.
            let _ = self
                .proxy
                .call::<_, _, ()>("CloseNotification", &(id,))
                .await;
        }
    }
}

/// A chave de uma notificação no [`Registro`]: o JID da conversa, ou o ID da chamada que toca,
/// que tem notificação própria (a mensagem da chamada perdida não substitui a da chamada).
fn alvo(conversa: &str, chamada: Option<&str>) -> String {
    chamada.map_or_else(|| conversa.to_owned(), alvo_chamada)
}

/// O alvo da notificação da chamada `id`.
fn alvo_chamada(id: &str) -> String {
    format!("chamada/{id}")
}

/// De quem é uma notificação aberta.
#[derive(Debug, Clone)]
struct Origem {
    conversa: String,
    chamada: Option<String>,
}

impl Origem {
    fn alvo(&self) -> String {
        alvo(&self.conversa, self.chamada.as_deref())
    }
}

/// As notificações abertas, por alvo (conversa ou chamada) e por ID: mensagens em rajada
/// substituem a anterior da mesma conversa, e o clique devolve a conversa e a chamada.
#[derive(Debug, Default)]
pub(crate) struct Registro {
    por_alvo: HashMap<String, u32>,
    por_id: HashMap<u32, Origem>,
}

impl Registro {
    /// O pedido para mostrar o `aviso`, substituindo a notificação aberta do mesmo alvo.
    pub(crate) fn pedido(&self, aviso: &Aviso, icone: &str) -> PedidoNotify {
        let substitui = self
            .id_de(&alvo(&aviso.conversa, aviso.chamada.as_deref()))
            .unwrap_or(0);
        let mut pedido = PedidoNotify {
            app: "zap",
            substitui,
            icone: icone.to_owned(),
            titulo: aviso.titulo.clone(),
            corpo: escapar_marcacao(&aviso.corpo),
            acoes: vec![ACAO_ABRIR, "Abrir"],
            categoria: "im.received",
            entrada_desktop: "zap",
            urgencia: None,
            prazo: -1,
        };
        if aviso.chamada.is_some() {
            // Residente: só sai quando a chamada para de tocar ou pelo clique.
            pedido
                .acoes
                .extend([ACAO_RECUSAR, "Recusar", ACAO_ATENDER, "Atender"]);
            pedido.categoria = "x-zap.chamada";
            pedido.urgencia = Some(URGENCIA_CRITICA);
            pedido.prazo = 0;
        } else if aviso.com_lida {
            pedido.acoes.extend([ACAO_LIDA, "Marcar como lida"]);
        }
        pedido
    }

    /// Guarda o ID que o servidor deu à notificação do `aviso`.
    pub(crate) fn gravar(&mut self, aviso: &Aviso, id: u32) {
        let origem = Origem {
            conversa: aviso.conversa.clone(),
            chamada: aviso.chamada.clone(),
        };
        self.por_alvo.insert(origem.alvo(), id);
        self.por_id.insert(id, origem);
    }

    /// O clique na notificação `id`, se ela é do zap.
    pub(crate) fn acao(&self, id: u32, chave: &str) -> Option<Acao> {
        self.por_id.get(&id).map(|origem| Acao {
            conversa: origem.conversa.clone(),
            chave: chave.to_owned(),
            chamada: origem.chamada.clone(),
        })
    }

    /// Esquece a notificação fechada.
    pub(crate) fn fechada(&mut self, id: u32) {
        if let Some(origem) = self.por_id.remove(&id) {
            let alvo = origem.alvo();
            if self.por_alvo.get(&alvo) == Some(&id) {
                self.por_alvo.remove(&alvo);
            }
        }
    }

    /// O ID da notificação aberta do `alvo`: o JID da conversa ou o [`alvo`] da chamada.
    pub(crate) fn id_de(&self, alvo: &str) -> Option<u32> {
        self.por_alvo.get(alvo).copied()
    }
}

/// Escapa `&`, `<` e `>`: alguns servidores interpretam marcação no corpo (`body-markup`).
fn escapar_marcacao(texto: &str) -> String {
    let mut escapado = String::with_capacity(texto.len());
    for c in texto.chars() {
        match c {
            '&' => escapado.push_str("&amp;"),
            '<' => escapado.push_str("&lt;"),
            '>' => escapado.push_str("&gt;"),
            _ => escapado.push(c),
        }
    }
    escapado
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aviso(conversa: &str, com_lida: bool) -> Aviso {
        Aviso {
            conversa: conversa.to_owned(),
            titulo: "Futebol".to_owned(),
            corpo: "Marcos: <b>gol</b> & festa".to_owned(),
            com_lida,
            chamada: None,
        }
    }

    fn aviso_de_chamada(id: &str) -> Aviso {
        Aviso {
            conversa: "a@s.whatsapp.net".to_owned(),
            titulo: "Ana".to_owned(),
            corpo: CORPO_CHAMADA.to_owned(),
            com_lida: false,
            chamada: Some(id.to_owned()),
        }
    }

    #[test]
    fn pedido_tem_os_campos_do_go() {
        let registro = Registro::default();
        assert_eq!(
            registro.pedido(&aviso("g@g.us", true), "/dados/icone.png"),
            PedidoNotify {
                app: "zap",
                substitui: 0,
                icone: "/dados/icone.png".to_owned(),
                titulo: "Futebol".to_owned(),
                corpo: "Marcos: &lt;b&gt;gol&lt;/b&gt; &amp; festa".to_owned(),
                acoes: vec!["default", "Abrir", "lida", "Marcar como lida"],
                categoria: "im.received",
                entrada_desktop: "zap",
                urgencia: None,
                prazo: -1,
            }
        );
    }

    #[test]
    fn modo_anonimo_nao_oferece_marcar_como_lida() {
        let pedido = Registro::default().pedido(&aviso("g@g.us", false), "i.png");
        assert_eq!(pedido.acoes, ["default", "Abrir"]);
    }

    #[test]
    fn rajada_da_mesma_conversa_substitui_a_notificacao() {
        let mut registro = Registro::default();
        registro.gravar(&aviso("g@g.us", true), 7);
        assert_eq!(registro.pedido(&aviso("g@g.us", true), "i").substitui, 7);
        assert_eq!(
            registro
                .pedido(&aviso("outra@s.whatsapp.net", true), "i")
                .substitui,
            0
        );
        assert_eq!(registro.id_de("g@g.us"), Some(7));
    }

    #[test]
    fn clique_devolve_a_conversa() {
        let mut registro = Registro::default();
        registro.gravar(&aviso("g@g.us", true), 7);
        assert_eq!(
            registro.acao(7, "lida"),
            Some(Acao {
                conversa: "g@g.us".to_owned(),
                chave: "lida".to_owned(),
                chamada: None,
            })
        );
        assert_eq!(
            registro.acao(8, "default"),
            None,
            "notificação de outro programa"
        );
    }

    #[test]
    fn notificacao_fechada_e_esquecida() {
        let mut registro = Registro::default();
        registro.gravar(&aviso("g@g.us", true), 7);
        registro.gravar(&aviso("g@g.us", true), 9);
        registro.fechada(7);
        assert_eq!(registro.id_de("g@g.us"), Some(9), "a mais nova continua");
        assert_eq!(registro.acao(7, "default"), None);
        registro.fechada(9);
        assert_eq!(registro.id_de("g@g.us"), None);
    }

    #[test]
    fn aviso_chamada_residente_com_recusar_e_atender() {
        let pedido = Registro::default().pedido(&aviso_de_chamada("C1"), "i.png");
        assert_eq!(
            pedido.acoes,
            [
                "default", "Abrir", "recusar", "Recusar", "atender", "Atender"
            ]
        );
        assert_eq!(pedido.urgencia, Some(2), "urgency=critical");
        assert_eq!(pedido.prazo, 0, "fica até a chamada parar de tocar");
        assert_eq!(
            (pedido.titulo.as_str(), pedido.corpo.as_str()),
            ("Ana", "Chamada de voz · conta pessoal")
        );
    }

    #[test]
    fn aviso_chamada_tem_notificacao_propria() {
        let mut registro = Registro::default();
        registro.gravar(&aviso("a@s.whatsapp.net", true), 7);
        assert_eq!(
            registro.pedido(&aviso_de_chamada("C1"), "i").substitui,
            0,
            "não substitui a mensagem da conversa"
        );
        registro.gravar(&aviso_de_chamada("C1"), 8);
        assert_eq!(registro.id_de("a@s.whatsapp.net"), Some(7));
        assert_eq!(registro.id_de(&alvo_chamada("C1")), Some(8));
        assert_eq!(
            registro.acao(8, "atender"),
            Some(Acao {
                conversa: "a@s.whatsapp.net".to_owned(),
                chave: "atender".to_owned(),
                chamada: Some("C1".to_owned()),
            })
        );
        registro.fechada(8);
        assert_eq!(registro.id_de(&alvo_chamada("C1")), None);
        assert_eq!(registro.id_de("a@s.whatsapp.net"), Some(7));
    }
}
