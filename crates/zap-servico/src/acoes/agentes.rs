//! Envios de uma conta de agente pelo socket e o menu de aprovação que o agente manda ao dono.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use wacore_binary::Server;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use waproto::whatsapp::message::list_message;

use zap_api::{MensagemUI, PedidoEnvio, RespostaEnvio};
use zap_motor_contrato::{ErroMotor, PedidoEnvio as PedidoMotor};
use zap_regras::contas;
use zap_regras::destino::{self, ErroDestino};

use super::{Acoes, EnvioMidia, ErroAcao, PRAZO_ENVIO, invalido, parse_jid};
use crate::tarefa::aguardar;

/// Título da seção única do menu de aprovação.
const SECAO_MENU: &str = "Escolha uma opção";

impl Acoes {
    /// Atende o `POST /enviar` do socket (os agentes, os avisos e os agendamentos) e o envio da
    /// ponte de agente: resolve o destino, confere que a conta participa do grupo, envia e registra o
    /// resultado na estatística, sem o conteúdo (o menu de aprovação fica fora dela).
    ///
    /// O tipo vazio é `texto` e a origem vazia é `manual`. O arquivo da mídia vem em base64 e o
    /// texto vira a legenda. O prazo é o do socket para o tipo (`zap_sock::prazo_envio`).
    ///
    /// # Errors
    ///
    /// - [`ErroAcao::Invalido`]: tipo ou origem fora das opções, mídia sem arquivo ou com base64
    ///   inválido, destino vazio, desconhecido, ambíguo ou `@lid` fora dos contatos, grupo de que
    ///   a conta não participa, menu de aprovação fora da conversa do dono ou malformado; nada
    ///   foi enviado.
    /// - [`ErroAcao::Recusado`]: a participação no grupo não pôde ser confirmada, ou o motor
    ///   recusou o pedido; nada foi enviado.
    /// - Os erros do envio de cada tipo ([`Acoes::enviar_texto`], [`Acoes::enviar_enquete`] e
    ///   [`Acoes::enviar_midia`]), e [`ErroAcao::Prazo`] quando o prazo do socket vence: a
    ///   mensagem pode ter saído.
    pub async fn enviar_pedido(&self, mut pedido: PedidoEnvio) -> Result<RespostaEnvio, ErroAcao> {
        if pedido.tipo.is_empty() {
            "texto".clone_into(&mut pedido.tipo);
        }
        if pedido.origem.is_empty() {
            "manual".clone_into(&mut pedido.origem);
        }
        let midia = tipo_midia(&pedido.tipo);
        if !midia && !matches!(pedido.tipo.as_str(), "texto" | "enquete" | "aprovacao") {
            return Err(invalido("tipo de envio inválido"));
        }
        let arquivo = if midia {
            // Até 133 MB de base64: a decodificação roda fora da thread assíncrona.
            let base64 = std::mem::take(&mut pedido.arquivo);
            let dados = aguardar(tokio::task::spawn_blocking(move || {
                STANDARD.decode(base64.as_bytes())
            }))
            .await
            .map_err(|e| invalido(format!("arquivo inválido: {e}")))?;
            if dados.is_empty() {
                return Err(invalido("envio de mídia sem arquivo"));
            }
            dados
        } else {
            Vec::new()
        };
        if !matches!(pedido.origem.as_str(), "manual" | "aviso" | "agendamento") {
            return Err(invalido("origem de envio inválida"));
        }
        // A espera da reconexão vem antes do prazo do envio: vencido nela, o prazo daria como
        // incerto um envio que nem começou.
        let prazo = zap_sock::prazo_envio(&pedido);
        let resultado = match self.garantir_conexao().await {
            Ok(()) => tokio::time::timeout(prazo, self.despachar(&pedido, arquivo))
                .await
                .unwrap_or(Err(ErroAcao::Prazo(prazo))),
            Err(erro) => Err(erro),
        };
        // O menu de aprovação não entra na estatística, que só conta mensagens comuns.
        if pedido.tipo != "aprovacao" {
            let (id, motivo) = match &resultado {
                Ok(resposta) => (resposta.id.clone(), String::new()),
                Err(erro) => (String::new(), erro.to_string()),
            };
            self.registrar_envio(pedido, id, motivo).await;
        }
        resultado
    }

    async fn despachar(
        &self,
        pedido: &PedidoEnvio,
        arquivo: Vec<u8>,
    ) -> Result<RespostaEnvio, ErroAcao> {
        if pedido.tipo == "aprovacao" {
            return self.enviar_menu_aprovacao(pedido).await;
        }
        let candidatos = self.servico.banco().ler(|h| h.candidatos()).await?;
        let alvo = match destino::resolver(&pedido.para, &candidatos) {
            Ok(contato) => contato.jid,
            Err(ErroDestino::NaoEncontrado) => contas::normalizar_destino(&pedido.para)
                .map_err(|_| invalido(ErroDestino::NaoEncontrado.to_string()))?,
            Err(erro) => return Err(invalido(erro.to_string())),
        };
        let jid = parse_jid(&alvo)?;
        let conversa = jid.to_string();
        if jid.server == Server::Lid && !candidatos.iter().any(|c| c.jid == conversa) {
            return Err(invalido(
                "destino LID não pertence aos contatos desta conta",
            ));
        }
        if jid.server == Server::Group {
            self.conferir_participacao(&jid).await?;
        }
        let mensagem: MensagemUI = if pedido.tipo == "enquete" {
            self.enviar_enquete(&conversa, &pedido.texto, &pedido.opcoes, pedido.multipla)
                .await?
        } else if tipo_midia(&pedido.tipo) {
            let envio = EnvioMidia {
                tipo: pedido.tipo.clone(),
                mime: pedido.mime.clone(),
                nome: pedido.nome.clone(),
                legenda: pedido.texto.clone(),
                cita_id: String::new(),
                dados: arquivo,
            };
            self.enviar_midia(&conversa, envio).await?
        } else {
            self.enviar_texto(&conversa, &pedido.texto, "", &pedido.mencoes)
                .await?
        };
        Ok(RespostaEnvio {
            id: mensagem.id,
            em: self.servico.horario(mensagem.em),
        })
    }

    /// A conta dos agentes participa do grupo, pelo telefone ou pelo `@lid`.
    async fn conferir_participacao(&self, grupo: &wacore_binary::Jid) -> Result<(), ErroAcao> {
        let info = self.motor().buscar_grupo(grupo).await.map_err(|erro| {
            ErroAcao::Recusado(ErroMotor::Motor(format!(
                "não foi possível confirmar a participação da conta de agente no grupo: {erro}"
            )))
        })?;
        let eu = self.motor().eu().map(|j| j.to_non_ad());
        let meu_lid = self.motor().meu_lid().map(|j| j.to_non_ad());
        let minha = |jid: &wacore_binary::Jid| {
            let jid = jid.to_non_ad();
            eu.as_ref() == Some(&jid) || meu_lid.as_ref() == Some(&jid)
        };
        let participa = info.participantes.iter().any(|p| {
            minha(&p.jid)
                || p.telefone.as_ref().is_some_and(minha)
                || p.lid.as_ref().is_some_and(minha)
        });
        if participa {
            Ok(())
        } else {
            Err(invalido("a conta de agente não participa deste grupo"))
        }
    }

    /// Envia o menu de aprovação ao dono, com o controle registrado antes do envio: a escolha
    /// pode chegar enquanto o envio ainda espera a confirmação.
    async fn enviar_menu_aprovacao(&self, pedido: &PedidoEnvio) -> Result<RespostaEnvio, ErroAcao> {
        let Some(politica) = self
            .servico
            .politica()
            .await
            .filter(|p| p.e_dono(&pedido.para))
        else {
            return Err(invalido("menu restrito à conversa com o dono"));
        };
        let (mensagem, ids) = montar_menu_aprovacao(pedido)?;
        let jid = parse_jid(&pedido.para)?;
        self.garantir_conexao().await?;
        let id = self.motor().gerar_id_mensagem();
        let agora = self.servico.relogio().agora();
        let (registro, para) = (id.clone(), pedido.para.clone());
        self.servico
            .banco()
            .usar(move |h| h.registrar_menu_aprovacao(&politica, &registro, &para, &ids, agora))
            .await?;
        self.enviar_ao_motor(
            PedidoMotor::new(jid, mensagem).com_id(id.clone()),
            PRAZO_ENVIO,
        )
        .await?;
        Ok(RespostaEnvio {
            id,
            em: self.servico.horario(self.agora()),
        })
    }

    /// Grava o envio na estatística, sem o conteúdo. A gravação termina numa tarefa própria
    /// mesmo que quem pediu desista, e a falha só vai ao log: depois de aceito pelo WhatsApp, uma
    /// falha da estatística não pode induzir novo envio.
    async fn registrar_envio(&self, pedido: PedidoEnvio, id: String, motivo: String) {
        let em = self.agora();
        let banco = self.servico.banco().clone();
        let tarefa = tokio::spawn(async move {
            banco
                .usar(move |h| {
                    h.registrar_envio(
                        &pedido.origem,
                        &pedido.agente,
                        &pedido.tipo,
                        &id,
                        &motivo,
                        em,
                    )
                })
                .await
        });
        if let Err(erro) = aguardar(tarefa).await {
            log::warn!("falha ao registrar estatísticas do envio: {erro}");
        }
    }
}

/// Os tipos de mídia do pedido de envio: os que levam arquivo.
pub(crate) fn tipo_midia(tipo: &str) -> bool {
    matches!(tipo, "imagem" | "video" | "audio" | "documento")
}

/// A lista de escolha única do menu e os ids das opções.
fn montar_menu_aprovacao(pedido: &PedidoEnvio) -> Result<(wa::Message, Vec<String>), ErroAcao> {
    let Some(menu) = pedido
        .menu
        .as_ref()
        .filter(|m| (2..=4).contains(&m.opcoes.len()))
    else {
        return Err(invalido("menu exige 2 a 4 opções"));
    };
    if menu.titulo.trim().is_empty()
        || menu.botao.trim().is_empty()
        || pedido.texto.trim().is_empty()
    {
        return Err(invalido("menu vazio"));
    }
    let mut ids: Vec<String> = Vec::with_capacity(menu.opcoes.len());
    let mut linhas = Vec::with_capacity(menu.opcoes.len());
    for opcao in &menu.opcoes {
        if opcao.id.is_empty() || ids.contains(&opcao.id) || opcao.titulo.trim().is_empty() {
            return Err(invalido("opção inválida"));
        }
        ids.push(opcao.id.clone());
        let mut linha = list_message::Row::default();
        linha.row_id = Some(opcao.id.clone());
        linha.title = Some(opcao.titulo.clone());
        linha.description = Some(opcao.descricao.clone());
        linhas.push(linha);
    }
    let mut secao = list_message::Section::default();
    secao.title = Some(SECAO_MENU.to_owned());
    secao.rows = linhas;
    let mut lista = wa::message::ListMessage::default();
    lista.title = Some(menu.titulo.clone());
    lista.description = Some(pedido.texto.clone());
    lista.button_text = Some(menu.botao.clone());
    lista.list_type = Some(list_message::ListType::SingleSelect);
    lista.sections = vec![secao];
    let mut mensagem = wa::Message::default();
    mensagem.list_message = MessageField::some(lista);
    Ok((mensagem, ids))
}
