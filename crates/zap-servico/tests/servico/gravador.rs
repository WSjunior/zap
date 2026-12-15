//! Ciclo de vida do gravador, extensão da gravação e o que roda ao conectar.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use waproto::whatsapp::message::protocol_message::Type as TipoProtocolo;

use zap_api::Evento;
use zap_historico::{Grupo, Historico, Mensagem};
use zap_motor_contrato::GravadorDuravel;
use zap_motor_contrato::{
    AcaoGrupo, ColecaoAppState, ErroMotor, EventoMotor, InfoCanal, InfoGrupo, MembroNotificado,
    MensagemRecebida, MudancaGrupo, OrigemMensagem, ParticipanteGrupo, ReceptorEventos, Recibo,
    RelatorioSincronizacao, TipoRecibo, async_trait,
};
use zap_servico::{
    AntesDeGravar, Encerramento, ExtensaoGravacao, Gravador, MensagemInserida, Pendencia,
    Publicador, SemExtensao, Servico,
};

use crate::apoio::{
    Ambiente, CHAVE, GRUPO, LID_PROPRIO, MARCOS, MotorFalso, RelogioFixo, jid, msg_grupo, texto,
};

/// Teto de espera por um sinal que já deveria ter chegado.
const TETO: Duration = Duration::from_secs(5);

/// Extensão que consome a mensagem "C1", troca o texto da "T1" e anota as inseridas.
#[derive(Default)]
struct ExtensaoAnotadora {
    inseridas: Mutex<Vec<(String, bool)>>,
}

#[async_trait]
impl ExtensaoGravacao for ExtensaoAnotadora {
    async fn antes_de_gravar(
        &self,
        recebida: &MensagemRecebida,
        _do_historico: bool,
    ) -> AntesDeGravar {
        match recebida.info.id.as_str() {
            "C1" => AntesDeGravar::Consumida,
            "T1" => AntesDeGravar::Trocar(Arc::new(texto("trocada"))),
            _ => AntesDeGravar::Gravar,
        }
    }

    async fn mensagem_inserida(&self, inserida: &MensagemInserida) {
        self.inseridas
            .lock()
            .expect("trava das inseridas")
            .push((inserida.gravada.id.clone(), inserida.do_historico));
    }
}

async fn esperar_fim(ambiente: &Ambiente) -> Encerramento {
    tokio::time::timeout(TETO, ambiente.gravador.fim())
        .await
        .expect("o gravador não sinalizou fim")
}

#[tokio::test]
async fn sessao_substituida_encerra() {
    let ambiente = Ambiente::novo();
    ambiente.gravador.receber(EventoMotor::SessaoSubstituida);
    let gravador = ambiente.gravador.clone();
    tokio::spawn(async move { gravador.rodar().await });

    let motivo = esperar_fim(&ambiente).await;

    assert_eq!(motivo, Encerramento::SessaoSubstituida);
    assert!(motivo.to_string().contains("outra conexão"), "{motivo}");
}

#[tokio::test]
async fn desvinculo_encerra_uma_vez_so() {
    let ambiente = Ambiente::novo();

    ambiente
        .gravador
        .tratar(EventoMotor::SessaoEncerrada {
            motivo: "401".to_owned(),
        })
        .await;
    ambiente
        .gravador
        .tratar(EventoMotor::SessaoSubstituida)
        .await; // não pode trocar o motivo

    let motivo = esperar_fim(&ambiente).await;
    assert_eq!(motivo, Encerramento::Desvinculado);
    assert!(motivo.to_string().contains("desvinculado"), "{motivo}");
}

#[tokio::test]
async fn extensao_ve_cada_mensagem_antes_e_so_as_inseridas_depois() {
    let extensao = Arc::new(ExtensaoAnotadora::default());
    let ambiente = Ambiente::com_extensao(extensao.clone());
    let lote = [
        msg_grupo("C1", MARCOS, false, 100, texto("escolha")),
        msg_grupo("T1", MARCOS, false, 101, texto("original")),
        msg_grupo("A1", MARCOS, false, 102, texto("oi")),
    ];

    ambiente
        .gravador
        .tratar(EventoMotor::Mensagens(Arc::from(lote.clone())))
        .await;
    ambiente
        .gravador
        .tratar(EventoMotor::Mensagens(Arc::from(lote)))
        .await;

    assert_eq!(
        ambiente.linha("SELECT group_concat(id || ':' || texto, ' ') FROM (SELECT * FROM mensagens ORDER BY id)"),
        ["A1:oi T1:trocada"],
        "a consumida não é gravada e a trocada grava o conteúdo novo"
    );
    assert_eq!(
        *extensao.inseridas.lock().expect("trava das inseridas"),
        [("T1".to_owned(), false), ("A1".to_owned(), false)],
        "a reentrega não chama a extensão de novo"
    );
}

#[tokio::test]
async fn sincronizado_espera_offline_conexao_e_votos() {
    let ambiente = Ambiente::novo();
    let pendencia = ambiente.gravador.sincronizado().await;
    assert!(
        matches!(pendencia, Err(Pendencia::OfflineIncompleto)),
        "{pendencia:?}"
    );

    ambiente
        .gravador
        .tratar(EventoMotor::SincronizacaoOfflineConcluida { quantidade: 3 })
        .await;
    ambiente.motor.programar::<bool>("conectado", false);
    let desconectada = ambiente.gravador.sincronizado().await;
    let pronto = ambiente.gravador.sincronizado().await;
    ambiente
        .historico
        .definir_meta("lembrete_votos_erro", "falha ao decifrar voto: E1")
        .expect("meta");
    let votos = ambiente.gravador.sincronizado().await;
    ambiente.gravador.tratar(EventoMotor::Desconectado).await;
    let reconectando = ambiente.gravador.sincronizado().await;

    assert!(
        matches!(desconectada, Err(Pendencia::Desconectada)),
        "{desconectada:?}"
    );
    assert!(pronto.is_ok(), "{pronto:?}");
    assert_eq!(
        votos.map_err(|e| e.to_string()),
        Err("votos não confiáveis: falha ao decifrar voto: E1".to_owned())
    );
    assert!(
        matches!(reconectando, Err(Pendencia::OfflineIncompleto)),
        "a queda desliga a fila offline concluída: {reconectando:?}"
    );
}

/// A whatsapp-rust avisa o fim da fila offline antes do `Conectado` quando a fila está vazia.
/// O `Conectado` não pode desfazer o sinal, senão a conta fica como fora de dia até a próxima
/// conexão.
#[tokio::test]
async fn fila_offline_concluida_antes_do_conectado_continua_valendo() {
    let ambiente = Ambiente::novo();

    ambiente
        .gravador
        .tratar(EventoMotor::SincronizacaoOfflineConcluida { quantidade: 0 })
        .await;
    ambiente.gravador.tratar(EventoMotor::Conectado).await;
    let pronto = ambiente.gravador.sincronizado().await;

    assert!(pronto.is_ok(), "{pronto:?}");
}

#[tokio::test]
async fn lista_de_bloqueio_fica_em_memoria() {
    let ambiente = Ambiente::novo();

    ambiente
        .gravador
        .tratar(EventoMotor::ListaDeBloqueio(vec![jid(MARCOS)]))
        .await;

    assert_eq!(ambiente.gravador.bloqueados(), [jid(MARCOS)]);
}

#[tokio::test]
async fn conectado_atualiza_grupos_canais_e_ressincroniza() {
    let mut ambiente = Ambiente::novo();
    let grupo = InfoGrupo {
        jid: jid(GRUPO),
        nome: "Família".to_owned(),
        participantes: vec![ParticipanteGrupo {
            jid: jid(LID_PROPRIO),
            telefone: None,
            lid: None,
            admin: true,
            super_admin: false,
            erro: None,
        }],
        ..InfoGrupo::default()
    };
    ambiente
        .motor
        .programar::<Result<Vec<InfoGrupo>, ErroMotor>>("listar_grupos", Ok(vec![grupo]));
    ambiente
        .motor
        .programar::<Result<Vec<InfoCanal>, ErroMotor>>(
            "listar_canais",
            Ok(vec![InfoCanal {
                jid: jid("120363999@newsletter"),
                nome: "Notícias".to_owned(),
            }]),
        );
    ambiente
        .motor
        .programar::<Result<RelatorioSincronizacao, ErroMotor>>(
            "ressincronizar_app_state",
            Ok(RelatorioSincronizacao {
                sincronizadas: ColecaoAppState::TODAS.to_vec(),
                ..RelatorioSincronizacao::default()
            }),
        );

    ambiente.gravador.tratar(EventoMotor::Conectado).await;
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

    assert_eq!(ambiente.proximo("automacao").nome(), "automacao");
    assert_eq!(
        ambiente.linha(&format!(
            "SELECT nome, sou_admin FROM conversas WHERE jid = '{GRUPO}'"
        )),
        ["Família", "1"]
    );
    assert_eq!(
        ambiente.linha("SELECT nome FROM conversas WHERE jid = '120363999@newsletter'"),
        ["Notícias"]
    );
    assert_eq!(
        ambiente
            .historico
            .meta("appstate_ressincronizado")
            .expect("meta"),
        "2"
    );
}

/// Servico com a conexão de leitura apontando para outro arquivo, onde a mensagem "M1" tem outro
/// texto: o que a página recebe mostra de qual conexão a publicação leu.
#[tokio::test]
async fn publicacao_le_pela_conexao_de_leitura() {
    let pasta = tempfile::tempdir().expect("pasta temporária");
    let escrita = Historico::abrir(&pasta.path().join("escrita.db"), &CHAVE).expect("escrita");
    let outro = pasta.path().join("leitura.db");
    Historico::abrir(&outro, &CHAVE)
        .expect("outro banco")
        .salvar_mensagem(&Mensagem {
            conversa: GRUPO.to_owned(),
            id: "M1".to_owned(),
            remetente: MARCOS.to_owned(),
            em: 100,
            tipo: "texto".to_owned(),
            texto: "da leitura".to_owned(),
            ..Mensagem::default()
        })
        .expect("mensagem do outro banco");
    let leitura = Historico::abrir_leitura(&outro, &CHAVE).expect("leitura");
    let publicador = Publicador::default();
    let mut eventos = publicador.assinar(16);
    let servico = Servico::novo(
        Arc::new(MotorFalso::default()),
        Arc::new(escrita),
        Arc::new(leitura),
        publicador,
        Arc::new(RelogioFixo(Timestamp::from_second(1000).expect("instante"))),
    );
    let gravador = Gravador::novo(servico, Arc::new(SemExtensao));

    gravador
        .gravar_lote(&[msg_grupo("M1", MARCOS, false, 100, texto("da escrita"))])
        .await
        .expect("gravar");

    let publicada = eventos.tentar_receber().expect("mensagem publicada");
    let Evento::Mensagem(mensagem) = publicada.as_ref() else {
        panic!("esperava a mensagem, veio {publicada:?}");
    };
    assert_eq!(mensagem.texto, "da leitura");
}

#[tokio::test]
async fn servico_aberto_publica_o_que_gravou() {
    let pasta = tempfile::tempdir().expect("pasta temporária");
    let publicador = Publicador::default();
    let mut eventos = publicador.assinar(16);
    let servico = Servico::abrir(
        Arc::new(MotorFalso::default()),
        &pasta.path().join("historico.db"),
        &CHAVE,
        publicador,
        Arc::new(RelogioFixo(Timestamp::from_second(1000).expect("instante"))),
    )
    .expect("abrir o serviço");
    let gravador = Gravador::novo(servico, Arc::new(SemExtensao));

    gravador
        .gravar_lote(&[msg_grupo("M1", MARCOS, false, 100, texto("oi"))])
        .await
        .expect("gravar");

    let publicada = eventos.tentar_receber().expect("mensagem publicada");
    let Evento::Mensagem(mensagem) = publicada.as_ref() else {
        panic!("esperava a mensagem, veio {publicada:?}");
    };
    assert_eq!(mensagem.texto, "oi", "a leitura vê o commit da escrita");
}

// Recibos, status, mensagens temporárias e a saída do grupo.

/// A conta dos testes.
const EU: &str = "556200000000@s.whatsapp.net";

fn recibo(origem: OrigemMensagem, tipo: TipoRecibo, em: i64) -> EventoMotor {
    EventoMotor::Recibo(Recibo {
        origem,
        ids: vec!["A1".to_owned()],
        em,
        tipo,
    })
}

fn no_grupo(remetente: &str, de_mim: bool) -> OrigemMensagem {
    OrigemMensagem {
        chat: jid(GRUPO),
        remetente: jid(remetente),
        de_mim,
        grupo: true,
        ..OrigemMensagem::default()
    }
}

fn mudanca_grupo(grupo: &str, acao: AcaoGrupo) -> EventoMotor {
    EventoMotor::Grupo(MudancaGrupo {
        grupo: jid(grupo),
        autor: None,
        em: 0,
        acao,
    })
}

fn membros(jids: &[&str]) -> Vec<MembroNotificado> {
    jids.iter()
        .map(|j| MembroNotificado {
            jid: jid(j),
            telefone: None,
        })
        .collect()
}

/// No grupo, cada participante guarda o recibo mais avançado; o atrasado não rebaixa e a
/// leitura em outro aparelho meu não conta.
#[tokio::test]
async fn recibos_por_participante_do_grupo() {
    let ambiente = Ambiente::novo();
    ambiente.motor.definir_proprio(EU);
    ambiente
        .gravar(msg_grupo("A1", EU, true, 100, texto("oi")))
        .await;
    let ana = "111@lid";
    for evento in [
        recibo(no_grupo(MARCOS, false), TipoRecibo::Entregue, 110),
        recibo(no_grupo(MARCOS, false), TipoRecibo::Lida, 120),
        // Atrasado: não rebaixa.
        recibo(no_grupo(MARCOS, false), TipoRecibo::Entregue, 130),
        recibo(no_grupo(ana, false), TipoRecibo::Tocada, 140),
        // A leitura em outro aparelho meu não é recibo de participante.
        recibo(no_grupo(EU, true), TipoRecibo::Lida, 150),
    ] {
        ambiente.gravador.tratar(evento).await;
    }

    let recibos = ambiente
        .historico
        .listar_recibos(GRUPO, "A1")
        .expect("recibos");
    let resumo: Vec<(&str, &str, i64)> = recibos
        .iter()
        .map(|r| (r.participante.as_str(), r.estado.as_str(), r.em))
        .collect();
    assert_eq!(resumo, [(MARCOS, "lida", 120), (ana, "tocada", 140)]);
}

/// Mensagem minha no grupo: "entregue" só quando todos os membros receberam e "lida" só quando
/// todos leram, como no celular; o recibo de outro aparelho meu não conta como membro.
#[tokio::test]
async fn recibo_do_grupo_so_fica_lida_quando_todos_leem() {
    let ambiente = Ambiente::novo();
    ambiente.motor.definir_proprio(EU);
    ambiente
        .historico
        .salvar_grupo(&zap_historico::Grupo {
            jid: GRUPO.to_owned(),
            nome: "Futebol".to_owned(),
            membros: 2,
            ..zap_historico::Grupo::default()
        })
        .expect("grupo");
    ambiente
        .gravar(msg_grupo("A1", EU, true, 100, texto("oi")))
        .await;
    let estado =
        || ambiente.linha("SELECT COALESCE(estado, '') FROM mensagens WHERE id = 'A1'")[0].clone();
    let inicial = estado();
    let ana = "111@lid";
    let mut vistos = Vec::new();
    for evento in [
        recibo(no_grupo(EU, false), TipoRecibo::Entregue, 105),
        recibo(no_grupo(MARCOS, false), TipoRecibo::Entregue, 110),
        recibo(no_grupo(ana, false), TipoRecibo::Entregue, 120),
        recibo(no_grupo(MARCOS, false), TipoRecibo::Lida, 130),
        recibo(no_grupo(ana, false), TipoRecibo::Lida, 140),
    ] {
        ambiente.gravador.tratar(evento).await;
        vistos.push(estado());
    }

    assert_eq!(
        vistos,
        [
            inicial.clone(),
            inicial,
            "entregue".to_owned(),
            "entregue".to_owned(),
            "lida".to_owned()
        ]
    );
    let participantes: Vec<String> = ambiente
        .historico
        .listar_recibos(GRUPO, "A1")
        .expect("recibos")
        .into_iter()
        .map(|r| r.participante)
        .collect();
    assert_eq!(participantes, [MARCOS, ana], "o meu aparelho não é membro");
}

/// O mesmo membro pelo telefone e pelo `@lid` conta uma vez só.
#[tokio::test]
async fn recibo_do_grupo_pelo_lid_conta_o_membro_uma_vez() {
    let ambiente = Ambiente::novo();
    ambiente.motor.definir_proprio(EU);
    ambiente
        .historico
        .salvar_grupo(&zap_historico::Grupo {
            jid: GRUPO.to_owned(),
            nome: "Futebol".to_owned(),
            membros: 2,
            ..zap_historico::Grupo::default()
        })
        .expect("grupo");
    ambiente
        .gravar(msg_grupo("A1", EU, true, 100, texto("oi")))
        .await;
    let estado =
        || ambiente.linha("SELECT COALESCE(estado, '') FROM mensagens WHERE id = 'A1'")[0].clone();
    let inicial = estado();
    let marcos_pelo_lid = OrigemMensagem {
        remetente_alt: Some(jid(MARCOS)),
        ..no_grupo("222@lid", false)
    };
    for evento in [
        recibo(no_grupo(MARCOS, false), TipoRecibo::Entregue, 110),
        recibo(marcos_pelo_lid, TipoRecibo::Lida, 130),
    ] {
        ambiente.gravador.tratar(evento).await;
    }

    assert_eq!(estado(), inicial, "falta o outro membro");
    let recibos = ambiente
        .historico
        .listar_recibos(GRUPO, "A1")
        .expect("recibos");
    assert_eq!(
        recibos
            .iter()
            .map(|r| (r.participante.as_str(), r.estado.as_str()))
            .collect::<Vec<_>>(),
        [(MARCOS, "lida")]
    );
}

/// Recibo de conversa direta não vai para a lista de recibos por participante.
#[tokio::test]
async fn recibo_de_conversa_direta_nao_vai_para_recibos() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravador
        .tratar(EventoMotor::Recibo(Recibo {
            origem: OrigemMensagem {
                chat: jid(MARCOS),
                remetente: jid(MARCOS),
                ..OrigemMensagem::default()
            },
            ids: vec!["D1".to_owned()],
            em: 10,
            tipo: TipoRecibo::Lida,
        }))
        .await;

    let recibos = ambiente
        .historico
        .listar_recibos(MARCOS, "D1")
        .expect("recibos");
    assert!(recibos.is_empty(), "conversa direta: {recibos:?}");
}

/// Mensagem de status de um contato é gravada nos status.
#[tokio::test]
async fn status_dos_contatos_sao_gravados() {
    let ambiente = Ambiente::novo();
    let mut status = msg_grupo("S1", MARCOS, false, 100, texto("meu status"));
    status.info.origem.chat = jid("status@broadcast");
    status.info.origem.grupo = false;

    ambiente.gravar(status).await;

    let contatos = ambiente.historico.listar_status(0).expect("status");
    assert_eq!(contatos.len(), 1, "status gravado: {contatos:?}");
    assert_eq!(contatos[0].jid, MARCOS);
    assert_eq!(contatos[0].mensagens[0].id, "S1");
}

/// O prazo das mensagens temporárias vem da mensagem de protocolo, do aviso do grupo e da busca
/// do grupo ao entrar.
#[tokio::test]
async fn temporarias_de_outro_aparelho_e_do_grupo() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("oi")))
        .await;
    let mut protocolo = wa::message::ProtocolMessage::default();
    protocolo.r#type = Some(TipoProtocolo::EPHEMERAL_SETTING);
    protocolo.ephemeral_expiration = Some(86400);
    let mut mensagem = wa::Message::default();
    mensagem.protocol_message = MessageField::some(protocolo);
    ambiente
        .gravar(msg_grupo("P1", MARCOS, false, 101, mensagem))
        .await;
    assert_eq!(
        ambiente
            .historico
            .temporarias_de(GRUPO)
            .expect("temporárias"),
        86400,
        "pela mensagem de protocolo"
    );

    ambiente
        .gravador
        .tratar(mudanca_grupo(GRUPO, AcaoGrupo::Temporizador(0)))
        .await;
    ambiente.gravador.concluir_pendentes().await;
    assert_eq!(
        ambiente
            .historico
            .temporarias_de(GRUPO)
            .expect("temporárias"),
        0,
        "desligado pelo aviso do grupo"
    );

    // Ao entrar no grupo, os dados vêm da busca do grupo inteiro.
    let outro = "120363000000000002@g.us";
    ambiente.motor.programar::<Result<InfoGrupo, ErroMotor>>(
        "buscar_grupo",
        Ok(InfoGrupo {
            jid: jid(outro),
            temporizador: Some(7_776_000),
            ..InfoGrupo::default()
        }),
    );
    ambiente
        .gravador
        .tratar(mudanca_grupo(outro, AcaoGrupo::Criado))
        .await;
    ambiente.gravador.concluir_pendentes().await;
    assert_eq!(
        ambiente
            .historico
            .temporarias_de(outro)
            .expect("temporárias"),
        7_776_000,
        "ao entrar no grupo"
    );
}

/// Ser removido do grupo marca a saída; a saída de outra pessoa não marca, e voltar ao grupo
/// desmarca.
#[tokio::test]
async fn removido_do_grupo_marca_saida() {
    let ambiente = Ambiente::novo();
    ambiente.motor.definir_proprio(EU);
    ambiente
        .historico
        .salvar_grupo(&Grupo {
            jid: GRUPO.to_owned(),
            nome: "Futebol".to_owned(),
            ..Grupo::default()
        })
        .expect("salvar grupo");
    let saiu = || ambiente.historico.resumo_de(GRUPO).expect("resumo").saiu;

    ambiente
        .gravador
        .tratar(mudanca_grupo(GRUPO, AcaoGrupo::Sairam(membros(&[MARCOS]))))
        .await;
    assert!(!saiu(), "outra pessoa saiu, não eu");

    ambiente
        .gravador
        .tratar(mudanca_grupo(
            GRUPO,
            AcaoGrupo::Sairam(membros(&[LID_PROPRIO])),
        ))
        .await;
    assert!(saiu(), "fui removido");

    ambiente
        .gravador
        .tratar(mudanca_grupo(GRUPO, AcaoGrupo::Entraram(membros(&[EU]))))
        .await;
    assert!(!saiu(), "fui adicionado de novo");

    ambiente.historico.definir_saiu(GRUPO, true).expect("saiu");
    ambiente
        .gravador
        .tratar(mudanca_grupo(GRUPO, AcaoGrupo::Criado))
        .await;
    assert!(!saiu(), "entrei no grupo");
}
