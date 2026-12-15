//! A menção num grupo autorizado: a gravação põe na fila a de quem está autorizado, em qualquer
//! grupo da política do `conta.toml`, e a resposta só vai ao grupo do pedido assumido.

use serde_json::json;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;

use zap_motor_contrato::{
    ErroMotor, GravadorDuravel as _, InfoGrupo, MensagemRecebida, ParticipanteGrupo,
};
use zap_regras::agente::Politica;
use zap_servico::Gravador;

use super::AmbienteAgente;
use crate::apoio::{
    DONO_AGENTE, GRUPO_AGENTE, LIA_LID, LIA_PN, MARCOS, TELEFONE_PROPRIO, jid, msg_grupo,
};

/// Um segundo grupo autorizado.
const OUTRO_GRUPO: &str = "120363000000000088@g.us";

/// Um grupo fora da política.
const GRUPO_FORA: &str = "120363000000000099@g.us";

/// A menção à conta (o telefone dela) feita por `de` no `grupo`, ao vivo e no relógio do
/// ambiente.
fn mencao(id: &str, de: &str, grupo: &str) -> MensagemRecebida {
    let mut contexto = wa::ContextInfo::default();
    contexto.mentioned_jid = vec![TELEFONE_PROPRIO.to_owned()];
    let mut texto = wa::message::ExtendedTextMessage::default();
    texto.text = Some("@agente resuma o dia".to_owned());
    texto.context_info = MessageField::some(contexto);
    let mut mensagem = wa::Message::default();
    mensagem.extended_text_message = MessageField::some(texto);
    let mut recebida = msg_grupo(id, de, false, 1000, mensagem);
    recebida.info.origem.chat = jid(grupo);
    recebida
}

async fn gravar(gravador: &Gravador, recebida: MensagemRecebida) {
    gravador
        .gravar_lote(&[recebida])
        .await
        .expect("gravar o lote");
}

/// A conta de agente com a Lia autorizada e dois grupos autorizados.
fn ambiente() -> AmbienteAgente {
    let a = AmbienteAgente::novo();
    let autorizados = [LIA_PN.to_owned()];
    let grupos = [GRUPO_AGENTE.to_owned(), OUTRO_GRUPO.to_owned()];
    a.gravar(&Politica::nova(DONO_AGENTE, &autorizados, &grupos).expect("política"));
    a
}

#[tokio::test]
async fn mencao_de_autorizado_em_qualquer_grupo_autorizado_entra_na_fila() {
    let a = ambiente();
    let mut pelo_lid = mencao("lid", LIA_LID, GRUPO_AGENTE);
    pelo_lid.info.origem.remetente_alt = Some(jid(LIA_PN));
    for recebida in [
        mencao("dono", DONO_AGENTE, GRUPO_AGENTE),
        mencao("lia", LIA_PN, OUTRO_GRUPO),
        pelo_lid,
        mencao("intruso", MARCOS, GRUPO_AGENTE),
        mencao("fora", LIA_PN, GRUPO_FORA),
    ] {
        gravar(&a.base.gravador, recebida).await;
    }

    let r = a.get("/agente/pendentes").await;

    assert_eq!(r.status, 200, "{r:?}");
    let entradas: Vec<_> = r
        .json()
        .as_array()
        .expect("lista")
        .iter()
        .map(|e| json!([e["id"], e["conversa"], e["solicitante"], e["mencaoDireta"]]))
        .collect();
    assert_eq!(
        entradas,
        [
            json!(["dono", GRUPO_AGENTE, DONO_AGENTE, true]),
            json!(["lia", OUTRO_GRUPO, LIA_PN, true]),
            json!(["lid", GRUPO_AGENTE, LIA_PN, true]),
        ],
        "{r:?}"
    );
}

#[tokio::test]
async fn resposta_no_grupo_so_ao_pedido_assumido_e_enquanto_o_grupo_vale() {
    let a = ambiente();
    // O envio ao grupo confere que a conta participa dele.
    a.base.motor.programar(
        "buscar_grupo",
        Ok::<_, ErroMotor>(InfoGrupo {
            jid: jid(GRUPO_AGENTE),
            participantes: vec![ParticipanteGrupo {
                jid: jid(TELEFONE_PROPRIO),
                telefone: None,
                lid: None,
                admin: false,
                super_admin: false,
                erro: None,
            }],
            ..InfoGrupo::default()
        }),
    );
    gravar(&a.base.gravador, mencao("N", DONO_AGENTE, GRUPO_AGENTE)).await;
    let r = a.get("/agente/pendentes").await;
    let seq = r.json()[0]["seq"].as_i64().expect("seq do pedido");
    let r = a
        .post(
            "/agente/assumir",
            &format!(r#"{{"seq":{seq},"gateway":"worker"}}"#),
        )
        .await;
    assert_eq!(r.status, 200, "{r:?}");
    let r = a.get("/agente/pendentes").await;
    // O pedido já foi assumido: nenhuma pendência pública.
    assert_eq!(r.texto(), "[]\n");

    let responder = |seq: i64, gateway: &'static str, destino: &str, chave: &str| {
        let corpo = format!(r#"{{"chave":"{chave}","para":"{destino}","texto":"resposta"}}"#);
        let a = &a;
        async move {
            a.post_do_grupo("/agente/enviar", &corpo, seq, gateway)
                .await
        }
    };
    for (seq, gateway, destino, esperado) in [
        (0, "", GRUPO_AGENTE, 403),
        (seq, "outro", GRUPO_AGENTE, 403),
        (seq, "worker", OUTRO_GRUPO, 403),
        (seq, "worker", GRUPO_AGENTE, 200),
        (seq, "worker", GRUPO_AGENTE, 200),
    ] {
        let r = responder(seq, gateway, destino, "entrada:1:1").await;
        assert_eq!(r.status, esperado, "{seq} {gateway} {destino}: {r:?}");
    }
    let enviados = a.base.motor.enviados();
    assert_eq!(enviados.len(), 1, "envio repetido");
    assert_eq!(enviados[0].para, jid(GRUPO_AGENTE), "destino ampliado");

    // O grupo sai do `conta.toml`: o pedido já assumido não responde mais nele.
    a.gravar(&Politica::nova(DONO_AGENTE, &[LIA_PN.to_owned()], &[]).expect("política"));
    let r = responder(seq, "worker", GRUPO_AGENTE, "entrada:1:2").await;
    assert_eq!(r.status, 403, "{r:?}");
    assert_eq!(
        r.texto(),
        "{\"erro\":\"destino não autorizado para o agente\"}\n"
    );
    assert_eq!(a.base.motor.enviados().len(), 1);
}
