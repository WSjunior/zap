//! Ações da página sobre conversas, mensagens e grupos, com a enquete, os contatos e a
//! configuração do grupo. Cada ação confere o status, o corpo da resposta e o pedido que chegou
//! ao motor.

use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;

use zap_api::Contato;
use zap_historico::Mensagem;
use zap_motor_contrato::{
    EntradaGrupo, ErroMotor, InfoGrupo, ParticipanteGrupo, ResultadoEnvio, ResultadoParticipante,
};

use super::{AmbienteRotas, Resposta};
use crate::acoes::recebida;
use crate::apoio::{GRUPO, MARCOS, TELEFONE_PROPRIO, jid};

const ANA: &str = "556211110000@s.whatsapp.net";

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

impl AmbienteRotas {
    /// Faz o `POST` e devolve a resposta e as chamadas ao `metodo` do motor feitas por ele.
    async fn post_e_motor(
        &self,
        caminho: &str,
        corpo: &str,
        metodo: &str,
    ) -> (Resposta, Vec<String>) {
        let antes = self.base.chamadas(metodo).len();
        let resposta = self.post(caminho, corpo).await;
        let chamadas = self.base.chamadas(metodo).split_off(antes);
        (resposta, chamadas)
    }
}

/// O pedido deu 200 com `{"ok":true}` e chegou ao motor com os pedaços dados.
fn ok_com(resposta: &Resposta, chamadas: &[String], pedacos: &[&str]) {
    assert_eq!(
        (resposta.status, resposta.texto().trim()),
        (200, r#"{"ok":true}"#),
        "{chamadas:?}"
    );
    assert!(
        chamadas.len() == 1 && pedacos.iter().all(|p| chamadas[0].contains(p)),
        "chamadas ao motor: {chamadas:?}, queria {pedacos:?}"
    );
}

#[tokio::test]
async fn rota_acoes() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .base
        .salvar(com_texto(recebida(GRUPO, "Q1", MARCOS, 1), "pergunta"));
    let mensagens = format!("/api/conversas/{GRUPO}/mensagens");

    let r = ambiente
        .post(&mensagens, r#"{"texto":"oi","citaId":"Q1"}"#)
        .await;
    assert!(
        r.status == 200 && r.json()["texto"] == "oi" && r.json()["id"] == "NOVA1",
        "enviar: {r:?}"
    );
    let enviada = ambiente.base.enviadas().pop().expect("enviada");
    let texto = enviada
        .extended_text_message
        .as_option()
        .expect("texto citando");
    assert_eq!(texto.text.as_deref(), Some("oi"));
    assert_eq!(
        texto
            .context_info
            .as_option()
            .and_then(|c| c.stanza_id.as_deref()),
        Some("Q1")
    );
    let r = ambiente
        .post(&mensagens, r#"{"texto":"oi @1","mencoes":["1@lid"]}"#)
        .await;
    assert_eq!(r.status, 200, "menção: {r:?}");
    let enviada = ambiente.base.enviadas().pop().expect("enviada");
    let mencoes = enviada
        .extended_text_message
        .as_option()
        .and_then(|t| t.context_info.as_option())
        .map(|c| c.mentioned_jid.clone())
        .unwrap_or_default();
    assert_eq!(mencoes, ["1@lid"]);

    let casos: [(&str, &str, &str, &[&str]); 7] = [
        // A pergunta não lida sai no recibo de leitura.
        ("lida", "{}", "marcar_lidas", &["120363000000000001", "Q1"]),
        (
            "nao-lida",
            "{}",
            "marcar_conversa_lida",
            &["120363000000000001", "false"],
        ),
        (
            "arquivar",
            r#"{"sim":true}"#,
            "arquivar_conversa",
            &["120363000000000001", "true"],
        ),
        (
            "fixar",
            r#"{"sim":false}"#,
            "fixar_conversa",
            &["120363000000000001", "false"],
        ),
        (
            "silenciar",
            r#"{"ate":-1}"#,
            "silenciar_conversa",
            &["120363000000000001", "Sempre"],
        ),
        (
            "digitando",
            r#"{"sim":true}"#,
            "enviar_estado_conversa",
            &["120363000000000001", "Digitando"],
        ),
        (
            "favorita",
            r#"{"sim":true}"#,
            "definir_favoritas",
            &["120363000000000001"],
        ),
    ];
    for (acao, corpo, metodo, pedacos) in casos {
        let (r, chamadas) = ambiente
            .post_e_motor(&format!("/api/conversas/{GRUPO}/{acao}"), corpo, metodo)
            .await;
        ok_com(&r, &chamadas, pedacos);
    }
    let (r, chamadas) = ambiente
        .post_e_motor(
            &format!("/api/conversas/{MARCOS}/abrir"),
            "{}",
            "assinar_presenca",
        )
        .await;
    ok_com(&r, &chamadas, &["556299990000"]);

    let r = ambiente.post(&mensagens, r#"{"texto":"#).await;
    assert_eq!(r.status, 400, "JSON quebrado: {r:?}");
    assert!(
        r.texto().starts_with(r#"{"erro":"pedido inválido: "#),
        "{r:?}"
    );

    for (n, conversa) in [
        "120363000000000011@g.us",
        "120363000000000012@g.us",
        "120363000000000013@g.us",
    ]
    .into_iter()
    .enumerate()
    {
        // Só conta a fixada com mensagem, como na lista.
        ambiente
            .base
            .salvar(recebida(conversa, &format!("F{n}"), MARCOS, 1));
        ambiente
            .base
            .historico
            .definir_fixada(conversa, 10 + i64::try_from(n).expect("n"))
            .expect("fixar");
    }
    let r = ambiente
        .post(&format!("/api/conversas/{GRUPO}/fixar"), r#"{"sim":true}"#)
        .await;
    assert!(
        r.status == 409 && r.texto().contains(r#""erro""#),
        "limite de fixadas: {r:?}"
    );

    ambiente
        .base
        .acoes
        .definir_modo_anonimo(true)
        .await
        .expect("ligar o modo anônimo");
    let r = ambiente
        .post(&format!("/api/conversas/{GRUPO}/lida"), "{}")
        .await;
    assert!(
        r.status == 409 && r.texto().contains("modo anônimo"),
        "modo anônimo: {r:?}"
    );
    let r = ambiente.get("/api/estado").await;
    assert_eq!(
        r.texto().trim(),
        format!(r#"{{"conectado":true,"eu":"{TELEFONE_PROPRIO}","anonimo":true}}"#),
        "estado com o modo anônimo"
    );

    ambiente.motor().programar(
        "enviar",
        Err::<ResultadoEnvio, _>(ErroMotor::Motor("sem conexão".to_owned())),
    );
    let r = ambiente.post(&mensagens, r#"{"texto":"oi"}"#).await;
    assert_eq!(r.status, 502, "falha do WhatsApp: {r:?}");
}

#[tokio::test]
async fn rota_extras_de_mensagem() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .base
        .salvar(com_texto(recebida(GRUPO, "A1", MARCOS, 1), "de outro"));
    ambiente.base.salvar(minha("M1", 2, "errado"));
    let msg = |id: &str, acao: &str| format!("/api/conversas/{GRUPO}/mensagens/{id}/{acao}");

    let (r, chamadas) = ambiente
        .post_e_motor(&msg("A1", "reagir"), r#"{"emoji":"r"}"#, "enviar")
        .await;
    ok_com(&r, &chamadas, &["reaction_message", r#"text: Some("r")"#]);
    let (r, chamadas) = ambiente
        .post_e_motor(&msg("M1", "editar"), r#"{"texto":"novo"}"#, "editar")
        .await;
    ok_com(&r, &chamadas, &[r#"id: "M1""#, r#"Some("novo")"#]);
    let (r, chamadas) = ambiente
        .post_e_motor(
            &msg("A1", "encaminhar"),
            &format!(r#"{{"destinos":["{ANA}","{MARCOS}"]}}"#),
            "enviar",
        )
        .await;
    assert_eq!((r.status, r.texto().trim()), (200, r#"{"ok":true}"#));
    assert_eq!(chamadas.len(), 2, "um envio por destino: {chamadas:?}");
    let (r, chamadas) = ambiente
        .post_e_motor(&msg("M1", "apagar"), "{}", "revogar")
        .await;
    ok_com(&r, &chamadas, &[r#"id: "M1""#]);

    let r = ambiente.post(&msg("A1", "apagar"), "{}").await;
    assert_eq!(r.status, 403, "apagar mensagem de outro: {r:?}");
}

#[tokio::test]
async fn rota_grupo_e_membros() {
    let ambiente = AmbienteRotas::novo();
    ambiente.motor().programar(
        "buscar_grupo",
        Ok::<_, ErroMotor>(InfoGrupo {
            jid: jid(GRUPO),
            nome: "Futebol".to_owned(),
            ..InfoGrupo::default()
        }),
    );
    let r = ambiente.get(&format!("/api/conversas/{GRUPO}/grupo")).await;
    assert!(
        r.status == 200 && r.texto().contains(r#""nome":"Futebol""#),
        "grupo: {r:?}"
    );

    ambiente.motor().programar(
        "alterar_participantes",
        Ok::<_, ErroMotor>(vec![ResultadoParticipante {
            jid: jid(ANA),
            telefone: None,
            erro: Some("403".to_owned()),
        }]),
    );
    let (r, chamadas) = ambiente
        .post_e_motor(
            &format!("/api/conversas/{GRUPO}/membros"),
            &format!(r#"{{"acao":"adicionar","membros":["{ANA}"]}}"#),
            "alterar_participantes",
        )
        .await;
    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(
        r.json()["falhas"][0]["jid"],
        ANA,
        "devolve as falhas: {r:?}"
    );
    assert!(
        r.json()["falhas"][0]["motivo"]
            .as_str()
            .is_some_and(|m| m.contains("privacidade")),
        "{r:?}"
    );
    assert!(
        chamadas.len() == 1 && chamadas[0].contains("Adicionar"),
        "{chamadas:?}"
    );
    let r = ambiente
        .post(
            &format!("/api/conversas/{GRUPO}/membros"),
            r#"{"acao":"sumir","membros":["x"]}"#,
        )
        .await;
    assert_eq!(r.status, 400, "ação desconhecida: {r:?}");
}

#[tokio::test]
async fn rota_post_do_cliente_nativo() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .base
        .salvar(com_texto(recebida(GRUPO, "A1", MARCOS, 1), "guardar"));
    for n in 1..=4 {
        ambiente
            .base
            .salvar(minha(&format!("M{n}"), 1 + n, "minha"));
    }
    let msg = |id: &str, acao: &str| format!("/api/conversas/{GRUPO}/mensagens/{id}/{acao}");
    let conversa = |acao: &str| format!("/api/conversas/{GRUPO}/{acao}");

    let casos: Vec<(String, &str, &str, &[&str])> = vec![
        (
            msg("A1", "favoritar"),
            r#"{"sim":true}"#,
            "marcar_estrela",
            &[r#"id: "A1""#, "true"],
        ),
        (
            msg("A1", "favoritar"),
            r#"{"sim":false}"#,
            "marcar_estrela",
            &[r#"id: "A1""#, "false"],
        ),
        (conversa("anteriores"), "{}", "pedir_mensagens_antigas", &[]),
        (
            msg("M1", "apagar"),
            r#"{"paraMim":true}"#,
            "apagar_mensagem_para_mim",
            &[r#"id: "M1""#],
        ),
        (
            msg("M2", "apagar"),
            r#"{"paraMim":false}"#,
            "revogar",
            &[r#"id: "M2""#],
        ),
        (msg("M3", "apagar"), "{}", "revogar", &[r#"id: "M3""#]),
        (msg("M4", "apagar"), "", "revogar", &[r#"id: "M4""#]),
        (
            conversa("temporarias"),
            r#"{"segundos":604800}"#,
            "definir_temporizador",
            &[", 604800)"],
        ),
        (
            conversa("temporarias"),
            r#"{"segundos":0}"#,
            "definir_temporizador",
            &[", 0)"],
        ),
        (
            "/api/bloqueados".to_owned(),
            r#"{"jid":"556211110000@s.whatsapp.net","bloquear":true}"#,
            "bloquear",
            &["556211110000", ", true)"],
        ),
        (
            "/api/bloqueados".to_owned(),
            r#"{"jid":"556211110000@s.whatsapp.net","bloquear":false}"#,
            "bloquear",
            &["556211110000", ", false)"],
        ),
        (
            "/api/anonimo".to_owned(),
            r#"{"ligado":true}"#,
            "definir_presenca",
            &["Indisponivel"],
        ),
        // Depois dos pedidos sobre as mensagens, que o limpar apaga.
        (
            conversa("limpar"),
            "{}",
            "limpar_conversa",
            &["120363000000000001"],
        ),
        (
            conversa("apagar"),
            "{}",
            "apagar_conversa",
            &["120363000000000001"],
        ),
    ];
    ambiente.motor().programar(
        "pedir_mensagens_antigas",
        Ok::<_, ErroMotor>("PEDIDO".to_owned()),
    );
    for (caminho, corpo, metodo, pedacos) in casos {
        let (r, chamadas) = ambiente.post_e_motor(&caminho, corpo, metodo).await;
        if metodo == "pedir_mensagens_antigas" {
            assert_eq!(
                (r.status, r.texto().trim()),
                (200, r#"{"ok":true}"#),
                "{caminho}"
            );
            continue;
        }
        ok_com(&r, &chamadas, pedacos);
    }

    let r = ambiente.post(&msg("A1", "apagar"), r#"{"paraMim":"#).await;
    assert_eq!(r.status, 400, "corpo quebrado no apagar: {r:?}");
    let r = ambiente
        .post(&conversa("temporarias"), r#"{"segundos":3600}"#)
        .await;
    assert!(
        r.status == 400 && r.texto().contains(r#""erro""#),
        "temporizador inválido: {r:?}"
    );
}

fn enquete_montada(pergunta: &str, opcoes: &[&str]) -> wa::Message {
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
    enquete.selectable_options_count = Some(0);
    let mut contexto = wa::MessageContextInfo::default();
    contexto.message_secret = Some(vec![7; 32]);
    let mut mensagem = wa::Message::default();
    mensagem.poll_creation_message = MessageField::some(enquete);
    mensagem.message_context_info = MessageField::some(contexto);
    mensagem
}

#[tokio::test]
async fn rota_de_enquete() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .motor()
        .programar::<Result<wa::Message, ErroMotor>>(
            "montar_enquete",
            Ok(enquete_montada("Pizza?", &["Sim", "Não"])),
        );

    let (r, chamadas) = ambiente
        .post_e_motor(
            &format!("/api/conversas/{GRUPO}/enquete"),
            r#"{"pergunta":"Pizza?","opcoes":["Sim","Não"],"multipla":true}"#,
            "montar_enquete",
        )
        .await;
    assert!(
        r.status == 200 && r.json()["tipo"] == "enquete",
        "enquete: {r:?}"
    );
    assert!(
        chamadas.len() == 1 && chamadas[0].contains(r#"("Pizza?", ["Sim", "Não"], 0)"#),
        "múltipla escolha: {chamadas:?}"
    );
    let id = r.json()["id"].as_str().expect("id").to_owned();

    let (r, chamadas) = ambiente
        .post_e_motor(
            &format!("/api/conversas/{GRUPO}/mensagens/{id}/votar"),
            r#"{"opcoes":["Sim"]}"#,
            "votar_enquete",
        )
        .await;
    ok_com(&r, &chamadas, &[&format!(r#"id: "{id}""#), r#""Sim""#]);
}

#[tokio::test]
async fn rota_de_grupo_e_contatos() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .base
        .historico
        .salvar_contato(
            &Contato {
                jid: ANA.to_owned(),
                nome: "Ana".to_owned(),
                numero: "556211110000".to_owned(),
                ..Default::default()
            },
            true,
        )
        .expect("contato");
    let conversa = |acao: &str| format!("/api/conversas/{GRUPO}/{acao}");

    let (r, chamadas) = ambiente
        .post_e_motor(
            &conversa("contatos"),
            &format!(r#"{{"contatos":["{ANA}","{MARCOS}"]}}"#),
            "enviar",
        )
        .await;
    assert!(
        r.status == 200 && r.json()["mensagens"].as_array().map(Vec::len) == Some(2),
        "contatos: {r:?}"
    );
    assert!(chamadas[0].contains("contact_message"), "{chamadas:?}");

    let casos: [(&str, String, &str, &[&str]); 4] = [
        (
            "grupo/nome",
            r#"{"nome":"Pelada"}"#.to_owned(),
            "definir_nome_grupo",
            &[r#""Pelada""#],
        ),
        (
            "grupo/descricao",
            r#"{"descricao":"quinta"}"#.to_owned(),
            "definir_descricao_grupo",
            &[r#""quinta""#],
        ),
        (
            "grupo/foto/remover",
            "{}".to_owned(),
            "remover_foto",
            &["120363000000000001"],
        ),
        (
            "sair",
            "{}".to_owned(),
            "sair_do_grupo",
            &["120363000000000001"],
        ),
    ];
    for (acao, corpo, metodo, pedacos) in casos {
        let (r, chamadas) = ambiente.post_e_motor(&conversa(acao), &corpo, metodo).await;
        ok_com(&r, &chamadas, pedacos);
    }

    const NOVO: &str = "120363000000000005@g.us";
    ambiente.motor().programar(
        "criar_grupo",
        Ok::<_, ErroMotor>(InfoGrupo {
            jid: jid(NOVO),
            nome: "RPG".to_owned(),
            participantes: vec![ParticipanteGrupo {
                jid: jid(ANA),
                telefone: None,
                lid: None,
                admin: false,
                super_admin: false,
                erro: None,
            }],
            ..InfoGrupo::default()
        }),
    );
    let (r, chamadas) = ambiente
        .post_e_motor(
            "/api/grupos",
            &format!(r#"{{"nome":"RPG","membros":["{ANA}"]}}"#),
            "criar_grupo",
        )
        .await;
    assert!(
        r.status == 200 && r.texto().contains(&format!(r#""jid":"{NOVO}""#)),
        "criar: {r:?}"
    );
    assert!(
        chamadas.len() == 1 && chamadas[0].contains(r#""RPG""#),
        "{chamadas:?}"
    );

    const RPG: &str = "120363000000000003@g.us";
    ambiente.motor().programar(
        "entrar_por_convite",
        Ok::<_, ErroMotor>(EntradaGrupo::Pendente(jid(RPG))),
    );
    let (r, chamadas) = ambiente
        .post_e_motor(
            "/api/convites/entrar",
            r#"{"link":"https://chat.whatsapp.com/AbCdEf123456789"}"#,
            "entrar_por_convite",
        )
        .await;
    assert!(
        r.status == 200 && r.texto().contains(&format!(r#""jid":"{RPG}""#)),
        "entrar: {r:?}"
    );
    assert_eq!(chamadas, [r#""AbCdEf123456789""#]);

    ambiente.motor().programar(
        "consultar_convite",
        Ok::<_, ErroMotor>(InfoGrupo {
            jid: jid(RPG),
            nome: "RPG".to_owned(),
            quantidade_participantes: Some(3),
            ..InfoGrupo::default()
        }),
    );
    let r = ambiente
        .get("/api/convites?link=https%3A%2F%2Fchat.whatsapp.com%2FAbCdEf123456789")
        .await;
    assert!(
        r.status == 200 && r.texto().contains(r#""nome":"RPG""#) && r.json()["membros"] == 3,
        "prévia do convite: {r:?}"
    );
}

#[tokio::test]
async fn rota_configuracao_do_grupo() {
    let ambiente = AmbienteRotas::novo();
    let config = format!("/api/conversas/{GRUPO}/grupo/config");

    let (r, chamadas) = ambiente
        .post_e_motor(
            &config,
            r#"{"soAdminsEnviam":true}"#,
            "definir_so_admins_enviam",
        )
        .await;
    ok_com(&r, &chamadas, &[", true)"]);
    let antes = ambiente.base.chamadas("definir_so_admins_enviam").len();
    let (r, editam) = ambiente
        .post_e_motor(
            &config,
            r#"{"soAdminsEditam":false,"aprovacao":true}"#,
            "definir_so_admins_editam",
        )
        .await;
    ok_com(&r, &editam, &[", false)"]);
    let aprovacao = ambiente.base.chamadas("definir_aprovacao_entrada");
    assert!(
        aprovacao.last().is_some_and(|c| c.contains(", true)")),
        "{aprovacao:?}"
    );
    assert_eq!(
        ambiente.base.chamadas("definir_so_admins_enviam").len(),
        antes,
        "o campo ausente fica como está"
    );

    let r = ambiente.post(&config, "{}").await;
    assert!(
        r.status == 400 && r.texto().contains(r#""erro""#),
        "sem campos: {r:?}"
    );
}
