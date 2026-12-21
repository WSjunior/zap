//! Estado das conversas vindo do app state, a fila de adiados da sincronização completa e a
//! ressincronização versionada, com a regra de [`ReceptorEventos`].
//!
//! [`ReceptorEventos`]: zap_motor_contrato::ReceptorEventos

use std::time::Duration;

use wacore_binary::Jid;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;

use zap_api::{Contato, Evento};
use zap_motor_contrato::{
    ColecaoAppState, EventoMotor, ModoRessincronizacao, RelatorioSincronizacao,
};

use crate::erro::ErroServico;
use crate::gravador::{ErroRessincronizacao, Gravador, travar};

/// Marca em `meta` gravada depois da sincronização completa com eventos.
const MARCA_RESSINCRONIZADO: &str = "appstate_ressincronizado";

/// Sobe quando o gravador passa a aplicar uma ação de app state que antes ignorava (2: estrela,
/// apagar para mim, limpar e apagar conversa): a próxima subida refaz a sincronização completa
/// para trazer o que já estava no celular.
const VERSAO_RESSINCRONIZACAO: &str = "2";

/// Prazo de um pedido de ressincronização ao motor, que espera a conexão sem prazo.
const PRAZO_RESSINCRONIZACAO: Duration = Duration::from_secs(10 * 60);

/// A fila de adiados da sincronização completa (regra em
/// [`zap_motor_contrato::ReceptorEventos`]).
#[derive(Default)]
pub(super) struct Adiados {
    /// Limpar e apagar conversa e apagar para mim, na ordem de chegada.
    eventos: Vec<EventoMotor>,
    /// Ressincronizações pedidas cujo fim ainda não chegou.
    pedidos: usize,
    /// A ressincronização versionada foi pedida e o fim completo dela ainda não foi tratado: a
    /// marca da versão só é gravada nesse fim, depois dos adiados.
    versionada: bool,
}

impl Gravador {
    /// Refaz, uma vez por versão, a sincronização completa do app state com eventos. O estado
    /// inicial (arquivadas, fixadas, silenciadas, favoritas, estrelas) veio no pareamento de uma
    /// versão anterior que não o aplicava. Devolve se pediu e o motor sincronizou todas as
    /// coleções.
    ///
    /// A marca da versão (`appstate_ressincronizado`) não é gravada aqui: as limpezas que a
    /// sincronização traz entram na fila de adiados e só se aplicam no
    /// [`EventoMotor::FimSincronizacaoAppState`] dela, depois das estrelas, e a marca vem só
    /// depois disso, com todas as coleções sincronizadas e todos os adiados aplicados. Se o
    /// `serve` cai antes, a próxima subida refaz a ressincronização. Enquanto o fim não chega,
    /// outra chamada não pede de novo.
    ///
    /// # Errors
    ///
    /// [`ErroRessincronizacao`] quando o motor recusa o pedido, passa do prazo ou deixa coleção
    /// sem sincronizar, ou quando o histórico não responde.
    pub async fn ressincronizar(&self) -> Result<bool, ErroRessincronizacao> {
        // Uma por vez: a segunda espera e vê o pedido em andamento ou a marca gravada.
        let _vez = self.nucleo.ressincronizando.lock().await;
        let marca = self
            .servico()
            .banco()
            .usar(|h| h.meta(MARCA_RESSINCRONIZADO))
            .await?;
        {
            let mut adiados = travar(&self.nucleo.adiados);
            if marca == VERSAO_RESSINCRONIZACAO || adiados.versionada {
                return Ok(false);
            }
            adiados.pedidos += 1;
            adiados.versionada = true;
        }
        let pedido = self
            .servico()
            .motor()
            .ressincronizar_app_state(&ColecaoAppState::TODAS, ModoRessincronizacao::Completa);
        let falha = match tokio::time::timeout(PRAZO_RESSINCRONIZACAO, pedido).await {
            Ok(Ok(relatorio)) if relatorio.completo() => return Ok(true),
            Ok(Ok(_)) => ErroRessincronizacao::Incompleta,
            Ok(Err(erro)) => {
                self.pedido_sem_fim();
                ErroRessincronizacao::Motor(erro)
            }
            Err(_) => {
                self.pedido_sem_fim();
                ErroRessincronizacao::Prazo(PRAZO_RESSINCRONIZACAO)
            }
        };
        travar(&self.nucleo.adiados).versionada = false;
        Err(falha)
    }

    /// Eventos de app state, o contato da agenda e o fim de uma ressincronização. Os demais
    /// eventos são ignorados.
    pub(super) async fn tratar_estado(&self, evento: EventoMotor) {
        let resultado = match evento {
            EventoMotor::FimSincronizacaoAppState(relatorio) => {
                self.fim_sincronizacao(&relatorio).await;
                Ok(())
            }
            EventoMotor::Contato(mudanca) => self.gravar_contato(mudanca).await,
            outro => self.aplicar_estado(outro, true).await,
        };
        if let Err(erro) = resultado {
            log::warn!("erro ao aplicar estado da conversa: {erro}");
        }
    }

    /// Com adiados pendentes e nenhuma ressincronização em andamento, pede uma (depois de uma
    /// reconexão, quando o pedido anterior falhou).
    pub(super) fn retomar_adiados(&self) {
        let pedir = {
            let mut adiados = travar(&self.nucleo.adiados);
            let pedir = !adiados.eventos.is_empty() && adiados.pedidos == 0;
            if pedir {
                adiados.pedidos += 1;
            }
            pedir
        };
        if pedir {
            self.pedir_ressincronizacao();
        }
    }

    /// Aplica um evento de app state. Com `pode_adiar`, os da sincronização completa que a regra
    /// manda adiar entram na fila em vez de aplicar.
    async fn aplicar_estado(
        &self,
        evento: EventoMotor,
        pode_adiar: bool,
    ) -> Result<(), ErroServico> {
        if pode_adiar && adiavel(&evento) {
            self.adiar(evento);
            return Ok(());
        }
        let banco = self.servico().banco();
        let conversa = match evento {
            EventoMotor::Arquivada(mudanca) => {
                let conversa = self.conversa_de(&mudanca.jid).await?;
                let arquivada = mudanca.acao.archived.unwrap_or(false);
                let c = conversa.clone();
                banco
                    .usar(move |h| h.definir_arquivada(&c, arquivada))
                    .await?;
                if !arquivada {
                    self.publicar(Evento::Politica);
                }
                conversa
            }
            EventoMotor::Fixada(mudanca) => {
                let conversa = self.conversa_de(&mudanca.jid).await?;
                let em = if mudanca.acao.pinned.unwrap_or(false) {
                    mudanca
                        .em
                        .unwrap_or_else(|| self.servico().relogio().agora().as_second())
                } else {
                    0
                };
                let c = conversa.clone();
                banco.usar(move |h| h.definir_fixada(&c, em)).await?;
                conversa
            }
            EventoMotor::Silenciada(mudanca) => {
                let conversa = self.conversa_de(&mudanca.jid).await?;
                let ate = silenciada_ate(
                    mudanca.acao.muted.unwrap_or(false),
                    mudanca.acao.mute_end_timestamp.unwrap_or(0),
                );
                let c = conversa.clone();
                banco.usar(move |h| h.definir_silenciada(&c, ate)).await?;
                if ate != -1 {
                    self.publicar(Evento::Politica);
                }
                conversa
            }
            EventoMotor::LidaNaConversa(mudanca) => {
                let conversa = self.conversa_de(&mudanca.jid).await?;
                let c = conversa.clone();
                if mudanca.acao.read.unwrap_or(false) {
                    // Só até a mensagem que o celular leu: um sync completo repete ações antigas,
                    // e uma mensagem que chegue antes do aviso não pode ser dada como lida.
                    let mut em = ultima_do_intervalo(&mudanca.acao.message_range);
                    if em == 0 {
                        em = mudanca.em.unwrap_or(0);
                    }
                    if em > 0 {
                        banco.usar(move |h| h.marcar_lida_ate(&c, em)).await?;
                    } else {
                        banco.usar(move |h| h.marcar_lida(&c)).await?;
                    }
                } else {
                    banco.usar(move |h| h.marcar_nao_lida(&c)).await?;
                }
                conversa
            }
            EventoMotor::Favoritas { acao, .. } => {
                let mut jids = Vec::new();
                for favorita in &acao.favorites {
                    let jid = favorita.id.as_deref().unwrap_or_default().parse::<Jid>();
                    if let Ok(jid) = jid {
                        jids.push(self.conversa_de(&jid).await?);
                    }
                }
                banco.usar(move |h| h.definir_favoritas(&jids)).await?;
                self.servico().publicar_conversa("");
                return Ok(());
            }
            EventoMotor::ConfiguracaoArquivadas {
                desarquivar_ao_receber,
                ..
            } => {
                let valor = if desarquivar_ao_receber { "1" } else { "0" };
                if desarquivar_ao_receber {
                    self.publicar(Evento::Politica);
                }
                banco
                    .usar(move |h| h.definir_meta("desarquivar_ao_receber", valor))
                    .await?;
                return Ok(());
            }
            EventoMotor::FotoAlterada(foto) => {
                let conversa = self.conversa_de(&foto.jid).await?;
                let c = conversa.clone();
                banco.usar(move |h| h.invalidar_foto(&c)).await?;
                conversa
            }
            EventoMotor::Estrela(mudanca) => {
                let conversa = self.conversa_de(&mudanca.chat).await?;
                let (c, id) = (conversa.clone(), mudanca.id);
                let estrela = mudanca.acao.starred.unwrap_or(false);
                banco
                    .usar(move |h| h.definir_mensagem_favorita(&c, &id, estrela))
                    .await?;
                conversa
            }
            EventoMotor::ApagadaParaMim(mudanca) => {
                let conversa = self.conversa_de(&mudanca.chat).await?;
                let (c, id) = (conversa.clone(), mudanca.id);
                banco.usar(move |h| h.remover_mensagem(&c, &id)).await?;
                conversa
            }
            // A opção "apagar também as estreladas" fica de fora: a limpeza sempre preserva as
            // mensagens com estrela.
            EventoMotor::ConversaLimpa(limpa) => {
                let conversa = self.conversa_de(&limpa.jid).await?;
                let ate = limite_da_acao(&limpa.acao.message_range, limpa.em);
                let c = conversa.clone();
                banco.usar(move |h| h.limpar_conversa(&c, ate)).await?;
                conversa
            }
            EventoMotor::ConversaApagada(apagada) => {
                let conversa = self.conversa_de(&apagada.jid).await?;
                let ate = limite_da_acao(&apagada.acao.message_range, apagada.em);
                let c = conversa.clone();
                banco.usar(move |h| h.apagar_conversa(&c, ate)).await?;
                conversa
            }
            _ => return Ok(()),
        };
        let c = conversa.clone();
        if let Err(erro) = banco.usar(move |h| h.restringir_conversa(&c)).await {
            log::warn!("erro ao manter restrição local: {erro}");
        }
        self.servico().publicar_conversa(&conversa);
        Ok(())
    }

    /// Guarda o evento para o próximo fim de ressincronização completo e, sem ressincronização
    /// em andamento, pede uma.
    fn adiar(&self, evento: EventoMotor) {
        let pedir = {
            let mut adiados = travar(&self.nucleo.adiados);
            adiados.eventos.push(evento);
            let pedir = adiados.pedidos == 0;
            if pedir {
                adiados.pedidos += 1;
            }
            pedir
        };
        if pedir {
            self.pedir_ressincronizacao();
        }
    }

    /// Pede ao motor a ressincronização da coleção das limpezas e das estrelas, que produz o
    /// [`EventoMotor::FimSincronizacaoAppState`] pela fila. O pedido já foi contado em
    /// `pedidos`.
    fn pedir_ressincronizacao(&self) {
        let gravador = self.clone();
        self.soltar(async move {
            let pedido = gravador.servico().motor().ressincronizar_app_state(
                &[ColecaoAppState::RegularAlta],
                ModoRessincronizacao::Incremental,
            );
            let falha = match tokio::time::timeout(PRAZO_RESSINCRONIZACAO, pedido).await {
                Ok(Ok(_)) => return,
                Ok(Err(erro)) => erro.to_string(),
                Err(_) => format!("sem resposta em {PRAZO_RESSINCRONIZACAO:?}"),
            };
            log::warn!("ressincronização para os adiados falhou; ficam para a próxima: {falha}");
            gravador.pedido_sem_fim();
        });
    }

    /// Um pedido de ressincronização terminou sem produzir fim.
    fn pedido_sem_fim(&self) {
        let mut adiados = travar(&self.nucleo.adiados);
        adiados.pedidos = adiados.pedidos.saturating_sub(1);
    }

    /// Fim de uma ressincronização: com o relatório completo e a coleção das limpezas
    /// (`regular_high`) sincronizada, aplica os adiados em ordem; senão eles ficam para a
    /// próxima. No fim completo da versionada, grava a marca da versão se todos os adiados
    /// foram aplicados.
    async fn fim_sincronizacao(&self, relatorio: &RelatorioSincronizacao) {
        let aplicar = relatorio.completo()
            && relatorio
                .sincronizadas
                .contains(&ColecaoAppState::RegularAlta);
        let todas = relatorio.completo()
            && ColecaoAppState::TODAS
                .iter()
                .all(|c| relatorio.sincronizadas.contains(c));
        let (adiados, versionada) = {
            let mut adiados = travar(&self.nucleo.adiados);
            adiados.pedidos = adiados.pedidos.saturating_sub(1);
            let versionada = todas && std::mem::take(&mut adiados.versionada);
            let eventos = if aplicar {
                std::mem::take(&mut adiados.eventos)
            } else {
                Vec::new()
            };
            (eventos, versionada)
        };
        if !aplicar {
            log::warn!(
                "ressincronização sem a coleção das limpezas; os adiados ficam pendentes: {relatorio:?}"
            );
        }
        let mut aplicados = true;
        for evento in adiados {
            if let Err(erro) = self.aplicar_estado(evento, false).await {
                log::warn!("erro ao aplicar ação adiada da sincronização: {erro}");
                aplicados = false;
            }
        }
        if versionada && aplicados {
            let marca = self
                .servico()
                .banco()
                .usar(|h| h.definir_meta(MARCA_RESSINCRONIZADO, VERSAO_RESSINCRONIZACAO))
                .await;
            if let Err(erro) = marca {
                log::warn!("erro ao gravar a marca da ressincronização: {erro}");
            }
        }
    }

    /// Contato salvo ou renomeado na agenda do celular, um contato por vez: nome de agenda
    /// sobrescreve o nome gravado.
    async fn gravar_contato(
        &self,
        mudanca: zap_motor_contrato::MudancaConversa<wa::sync_action_value::ContactAction>,
    ) -> Result<(), ErroServico> {
        let acao = &mudanca.acao;
        let agenda = [&acao.full_name, &acao.first_name]
            .into_iter()
            .flatten()
            .find(|n| !n.is_empty())
            .cloned()
            .unwrap_or_default();
        let telefone = acao.pn_jid.as_deref().and_then(|j| j.parse::<Jid>().ok());
        let jid = mudanca.jid.to_non_ad();
        let contato = Contato {
            jid: jid.to_string(),
            numero: self.numero(&jid, telefone.as_ref()).await,
            nome: agenda,
            ..Default::default()
        };
        let sobrescrever = !contato.nome.is_empty();
        self.servico()
            .banco()
            .usar(move |h| h.salvar_contato(&contato, sobrescrever))
            .await
    }
}

/// Se a regra dos adiados vale para o evento: limpar, apagar conversa e apagar para mim vindos
/// da sincronização completa.
fn adiavel(evento: &EventoMotor) -> bool {
    match evento {
        EventoMotor::ConversaLimpa(limpa) => limpa.de_sincronizacao_completa,
        EventoMotor::ConversaApagada(apagada) => apagada.de_sincronizacao_completa,
        EventoMotor::ApagadaParaMim(mudanca) => mudanca.de_sincronizacao_completa,
        _ => false,
    }
}

/// Até onde limpar ou apagar vale: a última mensagem do intervalo, senão o horário da ação (0 =
/// tudo). Uma sincronização completa repete ações antigas.
fn limite_da_acao(
    intervalo: &MessageField<wa::sync_action_value::SyncActionMessageRange>,
    em: Option<i64>,
) -> i64 {
    let ultima = ultima_do_intervalo(intervalo);
    if ultima > 0 { ultima } else { em.unwrap_or(0) }
}

fn ultima_do_intervalo(
    intervalo: &MessageField<wa::sync_action_value::SyncActionMessageRange>,
) -> i64 {
    intervalo
        .as_option()
        .and_then(|i| i.last_message_timestamp)
        .unwrap_or(0)
}

/// O `MuteAction` (fim em milissegundos, -1 = sempre) para o histórico.
fn silenciada_ate(silenciada: bool, fim_ms: i64) -> i64 {
    match (silenciada, fim_ms) {
        (false, _) => 0,
        (true, ..=0) => -1,
        (true, fim) => fim / 1000,
    }
}
