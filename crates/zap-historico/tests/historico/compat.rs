//! Compatibilidade com o que os bancos de versões anteriores têm gravado: JSON com `null` nas
//! listas vazias e com HTML escapado (`<`, `&`), e o lote de mensagens numa transação só,
//! inclusive o recebido ao vivo com as regras de mensagem nova.

use zap_api::{Automacao, EscolhaAprovacao};
use zap_historico::{ErroHistorico, Mensagem};

use crate::apoio::{BOT_INTERACAO, DONO, abrir_teste, executar_sql, linha, mensagem, politica};

#[test]
fn automacao_gravada_pelo_go_com_lista_nula() {
    let b = abrir_teste();
    executar_sql(
        &b.caminho,
        r#"INSERT INTO meta(chave,valor) VALUES('automacao',
		'{"silenciarArquivar":false,"permitidas":null,"hermes":true,"autorizados":["5511999999999@s.whatsapp.net"]}')"#,
    );
    // O `hermes` e os `autorizados` gravados antes ficaram no `conta.toml` e são ignorados aqui.
    let automacao = b.db.automacao().expect("automação antiga");
    assert_eq!(automacao, Automacao::default());
}

#[test]
fn interacao_gravada_pelo_go_com_html_escapado_e_tomada() {
    let b = abrir_teste();
    let m = mensagem(BOT_INTERACAO, "I1", BOT_INTERACAO, 100, "interativo", "");
    b.db.salvar_mensagem(&m).expect("salvar");
    // O JSON das versões anteriores tem `<`, `>` e `&` escapados.
    executar_sql(
        &b.caminho,
        &format!(
            r#"INSERT INTO meta(chave,valor) VALUES('ui_interacao:{BOT_INTERACAO}:I1',
			'{{"tipo":"lista","opcoes":[{{"id":"a","titulo":"\u003cA \u0026 B\u003e"}}],"fechada":false,"em":1700000000}}')"#
        ),
    );
    let agora = jiff::Timestamp::constant(1_700_000_000, 0);
    let lida = b.db.ler_interacao(BOT_INTERACAO, "I1", agora).expect("ler");
    assert_eq!(lida.opcoes[0].titulo, "<A & B>");
    let tomada =
        b.db.tomar_interacao(BOT_INTERACAO, "I1", "a", agora)
            .expect("tomar o registro antigo");
    assert!(tomada.fechada);
    assert!(
        matches!(
            b.db.tomar_interacao(BOT_INTERACAO, "I1", "a", agora),
            Err(ErroHistorico::Conflito)
        ),
        "tomada uma vez só"
    );
}

#[test]
fn menu_de_aprovacao_gravado_pelo_go_com_ids_nulos() {
    let b = abrir_teste();
    executar_sql(
        &b.caminho,
        &format!(
            r#"INSERT INTO meta(chave,valor) VALUES
			('agente_menu:MENU','{{"para":"{DONO}","ids":null,"usado":false,"em":1700000000}}');
			INSERT INTO agente_respostas(chave,resumo,estado,id,destino,descricao)
			VALUES('k','r','enviada','MENU','{DONO}','aprovacao:  [Aprovação]')"#
        ),
    );
    let escolha = EscolhaAprovacao {
        id: "sim".to_owned(),
        resposta_a: "MENU".to_owned(),
    };
    let agora = jiff::Timestamp::constant(1_700_000_010, 0);
    let consumiu =
        b.db.consumir_escolha_aprovacao(&politica(&[], &[]), DONO, DONO, "C1", &escolha, agora)
            .expect("menu antigo lido");
    assert!(!consumiu, "menu sem opções não aceita escolha");
    assert!(
        matches!(
            b.db.confirmar_menu_aprovacao(&politica(&[], &[]), "k", "sim"),
            Err(ErroHistorico::NaoEncontrado)
        ),
        "opção fora do menu antigo"
    );
}

#[test]
fn lote_com_id_repetido_insere_uma_vez_e_nao_reenfileira() {
    let b = abrir_teste();
    let jid = "5511999999999@s.whatsapp.net";
    let p = politica(&[jid], &[]);
    let lote = [
        mensagem(jid, "A", jid, 100, "texto", "olá"),
        mensagem(jid, "A", jid, 100, "texto", "olá"),
    ];
    assert_eq!(
        b.db.salvar_lote(&lote, Some(&p)).expect("lote"),
        [true, false]
    );
    assert_eq!(
        b.db.salvar_lote(&lote, Some(&p)).expect("lote de novo"),
        [false, false]
    );
    assert_eq!(
        linha(&b.db, "SELECT count(*) FROM agente_entradas"),
        ["1"],
        "não reenfileira"
    );
}

#[test]
fn falha_no_meio_do_lote_desfaz_o_lote_inteiro() {
    let b = abrir_teste();
    executar_sql(
        &b.caminho,
        "CREATE TRIGGER falha BEFORE INSERT ON mensagens WHEN NEW.id = 'X'
		BEGIN SELECT RAISE(ABORT, 'falha injetada'); END",
    );
    let lote: Vec<Mensagem> = ["A", "X", "B"]
        .into_iter()
        .map(|id| mensagem("g@g.us", id, "x@s.whatsapp.net", 100, "texto", "oi"))
        .collect();
    assert!(
        b.db.salvar_lote(&lote, None).is_err(),
        "a falha injetada chega ao chamador"
    );
    assert_eq!(
        linha(
            &b.db,
            "SELECT (SELECT count(*) FROM mensagens), (SELECT count(*) FROM conversas)"
        ),
        ["0", "0"],
        "nada do lote fica gravado"
    );
}

/// Mensagem do grupo `g1@g.us`, minha ou de outra pessoa.
fn do_grupo(id: &str, de_mim: bool, em: i64) -> Mensagem {
    Mensagem {
        de_mim,
        ..mensagem(
            "g1@g.us",
            id,
            "5562999990000@s.whatsapp.net",
            em,
            "texto",
            "oi",
        )
    }
}

#[test]
fn lote_ao_vivo_desarquiva_e_avanca_a_leitura() {
    let b = abrir_teste();
    b.db.definir_meta("desarquivar_ao_receber", "1")
        .expect("meta");
    b.db.definir_arquivada("g1@g.us", true).expect("arquivar");

    let inseridas =
        b.db.salvar_lote_ao_vivo(&[do_grupo("A", false, 100), do_grupo("B", true, 200)], None);

    assert_eq!(inseridas.expect("lote ao vivo"), [true, true]);
    assert_eq!(
        linha(
            &b.db,
            "SELECT arquivada, lida_ate FROM conversas WHERE jid = 'g1@g.us'"
        ),
        ["0", "200"],
        "a de outra pessoa desarquiva e a minha marca como lida até ela"
    );
}

#[test]
fn lote_ao_vivo_repetido_nao_reaplica_as_regras() {
    let b = abrir_teste();
    b.db.definir_meta("desarquivar_ao_receber", "1")
        .expect("meta");
    let lote = [do_grupo("A", false, 100)];
    b.db.salvar_lote_ao_vivo(&lote, None)
        .expect("primeira entrega");
    b.db.definir_arquivada("g1@g.us", true)
        .expect("arquivar de novo");

    let inseridas = b.db.salvar_lote_ao_vivo(&lote, None).expect("reentrega");

    assert_eq!(inseridas, [false]);
    assert_eq!(
        linha(
            &b.db,
            "SELECT arquivada FROM conversas WHERE jid = 'g1@g.us'"
        ),
        ["1"],
        "a reentrega não desarquiva de novo"
    );
}

#[test]
fn lote_ao_vivo_restringe_pela_automacao_sem_desarquivar() {
    let b = abrir_teste();
    b.db.definir_meta("desarquivar_ao_receber", "1")
        .expect("meta");
    b.db.salvar_automacao(&Automacao {
        silenciar_arquivar: true,
        ..Automacao::default()
    })
    .expect("automação");

    b.db.salvar_lote_ao_vivo(&[do_grupo("A", false, 100)], None)
        .expect("lote ao vivo");

    assert_eq!(
        linha(
            &b.db,
            "SELECT arquivada, silenciada_ate FROM conversas WHERE jid = 'g1@g.us'"
        ),
        ["1", "-1"],
        "a conversa fora das permitidas fica arquivada e silenciada"
    );
}

#[test]
fn falha_nas_regras_desfaz_o_lote_ao_vivo() {
    let b = abrir_teste();
    b.db.definir_meta("desarquivar_ao_receber", "1")
        .expect("meta");
    b.db.definir_arquivada("g1@g.us", true).expect("arquivar");
    executar_sql(
        &b.caminho,
        "CREATE TRIGGER falha BEFORE UPDATE OF arquivada ON conversas
		BEGIN SELECT RAISE(ABORT, 'falha injetada'); END",
    );

    let resultado = b.db.salvar_lote_ao_vivo(&[do_grupo("A", false, 100)], None);

    assert!(resultado.is_err(), "a falha da regra chega ao chamador");
    assert_eq!(
        linha(&b.db, "SELECT count(*) FROM mensagens"),
        ["0"],
        "a mensagem não fica gravada sem a regra"
    );
}
