//! A linha de uma ligação na conversa: só existe neste aparelho.

use zap_historico::{RegistroChamada, SituacaoChamada};
use zap_servico::ErroAcao;

use super::AmbienteAcoes;
use crate::apoio::MARCOS;

fn perdida(ambiente: &AmbienteAcoes, id: &str, em: i64) {
    ambiente
        .historico
        .gravar_chamada(&RegistroChamada {
            conversa: MARCOS.to_owned(),
            id: id.to_owned(),
            de_mim: false,
            em,
            situacao: SituacaoChamada::Perdida,
            duracao: 0,
            video: false,
        })
        .expect("gravar a chamada");
}

#[tokio::test]
async fn registro_chamada_perdida_fica_lida_ao_abrir_a_conversa_sem_recibo() {
    let ambiente = AmbienteAcoes::novo();
    perdida(&ambiente, "C1", 50);
    assert_eq!(
        ambiente
            .historico
            .resumo_de(MARCOS)
            .expect("resumo")
            .nao_lidas,
        1
    );

    ambiente
        .acoes
        .marcar_lida(MARCOS)
        .await
        .expect("marcar lida");

    assert_eq!(
        ambiente
            .historico
            .resumo_de(MARCOS)
            .expect("resumo")
            .nao_lidas,
        0
    );
    assert!(
        ambiente.chamadas("marcar_lidas").is_empty(),
        "a linha da chamada não vira recibo"
    );
}

#[tokio::test]
async fn registro_chamada_recusa_as_acoes_do_whatsapp_e_apaga_so_aqui() {
    let ambiente = AmbienteAcoes::novo();
    perdida(&ambiente, "C1", 50);

    let acoes = &ambiente.acoes;
    let resultados = [
        ("reagir", acoes.reagir(MARCOS, "C1", "x").await),
        ("apagar", acoes.apagar(MARCOS, "C1").await),
        (
            "encaminhar",
            acoes.encaminhar(MARCOS, "C1", &[MARCOS.to_owned()]).await,
        ),
        (
            "favoritar",
            acoes.favoritar_mensagem(MARCOS, "C1", true).await,
        ),
        (
            "citar",
            acoes.enviar_texto(MARCOS, "oi", "C1", &[]).await.map(drop),
        ),
    ];
    for (acao, resultado) in resultados {
        assert!(
            matches!(resultado, Err(ErroAcao::Invalido(_))),
            "{acao}: {resultado:?}"
        );
    }
    assert!(ambiente.enviadas().is_empty(), "nada saiu para o WhatsApp");

    acoes
        .apagar_para_mim(MARCOS, "C1")
        .await
        .expect("apagar para mim");

    assert!(ambiente.historico.mensagem_por_id(MARCOS, "C1").is_err());
    assert!(
        ambiente.chamadas("apagar_mensagem_para_mim").is_empty(),
        "apagar a linha da chamada não mexe no app state"
    );
}
