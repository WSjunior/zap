//! Ações sobre a conversa: leitura, fixar, silenciar, presença, favoritas, limpar, apagar,
//! temporárias, bloqueio, número no WhatsApp e convite.

use std::collections::HashMap;

use wacore_binary::Jid;
use wacore_binary::jid::JidExt as _;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use waproto::whatsapp::sync_action_value::{SyncActionMessage, SyncActionMessageRange};

use zap_api::{InfoContato, MensagemUI};
use zap_historico::{ChaveMensagem, TIPO_CHAMADA};
use zap_motor_contrato::{EstadoConversa, RefMensagem, Silencio, TipoLeitura};

use super::erro::invalido;
use super::{Acoes, ErroAcao, parse_jid};

/// O WhatsApp permite fixar só 3 conversas.
const LIMITE_FIXADAS: i64 = 3;

/// As opções de mensagens temporárias do WhatsApp, em segundos (0 desliga).
const TEMPORIZADORES_VALIDOS: [i64; 4] = [0, 86_400, 604_800, 7_776_000];

/// Texto do erro de marcar como lida com o modo anônimo ligado.
pub(super) const MODO_ANONIMO_LIGADO: &str = "modo anônimo ligado: nada é marcado como lido";

/// A recusa das ações do WhatsApp sobre a linha de uma ligação.
pub(super) const SO_NESTE_APARELHO: &str = "a linha da ligação só existe neste aparelho";

impl Acoes {
    /// Manda os recibos de leitura das mensagens não lidas, agrupados por remetente como o
    /// WhatsApp exige em grupos, e, se a conversa estava marcada como não lida, desmarca pelo app
    /// state. A leitura local só avança até a mensagem mais recente cujo recibo saiu: uma que
    /// chegue durante os recibos continua não lida, e uma falha não esconde nada.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Conflito`] com o modo anônimo ligado; [`ErroAcao::Invalido`] com JID
    /// inválido; [`ErroAcao::SemConexao`]; [`ErroAcao::Motor`] com o último recibo ou app state
    /// que falhou; [`ErroAcao::Servico`] quando o histórico falha.
    pub async fn marcar_lida(&self, conversa: &str) -> Result<(), ErroAcao> {
        if self.modo_anonimo() {
            return Err(ErroAcao::Conflito(MODO_ANONIMO_LIGADO.to_owned()));
        }
        let jid = parse_jid(conversa)?;
        let c = conversa.to_owned();
        let (resumo, pendentes, chamadas_ate) = self
            .servico
            .banco()
            .ler(move |h| {
                Ok((
                    h.resumo_de(&c)?,
                    h.nao_lidas_de(&c)?,
                    h.chamada_nao_lida_ate(&c)?,
                ))
            })
            .await?;
        if pendentes.is_empty() && !resumo.marcada_nao_lida {
            // Só as linhas de chamada, que não existem no WhatsApp: lidas sem recibo.
            if chamadas_ate > 0 {
                let c = conversa.to_owned();
                self.aplicar_local(conversa, move |h| h.avancar_lida(&c, chamadas_ate))
                    .await?;
            }
            return Ok(());
        }
        self.garantir_conexao().await?;
        let mut falha = None;
        let mut lida_ate = 0;
        for (remetente, chaves) in por_remetente(pendentes) {
            let remetente = if jid.is_group() {
                remetente.parse::<Jid>().ok()
            } else {
                None
            };
            let ids: Vec<String> = chaves.iter().map(|k| k.id.clone()).collect();
            match self
                .motor()
                .marcar_lidas(&jid, remetente.as_ref(), &ids, TipoLeitura::Lida)
                .await
            {
                Ok(()) => lida_ate = chaves.iter().map(|k| k.em).fold(lida_ate, i64::max),
                Err(erro) => {
                    log::warn!("erro ao mandar recibo de leitura: {erro}");
                    falha = Some(erro);
                }
            }
        }
        if falha.is_none() {
            lida_ate = lida_ate.max(chamadas_ate);
        }
        if falha.is_none() && lida_ate > 0 {
            let c = conversa.to_owned();
            self.servico
                .banco()
                .usar(move |h| h.avancar_lida(&c, lida_ate))
                .await?;
        }
        if resumo.marcada_nao_lida && falha.is_none() {
            let intervalo = self.intervalo_da_ultima(&jid).await;
            match self
                .motor()
                .marcar_conversa_lida(&jid, true, Some(intervalo))
                .await
            {
                Ok(()) => {
                    let c = conversa.to_owned();
                    self.servico
                        .banco()
                        .usar(move |h| h.marcar_lida_ate(&c, lida_ate))
                        .await?;
                }
                Err(erro) => {
                    log::warn!("erro ao desmarcar não lida: {erro}");
                    falha = Some(erro);
                }
            }
        }
        self.servico.publicar_conversa(conversa);
        match falha {
            Some(erro) => Err(ErroAcao::from(erro)),
            None => Ok(()),
        }
    }

    /// Marca a conversa como não lida pelo app state.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`], [`ErroAcao::SemConexao`], [`ErroAcao::Motor`] e
    /// [`ErroAcao::Servico`].
    pub async fn marcar_nao_lida(&self, conversa: &str) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?;
        let intervalo = self.intervalo_da_ultima(&jid).await;
        self.garantir_conexao().await?;
        self.motor()
            .marcar_conversa_lida(&jid, false, Some(intervalo))
            .await?;
        let c = conversa.to_owned();
        self.aplicar_local(conversa, move |h| h.marcar_nao_lida(&c))
            .await
    }

    /// Arquiva ou desarquiva a conversa pelo app state.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`], [`ErroAcao::SemConexao`], [`ErroAcao::Motor`] e
    /// [`ErroAcao::Servico`].
    pub async fn arquivar(&self, conversa: &str, sim: bool) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?;
        let intervalo = self.intervalo_da_ultima(&jid).await;
        self.garantir_conexao().await?;
        self.motor()
            .arquivar_conversa(&jid, sim, Some(intervalo))
            .await?;
        let c = conversa.to_owned();
        self.aplicar_local(conversa, move |h| h.definir_arquivada(&c, sim))
            .await
    }

    /// Fixa ou solta a conversa; o WhatsApp permite só 3 fixadas.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Conflito`] acima do limite; [`ErroAcao::Invalido`], [`ErroAcao::SemConexao`],
    /// [`ErroAcao::Motor`] e [`ErroAcao::Servico`].
    pub async fn fixar(&self, conversa: &str, sim: bool) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?;
        if sim {
            let fixadas = self.servico.banco().ler(|h| h.contar_fixadas()).await?;
            if fixadas >= LIMITE_FIXADAS {
                return Err(ErroAcao::Conflito(
                    "só é possível fixar 3 conversas".to_owned(),
                ));
            }
        }
        let em = if sim { self.agora() } else { 0 };
        self.garantir_conexao().await?;
        self.motor().fixar_conversa(&jid, sim).await?;
        let c = conversa.to_owned();
        self.aplicar_local(conversa, move |h| h.definir_fixada(&c, em))
            .await
    }

    /// Silencia a conversa: `ate` 0 reativa, negativo silencia para sempre e positivo é o fim,
    /// em segundos Unix.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`], [`ErroAcao::SemConexao`], [`ErroAcao::Motor`] e
    /// [`ErroAcao::Servico`].
    pub async fn silenciar(&self, conversa: &str, ate: i64) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?;
        let silencio = match ate {
            0 => Silencio::Desligado,
            ..0 => Silencio::Sempre,
            _ => Silencio::Ate(ate),
        };
        self.garantir_conexao().await?;
        self.motor().silenciar_conversa(&jid, silencio).await?;
        let c = conversa.to_owned();
        self.aplicar_local(conversa, move |h| h.definir_silenciada(&c, ate))
            .await
    }

    /// Mostra "digitando..." para a outra pessoa (`false` para de mostrar).
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] e [`ErroAcao::Motor`].
    pub async fn digitando(&self, conversa: &str, sim: bool) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?;
        let estado = if sim {
            EstadoConversa::Digitando
        } else {
            EstadoConversa::Pausado
        };
        Ok(self.motor().enviar_estado_conversa(&jid, estado).await?)
    }

    /// Passa a receber "online" e "visto por último" do contato (só em conversas diretas).
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] e [`ErroAcao::Motor`].
    pub async fn abrir_conversa(&self, conversa: &str) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?;
        if jid.is_group() {
            return Ok(());
        }
        Ok(self.motor().assinar_presenca(&jid).await?)
    }

    /// O painel "Dados do contato": o número vem do JID (ou do mapeamento do `@lid`) e o recado,
    /// do WhatsApp quando responde.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] com JID inválido.
    pub async fn contato(&self, conversa: &str) -> Result<InfoContato, ErroAcao> {
        let jid = parse_jid(conversa)?;
        let mut info = InfoContato::default();
        if jid.is_pn() {
            info.numero = jid.user.to_string();
        } else {
            let c = conversa.to_owned();
            if let Ok(resumo) = self.servico.banco().ler(move |h| h.resumo_de(&c)).await {
                info.numero = resumo.numero;
            }
        }
        if let Ok(usuarios) = self
            .motor()
            .buscar_usuarios(std::slice::from_ref(&jid))
            .await
        {
            info.recado = usuarios
                .into_iter()
                .find(|u| u.jid.to_non_ad() == jid.to_non_ad())
                .and_then(|u| u.recado)
                .unwrap_or_default();
        }
        Ok(info)
    }

    /// Marca como lidas todas as conversas com não lidas, inclusive as arquivadas, e devolve
    /// quantas foram marcadas.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Conflito`] com o modo anônimo ligado e as falhas de
    /// [`Acoes::marcar_lida`], que param a marcação.
    pub async fn marcar_todas_lidas(&self) -> Result<usize, ErroAcao> {
        if self.modo_anonimo() {
            return Err(ErroAcao::Conflito(MODO_ANONIMO_LIGADO.to_owned()));
        }
        let mut total = 0;
        for arquivadas in [false, true] {
            let conversas = self
                .servico
                .banco()
                .ler(move |h| h.listar_conversas(arquivadas))
                .await?;
            for conversa in conversas {
                if conversa.nao_lidas == 0 && !conversa.marcada_nao_lida {
                    continue;
                }
                self.marcar_lida(&conversa.jid).await?;
                total += 1;
            }
        }
        Ok(total)
    }

    /// Põe ou tira a estrela de uma mensagem.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::NaoEncontrado`] sem a mensagem; [`ErroAcao::Invalido`],
    /// [`ErroAcao::SemConexao`], [`ErroAcao::Recusado`], [`ErroAcao::Motor`] e
    /// [`ErroAcao::Servico`].
    pub async fn favoritar_mensagem(
        &self,
        conversa: &str,
        id: &str,
        sim: bool,
    ) -> Result<(), ErroAcao> {
        let (chat, mensagem) = self.mensagem_de(conversa, id).await?;
        let alvo = referencia(&chat, &mensagem)?;
        self.motor().marcar_estrela(&alvo, sim).await?;
        let (c, i) = (conversa.to_owned(), id.to_owned());
        self.aplicar_local(conversa, move |h| h.definir_mensagem_favorita(&c, &i, sim))
            .await?;
        self.republicar(conversa, id).await;
        Ok(())
    }

    /// Põe ou tira a conversa do filtro "Favoritas". O WhatsApp guarda a lista inteira numa
    /// ação só: lê as atuais, ajusta e manda tudo.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`], [`ErroAcao::SemConexao`], [`ErroAcao::Motor`] e
    /// [`ErroAcao::Servico`].
    pub async fn favoritar_conversa(&self, conversa: &str, sim: bool) -> Result<(), ErroAcao> {
        let alvo = parse_jid(conversa)?.to_non_ad().to_string();
        let atuais = self.servico.banco().ler(|h| h.favoritas()).await?;
        let mut lista: Vec<String> = atuais.into_iter().filter(|f| *f != alvo).collect();
        if sim {
            lista.push(alvo);
        }
        let jids = lista
            .iter()
            .map(|f| parse_jid(f))
            .collect::<Result<Vec<_>, _>>()?;
        self.garantir_conexao().await?;
        self.motor().definir_favoritas(&jids).await?;
        self.aplicar_local(conversa, move |h| h.definir_favoritas(&lista))
            .await
    }

    /// Apaga as mensagens da conversa até a mais recente, mantendo as favoritas (a opção padrão
    /// do celular); a conversa continua existindo.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`], [`ErroAcao::SemConexao`], [`ErroAcao::Motor`] e
    /// [`ErroAcao::Servico`].
    pub async fn limpar_conversa(&self, conversa: &str) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?;
        let intervalo = self.intervalo_da_ultima(&jid).await;
        let ate = intervalo.last_message_timestamp.unwrap_or_default();
        self.garantir_conexao().await?;
        self.motor()
            .limpar_conversa(&jid, false, false, Some(intervalo))
            .await?;
        let c = conversa.to_owned();
        self.aplicar_local(conversa, move |h| h.limpar_conversa(&c, ate))
            .await
    }

    /// Apaga a conversa inteira: some da lista e das mensagens locais.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`], [`ErroAcao::SemConexao`], [`ErroAcao::Motor`] e
    /// [`ErroAcao::Servico`].
    pub async fn apagar_conversa(&self, conversa: &str) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?;
        let intervalo = self.intervalo_da_ultima(&jid).await;
        let ate = intervalo.last_message_timestamp.unwrap_or_default();
        self.garantir_conexao().await?;
        self.motor()
            .apagar_conversa(&jid, false, Some(intervalo))
            .await?;
        let c = conversa.to_owned();
        self.aplicar_local(conversa, move |h| h.apagar_conversa(&c, ate))
            .await
    }

    /// Apaga a mensagem só desta conta; os outros continuam vendo.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::NaoEncontrado`] sem a mensagem; [`ErroAcao::Invalido`],
    /// [`ErroAcao::SemConexao`], [`ErroAcao::Recusado`], [`ErroAcao::Motor`] e
    /// [`ErroAcao::Servico`].
    pub async fn apagar_para_mim(&self, conversa: &str, id: &str) -> Result<(), ErroAcao> {
        let so_aqui = self
            .mensagem_ui(conversa, id)
            .await
            .is_some_and(|m| m.tipo == TIPO_CHAMADA);
        if !so_aqui {
            let (chat, mensagem) = self.mensagem_de(conversa, id).await?;
            let alvo = referencia(&chat, &mensagem)?;
            self.motor()
                .apagar_mensagem_para_mim(&alvo, false, Some(mensagem.em))
                .await?;
        }
        let (c, i) = (conversa.to_owned(), id.to_owned());
        self.aplicar_local(conversa, move |h| h.remover_mensagem(&c, &i))
            .await
    }

    /// Liga (24 horas, 7 ou 90 dias) ou desliga (0) as mensagens temporárias da conversa.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] com temporizador fora das opções ou JID inválido;
    /// [`ErroAcao::SemConexao`], [`ErroAcao::Motor`] e [`ErroAcao::Servico`].
    pub async fn definir_temporarias(&self, conversa: &str, segundos: i64) -> Result<(), ErroAcao> {
        let segundos = TEMPORIZADORES_VALIDOS
            .contains(&segundos)
            .then(|| u32::try_from(segundos).ok())
            .flatten()
            .ok_or_else(|| {
                invalido(
                    "temporizador inválido: use 0 (desligado), 86400 (24 horas), 604800 (7 dias) \
                     ou 7776000 (90 dias)",
                )
            })?;
        let jid = parse_jid(conversa)?;
        self.garantir_conexao().await?;
        self.motor().definir_temporizador(&jid, segundos).await?;
        let c = jid.to_non_ad().to_string();
        self.aplicar_local(conversa, move |h| h.definir_temporarias(&c, segundos))
            .await
    }

    /// Bloqueia ou desbloqueia um contato e acompanha a lista de bloqueio em memória do
    /// gravador, que só se renova sozinha a cada conexão.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] quando o JID não é de pessoa; [`ErroAcao::SemConexao`];
    /// [`ErroAcao::Recusado`] com [`zap_motor_contrato::ErroMotor::NumeroSemWhatsApp`], cuja
    /// mensagem é "este número não tem WhatsApp"; [`ErroAcao::Motor`].
    pub async fn bloquear(&self, conversa: &str, sim: bool) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?;
        if !jid.is_pn() && !jid.is_lid() {
            return Err(invalido("só contatos podem ser bloqueados"));
        }
        let jid = jid.to_non_ad();
        self.garantir_conexao().await?;
        self.motor().bloquear(&jid, sim).await?;
        self.gravador.atualizar_bloqueio(&jid, sim);
        Ok(())
    }

    /// Os contatos bloqueados, como o motor os informa (telefone quando há, senão o `@lid`).
    ///
    /// # Errors
    ///
    /// [`ErroAcao::SemConexao`] e [`ErroAcao::Motor`].
    pub async fn bloqueados(&self) -> Result<Vec<String>, ErroAcao> {
        self.garantir_conexao().await?;
        let lista = self.motor().lista_de_bloqueio().await?;
        Ok(lista.iter().map(|j| j.to_non_ad().to_string()).collect())
    }

    /// Diz se o número (só dígitos, com o código do país) tem WhatsApp: devolve o JID do
    /// telefone (ou o `@lid`, sem o telefone) ou vazio quando não tem.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] com o número fora do formato; [`ErroAcao::SemConexao`] e
    /// [`ErroAcao::Motor`].
    pub async fn numero_no_whatsapp(&self, numero: &str) -> Result<String, ErroAcao> {
        let valido = (8..=15).contains(&numero.len()) && numero.bytes().all(|b| b.is_ascii_digit());
        if !valido {
            return Err(invalido(
                "número inválido: informe só os dígitos, com o código do país",
            ));
        }
        self.garantir_conexao().await?;
        let resultados = self.motor().numeros_no_whatsapp(&[Jid::pn(numero)]).await?;
        Ok(resultados
            .into_iter()
            .find(|r| r.registrado)
            .map(|r| r.telefone.unwrap_or(r.jid).to_non_ad().to_string())
            .unwrap_or_default())
    }

    /// O link de convite atual do grupo, sem revogar o anterior.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] fora de grupo; [`ErroAcao::SemConexao`] e [`ErroAcao::Motor`].
    pub async fn link_convite(&self, conversa: &str) -> Result<String, ErroAcao> {
        let jid = parse_jid(conversa)?;
        if !jid.is_group() {
            return Err(invalido("só grupos têm link de convite"));
        }
        self.garantir_conexao().await?;
        Ok(self.motor().link_de_convite(&jid, false).await?)
    }

    /// A mensagem do histórico, com a conexão garantida. A linha de chamada, que não existe no
    /// WhatsApp, é recusada.
    pub(super) async fn mensagem_de(
        &self,
        conversa: &str,
        id: &str,
    ) -> Result<(Jid, MensagemUI), ErroAcao> {
        let chat = parse_jid(conversa)?;
        let mensagem = self
            .mensagem_ui(conversa, id)
            .await
            .ok_or_else(|| ErroAcao::NaoEncontrado("mensagem não encontrada".to_owned()))?;
        if mensagem.tipo == TIPO_CHAMADA {
            return Err(invalido(SO_NESTE_APARELHO));
        }
        self.garantir_conexao().await?;
        Ok((chat, mensagem))
    }

    /// Manda de novo a mensagem como está no histórico e avisa que a conversa mudou.
    pub(super) async fn republicar(&self, conversa: &str, id: &str) {
        if let Some(mensagem) = self.mensagem_ui(conversa, id).await {
            self.servico
                .publicar(zap_api::Evento::Mensagem(Box::new(mensagem)));
            self.servico.publicar_conversa(conversa);
        }
    }

    /// Grava no histórico o que o WhatsApp aceitou e publica a conversa, depois do envio.
    async fn aplicar_local<F>(&self, conversa: &str, local: F) -> Result<(), ErroAcao>
    where
        F: FnOnce(&zap_historico::Historico) -> Result<(), zap_historico::ErroHistorico>
            + Send
            + 'static,
    {
        self.servico.banco().usar(local).await?;
        self.servico.publicar_conversa(conversa);
        Ok(())
    }

    /// O intervalo até a mensagem mais recente, que o app state exige. Sem mensagem, vale o
    /// relógio.
    pub(crate) async fn intervalo_da_ultima(&self, jid: &Jid) -> SyncActionMessageRange {
        let conversa = jid.to_non_ad().to_string();
        let c = conversa.clone();
        let ultima = self
            .servico
            .banco()
            .ler(move |h| h.ultima_mensagem(&c))
            .await
            .ok()
            .flatten();
        let mut intervalo = SyncActionMessageRange::default();
        match ultima {
            Some(ultima) => {
                let mut chave = wa::MessageKey::default();
                chave.remote_jid = Some(conversa);
                chave.from_me = Some(ultima.de_mim);
                chave.id = Some(ultima.id);
                if jid.is_group() && !ultima.de_mim && !ultima.remetente.is_empty() {
                    chave.participant = Some(ultima.remetente);
                }
                let mut mensagem = SyncActionMessage::default();
                mensagem.key = MessageField::some(chave);
                mensagem.timestamp = Some(ultima.em);
                intervalo.last_message_timestamp = Some(ultima.em);
                intervalo.messages = vec![mensagem];
            }
            None => intervalo.last_message_timestamp = Some(self.agora()),
        }
        intervalo
    }
}

/// As chaves agrupadas por remetente, na ordem em que cada remetente aparece.
fn por_remetente(chaves: Vec<ChaveMensagem>) -> Vec<(String, Vec<ChaveMensagem>)> {
    let mut grupos: Vec<(String, Vec<ChaveMensagem>)> = Vec::new();
    let mut posicao: HashMap<String, usize> = HashMap::new();
    for chave in chaves {
        match posicao.get(&chave.remetente) {
            Some(&i) => grupos[i].1.push(chave),
            None => {
                posicao.insert(chave.remetente.clone(), grupos.len());
                grupos.push((chave.remetente.clone(), vec![chave]));
            }
        }
    }
    grupos
}

/// A referência da mensagem para o motor, com o autor só nas alheias de grupo.
pub(super) fn referencia(chat: &Jid, mensagem: &MensagemUI) -> Result<RefMensagem, ErroAcao> {
    let remetente = if !mensagem.de_mim && chat.is_group() && !mensagem.remetente.is_empty() {
        mensagem.remetente.parse::<Jid>().ok()
    } else {
        None
    };
    Ok(RefMensagem::nova(
        chat.clone(),
        mensagem.id.clone(),
        remetente,
        mensagem.de_mim,
    )?)
}
