//! Lotes de histórico: a gravação e a espera pelo fim dos lotes.

use std::time::Duration;

use waproto::protobuf::MessageField;
use waproto::whatsapp::history_sync::HistorySyncType;
use waproto::whatsapp::sync_action_value as acao;

use zap_api::{Evento, SoJid};
use zap_motor_contrato::{
    ColecaoAppState, ConversaHistorico, ConversaLimpa, ErroMotor, EventoMotor, LoteHistorico,
    MensagemHistorico, RelatorioSincronizacao,
};

use crate::apoio::{Ambiente, GRUPO, MARCOS, jid, msg_grupo, texto};

/// Outros grupos, para lotes com mais de uma conversa.
const GRUPO2: &str = "120363000000000002@g.us";
const GRUPO3: &str = "120363000000000003@g.us";

/// Mensagem do histórico recebida no grupo dado, em 100.
fn historica(grupo: &str, id: &str, estrelada: bool) -> MensagemHistorico {
    let mut mensagem = msg_grupo(id, MARCOS, false, 100, texto("antiga"));
    mensagem.info.origem.chat = jid(grupo);
    MensagemHistorico {
        mensagem,
        estrelada,
        votos: Vec::new(),
    }
}

/// Lote de histórico com as conversas dadas.
fn lote(conversas: Vec<(&str, Vec<MensagemHistorico>)>) -> EventoMotor {
    EventoMotor::Historico(Box::new(LoteHistorico {
        tipo: HistorySyncType::RECENT,
        id_pedido: None,
        conversas: conversas
            .into_iter()
            .map(|(grupo, mensagens)| ConversaHistorico {
                jid: jid(grupo),
                nome: None,
                nome_exibicao: None,
                nao_lidas: None,
                mensagens,
            })
            .collect(),
        nomes: Vec::new(),
        pares_lid: Vec::new(),
    }))
}

/// Lote de histórico com uma mensagem recebida no grupo.
fn lote_do_grupo(tipo: HistorySyncType, id: &str, estrela: bool) -> EventoMotor {
    EventoMotor::Historico(Box::new(LoteHistorico {
        tipo,
        id_pedido: None,
        conversas: vec![ConversaHistorico {
            jid: jid(GRUPO),
            nome: None,
            nome_exibicao: None,
            nao_lidas: None,
            mensagens: vec![MensagemHistorico {
                mensagem: msg_grupo(id, MARCOS, false, 100, texto("antiga")),
                estrelada: estrela,
                votos: Vec::new(),
            }],
        }],
        nomes: Vec::new(),
        pares_lid: Vec::new(),
    }))
}

#[tokio::test]
async fn historico_traz_a_estrela_da_mensagem() {
    let ambiente = Ambiente::novo();

    ambiente
        .gravador
        .tratar(lote_do_grupo(HistorySyncType::ON_DEMAND, "ANTIGA1", true))
        .await;

    assert_eq!(
        ambiente.linha("SELECT favorita FROM mensagens WHERE id = 'ANTIGA1'"),
        ["1"],
        "a mensagem com estrela no celular deveria vir favorita"
    );
}

#[tokio::test]
async fn lote_sob_demanda_avisa_a_conversa() {
    let mut ambiente = Ambiente::novo();

    ambiente
        .gravador
        .tratar(lote_do_grupo(HistorySyncType::ON_DEMAND, "ANTIGA2", false))
        .await;

    assert_eq!(
        *ambiente.proximo("antigas"),
        Evento::Antigas(SoJid {
            jid: GRUPO.to_owned()
        }),
        "o aviso deveria levar a conversa"
    );
}

#[tokio::test]
async fn lote_do_historico_nao_publica_mensagem_nem_marca_enviada() {
    let mut ambiente = Ambiente::novo();

    ambiente
        .gravador
        .tratar(lote_do_grupo(HistorySyncType::RECENT, "ANTIGA3", false))
        .await;

    assert_eq!(
        ambiente.publicados(),
        ["automacao"],
        "o histórico só avisa a automação"
    );
    assert_eq!(
        ambiente.linha("SELECT estado IS NULL FROM mensagens WHERE id = 'ANTIGA3'"),
        ["1"]
    );
}

#[tokio::test(start_paused = true)]
async fn aguardar_historico_volta_depois_do_silencio() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravador
        .tratar(lote_do_grupo(HistorySyncType::RECENT, "ANTIGA4", false))
        .await;
    let inicio = tokio::time::Instant::now();

    let lotes = ambiente
        .gravador
        .aguardar_historico(Duration::from_secs(10), Duration::from_secs(600))
        .await;

    assert_eq!(lotes, 1);
    assert_eq!(inicio.elapsed(), Duration::from_secs(10));
}

#[tokio::test(start_paused = true)]
async fn aguardar_historico_sem_lote_para_no_maximo() {
    let ambiente = Ambiente::novo();
    let inicio = tokio::time::Instant::now();

    let lotes = ambiente
        .gravador
        .aguardar_historico(Duration::from_secs(10), Duration::from_secs(600))
        .await;

    assert_eq!(lotes, 0);
    assert_eq!(inicio.elapsed(), Duration::from_secs(600));
}

#[tokio::test]
async fn falha_numa_conversa_nao_impede_as_seguintes() {
    let ambiente = Ambiente::novo();
    ambiente.executar_sql(
        "CREATE TRIGGER falha BEFORE INSERT ON mensagens WHEN NEW.id = 'X'
		BEGIN SELECT RAISE(ABORT, 'falha injetada'); END",
    );

    ambiente
        .gravador
        .tratar(lote(vec![
            (GRUPO, vec![historica(GRUPO, "H1", false)]),
            (GRUPO2, vec![historica(GRUPO2, "X", false)]),
            (GRUPO3, vec![historica(GRUPO3, "H3", false)]),
        ]))
        .await;

    assert_eq!(
        ambiente.linha("SELECT group_concat(id) FROM (SELECT id FROM mensagens ORDER BY id)"),
        ["H1,H3"],
        "a conversa que falhou fica de fora e as outras são gravadas"
    );
}

#[tokio::test]
async fn falha_na_estrela_nao_derruba_a_conversa() {
    let ambiente = Ambiente::novo();
    ambiente.executar_sql(
        "CREATE TRIGGER falha BEFORE UPDATE OF favorita ON mensagens WHEN NEW.id = 'E1'
		BEGIN SELECT RAISE(ABORT, 'falha injetada'); END",
    );

    ambiente
        .gravador
        .tratar(lote(vec![
            (
                GRUPO,
                vec![historica(GRUPO, "E1", true), historica(GRUPO, "E2", true)],
            ),
            (GRUPO2, vec![historica(GRUPO2, "E3", true)]),
        ]))
        .await;

    assert_eq!(
        ambiente.linha(
            "SELECT group_concat(id || ':' || favorita) FROM (SELECT * FROM mensagens ORDER BY id)"
        ),
        ["E1:0,E2:1,E3:1"],
        "só a estrela que falhou fica de fora"
    );
}

/// A estrela que vem no lote de histórico protege a mensagem da limpeza que a sincronização
/// completa traz.
#[tokio::test]
async fn estrela_do_historico_sobrevive_a_limpeza_da_sincronizacao() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravador
        .tratar(lote(vec![(
            GRUPO,
            vec![historica(GRUPO, "H1", true), historica(GRUPO, "H2", false)],
        )]))
        .await;
    ambiente
        .motor
        .programar::<Result<RelatorioSincronizacao, ErroMotor>>(
            "ressincronizar_app_state",
            Ok(RelatorioSincronizacao::default()),
        );
    let mut limpar = acao::ClearChatAction::default();
    let mut intervalo = acao::SyncActionMessageRange::default();
    intervalo.last_message_timestamp = Some(200);
    limpar.message_range = MessageField::some(intervalo);

    ambiente
        .gravador
        .tratar(EventoMotor::ConversaLimpa(ConversaLimpa {
            jid: jid(GRUPO),
            apagar_estreladas: false,
            apagar_midia: false,
            em: None,
            acao: limpar,
            de_sincronizacao_completa: true,
        }))
        .await;
    ambiente.gravador.concluir_pendentes().await;
    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(
            RelatorioSincronizacao {
                sincronizadas: ColecaoAppState::TODAS.to_vec(),
                ..RelatorioSincronizacao::default()
            },
        ))
        .await;

    assert_eq!(
        ambiente.linha("SELECT group_concat(id) FROM mensagens"),
        ["H1"],
        "a estrelada fica e a outra sai"
    );
}

#[tokio::test(start_paused = true)]
async fn aguardar_historico_conta_o_silencio_desde_o_ultimo_lote() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravador
        .tratar(lote_do_grupo(HistorySyncType::RECENT, "ANTIGA5", false))
        .await;
    tokio::time::advance(Duration::from_secs(6)).await;
    let inicio = tokio::time::Instant::now();

    let lotes = ambiente
        .gravador
        .aguardar_historico(Duration::from_secs(10), Duration::from_secs(600))
        .await;

    assert_eq!(lotes, 1);
    assert_eq!(
        inicio.elapsed(),
        Duration::from_secs(4),
        "o silêncio começou no lote, 6 s antes da chamada"
    );
}

/// Lote com a conversa do grupo: recebidas em 100, 200, 300 e 400 (a última com reação em 500)
/// e o `unreadCount` dado.
fn lote_com_nao_lidas(nao_lidas: Option<u32>) -> EventoMotor {
    let mensagens = [("L1", 100), ("L2", 200), ("L3", 300), ("L4", 400)]
        .into_iter()
        .map(|(id, em)| MensagemHistorico {
            mensagem: msg_grupo(id, MARCOS, false, em, texto("oi")),
            estrelada: false,
            votos: Vec::new(),
        })
        .collect();
    EventoMotor::Historico(Box::new(LoteHistorico {
        tipo: HistorySyncType::INITIAL_BOOTSTRAP,
        id_pedido: None,
        conversas: vec![ConversaHistorico {
            jid: jid(GRUPO),
            nome: None,
            nome_exibicao: None,
            nao_lidas,
            mensagens,
        }],
        nomes: Vec::new(),
        pares_lid: Vec::new(),
    }))
}

#[tokio::test]
async fn sincronizacao_nao_lidas_vem_do_celular() {
    for (nao_lidas, esperado) in [
        (Some(0), 0),
        (Some(1), 1),
        (Some(3), 3),
        (Some(9), 4),
        (None, 4),
    ] {
        let ambiente = Ambiente::novo();
        ambiente
            .gravador
            .tratar(lote_com_nao_lidas(nao_lidas))
            .await;
        let resumo = ambiente.historico.resumo_de(GRUPO).expect("resumo");
        assert_eq!(resumo.nao_lidas, esperado, "unreadCount {nao_lidas:?}");
    }
}

#[tokio::test]
async fn sincronizacao_nao_lidas_nao_apaga_a_que_chegou_depois() {
    let ambiente = Ambiente::novo();
    ambiente
        .historico
        .salvar_mensagem(&zap_historico::Mensagem {
            conversa: GRUPO.to_owned(),
            id: "NOVA".to_owned(),
            remetente: MARCOS.to_owned(),
            em: 900,
            tipo: "texto".to_owned(),
            texto: "chegou agora".to_owned(),
            ..zap_historico::Mensagem::default()
        })
        .expect("mensagem ao vivo");
    ambiente.gravador.tratar(lote_com_nao_lidas(Some(0))).await;
    let resumo = ambiente.historico.resumo_de(GRUPO).expect("resumo");
    assert_eq!(
        resumo.nao_lidas, 1,
        "a mensagem ao vivo, mais nova que o lote, segue não lida"
    );
}
