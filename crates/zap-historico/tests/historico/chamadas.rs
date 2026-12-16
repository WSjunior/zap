//! Registro de chamada: a linha na conversa, a repetição e a transcrição.

use zap_api::{ChamadaUI, ItemTranscricao};
use zap_historico::{ErroHistorico, RegistroChamada, SituacaoChamada};

use crate::apoio::abrir_teste;

const CONTATO: &str = "5562900000001@s.whatsapp.net";
const EM: i64 = 1_700_000_000;

fn registro(id: &str, de_mim: bool, situacao: SituacaoChamada, duracao: i64) -> RegistroChamada {
    RegistroChamada {
        conversa: CONTATO.to_owned(),
        id: id.to_owned(),
        de_mim,
        em: EM,
        situacao,
        duracao,
        video: false,
    }
}

fn fala(quem: &str, texto: &str, em_ms: i64) -> ItemTranscricao {
    ItemTranscricao {
        quem: quem.to_owned(),
        texto: texto.to_owned(),
        em_ms,
    }
}

#[test]
fn registro_chamada_perdida_vira_linha_da_conversa_e_conta_como_nao_lida() {
    let b = abrir_teste();

    let inserida =
        b.db.gravar_chamada(&registro("C1", false, SituacaoChamada::Perdida, 0))
            .expect("gravar");

    assert!(inserida);
    let mensagens = b.db.listar_mensagens(CONTATO, 0, 10).expect("listar");
    assert_eq!(mensagens.len(), 1);
    let linha = &mensagens[0];
    assert_eq!(linha.id, "C1");
    assert_eq!(linha.tipo, "chamada");
    assert_eq!(linha.texto, "Chamada de voz perdida");
    assert!(!linha.de_mim);
    assert_eq!(linha.em, EM);
    assert_eq!(
        linha.chamada,
        Some(ChamadaUI {
            situacao: "perdida".to_owned(),
            duracao: 0,
            transcricao: false,
            video: false,
        })
    );
    assert_eq!(b.db.resumo_de(CONTATO).expect("resumo").nao_lidas, 1);
    assert!(
        b.db.nao_lidas_de(CONTATO).expect("não lidas").is_empty(),
        "a linha da chamada não vira recibo de leitura"
    );
    assert!(
        b.db.ultima_mensagem(CONTATO).expect("última").is_none(),
        "a linha da chamada não é mensagem do WhatsApp"
    );
}

#[test]
fn registro_chamada_atendida_e_recusada_tem_o_texto_da_situacao() {
    let b = abrir_teste();
    b.db.gravar_chamada(&registro("C1", false, SituacaoChamada::Atendida, 75))
        .expect("atendida");
    b.db.gravar_chamada(&registro("C2", true, SituacaoChamada::Recusada, 0))
        .expect("recusada");

    let atendida = b.db.mensagem_por_id(CONTATO, "C1").expect("C1");
    assert_eq!(atendida.texto, "Chamada de voz");
    assert_eq!(
        atendida.chamada.map(|c| (c.situacao, c.duracao)),
        Some(("atendida".to_owned(), 75))
    );
    let recusada = b.db.mensagem_por_id(CONTATO, "C2").expect("C2");
    assert_eq!(recusada.texto, "Chamada recusada");
    assert!(recusada.de_mim);
    assert_eq!(
        b.db.resumo_de(CONTATO).expect("resumo").nao_lidas,
        0,
        "a chamada atendida não fica como não lida"
    );
}

#[test]
fn registro_chamada_repetida_deixa_uma_linha_so_com_o_primeiro_fim() {
    let b = abrir_teste();
    assert!(
        b.db.gravar_chamada(&registro("C1", false, SituacaoChamada::Perdida, 0))
            .expect("primeira")
    );

    let de_novo =
        b.db.gravar_chamada(&registro("C1", false, SituacaoChamada::Atendida, 10))
            .expect("segunda");

    assert!(!de_novo);
    let mensagens = b.db.listar_mensagens(CONTATO, 0, 10).expect("listar");
    assert_eq!(mensagens.len(), 1);
    assert_eq!(
        mensagens[0].chamada.as_ref().map(|c| c.situacao.as_str()),
        Some("perdida")
    );
}

#[test]
fn registro_chamada_transcricao_substitui_a_anterior() {
    let b = abrir_teste();
    b.db.gravar_chamada(&registro("C1", true, SituacaoChamada::Atendida, 30))
        .expect("gravar");
    assert!(b.db.transcricao("C1").expect("sem transcrição").is_empty());

    b.db.gravar_transcricao("C1", &[fala("pessoa", "oi", 0)])
        .expect("primeira");
    let nova = [
        fala("pessoa", "oi", 0),
        fala("agente", "Olá, tudo bem?", 1_200),
    ];
    b.db.gravar_transcricao("C1", &nova).expect("segunda");

    assert_eq!(b.db.transcricao("C1").expect("transcrição"), nova);
    let linha = b.db.mensagem_por_id(CONTATO, "C1").expect("C1");
    assert!(linha.chamada.expect("chamada").transcricao);
}

#[test]
fn registro_chamada_transcricao_de_id_desconhecido_nao_acha() {
    let b = abrir_teste();

    assert!(matches!(
        b.db.gravar_transcricao("NENHUMA", &[fala("pessoa", "oi", 0)]),
        Err(ErroHistorico::NaoEncontrado)
    ));
    assert!(matches!(
        b.db.transcricao("NENHUMA"),
        Err(ErroHistorico::NaoEncontrado)
    ));
}

#[test]
fn registro_chamada_apagado_da_conversa_leva_a_transcricao_junto() {
    let b = abrir_teste();
    b.db.gravar_chamada(&registro("C1", true, SituacaoChamada::Atendida, 30))
        .expect("gravar");
    b.db.gravar_transcricao("C1", &[fala("pessoa", "segredo", 0)])
        .expect("transcrição");

    b.db.remover_mensagem(CONTATO, "C1").expect("remover");

    assert!(matches!(
        b.db.transcricao("C1"),
        Err(ErroHistorico::NaoEncontrado)
    ));
}

#[test]
fn registro_chamada_de_lid_acompanha_a_unificacao_com_o_telefone() {
    let b = abrir_teste();
    let (lid, pn) = ("100000000000031@lid", "551190000031@s.whatsapp.net");
    for jid in [pn, lid] {
        b.db.salvar_conversa(&zap_historico::Conversa {
            jid: jid.to_owned(),
            tipo: "direta".to_owned(),
            numero: "551190000031".to_owned(),
            ..zap_historico::Conversa::default()
        })
        .expect("conversa");
    }
    b.db.gravar_chamada(&RegistroChamada {
        conversa: lid.to_owned(),
        ..registro("C1", false, SituacaoChamada::Atendida, 40)
    })
    .expect("gravar");

    b.db.unificar_conversas_lid().expect("unificar");

    let linha = b.db.mensagem_por_id(pn, "C1").expect("linha no telefone");
    assert_eq!(
        linha.chamada.map(|c| (c.situacao, c.duracao)),
        Some(("atendida".to_owned(), 40))
    );
    assert_eq!(b.db.resumo_de(pn).expect("resumo").nao_lidas, 0);
}

#[test]
fn registro_chamada_transcricao_vazia_fica_sem_transcricao() {
    let b = abrir_teste();
    b.db.gravar_chamada(&registro("C1", true, SituacaoChamada::Atendida, 30))
        .expect("gravar");
    b.db.gravar_transcricao("C1", &[fala("pessoa", "oi", 0)])
        .expect("transcrição");

    b.db.gravar_transcricao("C1", &[]).expect("vazia");

    let linha = b.db.mensagem_por_id(CONTATO, "C1").expect("C1");
    assert!(!linha.chamada.expect("chamada").transcricao);
    assert!(b.db.transcricao("C1").expect("transcrição").is_empty());
}

#[test]
fn registro_chamada_de_video_marca_a_linha_e_o_texto() {
    let b = abrir_teste();
    let video = RegistroChamada {
        video: true,
        ..registro("V1", true, SituacaoChamada::Atendida, 75)
    };
    assert!(b.db.gravar_chamada(&video).expect("gravar"));

    let linha = b.db.mensagem_por_id(CONTATO, "V1").expect("linha");
    assert_eq!(linha.texto, "Chamada de vídeo");
    assert_eq!(
        linha.chamada,
        Some(ChamadaUI {
            situacao: "atendida".to_owned(),
            duracao: 75,
            transcricao: false,
            video: true,
        })
    );
}
