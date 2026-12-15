//! O que a gravação de uma conta de agente faz pela ponte: a escolha do dono num menu de
//! aprovação, a citação de um menu, os interativos recebidos e a menção do dono no grupo.

use std::sync::{Arc, Mutex};

use jiff::Timestamp;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use waproto::whatsapp::message::{buttons_message, interactive_message, list_message};

use crate::apoio::{BOT_INTERACAO, DONO_AGENTE, GRUPO_AGENTE, politica};
use zap_api::{EscolhaAprovacao, MenuAprovacao, OpcaoAprovacao, PedidoEnvio};
use zap_historico::Historico;
use zap_motor_contrato::{
    ConversaHistorico, EventoMotor, GravadorDuravel as _, InfoMensagem, LoteHistorico,
    MensagemHistorico, MensagemRecebida, OrigemMensagem,
};
use zap_servico::{ExtensaoAcoes, Gravador};

use super::AmbienteAgente;
use crate::acoes::AmbienteAcoes;
use crate::apoio::{GRUPO, MARCOS, TELEFONE_PROPRIO, jid, msg_grupo};

/// 1000 s, o relógio do ambiente.
fn agora() -> Timestamp {
    Timestamp::from_second(1000).expect("instante dos testes")
}

/// Mensagem recebida na conversa direta `chat`, em 1000.
fn direta(id: &str, chat: &str, de: &str, mensagem: wa::Message) -> MensagemRecebida {
    MensagemRecebida {
        mensagem: Arc::new(mensagem),
        info: InfoMensagem {
            origem: OrigemMensagem {
                chat: jid(chat),
                remetente: jid(de),
                ..OrigemMensagem::default()
            },
            id: id.to_owned(),
            em: 1000,
            ..InfoMensagem::default()
        },
        expiracao_efemera: None,
    }
}

/// A escolha `opcao` na lista `original`.
fn escolha(original: &str, opcao: &str, encaminhada: bool) -> wa::Message {
    let mut resposta = wa::message::list_response_message::SingleSelectReply::default();
    resposta.selected_row_id = Some(opcao.to_owned());
    let mut contexto = wa::ContextInfo::default();
    contexto.stanza_id = Some(original.to_owned());
    contexto.is_forwarded = Some(encaminhada);
    let mut lista = wa::message::ListResponseMessage::default();
    lista.single_select_reply = MessageField::some(resposta);
    lista.context_info = MessageField::some(contexto);
    let mut m = wa::Message::default();
    m.list_response_message = MessageField::some(lista);
    m
}

/// A escolha do dono na conversa dele.
fn do_dono(id: &str, original: &str, opcao: &str) -> MensagemRecebida {
    direta(
        id,
        DONO_AGENTE,
        DONO_AGENTE,
        escolha(original, opcao, false),
    )
}

/// A lista de escolha única do menu de aprovação.
fn lista(texto: &str, opcoes: &[(&str, &str)]) -> wa::Message {
    let mut secao = list_message::Section::default();
    secao.title = Some("Escolha uma opção".to_owned());
    secao.rows = opcoes
        .iter()
        .map(|(id, titulo)| {
            let mut r = list_message::Row::default();
            r.row_id = Some((*id).to_owned());
            r.title = Some((*titulo).to_owned());
            r.description = Some(String::new());
            r
        })
        .collect();
    let mut l = wa::message::ListMessage::default();
    l.title = Some("Teste".to_owned());
    l.description = Some(texto.to_owned());
    l.button_text = Some("Escolher".to_owned());
    l.list_type = Some(list_message::ListType::SingleSelect);
    l.sections = vec![secao];
    let mut m = wa::Message::default();
    m.list_message = MessageField::some(l);
    m
}

/// Os botões nativos de um menu interativo, com o corpo e o título do menu.
fn nativo(modo: &str, texto: &str, opcoes: &[(&str, &str)]) -> wa::Message {
    let parametros: Vec<String> = if modo == "quick_reply" {
        opcoes
            .iter()
            .map(|(id, titulo)| serde_json::json!({"display_text": titulo, "id": id}).to_string())
            .collect()
    } else {
        let linhas: Vec<serde_json::Value> = opcoes
            .iter()
            .map(|(id, titulo)| serde_json::json!({"id": id, "title": titulo, "description": ""}))
            .collect();
        vec![
            serde_json::json!({"title": "Escolher", "sections": [{"title": "Teste visual", "rows": linhas}]})
                .to_string(),
        ]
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
    let mut corpo = interactive_message::Body::default();
    corpo.text = Some(texto.to_owned());
    let mut cabecalho = interactive_message::Header::default();
    cabecalho.title = Some("Teste".to_owned());
    let mut i = wa::message::InteractiveMessage::default();
    i.body = MessageField::some(corpo);
    i.header = MessageField::some(cabecalho);
    i.interactive_message = Some(interactive_message::InteractiveMessage::NativeFlowMessage(
        Box::new(fluxo),
    ));
    let mut m = wa::Message::default();
    m.interactive_message = MessageField::some(i);
    m
}

/// Os botões antigos: um com o ID opaco, outro sem ID.
fn botoes(texto: &str) -> wa::Message {
    let botao = |id: Option<&str>, rotulo: &str| {
        let mut texto_botao = buttons_message::button::ButtonText::default();
        texto_botao.display_text = Some(rotulo.to_owned());
        let mut b = buttons_message::Button::default();
        b.button_id = id.map(str::to_owned);
        b.button_text = MessageField::some(texto_botao);
        b
    };
    let mut bm = wa::message::ButtonsMessage::default();
    bm.content_text = Some(texto.to_owned());
    bm.buttons = vec![botao(Some("forged-nonce"), "Uma vez"), botao(None, "Negar")];
    let mut m = wa::Message::default();
    m.buttons_message = MessageField::some(bm);
    m
}

async fn gravar(gravador: &Gravador, recebida: MensagemRecebida) {
    gravador
        .gravar_lote(&[recebida])
        .await
        .expect("gravar o lote");
}

/// Grava a mensagem como parte de um lote do histórico.
async fn gravar_do_historico(gravador: &Gravador, recebida: MensagemRecebida) {
    let conversa = recebida.info.origem.chat.clone();
    gravador
        .tratar(EventoMotor::Historico(Box::new(LoteHistorico {
            tipo: wa::history_sync::HistorySyncType::RECENT,
            id_pedido: None,
            conversas: vec![ConversaHistorico {
                jid: conversa,
                nome: None,
                nome_exibicao: None,
                nao_lidas: None,
                mensagens: vec![MensagemHistorico {
                    mensagem: recebida,
                    estrelada: false,
                    votos: Vec::new(),
                }],
            }],
            nomes: Vec::new(),
            pares_lid: Vec::new(),
        })))
        .await;
}

/// Os IDs da fila do agente, com o dono como único autorizado.
fn fila(historico: &Historico) -> Vec<String> {
    historico
        .pendentes_agente(&politica(&[]), 0, agora())
        .expect("fila")
        .into_iter()
        .map(|e| e.mensagem.id)
        .collect()
}

fn registrar_menu(historico: &Historico, id: &str, opcoes: &[&str]) {
    let opcoes: Vec<String> = opcoes.iter().map(|o| (*o).to_owned()).collect();
    historico
        .registrar_menu_aprovacao(&politica(&[]), id, DONO_AGENTE, &opcoes, agora())
        .expect("registrar menu");
}

fn escolha_de(historico: &Historico, id: &str) -> Option<EscolhaAprovacao> {
    historico.escolha_aprovacao(id).expect("ler escolha")
}

fn escolhida(id: &str, resposta_a: &str) -> Option<EscolhaAprovacao> {
    Some(EscolhaAprovacao {
        id: id.to_owned(),
        resposta_a: resposta_a.to_owned(),
    })
}

#[tokio::test]
async fn citacao_de_menu_nao_persiste_corpo_nem_cria_escolha() {
    let a = AmbienteAgente::novo();
    let menu = {
        let mut l = wa::message::ListMessage::default();
        l.description = Some("secret-test-command".to_owned());
        let mut m = wa::Message::default();
        m.list_message = MessageField::some(l);
        m
    };
    let mut contexto = wa::ContextInfo::default();
    contexto.stanza_id = Some("original".to_owned());
    contexto.quoted_message = MessageField::some(menu);
    let mut texto = wa::message::ExtendedTextMessage::default();
    texto.text = Some("resposta textual".to_owned());
    texto.context_info = MessageField::some(contexto);
    let mut mensagem = wa::Message::default();
    mensagem.extended_text_message = MessageField::some(texto);
    let recebida = msg_grupo("quote", MARCOS, false, 1000, mensagem);
    let original = Arc::clone(&recebida.mensagem);

    gravar(&a.base.gravador, recebida).await;

    let bruto = a
        .base
        .historico
        .bruto_de(GRUPO, "quote")
        .expect("ler bruto")
        .expect("citação gravada");
    let contem = |agulha: &[u8]| bruto.windows(agulha.len()).any(|j| j == agulha);
    assert!(
        !contem(b"secret-test-command"),
        "corpo privado da lista gravado na citação"
    );
    assert!(contem("[Aprovação]".as_bytes()), "citação sem o texto fixo");
    assert_eq!(
        escolha_de(&a.base.historico, "quote"),
        None,
        "citação virou escolha"
    );
    let descricao = original
        .extended_text_message
        .as_option()
        .and_then(|t| t.context_info.as_option())
        .and_then(|c| c.quoted_message.as_option())
        .and_then(|q| q.list_message.as_option())
        .and_then(|l| l.description.as_deref());
    assert_eq!(
        descricao,
        Some("secret-test-command"),
        "mudou o evento original"
    );
}

#[tokio::test]
async fn escolha_durante_envio_antes_do_ack_nao_se_perde() {
    let a = AmbienteAgente::novo();
    let h = Arc::clone(&a.base.historico);
    registrar_menu(&h, "outro-menu", &["outro-nonce"]);
    a.base
        .motor
        .programar("gerar_id_mensagem", "menu-nativo".to_owned());
    let no_meio = Arc::new(Mutex::new(Vec::new()));
    let (gravador, historico, anotar) = (
        a.base.gravador.clone(),
        Arc::clone(&h),
        Arc::clone(&no_meio),
    );
    // As escolhas chegam enquanto o envio do menu espera a confirmação. O gancho do motor é
    // síncrono: a gravação roda noutra thread, com um runtime próprio, e o envio espera por ela.
    a.base.motor.ao_chamar("enviar", move || {
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime da gravação");
            runtime.block_on(async {
                for (id, original, opcao, de) in [
                    ("id-errado", "inexistente", "nonce-uma-vez", DONO_AGENTE),
                    ("nonce-errado", "menu-nativo", "outro-nonce", DONO_AGENTE),
                    ("forjado", "menu-nativo", "nonce-uma-vez", MARCOS),
                    (
                        "clique-antes-ack",
                        "menu-nativo",
                        "nonce-uma-vez",
                        DONO_AGENTE,
                    ),
                ] {
                    let e = direta(id, DONO_AGENTE, de, escolha(original, opcao, false));
                    gravar(&gravador, e).await;
                }
                anotar.lock().expect("trava").extend(fila(&historico));
                // A repetição do evento e a outra opção do mesmo menu são de uso único.
                gravar(
                    &gravador,
                    do_dono("clique-antes-ack", "menu-nativo", "nonce-uma-vez"),
                )
                .await;
                gravar(
                    &gravador,
                    do_dono("replay-antes-ack", "menu-nativo", "nonce-negar"),
                )
                .await;
            });
        })
        .join()
        .expect("gravação durante o envio");
    });
    let pedido = PedidoEnvio {
        para: DONO_AGENTE.to_owned(),
        tipo: "aprovacao".to_owned(),
        origem: "aviso".to_owned(),
        texto: "secret-test-command".to_owned(),
        menu: Some(MenuAprovacao {
            titulo: "Permissão".to_owned(),
            botao: "Escolher".to_owned(),
            opcoes: vec![
                OpcaoAprovacao {
                    id: "nonce-uma-vez".to_owned(),
                    titulo: "Uma vez".to_owned(),
                    ..OpcaoAprovacao::default()
                },
                OpcaoAprovacao {
                    id: "nonce-negar".to_owned(),
                    titulo: "Negar".to_owned(),
                    ..OpcaoAprovacao::default()
                },
            ],
        }),
        ..PedidoEnvio::default()
    };

    let r = a
        .base
        .acoes
        .enviar_pedido(pedido)
        .await
        .expect("envio do menu");

    assert_eq!(r.id, "menu-nativo");
    let enviados = a.base.motor.enviados();
    assert_eq!(enviados.len(), 1, "envio nativo único");
    assert_eq!(
        enviados[0].id.as_deref(),
        Some("menu-nativo"),
        "envio sem o ID"
    );
    assert_eq!(
        *no_meio.lock().expect("trava"),
        ["clique-antes-ack"],
        "escolha antes do ACK perdida ou indevida"
    );
    // Repete o registro depois do ACK, como a ponte: não reabre o controle consumido.
    registrar_menu(&h, &r.id, &["nonce-uma-vez", "nonce-negar"]);
    gravar(
        &a.base.gravador,
        do_dono("replay-apos-ack", &r.id, "nonce-negar"),
    )
    .await;
    assert_eq!(fila(&h), ["clique-antes-ack"], "controle usado reaberto");
    assert_eq!(
        escolha_de(&h, "clique-antes-ack"),
        escolhida("nonce-uma-vez", "menu-nativo")
    );
    assert!(
        h.mensagem_por_id(DONO_AGENTE, &r.id).is_err(),
        "corpo privado do menu gravado"
    );
}

#[tokio::test]
async fn escolha_antes_do_registro_do_controle_nao_e_reprocessada() {
    let a = AmbienteAgente::novo();
    let h = &a.base.historico;
    let clique = do_dono("clique-cedo", "menu-cedo", "nonce-cedo");

    gravar(&a.base.gravador, clique.clone()).await;
    registrar_menu(h, "menu-cedo", &["nonce-cedo"]);

    assert!(fila(h).is_empty(), "escolha sem controle publicada");
    assert_eq!(
        escolha_de(h, "clique-cedo"),
        None,
        "evento anterior recuperado"
    );
    // O mesmo evento depois do registro é aceito: a perda anterior é de ordem, não de identidade.
    gravar(&a.base.gravador, clique).await;
    assert_eq!(
        fila(h),
        ["clique-cedo"],
        "escolha com controle não publicada"
    );
}

#[tokio::test]
async fn escolha_de_aprovacao_somente_do_evento_direto_registrado() {
    let a = AmbienteAgente::novo();
    let h = &a.base.historico;
    registrar_menu(h, "original", &["opaca"]);
    for (id, de, original, opcao) in [
        ("terceiro", MARCOS, "original", "opaca"),
        ("grupo", DONO_AGENTE, "original", "opaca"),
        ("outroID", DONO_AGENTE, "outro", "opaca"),
        ("opcao", DONO_AGENTE, "original", "inventada"),
        ("forward", DONO_AGENTE, "original", "opaca"),
        ("valida", DONO_AGENTE, "original", "opaca"),
        ("replay", DONO_AGENTE, "original", "opaca"),
    ] {
        let mut e = direta(
            id,
            DONO_AGENTE,
            de,
            escolha(original, opcao, id == "forward"),
        );
        if id == "grupo" {
            e.info.origem.grupo = true;
            e.info.origem.chat = jid("123@g.us");
        }
        gravar(&a.base.gravador, e).await;
    }
    let mut comando = wa::Message::default();
    comando.conversation =
        Some(r#"/approve opaca {"id":"opaca","resposta_a":"original"}"#.to_owned());
    gravar(
        &a.base.gravador,
        direta("texto", DONO_AGENTE, DONO_AGENTE, comando),
    )
    .await;

    let com_escolha: Vec<(String, Option<EscolhaAprovacao>)> = fila(h)
        .into_iter()
        .map(|id| {
            let e = escolha_de(h, &id);
            (id, e)
        })
        .filter(|(_, e)| e.is_some())
        .collect();
    assert_eq!(
        com_escolha,
        [("valida".to_owned(), escolhida("opaca", "original"))],
        "escolhas indevidas na fila"
    );
}

#[tokio::test]
async fn escolha_editada_desembrulhada_nao_autoriza_nem_consome() {
    let a = AmbienteAgente::novo();
    let h = &a.base.historico;
    registrar_menu(h, "menu-edit-fixture", &["nonce-edit-fixture"]);
    let mut editada = do_dono("edited-reply", "menu-edit-fixture", "nonce-edit-fixture");
    editada.info.editada = true;

    gravar(&a.base.gravador, editada).await;
    assert_eq!(
        escolha_de(h, "edited-reply"),
        None,
        "escolha editada autorizou"
    );

    gravar(
        &a.base.gravador,
        do_dono("fresh-reply", "menu-edit-fixture", "nonce-edit-fixture"),
    )
    .await;
    assert_eq!(
        escolha_de(h, "fresh-reply"),
        escolhida("nonce-edit-fixture", "menu-edit-fixture"),
        "a escolha editada gastou o menu pendente"
    );
}

/// A resposta nativa que a conta do dono manda ao bot, recebida pela conta de agente, vira a
/// escolha do menu.
#[tokio::test]
async fn decisao_local_vira_escolha_na_conta_de_agente() {
    let dono = AmbienteAcoes::com_extensao(|s| Arc::new(ExtensaoAcoes::nova(s.clone())));
    dono.motor.definir_proprio(DONO_AGENTE);
    let menu = lista(
        "comando não executado",
        &[("nonce-once", "Uma vez"), ("nonce-deny", "Negar")],
    );
    gravar(
        &dono.gravador,
        direta("original", BOT_INTERACAO, BOT_INTERACAO, menu),
    )
    .await;
    let ui = dono
        .acoes
        .interacao(BOT_INTERACAO, "original")
        .await
        .expect("controles reais");
    dono.acoes
        .responder_interacao(BOT_INTERACAO, "original", &ui.opcoes[0].id)
        .await
        .expect("responder");
    let resposta = dono.enviadas().remove(0);

    let agentes = AmbienteAgente::novo();
    let h = &agentes.base.historico;
    registrar_menu(h, "original", &["nonce-once", "nonce-deny"]);
    gravar(
        &agentes.base.gravador,
        direta("reply", DONO_AGENTE, DONO_AGENTE, resposta),
    )
    .await;

    assert_eq!(
        escolha_de(h, "reply"),
        escolhida("nonce-once", "original"),
        "a decisão nativa não entrou na fila"
    );
}

#[tokio::test]
async fn interativos_recebidos_persistem_sem_autorizar() {
    const CORPO: &str = "Mesmo corpo <img src=x onerror=alert(1)>";
    let duas = [("forged-nonce", "Uma vez"), ("never-auth", "Negar")];
    let quatro = [
        ("forged-nonce", "Uma vez"),
        ("never-auth", "Negar"),
        ("c", "Sessão"),
        ("d", "Sempre"),
    ];
    for (nome, mensagem) in [
        ("quick2", nativo("quick_reply", CORPO, &duas)),
        ("single4", nativo("single_select", CORPO, &quatro)),
        ("list4", lista(CORPO, &quatro)),
        ("buttons2", botoes(CORPO)),
    ] {
        for do_historico in [false, true] {
            let a = AmbienteAgente::novo();
            let e = direta("same-id", MARCOS, MARCOS, mensagem.clone());
            if do_historico {
                gravar_do_historico(&a.base.gravador, e).await;
            } else {
                gravar(&a.base.gravador, e).await;
            }

            let caso = format!("{nome}/historico={do_historico}");
            let gravada = a
                .base
                .historico
                .mensagem_por_id(MARCOS, "same-id")
                .unwrap_or_else(|erro| panic!("{caso}: interativo descartado: {erro}"));
            assert_eq!(gravada.tipo, "interativo", "{caso}: {gravada:?}");
            for parte in [CORPO, "Uma vez", "Negar"] {
                assert!(
                    gravada.texto.contains(parte),
                    "{caso}: sem {parte:?}: {gravada:?}"
                );
            }
            assert!(
                !gravada.texto.contains("forged-nonce"),
                "{caso}: ID opaco exposto"
            );
            assert_eq!(
                escolha_de(&a.base.historico, "same-id"),
                None,
                "{caso}: dado virou aprovação"
            );
        }
    }
}

#[tokio::test]
async fn interativos_nonce_recebido_nao_autoriza_mesmo_com_controle() {
    for do_historico in [false, true] {
        let a = AmbienteAgente::novo();
        let h = &a.base.historico;
        registrar_menu(h, "registered", &["known-nonce"]);
        let mut secao = list_message::Section::default();
        let mut linha = list_message::Row::default();
        linha.row_id = Some("known-nonce".to_owned());
        linha.title = Some("Não é consentimento".to_owned());
        secao.rows = vec![linha];
        let mut l = wa::message::ListMessage::default();
        l.description = Some("Dados recebidos".to_owned());
        l.sections = vec![secao];
        let mut recebida = wa::Message::default();
        recebida.list_message = MessageField::some(l);
        let gravar_como = async |e: MensagemRecebida| {
            if do_historico {
                gravar_do_historico(&a.base.gravador, e).await;
            } else {
                gravar(&a.base.gravador, e).await;
            }
        };

        gravar_como(direta(
            "registered",
            DONO_AGENTE,
            DONO_AGENTE,
            recebida.clone(),
        ))
        .await;

        let caso = format!("historico={do_historico}");
        assert!(
            h.mensagem_por_id(DONO_AGENTE, "registered").is_ok(),
            "{caso}: lista recebida perdida"
        );
        assert_eq!(escolha_de(h, "registered"), None, "{caso}: dado autorizou");
        let bruto = h.bruto_de(DONO_AGENTE, "registered").expect("bruto");
        assert!(
            bruto.unwrap_or_default().is_empty(),
            "{caso}: IDs da lista gravados no bruto"
        );
        // O mesmo menu, enviado por esta conta e registrado, continua dado privado de controle.
        registrar_menu(h, "registered-private", &["known-nonce"]);
        let mut enviada = direta(
            "registered-private",
            DONO_AGENTE,
            TELEFONE_PROPRIO,
            recebida,
        );
        enviada.info.origem.de_mim = true;
        gravar_como(enviada).await;
        assert!(
            h.mensagem_por_id(DONO_AGENTE, "registered-private")
                .is_err(),
            "{caso}: controle privado enviado foi gravado"
        );
    }
}

#[tokio::test]
async fn mencao_nova_do_dono_entra_na_fila_sem_historico_duplicata_ou_terceiros() {
    let a = AmbienteAgente::novo();
    let h = &a.base.historico;
    for (id, do_historico, de, mencao) in [
        ("historica", true, DONO_AGENTE, true),
        ("intruso", false, MARCOS, true),
        ("sem menção", false, DONO_AGENTE, false),
        ("nova", false, DONO_AGENTE, true),
        ("nova", false, DONO_AGENTE, true),
    ] {
        let mut contexto = wa::ContextInfo::default();
        if mencao {
            contexto.mentioned_jid = vec![TELEFONE_PROPRIO.to_owned()];
        }
        let mut texto = wa::message::ExtendedTextMessage::default();
        texto.text = Some("@bot pedido".to_owned());
        texto.context_info = MessageField::some(contexto);
        let mut mensagem = wa::Message::default();
        mensagem.extended_text_message = MessageField::some(texto);
        let mut e = msg_grupo(id, de, false, 1000, mensagem);
        e.info.origem.chat = jid(GRUPO_AGENTE);
        if do_historico {
            gravar_do_historico(&a.base.gravador, e).await;
        } else {
            gravar(&a.base.gravador, e).await;
        }
    }

    assert_eq!(fila(h), ["nova"], "a fila deveria ter só a menção nova");
}
