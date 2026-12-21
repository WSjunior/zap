//! Conversa direta pelo `@lid` unificada no telefone.

use std::sync::Arc;

use zap_api::{Contato, Evento, EventoPresenca};
use zap_historico::Mensagem;
use zap_motor_contrato::{
    EstadoConversa, EventoMotor, InfoMensagem, LoteHistorico, MensagemRecebida, OrigemMensagem,
    ParLidTelefone, PresencaConversa, Recibo, TipoRecibo,
};

use crate::apoio::{Ambiente, LIA_LID, LIA_PN, TELEFONE_PROPRIO, jid, texto};

/// Mensagem direta: o alternativo é o do remetente, ou o do destinatário quando a mensagem é
/// minha.
fn msg_direta(
    id: &str,
    chat: &str,
    de: &str,
    de_mim: bool,
    alternativo: Option<&str>,
) -> MensagemRecebida {
    let alternativo = alternativo.map(jid);
    MensagemRecebida {
        mensagem: Arc::new(texto("oi")),
        info: InfoMensagem {
            origem: OrigemMensagem {
                chat: jid(chat),
                remetente: jid(de),
                de_mim,
                grupo: false,
                remetente_alt: if de_mim { None } else { alternativo.clone() },
                destinatario_alt: if de_mim { alternativo } else { None },
            },
            id: id.to_owned(),
            em: 100,
            ..InfoMensagem::default()
        },
        expiracao_efemera: None,
    }
}

fn contato_may() -> Contato {
    Contato {
        jid: LIA_LID.to_owned(),
        numero: "551190000031".to_owned(),
        nome: "Lia".to_owned(),
        ..Default::default()
    }
}

#[tokio::test]
async fn conversa_direta_com_lid_fica_no_telefone() {
    let ambiente = Ambiente::novo();
    // Recebida pelo @lid, com o telefone no endereço alternativo.
    ambiente
        .gravar(msg_direta("R1", LIA_LID, LIA_LID, false, Some(LIA_PN)))
        .await;
    // Enviada pelo celular para o @lid, com o telefone do destinatário.
    ambiente
        .gravar(msg_direta(
            "E1",
            LIA_LID,
            TELEFONE_PROPRIO,
            true,
            Some(LIA_PN),
        ))
        .await;
    // Sem endereço alternativo: o mapa da agenda resolve.
    ambiente
        .historico
        .salvar_contato(&contato_may(), true)
        .expect("contato");
    ambiente
        .gravar(msg_direta("R2", LIA_LID, LIA_LID, false, None))
        .await;

    for id in ["R1", "E1", "R2"] {
        assert!(
            ambiente.historico.mensagem_por_id(LIA_PN, id).is_ok(),
            "{id} deveria estar na conversa do telefone"
        );
    }
    let pelo_lid = ambiente.historico.resumo_de(LIA_LID);
    assert!(
        pelo_lid.as_ref().map_or(true, |r| r.ultima_tipo.is_empty()),
        "não deveria existir conversa pelo @lid: {pelo_lid:?}"
    );
}

#[tokio::test]
async fn recibo_e_digitando_pelo_lid_vao_para_o_telefone() {
    let mut ambiente = Ambiente::novo();
    ambiente
        .historico
        .salvar_contato(&contato_may(), true)
        .expect("contato");
    ambiente
        .historico
        .salvar_mensagem(&Mensagem {
            conversa: LIA_PN.to_owned(),
            id: "E1".to_owned(),
            remetente: TELEFONE_PROPRIO.to_owned(),
            de_mim: true,
            em: 1,
            tipo: "texto".to_owned(),
            texto: "oi".to_owned(),
            estado: "enviada".to_owned(),
            ..Mensagem::default()
        })
        .expect("mensagem");
    let pelo_lid = OrigemMensagem {
        chat: jid(LIA_LID),
        remetente: jid(LIA_LID),
        ..OrigemMensagem::default()
    };

    ambiente
        .gravador
        .tratar(EventoMotor::Recibo(Recibo {
            origem: pelo_lid.clone(),
            ids: vec!["E1".to_owned()],
            em: 0,
            tipo: TipoRecibo::Lida,
        }))
        .await;
    ambiente
        .gravador
        .tratar(EventoMotor::PresencaConversa(PresencaConversa {
            origem: pelo_lid,
            estado: EstadoConversa::Digitando,
        }))
        .await;

    let e1 = ambiente
        .historico
        .mensagem_por_id(LIA_PN, "E1")
        .expect("mensagem");
    assert_eq!(e1.estado, "lida", "recibo pelo @lid");
    assert_eq!(
        *ambiente.proximo("presenca"),
        Evento::Presenca(EventoPresenca {
            jid: LIA_PN.to_owned(),
            autor: String::new(),
            estado: "digitando".to_owned(),
            visto: 0,
        }),
        "digitando pelo @lid"
    );
}

#[tokio::test]
async fn mapa_lids_do_lote() {
    let ambiente = Ambiente::novo();
    let par = |lid: &str, telefone: &str| ParLidTelefone {
        lid: jid(lid),
        telefone: jid(telefone),
    };
    let lote = LoteHistorico {
        tipo: waproto::whatsapp::history_sync::HistorySyncType::RECENT,
        id_pedido: None,
        conversas: Vec::new(),
        nomes: Vec::new(),
        pares_lid: vec![
            par("999@lid", "556299990000@s.whatsapp.net"),
            par("888@lid", "lixo@g.us"),
            par("777@lid", "5511988887777@s.whatsapp.net"),
        ],
    };

    ambiente
        .gravador
        .tratar(EventoMotor::Historico(Box::new(lote)))
        .await;
    for (id, lid) in [("M1", "999@lid"), ("M2", "888@lid"), ("M3", "777@lid")] {
        ambiente.gravar(msg_direta(id, lid, lid, false, None)).await;
    }

    assert_eq!(
        ambiente.linha(
            "SELECT group_concat(id || '=' || conversa, ' ') FROM (SELECT * FROM mensagens ORDER BY id)"
        ),
        [
            "M1=556299990000@s.whatsapp.net M2=888@lid M3=5511988887777@s.whatsapp.net"
        ]
    );
}
