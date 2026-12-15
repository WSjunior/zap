//! Menus interativos do bot de interação: guardados só nas condições autenticadas e respondidos
//! uma vez.

use std::sync::Arc;

use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use waproto::whatsapp::message::{buttons_message, interactive_message, list_message};

use crate::apoio::{BOT_INTERACAO, DONO_AGENTE};
use zap_api::{Interacao, OpcaoInteracao};
use zap_historico::Mensagem;
use zap_motor_contrato::{
    ErroMotor, EventoMotor, InfoMensagem, LoteHistorico, MensagemRecebida, OrigemMensagem,
    ResultadoEnvio,
};
use zap_servico::{ErroAcao, ExtensaoAcoes};

use super::AmbienteAcoes;
use crate::apoio::{MARCOS, jid};

/// Ambiente com a extensão das ações na gravação e a conta do dono.
fn ambiente() -> AmbienteAcoes {
    let ambiente = AmbienteAcoes::com_extensao(|s| Arc::new(ExtensaoAcoes::nova(s.clone())));
    ambiente.motor.definir_proprio(DONO_AGENTE);
    ambiente
}

fn linha(id: &str, titulo: &str) -> list_message::Row {
    let mut r = list_message::Row::default();
    r.row_id = Some(id.to_owned());
    r.title = Some(titulo.to_owned());
    r.description = Some(String::new());
    r
}

/// A lista de escolha única do menu de aprovação.
fn lista(opcoes: &[(&str, &str)]) -> wa::Message {
    let mut secao = list_message::Section::default();
    secao.title = Some("Escolha uma opção".to_owned());
    secao.rows = opcoes.iter().map(|(id, t)| linha(id, t)).collect();
    let mut l = wa::message::ListMessage::default();
    l.title = Some("Pedido".to_owned());
    l.description = Some("untrusted <script>never execute</script>".to_owned());
    l.button_text = Some("Decidir".to_owned());
    l.list_type = Some(list_message::ListType::SingleSelect);
    l.sections = vec![secao];
    let mut m = wa::Message::default();
    m.list_message = MessageField::some(l);
    m
}

fn menu() -> wa::Message {
    lista(&[("opaque-once", "Uma vez"), ("opaque-deny", "Negar")])
}

/// Os botões nativos de um menu interativo.
fn nativo(modo: &str) -> wa::Message {
    let parametros: Vec<String> = match modo {
        "quick_reply" => vec![
            r#"{"display_text":"Uma vez","id":"opaque-once"}"#.to_owned(),
            r#"{"display_text":"Negar","id":"opaque-deny"}"#.to_owned(),
        ],
        _ => vec![
            r#"{"sections":[{"rows":[{"description":"","id":"opaque-once","title":"Uma vez"},{"description":"","id":"opaque-deny","title":"Negar"}],"title":"Teste visual"}],"title":"Decidir"}"#.to_owned(),
        ],
    };
    let mut fluxo = interactive_message::NativeFlowMessage::default();
    fluxo.message_version = Some(1);
    fluxo.buttons = parametros
        .into_iter()
        .map(|p| {
            let mut b = interactive_message::native_flow_message::NativeFlowButton::default();
            b.name = Some(modo.to_owned());
            b.button_params_json = Some(p);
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

fn botoes() -> wa::Message {
    let botao = |id: &str, texto: &str| {
        let mut rotulo = buttons_message::button::ButtonText::default();
        rotulo.display_text = Some(texto.to_owned());
        let mut b = buttons_message::Button::default();
        b.button_id = Some(id.to_owned());
        b.button_text = MessageField::some(rotulo);
        b
    };
    let mut bm = wa::message::ButtonsMessage::default();
    bm.buttons = vec![
        botao("opaque-once", "Uma vez"),
        botao("opaque-deny", "Negar"),
    ];
    let mut m = wa::Message::default();
    m.buttons_message = MessageField::some(bm);
    m
}

/// Mensagem do bot na conversa direta com ele, em 1000 (o relógio do ambiente).
fn do_bot(id: &str, mensagem: wa::Message) -> MensagemRecebida {
    MensagemRecebida {
        mensagem: Arc::new(mensagem),
        info: InfoMensagem {
            origem: OrigemMensagem {
                chat: jid(BOT_INTERACAO),
                remetente: jid(BOT_INTERACAO),
                ..OrigemMensagem::default()
            },
            id: id.to_owned(),
            em: 1000,
            ..InfoMensagem::default()
        },
        expiracao_efemera: None,
    }
}

async fn gravar(ambiente: &AmbienteAcoes, recebida: MensagemRecebida) {
    use zap_motor_contrato::GravadorDuravel as _;
    ambiente
        .gravador
        .gravar_lote(&[recebida])
        .await
        .expect("gravar o lote");
}

#[tokio::test]
async fn decisao_local_retorna_lista_nativa_uma_vez() {
    let ambiente = ambiente();
    gravar(&ambiente, do_bot("original", menu())).await;

    let ui = ambiente
        .acoes
        .interacao(BOT_INTERACAO, "original")
        .await
        .expect("controles reais");
    assert_eq!(ui.opcoes.len(), 2);
    let forjada = ambiente
        .acoes
        .responder_interacao(BOT_INTERACAO, "original", "forged")
        .await;
    assert!(
        matches!(forjada, Err(ErroAcao::Conflito(_))),
        "opção forjada: {forjada:?}"
    );

    ambiente
        .acoes
        .responder_interacao(BOT_INTERACAO, "original", &ui.opcoes[0].id)
        .await
        .expect("responder");

    let enviadas = ambiente.enviadas();
    assert_eq!(enviadas.len(), 1);
    let r = enviadas[0]
        .list_response_message
        .as_option()
        .expect("resposta de lista");
    assert_eq!(
        r.context_info
            .as_option()
            .and_then(|c| c.stanza_id.as_deref()),
        Some("original")
    );
    assert_eq!(
        r.single_select_reply
            .as_option()
            .and_then(|s| s.selected_row_id.as_deref()),
        Some("opaque-once")
    );
    let repeticao = ambiente
        .acoes
        .responder_interacao(BOT_INTERACAO, "original", &ui.opcoes[1].id)
        .await;
    assert!(repeticao.is_err(), "repetição aceita");
    let fechada = ambiente
        .acoes
        .interacao(BOT_INTERACAO, "original")
        .await
        .expect("interação");
    assert!(fechada.fechada, "fechada de forma durável");
    assert_eq!(
        fechada.escolhida.as_deref(),
        Some("opaque-once"),
        "a primeira escolha fica guardada"
    );
}

#[tokio::test]
async fn interacao_editada_desembrulhada_nao_cria_controles() {
    let ambiente = ambiente();
    let mut editada = do_bot("edited-card", menu());
    editada.info.editada = true;

    gravar(&ambiente, editada).await;

    assert!(
        ambiente
            .acoes
            .interacao(BOT_INTERACAO, "edited-card")
            .await
            .is_none(),
        "cartão editado virou controle"
    );
}

#[tokio::test]
async fn interacao_fronteiras_autenticadas() {
    for modo in [
        "other-chat",
        "group",
        "forward",
        "history",
        "fromme",
        "expired",
        "edited",
        "deleted",
        "lid",
        "unknown-lid",
        "single_select",
        "quick_reply",
        "buttons",
    ] {
        let ambiente = ambiente();
        let mut m = match modo {
            "single_select" | "quick_reply" => nativo(modo),
            "buttons" => botoes(),
            _ => menu(),
        };
        if modo == "forward" {
            let mut ci = wa::ContextInfo::default();
            ci.is_forwarded = Some(true);
            m.list_message.get_or_insert_default().context_info = MessageField::some(ci);
        }
        let mut e = do_bot("original", m);
        match modo {
            "other-chat" => {
                e.info.origem.chat = jid(MARCOS);
                e.info.origem.remetente = jid(MARCOS);
            }
            "group" => e.info.origem.grupo = true,
            "fromme" => e.info.origem.de_mim = true,
            "expired" => e.info.em = 1000 - 6 * 60,
            "lid" | "unknown-lid" => {
                e.info.origem.remetente = jid("12345@lid");
                e.info.origem.chat = jid("12345@lid");
                if modo == "lid" {
                    e.info.origem.remetente_alt = Some(jid(BOT_INTERACAO));
                }
            }
            _ => {}
        }
        if modo == "history" {
            ambiente
                .gravador
                .tratar(EventoMotor::Historico(Box::new(LoteHistorico {
                    tipo: waproto::whatsapp::history_sync::HistorySyncType::RECENT,
                    id_pedido: None,
                    conversas: vec![zap_motor_contrato::ConversaHistorico {
                        jid: jid(BOT_INTERACAO),
                        nome: None,
                        nome_exibicao: None,
                        nao_lidas: None,
                        mensagens: vec![zap_motor_contrato::MensagemHistorico {
                            mensagem: e,
                            estrelada: false,
                            votos: Vec::new(),
                        }],
                    }],
                    nomes: Vec::new(),
                    pares_lid: Vec::new(),
                })))
                .await;
        } else {
            gravar(&ambiente, e).await;
        }
        if modo == "edited" {
            ambiente
                .historico
                .editar_mensagem(BOT_INTERACAO, "original", "alterado")
                .expect("editar");
        }
        if modo == "deleted" {
            ambiente
                .historico
                .apagar_mensagem(BOT_INTERACAO, "original")
                .expect("apagar");
        }

        let permitido = matches!(modo, "lid" | "single_select" | "quick_reply" | "buttons");
        let r = ambiente
            .acoes
            .responder_interacao(BOT_INTERACAO, "original", "opaque-once")
            .await;

        assert_eq!(r.is_ok(), permitido, "{modo}: {r:?}");
        let enviadas = ambiente.enviadas();
        if !permitido {
            assert!(enviadas.is_empty(), "{modo}: envio sem autorização");
            continue;
        }
        let resposta = &enviadas[0];
        match modo {
            "buttons" => assert_eq!(
                resposta
                    .buttons_response_message
                    .as_option()
                    .and_then(|b| b.selected_button_id.as_deref()),
                Some("opaque-once"),
                "tipo nativo"
            ),
            "single_select" | "quick_reply" => {
                let i = resposta
                    .interactive_response_message
                    .as_option()
                    .expect("resposta interativa");
                let Some(
                    wa::message::interactive_response_message::InteractiveResponseMessage::NativeFlowResponseMessage(
                        fluxo,
                    ),
                ) = &i.interactive_response_message
                else {
                    panic!("{modo}: sem resposta de fluxo nativo");
                };
                assert_eq!(fluxo.name.as_deref(), Some(modo), "modo nativo");
                assert_eq!(
                    fluxo.params_json.as_deref(),
                    Some(r#"{"id":"opaque-once"}"#)
                );
            }
            _ => assert!(resposta.list_response_message.is_set(), "{modo}"),
        }
    }
}

#[tokio::test]
async fn interacao_concorrente_e_ack_incerto_fecham() {
    let ambiente = ambiente();
    ambiente.salvar(Mensagem {
        conversa: BOT_INTERACAO.to_owned(),
        remetente: BOT_INTERACAO.to_owned(),
        id: "original".to_owned(),
        tipo: "interativo".to_owned(),
        em: 1000,
        ..Mensagem::default()
    });
    ambiente
        .historico
        .guardar_interacao(
            BOT_INTERACAO,
            "original",
            &Interacao {
                tipo: "list".to_owned(),
                em: 1000,
                opcoes: vec![
                    OpcaoInteracao {
                        id: "a".to_owned(),
                        titulo: "A".to_owned(),
                    },
                    OpcaoInteracao {
                        id: "b".to_owned(),
                        titulo: "B".to_owned(),
                    },
                ],
                fechada: false,
                escolhida: None,
            },
        )
        .expect("guardar interação");
    for _ in 0..8 {
        ambiente.motor.programar(
            "enviar",
            Err::<ResultadoEnvio, _>(ErroMotor::Motor("uncertain".to_owned())),
        );
    }

    let mut tarefas = Vec::new();
    for _ in 0..8 {
        let acoes = ambiente.acoes.clone();
        tarefas.push(tokio::spawn(async move {
            acoes
                .responder_interacao(BOT_INTERACAO, "original", "a")
                .await
        }));
    }
    let mut incertas = 0;
    for tarefa in tarefas {
        if let Err(ErroAcao::InteracaoIncerta(_)) = tarefa.await.expect("tarefa") {
            incertas += 1;
        }
    }

    assert_eq!(ambiente.chamadas("enviar").len(), 1, "um envio só");
    assert_eq!(
        incertas, 1,
        "a falha depois de tomar a decisão é incerta (409)"
    );
    let i = ambiente.acoes.interacao(BOT_INTERACAO, "original").await;
    assert!(i.is_some_and(|i| i.fechada), "o ACK incerto não reabre");
}
