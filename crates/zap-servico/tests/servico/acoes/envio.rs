//! Envio de texto, citação, menções e espera da conexão.

use std::sync::{Arc, OnceLock};

use zap_api::Contato;
use zap_historico::Mensagem;
use zap_servico::ErroAcao;

use super::{AmbienteAcoes, recebida};
use crate::apoio::{GRUPO, MARCOS};

fn citavel() -> Mensagem {
    Mensagem {
        texto: "vamos?".to_owned(),
        ..recebida(GRUPO, "Q1", MARCOS, 10)
    }
}

#[tokio::test]
async fn enviar_texto_com_citacao() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(citavel());

    let m = ambiente
        .acoes
        .enviar_texto(GRUPO, "bora", "Q1", &[])
        .await
        .expect("enviar citando");

    let enviada = &ambiente.enviadas()[0];
    let ext = enviada
        .extended_text_message
        .as_option()
        .expect("texto estendido");
    let ci = ext.context_info.as_option().expect("contexto");
    assert_eq!(ext.text.as_deref(), Some("bora"));
    assert_eq!(ci.stanza_id.as_deref(), Some("Q1"));
    assert_eq!(ci.participant.as_deref(), Some(MARCOS));
    assert_eq!(
        ci.quoted_message
            .as_option()
            .and_then(|q| q.conversation.as_deref()),
        Some("vamos?")
    );
    assert_eq!(m.id, "NOVA1");
    assert_eq!(m.estado, "enviada");
    assert!(m.de_mim);
    assert_eq!(m.cita.as_ref().map(|c| c.texto.as_str()), Some("vamos?"));

    let vazio = ambiente.acoes.enviar_texto(GRUPO, "  ", "", &[]).await;
    assert!(matches!(vazio, Err(ErroAcao::Invalido(_))), "{vazio:?}");

    ambiente
        .acoes
        .enviar_texto(GRUPO, "simples", "", &[])
        .await
        .expect("texto simples");
    assert_eq!(
        ambiente.enviadas()[1].conversation.as_deref(),
        Some("simples"),
        "sem citação vai como texto simples"
    );
}

#[tokio::test]
async fn enviar_texto_com_mencao() {
    let ambiente = AmbienteAcoes::novo();
    let ana = "123456@lid";

    let m = ambiente
        .acoes
        .enviar_texto(GRUPO, "oi @123456, bora?", "", &[ana.to_owned()])
        .await
        .expect("enviar com menção");

    let ext = ambiente.enviadas()[0]
        .extended_text_message
        .as_option()
        .cloned()
        .expect("texto estendido");
    assert_eq!(ext.text.as_deref(), Some("oi @123456, bora?"));
    assert_eq!(
        ext.context_info
            .as_option()
            .map(|c| c.mentioned_jid.clone()),
        Some(vec![ana.to_owned()])
    );
    ambiente
        .historico
        .salvar_contato(
            &Contato {
                jid: ana.to_owned(),
                numero: "556211110000".to_owned(),
                nome: "Ana".to_owned(),
                ..Default::default()
            },
            true,
        )
        .expect("contato");
    let ui = ambiente
        .historico
        .mensagem_por_id(&m.conversa, &m.id)
        .expect("gravada");
    assert_eq!(
        ui.mencoes.get("123456").map(String::as_str),
        Some("Ana"),
        "menções na página"
    );
}

#[tokio::test]
async fn enviar_texto_com_mencao_e_citacao() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(citavel());

    ambiente
        .acoes
        .enviar_texto(GRUPO, "@556299990000 sim", "Q1", &[MARCOS.to_owned()])
        .await
        .expect("enviar");

    let ci = ambiente.enviadas()[0]
        .extended_text_message
        .as_option()
        .and_then(|e| e.context_info.as_option().cloned())
        .expect("contexto");
    assert_eq!(ci.stanza_id.as_deref(), Some("Q1"));
    assert_eq!(ci.mentioned_jid.len(), 1, "citação e menção juntas");
}

#[tokio::test]
async fn enviar_texto_recusa_mencao_invalida() {
    let ambiente = AmbienteAcoes::novo();

    let resultado = ambiente
        .acoes
        .enviar_texto(GRUPO, "oi", "", &["lixo".to_owned()])
        .await;

    assert!(
        matches!(resultado, Err(ErroAcao::Invalido(_))),
        "{resultado:?}"
    );
    assert!(ambiente.enviadas().is_empty(), "recusa sem enviar");
}

#[tokio::test]
async fn enviar_texto_mencionando_todos() {
    let ambiente = AmbienteAcoes::novo();

    let m = ambiente
        .acoes
        .enviar_texto(GRUPO, "@todos bora jogar", "", &["todos".to_owned()])
        .await
        .expect("enviar");

    let ci = ambiente.enviadas()[0]
        .extended_text_message
        .as_option()
        .and_then(|e| e.context_info.as_option().cloned())
        .expect("contexto");
    assert_eq!(ci.non_jid_mentions, Some(1));
    assert!(ci.mentioned_jid.is_empty());
    let ui = ambiente
        .historico
        .mensagem_por_id(&m.conversa, &m.id)
        .expect("gravada");
    assert!(
        ui.menciona_todos,
        "a página deveria saber que a mensagem menciona todos"
    );
    let direta = ambiente
        .acoes
        .enviar_texto(MARCOS, "@todos", "", &["todos".to_owned()])
        .await;
    assert!(
        matches!(direta, Err(ErroAcao::Invalido(_))),
        "@todos só existe em grupo: {direta:?}"
    );
}

#[tokio::test]
async fn enviar_nao_mexe_na_leitura() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(recebida(GRUPO, "a", MARCOS, 10));

    ambiente
        .acoes
        .enviar_texto(GRUPO, "oi", "", &[])
        .await
        .expect("enviar");

    assert_eq!(
        ambiente.linha(&format!(
            "SELECT lida_ate FROM conversas WHERE jid = '{GRUPO}'"
        )),
        ["0"],
        "enviar não marca as recebidas como lidas"
    );
}

#[tokio::test]
async fn envio_grava_mesmo_com_pedido_cancelado() {
    let mut ambiente = AmbienteAcoes::novo();
    let alca: Arc<OnceLock<tokio::task::AbortHandle>> = Arc::default();
    let cancelar = Arc::clone(&alca);
    // A janela fechou logo depois do Enter: quem pediu desiste com a mensagem já enviada.
    ambiente.motor.ao_chamar("enviar", move || {
        cancelar.get().expect("alça da tarefa").abort();
    });
    let acoes = ambiente.acoes.clone();
    let tarefa = tokio::spawn(async move { acoes.enviar_texto(GRUPO, "oi", "", &[]).await });
    alca.set(tarefa.abort_handle()).expect("alça única");

    let resultado = tarefa.await;

    assert!(
        resultado.as_ref().is_err_and(|e| e.is_cancelled()),
        "o pedido foi cancelado: {resultado:?}"
    );
    ambiente.proximo("mensagem").await;
    assert_eq!(
        ambiente.linha("SELECT count(*) FROM mensagens WHERE id = 'NOVA1'"),
        ["1"],
        "mensagem enviada precisa ficar no histórico"
    );
}

#[tokio::test]
async fn enviar_espera_conexao_antes_de_recusar() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar("conectado", false);
    ambiente.motor.programar("esperar_conexao", false);

    let resultado = ambiente.acoes.enviar_texto("g1@g.us", "oi", "", &[]).await;

    assert!(
        matches!(resultado, Err(ErroAcao::SemConexao(_))),
        "sem conexão deveria falhar: {resultado:?}"
    );
    let esperas = ambiente.chamadas("esperar_conexao");
    assert_eq!(esperas, ["60s"], "espera a reconexão antes de recusar");
    assert!(ambiente.enviadas().is_empty());
}
