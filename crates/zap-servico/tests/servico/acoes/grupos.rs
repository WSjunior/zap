//! Grupos: dados, membros, nome e descrição, saída, criação, convites e permissões.

use wacore_binary::Jid;

use zap_api::{ConfigGrupo, Contato};
use zap_historico::Grupo;
use zap_motor_contrato::{
    EntradaGrupo, ErroMotor, InfoGrupo, ParticipanteGrupo, ResultadoParticipante,
};
use zap_servico::ErroAcao;

use super::{AmbienteAcoes, recebida};
use crate::apoio::{GRUPO, MARCOS, TELEFONE_PROPRIO, jid};

const ANA: &str = "556211110000@s.whatsapp.net";
const CONVIDADO: &str = "120363777@g.us";

/// O grupo dos testes: Marcos dono e admin, e eu, admin quando pedido.
fn futebol(eu_admin: bool, travado: bool, so_admins: bool) -> InfoGrupo {
    InfoGrupo {
        jid: jid(GRUPO),
        nome: "Futebol".to_owned(),
        descricao: Some("quinta 20h".to_owned()),
        participantes: vec![
            participante(MARCOS, true, true),
            participante(TELEFONE_PROPRIO, eu_admin, false),
        ],
        so_admins_enviam: so_admins,
        so_admins_editam: travado,
        ..InfoGrupo::default()
    }
}

fn participante(de: &str, admin: bool, dono: bool) -> ParticipanteGrupo {
    ParticipanteGrupo {
        jid: jid(de),
        telefone: None,
        lid: None,
        admin,
        super_admin: dono,
        erro: None,
    }
}

fn programar_grupo(ambiente: &AmbienteAcoes, info: InfoGrupo) {
    ambiente
        .motor
        .programar("buscar_grupo", Ok::<_, ErroMotor>(info));
}

fn salvar_contato(ambiente: &AmbienteAcoes, de: &str, nome: &str) {
    ambiente
        .historico
        .salvar_contato(
            &Contato {
                jid: de.to_owned(),
                nome: nome.to_owned(),
                numero: de.split('@').next().unwrap_or_default().to_owned(),
                ..Default::default()
            },
            true,
        )
        .expect("salvar contato");
}

fn resumo(ambiente: &AmbienteAcoes, conversa: &str) -> zap_api::ResumoConversa {
    ambiente.historico.resumo_de(conversa).expect("resumo")
}

#[tokio::test]
async fn grupo() {
    let ambiente = AmbienteAcoes::novo();
    salvar_contato(&ambiente, MARCOS, "Marcos");
    programar_grupo(&ambiente, futebol(false, false, false));

    let g = ambiente.acoes.grupo(GRUPO).await.expect("grupo");

    assert_eq!(g.nome, "Futebol");
    assert_eq!(g.descricao, "quinta 20h");
    assert_eq!(g.participantes.len(), 2);
    let marcos = &g.participantes[0];
    assert_eq!(marcos.nome, "Marcos");
    assert!(marcos.admin && marcos.dono, "participante: {marcos:?}");
    assert_eq!(g.participantes[1].nome, "Você");
    assert!(g.participantes[1].eu);
    assert!(!g.sou_admin);
}

#[tokio::test]
async fn grupo_sabe_quando_sou_admin() {
    let ambiente = AmbienteAcoes::novo();
    programar_grupo(&ambiente, futebol(true, false, false));

    let g = ambiente.acoes.grupo(GRUPO).await.expect("grupo");

    assert!(g.sou_admin, "deveria saber que sou admin");
}

#[tokio::test]
async fn permissao_de_editar_o_grupo() {
    let ambiente = AmbienteAcoes::novo();
    programar_grupo(&ambiente, futebol(false, true, false));
    programar_grupo(&ambiente, futebol(true, true, false));
    programar_grupo(&ambiente, futebol(false, false, false));

    let travado = ambiente.acoes.grupo(GRUPO).await.expect("grupo");
    let admin = ambiente.acoes.grupo(GRUPO).await.expect("grupo");
    let livre = ambiente.acoes.grupo(GRUPO).await.expect("grupo");

    assert!(!travado.pode_editar, "grupo travado: só admin edita");
    assert!(admin.pode_editar, "admin edita");
    assert!(livre.pode_editar, "grupo livre: todos editam");
}

#[tokio::test]
async fn grupo_traz_configuracao() {
    let ambiente = AmbienteAcoes::novo();
    programar_grupo(&ambiente, futebol(false, true, true));

    let g = ambiente.acoes.grupo(GRUPO).await.expect("grupo");

    assert!(
        g.so_admins_enviam && g.so_admins_editam && !g.aprovacao,
        "{g:?}"
    );
}

#[tokio::test]
async fn alterar_membros_adiciona_e_explica_as_falhas() {
    let ambiente = AmbienteAcoes::novo();
    salvar_contato(&ambiente, ANA, "Ana");
    ambiente.motor.programar(
        "alterar_participantes",
        Ok::<_, ErroMotor>(vec![
            ResultadoParticipante {
                jid: jid(MARCOS),
                telefone: None,
                erro: None,
            },
            ResultadoParticipante {
                jid: jid(ANA),
                telefone: None,
                erro: Some("403".to_owned()),
            },
        ]),
    );

    let falhas = ambiente
        .acoes
        .alterar_membros(GRUPO, "adicionar", &[MARCOS.to_owned(), ANA.to_owned()])
        .await
        .expect("adicionar");

    let pedido = &ambiente.chamadas("alterar_participantes")[0];
    assert!(
        pedido.contains("Adicionar")
            && pedido.contains("556299990000")
            && pedido.contains("556211110000"),
        "pedido: {pedido}"
    );
    assert_eq!(falhas.len(), 1, "falhas: {falhas:?}");
    assert_eq!(falhas[0].nome, "Ana");
    assert_eq!(
        falhas[0].motivo,
        "a privacidade da pessoa não permite adicioná-la; só por link de convite"
    );
}

#[tokio::test]
async fn alterar_membros_acoes() {
    let ambiente = AmbienteAcoes::novo();
    for (acao, esperado) in [
        ("remover", "Remover"),
        ("promover", "Promover"),
        ("rebaixar", "Rebaixar"),
    ] {
        ambiente.motor.programar(
            "alterar_participantes",
            Ok::<_, ErroMotor>(Vec::<ResultadoParticipante>::new()),
        );
        ambiente
            .acoes
            .alterar_membros(GRUPO, acao, &[MARCOS.to_owned()])
            .await
            .unwrap_or_else(|e| panic!("{acao}: {e}"));
        let pedido = ambiente
            .chamadas("alterar_participantes")
            .pop()
            .unwrap_or_default();
        assert!(
            pedido.ends_with(&format!("{esperado})")),
            "{acao}: {pedido}"
        );
    }
}

#[tokio::test]
async fn alterar_membros_recusa_o_invalido() {
    let ambiente = AmbienteAcoes::novo();
    let casos: [(&str, &str, Vec<String>); 6] = [
        (GRUPO, "sair", vec![MARCOS.to_owned()]),
        (MARCOS, "remover", vec![TELEFONE_PROPRIO.to_owned()]),
        (GRUPO, "remover", vec![]),
        (GRUPO, "remover", vec![TELEFONE_PROPRIO.to_owned()]),
        (GRUPO, "adicionar", vec!["lixo".to_owned()]),
        (GRUPO, "adicionar", vec![GRUPO.to_owned()]),
    ];

    for (conversa, acao, membros) in casos {
        let r = ambiente
            .acoes
            .alterar_membros(conversa, acao, &membros)
            .await;
        assert!(
            matches!(r, Err(ErroAcao::Invalido(_))),
            "deveria recusar {conversa} {acao} {membros:?}: {r:?}"
        );
    }
    assert!(
        ambiente.chamadas("alterar_participantes").is_empty(),
        "não deveria pedir nada ao WhatsApp"
    );
}

#[tokio::test]
async fn renomear_e_descrever_grupo() {
    let ambiente = AmbienteAcoes::novo();

    ambiente
        .acoes
        .renomear_grupo(GRUPO, "  Pelada de quinta  ")
        .await
        .expect("renomear");
    ambiente
        .acoes
        .descrever_grupo(GRUPO, "  quinta 20h\\nquadra 3 ")
        .await
        .expect("descrever");

    assert_eq!(
        ambiente.chamadas("definir_nome_grupo"),
        vec![format!("({:?}, \"Pelada de quinta\")", jid(GRUPO))]
    );
    assert_eq!(
        ambiente.chamadas("definir_descricao_grupo"),
        vec![format!(
            "({:?}, Some(\"quinta 20h\\\\nquadra 3\"))",
            jid(GRUPO)
        )]
    );
    assert_eq!(resumo(&ambiente, GRUPO).nome, "Pelada de quinta");

    for nome in ["", "   ", &"a".repeat(101)] {
        let r = ambiente.acoes.renomear_grupo(GRUPO, nome).await;
        assert!(
            matches!(r, Err(ErroAcao::Invalido(_))),
            "deveria recusar {nome:?}: {r:?}"
        );
    }
    let direta = ambiente.acoes.renomear_grupo(MARCOS, "x").await;
    assert!(
        matches!(direta, Err(ErroAcao::Invalido(_))),
        "conversa direta não é grupo"
    );
    let longa = ambiente
        .acoes
        .descrever_grupo(GRUPO, &"a".repeat(2049))
        .await;
    assert!(
        matches!(longa, Err(ErroAcao::Invalido(_))),
        "descrição longa demais"
    );
    assert_eq!(ambiente.chamadas("definir_nome_grupo").len(), 1);
}

#[tokio::test]
async fn sair_do_grupo() {
    let mut ambiente = AmbienteAcoes::novo();
    ambiente
        .historico
        .salvar_grupo(&Grupo {
            jid: GRUPO.to_owned(),
            nome: "Futebol".to_owned(),
            ..Grupo::default()
        })
        .expect("salvar grupo");

    ambiente.acoes.sair_do_grupo(GRUPO).await.expect("sair");

    assert_eq!(ambiente.chamadas("sair_do_grupo").len(), 1);
    let r = resumo(&ambiente, GRUPO);
    assert!(r.saiu, "{r:?}");
    assert_eq!(
        (r.ultima_tipo.as_str(), r.ultima_texto.as_str()),
        ("sistema", "Você saiu")
    );
    ambiente.proximo("mensagem").await;
}

#[tokio::test]
async fn criar_grupo() {
    let ambiente = AmbienteAcoes::novo();
    // A Ana não entrou: o servidor devolve o participante dela com o erro 403 (privacidade).
    let ana = ParticipanteGrupo {
        erro: Some("403".to_owned()),
        ..participante(ANA, false, false)
    };
    ambiente.motor.programar(
        "criar_grupo",
        Ok::<_, ErroMotor>(InfoGrupo {
            jid: jid("120363999@g.us"),
            nome: "RPG".to_owned(),
            participantes: vec![
                participante(TELEFONE_PROPRIO, true, true),
                participante(MARCOS, false, false),
                ana,
            ],
            ..InfoGrupo::default()
        }),
    );

    let r = ambiente
        .acoes
        .criar_grupo(" RPG ", &[MARCOS.to_owned(), ANA.to_owned()])
        .await
        .expect("criar");

    assert_eq!(
        ambiente.chamadas("criar_grupo"),
        vec![format!("(\"RPG\", [{:?}, {:?}])", jid(MARCOS), jid(ANA))]
    );
    assert_eq!(r.jid, "120363999@g.us");
    assert_eq!(r.falhas.len(), 1, "falhas: {:?}", r.falhas);
    assert_eq!(r.falhas[0].jid, ANA);
    assert_eq!(
        r.falhas[0].motivo,
        "a privacidade da pessoa não permite adicioná-la; só por link de convite"
    );
    let res = resumo(&ambiente, &r.jid);
    assert_eq!(res.nome, "RPG");
    assert!(res.sou_admin);
    assert_eq!(res.ultima_texto, "Você criou o grupo \"RPG\"");

    for (nome, membros) in [
        ("", vec![ANA.to_owned()]),
        ("x", vec![]),
        ("x", vec![GRUPO.to_owned()]),
    ] {
        let recusa = ambiente.acoes.criar_grupo(nome, &membros).await;
        assert!(
            matches!(recusa, Err(ErroAcao::Invalido(_))),
            "deveria recusar {nome:?} {membros:?}: {recusa:?}"
        );
    }
    assert_eq!(ambiente.chamadas("criar_grupo").len(), 1);
}

/// A prévia do convite dos testes: RPG, "domingo", Marcos e eu.
fn rpg(pede_aprovacao: bool) -> InfoGrupo {
    InfoGrupo {
        jid: jid(CONVIDADO),
        nome: "RPG".to_owned(),
        descricao: Some("domingo".to_owned()),
        participantes: vec![
            participante(MARCOS, false, false),
            participante(TELEFONE_PROPRIO, false, false),
        ],
        aprovacao_entrada: pede_aprovacao,
        ..InfoGrupo::default()
    }
}

#[tokio::test]
async fn convite_e_entrar_por_link() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .motor
        .programar("consultar_convite", Ok::<_, ErroMotor>(rpg(false)));
    ambiente.motor.programar(
        "entrar_por_convite",
        Ok::<_, ErroMotor>(EntradaGrupo::Entrou(jid(CONVIDADO))),
    );
    programar_grupo(
        &ambiente,
        InfoGrupo {
            jid: jid(CONVIDADO),
            ..futebol(false, false, false)
        },
    );

    let p = ambiente
        .acoes
        .previa_convite("Entra aí: https://chat.whatsapp.com/AbCdEf123456789?mode=r_c")
        .await
        .expect("prévia");
    assert_eq!(
        (
            p.nome.as_str(),
            p.membros,
            p.jid.as_str(),
            p.descricao.as_str()
        ),
        ("RPG", 2, CONVIDADO, "domingo")
    );
    let e = ambiente
        .acoes
        .entrar_por_link("chat.whatsapp.com/AbCdEf123456789")
        .await
        .expect("entrar");

    assert_eq!(e.jid, CONVIDADO);
    assert!(!e.pendente);
    assert_eq!(
        ambiente.chamadas("consultar_convite"),
        vec!["\"AbCdEf123456789\""]
    );
    assert_eq!(
        ambiente.chamadas("entrar_por_convite"),
        vec!["\"AbCdEf123456789\""]
    );
    let r = resumo(&ambiente, CONVIDADO);
    assert_eq!(r.nome, "Futebol");
    assert!(!r.saiu);
    assert_eq!(
        r.ultima_texto,
        "Você entrou usando o link de convite deste grupo"
    );
    for link in [
        "",
        "https://exemplo.com/abc",
        "chat.whatsapp.com/",
        "chat.whatsapp.com/a b",
    ] {
        let recusa = ambiente.acoes.previa_convite(link).await;
        assert!(
            matches!(recusa, Err(ErroAcao::Invalido(_))),
            "deveria recusar o link {link:?}: {recusa:?}"
        );
    }
}

#[tokio::test]
async fn entrar_por_link_guarda_as_permissoes_do_grupo() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "entrar_por_convite",
        Ok::<_, ErroMotor>(EntradaGrupo::Entrou(jid(CONVIDADO))),
    );
    programar_grupo(
        &ambiente,
        InfoGrupo {
            jid: jid(CONVIDADO),
            ..futebol(false, false, true)
        },
    );

    let r = ambiente
        .acoes
        .entrar_por_link("https://chat.whatsapp.com/AbCdEf123456789")
        .await
        .expect("entrar");

    assert!(!r.pendente);
    let res = resumo(&ambiente, &r.jid);
    assert!(
        res.so_admins && res.nome == "Futebol",
        "permissões do grupo: {res:?}"
    );
}

#[tokio::test]
async fn entrar_por_link_com_aprovacao_fica_pendente() {
    let ambiente = AmbienteAcoes::novo();
    // O admin ainda não aprovou: a conta não é membro e a busca do grupo falha.
    ambiente.motor.programar(
        "entrar_por_convite",
        Ok::<_, ErroMotor>(EntradaGrupo::Entrou(jid(CONVIDADO))),
    );

    let r = ambiente
        .acoes
        .entrar_por_link("https://chat.whatsapp.com/AbCdEf123456789")
        .await
        .expect("entrar");

    assert!(r.pendente, "deveria ficar pendente: {r:?}");
    if let Ok(res) = ambiente.historico.resumo_de(&r.jid) {
        assert_ne!(
            res.ultima_tipo, "sistema",
            "não entrou: sem aviso de entrada"
        );
    }

    ambiente.motor.programar(
        "entrar_por_convite",
        Ok::<_, ErroMotor>(EntradaGrupo::Pendente(jid(CONVIDADO))),
    );
    let pedido = ambiente
        .acoes
        .entrar_por_link("https://chat.whatsapp.com/AbCdEf123456789")
        .await
        .expect("pedir entrada");
    assert!(pedido.pendente, "o motor já diz que espera aprovação");
}

#[tokio::test]
async fn previa_convite_avisa_aprovacao() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .motor
        .programar("consultar_convite", Ok::<_, ErroMotor>(rpg(true)));

    let p = ambiente
        .acoes
        .previa_convite("chat.whatsapp.com/AbCdEf123456789")
        .await
        .expect("prévia");

    assert!(p.precisa_aprovacao);
}

#[tokio::test]
async fn convite_redefinido_explica_ao_usuario() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "consultar_convite",
        Err::<InfoGrupo, _>(ErroMotor::ConviteRevogado),
    );

    let r = ambiente
        .acoes
        .previa_convite("chat.whatsapp.com/AbCdEf123456789")
        .await;

    match r {
        Err(ErroAcao::Recusado(_)) => {}
        outro => panic!("convite revogado é recusa: {outro:?}"),
    }
}

fn sim(v: bool) -> Option<bool> {
    Some(v)
}

#[tokio::test]
async fn configurar_grupo_so_os_campos_presentes() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .historico
        .salvar_grupo(&Grupo {
            jid: GRUPO.to_owned(),
            nome: "Futebol".to_owned(),
            ..Grupo::default()
        })
        .expect("salvar grupo");
    ambiente.salvar(zap_historico::Mensagem {
        texto: "oi".to_owned(),
        ..recebida(GRUPO, "A1", MARCOS, 10)
    });
    let g: Jid = jid(GRUPO);

    ambiente
        .acoes
        .configurar_grupo(
            GRUPO,
            ConfigGrupo {
                so_admins_enviam: sim(true),
                aprovacao: sim(false),
                ..ConfigGrupo::default()
            },
        )
        .await
        .expect("configurar");

    assert_eq!(
        ambiente.chamadas("definir_so_admins_enviam"),
        vec![format!("({g:?}, true)")]
    );
    assert_eq!(
        ambiente.chamadas("definir_aprovacao_entrada"),
        vec![format!("({g:?}, false)")]
    );
    assert!(ambiente.chamadas("definir_so_admins_editam").is_empty());
    assert!(
        resumo(&ambiente, GRUPO).so_admins,
        "histórico com só admins"
    );

    ambiente
        .acoes
        .configurar_grupo(
            GRUPO,
            ConfigGrupo {
                so_admins_editam: sim(true),
                so_admins_enviam: sim(false),
                ..ConfigGrupo::default()
            },
        )
        .await
        .expect("configurar de novo");
    assert_eq!(
        ambiente.chamadas("definir_so_admins_enviam")[1],
        format!("({g:?}, false)")
    );
    assert_eq!(
        ambiente.chamadas("definir_so_admins_editam"),
        vec![format!("({g:?}, true)")]
    );
    assert!(
        !resumo(&ambiente, GRUPO).so_admins,
        "histórico com todos enviando"
    );

    let nada = ambiente
        .acoes
        .configurar_grupo(GRUPO, ConfigGrupo::default())
        .await;
    assert!(
        matches!(nada, Err(ErroAcao::Invalido(_))),
        "sem campos: {nada:?}"
    );
    let direta = ambiente
        .acoes
        .configurar_grupo(
            MARCOS,
            ConfigGrupo {
                aprovacao: sim(true),
                ..ConfigGrupo::default()
            },
        )
        .await;
    assert!(
        matches!(direta, Err(ErroAcao::Invalido(_))),
        "conversa direta não é grupo"
    );

    ambiente.motor.programar(
        "definir_so_admins_editam",
        Err::<(), _>(ErroMotor::Motor("trava".to_owned())),
    );
    let falha = ambiente
        .acoes
        .configurar_grupo(
            GRUPO,
            ConfigGrupo {
                so_admins_enviam: sim(true),
                so_admins_editam: sim(true),
                ..ConfigGrupo::default()
            },
        )
        .await;
    assert!(falha.is_err(), "falha do WhatsApp deveria aparecer");
    assert!(
        resumo(&ambiente, GRUPO).so_admins,
        "o que já foi aplicado fica no histórico"
    );
}
