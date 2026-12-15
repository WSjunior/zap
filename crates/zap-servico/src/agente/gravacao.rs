//! O que a gravação faz pela ponte de agente: a escolha do dono num menu de aprovação, a
//! citação de um menu e as menções num grupo autorizado.

use std::sync::Arc;

use jiff::Timestamp;
use wacore_binary::{Jid, Server};
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;

use zap_api::EscolhaAprovacao;
use zap_historico::Mensagem;
use zap_motor_contrato::{MensagemRecebida, async_trait};
use zap_regras::agente::{ContaPropria, Mencao, autoriza_mencao, contexto_recebido, recente};

use crate::gravador::{AntesDeGravar, ExtensaoGravacao, MensagemInserida};
use crate::servico::Servico;

/// O texto gravado no lugar da escolha do dono: nunca o corpo, o título nem a citação.
const TEXTO_ESCOLHA: &str = "[Escolha de aprovação]";

/// O que fica no lugar da lista de aprovação citada.
const TEXTO_CITACAO: &str = "[Aprovação]";

/// A extensão da gravação de uma conta de agente: as aprovações e as menções, por cima de outra
/// extensão (a das ações, que guarda os menus do bot de interação), chamada depois.
///
/// A conversa direta pelo `@lid` vai para a do telefone pelo endereço alternativo do evento,
/// pelo par gravado no histórico ou pelo que o motor conhece. Os lotes de histórico não entram:
/// só trazem mensagens antigas, e a escolha e a menção só contam ao vivo.
pub struct ExtensaoAgente {
    servico: Servico,
    interna: Arc<dyn ExtensaoGravacao>,
}

impl ExtensaoAgente {
    /// A extensão sobre o serviço da conta, com a `interna` chamada depois dela.
    pub fn nova(servico: Servico, interna: Arc<dyn ExtensaoGravacao>) -> Self {
        Self { servico, interna }
    }

    /// Trata a mensagem que é controle da ponte e diz se ela foi consumida. Consome:
    /// - o menu de aprovação que esta conta registrou e enviou ao dono (dado privado);
    /// - as respostas de botão e as interativas (só a lista corresponde ao menu enviado);
    /// - a resposta de lista: vira a escolha do dono só ao vivo, sem edição, na conversa direta,
    ///   recente, não encaminhada e para um menu registrado; aí é gravada só como texto fixo, na
    ///   fila do agente, com a escolha guardada à parte. Qualquer outra resposta de lista some.
    async fn tratar_escolha(&self, recebida: &MensagemRecebida, do_historico: bool) -> bool {
        let m = recebida.mensagem.as_ref();
        let origem = &recebida.info.origem;
        if m.list_message.is_set() && origem.de_mim {
            let chat = self
                .conversa_direta(&origem.chat, origem.destinatario_alt.as_ref())
                .await;
            if self
                .servico
                .politica()
                .await
                .is_some_and(|p| p.e_dono(&chat))
            {
                let id = recebida.info.id.clone();
                let registrado = self
                    .servico
                    .banco()
                    .ler(move |h| h.menu_registrado(&id))
                    .await;
                // Na dúvida (leitura falhou), o menu some: é dado privado do dono.
                if registrado.unwrap_or(true) {
                    return true;
                }
            }
        }
        let Some(lista) = m.list_response_message.as_option() else {
            return m.buttons_response_message.is_set() || m.interactive_response_message.is_set();
        };
        let agora = self.servico.relogio().agora();
        let em = Timestamp::from_second(recebida.info.em).unwrap_or(Timestamp::UNIX_EPOCH);
        if do_historico
            || recebida.info.editada
            || origem.de_mim
            || origem.grupo
            || !recente(em, agora)
        {
            return true;
        }
        let Some(contexto) = lista.context_info.as_option() else {
            return true;
        };
        if contexto.is_forwarded.unwrap_or_default()
            || contexto.forwarding_score.unwrap_or_default() > 0
        {
            return true;
        }
        let escolha = EscolhaAprovacao {
            id: lista
                .single_select_reply
                .as_option()
                .and_then(|r| r.selected_row_id.clone())
                .unwrap_or_default(),
            resposta_a: contexto.stanza_id.clone().unwrap_or_default(),
        };
        if escolha.id.is_empty() || escolha.resposta_a.is_empty() {
            return true;
        }
        let remetente = self
            .conversa_direta(&origem.remetente, origem.remetente_alt.as_ref())
            .await;
        let chat = self
            .conversa_direta(&origem.chat, origem.remetente_alt.as_ref())
            .await;
        let gravar = Mensagem {
            conversa: chat.clone(),
            id: recebida.info.id.clone(),
            remetente: remetente.clone(),
            em: recebida.info.em,
            tipo: "texto".to_owned(),
            texto: TEXTO_ESCOLHA.to_owned(),
            ..Mensagem::default()
        };
        let Some(politica) = self.servico.politica().await else {
            return true;
        };
        let resultado = self
            .servico
            .banco()
            .usar(move |h| {
                if h.consumir_escolha_aprovacao(
                    &politica, &chat, &remetente, &gravar.id, &escolha, agora,
                )? {
                    h.salvar_mensagem_nova(&gravar, &politica)?;
                }
                Ok(())
            })
            .await;
        if let Err(erro) = resultado {
            log::warn!("erro ao validar ou gravar a escolha de aprovação: {erro}");
        }
        true
    }

    /// Põe na fila a menção direta de um autorizado à conta num grupo autorizado. Só para
    /// mensagem nova, ao vivo; quem pede vem do evento autenticado (o telefone do remetente).
    async fn enfileirar_mencao(&self, inserida: &MensagemInserida) {
        let recebida = &inserida.recebida;
        let origem = &recebida.info.origem;
        if !origem.grupo {
            return;
        }
        let Some(politica) = self.servico.politica().await else {
            return;
        };
        let solicitante = match origem.remetente.server {
            Server::Pn | Server::Lid => self
                .telefone(&origem.remetente, origem.remetente_alt.as_ref())
                .await
                .unwrap_or_default(),
            _ => String::new(),
        };
        let motor = self.servico.motor();
        let conta = motor.eu().map(|j| j.to_non_ad().to_string());
        let conta_lid = motor.meu_lid().map(|j| j.to_non_ad().to_string());
        let agora = self.servico.relogio().agora();
        let conversa = origem.chat.to_string();
        let mencao = Mencao {
            conversa: &conversa,
            grupo: origem.grupo,
            de_mim: origem.de_mim,
            em: Timestamp::from_second(recebida.info.em).unwrap_or(Timestamp::UNIX_EPOCH),
            solicitante: &solicitante,
            mensagem: recebida.mensagem.as_ref(),
        };
        let propria = ContaPropria {
            jid: conta.as_deref().unwrap_or_default(),
            lid: conta_lid.as_deref().unwrap_or_default(),
        };
        if !autoriza_mencao(&mencao, &politica, propria, agora) {
            return;
        }
        let gravada = inserida.gravada.clone();
        if let Err(erro) = self
            .servico
            .banco()
            .usar(move |h| h.enfileirar_mencao(&politica, &gravada, &solicitante, agora))
            .await
        {
            log::warn!(
                "erro ao enfileirar a menção {}: {erro}",
                inserida.gravada.id
            );
        }
    }

    /// A conversa direta pelo `@lid` no telefone; o JID como veio quando ninguém sabe o telefone.
    async fn conversa_direta(&self, jid: &Jid, alternativo: Option<&Jid>) -> String {
        match self.telefone(jid, alternativo).await {
            Some(telefone) => telefone,
            None => jid.to_non_ad().to_string(),
        }
    }

    /// O JID de `jid` sem dispositivo, com o `@lid` trocado pelo telefone; `None` quando é
    /// `@lid` e ninguém sabe o telefone.
    async fn telefone(&self, jid: &Jid, alternativo: Option<&Jid>) -> Option<String> {
        let jid = jid.to_non_ad();
        if jid.server != Server::Lid {
            return Some(jid.to_string());
        }
        let numero = self.numero(&jid, alternativo).await;
        (!numero.is_empty()).then(|| Jid::pn(numero).to_string())
    }

    /// O telefone do `@lid`: o endereço alternativo do evento, o par gravado no histórico ou o
    /// que o motor conhece; vazio quando ninguém sabe.
    async fn numero(&self, lid: &Jid, alternativo: Option<&Jid>) -> String {
        if let Some(alternativo) = alternativo.filter(|a| a.server == Server::Pn) {
            return alternativo.user.to_string();
        }
        let texto = lid.to_non_ad().to_string();
        let gravado = self
            .servico
            .banco()
            .ler(move |h| Ok(h.numero_do_lid(&texto)))
            .await
            .unwrap_or_default();
        if !gravado.is_empty() {
            return gravado;
        }
        match self.servico.motor().par_lid(&lid.to_non_ad()).await {
            Ok(Some(par)) if par.telefone.server == Server::Pn => par.telefone.user.to_string(),
            _ => String::new(),
        }
    }
}

#[async_trait]
impl ExtensaoGravacao for ExtensaoAgente {
    async fn antes_de_gravar(
        &self,
        recebida: &MensagemRecebida,
        do_historico: bool,
    ) -> AntesDeGravar {
        if self.tratar_escolha(recebida, do_historico).await {
            return AntesDeGravar::Consumida;
        }
        // Citações preservam o ID, mas não o corpo privado de uma lista de aprovação.
        let Some(sem_lista) = sem_lista_citada(recebida.mensagem.as_ref()) else {
            return self.interna.antes_de_gravar(recebida, do_historico).await;
        };
        let trocada = MensagemRecebida {
            mensagem: Arc::new(sem_lista),
            ..recebida.clone()
        };
        match self.interna.antes_de_gravar(&trocada, do_historico).await {
            AntesDeGravar::Gravar => AntesDeGravar::Trocar(trocada.mensagem),
            outra => outra,
        }
    }

    async fn mensagem_inserida(&self, inserida: &MensagemInserida) {
        self.interna.mensagem_inserida(inserida).await;
        if !inserida.do_historico {
            self.enfileirar_mencao(inserida).await;
        }
    }
}

/// A cópia da mensagem com a lista citada trocada por um texto fixo, quando o conteúdo recebido
/// (texto, imagem, vídeo, áudio ou documento) cita uma lista; `None` quando não cita.
fn sem_lista_citada(mensagem: &wa::Message) -> Option<wa::Message> {
    contexto_recebido(mensagem)?
        .quoted_message
        .as_option()?
        .list_message
        .as_option()?;
    let mut copia = mensagem.clone();
    if let Some(contexto) = contexto_mut(&mut copia) {
        let mut texto = wa::Message::default();
        texto.conversation = Some(TEXTO_CITACAO.to_owned());
        contexto.quoted_message = MessageField::some(texto);
    }
    Some(copia)
}

/// O mesmo contexto de [`contexto_recebido`], para trocar a citação.
fn contexto_mut(m: &mut wa::Message) -> Option<&mut wa::ContextInfo> {
    if m.extended_text_message.is_set() {
        m.extended_text_message
            .as_option_mut()?
            .context_info
            .as_option_mut()
    } else if m.image_message.is_set() {
        m.image_message
            .as_option_mut()?
            .context_info
            .as_option_mut()
    } else if m.video_message.is_set() {
        m.video_message
            .as_option_mut()?
            .context_info
            .as_option_mut()
    } else if m.audio_message.is_set() {
        m.audio_message
            .as_option_mut()?
            .context_info
            .as_option_mut()
    } else if m.document_message.is_set() {
        m.document_message
            .as_option_mut()?
            .context_info
            .as_option_mut()
    } else {
        None
    }
}
