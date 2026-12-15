//! Ações sobre uma mensagem: reação, edição, revogação, encaminhamento, enquete e voto.

use std::collections::HashSet;

use wacore_binary::Jid;
use wacore_binary::jid::JidExt as _;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;

use zap_api::{MensagemUI, Reacao, Voto};
use zap_historico::Mensagem;
use zap_motor_contrato::{PedidoEnvio, RefEnquete, RefMensagem};

use super::conversa::referencia;
use super::envio::{decodificar, texto_estendido, texto_simples};
use super::erro::{em_parte, invalido};
use super::{Acoes, ErroAcao, PRAZO_ENVIO, parse_jid};

/// Texto do erro de mensagem alheia: editar e apagar para todos só valem para as da conta.
const SO_MINHAS: &str = "só é possível editar ou apagar para todos as suas mensagens";

impl Acoes {
    /// Manda (ou tira, com `emoji` vazio) a reação da conta a uma mensagem.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::NaoEncontrado`] sem a mensagem; [`ErroAcao::Invalido`],
    /// [`ErroAcao::SemConexao`]; [`ErroAcao::Prazo`] e [`ErroAcao::Motor`] quando o envio pode
    /// ter saído.
    pub async fn reagir(&self, conversa: &str, id: &str, emoji: &str) -> Result<(), ErroAcao> {
        let (chat, mensagem) = self.mensagem_de(conversa, id).await?;
        let agora = self.servico.relogio().agora();
        let mut reacao = wa::message::ReactionMessage::default();
        reacao.key = MessageField::some(chave_de(&chat, &mensagem));
        reacao.text = Some(emoji.to_owned());
        reacao.sender_timestamp_ms = Some(agora.as_millisecond());
        let mut envio = wa::Message::default();
        envio.reaction_message = MessageField::some(reacao);
        self.enviar_ao_motor(PedidoEnvio::new(chat, envio), PRAZO_ENVIO)
            .await?;
        let gravar = Reacao {
            remetente: self.eu(),
            emoji: emoji.to_owned(),
            em: agora.as_second(),
        };
        let (c, i) = (conversa.to_owned(), id.to_owned());
        self.depois_do_envio(
            conversa,
            id,
            move |h| h.salvar_reacao(&c, &i, &gravar),
            "reação",
        )
        .await;
        Ok(())
    }

    /// Troca o texto de uma mensagem da conta (o WhatsApp aceita por cerca de 15 minutos). As
    /// menções da original continuam valendo para quem segue no texto editado.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Proibido`] com mensagem de outra pessoa, que não é texto ou que foi apagada;
    /// [`ErroAcao::NaoEncontrado`] sem a mensagem; [`ErroAcao::SemConexao`];
    /// [`ErroAcao::Recusado`], [`ErroAcao::Prazo`] e [`ErroAcao::Motor`].
    pub async fn editar(&self, conversa: &str, id: &str, texto: &str) -> Result<(), ErroAcao> {
        let (chat, mensagem) = self.mensagem_de(conversa, id).await?;
        if !mensagem.de_mim || mensagem.tipo != "texto" || mensagem.apagada {
            return Err(ErroAcao::Proibido(SO_MINHAS.to_owned()));
        }
        let bruto = self.bruto(conversa, id).await;
        let mantidas: Vec<String> = zap_regras::midia::mencoes(&bruto)
            .into_iter()
            .filter(|j| {
                let usuario = j.split('@').next().unwrap_or_default();
                texto.contains(&format!("@{usuario}"))
            })
            .collect();
        let todos = zap_regras::midia::menciona_todos(&bruto) && texto.contains("@todos");
        let editada = if mantidas.is_empty() && !todos {
            texto_simples(texto)
        } else {
            let mut contexto = wa::ContextInfo::default();
            contexto.mentioned_jid = mantidas;
            if todos {
                contexto.non_jid_mentions = Some(1);
            }
            texto_estendido(texto, contexto)
        };
        let alvo = RefMensagem::nova(chat, id, None, true)?;
        self.prazo(self.motor().editar(&alvo, editada)).await?;
        let (c, i, t) = (conversa.to_owned(), id.to_owned(), texto.to_owned());
        self.depois_do_envio(
            conversa,
            id,
            move |h| h.editar_mensagem(&c, &i, &t),
            "edição",
        )
        .await;
        Ok(())
    }

    /// Apaga para todos uma mensagem da conta.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Proibido`] com mensagem de outra pessoa ou já apagada;
    /// [`ErroAcao::NaoEncontrado`] sem a mensagem; [`ErroAcao::SemConexao`];
    /// [`ErroAcao::Recusado`], [`ErroAcao::Prazo`] e [`ErroAcao::Motor`].
    pub async fn apagar(&self, conversa: &str, id: &str) -> Result<(), ErroAcao> {
        let (chat, mensagem) = self.mensagem_de(conversa, id).await?;
        if !mensagem.de_mim || mensagem.apagada {
            return Err(ErroAcao::Proibido(SO_MINHAS.to_owned()));
        }
        let alvo = referencia(&chat, &mensagem)?;
        self.prazo(self.motor().revogar(&alvo)).await?;
        let (c, i) = (conversa.to_owned(), id.to_owned());
        self.depois_do_envio(
            conversa,
            id,
            move |h| h.apagar_mensagem(&c, &i),
            "revogação",
        )
        .await;
        Ok(())
    }

    /// Manda a mensagem (texto ou mídia, sem baixar de novo) para outras conversas, com o aviso
    /// de encaminhada e sem a citação original. Texto sai sempre do histórico, já com a edição;
    /// a mídia reaproveita o original. Os destinos são conferidos antes do primeiro envio, e a
    /// primeira falha para os destinos seguintes.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::NaoEncontrado`] sem a mensagem; [`ErroAcao::Invalido`] com mensagem apagada
    /// ou destino inválido; [`ErroAcao::SemConexao`]; [`ErroAcao::Prazo`] e
    /// [`ErroAcao::Motor`] quando o envio pode ter saído; [`ErroAcao::EnvioIncerto`] com
    /// qualquer falha depois do primeiro destino enviado.
    pub async fn encaminhar(
        &self,
        conversa: &str,
        id: &str,
        destinos: &[String],
    ) -> Result<(), ErroAcao> {
        let (_, mensagem) = self.mensagem_de(conversa, id).await?;
        if mensagem.apagada {
            return Err(invalido("mensagem apagada"));
        }
        let destinos = destinos
            .iter()
            .map(|d| parse_jid(d))
            .collect::<Result<Vec<_>, _>>()?;
        let bruto = self.bruto(conversa, id).await;
        let total = destinos.len();
        for (enviadas, destino) in destinos.into_iter().enumerate() {
            self.encaminhar_a(destino, &mensagem, &bruto)
                .await
                .map_err(|erro| em_parte(erro, enviadas, total))?;
        }
        Ok(())
    }

    /// Encaminha a `destino` e grava a cópia enviada.
    async fn encaminhar_a(
        &self,
        destino: Jid,
        mensagem: &MensagemUI,
        bruto: &[u8],
    ) -> Result<(), ErroAcao> {
        let mut envio = texto_estendido(&mensagem.texto, wa::ContextInfo::default());
        if mensagem.tipo != "texto"
            && let Some(original) = decodificar(bruto)
            && original
                .conversation
                .as_deref()
                .unwrap_or_default()
                .is_empty()
        {
            envio = original;
        }
        if mensagem.editada {
            trocar_legenda(&mut envio, &mensagem.texto);
        }
        marcar_encaminhada(&mut envio);
        let resultado = self
            .enviar_nova(destino.clone(), envio, PRAZO_ENVIO)
            .await?;
        let gravar = Mensagem {
            conversa: destino.to_non_ad().to_string(),
            id: resultado.id.clone(),
            remetente: self.eu(),
            de_mim: true,
            em: self.agora(),
            tipo: mensagem.tipo.clone(),
            texto: mensagem.texto.clone(),
            estado: "enviada".to_owned(),
            ..Mensagem::default()
        };
        self.registrar_enviada(gravar, &resultado.mensagem).await;
        Ok(())
    }

    /// Cria uma enquete; `multipla` permite escolher mais de uma opção.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] sem pergunta, com opções vazias, repetidas ou fora de 2 a 12, ou
    /// JID inválido; [`ErroAcao::SemConexao`]; [`ErroAcao::Recusado`] quando o motor não monta
    /// a enquete; [`ErroAcao::Prazo`] e [`ErroAcao::Motor`] quando o envio pode ter saído.
    pub async fn enviar_enquete(
        &self,
        conversa: &str,
        pergunta: &str,
        opcoes: &[String],
        multipla: bool,
    ) -> Result<MensagemUI, ErroAcao> {
        let pergunta = pergunta.trim();
        if pergunta.is_empty() {
            return Err(invalido("a enquete precisa de uma pergunta"));
        }
        let limpas =
            zap_regras::midia::validar_opcoes(opcoes).map_err(|e| invalido(e.to_string()))?;
        let jid = parse_jid(conversa)?;
        self.garantir_conexao().await?;
        // Sem limite de escolhas, a enquete é de múltipla escolha.
        let escolhas = u32::from(!multipla);
        let enquete = self.motor().montar_enquete(pergunta, &limpas, escolhas)?;
        let resultado = self.enviar_nova(jid.clone(), enquete, PRAZO_ENVIO).await?;
        // O voto é cifrado com a identidade com que a enquete saiu (o @lid, quando o WhatsApp
        // usa): guardar o telefone faria os outros não conseguirem ler o voto.
        let gravar = Mensagem {
            conversa: jid.to_non_ad().to_string(),
            id: resultado.id.clone(),
            remetente: resultado.remetente.to_non_ad().to_string(),
            de_mim: true,
            em: self.agora(),
            tipo: "enquete".to_owned(),
            texto: pergunta.to_owned(),
            estado: "enviada".to_owned(),
            ..Mensagem::default()
        };
        Ok(self.registrar_enviada(gravar, &resultado.mensagem).await)
    }

    /// Registra (ou troca) o voto da conta numa enquete; sem opções, retira o voto.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::NaoEncontrado`] sem a mensagem; [`ErroAcao::Invalido`] quando a mensagem
    /// não é enquete, não guarda o segredo, a opção não existe ou a enquete aceita uma resposta
    /// só; [`ErroAcao::SemConexao`]; [`ErroAcao::Recusado`], [`ErroAcao::Prazo`] e
    /// [`ErroAcao::Motor`].
    pub async fn votar(&self, conversa: &str, id: &str, opcoes: &[String]) -> Result<(), ErroAcao> {
        let (chat, mensagem) = self.mensagem_de(conversa, id).await?;
        let bruto = self.bruto(conversa, id).await;
        let enquete = zap_regras::midia::descrever(&bruto)
            .and_then(|m| m.enquete)
            .ok_or_else(|| invalido("a mensagem não é uma enquete"))?;
        let validas: HashSet<&str> = enquete.opcoes.iter().map(String::as_str).collect();
        if let Some(opcao) = opcoes.iter().find(|o| !validas.contains(o.as_str())) {
            return Err(invalido(format!("opção {opcao:?} não existe na enquete")));
        }
        if !enquete.multipla && opcoes.len() > 1 {
            return Err(invalido("esta enquete aceita uma resposta só"));
        }
        let segredo = decodificar(&bruto)
            .and_then(|m| m.message_context_info.into_option())
            .and_then(|c| c.message_secret)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalido("a enquete não guarda o segredo do voto"))?;
        // A identidade de quem criou é a gravada com a enquete (inclusive a minha: o @lid
        // quando foi assim que saiu).
        let criador = mensagem
            .remetente
            .parse::<Jid>()
            .ok()
            .or_else(|| self.motor().eu())
            .ok_or_else(|| invalido("conta sem identidade para votar"))?;
        let alvo = RefEnquete {
            mensagem: RefMensagem::nova(chat, id, Some(criador.clone()), mensagem.de_mim)?,
            criador,
            segredo,
        };
        self.prazo(self.motor().votar_enquete(&alvo, opcoes))
            .await?;
        let voto = Voto {
            votante: self.eu(),
            opcoes: opcoes.to_vec(),
            em: self.agora(),
            ..Voto::default()
        };
        let (c, i) = (conversa.to_owned(), id.to_owned());
        self.depois_do_envio(conversa, id, move |h| h.salvar_voto(&c, &i, &voto), "voto")
            .await;
        Ok(())
    }

    /// O bruto gravado da mensagem (vazio quando não há).
    async fn bruto(&self, conversa: &str, id: &str) -> Vec<u8> {
        let (c, i) = (conversa.to_owned(), id.to_owned());
        self.servico
            .banco()
            .ler(move |h| h.bruto_de(&c, &i))
            .await
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Grava o efeito de um envio que já saiu e republica a mensagem, numa tarefa própria: quem
    /// pediu pode ter desistido. A falha da gravação só vai para o log.
    async fn depois_do_envio<F>(&self, conversa: &str, id: &str, gravar: F, oque: &'static str)
    where
        F: FnOnce(&zap_historico::Historico) -> Result<(), zap_historico::ErroHistorico>
            + Send
            + 'static,
    {
        let acoes = self.clone();
        let (c, i) = (conversa.to_owned(), id.to_owned());
        let tarefa = tokio::spawn(async move {
            if let Err(erro) = acoes.servico.banco().usar(gravar).await {
                log::error!("{oque} enviada, mas não gravada: {erro}");
            }
            acoes.republicar(&c, &i).await;
        });
        if let Err(erro) = tarefa.await
            && erro.is_panic()
        {
            std::panic::resume_unwind(erro.into_panic());
        }
    }
}

/// A chave da mensagem como o WhatsApp a referencia: o autor só nas alheias de grupo.
fn chave_de(chat: &Jid, mensagem: &MensagemUI) -> wa::MessageKey {
    let mut chave = wa::MessageKey::default();
    chave.remote_jid = Some(chat.to_string());
    chave.from_me = Some(mensagem.de_mim);
    chave.id = Some(mensagem.id.clone());
    if !mensagem.de_mim && chat.is_group() && !mensagem.remetente.is_empty() {
        chave.participant = Some(mensagem.remetente.clone());
    }
    chave
}

/// Põe o aviso de encaminhada e tira a citação original e o álbum de que ela fazia parte, que só
/// existe na conversa de origem.
fn marcar_encaminhada(mensagem: &mut wa::Message) {
    if let Some(contexto) = mensagem.message_context_info.as_option_mut() {
        contexto.message_association = MessageField::none();
    }
    let mut contexto = wa::ContextInfo::default();
    contexto.is_forwarded = Some(true);
    contexto.forwarding_score = Some(1);
    let contexto = MessageField::some(contexto);
    if let Some(m) = mensagem.image_message.as_option_mut() {
        m.context_info = contexto;
    } else if let Some(m) = mensagem.video_message.as_option_mut() {
        m.context_info = contexto;
    } else if let Some(m) = mensagem.ptv_message.as_option_mut() {
        m.context_info = contexto;
    } else if let Some(m) = mensagem.audio_message.as_option_mut() {
        m.context_info = contexto;
    } else if let Some(m) = mensagem.document_message.as_option_mut() {
        m.context_info = contexto;
    } else if let Some(m) = mensagem.sticker_message.as_option_mut() {
        m.context_info = contexto;
    } else if let Some(m) = mensagem.extended_text_message.as_option_mut() {
        m.context_info = contexto;
    }
}

/// Aplica a legenda editada à mídia encaminhada.
fn trocar_legenda(mensagem: &mut wa::Message, texto: &str) {
    let legenda = Some(texto.to_owned());
    if let Some(m) = mensagem.image_message.as_option_mut() {
        m.caption = legenda;
    } else if let Some(m) = mensagem.video_message.as_option_mut() {
        m.caption = legenda;
    } else if let Some(m) = mensagem.document_message.as_option_mut() {
        m.caption = legenda;
    }
}
