//! Perfil, privacidade, agenda, armazenamento e as consultas da etapa 5 da página.

use std::sync::Arc;

use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;

use zap_historico::Mensagem;
use zap_motor_contrato::{CategoriaPrivacidade, ConfiguracaoPrivacidade, ErroMotor, InfoUsuario};
use zap_servico::{Agendador, Conta};

use super::AmbienteRotas;
use crate::acoes::{AmbienteAcoes, recebida};
use crate::apoio::{GRUPO, MARCOS, TELEFONE_PROPRIO, jid};

#[tokio::test]
async fn rota_perfil_do_cliente_nativo() {
    let ambiente = AmbienteRotas::novo();
    ambiente.motor().programar("nome_proprio", "Ana".to_owned());
    ambiente.motor().programar(
        "buscar_usuarios",
        Ok::<_, ErroMotor>(vec![InfoUsuario {
            jid: jid(TELEFONE_PROPRIO),
            telefone: None,
            lid: None,
            recado: Some("Disponível".to_owned()),
            foto_id: Some("F1".to_owned()),
        }]),
    );

    let r = ambiente.get("/api/perfil").await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (
            200,
            r#"{"jid":"5562900000000@s.whatsapp.net","nome":"Ana","recado":"Disponível","fotoId":"F1"}"#
        ),
        "perfil"
    );

    let casos: [(&str, &[&str], &[&str]); 3] = [
        (r#"{"nome":"Ana Souza"}"#, &["\"Ana Souza\""], &[]),
        (r#"{"recado":"Em reunião"}"#, &[], &["\"Em reunião\""]),
        (r#"{"nome":"W","recado":""}"#, &["\"W\""], &["\"\""]),
    ];
    for (corpo, nomes, recados) in casos {
        let (nome_antes, recado_antes) = (
            ambiente.base.chamadas("definir_nome").len(),
            ambiente.base.chamadas("definir_recado").len(),
        );
        let r = ambiente.post("/api/perfil", corpo).await;
        assert_eq!(
            (r.status, r.texto().trim()),
            (200, r#"{"ok":true}"#),
            "{corpo}"
        );
        assert_eq!(
            ambiente.base.chamadas("definir_nome").split_off(nome_antes),
            nomes,
            "{corpo}"
        );
        assert_eq!(
            ambiente
                .base
                .chamadas("definir_recado")
                .split_off(recado_antes),
            recados,
            "{corpo}"
        );
    }
    let r = ambiente.post("/api/perfil", r#"{"nome":""}"#).await;
    assert!(
        r.status == 400 && r.texto().contains(r#""erro""#),
        "nome vazio: {r:?}"
    );
    let r = ambiente.post("/api/perfil", r#"{"nome":"#).await;
    assert_eq!(r.status, 400, "corpo quebrado: {r:?}");
}

fn config(categoria: CategoriaPrivacidade, valor: &str) -> ConfiguracaoPrivacidade {
    ConfiguracaoPrivacidade {
        categoria,
        valor: valor.to_owned(),
    }
}

#[tokio::test]
async fn rota_privacidade_do_cliente_nativo() {
    let ambiente = AmbienteRotas::novo();
    ambiente.motor().programar(
        "buscar_privacidade",
        Ok::<_, ErroMotor>(vec![
            config(CategoriaPrivacidade::VistoPorUltimo, "contacts"),
            config(CategoriaPrivacidade::Online, "match_last_seen"),
            config(CategoriaPrivacidade::Foto, "all"),
            config(CategoriaPrivacidade::Recado, "contact_blacklist"),
            config(CategoriaPrivacidade::ConfirmacaoLeitura, "none"),
            config(CategoriaPrivacidade::AdicionarEmGrupos, "contacts"),
        ]),
    );

    let r = ambiente.get("/api/privacidade").await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (
            200,
            r#"{"vistoPorUltimo":"contacts","online":"match_last_seen","foto":"all","recado":"contact_blacklist","confirmacaoLeitura":"none","grupos":"contacts"}"#
        )
    );
    let r = ambiente
        .post("/api/privacidade", r#"{"nome":"online","valor":"all"}"#)
        .await;
    assert_eq!((r.status, r.texto().trim()), (200, r#"{"ok":true}"#));
    assert_eq!(
        ambiente.base.chamadas("definir_privacidade"),
        ["(Online, \"all\")"]
    );
    for corpo in [
        r#"{"nome":"x","valor":"all"}"#,
        r#"{"nome":"online","valor":"x"}"#,
        r#"{"nome":"#,
    ] {
        let r = ambiente.post("/api/privacidade", corpo).await;
        assert!(
            r.status == 400 && r.texto().contains(r#""erro""#),
            "{corpo}: {r:?}"
        );
    }
}

fn link(ambiente: &AmbienteRotas, id: &str) {
    let mut texto = wa::message::ExtendedTextMessage::default();
    texto.text = Some("olha https://exemplo.com".to_owned());
    texto.matched_text = Some("https://exemplo.com".to_owned());
    let mut mensagem = wa::Message::default();
    mensagem.extended_text_message = MessageField::some(texto);
    ambiente.base.salvar(Mensagem {
        texto: "olha https://exemplo.com".to_owned(),
        bruto: mensagem.encode_to_vec(),
        ..recebida(GRUPO, id, MARCOS, 5)
    });
}

#[tokio::test]
async fn rota_da_etapa_5() {
    let base = AmbienteAcoes::novo();
    let ambiente = AmbienteRotas::sobre(base, Conta::principal(), |api, base, _| {
        api.com_agenda(Agendador::novo(
            base.servico.clone(),
            Arc::new(base.acoes.clone()),
        ))
    });
    std::fs::create_dir_all(ambiente.pasta.join("midia")).expect("pasta da mídia");
    std::fs::write(ambiente.pasta.join("midia").join("a"), vec![0; 1000]).expect("mídia");
    std::fs::write(ambiente.pasta.join("midia").join(".baixando"), b"x").expect("temporário");
    link(&ambiente, "L1");
    ambiente.base.salvar(Mensagem {
        texto: "oi pessoal".to_owned(),
        ..recebida(GRUPO, "N", MARCOS, 6)
    });

    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/midias?categoria=links"))
        .await;
    let corpo = r.json();
    assert!(
        r.status == 200 && corpo["mensagens"][0]["id"] == "L1" && corpo["total"] == 1,
        "mídias: {r:?}"
    );

    ambiente.motor().programar(
        "buscar_usuarios",
        Ok::<_, ErroMotor>(vec![InfoUsuario {
            jid: jid(MARCOS),
            telefone: None,
            lid: None,
            recado: Some("Disponível".to_owned()),
            foto_id: None,
        }]),
    );
    let r = ambiente
        .get(&format!("/api/conversas/{MARCOS}/contato"))
        .await;
    assert!(
        r.status == 200 && r.texto().contains(r#""recado":"Disponível""#),
        "contato: {r:?}"
    );

    let r = ambiente
        .get(&format!("/api/busca?q=pessoal&conversa={GRUPO}"))
        .await;
    assert!(
        r.texto().contains(r#""id":"N""#),
        "busca na conversa: {r:?}"
    );

    let r = ambiente.post("/api/marcar-todas", "{}").await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"n":1}"#),
        "marcar todas"
    );

    let r = ambiente.get("/api/agendamentos").await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"agendamentos":[]}"#)
    );
    let r = ambiente
        .post(
            "/api/agendamentos",
            &format!(
                r#"{{"conversa":"{GRUPO}","tipo":"texto","texto":"oi","repeticao":"semanal","dias":[1],"hora":"09:00","ativo":true}}"#
            ),
        )
        .await;
    assert!(
        r.status == 200 && r.json()["hora"] == "09:00",
        "salvar: {r:?}"
    );
    let id = r.json()["id"].as_i64().expect("id");
    let r = ambiente.get("/api/agendamentos").await;
    assert!(r.texto().contains(r#""texto":"oi""#), "agenda: {r:?}");
    let r = ambiente.post("/api/agendamentos", r#"{"texto":""}"#).await;
    assert!(
        r.status == 400 && r.texto().contains(r#""erro""#),
        "inválido: {r:?}"
    );
    let r = ambiente
        .post(&format!("/api/agendamentos/{id}/enviar"), "{}")
        .await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"ok":true}"#),
        "enviar agora"
    );
    let r = ambiente
        .post(&format!("/api/agendamentos/{id}/apagar"), "{}")
        .await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"ok":true}"#),
        "apagar"
    );
    let r = ambiente.post("/api/agendamentos/x/apagar", "{}").await;
    assert_eq!(
        (r.status, r.texto()),
        (400, "{\"erro\":\"id inválido\"}\n".to_owned())
    );

    let r = ambiente.get("/api/armazenamento").await;
    assert_eq!(r.json()["midia"], 1001, "armazenamento: {r:?}");
    let r = ambiente.post("/api/armazenamento/limpar-midia", "{}").await;
    assert_eq!((r.status, r.texto().trim()), (200, r#"{"ok":true}"#));
    assert!(
        !ambiente.pasta.join("midia").join("a").exists(),
        "cache de mídia deveria ser limpo"
    );
    assert!(
        ambiente.pasta.join("midia").join(".baixando").exists(),
        "o temporário de download em andamento fica"
    );
}

#[tokio::test]
async fn rota_agenda_indisponivel() {
    let ambiente = AmbienteRotas::novo();

    let r = ambiente.get("/api/agendamentos").await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"agendamentos":[]}"#)
    );
    for caminho in [
        "/api/agendamentos",
        "/api/agendamentos/1/apagar",
        "/api/agendamentos/1/enviar",
    ] {
        let r = ambiente.post(caminho, "{}").await;
        assert_eq!(
            (r.status, r.texto()),
            (503, "{\"erro\":\"agenda indisponível\"}\n".to_owned()),
            "{caminho}"
        );
    }
}
