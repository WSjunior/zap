//! Os menus de aprovação pela ponte: reserva, falha, confirmação durável e validação.

use jiff::Timestamp;
use serde_json::json;

use crate::apoio::{DONO_AGENTE, GRUPO_AGENTE, politica};
use zap_api::EscolhaAprovacao;
use zap_historico::{Mensagem, RespostaAgente};
use zap_motor_contrato::{ErroMotor, ResultadoEnvio};
use zap_servico::Conta;

use super::AmbienteAgente;

/// 1000 s, o relógio do ambiente.
fn agora() -> Timestamp {
    Timestamp::from_second(1000).expect("instante dos testes")
}

/// A conta de agente com o próximo ID de mensagem programado.
fn ambiente(id_menu: &str) -> AmbienteAgente {
    let a = AmbienteAgente::novo();
    a.base
        .motor
        .programar("gerar_id_mensagem", id_menu.to_owned());
    a
}

#[tokio::test]
async fn aprovacao_menu_reserva_e_contrato() {
    let a = ambiente("menu-test");
    let corpo = r#"{"chave":"approval-test","para":"5511900000001@s.whatsapp.net","texto":"Detalhe sensível NÃO persistir","titulo":"Permissão","botao":"Escolher","opcoes":[{"id":"opaque-a","titulo":"Uma vez"},{"id":"opaque-b","titulo":"Sessão"},{"id":"opaque-c","titulo":"Sempre"},{"id":"opaque-d","titulo":"Negar"}]}"#;

    for tentativa in 0..2 {
        let r = a.post("/agente/aprovacoes", corpo).await;
        assert_eq!(r.status, 200, "tentativa {tentativa}: {r:?}");
        assert_eq!(
            r.texto(),
            "{\"id\":\"menu-test\",\"em\":\"1969-12-31T21:16:40-03:00\"}\n"
        );
    }
    let h = &a.base.historico;
    let p = politica(&[]);
    h.registrar_menu_aprovacao(&p, "original", DONO_AGENTE, &["opaque".to_owned()], agora())
        .expect("registrar menu");
    let consumida = h
        .consumir_escolha_aprovacao(
            &p,
            DONO_AGENTE,
            DONO_AGENTE,
            "same-id",
            &EscolhaAprovacao {
                id: "opaque".to_owned(),
                resposta_a: "original".to_owned(),
            },
            agora(),
        )
        .expect("consumir");
    assert!(consumida);
    let outro = "5511111111111@s.whatsapp.net";
    a.autorizar(&[outro]);
    for destino in [DONO_AGENTE, outro] {
        h.salvar_mensagem_nova(
            &Mensagem {
                conversa: destino.to_owned(),
                remetente: destino.to_owned(),
                id: "same-id".to_owned(),
                tipo: "texto".to_owned(),
                texto: "[Escolha de aprovação]".to_owned(),
                em: 1000,
                ..Mensagem::default()
            },
            &politica(&[outro]),
        )
        .expect("salvar escolha");
    }

    let r = a.get("/agente/pendentes").await;

    let entradas = r.json();
    let entradas = entradas.as_array().expect("lista");
    assert_eq!(entradas.len(), 2, "{r:?}");
    for e in entradas {
        let do_dono = e["conversa"] == DONO_AGENTE;
        assert_eq!(
            e.get("aprovacao").is_some(),
            do_dono,
            "escolha vazou entre conversas: {r:?}"
        );
        if do_dono {
            assert_eq!(
                e["aprovacao"],
                json!({"id": "opaque", "resposta_a": "original"})
            );
        }
    }
    assert_eq!(a.envios(), 1);
    // Outra pessoa autorizada ou um grupo autorizado não recebem menu: só o dono.
    for destino in [outro, GRUPO_AGENTE] {
        let r = a
            .post("/agente/aprovacoes", &corpo.replace(DONO_AGENTE, destino))
            .await;
        assert_eq!(r.status, 403, "destino {destino}: {r:?}");
        assert_eq!(
            r.texto(),
            "{\"erro\":\"aprovação restrita à conversa com o dono da conta\"}\n"
        );
    }
}

#[tokio::test]
async fn aprovacao_falha_nao_repete_nem_persiste_erro_sensivel() {
    let a = ambiente("menu-falho");
    a.base.motor.programar(
        "enviar",
        Err::<ResultadoEnvio, _>(ErroMotor::Motor("secret-test-command".to_owned())),
    );
    let corpo = r#"{"chave":"failure","para":"5511900000001@s.whatsapp.net","texto":"secret-test-command","titulo":"Aprovação","botao":"Escolher","opcoes":[{"id":"x","titulo":"Uma vez"},{"id":"y","titulo":"Negar"}]}"#;

    for (tentativa, esperado) in [502, 409].into_iter().enumerate() {
        let r = a.post("/agente/aprovacoes", corpo).await;
        assert_eq!(r.status, esperado, "tentativa {tentativa}: {r:?}");
    }

    assert_eq!(a.envios(), 1, "repetiu o envio incerto");
    let estado = a.base.historico.estado_agente().expect("estado");
    let gravado = serde_json::to_string(&estado).expect("serializar");
    assert!(
        !gravado.contains("secret-test-command"),
        "segredo persistido: {gravado}"
    );
    assert_eq!(estado.respostas_incertas, 1);
}

#[tokio::test]
async fn aprovacao_readback_exato_sem_reenvio() {
    let mut a = ambiente("menu-confirmado");
    let corpo = r#"{"chave":"readback","para":"5511900000001@s.whatsapp.net","texto":"segredo","titulo":"Permissão","botao":"Escolher","opcoes":[{"id":"nonce-exato","titulo":"Uma vez"},{"id":"nonce-negar","titulo":"Negar"}]}"#;
    let r = a.post("/agente/aprovacoes", corpo).await;
    assert_eq!(r.status, 200, "{r:?}");
    // A escolha é consumida antes de publicar: a confirmação aceita o controle já usado.
    let h = std::sync::Arc::clone(&a.base.historico);
    let clique = h
        .consumir_escolha_aprovacao(
            &politica(&[]),
            DONO_AGENTE,
            DONO_AGENTE,
            "clique-readback",
            &EscolhaAprovacao {
                id: "nonce-exato".to_owned(),
                resposta_a: "menu-confirmado".to_owned(),
            },
            agora(),
        )
        .expect("clique");
    assert!(clique);
    // Rotas novas: a confirmação é durável, não memória nem novo envio.
    a.remontar(&AmbienteAgente::conta());

    for (caminho, esperado) in [
        ("/agente/aprovacoes?chave=readback&opcao=nonce-exato", 200),
        ("/agente/aprovacoes?chave=readback&opcao=nonce-errado", 404),
        (
            "/agente/aprovacoes?chave=inexistente&opcao=nonce-exato",
            404,
        ),
        ("/agente/aprovacoes?chave=readback", 400),
    ] {
        let r = a.get(caminho).await;
        assert_eq!(r.status, esperado, "{caminho}: {r:?}");
        if esperado == 200 {
            assert_eq!(
                r.json(),
                json!({"estado": "enviada", "id": "menu-confirmado", "para": DONO_AGENTE})
            );
        }
        assert!(
            !r.texto().contains("segredo") && !r.texto().contains("nonce-"),
            "vazamento: {r:?}"
        );
    }
    // Não revela IDs de texto, destino alheio nem tentativa incerta.
    for (chave, destino, descricao, estado) in [
        ("texto", DONO_AGENTE, "texto: mensagem", "enviada"),
        (
            "outro",
            "outro@s.whatsapp.net",
            "aprovacao:  [Aprovação]",
            "enviada",
        ),
        ("incerto", DONO_AGENTE, "aprovacao:  [Aprovação]", "incerto"),
    ] {
        h.reservar_resposta_agente(chave, "hash", destino, descricao, agora())
            .expect("reservar");
        h.registrar_resposta_agente(
            chave,
            &RespostaAgente {
                estado: estado.to_owned(),
                id: "nao-revelar".to_owned(),
                ..RespostaAgente::default()
            },
        )
        .expect("registrar");

        let r = a
            .get(&format!(
                "/agente/aprovacoes?chave={chave}&opcao=nonce-exato"
            ))
            .await;

        assert!(!r.texto().contains("nao-revelar"), "{chave}: {r:?}");
        if chave == "incerto" {
            assert_eq!(r.status, 200, "{r:?}");
            assert!(r.texto().contains(r#""estado":"incerto""#), "{r:?}");
        } else {
            assert_eq!(r.status, 404, "{chave}: {r:?}");
        }
    }
    // Nem na conta principal, que não tem a ponte, nem sem o `conta.toml`.
    a.remontar(&Conta::principal());
    let r = a
        .get("/agente/aprovacoes?chave=readback&opcao=nonce-exato")
        .await;
    assert_eq!(r.status, 404, "{r:?}");
    a.remontar(&AmbienteAgente::conta());
    a.desmarcar();
    let r = a
        .get("/agente/aprovacoes?chave=readback&opcao=nonce-exato")
        .await;
    assert_eq!(r.status, 503, "{r:?}");
    assert_eq!(a.envios(), 1, "reenviou");
}

#[tokio::test]
async fn menu_aprovacao_validacao_e_conta() {
    let mut a = ambiente("nunca");
    let corpo = r#"{"chave":"validacao","para":"5511900000001@s.whatsapp.net","texto":"Pedido","titulo":"Permissão","botao":"Escolher","opcoes":[{"id":"a","titulo":"Uma vez"},{"id":"b","titulo":"Negar"}]}"#;

    for (conta, corpo, esperado) in [
        (Conta::principal(), corpo.to_owned(), 404),
        (
            AmbienteAgente::conta(),
            corpo.replacen(r#""id":"b""#, r#""id":"a""#, 1),
            400,
        ),
        (
            AmbienteAgente::conta(),
            corpo.replacen(r#",{"id":"b","titulo":"Negar"}"#, "", 1),
            400,
        ),
        (
            AmbienteAgente::conta(),
            corpo.replacen(r#""titulo":"Permissão""#, r#""titulo":"""#, 1),
            400,
        ),
    ] {
        a.remontar(&conta);
        let r = a.post("/agente/aprovacoes", &corpo).await;
        assert_eq!(r.status, esperado, "{corpo}: {r:?}");
    }
    assert!(
        a.base.motor.chamadas().is_empty(),
        "o motor foi chamado com pedido inválido"
    );
}

#[tokio::test]
async fn menu_enviado_fica_registrado_mesmo_com_a_conta_mudando_durante_o_envio() {
    let a = ambiente("menu-durante");
    let raiz = a.raiz();
    // A conta é desmarcada enquanto o menu sai: o que valeu foi a política do pedido.
    a.base.motor.ao_chamar("enviar", move || {
        zap_sock::desmarcar_conta(&raiz, super::CONTA_AGENTE).expect("desmarcar");
    });
    let corpo = r#"{"chave":"approval-durante","para":"5511900000001@s.whatsapp.net","texto":"Pode?","titulo":"Permissão","botao":"Escolher","opcoes":[{"id":"opaque-a","titulo":"Sim"},{"id":"opaque-b","titulo":"Não"}]}"#;

    let r = a.post("/agente/aprovacoes", corpo).await;

    assert_eq!(r.status, 200, "{r:?}");
    assert!(
        a.base
            .historico
            .menu_registrado("menu-durante")
            .expect("ler meta"),
        "o menu saiu sem controle local"
    );
}
