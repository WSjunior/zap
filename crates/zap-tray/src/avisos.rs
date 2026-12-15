//! Notificações do desktop por D-Bus: uma por conversa, com as ações "Abrir" (`default`) e
//! "Marcar como lida" (`lida`).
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

/// Uma notificação a mostrar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Aviso {
    pub(crate) conversa: String,
    pub(crate) titulo: String,
    pub(crate) corpo: String,
    /// Inclui o botão "Marcar como lida" (fora do modo anônimo).
    pub(crate) com_lida: bool,
}

/// O clique numa notificação: [`ACAO_ABRIR`] ou [`ACAO_LIDA`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Acao {
    pub(crate) conversa: String,
    pub(crate) chave: String,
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
    /// `-1`: o servidor decide quanto tempo a notificação fica.
    pub(crate) prazo: i32,
}

/// O que o laço pede às notificações.
#[derive(Debug)]
pub(crate) enum ComandoAviso {
    Notificar(Aviso),
    /// Tira a notificação da conversa (foi lida em outro lugar).
    Fechar(String),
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
        let dicas = HashMap::from([
            ("category", Value::from(pedido.categoria)),
            ("desktop-entry", Value::from(pedido.entrada_desktop)),
        ]);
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
            Ok(id) => self.registro.gravar(&aviso.conversa, id),
            Err(erro) => log::warn!("notificação falhou: {erro}"),
        }
    }

    async fn fechar(&self, conversa: &str) {
        if let Some(id) = self.registro.id_de(conversa) {
            // A notificação pode já ter sumido, então a falha ao fechar é ignorada.
            let _ = self
                .proxy
                .call::<_, _, ()>("CloseNotification", &(id,))
                .await;
        }
    }
}

/// As notificações abertas, por conversa e por ID: mensagens em rajada substituem a anterior da
/// mesma conversa, e o clique devolve a conversa.
#[derive(Debug, Default)]
pub(crate) struct Registro {
    por_conversa: HashMap<String, u32>,
    por_id: HashMap<u32, String>,
}

impl Registro {
    /// O pedido para mostrar o `aviso`, substituindo a notificação aberta da conversa.
    pub(crate) fn pedido(&self, aviso: &Aviso, icone: &str) -> PedidoNotify {
        let mut acoes = vec![ACAO_ABRIR, "Abrir"];
        if aviso.com_lida {
            acoes.extend([ACAO_LIDA, "Marcar como lida"]);
        }
        PedidoNotify {
            app: "zap",
            substitui: self.id_de(&aviso.conversa).unwrap_or(0),
            icone: icone.to_owned(),
            titulo: aviso.titulo.clone(),
            corpo: escapar_marcacao(&aviso.corpo),
            acoes,
            categoria: "im.received",
            entrada_desktop: "zap",
            prazo: -1,
        }
    }

    /// Guarda o ID que o servidor deu à notificação da conversa.
    pub(crate) fn gravar(&mut self, conversa: &str, id: u32) {
        self.por_conversa.insert(conversa.to_owned(), id);
        self.por_id.insert(id, conversa.to_owned());
    }

    /// O clique na notificação `id`, se ela é de uma conversa.
    pub(crate) fn acao(&self, id: u32, chave: &str) -> Option<Acao> {
        self.por_id.get(&id).map(|conversa| Acao {
            conversa: conversa.clone(),
            chave: chave.to_owned(),
        })
    }

    /// Esquece a notificação fechada.
    pub(crate) fn fechada(&mut self, id: u32) {
        if let Some(conversa) = self.por_id.remove(&id)
            && self.por_conversa.get(&conversa) == Some(&id)
        {
            self.por_conversa.remove(&conversa);
        }
    }

    /// O ID da notificação aberta da conversa.
    pub(crate) fn id_de(&self, conversa: &str) -> Option<u32> {
        self.por_conversa.get(conversa).copied()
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
        registro.gravar("g@g.us", 7);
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
        registro.gravar("g@g.us", 7);
        assert_eq!(
            registro.acao(7, "lida"),
            Some(Acao {
                conversa: "g@g.us".to_owned(),
                chave: "lida".to_owned(),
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
        registro.gravar("g@g.us", 7);
        registro.gravar("g@g.us", 9);
        registro.fechada(7);
        assert_eq!(registro.id_de("g@g.us"), Some(9), "a mais nova continua");
        assert_eq!(registro.acao(7, "default"), None);
        registro.fechada(9);
        assert_eq!(registro.id_de("g@g.us"), None);
    }
}
