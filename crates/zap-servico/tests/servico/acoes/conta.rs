//! Perfil e privacidade da conta.

use zap_api::{Perfil, Privacidade};
use zap_motor_contrato::{CategoriaPrivacidade, ConfiguracaoPrivacidade, ErroMotor, InfoUsuario};
use zap_servico::ErroAcao;

use super::AmbienteAcoes;
use crate::apoio::{TELEFONE_PROPRIO, jid};

#[tokio::test]
async fn perfil_le_nome_recado_e_foto() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar("nome_proprio", "Ana".to_owned());
    ambiente.motor.programar(
        "buscar_usuarios",
        Ok::<_, ErroMotor>(vec![InfoUsuario {
            jid: jid(TELEFONE_PROPRIO),
            telefone: None,
            lid: None,
            recado: Some("Disponível".to_owned()),
            foto_id: Some("F123".to_owned()),
        }]),
    );

    let p = ambiente.acoes.perfil().await.expect("perfil");

    assert_eq!(
        p,
        Perfil {
            jid: TELEFONE_PROPRIO.to_owned(),
            nome: "Ana".to_owned(),
            recado: "Disponível".to_owned(),
            foto_id: "F123".to_owned(),
        }
    );
}

fn texto(v: &str) -> Option<String> {
    Some(v.to_owned())
}

#[tokio::test]
async fn definir_perfil_muda_so_o_que_veio() {
    let ambiente = AmbienteAcoes::novo();

    ambiente
        .acoes
        .definir_perfil(texto("  Ana Souza  "), None)
        .await
        .expect("só o nome");
    assert_eq!(ambiente.chamadas("definir_nome"), vec!["\"Ana Souza\""]);
    assert!(ambiente.chamadas("definir_recado").is_empty());

    ambiente
        .acoes
        .definir_perfil(None, texto("Em reunião"))
        .await
        .expect("só o recado");
    ambiente
        .acoes
        .definir_perfil(None, texto(""))
        .await
        .expect("recado vazio limpa");
    assert_eq!(ambiente.chamadas("definir_nome").len(), 1);
    assert_eq!(
        ambiente.chamadas("definir_recado"),
        vec!["\"Em reunião\"", "\"\""]
    );

    for (nome, recado) in [
        (texto("   "), None),
        (Some("a".repeat(26)), None),
        (None, Some("a".repeat(140))),
        (None, None),
    ] {
        let r = ambiente
            .acoes
            .definir_perfil(nome.clone(), recado.clone())
            .await;
        match r {
            Err(ErroAcao::Invalido(m)) if m.starts_with("perfil inválido") => {}
            outro => panic!("{nome:?} {recado:?}: {outro:?}"),
        }
    }
    assert_eq!(
        ambiente.chamadas("definir_nome").len(),
        1,
        "pedido inválido não vai ao WhatsApp"
    );
    assert_eq!(ambiente.chamadas("definir_recado").len(), 2);
}

fn config(categoria: CategoriaPrivacidade, valor: &str) -> ConfiguracaoPrivacidade {
    ConfiguracaoPrivacidade {
        categoria,
        valor: valor.to_owned(),
    }
}

#[tokio::test]
async fn privacidade_com_nomes_da_interface() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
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

    let p = ambiente.acoes.privacidade().await.expect("privacidade");

    assert_eq!(
        p,
        Privacidade {
            visto_por_ultimo: "contacts".to_owned(),
            online: "match_last_seen".to_owned(),
            foto: "all".to_owned(),
            recado: "contact_blacklist".to_owned(),
            confirmacao_leitura: "none".to_owned(),
            grupos: "contacts".to_owned(),
        }
    );
    ambiente.motor.programar(
        "buscar_privacidade",
        Err::<Vec<ConfiguracaoPrivacidade>, _>(ErroMotor::Motor("sem resposta".to_owned())),
    );
    assert!(
        ambiente.acoes.privacidade().await.is_err(),
        "falha do WhatsApp deveria aparecer"
    );

    for (nome, valor, quer) in [
        ("vistoPorUltimo", "none", "(VistoPorUltimo, \"none\")"),
        ("online", "match_last_seen", "(Online, \"match_last_seen\")"),
        ("foto", "contacts", "(Foto, \"contacts\")"),
        (
            "recado",
            "contact_blacklist",
            "(Recado, \"contact_blacklist\")",
        ),
        ("confirmacaoLeitura", "all", "(ConfirmacaoLeitura, \"all\")"),
        (
            "grupos",
            "contact_blacklist",
            "(AdicionarEmGrupos, \"contact_blacklist\")",
        ),
    ] {
        ambiente
            .acoes
            .definir_privacidade(nome, valor)
            .await
            .unwrap_or_else(|e| panic!("{nome} {valor}: {e}"));
        assert_eq!(
            ambiente
                .chamadas("definir_privacidade")
                .last()
                .map(String::as_str),
            Some(quer)
        );
    }
    for (nome, valor) in [
        ("desconhecido", "all"),
        ("online", "contacts"),
        ("confirmacaoLeitura", "contacts"),
        ("vistoPorUltimo", "match_last_seen"),
        ("foto", ""),
    ] {
        match ambiente.acoes.definir_privacidade(nome, valor).await {
            Err(ErroAcao::Invalido(m)) if m.starts_with("privacidade inválida") => {}
            outro => panic!("{nome} {valor}: {outro:?}"),
        }
    }
    assert_eq!(
        ambiente.chamadas("definir_privacidade").len(),
        6,
        "pedido inválido não vai ao WhatsApp"
    );
}
