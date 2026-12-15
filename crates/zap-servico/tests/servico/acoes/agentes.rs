//! Envios da conta dos agentes pelo socket, com menção, e o envio do menu de aprovação.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::Timestamp;

use std::sync::Arc;

use crate::apoio::{DONO_AGENTE, politica};
use zap_api::{MenuAprovacao, OpcaoAprovacao, PedidoEnvio, ResumoEnvios};
use zap_motor_contrato::{ErroMotor, InfoGrupo, MidiaEnviada, ParticipanteGrupo, ResultadoEnvio};
use zap_servico::{ErroAcao, FontePolitica, SemExtensao};

use super::AmbienteAcoes;
use crate::apoio::{TELEFONE_PROPRIO, jid};

const DESTINO: &str = "5511999999999@s.whatsapp.net";

fn estatisticas(ambiente: &AmbienteAcoes) -> ResumoEnvios {
    let agora = Timestamp::from_second(1000)
        .expect("instante")
        .in_tz("UTC")
        .expect("fuso");
    ambiente
        .historico
        .estatisticas_envios(&agora)
        .expect("estatísticas")
}

/// O histórico passa a recusar gravações.
fn fechar_historico(ambiente: &AmbienteAcoes) {
    let historico = ambiente.historico.clone();
    ambiente.motor.ao_chamar("enviar", move || {
        historico
            .consultar("PRAGMA query_only = ON", 1)
            .expect("travar o histórico");
    });
}

fn subida() -> MidiaEnviada {
    MidiaEnviada {
        url: "https://mmg.whatsapp.net/v/enviado".to_owned(),
        direct_path: "/v/enviado".to_owned(),
        chave: [1; 32],
        sha256_cifrado: [2; 32],
        sha256: [3; 32],
        tamanho: 10,
        chave_em: 1,
    }
}

/// As ações de uma conta de agente cujo dono é o [`DONO_AGENTE`].
fn ambiente_do_agente() -> AmbienteAcoes {
    AmbienteAcoes::com_extensao_sobre(
        |servico| servico.com_agente(FontePolitica::fixa(politica(&[]))),
        |_| Arc::new(SemExtensao),
    )
}

fn pedido_menu(opcoes: &[&str]) -> PedidoEnvio {
    PedidoEnvio {
        para: DONO_AGENTE.to_owned(),
        tipo: "aprovacao".to_owned(),
        origem: "aviso".to_owned(),
        texto: "secret-test-command".to_owned(),
        menu: Some(MenuAprovacao {
            titulo: "Permissão".to_owned(),
            botao: "Escolher".to_owned(),
            opcoes: opcoes
                .iter()
                .map(|id| OpcaoAprovacao {
                    id: (*id).to_owned(),
                    titulo: format!("Opção {id}"),
                    descricao: String::new(),
                })
                .collect(),
        }),
        ..PedidoEnvio::default()
    }
}

#[tokio::test]
async fn envio_agentes_registra_origem_sem_conteudo() {
    let ambiente = AmbienteAcoes::novo();

    let r = ambiente
        .acoes
        .enviar_pedido(PedidoEnvio {
            para: DESTINO.to_owned(),
            texto: "Mensagem privada".to_owned(),
            tipo: "texto".to_owned(),
            origem: "aviso".to_owned(),
            agente: "sessão de teste".to_owned(),
            ..PedidoEnvio::default()
        })
        .await
        .expect("envio");

    assert!(!r.id.is_empty(), "sem ID: {r:?}");
    assert!(
        r.em.parse::<Timestamp>().is_ok(),
        "horário fora do RFC 3339: {r:?}"
    );
    let est = estatisticas(&ambiente);
    assert_eq!(
        (est.total.enviados, est.total.avisos, est.total.falhas),
        (1, 1, 0),
        "{est:?}"
    );
}

#[tokio::test]
async fn enquete_aceita_nao_vira_falha_quando_historico_fecha() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "montar_enquete",
        Ok::<_, ErroMotor>(waproto::whatsapp::Message::default()),
    );
    fechar_historico(&ambiente);

    let r = ambiente
        .acoes
        .enviar_pedido(PedidoEnvio {
            para: DESTINO.to_owned(),
            texto: "Vai?".to_owned(),
            tipo: "enquete".to_owned(),
            opcoes: vec!["Sim".to_owned(), "Não".to_owned()],
            origem: "agendamento".to_owned(),
            ..PedidoEnvio::default()
        })
        .await;

    assert_eq!(
        r.map(|r| r.id).ok().as_deref(),
        Some("NOVA1"),
        "enquete já aceita virou falha passível de reenvio"
    );
}

#[tokio::test]
async fn aviso_com_video_sobe_o_arquivo_e_conta_nas_estatisticas() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .motor
        .programar("subir_midia", Ok::<_, ErroMotor>(subida()));

    let r = ambiente
        .acoes
        .enviar_pedido(PedidoEnvio {
            para: DESTINO.to_owned(),
            texto: "Demonstração da busca".to_owned(),
            tipo: "video".to_owned(),
            origem: "aviso".to_owned(),
            agente: "sessão de teste".to_owned(),
            arquivo: STANDARD.encode("vídeo de teste"),
            mime: "video/mp4".to_owned(),
            nome: "demo.mp4".to_owned(),
            ..PedidoEnvio::default()
        })
        .await
        .expect("aviso com vídeo");

    assert!(!r.id.is_empty());
    let subidas = ambiente.chamadas("subir_midia");
    assert_eq!(subidas.len(), 1);
    assert!(
        subidas[0].contains("Video"),
        "não subiu como vídeo: {subidas:?}"
    );
    let enviadas = ambiente.enviadas();
    let video = enviadas
        .last()
        .and_then(|m| m.video_message.as_option())
        .expect("mensagem de vídeo");
    assert_eq!(video.caption.as_deref(), Some("Demonstração da busca"));
    assert_eq!(video.mimetype.as_deref(), Some("video/mp4"));
    let est = estatisticas(&ambiente);
    assert_eq!(
        (est.total.enviados, est.total.avisos, est.total.falhas),
        (1, 1, 0),
        "{est:?}"
    );
}

#[tokio::test]
async fn aviso_com_documento_usa_o_nome_do_arquivo() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .motor
        .programar("subir_midia", Ok::<_, ErroMotor>(subida()));

    ambiente
        .acoes
        .enviar_pedido(PedidoEnvio {
            para: DESTINO.to_owned(),
            tipo: "documento".to_owned(),
            origem: "aviso".to_owned(),
            arquivo: STANDARD.encode("%PDF"),
            mime: "application/pdf".to_owned(),
            nome: "relatorio.pdf".to_owned(),
            ..PedidoEnvio::default()
        })
        .await
        .expect("documento");

    let enviadas = ambiente.enviadas();
    let documento = enviadas
        .last()
        .and_then(|m| m.document_message.as_option())
        .expect("mensagem de documento");
    assert_eq!(documento.file_name.as_deref(), Some("relatorio.pdf"));
}

#[tokio::test]
async fn pedido_texto_preserva_mencao_nativa() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "buscar_grupo",
        Ok::<_, ErroMotor>(InfoGrupo {
            jid: jid("12345@g.us"),
            participantes: vec![ParticipanteGrupo {
                jid: jid(TELEFONE_PROPRIO),
                telefone: None,
                lid: None,
                admin: false,
                super_admin: false,
                erro: None,
            }],
            ..InfoGrupo::default()
        }),
    );
    let pedido: PedidoEnvio = serde_json::from_str(
        r#"{"para":"12345@g.us","tipo":"texto","origem":"manual","texto":"@5511999999999 Hoje vai ter RPG.","mencoes":["5511999999999@s.whatsapp.net"]}"#,
    )
    .expect("pedido do socket");

    ambiente
        .acoes
        .enviar_pedido(pedido)
        .await
        .expect("envio ao grupo");

    let enviadas = ambiente.enviadas();
    let mencionados = enviadas[0]
        .extended_text_message
        .as_option()
        .and_then(|m| m.context_info.as_option())
        .map(|c| c.mentioned_jid.clone())
        .unwrap_or_default();
    assert_eq!(
        mencionados,
        vec![DESTINO.to_owned()],
        "menção nativa perdida no pedido do socket"
    );
}

#[tokio::test]
async fn grupo_sem_a_conta_dos_agentes_nao_recebe() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "buscar_grupo",
        Ok::<_, ErroMotor>(InfoGrupo {
            jid: jid("12345@g.us"),
            ..InfoGrupo::default()
        }),
    );

    let r = ambiente
        .acoes
        .enviar_pedido(PedidoEnvio {
            para: "12345@g.us".to_owned(),
            texto: "oi".to_owned(),
            ..PedidoEnvio::default()
        })
        .await;

    assert!(
        matches!(&r, Err(ErroAcao::Invalido(m)) if m == "a conta de agente não participa deste grupo"),
        "{r:?}"
    );
    assert!(ambiente.enviadas().is_empty());
    let est = estatisticas(&ambiente);
    assert_eq!(est.total.falhas, 1, "{est:?}");
}

#[tokio::test]
async fn envio_menu_usa_lista_sem_persistir_corpo() {
    let ambiente = ambiente_do_agente();

    let r = ambiente
        .acoes
        .enviar_pedido(pedido_menu(&["a", "b"]))
        .await
        .expect("envio do menu");

    assert_eq!(r.id, "3EB0FALSO", "o ID gerado antes do envio");
    let enviadas = ambiente.enviadas();
    assert_eq!(enviadas.len(), 1);
    assert!(enviadas[0].list_message.is_set(), "não enviou lista");
    assert_eq!(
        ambiente.motor.enviados()[0].id.as_deref(),
        Some("3EB0FALSO"),
        "o envio usa o ID registrado"
    );
    assert!(
        ambiente
            .historico
            .mensagem_por_id(DONO_AGENTE, &r.id)
            .is_err(),
        "corpo privado persistido"
    );
}

#[tokio::test]
async fn menu_aprovacao_proto_lista_quatro() {
    let ambiente = ambiente_do_agente();

    ambiente
        .acoes
        .enviar_pedido(pedido_menu(&["a", "b", "c", "d"]))
        .await
        .expect("envio do menu");

    let enviadas = ambiente.enviadas();
    let lista = enviadas[0].list_message.as_option().expect("lista");
    assert_eq!(
        lista.list_type,
        Some(waproto::whatsapp::message::list_message::ListType::SingleSelect)
    );
    assert_eq!(lista.sections.len(), 1);
    let linhas = &lista.sections[0].rows;
    assert_eq!(linhas.len(), 4);
    assert_eq!(linhas[3].row_id.as_deref(), Some("d"));
}

#[tokio::test]
async fn menu_aprovacao_falha_fechada_sem_reenvio() {
    for registro_falha in [true, false] {
        let ambiente = ambiente_do_agente();
        if registro_falha {
            // Trava o histórico depois da leitura da autorização e antes do registro do menu.
            let historico = ambiente.historico.clone();
            ambiente.motor.ao_chamar("gerar_id_mensagem", move || {
                historico
                    .consultar("PRAGMA query_only = ON", 1)
                    .expect("travar o histórico");
            });
        } else {
            ambiente.motor.programar(
                "enviar",
                Err::<ResultadoEnvio, _>(ErroMotor::Motor("ACK indisponível".to_owned())),
            );
        }

        let r = ambiente
            .acoes
            .enviar_pedido(pedido_menu(&["nonce-sim", "nonce-nao"]))
            .await;

        assert!(r.is_err(), "falha anunciada como entrega: {r:?}");
        let envios = ambiente.chamadas("enviar").len();
        assert_eq!(
            envios,
            usize::from(!registro_falha),
            "registro_falha={registro_falha}: não deve reenviar nem enviar sem controle"
        );
        let pendentes = ambiente
            .historico
            .pendentes_agente(
                &politica(&[]),
                0,
                Timestamp::from_second(1000).expect("instante"),
            )
            .expect("pendentes");
        assert!(
            pendentes.is_empty(),
            "falha publicou aprovação: {pendentes:?}"
        );
    }
}

#[tokio::test]
async fn menu_aprovacao_so_na_conversa_com_o_dono_da_conta_de_agente() {
    let restrito = |r: &Result<_, ErroAcao>| {
        // Nada saiu: 4xx, e não o 409 que o socket lê como envio incerto.
        matches!(r, Err(ErroAcao::Invalido(m)) if m == "menu restrito à conversa com o dono")
    };
    let agente = ambiente_do_agente();
    let mut fora = pedido_menu(&["a", "b"]);
    fora.para = DESTINO.to_owned();
    let r = agente.acoes.enviar_pedido(fora).await;
    assert!(restrito(&r), "fora da conversa com o dono: {r:?}");

    // Conta sem `conta.toml`: não há dono.
    let comum = AmbienteAcoes::novo();
    let r = comum.acoes.enviar_pedido(pedido_menu(&["a", "b"])).await;
    assert!(restrito(&r), "conta comum: {r:?}");
    assert!(agente.enviadas().is_empty() && comum.enviadas().is_empty());
}

#[tokio::test]
async fn pedido_invalido_nao_envia() {
    let ambiente = AmbienteAcoes::novo();
    let casos = [
        (
            PedidoEnvio {
                para: DESTINO.to_owned(),
                tipo: "figurinha".to_owned(),
                ..PedidoEnvio::default()
            },
            "tipo de envio inválido",
        ),
        (
            PedidoEnvio {
                para: DESTINO.to_owned(),
                tipo: "imagem".to_owned(),
                ..PedidoEnvio::default()
            },
            "envio de mídia sem arquivo",
        ),
        (
            PedidoEnvio {
                para: DESTINO.to_owned(),
                texto: "oi".to_owned(),
                origem: "robô".to_owned(),
                ..PedidoEnvio::default()
            },
            "origem de envio inválida",
        ),
    ];
    for (pedido, esperado) in casos {
        let r = ambiente.acoes.enviar_pedido(pedido).await;
        assert!(
            matches!(&r, Err(ErroAcao::Invalido(m)) if m == esperado),
            "{esperado}: {r:?}"
        );
    }
    assert!(ambiente.enviadas().is_empty());
}

#[tokio::test(start_paused = true)]
async fn pedido_com_a_conta_desconectada_espera_a_reconexao_inteira() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar("conectado", false);
    ambiente.motor.travar("esperar_conexao");

    let r = ambiente
        .acoes
        .enviar_pedido(PedidoEnvio {
            para: DESTINO.to_owned(),
            texto: "oi".to_owned(),
            ..PedidoEnvio::default()
        })
        .await;

    assert!(
        matches!(r, Err(ErroAcao::SemConexao(_))),
        "sem conexão virou prazo vencido (envio incerto): {r:?}"
    );
    assert!(ambiente.enviadas().is_empty());
}
