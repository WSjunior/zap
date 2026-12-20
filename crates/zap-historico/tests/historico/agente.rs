//! Fila da ponte de agente com a política da conta passada por parâmetro, menus de aprovação e
//! interações, com o instante fixo.

use jiff::Timestamp;

use zap_api::{EntradaAgente, EscolhaAprovacao, Interacao, OpcaoInteracao};
use zap_historico::{ErroHistorico, Historico, Mensagem, RespostaAgente};

use crate::apoio::{BOT_INTERACAO, CHAVE, DONO, GRUPO, abrir_teste, mensagem, politica};

/// Instante fixo dos testes da fila.
const AGORA: Timestamp = Timestamp::constant(1_700_000_000, 0);

/// Um autorizado além do dono.
const AUTORIZADO: &str = "5511900000003@s.whatsapp.net";

/// Outro grupo autorizado.
const OUTRO_GRUPO: &str = "120363000000000002@g.us";

fn ids(entradas: &[EntradaAgente]) -> Vec<&str> {
    entradas.iter().map(|e| e.mensagem.id.as_str()).collect()
}

/// Mensagem com a menção à conta no grupo `grupo`, em `em`.
fn mencao(grupo: &str, id: &str, em: i64) -> Mensagem {
    mensagem(grupo, id, "123@lid", em, "texto", "@bot ajuda")
}

#[test]
fn ocorrencia_de_anexo_sem_legenda_nao_impede_abrir_configuracoes() {
    let b = abrir_teste();
    let p = politica(&[], &[]);
    b.db.salvar_mensagem_nova(&mensagem(DONO, "anexo", DONO, 100, "documento", ""), &p)
        .expect("salvar");
    let entradas = b.db.pendentes_agente(&p, 0, AGORA).expect("pendentes");
    b.db.assumir_agente(&p, entradas[0].mensagem.seq, "gateway")
        .expect("assumir");
    b.db.concluir_agente(
        entradas[0].mensagem.seq,
        "gateway",
        "falha",
        "Não foi possível obter anexo",
    )
    .expect("concluir");
    assert!(
        b.db.estado_agente().is_ok(),
        "anexo sem legenda tornou as configurações indisponíveis"
    );
}

#[test]
fn conversa_direta_recebe_somente_novas_de_quem_e_autorizado() {
    let b = abrir_teste();
    let p = politica(&[AUTORIZADO], &[GRUPO]);
    let casos = [
        (DONO, "dono", false, false),
        (AUTORIZADO, "autorizado", false, false),
        (AUTORIZADO, "autorizado", false, false),
        (AUTORIZADO, "antiga", false, true),
        (AUTORIZADO, "resposta", true, false),
        ("5511888888888@s.whatsapp.net", "estranho", false, false),
        (GRUPO, "grupo sem menção", false, false),
    ];
    for (jid, id, propria, historica) in casos {
        let m = Mensagem {
            de_mim: propria,
            ..mensagem(jid, id, jid, 100, "texto", "olá")
        };
        if historica {
            b.db.salvar_mensagem(&m).expect("salvar");
        } else {
            b.db.salvar_mensagem_nova(&m, &p).expect("salvar nova");
        }
    }
    let pendentes = b.db.pendentes_agente(&p, 0, AGORA).expect("pendentes");
    assert_eq!(
        ids(&pendentes),
        ["dono", "autorizado"],
        "a ponte admitiu histórico, resposta, duplicata, grupo ou remetente não autorizado"
    );
    assert_eq!(
        (
            pendentes[1].solicitante.as_str(),
            pendentes[1].mencao_direta
        ),
        (AUTORIZADO, false)
    );
    let depois =
        b.db.pendentes_agente(&p, pendentes[0].mensagem.seq, AGORA)
            .expect("pendentes depois");
    assert_eq!(ids(&depois), ["autorizado"]);
}

/// A política é conferida a cada leitura: quem sai dos autorizados perde os pedidos que ainda
/// não foram assumidos.
#[test]
fn tirar_o_autorizado_revoga_o_pedido_pendente() {
    let b = abrir_teste();
    let antes = politica(&[AUTORIZADO], &[]);
    b.db.salvar_mensagem_nova(
        &mensagem(AUTORIZADO, "N1", AUTORIZADO, 100, "texto", "olá"),
        &antes,
    )
    .expect("salvar");
    let seq = b.db.pendentes_agente(&antes, 0, AGORA).expect("pendentes")[0]
        .mensagem
        .seq;
    let depois = politica(&[], &[]);
    assert!(
        b.db.pendentes_agente(&depois, 0, AGORA)
            .expect("pendentes")
            .is_empty()
    );
    assert!(matches!(
        b.db.assumir_agente(&depois, seq, "gateway"),
        Err(ErroHistorico::Conflito)
    ));
}

#[test]
fn disputa_pelo_pedido_e_retomada_so_das_pendencias_seguras() {
    let b = abrir_teste();
    let p = politica(&[], &[]);
    for id in ["N1", "N2"] {
        b.db.salvar_mensagem_nova(&mensagem(DONO, id, DONO, 100, "texto", "olá"), &p)
            .expect("salvar");
    }
    let pendentes = b.db.pendentes_agente(&p, 0, AGORA).expect("pendentes");
    let seq = pendentes[0].mensagem.seq;
    let db = &b.db;
    let p = &p;
    let assumiram = std::thread::scope(|escopo| {
        let tarefas: Vec<_> = ["primeiro", "segundo"]
            .into_iter()
            .map(|gateway| escopo.spawn(move || db.assumir_agente(p, seq, gateway)))
            .collect();
        tarefas
            .into_iter()
            .map(|t| t.join().expect("thread"))
            .filter(Result::is_ok)
            .count()
    });
    assert_eq!(
        assumiram, 1,
        "o mesmo pedido foi assumido por {assumiram} consumidores"
    );
    drop(b.db);
    let reaberto = Historico::abrir(&b.caminho, &CHAVE).expect("reabrir");
    reaberto.iniciar_agente("novo-gateway").expect("iniciar");
    let restantes = reaberto.pendentes_agente(p, 0, AGORA).expect("pendentes");
    assert_eq!(
        ids(&restantes),
        ["N2"],
        "pedido em execução foi repetido ou pendência perdida"
    );
    let estado = reaberto.estado_agente().expect("estado");
    assert_eq!(
        estado.contagens.get("incerto"),
        Some(&1),
        "interrupção não sinalizada: {estado:?}"
    );
}

#[test]
fn estado_traz_o_nome_que_o_agente_informou() {
    let b = abrir_teste();
    assert_eq!(b.db.estado_agente().expect("estado").agente_nome, "");
    b.db.definir_meta("agente_nome", "Assistente")
        .expect("nome");
    assert_eq!(
        b.db.estado_agente().expect("estado").agente_nome,
        "Assistente",
        "a tela mostra o nome do agente na conexão"
    );
}

#[test]
fn mencao_no_grupo_fica_vinculada_ao_pedido_e_ao_grupo() {
    let b = abrir_teste();
    let p = politica(&[AUTORIZADO], &[GRUPO, OUTRO_GRUPO]);
    let m = mencao(GRUPO, "pedido", AGORA.as_second());
    b.db.salvar_mensagem(&m).expect("salvar");
    b.db.enfileirar_mencao(&p, &m, AUTORIZADO, AGORA)
        .expect("enfileirar");
    let entradas = b.db.pendentes_agente(&p, 0, AGORA).expect("pendentes");
    assert_eq!(ids(&entradas), ["pedido"], "grupo não admitido");
    assert_eq!(
        (entradas[0].solicitante.as_str(), entradas[0].mencao_direta),
        (AUTORIZADO, true),
        "quem pediu no grupo é o autor autenticado da menção"
    );
    let seq = entradas[0].mensagem.seq;
    assert!(
        !b.db.autoriza_resposta_grupo(&p, seq, "worker", GRUPO),
        "envio antes de assumir"
    );
    b.db.assumir_agente(&p, seq, "worker").expect("assumir");
    assert!(
        b.db.autoriza_resposta_grupo(&p, seq, "worker", GRUPO),
        "resposta no grupo recusada"
    );
    for (gateway, destino) in [
        ("outro", GRUPO),
        ("worker", OUTRO_GRUPO),
        ("worker", "120363000000000009@g.us"),
        ("worker", AUTORIZADO),
    ] {
        assert!(
            !b.db.autoriza_resposta_grupo(&p, seq, gateway, destino),
            "escopo de resposta ampliado: {gateway} {destino}"
        );
    }
    b.db.mensagem_agente(&p, seq, "worker")
        .expect("mensagem do pedido");
    let sem_grupo = politica(&[AUTORIZADO], &[OUTRO_GRUPO]);
    assert!(
        !b.db
            .autoriza_resposta_grupo(&sem_grupo, seq, "worker", GRUPO),
        "revogação do grupo ignorada"
    );
    assert!(matches!(
        b.db.mensagem_agente(&sem_grupo, seq, "worker"),
        Err(ErroHistorico::Conflito)
    ));
}

#[test]
fn mencao_so_entra_de_autorizado_em_grupo_autorizado() {
    let b = abrir_teste();
    let p = politica(&[AUTORIZADO], &[GRUPO]);
    let agora = AGORA.as_second();
    let casos = [
        (
            mencao(GRUPO, "estranho", agora),
            "5511888888888@s.whatsapp.net",
        ),
        (mencao(OUTRO_GRUPO, "fora", agora), AUTORIZADO),
        (
            Mensagem {
                de_mim: true,
                ..mencao(GRUPO, "minha", agora)
            },
            AUTORIZADO,
        ),
        (mencao(GRUPO, "lid", agora), "123@lid"),
    ];
    for (m, solicitante) in &casos {
        b.db.salvar_mensagem(m).expect("salvar");
        b.db.enfileirar_mencao(&p, m, solicitante, AGORA)
            .expect("enfileirar");
    }
    assert!(
        b.db.pendentes_agente(&p, 0, AGORA)
            .expect("pendentes")
            .is_empty()
    );
}

#[test]
fn mencao_fora_da_janela_nao_entra() {
    let b = abrir_teste();
    let p = politica(&[], &[GRUPO]);
    let agora = AGORA.as_second();
    for (id, em) in [
        ("velho", agora - 301),
        ("futuro", agora + 61),
        ("limite", agora - 300),
    ] {
        let m = mencao(GRUPO, id, em);
        b.db.salvar_mensagem(&m).expect("salvar");
        b.db.enfileirar_mencao(&p, &m, DONO, AGORA)
            .expect("enfileirar");
    }
    assert_eq!(
        ids(&b.db.pendentes_agente(&p, 0, AGORA).expect("pendentes")),
        ["limite"],
        "janela de cinco minutos"
    );
    let depois = Timestamp::from_second(agora + 1).expect("instante");
    assert!(
        b.db.pendentes_agente(&p, 0, depois)
            .expect("pendentes")
            .is_empty(),
        "o pedido de grupo velho continua pendente"
    );
}

#[test]
fn resposta_reservada_uma_vez() {
    let b = abrir_teste();
    let primeira =
        b.db.reservar_resposta_agente("k", "resumo", "d@s.whatsapp.net", "desc", AGORA)
            .expect("reservar");
    assert!(primeira.nova, "primeira reserva");
    assert_eq!(primeira.resposta.estado, "incerto");
    let resposta = RespostaAgente {
        estado: "enviada".to_owned(),
        id: "M1".to_owned(),
        em: 10,
        erro: String::new(),
    };
    b.db.registrar_resposta_agente("k", &resposta)
        .expect("registrar");
    let segunda =
        b.db.reservar_resposta_agente("k", "resumo", "d@s.whatsapp.net", "desc", AGORA)
            .expect("reservar");
    assert_eq!(
        (segunda.nova, segunda.resposta),
        (false, resposta),
        "a segunda reserva devolve o envio feito"
    );
    assert!(
        matches!(
            b.db.reservar_resposta_agente("k", "outro", "d@s.whatsapp.net", "desc", AGORA),
            Err(ErroHistorico::RespostaReutilizada)
        ),
        "identidade reutilizada com outro conteúdo"
    );
}

#[test]
fn escolha_de_aprovacao_vale_uma_vez_e_por_24_horas() {
    let b = abrir_teste();
    let p = politica(&[], &[]);
    let opcoes = ["sim".to_owned(), "nao".to_owned()];
    b.db.registrar_menu_aprovacao(&p, "MENU", DONO, &opcoes, AGORA)
        .expect("menu");
    let escolha = EscolhaAprovacao {
        id: "sim".to_owned(),
        resposta_a: "MENU".to_owned(),
    };
    let depois =
        |segundos: i64| Timestamp::from_second(AGORA.as_second() + segundos).expect("instante");
    let consumir = |id: &str, escolha: &EscolhaAprovacao, agora| {
        b.db.consumir_escolha_aprovacao(&p, DONO, DONO, id, escolha, agora)
            .expect("consumir")
    };
    assert!(
        !consumir("C0", &escolha, depois(24 * 3600 + 1)),
        "menu vencido"
    );
    let estranha = EscolhaAprovacao {
        id: "talvez".to_owned(),
        ..escolha.clone()
    };
    assert!(!consumir("C1", &estranha, depois(10)), "opção fora do menu");
    assert!(
        consumir("C2", &escolha, depois(24 * 3600)),
        "escolha válida"
    );
    assert!(
        !consumir("C3", &escolha, depois(20)),
        "o menu só vale uma vez"
    );
    assert_eq!(
        b.db.escolha_aprovacao("C2").expect("escolha"),
        Some(escolha),
        "escolha consumida"
    );
    assert_eq!(
        b.db.escolha_aprovacao("C3").expect("escolha"),
        None,
        "escolha recusada"
    );
}

/// O menu de aprovação é só do dono: nem um autorizado o recebe nem escolhe nele.
#[test]
fn aprovacao_so_vale_para_o_dono() {
    let b = abrir_teste();
    let p = politica(&[AUTORIZADO], &[]);
    let opcoes = ["sim".to_owned()];
    assert!(matches!(
        b.db.registrar_menu_aprovacao(&p, "MENU", AUTORIZADO, &opcoes, AGORA),
        Err(ErroHistorico::Conflito)
    ));
    b.db.registrar_menu_aprovacao(&p, "MENU", DONO, &opcoes, AGORA)
        .expect("menu do dono");
    let escolha = EscolhaAprovacao {
        id: "sim".to_owned(),
        resposta_a: "MENU".to_owned(),
    };
    assert!(
        !b.db
            .consumir_escolha_aprovacao(&p, AUTORIZADO, AUTORIZADO, "C1", &escolha, AGORA)
            .expect("consumir"),
        "escolha de quem não é o dono"
    );
    assert!(matches!(
        b.db.confirmar_menu_aprovacao(&p, "chave", "sim"),
        Err(ErroHistorico::NaoEncontrado)
    ));
}

#[test]
fn interacao_fecha_fora_da_janela_e_so_e_tomada_uma_vez() {
    let b = abrir_teste();
    let m = mensagem(BOT_INTERACAO, "I1", BOT_INTERACAO, 100, "interativo", "");
    b.db.salvar_mensagem(&m).expect("salvar");
    let interacao = Interacao {
        tipo: "lista".to_owned(),
        opcoes: vec![OpcaoInteracao {
            id: "a".to_owned(),
            titulo: "<A & B>".to_owned(),
        }],
        fechada: false,
        em: AGORA.as_second(),
        escolhida: None,
    };
    b.db.guardar_interacao(BOT_INTERACAO, "I1", &interacao)
        .expect("guardar");
    let fora = Timestamp::from_second(AGORA.as_second() + 301).expect("instante");
    assert!(
        b.db.ler_interacao(BOT_INTERACAO, "I1", fora)
            .expect("ler")
            .fechada,
        "fora da janela vem fechada"
    );
    assert!(
        !b.db
            .ler_interacao(BOT_INTERACAO, "I1", AGORA)
            .expect("ler")
            .fechada,
        "dentro da janela"
    );
    assert!(
        matches!(
            b.db.tomar_interacao(BOT_INTERACAO, "I1", "b", AGORA),
            Err(ErroHistorico::Conflito)
        ),
        "opção fora do menu"
    );
    assert!(
        b.db.tomar_interacao(BOT_INTERACAO, "I1", "a", AGORA)
            .expect("tomar")
            .fechada
    );
    assert!(
        matches!(
            b.db.tomar_interacao(BOT_INTERACAO, "I1", "a", AGORA),
            Err(ErroHistorico::Conflito)
        ),
        "a mesma interação não é tomada duas vezes"
    );
    assert!(
        matches!(
            b.db.ler_interacao("outro@s.whatsapp.net", "I1", AGORA),
            Err(ErroHistorico::NaoEncontrado)
        ),
        "só o bot de interação"
    );
}

#[test]
fn interacao_tomada_guarda_a_opcao_escolhida() {
    let b = abrir_teste();
    let m = mensagem(BOT_INTERACAO, "I2", BOT_INTERACAO, 100, "interativo", "");
    b.db.salvar_mensagem(&m).expect("salvar");
    let opcao = |id: &str| OpcaoInteracao {
        id: id.to_owned(),
        titulo: id.to_uppercase(),
    };
    let interacao = Interacao {
        tipo: "list".to_owned(),
        opcoes: vec![opcao("a"), opcao("b")],
        fechada: false,
        em: AGORA.as_second(),
        escolhida: None,
    };
    b.db.guardar_interacao(BOT_INTERACAO, "I2", &interacao)
        .expect("guardar");
    assert_eq!(
        b.db.ler_interacao(BOT_INTERACAO, "I2", AGORA)
            .expect("ler")
            .escolhida,
        None,
        "aberta, sem escolha"
    );
    b.db.tomar_interacao(BOT_INTERACAO, "I2", "b", AGORA)
        .expect("tomar");
    let lida = b.db.ler_interacao(BOT_INTERACAO, "I2", AGORA).expect("ler");
    assert!(lida.fechada);
    assert_eq!(
        lida.escolhida.as_deref(),
        Some("b"),
        "a escolha fica guardada"
    );
}

#[test]
fn resposta_que_falhou_aparece_no_painel_sem_contar_como_incerta() {
    let b = abrir_teste();
    for (chave, estado, erro) in [
        ("resposta-falha", "falha", "este número não tem WhatsApp"),
        ("resposta-incerta", "incerto", ""),
        ("resposta-enviada", "enviada", ""),
    ] {
        b.db.reservar_resposta_agente(chave, "resumo", "5511@s.whatsapp.net", chave, AGORA)
            .expect("reservar");
        b.db.registrar_resposta_agente(
            chave,
            &RespostaAgente {
                estado: estado.to_owned(),
                erro: erro.to_owned(),
                ..RespostaAgente::default()
            },
        )
        .expect("registrar");
    }

    let estado = b.db.estado_agente().expect("estado");

    assert_eq!(estado.respostas_incertas, 1, "{estado:?}");
    let mut respostas: Vec<(&str, &str, &str)> = estado
        .ocorrencias
        .iter()
        .filter(|o| o.origem == "Resposta")
        .map(|o| (o.identidade.as_str(), o.estado.as_str(), o.erro.as_str()))
        .collect();
    respostas.sort_unstable();
    assert_eq!(
        respostas,
        [
            ("resposta-falha", "falha", "este número não tem WhatsApp"),
            (
                "resposta-incerta",
                "incerto",
                "A tentativa não teve confirmação local; confira antes de repetir."
            ),
        ],
        "a falha sumiu do painel ou a enviada apareceu"
    );
}

/// O painel de quem consome o `GET /automacao` separa o pedido que falhou do que ficou incerto
/// pelo estado, não pelo texto do motivo.
#[test]
fn pedido_que_falhou_e_o_interrompido_trazem_o_proprio_estado() {
    let b = abrir_teste();
    let p = politica(&[], &[]);
    for id in ["P1", "P2"] {
        b.db.salvar_mensagem_nova(&mensagem(DONO, id, DONO, 100, "texto", "olá"), &p)
            .expect("salvar");
    }
    let pendentes = b.db.pendentes_agente(&p, 0, AGORA).expect("pendentes");
    let (falhou, interrompido) = (pendentes[0].mensagem.seq, pendentes[1].mensagem.seq);
    b.db.assumir_agente(&p, falhou, "gateway").expect("assumir");
    b.db.concluir_agente(falhou, "gateway", "falha", "sem resposta")
        .expect("concluir");
    b.db.assumir_agente(&p, interrompido, "gateway")
        .expect("assumir");
    b.db.iniciar_agente("outro-gateway").expect("iniciar");

    let estado = b.db.estado_agente().expect("estado");

    let mut pedidos: Vec<(String, &str)> = estado
        .ocorrencias
        .iter()
        .filter(|o| o.origem == "Pedido")
        .map(|o| (o.identidade.clone(), o.estado.as_str()))
        .collect();
    pedidos.sort_unstable();
    let mut esperado = vec![
        (falhou.to_string(), "falha"),
        (interrompido.to_string(), "incerto"),
    ];
    esperado.sort_unstable();
    assert_eq!(pedidos, esperado, "{estado:?}");
}
