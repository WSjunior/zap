//! Mensagens anteriores pedidas ao celular.

use zap_historico::Mensagem;
use zap_motor_contrato::{ErroMotor, ParLidTelefone};
use zap_servico::ErroAcao;

use super::{AmbienteAcoes, recebida};
use crate::apoio::{GRUPO, MARCOS, TELEFONE_PROPRIO, jid};

#[tokio::test]
async fn carregar_anteriores_pede_ao_celular_antes_da_mais_antiga() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "pedir_mensagens_antigas",
        Ok::<_, ErroMotor>("P1".to_owned()),
    );
    ambiente.salvar(Mensagem {
        texto: "b".to_owned(),
        ..recebida(GRUPO, "NOVA", MARCOS, 200)
    });
    ambiente.salvar(Mensagem {
        texto: "a".to_owned(),
        de_mim: true,
        ..recebida(GRUPO, "VELHA", TELEFONE_PROPRIO, 100)
    });

    ambiente
        .acoes
        .carregar_anteriores(GRUPO)
        .await
        .expect("carregar anteriores");

    let pedidos = ambiente.chamadas("pedir_mensagens_antigas");
    assert_eq!(pedidos.len(), 1, "deveria mandar um pedido ao celular");
    let p = &pedidos[0];
    assert!(p.contains("120363000000000001"), "conversa: {p}");
    assert!(p.contains("\"VELHA\""), "a mais antiga: {p}");
    assert!(p.contains("de_mim: true"), "de mim: {p}");
    // O horário vai em segundos Unix, mesmo no campo em ms.
    assert!(p.ends_with(", 100, 50)"), "horário e quantidade: {p}");
}

#[tokio::test]
async fn carregar_anteriores_usa_o_lid_da_conversa_direta() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "par_lid",
        Ok::<_, ErroMotor>(Some(ParLidTelefone {
            lid: jid("777@lid"),
            telefone: jid(MARCOS),
        })),
    );
    ambiente.motor.programar(
        "pedir_mensagens_antigas",
        Ok::<_, ErroMotor>("P1".to_owned()),
    );
    ambiente.salvar(Mensagem {
        texto: "a".to_owned(),
        ..recebida(MARCOS, "M1", MARCOS, 100)
    });

    ambiente
        .acoes
        .carregar_anteriores(MARCOS)
        .await
        .expect("carregar anteriores");

    let pedidos = ambiente.chamadas("pedir_mensagens_antigas");
    assert_eq!(pedidos.len(), 1, "deveria mandar um pedido ao celular");
    assert!(
        pedidos[0].contains("user: \"777\""),
        "o celular guarda a conversa pelo @lid: {}",
        pedidos[0]
    );
}

#[tokio::test]
async fn carregar_anteriores_sem_mensagem_nao_pede() {
    let ambiente = AmbienteAcoes::novo();

    let r = ambiente.acoes.carregar_anteriores(GRUPO).await;

    assert!(
        matches!(r, Err(ErroAcao::Invalido(_))),
        "sem mensagem de referência não há o que pedir: {r:?}"
    );
    assert!(ambiente.chamadas("pedir_mensagens_antigas").is_empty());
}
