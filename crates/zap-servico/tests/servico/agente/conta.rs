//! `GET` e `POST /conta`: quem pode pedir ao agente, lido e gravado no `conta.toml`, e a
//! decisão seguinte da ponte já com a lista nova.

use serde_json::json;

use super::AmbienteAgente;
use crate::apoio::{DONO_AGENTE, GRUPO_AGENTE};

const CLIENTE: &str = "5511999999999@s.whatsapp.net";

/// Um segundo grupo autorizado.
const OUTRO_GRUPO: &str = "120363000000000088@g.us";

#[tokio::test]
async fn conta_le_e_grava_a_politica_que_a_ponte_passa_a_usar() {
    let a = AmbienteAgente::novo();
    let r = a.get("/conta").await;
    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(
        r.json(),
        json!({"dono": DONO_AGENTE, "autorizados": [DONO_AGENTE], "grupos": [GRUPO_AGENTE]})
    );
    let envio = r#"{"chave":"depois","para":"5511999999999@s.whatsapp.net","texto":"oi"}"#;
    assert_eq!(a.post("/agente/enviar", envio).await.status, 403);

    // O número sem sufixo vira o JID; as listas saem ordenadas e com o dono.
    let r = a
        .post(
            "/conta",
            &format!(
                r#"{{"dono":"{DONO_AGENTE}","autorizados":["5511999999999"],"grupos":["{OUTRO_GRUPO}","{GRUPO_AGENTE}"]}}"#
            ),
        )
        .await;

    let esperado = json!({
        "dono": DONO_AGENTE,
        "autorizados": [DONO_AGENTE, CLIENTE],
        "grupos": [GRUPO_AGENTE, OUTRO_GRUPO],
    });
    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.json(), esperado);
    assert!(a.conta_toml().contains(CLIENTE), "{}", a.conta_toml());
    assert_eq!(a.get("/agente/configuracao").await.json(), esperado);
    let r = a.post("/agente/enviar", envio).await;
    assert_eq!(r.status, 200, "o autorizado novo não valeu: {r:?}");
}

#[tokio::test]
async fn conta_recusa_politica_invalida_sem_mexer_no_arquivo() {
    let a = AmbienteAgente::novo();
    let antes = a.conta_toml();

    for (corpo, erro) in [
        (
            r#"{"dono":"","autorizados":[],"grupos":[]}"#.to_owned(),
            "a conta de agente precisa de um dono: zap contas agente <nome> --dono <número>",
        ),
        (
            format!(r#"{{"dono":"{DONO_AGENTE}","autorizados":[],"grupos":["grupo"]}}"#),
            "grupo autorizado inválido: \"grupo\" (esperado <número>@g.us)",
        ),
        (
            format!(r#"{{"dono":"{DONO_AGENTE}","autorizados":[],"grupos":[],"tipo":"agente"}}"#),
            "pedido inválido",
        ),
    ] {
        let r = a.post("/conta", &corpo).await;
        assert_eq!(r.status, 400, "{corpo}: {r:?}");
        assert_eq!(r.json(), json!({"erro": erro}), "{corpo}");
    }
    assert_eq!(a.conta_toml(), antes, "a recusa mexeu no conta.toml");
}
