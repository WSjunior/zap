//! Conversa direta pelo `@lid` unificada no telefone.

use wacore_binary::{Jid, Server};

use crate::erro::ErroServico;
use crate::gravador::{Gravador, travar};

impl Gravador {
    /// A conversa direta pelo `@lid` vai para a do telefone: o WhatsApp passou a endereçar
    /// conversas diretas pelo `@lid`, e sem isso a mesma pessoa aparece duas vezes.
    /// `alternativo` é o endereço alternativo do evento (o telefone, quando vem).
    pub(super) async fn conversa_direta(
        &self,
        chat: &Jid,
        alternativo: Option<&Jid>,
    ) -> Result<Jid, ErroServico> {
        let chat = chat.to_non_ad();
        if chat.server != Server::Lid {
            return Ok(chat);
        }
        let mut numero = self.numero(&chat, alternativo).await;
        if numero.is_empty() {
            let lid = chat.to_string();
            numero = self
                .servico()
                .banco()
                .usar(move |h| Ok(h.numero_do_lid(&lid)))
                .await?;
        }
        if numero.is_empty() {
            Ok(chat)
        } else {
            Ok(Jid::pn(numero))
        }
    }

    /// O telefone do JID: o próprio usuário quando é telefone; para `@lid`, o mapa dos lotes de
    /// histórico, depois o endereço alternativo e por fim o par que o motor conhece. Vazio quando
    /// ninguém sabe.
    pub(super) async fn numero(&self, jid: &Jid, alternativo: Option<&Jid>) -> String {
        match jid.server {
            Server::Pn => jid.user.to_string(),
            Server::Lid => {
                let do_lote = travar(&self.nucleo.lids)
                    .get(&jid.to_non_ad().to_string())
                    .cloned();
                if let Some(numero) = do_lote {
                    return numero;
                }
                if let Some(alternativo) = alternativo.filter(|a| a.server == Server::Pn) {
                    return alternativo.user.to_string();
                }
                match self.servico().motor().par_lid(&jid.to_non_ad()).await {
                    Ok(Some(par)) if par.telefone.server == Server::Pn => {
                        par.telefone.user.to_string()
                    }
                    Ok(_) => String::new(),
                    Err(erro) => {
                        log::debug!("par @lid de {jid} indisponível: {erro}");
                        String::new()
                    }
                }
            }
            _ => String::new(),
        }
    }

    /// A linha do histórico para um JID de app state, que costuma vir com o telefone enquanto as
    /// mensagens da mesma conversa vêm com o `@lid` (ou o contrário).
    pub(super) async fn conversa_de(&self, jid: &Jid) -> Result<String, ErroServico> {
        let jid = jid.to_non_ad();
        let mut candidatos = vec![jid.to_string()];
        match jid.server {
            Server::Lid => {
                let numero = self.numero(&jid, None).await;
                if !numero.is_empty() {
                    candidatos.push(Jid::pn(numero).to_string());
                }
            }
            Server::Pn => {
                if let Some(lid) = self.lid_do_telefone(&jid).await {
                    candidatos.push(lid.to_string());
                }
            }
            _ => {}
        }
        self.servico()
            .banco()
            .usar(move |h| {
                let candidatos: Vec<&str> = candidatos.iter().map(String::as_str).collect();
                Ok(h.resolver_conversa(&candidatos))
            })
            .await
    }

    /// O `@lid` que o motor conhece para o telefone.
    async fn lid_do_telefone(&self, telefone: &Jid) -> Option<Jid> {
        match self.servico().motor().par_lid(telefone).await {
            Ok(Some(par)) if par.lid.server == Server::Lid => Some(par.lid.to_non_ad()),
            Ok(_) => None,
            Err(erro) => {
                log::debug!("par @lid de {telefone} indisponível: {erro}");
                None
            }
        }
    }
}
