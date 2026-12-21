//! Lotes de histórico e os pares `@lid` e telefone que vêm neles.

use wacore_binary::Server;
use waproto::whatsapp::history_sync::HistorySyncType;

use zap_api::{Contato, Evento, SoJid};
use zap_historico::{Conversa, tipo_do_jid};
use zap_motor_contrato::{ConversaHistorico, LoteHistorico, MensagemRecebida, NomeHistorico};

use crate::erro::ErroServico;
use crate::gravador::{Gravador, travar};

impl Gravador {
    /// Grava um lote de histórico: os pares `@lid` e telefone do lote, os nomes, as conversas
    /// com as mensagens, os votos e as estrelas que vêm junto. Lote `ON_DEMAND` avisa a página
    /// de cada conversa, que espera para buscar as mensagens antigas.
    ///
    /// Uma falha não derruba o lote: a conversa que falha fica de fora e as seguintes são
    /// gravadas, e o voto ou a estrela que falha fica de fora sem derrubar a conversa. Cada falha
    /// vai para o log, e o total delas também.
    ///
    /// Os votos e a estrela vão para a conversa unificada (a do telefone, quando a conversa veio
    /// pelo `@lid`), onde a enquete e a mensagem foram gravadas. Na conversa do evento, os votos
    /// se perderiam nas conversas `@lid`.
    pub(super) async fn gravar_historico(&self, lote: LoteHistorico) {
        let conversas = lote.conversas.len();
        let (mensagens, falhas) = self.aplicar_historico(lote).await;
        if falhas == 0 {
            log::info!("lote de histórico gravado: {conversas} conversas, {mensagens} mensagens");
        } else {
            log::warn!(
                "lote de histórico gravado com {falhas} falhas: {conversas} conversas, \
                 {mensagens} mensagens"
            );
        }
        self.nucleo.lotes.send_modify(|lotes| lotes.chegou());
        self.publicar(Evento::Automacao);
    }

    /// Aplica o lote e devolve as mensagens gravadas e o número de falhas.
    async fn aplicar_historico(&self, lote: LoteHistorico) -> (usize, usize) {
        // O motor grava o par no banco da sessão em paralelo ao evento: consultar só o motor
        // perderia números deste mesmo lote.
        {
            let mut lids = travar(&self.nucleo.lids);
            for par in &lote.pares_lid {
                if par.lid.server == Server::Lid && par.telefone.server == Server::Pn {
                    lids.insert(
                        par.lid.to_non_ad().to_string(),
                        par.telefone.user.to_string(),
                    );
                }
            }
        }
        let mut falhas = 0;
        if let Err(erro) = self.gravar_nomes(&lote.nomes).await {
            log::warn!("erro ao gravar os nomes do lote de histórico: {erro}");
            falhas += 1;
        }
        let sob_demanda = lote.tipo == HistorySyncType::ON_DEMAND;
        let mut total = 0;
        for conversa in lote.conversas {
            let origem = conversa.jid.to_string();
            match self.gravar_conversa_historica(conversa).await {
                Ok((jid, mensagens, falhas_da_conversa)) => {
                    total += mensagens;
                    falhas += falhas_da_conversa;
                    if sob_demanda {
                        self.publicar(Evento::Antigas(SoJid { jid }));
                    }
                }
                Err(erro) => {
                    log::warn!("erro ao gravar a conversa {origem} do histórico: {erro}");
                    falhas += 1;
                }
            }
        }
        (total, falhas)
    }

    async fn gravar_nomes(&self, nomes: &[NomeHistorico]) -> Result<(), ErroServico> {
        let mut contatos = Vec::with_capacity(nomes.len());
        for nome in nomes {
            let jid = nome.jid.to_non_ad();
            contatos.push(Contato {
                jid: jid.to_string(),
                numero: self.numero(&jid, None).await,
                nome: nome.nome.clone(),
                ..Default::default()
            });
        }
        self.servico()
            .banco()
            .usar(move |h| {
                for contato in &contatos {
                    h.salvar_contato(contato, false)?;
                }
                Ok(())
            })
            .await
    }

    /// Grava uma conversa do lote com as mensagens e devolve o JID unificado, as mensagens do
    /// lote e as falhas de votos e estrelas.
    async fn gravar_conversa_historica(
        &self,
        conversa: ConversaHistorico,
    ) -> Result<(String, usize, usize), ErroServico> {
        let nome = if conversa.jid.server == Server::Group {
            [&conversa.nome, &conversa.nome_exibicao]
                .into_iter()
                .flatten()
                .find(|n| !n.is_empty())
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let jid = self.conversa_direta(&conversa.jid, None).await?.to_string();
        let gravada = Conversa {
            tipo: tipo_do_jid(&jid).to_owned(),
            jid: jid.clone(),
            nome,
            numero: String::new(),
        };
        self.servico()
            .banco()
            .usar(move |h| h.salvar_conversa(&gravada))
            .await?;
        let recebidas: Vec<MensagemRecebida> = conversa
            .mensagens
            .iter()
            .map(|m| m.mensagem.clone())
            .collect();
        self.gravar_mensagens(&recebidas, true).await?;
        // Numa conta recém-conectada nada está lido: o celular diz quantas faltam ler.
        let ate = conversa.mensagens.iter().map(|m| m.mensagem.info.em).max();
        if let (Some(nao_lidas), Some(ate)) = (conversa.nao_lidas, ate) {
            let c = jid.clone();
            self.servico()
                .banco()
                .usar(move |h| h.ler_pelo_celular(&c, nao_lidas, ate))
                .await?;
        }
        let mut falhas = 0;
        for mensagem in &conversa.mensagens {
            let id = &mensagem.mensagem.info.id;
            if let Err(erro) = self.votos_do_historico(&jid, id, &mensagem.votos).await {
                log::warn!("erro ao gravar os votos da enquete {id} do histórico: {erro}");
                falhas += 1;
            }
            // A estrela marcada no celular vem junto da mensagem.
            if mensagem.estrelada {
                let (c, i) = (jid.clone(), id.clone());
                if let Err(erro) = self
                    .servico()
                    .banco()
                    .usar(move |h| h.definir_mensagem_favorita(&c, &i, true))
                    .await
                {
                    log::warn!("erro ao marcar favorita a mensagem {id} do histórico: {erro}");
                    falhas += 1;
                }
            }
        }
        Ok((jid, conversa.mensagens.len(), falhas))
    }
}
