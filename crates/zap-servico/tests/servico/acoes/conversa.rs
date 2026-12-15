//! Leitura, fixar, silenciar, presença, favoritas, limpar, apagar, temporárias, bloqueio,
//! número no WhatsApp, convite e modo anônimo.

use std::sync::Arc;
use std::time::Duration;

use wacore_binary::Jid;

use zap_historico::Mensagem;
use zap_motor_contrato::{ErroMotor, ResultadoNumero};
use zap_servico::ErroAcao;

use super::{AmbienteAcoes, recebida};
use crate::apoio::{GRUPO, MARCOS, TELEFONE_PROPRIO, jid};

/// Se o detalhe da chamada (os argumentos em `Debug`) tem todos os trechos.
fn tem(detalhe: &str, trechos: &[&str]) -> bool {
    trechos.iter().all(|t| detalhe.contains(t))
}

#[tokio::test]
async fn marcar_lida_agrupa_por_remetente_e_envia_app_state_so_se_marcada() {
    let ambiente = AmbienteAcoes::novo();
    for (i, r) in [MARCOS, "5511@s.whatsapp.net", MARCOS].iter().enumerate() {
        let id = ["a", "b", "c"][i];
        ambiente.salvar(recebida(GRUPO, id, r, 10 + i as i64));
    }

    ambiente
        .acoes
        .marcar_lida(GRUPO)
        .await
        .expect("marcar lida");

    let lidas = ambiente.chamadas("marcar_lidas");
    assert_eq!(lidas.len(), 2, "recibos por remetente: {lidas:?}");
    assert!(
        tem(&lidas[0], &["556299990000", r#"["a", "c"]"#, "Lida"]),
        "{lidas:?}"
    );
    assert!(
        ambiente.chamadas("marcar_conversa_lida").is_empty(),
        "sem app state"
    );
    ambiente.acoes.marcar_lida(GRUPO).await.expect("de novo");
    assert_eq!(
        ambiente.chamadas("marcar_lidas").len(),
        2,
        "sem nada novo não manda recibo de novo"
    );
    ambiente
        .acoes
        .marcar_nao_lida(GRUPO)
        .await
        .expect("não lida");
    ambiente.acoes.marcar_lida(GRUPO).await.expect("lida");
    let patches = ambiente.chamadas("marcar_conversa_lida");
    assert_eq!(patches.len(), 2, "{patches:?}");
    assert!(tem(&patches[0], &[", false, "]), "{patches:?}");
    assert!(
        tem(
            &patches[1],
            &[", true, ", "last_message_timestamp: Some(12)"]
        ),
        "marcada como não lida precisa de app state para desmarcar: {patches:?}"
    );
    assert_eq!(
        ambiente.linha("SELECT marcada_nao_lida, lida_ate FROM conversas"),
        ["0", "12"]
    );
}

#[tokio::test]
async fn marcar_lida_nao_perde_mensagem_que_chega_no_meio() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(recebida(GRUPO, "a", MARCOS, 10));
    let historico = Arc::clone(&ambiente.historico);
    ambiente.motor.ao_chamar("marcar_lidas", move || {
        historico
            .salvar_mensagem(&recebida(GRUPO, "b", MARCOS, 20))
            .expect("mensagem no meio");
    });

    ambiente.acoes.marcar_lida(GRUPO).await.expect("marcar");

    assert_eq!(
        ambiente.linha("SELECT lida_ate FROM conversas"),
        ["10"],
        "a mensagem que chegou durante os recibos não pode ser dada como lida"
    );
    ambiente.acoes.marcar_lida(GRUPO).await.expect("de novo");
    let lidas = ambiente.chamadas("marcar_lidas");
    assert_eq!(lidas.len(), 2);
    assert!(
        tem(&lidas[1], &[r#"["b"]"#]),
        "a próxima leitura manda o recibo dela"
    );
}

#[tokio::test]
async fn marcar_lida_com_falha_nao_grava_leitura() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(recebida(GRUPO, "a", MARCOS, 10));
    ambiente
        .motor
        .programar::<Result<(), ErroMotor>>("marcar_lidas", Err(ErroMotor::Desconectado));

    let falha = ambiente.acoes.marcar_lida(GRUPO).await;

    assert!(falha.is_err(), "deveria devolver o erro");
    assert_eq!(
        ambiente.linha("SELECT lida_ate FROM conversas"),
        ["0"],
        "sem recibo não pode marcar como lida"
    );
    ambiente.motor.programar("conectado", false);
    ambiente.motor.programar("esperar_conexao", false);
    let sem_conexao = ambiente.acoes.marcar_lida(GRUPO).await;
    assert!(
        matches!(sem_conexao, Err(ErroAcao::SemConexao(_))),
        "{sem_conexao:?}"
    );
    assert_eq!(
        ambiente.chamadas("marcar_lidas").len(),
        1,
        "sem conexão nem tenta"
    );
}

#[tokio::test]
async fn fixar_respeita_limite() {
    let ambiente = AmbienteAcoes::novo();
    for j in ["a@g.us", "b@g.us", "c@g.us"] {
        ambiente.salvar(recebida(j, "x", MARCOS, 1));
        ambiente.historico.definir_fixada(j, 1).expect("fixada");
    }

    let acima = ambiente.acoes.fixar(GRUPO, true).await;

    assert!(
        matches!(&acima, Err(ErroAcao::Conflito(m)) if m == "só é possível fixar 3 conversas"),
        "{acima:?}"
    );
    assert!(
        ambiente.chamadas("fixar_conversa").is_empty(),
        "não pode mandar app state acima do limite"
    );
    ambiente
        .acoes
        .fixar("a@g.us", false)
        .await
        .expect("desafixar");
    assert_eq!(ambiente.chamadas("fixar_conversa").len(), 1);
}

#[tokio::test]
async fn silenciar_mapeia_duracao() {
    let ambiente = AmbienteAcoes::novo();

    for ate in [-1, 2000, 0] {
        ambiente
            .acoes
            .silenciar(GRUPO, ate)
            .await
            .expect("silenciar");
    }

    let patches = ambiente.chamadas("silenciar_conversa");
    assert!(tem(&patches[0], &["Sempre"]), "{patches:?}");
    assert!(tem(&patches[1], &["Ate(2000)"]), "{patches:?}");
    assert!(tem(&patches[2], &["Desligado"]), "{patches:?}");
    assert_eq!(
        ambiente.linha("SELECT silenciada_ate IS NULL FROM conversas"),
        ["1"],
        "reativada"
    );
}

#[tokio::test]
async fn presencas() {
    let ambiente = AmbienteAcoes::novo();

    ambiente
        .acoes
        .digitando(MARCOS, true)
        .await
        .expect("digitando");
    ambiente
        .acoes
        .digitando(MARCOS, false)
        .await
        .expect("parou");
    ambiente.acoes.abrir_conversa(MARCOS).await.expect("abrir");
    ambiente
        .acoes
        .abrir_conversa(GRUPO)
        .await
        .expect("abrir grupo");
    ambiente
        .acoes
        .definir_presenca(true)
        .await
        .expect("presença");

    let estados = ambiente.chamadas("enviar_estado_conversa");
    assert_eq!(estados.len(), 2);
    assert!(
        tem(&estados[0], &["Digitando"]) && tem(&estados[1], &["Pausado"]),
        "{estados:?}"
    );
    let assinou = ambiente.chamadas("assinar_presenca");
    assert_eq!(
        assinou.len(),
        1,
        "só assina presença de conversa direta: {assinou:?}"
    );
    assert!(tem(&assinou[0], &["556299990000"]));
    assert_eq!(ambiente.chamadas("definir_presenca"), ["Disponivel"]);
}

#[tokio::test]
async fn contato_e_marcar_todas() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .motor
        .programar::<Result<Vec<zap_motor_contrato::InfoUsuario>, ErroMotor>>(
            "buscar_usuarios",
            Ok(vec![zap_motor_contrato::InfoUsuario {
                jid: jid(MARCOS),
                telefone: None,
                lid: None,
                recado: Some("Disponível".to_owned()),
                foto_id: None,
            }]),
        );

    let info = ambiente.acoes.contato(MARCOS).await.expect("contato");

    assert_eq!(info.recado, "Disponível");
    assert_eq!(info.numero, "556299990000");
    for j in ["a@g.us", "b@g.us"] {
        ambiente.salvar(recebida(j, "x", MARCOS, 5));
    }
    ambiente.salvar(recebida("lida@g.us", "y", MARCOS, 5));
    ambiente.historico.marcar_lida("lida@g.us").expect("lida");
    let n = ambiente
        .acoes
        .marcar_todas_lidas()
        .await
        .expect("marcar todas");
    assert_eq!(n, 2);
    assert_eq!(ambiente.chamadas("marcar_lidas").len(), 2);
}

fn minha(id: &str, em: i64) -> Mensagem {
    Mensagem {
        de_mim: true,
        texto: "eu".to_owned(),
        ..recebida(GRUPO, id, TELEFONE_PROPRIO, em)
    }
}

#[tokio::test]
async fn favoritar_mensagem_manda_estrela_e_grava() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(Mensagem {
        texto: "oi".to_owned(),
        ..recebida(GRUPO, "O1", MARCOS, 1)
    });
    ambiente.salvar(minha("M1", 2));

    ambiente
        .acoes
        .favoritar_mensagem(GRUPO, "O1", true)
        .await
        .expect("favoritar");

    let estrelas = ambiente.chamadas("marcar_estrela");
    assert!(
        tem(
            &estrelas[0],
            &[
                r#"id: "O1""#,
                "remetente: Some(Jid { user: \"556299990000\"",
                "de_mim: false",
                ", true)"
            ]
        ),
        "estrela de mensagem alheia no grupo: {estrelas:?}"
    );
    let gravada = ambiente.historico.mensagem_por_id(GRUPO, "O1").expect("O1");
    assert!(gravada.favorita, "deveria gravar a estrela");
    ambiente
        .acoes
        .favoritar_mensagem(GRUPO, "M1", true)
        .await
        .expect("minha");
    let estrelas = ambiente.chamadas("marcar_estrela");
    assert!(
        tem(&estrelas[1], &["remetente: None", "de_mim: true"]),
        "mensagem minha vai sem participante: {estrelas:?}"
    );
    ambiente
        .acoes
        .favoritar_mensagem(GRUPO, "O1", false)
        .await
        .expect("desfavoritar");
    let gravada = ambiente.historico.mensagem_por_id(GRUPO, "O1").expect("O1");
    assert!(!gravada.favorita);
    assert!(tem(&ambiente.chamadas("marcar_estrela")[2], &[", false)"]));
    let inexistente = ambiente.acoes.favoritar_mensagem(GRUPO, "NAO", true).await;
    assert!(
        matches!(inexistente, Err(ErroAcao::NaoEncontrado(_))),
        "{inexistente:?}"
    );
}

#[tokio::test]
async fn favoritar_conversa_manda_lista_inteira() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .historico
        .definir_favoritas(&["a@g.us".to_owned()])
        .expect("favoritas");

    ambiente
        .acoes
        .favoritar_conversa(GRUPO, true)
        .await
        .expect("favoritar");

    let listas = ambiente.chamadas("definir_favoritas");
    assert!(
        tem(
            &listas[0],
            &[r#"user: "a""#, r#"user: "120363000000000001""#]
        ),
        "lista mandada: {listas:?}"
    );
    assert_eq!(ambiente.historico.favoritas().expect("lidas").len(), 2);
    ambiente
        .acoes
        .favoritar_conversa(GRUPO, true)
        .await
        .expect("de novo");
    assert_eq!(
        ambiente.chamadas("definir_favoritas")[1]
            .matches("Jid {")
            .count(),
        2,
        "favoritar de novo não duplica"
    );
    ambiente
        .acoes
        .favoritar_conversa("a@g.us", false)
        .await
        .expect("remover");
    let terceira = &ambiente.chamadas("definir_favoritas")[2];
    assert_eq!(terceira.matches("Jid {").count(), 1, "{terceira}");
    assert_eq!(
        ambiente.historico.favoritas().expect("lidas"),
        [GRUPO.to_owned()]
    );
}

#[tokio::test]
async fn limpar_conversa() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(recebida(GRUPO, "A1", MARCOS, 10));
    ambiente.salvar(recebida(GRUPO, "A2", MARCOS, 20));
    ambiente
        .historico
        .definir_mensagem_favorita(GRUPO, "A1", true)
        .expect("favorita");

    ambiente.acoes.limpar_conversa(GRUPO).await.expect("limpar");

    let pedidos = ambiente.chamadas("limpar_conversa");
    assert!(
        tem(
            &pedidos[0],
            &[
                "false, false",
                "last_message_timestamp: Some(20)",
                r#"id: Some("A2")"#
            ]
        ),
        "limpa mantendo as favoritas até a mais recente: {pedidos:?}"
    );
    assert_eq!(
        ambiente.linha("SELECT group_concat(id) FROM mensagens"),
        ["A1"],
        "limpa e mantém a favorita"
    );
}

#[tokio::test]
async fn apagar_conversa() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(recebida(GRUPO, "A1", MARCOS, 10));

    ambiente.acoes.apagar_conversa(GRUPO).await.expect("apagar");

    assert!(tem(
        &ambiente.chamadas("apagar_conversa")[0],
        &[
            r#"user: "120363000000000001""#,
            "last_message_timestamp: Some(10)"
        ]
    ));
    assert_eq!(
        ambiente.linha("SELECT (SELECT count(*) FROM mensagens), (SELECT count(*) FROM conversas)"),
        ["0", "0"]
    );
}

#[tokio::test]
async fn apagar_mensagem_so_para_mim() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(recebida(GRUPO, "O1", MARCOS, 10));

    ambiente
        .acoes
        .apagar_para_mim(GRUPO, "O1")
        .await
        .expect("apagar para mim");

    let pedidos = ambiente.chamadas("apagar_mensagem_para_mim");
    assert!(
        tem(
            &pedidos[0],
            &[
                r#"id: "O1""#,
                "de_mim: false",
                "556299990000",
                ", false, Some(10))"
            ]
        ),
        "{pedidos:?}"
    );
    assert!(
        ambiente.chamadas("revogar").is_empty(),
        "não revoga para todos"
    );
    assert!(ambiente.enviadas().is_empty());
    assert_eq!(ambiente.linha("SELECT count(*) FROM mensagens"), ["0"]);
}

#[tokio::test]
async fn temporarias_liga_grava_e_marca_envios() {
    let ambiente = AmbienteAcoes::novo();

    ambiente
        .acoes
        .definir_temporarias(GRUPO, 604_800)
        .await
        .expect("ligar");

    let pedidos = ambiente.chamadas("definir_temporizador");
    assert_eq!(pedidos.len(), 1);
    assert!(
        tem(&pedidos[0], &["120363000000000001", ", 604800)"]),
        "{pedidos:?}"
    );
    assert_eq!(
        ambiente
            .historico
            .resumo_de(GRUPO)
            .expect("resumo")
            .temporarias,
        604_800
    );
    let invalido = ambiente.acoes.definir_temporarias(GRUPO, 3600).await;
    assert!(
        matches!(&invalido, Err(ErroAcao::Invalido(m)) if m.starts_with("temporizador inválido")),
        "só 0, 24 h, 7 e 90 dias: {invalido:?}"
    );
    ambiente
        .acoes
        .enviar_texto(GRUPO, "some", "", &[])
        .await
        .expect("texto");
    ambiente
        .acoes
        .enviar_contatos(GRUPO, &[MARCOS.to_owned()])
        .await
        .expect("contato");
    let enviados = ambiente.motor.enviados();
    assert_eq!(enviados[0].expiracao_efemera, Some(604_800), "texto");
    assert_eq!(enviados[1].expiracao_efemera, Some(604_800), "contato");
    ambiente
        .acoes
        .definir_temporarias(GRUPO, 0)
        .await
        .expect("desligar");
    ambiente
        .acoes
        .enviar_texto(GRUPO, "fica", "", &[])
        .await
        .expect("texto");
    let terceiro = &ambiente.motor.enviados()[2];
    assert_eq!(terceiro.expiracao_efemera, None);
    assert_eq!(
        terceiro.mensagem.conversation.as_deref(),
        Some("fica"),
        "desligado volta ao texto simples"
    );
}

#[tokio::test]
async fn bloquear_e_listar() {
    let ambiente = AmbienteAcoes::novo();

    ambiente
        .acoes
        .bloquear(MARCOS, true)
        .await
        .expect("bloquear");
    assert_eq!(
        ambiente.gravador.bloqueados(),
        [jid(MARCOS)],
        "a lista em memória do gravador acompanha"
    );
    ambiente
        .acoes
        .bloquear(MARCOS, false)
        .await
        .expect("desbloquear");

    let pedidos = ambiente.chamadas("bloquear");
    assert!(
        tem(&pedidos[0], &["556299990000", ", true)"]),
        "{pedidos:?}"
    );
    assert!(
        tem(&pedidos[1], &["556299990000", ", false)"]),
        "{pedidos:?}"
    );
    assert!(ambiente.gravador.bloqueados().is_empty());
    let grupo = ambiente.acoes.bloquear(GRUPO, true).await;
    assert!(
        matches!(&grupo, Err(ErroAcao::Invalido(m)) if m == "só contatos podem ser bloqueados"),
        "{grupo:?}"
    );
    let lid = "777@lid";
    ambiente.motor.programar::<Result<Vec<Jid>, ErroMotor>>(
        "lista_de_bloqueio",
        Ok(vec![jid(MARCOS), jid(lid)]),
    );
    let lista = ambiente.acoes.bloqueados().await.expect("lista");
    assert_eq!(lista, [MARCOS.to_owned(), lid.to_owned()]);
}

#[tokio::test]
async fn bloquear_numero_sem_whatsapp_responde_como_o_go() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .motor
        .programar::<Result<(), ErroMotor>>("bloquear", Err(ErroMotor::NumeroSemWhatsApp));

    let resultado = ambiente.acoes.bloquear(MARCOS, true).await;

    assert!(
        matches!(&resultado, Err(e @ ErroAcao::Recusado(ErroMotor::NumeroSemWhatsApp)) if e.to_string() == "este número não tem WhatsApp"),
        "{resultado:?}"
    );
    assert!(ambiente.gravador.bloqueados().is_empty());
}

#[tokio::test]
async fn numero_no_whatsapp() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .motor
        .programar::<Result<Vec<ResultadoNumero>, ErroMotor>>(
            "numeros_no_whatsapp",
            Ok(vec![ResultadoNumero {
                jid: jid("777@lid"),
                telefone: Some(jid(MARCOS)),
                lid: Some(jid("777@lid")),
                registrado: true,
            }]),
        );
    ambiente
        .motor
        .programar::<Result<Vec<ResultadoNumero>, ErroMotor>>(
            "numeros_no_whatsapp",
            Ok(vec![ResultadoNumero {
                jid: jid("551100000000@s.whatsapp.net"),
                telefone: None,
                lid: None,
                registrado: false,
            }]),
        );

    let com = ambiente
        .acoes
        .numero_no_whatsapp("556299990000")
        .await
        .expect("com WhatsApp");
    assert_eq!(com, MARCOS);
    assert!(tem(
        &ambiente.chamadas("numeros_no_whatsapp")[0],
        &[r#"user: "556299990000""#]
    ));
    let sem = ambiente
        .acoes
        .numero_no_whatsapp("551100000000")
        .await
        .expect("sem WhatsApp");
    assert_eq!(sem, "");
    for ruim in ["", "55 62", "+5562", "abc"] {
        let r = ambiente.acoes.numero_no_whatsapp(ruim).await;
        assert!(
            matches!(&r, Err(ErroAcao::Invalido(m)) if m == "número inválido: informe só os dígitos, com o código do país"),
            "{ruim:?} deveria ser inválido: {r:?}"
        );
    }
}

#[tokio::test]
async fn link_de_convite() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar::<Result<String, ErroMotor>>(
        "link_de_convite",
        Ok("https://chat.whatsapp.com/ABC123".to_owned()),
    );

    let link = ambiente.acoes.link_convite(GRUPO).await.expect("link");

    assert_eq!(link, "https://chat.whatsapp.com/ABC123");
    assert!(tem(
        &ambiente.chamadas("link_de_convite")[0],
        &["120363000000000001", ", false)"]
    ));
    let direta = ambiente.acoes.link_convite(MARCOS).await;
    assert!(
        matches!(&direta, Err(ErroAcao::Invalido(m)) if m == "só grupos têm link de convite"),
        "{direta:?}"
    );
}

#[tokio::test]
async fn modo_anonimo_nao_manda_recibo() {
    let mut ambiente = AmbienteAcoes::novo();
    ambiente.salvar(recebida(GRUPO, "a", MARCOS, 10));

    ambiente
        .acoes
        .definir_modo_anonimo(true)
        .await
        .expect("ligar");

    let recusa = ambiente.acoes.marcar_lida(GRUPO).await;
    assert!(
        matches!(&recusa, Err(ErroAcao::Conflito(m)) if m == "modo anônimo ligado: nada é marcado como lido"),
        "{recusa:?}"
    );
    let todas = ambiente.acoes.marcar_todas_lidas().await;
    assert!(matches!(todas, Err(ErroAcao::Conflito(_))), "{todas:?}");
    assert!(ambiente.chamadas("marcar_lidas").is_empty());
    assert!(ambiente.chamadas("marcar_conversa_lida").is_empty());
    assert_eq!(ambiente.linha("SELECT lida_ate FROM conversas"), ["0"]);
    assert!(ambiente.publicados().contains(&"anonimo"));
    ambiente
        .acoes
        .definir_modo_anonimo(false)
        .await
        .expect("desligar");
    ambiente.acoes.marcar_lida(GRUPO).await.expect("volta");
    assert_eq!(ambiente.chamadas("marcar_lidas").len(), 1);
}

#[tokio::test]
async fn modo_anonimo_sobrevive_ao_reinicio() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .acoes
        .definir_modo_anonimo(true)
        .await
        .expect("ligar");

    let novo = zap_servico::Acoes::novo(ambiente.servico.clone(), ambiente.gravador.clone());
    assert!(!novo.modo_anonimo(), "sem carregar, começa desligado");
    novo.carregar_modo_anonimo().await.expect("carregar");

    assert!(novo.modo_anonimo(), "o modo deveria voltar ligado");
}

#[tokio::test]
async fn modo_anonimo_nao_fica_online() {
    let ambiente = AmbienteAcoes::novo();

    ambiente.acoes.definir_presenca(true).await.expect("foco");
    ambiente
        .acoes
        .definir_modo_anonimo(true)
        .await
        .expect("sai do online");
    ambiente
        .acoes
        .definir_presenca(true)
        .await
        .expect("foco de novo");
    ambiente
        .acoes
        .definir_modo_anonimo(false)
        .await
        .expect("volta");
    ambiente
        .acoes
        .definir_presenca(false)
        .await
        .expect("perdeu o foco");
    ambiente
        .acoes
        .definir_modo_anonimo(true)
        .await
        .expect("sem foco");
    ambiente
        .acoes
        .definir_modo_anonimo(false)
        .await
        .expect("desligar sem foco");

    let (a, u) = ("Disponivel", "Indisponivel");
    assert_eq!(ambiente.chamadas("definir_presenca"), [a, u, u, a, u, u, u]);
}

#[tokio::test(start_paused = true)]
async fn presenca_sem_resposta_do_whatsapp_desiste_no_prazo_e_solta_a_trava() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.travar("definir_presenca");

    let primeira = tokio::time::timeout(
        Duration::from_secs(120),
        ambiente.acoes.definir_presenca(true),
    )
    .await;
    let segunda = tokio::time::timeout(
        Duration::from_secs(120),
        ambiente.acoes.definir_presenca(false),
    )
    .await;

    assert!(
        matches!(primeira, Ok(Err(ErroAcao::Prazo(_)))),
        "{primeira:?}"
    );
    assert!(
        matches!(segunda, Ok(Err(ErroAcao::Prazo(_)))),
        "{segunda:?}"
    );
}
