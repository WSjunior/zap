//! Os contatos de uma conta de agente pela principal (o destino do agendamento) e a decisão de
//! interação pela página.

use std::sync::Arc;

use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use waproto::whatsapp::message::list_message;

use crate::apoio::{BOT_INTERACAO, DONO_AGENTE, politica};
use zap_motor_contrato::{InfoMensagem, MensagemRecebida, OrigemMensagem};
use zap_servico::{Conta, ExtensaoAcoes};

use super::AmbienteRotas;
use crate::acoes::AmbienteAcoes;
use crate::apoio::jid;

#[tokio::test]
async fn rota_destinos_rejeitam_conta_desconhecida() {
    let ambiente = AmbienteRotas::novo();

    let r = ambiente.get("/api/contatos?conta=..%2Foutra").await;

    assert_eq!(
        (r.status, r.texto()),
        (400, "{\"erro\":\"conta desconhecida\"}\n".to_owned())
    );
}

#[tokio::test]
async fn rota_destinos_recusam_conta_que_nao_e_de_agente() {
    let ambiente = AmbienteRotas::novo();
    std::fs::create_dir_all(ambiente.raiz.path().join("contas/familia")).expect("pasta da conta");

    for conta in ["familia", "outra"] {
        let r = ambiente.get(&format!("/api/contatos?conta={conta}")).await;
        assert_eq!(
            (r.status, r.texto()),
            (
                400,
                format!("{{\"erro\":\"a conta {conta} não é de agente\"}}\n")
            ),
            "{conta}"
        );
    }
}

#[tokio::test]
async fn rota_destinos_de_conta_de_agente_nunca_usam_conta_pessoal() {
    let ambiente = AmbienteRotas::novo();
    std::fs::create_dir_all(ambiente.raiz.path().join("contas/loja")).expect("pasta da conta");
    zap_sock::gravar_conta(ambiente.raiz.path(), "loja", &politica(&[])).expect("conta.toml");

    let r = ambiente.get("/api/contatos?conta=loja").await;

    assert_eq!(
        r.status, 503,
        "consulta da conta de agente usou a conta pessoal: {r:?}"
    );
    assert!(
        r.texto().contains("serviço da conta loja indisponível"),
        "{r:?}"
    );
}

fn menu() -> wa::Message {
    let linha = |id: &str, titulo: &str| {
        let mut r = list_message::Row::default();
        r.row_id = Some(id.to_owned());
        r.title = Some(titulo.to_owned());
        r.description = Some(String::new());
        r
    };
    let mut secao = list_message::Section::default();
    secao.title = Some("Escolha".to_owned());
    secao.rows = vec![linha("opaque", "Uma vez"), linha("deny", "Negar")];
    let mut l = wa::message::ListMessage::default();
    l.title = Some("Pedido".to_owned());
    l.button_text = Some("Decidir".to_owned());
    l.list_type = Some(list_message::ListType::SingleSelect);
    l.sections = vec![secao];
    let mut m = wa::Message::default();
    m.list_message = MessageField::some(l);
    m
}

#[tokio::test]
async fn rota_interacao_le_e_decide_uma_vez() {
    let base = AmbienteAcoes::com_extensao(|s| Arc::new(ExtensaoAcoes::nova(s.clone())));
    base.motor.definir_proprio(DONO_AGENTE);
    {
        use zap_motor_contrato::GravadorDuravel as _;
        base.gravador
            .gravar_lote(&[MensagemRecebida {
                mensagem: Arc::new(menu()),
                info: InfoMensagem {
                    origem: OrigemMensagem {
                        chat: jid(BOT_INTERACAO),
                        remetente: jid(BOT_INTERACAO),
                        ..OrigemMensagem::default()
                    },
                    id: "original".to_owned(),
                    em: 1000,
                    ..InfoMensagem::default()
                },
                expiracao_efemera: None,
            }])
            .await
            .expect("gravar o menu");
    }
    let ambiente = AmbienteRotas::sobre(base, Conta::principal(), |api, _, _| api);
    let caminho = format!("/api/conversas/{BOT_INTERACAO}/mensagens/original/interacao");

    let r = ambiente.get(&caminho).await;
    let corpo = r.json();
    assert!(
        r.status == 200 && corpo["opcoes"][0]["id"] == "opaque" && corpo["fechada"] == false,
        "GET só lê: {r:?}"
    );
    assert!(ambiente.base.enviadas().is_empty());
    let r = ambiente
        .get(&format!(
            "/api/conversas/{BOT_INTERACAO}/mensagens/outra/interacao"
        ))
        .await;
    assert_eq!((r.status, r.texto().trim()), (200, "null"), "sem menu");

    for corpo in [
        r#"{"opcao":"opaque","admin":true}"#,
        r#"{"opcao":""}"#,
        r#"{"opcao":"opaque"} {}"#,
        &format!(r#"{{"opcao":"{}"}}"#, "x".repeat(257)),
    ] {
        let r = ambiente.post(&caminho, corpo).await;
        assert_eq!(
            (r.status, r.texto()),
            (400, "{\"erro\":\"decisão inválida\"}\n".to_owned()),
            "{corpo}"
        );
    }
    assert!(ambiente.base.enviadas().is_empty());

    let r = ambiente.post(&caminho, r#"{"opcao":"opaque"}"#).await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (
            200,
            r#"{"estado":"aguardando","mensagem":"Decisão enviada; aguardando o motor de aprovação."}"#
        )
    );
    assert_eq!(ambiente.base.enviadas().len(), 1);

    let r = ambiente.post(&caminho, r#"{"opcao":"opaque"}"#).await;
    assert_eq!(
        (r.status, r.texto()),
        (
            409,
            "{\"erro\":\"Decisão encerrada ou envio não confirmado. Não reenvie automaticamente.\"}\n"
                .to_owned()
        ),
        "a decisão sai uma vez só"
    );
    assert_eq!(ambiente.base.enviadas().len(), 1);
}
