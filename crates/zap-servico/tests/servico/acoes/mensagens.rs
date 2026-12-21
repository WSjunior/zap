//! Reação, edição, revogação, encaminhamento, enquete, voto e cartão de contato.

use std::sync::Arc;

use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;

use zap_api::Contato;
use zap_historico::Mensagem;
use zap_motor_contrato::{ErroMotor, ResultadoEnvio};
use zap_servico::ErroAcao;

use super::{AmbienteAcoes, recebida};
use crate::apoio::{GRUPO, MARCOS, TELEFONE_PROPRIO, jid};

fn com_texto(mut m: Mensagem, texto: &str) -> Mensagem {
    m.texto = texto.to_owned();
    m
}

fn minha(id: &str, em: i64, texto: &str) -> Mensagem {
    Mensagem {
        de_mim: true,
        ..com_texto(recebida(GRUPO, id, TELEFONE_PROPRIO, em), texto)
    }
}

#[tokio::test]
async fn reagir_editar_apagar() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(com_texto(recebida(GRUPO, "O1", MARCOS, 1), "oi"));
    ambiente.salvar(minha("M1", 2, "errado"));

    ambiente
        .acoes
        .reagir(GRUPO, "O1", "r")
        .await
        .expect("reagir");

    let reacao = ambiente.enviadas()[0]
        .reaction_message
        .as_option()
        .cloned()
        .expect("reação");
    let chave = reacao.key.as_option().cloned().expect("chave");
    assert_eq!(reacao.text.as_deref(), Some("r"));
    assert_eq!(chave.id.as_deref(), Some("O1"));
    assert_eq!(chave.from_me, Some(false));
    assert_eq!(chave.participant.as_deref(), Some(MARCOS));
    assert_eq!(
        ambiente.linha("SELECT emoji, remetente FROM reacoes"),
        ["r", TELEFONE_PROPRIO]
    );
    ambiente
        .acoes
        .editar(GRUPO, "M1", "certo")
        .await
        .expect("editar");
    let edicoes = ambiente.chamadas("editar");
    assert!(
        edicoes[0].contains(r#"id: "M1""#) && edicoes[0].contains(r#"conversation: Some("certo")"#),
        "edição: {edicoes:?}"
    );
    assert_eq!(
        ambiente.linha("SELECT texto, editada FROM mensagens WHERE id = 'M1'"),
        ["certo", "1"]
    );
    let alheia = ambiente.acoes.editar(GRUPO, "O1", "x").await;
    assert!(
        matches!(&alheia, Err(ErroAcao::Proibido(m)) if m == "só é possível editar ou apagar para todos as suas mensagens"),
        "não pode editar mensagem de outra pessoa: {alheia:?}"
    );
    ambiente.acoes.apagar(GRUPO, "M1").await.expect("apagar");
    let revogadas = ambiente.chamadas("revogar");
    assert!(
        revogadas[0].contains(r#"id: "M1""#) && revogadas[0].contains("de_mim: true"),
        "apagar: {revogadas:?}"
    );
    assert_eq!(
        ambiente.linha("SELECT apagada FROM mensagens WHERE id = 'M1'"),
        ["1"]
    );
    let alheia = ambiente.acoes.apagar(GRUPO, "O1").await;
    assert!(matches!(alheia, Err(ErroAcao::Proibido(_))), "{alheia:?}");
}

#[tokio::test]
async fn editar_mantem_as_mencoes() {
    let ambiente = AmbienteAcoes::novo();
    let mut contexto = wa::ContextInfo::default();
    contexto.mentioned_jid = vec![MARCOS.to_owned(), "123@lid".to_owned()];
    let mut estendido = wa::message::ExtendedTextMessage::default();
    estendido.text = Some("oi @556299990000 e @123".to_owned());
    estendido.context_info = MessageField::some(contexto);
    let mut original = wa::Message::default();
    original.extended_text_message = MessageField::some(estendido);
    ambiente.salvar(Mensagem {
        bruto: original.encode_to_vec(),
        ..minha("M1", 1, "oi @556299990000 e @123")
    });

    ambiente
        .acoes
        .editar(GRUPO, "M1", "tchau @556299990000")
        .await
        .expect("editar");

    let edicao = &ambiente.chamadas("editar")[0];
    assert!(
        edicao.contains(r#"text: Some("tchau @556299990000")"#),
        "edição: {edicao}"
    );
    assert!(
        edicao.contains(r#"mentioned_jid: ["556299990000@s.whatsapp.net"]"#),
        "menções mantidas (só quem continua no texto): {edicao}"
    );
}

#[tokio::test]
async fn encaminhar() {
    let ambiente = AmbienteAcoes::novo();
    let mut citacao = wa::ContextInfo::default();
    citacao.stanza_id = Some("Q".to_owned());
    let mut imagem = wa::message::ImageMessage::default();
    imagem.caption = Some("praia".to_owned());
    imagem.direct_path = Some("/v".to_owned());
    imagem.context_info = MessageField::some(citacao);
    let mut bruto = wa::Message::default();
    bruto.image_message = MessageField::some(imagem);
    let mut associacao = wa::MessageAssociation::default();
    associacao.association_type = Some(wa::message_association::AssociationType::MEDIA_ALBUM);
    let mut contexto = wa::MessageContextInfo::default();
    contexto.message_association = MessageField::some(associacao);
    bruto.message_context_info = MessageField::some(contexto);
    ambiente.salvar(Mensagem {
        tipo: "imagem".to_owned(),
        bruto: bruto.encode_to_vec(),
        ..com_texto(recebida(GRUPO, "I1", MARCOS, 1), "praia")
    });
    ambiente.salvar(com_texto(recebida(GRUPO, "T1", MARCOS, 2), "oi"));
    let destino = "5511@s.whatsapp.net";

    ambiente
        .acoes
        .encaminhar(GRUPO, "I1", &[destino.to_owned()])
        .await
        .expect("encaminhar imagem");

    let img = ambiente.enviadas()[0]
        .image_message
        .as_option()
        .cloned()
        .expect("imagem");
    let ci = img.context_info.as_option().cloned().expect("contexto");
    assert_eq!(img.direct_path.as_deref(), Some("/v"));
    assert_eq!(ci.is_forwarded, Some(true));
    assert_eq!(
        ci.stanza_id, None,
        "mídia encaminhada sem a citação original"
    );
    assert!(
        !ambiente.enviadas()[0]
            .message_context_info
            .as_option()
            .is_some_and(|c| c.message_association.is_set()),
        "a foto encaminhada saiu presa ao álbum da outra conversa"
    );
    ambiente
        .acoes
        .encaminhar(GRUPO, "T1", &[destino.to_owned()])
        .await
        .expect("encaminhar texto");
    let ext = ambiente.enviadas()[1]
        .extended_text_message
        .as_option()
        .cloned()
        .expect("texto");
    assert_eq!(ext.text.as_deref(), Some("oi"));
    assert_eq!(
        ext.context_info.as_option().and_then(|c| c.is_forwarded),
        Some(true)
    );
    assert_eq!(
        ambiente.linha(&format!(
            "SELECT count(*) FROM mensagens WHERE conversa = '{destino}'"
        )),
        ["2"],
        "encaminhadas gravadas no destino"
    );
}

#[tokio::test]
async fn encaminhar_mensagem_editada_manda_texto_novo() {
    let ambiente = AmbienteAcoes::novo();
    let mut estendido = wa::message::ExtendedTextMessage::default();
    estendido.text = Some("antigo https://x.com".to_owned());
    estendido.matched_text = Some("https://x.com".to_owned());
    let mut bruto = wa::Message::default();
    bruto.extended_text_message = MessageField::some(estendido);
    ambiente.salvar(Mensagem {
        bruto: bruto.encode_to_vec(),
        ..com_texto(recebida(GRUPO, "T1", MARCOS, 1), "antigo https://x.com")
    });
    ambiente
        .historico
        .editar_mensagem(GRUPO, "T1", "novo")
        .expect("editar");

    ambiente
        .acoes
        .encaminhar(GRUPO, "T1", &["5511@s.whatsapp.net".to_owned()])
        .await
        .expect("encaminhar");

    let texto = ambiente.enviadas()[0]
        .extended_text_message
        .as_option()
        .and_then(|e| e.text.clone());
    assert_eq!(texto.as_deref(), Some("novo"), "encaminhou o texto antigo");
}

/// A enquete que o motor monta, com o segredo da criação.
fn enquete_montada(pergunta: &str, opcoes: &[&str], escolhas: u32) -> wa::Message {
    let mut enquete = wa::message::PollCreationMessage::default();
    enquete.name = Some(pergunta.to_owned());
    enquete.options = opcoes
        .iter()
        .map(|o| {
            let mut opcao = wa::message::poll_creation_message::Option::default();
            opcao.option_name = Some((*o).to_owned());
            opcao
        })
        .collect();
    enquete.selectable_options_count = Some(escolhas);
    let mut contexto = wa::MessageContextInfo::default();
    contexto.message_secret = Some(vec![7; 32]);
    let mut mensagem = wa::Message::default();
    mensagem.poll_creation_message = MessageField::some(enquete);
    mensagem.message_context_info = MessageField::some(contexto);
    mensagem
}

#[tokio::test]
async fn enviar_enquete_e_votar() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar::<Result<wa::Message, ErroMotor>>(
        "montar_enquete",
        Ok(enquete_montada(
            "Pizza sexta?",
            &["Sim", "Não", "Talvez"],
            1,
        )),
    );
    let opcoes: Vec<String> = ["Sim", "Não", "Talvez"].map(String::from).to_vec();

    let ui = ambiente
        .acoes
        .enviar_enquete(GRUPO, "Pizza sexta?", &opcoes, false)
        .await
        .expect("enquete");

    assert!(
        ambiente.chamadas("montar_enquete")[0]
            .contains(r#"("Pizza sexta?", ["Sim", "Não", "Talvez"], 1)"#),
        "uma escolha só"
    );
    assert!(ambiente.enviadas()[0].poll_creation_message.is_set());
    assert_eq!(ui.tipo, "enquete");
    assert_eq!(
        ui.midia
            .as_ref()
            .and_then(|m| m.enquete.as_ref())
            .map(|e| e.opcoes.len()),
        Some(3)
    );
    ambiente
        .acoes
        .votar(GRUPO, &ui.id, &["Sim".to_owned()])
        .await
        .expect("votar");
    let voto = &ambiente.chamadas("votar_enquete")[0];
    assert!(
        voto.contains(&format!(r#"id: "{}""#, ui.id))
            && voto.contains("de_mim: true")
            && voto.contains(r#"user: "120363000000000001""#),
        "voto referencia a enquete: {voto}"
    );
    assert_eq!(
        ambiente.linha("SELECT votante, opcoes FROM votos"),
        [TELEFONE_PROPRIO, r#"["Sim"]"#]
    );
    for ruim in [vec!["só uma"], vec!["a", "a"], vec!["a", ""]] {
        let ruim: Vec<String> = ruim.into_iter().map(String::from).collect();
        let r = ambiente
            .acoes
            .enviar_enquete(GRUPO, "x", &ruim, false)
            .await;
        assert!(matches!(r, Err(ErroAcao::Invalido(_))), "{ruim:?}: {r:?}");
    }
    let duas = ambiente
        .acoes
        .votar(GRUPO, &ui.id, &["Sim".to_owned(), "Não".to_owned()])
        .await;
    assert!(
        matches!(&duas, Err(ErroAcao::Invalido(m)) if m == "esta enquete aceita uma resposta só"),
        "{duas:?}"
    );
}

#[tokio::test]
async fn voto_na_minha_enquete_usa_a_identidade_do_envio() {
    let ambiente = AmbienteAcoes::novo();
    let meu_lid = "999@lid";
    let enquete = enquete_montada("Pizza?", &["Sim", "Não"], 1);
    ambiente
        .motor
        .programar::<Result<wa::Message, ErroMotor>>("montar_enquete", Ok(enquete.clone()));
    ambiente
        .motor
        .programar::<Result<ResultadoEnvio, ErroMotor>>(
            "enviar",
            Ok(ResultadoEnvio {
                id: "E1".to_owned(),
                para: jid(GRUPO),
                remetente: jid(meu_lid),
                mensagem: Arc::new(enquete),
            }),
        );

    let ui = ambiente
        .acoes
        .enviar_enquete(
            GRUPO,
            "Pizza?",
            &["Sim".to_owned(), "Não".to_owned()],
            false,
        )
        .await
        .expect("enquete");
    ambiente
        .acoes
        .votar(GRUPO, &ui.id, &["Sim".to_owned()])
        .await
        .expect("votar");

    let voto = &ambiente.chamadas("votar_enquete")[0];
    assert!(
        voto.contains(r#"criador: Jid { user: "999""#) && voto.contains("de_mim: true"),
        "o voto precisa ser cifrado com a identidade com que a enquete saiu (@lid): {voto}"
    );
    assert!(
        voto.contains("segredo: [7, 7"),
        "com o segredo da criação: {voto}"
    );
}

#[tokio::test]
async fn enviar_contatos() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .historico
        .salvar_contato(
            &Contato {
                jid: "5562999990000@s.whatsapp.net".to_owned(),
                numero: "5562999990000".to_owned(),
                nome: "Ana Souza".to_owned(),
                ..Default::default()
            },
            true,
        )
        .expect("contato");

    let enviadas = ambiente
        .acoes
        .enviar_contatos(
            GRUPO,
            &[
                "5562999990000@s.whatsapp.net".to_owned(),
                "5511988887777@s.whatsapp.net".to_owned(),
            ],
        )
        .await
        .expect("envio");

    assert_eq!(enviadas.len(), 2);
    let cartao = ambiente.enviadas()[0]
        .contact_message
        .as_option()
        .cloned()
        .expect("cartão");
    let vcard = cartao.vcard.unwrap_or_default();
    assert_eq!(cartao.display_name.as_deref(), Some("Ana Souza"));
    assert!(vcard.contains("FN:Ana Souza"), "{vcard}");
    assert!(
        vcard.contains("waid=5562999990000:+55 62 99999-0000"),
        "{vcard}"
    );
    assert_eq!(enviadas[0].tipo, "contato");
    assert_eq!(
        enviadas[0]
            .midia
            .as_ref()
            .and_then(|m| m.contatos.first())
            .map(|c| c.numero.as_str()),
        Some("5562999990000")
    );
    let sem_nome = ambiente.enviadas()[1]
        .contact_message
        .as_option()
        .and_then(|c| c.display_name.clone());
    assert_eq!(
        sem_nome.as_deref(),
        Some("+55 11 98888-7777"),
        "sem nome na agenda, vai o número formatado"
    );
}

#[tokio::test]
async fn enviar_contatos_recusa_o_invalido() {
    let ambiente = AmbienteAcoes::novo();

    for contatos in [vec![], vec![GRUPO], vec!["123@lid"], vec!["lixo"]] {
        let contatos: Vec<String> = contatos.into_iter().map(String::from).collect();
        let r = ambiente.acoes.enviar_contatos(GRUPO, &contatos).await;
        assert!(
            matches!(r, Err(ErroAcao::Invalido(_))),
            "{contatos:?}: {r:?}"
        );
    }

    assert!(ambiente.enviadas().is_empty(), "não deveria enviar nada");
}

/// O primeiro envio aceito; o segundo, `segundo`.
fn programar_dois_envios(ambiente: &AmbienteAcoes, segundo: Result<ResultadoEnvio, ErroMotor>) {
    for resposta in [
        Ok(ResultadoEnvio {
            id: "E1".to_owned(),
            para: jid(MARCOS),
            remetente: jid(TELEFONE_PROPRIO),
            mensagem: Arc::new(wa::Message::default()),
        }),
        segundo,
    ] {
        ambiente
            .motor
            .programar::<Result<ResultadoEnvio, ErroMotor>>("enviar", resposta);
    }
}

#[tokio::test]
async fn encaminhar_confere_todos_os_destinos_antes_de_enviar() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(com_texto(recebida(GRUPO, "T1", MARCOS, 1), "oi"));

    let r = ambiente
        .acoes
        .encaminhar(GRUPO, "T1", &[MARCOS.to_owned(), String::new()])
        .await;

    assert!(matches!(r, Err(ErroAcao::Invalido(_))), "{r:?}");
    assert!(
        ambiente.enviadas().is_empty(),
        "destino inválido descoberto depois de enviar ao primeiro"
    );
}

#[tokio::test]
async fn encaminhar_que_falha_depois_do_primeiro_envio_fica_incerto() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(com_texto(recebida(GRUPO, "T1", MARCOS, 1), "oi"));
    programar_dois_envios(&ambiente, Err(ErroMotor::NumeroSemWhatsApp));

    let r = ambiente
        .acoes
        .encaminhar(
            GRUPO,
            "T1",
            &[MARCOS.to_owned(), "5511988887777@s.whatsapp.net".to_owned()],
        )
        .await;

    assert!(
        matches!(&r, Err(ErroAcao::EnvioIncerto(m))
            if m.starts_with("enviada a 1 de 2; confira antes de repetir")),
        "{r:?}"
    );
    assert!(r.is_err_and(|e| e.pode_ter_saido()));
}

#[tokio::test]
async fn contatos_que_falham_depois_do_primeiro_envio_ficam_incertos() {
    let ambiente = AmbienteAcoes::novo();
    programar_dois_envios(&ambiente, Err(ErroMotor::NumeroSemWhatsApp));

    let r = ambiente
        .acoes
        .enviar_contatos(
            GRUPO,
            &[
                "5562999990000@s.whatsapp.net".to_owned(),
                "5511988887777@s.whatsapp.net".to_owned(),
            ],
        )
        .await;

    assert!(
        matches!(&r, Err(ErroAcao::EnvioIncerto(m))
            if m.starts_with("enviada a 1 de 2; confira antes de repetir")),
        "{r:?}"
    );
}
