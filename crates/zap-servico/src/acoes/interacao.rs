//! Menus interativos: o menu que um contato manda na conversa direta vira controles na janela, e a
//! escolha volta a ele uma vez só, como a resposta nativa do tipo do menu.

use std::collections::HashSet;

use serde::Deserialize;
use wacore_binary::Server;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use waproto::whatsapp::message::{
    ButtonsResponseMessage, InteractiveResponseMessage, ListResponseMessage, interactive_message,
    interactive_response_message, list_message, list_response_message,
};

use zap_api::{Interacao, OpcaoInteracao};
use zap_historico::ErroHistorico;
use zap_motor_contrato::{OrigemMensagem, PedidoEnvio, async_trait};

use super::{Acoes, ErroAcao, PRAZO_ENVIO, parse_jid};
use crate::erro::ErroServico;
use crate::gravador::{ExtensaoGravacao, MensagemInserida};
use crate::servico::Servico;

/// Tamanho máximo dos parâmetros JSON de um botão nativo.
const MAXIMO_PARAMETROS: usize = 8192;

/// Tamanho máximo, em bytes, do id e do título de uma opção.
pub(crate) const MAXIMO_OPCAO: usize = 256;

/// Recado do conflito: a decisão já foi tomada ou a opção não existe.
const DECISAO_ENCERRADA: &str = "decisão encerrada ou indisponível";

/// A extensão do gravador que guarda o menu recebido.
pub struct ExtensaoAcoes {
    servico: Servico,
}

impl ExtensaoAcoes {
    /// A extensão sobre o serviço da conta.
    pub fn nova(servico: Servico) -> Self {
        Self { servico }
    }

    /// O menu que pode virar controle: só o recebido ao vivo, sem edição, na conversa direta com
    /// quem o mandou, e não encaminhado.
    fn autenticada(inserida: &MensagemInserida) -> Option<Interacao> {
        let origem = &inserida.recebida.info.origem;
        if inserida.do_historico || inserida.recebida.info.editada || origem.de_mim || origem.grupo
        {
            return None;
        }
        // A conversa gravada já vem unificada no telefone.
        let conversa = &inserida.gravada.conversa;
        if remetente_direto(origem, conversa) != *conversa {
            return None;
        }
        let mensagem = inserida.recebida.mensagem.as_ref();
        if encaminhada(mensagem) {
            return None;
        }
        let mut interacao = ler_menu(mensagem)?;
        interacao.em = inserida.recebida.info.em;
        Some(interacao)
    }
}

#[async_trait]
impl ExtensaoGravacao for ExtensaoAcoes {
    async fn mensagem_inserida(&self, inserida: &MensagemInserida) {
        let Some(interacao) = Self::autenticada(inserida) else {
            return;
        };
        let (conversa, id) = (
            inserida.gravada.conversa.clone(),
            inserida.gravada.id.clone(),
        );
        if let Err(erro) = self
            .servico
            .banco()
            .usar(move |h| h.guardar_interacao(&conversa, &id, &interacao))
            .await
        {
            log::warn!("não foi possível guardar o menu interativo: {erro}");
        }
    }
}

impl Acoes {
    /// Os controles do menu `id` na conversa `chat` (o `GET .../interacao` da página), já fechados
    /// quando decididos ou vencidos. `None` quando a mensagem não é um menu autenticado (o
    /// servidor responde `null`).
    pub async fn interacao(&self, chat: &str, id: &str) -> Option<Interacao> {
        let (chat, id) = (chat.to_owned(), id.to_owned());
        let agora = self.servico.relogio().agora();
        self.servico
            .banco()
            .ler(move |h| h.ler_interacao(&chat, &id, agora))
            .await
            .ok()
    }

    /// Responde ao contato com a escolha `opcao` do menu `id`, fechando o menu antes do envio: a
    /// decisão sai no máximo uma vez, mesmo com pedidos simultâneos ou depois de reiniciar.
    ///
    /// O servidor responde 409 a qualquer falha: a decisão pode ter saído e não se repete
    /// sozinha.
    ///
    /// # Errors
    ///
    /// - [`ErroAcao::Conflito`]: o menu não existe, já foi decidido ou venceu, ou a opção não é
    ///   dele; nada foi enviado.
    /// - [`ErroAcao::SemConexao`]: o WhatsApp não voltou a conectar; nada foi enviado.
    /// - [`ErroAcao::InteracaoIncerta`]: o menu foi fechado e o envio falhou ou passou do prazo;
    ///   a decisão pode ter saído.
    /// - [`ErroAcao::Servico`]: o histórico falhou ao tomar a decisão.
    pub async fn responder_interacao(
        &self,
        chat: &str,
        id: &str,
        opcao: &str,
    ) -> Result<(), ErroAcao> {
        self.garantir_conexao().await?;
        let para = parse_jid(chat)?;
        let agora = self.servico.relogio().agora();
        let (c, i, o) = (chat.to_owned(), id.to_owned(), opcao.to_owned());
        let interacao = match self
            .servico
            .banco()
            .usar(move |h| h.tomar_interacao(&c, &i, &o, agora))
            .await
        {
            Ok(interacao) => interacao,
            Err(ErroServico::Historico(ErroHistorico::Conflito | ErroHistorico::NaoEncontrado)) => {
                return Err(ErroAcao::Conflito(DECISAO_ENCERRADA.to_owned()));
            }
            Err(erro) => return Err(erro.into()),
        };
        let Some(resposta) = montar_resposta(&interacao.tipo, chat, id, opcao) else {
            return Err(ErroAcao::Conflito(DECISAO_ENCERRADA.to_owned()));
        };
        match self
            .enviar_ao_motor(PedidoEnvio::new(para, resposta), PRAZO_ENVIO)
            .await
        {
            Ok(_) => Ok(()),
            Err(erro) => Err(ErroAcao::InteracaoIncerta(format!(
                "decisão enviada sem confirmação: {erro}"
            ))),
        }
    }
}

/// O remetente de uma conversa direta no telefone: o mesmo endereço da conversa já unificada, o
/// próprio telefone ou o telefone alternativo do `@lid`. Sem telefone conhecido, fica o `@lid`.
fn remetente_direto(origem: &OrigemMensagem, conversa: &str) -> String {
    let remetente = origem.remetente.to_non_ad();
    if remetente == origem.chat.to_non_ad() {
        return conversa.to_owned();
    }
    let alternativo = origem
        .remetente_alt
        .as_ref()
        .filter(|a| remetente.server == Server::Lid && a.server == Server::Pn);
    alternativo.unwrap_or(&remetente).to_non_ad().to_string()
}

/// A resposta nativa do tipo do menu, citando a mensagem de quem o mandou.
fn montar_resposta(tipo: &str, contato: &str, id: &str, opcao: &str) -> Option<wa::Message> {
    let mut contexto = wa::ContextInfo::default();
    contexto.stanza_id = Some(id.to_owned());
    contexto.participant = Some(contato.to_owned());
    let contexto = MessageField::some(contexto);
    let mut mensagem = wa::Message::default();
    match tipo {
        "list" => {
            let mut escolha = list_response_message::SingleSelectReply::default();
            escolha.selected_row_id = Some(opcao.to_owned());
            let mut lista = ListResponseMessage::default();
            lista.single_select_reply = MessageField::some(escolha);
            lista.context_info = contexto;
            lista.list_type = Some(list_response_message::ListType::SingleSelect);
            mensagem.list_response_message = MessageField::some(lista);
        }
        "buttons" => {
            let mut botoes = ButtonsResponseMessage::default();
            botoes.selected_button_id = Some(opcao.to_owned());
            botoes.context_info = contexto;
            mensagem.buttons_response_message = MessageField::some(botoes);
        }
        "quick_reply" | "single_select" => {
            let mut fluxo = interactive_response_message::NativeFlowResponseMessage::default();
            fluxo.name = Some(tipo.to_owned());
            fluxo.params_json = Some(serde_json::json!({ "id": opcao }).to_string());
            fluxo.version = Some(1);
            let mut interativa = InteractiveResponseMessage::default();
            interativa.context_info = contexto;
            interativa.interactive_response_message = Some(
                interactive_response_message::InteractiveResponseMessage::NativeFlowResponseMessage(
                    Box::new(fluxo),
                ),
            );
            mensagem.interactive_response_message = MessageField::some(interativa);
        }
        _ => return None,
    }
    Some(mensagem)
}

/// Se o menu veio encaminhado: dado de protocolo encaminhado nunca vira controle.
fn encaminhada(mensagem: &wa::Message) -> bool {
    let contexto = if let Some(l) = mensagem.list_message.as_option() {
        l.context_info.as_option()
    } else if let Some(b) = mensagem.buttons_message.as_option() {
        b.context_info.as_option()
    } else if let Some(i) = mensagem.interactive_message.as_option() {
        i.context_info.as_option()
    } else {
        None
    };
    contexto.is_some_and(|c| c.is_forwarded == Some(true) || c.forwarding_score.unwrap_or(0) > 0)
}

/// Os parâmetros de um botão nativo; campo desconhecido recusa o botão.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParametrosBotao {
    #[serde(default)]
    id: String,
    #[serde(default)]
    display_text: String,
    #[serde(default, rename = "title")]
    _titulo: String,
    #[serde(default)]
    sections: Vec<SecaoBotao>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecaoBotao {
    #[serde(default, rename = "title")]
    _titulo: String,
    #[serde(default)]
    rows: Vec<LinhaBotao>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinhaBotao {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default, rename = "description")]
    _descricao: String,
}

/// O menu de escolha da mensagem: lista de escolha única, botões ou
/// botões nativos de um modo só, com 2 a 4 opções de id único. `None` para o resto.
fn ler_menu(mensagem: &wa::Message) -> Option<Interacao> {
    let mut interacao = Interacao::default();
    let mut adicionar = |id: &str, titulo: &str| {
        interacao.opcoes.push(OpcaoInteracao {
            id: id.to_owned(),
            titulo: titulo.to_owned(),
        });
    };
    let tipo = if let Some(lista) = mensagem.list_message.as_option() {
        if lista.list_type != Some(list_message::ListType::SingleSelect) {
            return None;
        }
        for linha in lista.sections.iter().flat_map(|s| &s.rows) {
            adicionar(
                linha.row_id.as_deref().unwrap_or_default(),
                linha.title.as_deref().unwrap_or_default(),
            );
        }
        "list".to_owned()
    } else if let Some(botoes) = mensagem.buttons_message.as_option() {
        for botao in &botoes.buttons {
            let rotulo = botao
                .button_text
                .as_option()
                .and_then(|t| t.display_text.as_deref());
            adicionar(
                botao.button_id.as_deref().unwrap_or_default(),
                rotulo.unwrap_or_default(),
            );
        }
        "buttons".to_owned()
    } else {
        let interativa = mensagem.interactive_message.as_option()?;
        let botoes = match &interativa.interactive_message {
            Some(interactive_message::InteractiveMessage::NativeFlowMessage(fluxo)) => {
                fluxo.buttons.as_slice()
            }
            _ => &[],
        };
        let mut tipo = String::new();
        for botao in botoes {
            let nome = botao.name.as_deref().unwrap_or_default();
            if nome != "quick_reply" && nome != "single_select" {
                return None;
            }
            if !tipo.is_empty() && tipo != nome {
                return None;
            }
            nome.clone_into(&mut tipo);
            let json = botao.button_params_json.as_deref().unwrap_or_default();
            if json.len() > MAXIMO_PARAMETROS {
                return None;
            }
            let parametros: ParametrosBotao = serde_json::from_str(json).ok()?;
            if tipo == "quick_reply" {
                adicionar(&parametros.id, &parametros.display_text);
            } else {
                for linha in parametros.sections.iter().flat_map(|s| &s.rows) {
                    adicionar(&linha.id, &linha.title);
                }
            }
        }
        tipo
    };
    interacao.tipo = tipo;
    opcoes_validas(&interacao.opcoes).then_some(interacao)
}

/// De 2 a 4 opções, cada uma com id único e não vazio e título não vazio, os dois até 256 bytes.
fn opcoes_validas(opcoes: &[OpcaoInteracao]) -> bool {
    let mut vistos = HashSet::new();
    (2..=4).contains(&opcoes.len())
        && opcoes.iter().all(|o| {
            !o.id.is_empty()
                && o.id.len() <= MAXIMO_OPCAO
                && !o.titulo.trim().is_empty()
                && o.titulo.len() <= MAXIMO_OPCAO
                && vistos.insert(o.id.as_str())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quick_reply(parametros: &[&str]) -> wa::Message {
        let mut fluxo = interactive_message::NativeFlowMessage::default();
        fluxo.buttons = parametros
            .iter()
            .map(|p| {
                let mut b = interactive_message::native_flow_message::NativeFlowButton::default();
                b.name = Some("quick_reply".to_owned());
                b.button_params_json = Some((*p).to_owned());
                b
            })
            .collect();
        let mut i = wa::message::InteractiveMessage::default();
        i.interactive_message = Some(interactive_message::InteractiveMessage::NativeFlowMessage(
            Box::new(fluxo),
        ));
        let mut m = wa::Message::default();
        m.interactive_message = MessageField::some(i);
        m
    }

    #[test]
    fn botao_nativo_recusa_campo_desconhecido_e_dado_sobrando() {
        let bom = [
            r#"{"display_text":"Uma vez","id":"a"}"#,
            r#"{"display_text":"Negar","id":"b"}"#,
        ];
        assert_eq!(
            ler_menu(&quick_reply(&bom)).map(|i| i.opcoes.len()),
            Some(2)
        );
        let desconhecido = [bom[0], r#"{"display_text":"Negar","id":"b","url":"x"}"#];
        assert!(ler_menu(&quick_reply(&desconhecido)).is_none());
        let sobrando = [bom[0], r#"{"display_text":"Negar","id":"b"} {}"#];
        assert!(ler_menu(&quick_reply(&sobrando)).is_none());
    }

    #[test]
    fn opcoes_exigem_de_dois_a_quatro_ids_unicos() {
        let o = |id: &str, t: &str| OpcaoInteracao {
            id: id.to_owned(),
            titulo: t.to_owned(),
        };
        assert!(opcoes_validas(&[o("a", "A"), o("b", "B")]));
        assert!(!opcoes_validas(&[o("a", "A")]));
        assert!(!opcoes_validas(&[o("a", "A"), o("a", "B")]));
        assert!(!opcoes_validas(&[o("a", "A"), o("b", "  ")]));
        assert!(!opcoes_validas(&[o("a", "A"), o("", "B")]));
        let longo = "x".repeat(257);
        assert!(!opcoes_validas(&[o("a", "A"), o(&longo, "B")]));
        let cinco: Vec<_> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|i| o(i, "T"))
            .collect();
        assert!(!opcoes_validas(&cinco));
    }
}
