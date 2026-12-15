//! Mensagens, edições, revogações, reações, votos, recibos e presença.

use std::sync::Arc;

use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;
use waproto::whatsapp::message::protocol_message::Type as TipoProtocolo;

use zap_api::{Evento, EventoPresenca, EventoRecibo, SoJid};
use zap_historico::Mensagem;
use zap_motor_contrato::{
    ConversaHistorico, ErroMotor, EstadoConversa, EventoMotor, GravadorDuravel, LoteHistorico,
    MensagemHistorico, OrigemMensagem, PresencaContato, PresencaConversa, Recibo, TipoRecibo,
};

use crate::apoio::{
    Ambiente, GRUPO, LIA_LID, LIA_PN, MARCOS, TELEFONE_PROPRIO, chave, com, jid, msg_grupo, texto,
};

fn protocolo(tipo: TipoProtocolo, alvo: &str, editada: Option<wa::Message>) -> wa::Message {
    com(|m| {
        let mut p = wa::message::ProtocolMessage::default();
        p.r#type = Some(tipo);
        p.key = MessageField::some(chave(alvo));
        if let Some(editada) = editada {
            p.edited_message = MessageField::some(editada);
        }
        m.protocol_message = MessageField::some(p);
    })
}

fn reacao(alvo: &str, emoji: &str, em_ms: Option<i64>) -> wa::Message {
    com(|m| {
        let mut r = wa::message::ReactionMessage::default();
        r.key = MessageField::some(chave(alvo));
        r.text = Some(emoji.to_owned());
        r.sender_timestamp_ms = em_ms;
        m.reaction_message = MessageField::some(r);
    })
}

/// Enquete com "Sim" e "Não" e o segredo que o voto usa.
fn enquete(pergunta: &str) -> wa::Message {
    com(|m| {
        let mut e = wa::message::PollCreationMessage::default();
        e.name = Some(pergunta.to_owned());
        for nome in ["Sim", "Não"] {
            let mut opcao = wa::message::poll_creation_message::Option::default();
            opcao.option_name = Some(nome.to_owned());
            e.options.push(opcao);
        }
        m.poll_creation_message_v3 = MessageField::some(e);
        let mut contexto = wa::MessageContextInfo::default();
        contexto.message_secret = Some(vec![7; 32]);
        m.message_context_info = MessageField::some(contexto);
    })
}

/// O motor falso devolve, na ordem, os hashes de "Sim" ([1; 32]) e "Não" ([2; 32]), `vezes`
/// vezes (uma por voto gravado).
fn programar_hashes(ambiente: &Ambiente, vezes: usize) {
    for _ in 0..vezes {
        ambiente
            .motor
            .programar::<[u8; 32]>("hash_opcao_enquete", [1; 32]);
        ambiente
            .motor
            .programar::<[u8; 32]>("hash_opcao_enquete", [2; 32]);
    }
}

fn recibo(origem: OrigemMensagem, id: &str, tipo: TipoRecibo, em: i64) -> EventoMotor {
    EventoMotor::Recibo(Recibo {
        origem,
        ids: vec![id.to_owned()],
        em,
        tipo,
    })
}

fn no_grupo(remetente: &str, de_mim: bool) -> OrigemMensagem {
    OrigemMensagem {
        chat: jid(GRUPO),
        remetente: jid(remetente),
        de_mim,
        grupo: true,
        ..OrigemMensagem::default()
    }
}

fn bytes_do_hexa(hexa: &str) -> Vec<u8> {
    (0..hexa.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hexa[i..i + 2], 16).expect("hexadecimal"))
        .collect()
}

#[tokio::test]
async fn grava_edicao() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("reunião amanhã")))
        .await;
    let mut edicao = msg_grupo(
        "E1",
        MARCOS,
        false,
        110,
        protocolo(
            TipoProtocolo::MESSAGE_EDIT,
            "A1",
            Some(texto("reunião cancelada")),
        ),
    );
    edicao.info.editada = true;

    ambiente.gravar(edicao).await;

    assert_eq!(
        ambiente.linha(
            "SELECT texto, editada, (SELECT count(*) FROM mensagens) FROM mensagens WHERE id = 'A1'"
        ),
        ["reunião cancelada", "1", "1"]
    );
}

#[tokio::test]
async fn grava_revogacao() {
    let mut ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("ops")))
        .await;

    ambiente
        .gravar(msg_grupo(
            "R1",
            MARCOS,
            false,
            110,
            protocolo(TipoProtocolo::REVOKE, "A1", None),
        ))
        .await;

    assert_eq!(
        ambiente.linha("SELECT apagada, texto IS NULL FROM mensagens WHERE id = 'A1'"),
        ["1", "1"]
    );
    ambiente.proximo("mensagem"); // a original
    let Evento::Mensagem(apagada) = &*ambiente.proximo("mensagem") else {
        unreachable!("o evento de nome mensagem é Evento::Mensagem");
    };
    assert!(
        apagada.apagada,
        "deveria publicar a mensagem apagada: {apagada:?}"
    );
}

#[tokio::test]
async fn grava_reacao() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo(
            "A1",
            TELEFONE_PROPRIO,
            true,
            100,
            texto("foto nova"),
        ))
        .await;

    ambiente
        .gravar(msg_grupo(
            "X1",
            MARCOS,
            false,
            105,
            reacao("A1", "r", Some(105_000)),
        ))
        .await;

    assert_eq!(
        ambiente.linha("SELECT mensagem_id, remetente, emoji, em FROM reacoes"),
        ["A1", MARCOS, "r", "105"]
    );
    assert_eq!(
        ambiente.linha("SELECT count(*) FROM mensagens"),
        ["1"],
        "reação não vira mensagem"
    );
}

/// Foto do álbum que a mensagem `album` junta.
fn foto_de_album(album: &str) -> wa::Message {
    com(|m| {
        m.image_message = MessageField::some(wa::message::ImageMessage::default());
        let mut associacao = wa::MessageAssociation::default();
        associacao.association_type = Some(wa::message_association::AssociationType::MEDIA_ALBUM);
        associacao.parent_message_key = MessageField::some(chave(album));
        let mut contexto = wa::MessageContextInfo::default();
        contexto.message_association = MessageField::some(associacao);
        m.message_context_info = MessageField::some(contexto);
    })
}

#[tokio::test]
async fn reacao_ao_album_atualiza_todas_as_fotos_dele() {
    let mut ambiente = Ambiente::novo();
    for id in ["F1", "F2"] {
        ambiente
            .gravar(msg_grupo(id, MARCOS, false, 100, foto_de_album("ALB1")))
            .await;
        ambiente.proximo("mensagem");
    }
    ambiente
        .gravar(msg_grupo(
            "R1",
            MARCOS,
            false,
            110,
            reacao("ALB1", "r", Some(105_000)),
        ))
        .await;
    for id in ["F1", "F2"] {
        let Evento::Mensagem(publicada) = &*ambiente.proximo("mensagem") else {
            unreachable!("o evento de nome mensagem é Evento::Mensagem");
        };
        let emojis: Vec<&str> = publicada.reacoes.iter().map(|r| r.emoji.as_str()).collect();
        assert_eq!((publicada.id.as_str(), emojis), (id, vec!["r"]));
    }
}

#[tokio::test]
async fn bruto_so_para_nao_texto() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("T1", MARCOS, false, 100, texto("oi")))
        .await;
    let imagem = com(|m| {
        let mut i = wa::message::ImageMessage::default();
        i.caption = Some("praia".to_owned());
        m.image_message = MessageField::some(i);
    });
    ambiente
        .gravar(msg_grupo("I1", MARCOS, false, 101, imagem))
        .await;

    assert_eq!(
        ambiente.linha(
            "SELECT group_concat(id || ':' || (bruto IS NOT NULL), ' ') FROM (SELECT * FROM mensagens ORDER BY id)"
        ),
        ["I1:1 T1:0"]
    );
    let hexa = ambiente.linha("SELECT hex(bruto) FROM mensagens WHERE id = 'I1'");
    let bruto = wa::Message::decode_from_slice(&bytes_do_hexa(&hexa[0]))
        .expect("o bruto deveria ser a mensagem serializada");
    assert_eq!(
        bruto
            .image_message
            .as_option()
            .and_then(|i| i.caption.as_deref()),
        Some("praia")
    );
}

#[tokio::test]
async fn minha_mensagem_entra_enviada_e_marca_lida() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("oi")))
        .await;

    ambiente
        .gravar(msg_grupo(
            "A2",
            TELEFONE_PROPRIO,
            true,
            120,
            texto("oi, tudo bem?"),
        ))
        .await;

    assert_eq!(
        ambiente.linha("SELECT estado FROM mensagens WHERE id = 'A2'"),
        ["enviada"]
    );
    assert_eq!(
        ambiente.linha("SELECT lida_ate FROM conversas"),
        ["120"],
        "responder pelo celular marca a conversa como lida"
    );
}

#[tokio::test]
async fn recibo_avanca_estado() {
    let mut ambiente = Ambiente::novo();
    // Um membro além da conta: o recibo dele decide o tique.
    ambiente
        .historico
        .salvar_grupo(&zap_historico::Grupo {
            jid: GRUPO.to_owned(),
            membros: 1,
            ..zap_historico::Grupo::default()
        })
        .expect("grupo");
    ambiente
        .gravar(msg_grupo("A1", TELEFONE_PROPRIO, true, 100, texto("oi")))
        .await;

    ambiente
        .gravador
        .tratar(recibo(
            no_grupo(MARCOS, false),
            "A1",
            TipoRecibo::Entregue,
            130,
        ))
        .await;
    assert_eq!(ambiente.linha("SELECT estado FROM mensagens"), ["entregue"]);
    ambiente
        .gravador
        .tratar(recibo(no_grupo(MARCOS, false), "A1", TipoRecibo::Lida, 130))
        .await;
    assert_eq!(ambiente.linha("SELECT estado FROM mensagens"), ["lida"]);

    assert_eq!(
        *ambiente.proximo("recibo"),
        Evento::Recibo(EventoRecibo {
            conversa: GRUPO.to_owned(),
            ids: vec!["A1".to_owned()],
            estado: "entregue".to_owned(),
        })
    );
}

#[tokio::test]
async fn read_self_avanca_lida() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("um")))
        .await;
    ambiente
        .gravar(msg_grupo("A2", MARCOS, false, 200, texto("dois")))
        .await;

    ambiente
        .gravador
        .tratar(recibo(
            no_grupo(TELEFONE_PROPRIO, true),
            "A1",
            TipoRecibo::LidaPorMim,
            0,
        ))
        .await;

    assert_eq!(
        ambiente.linha("SELECT lida_ate FROM conversas"),
        ["100"],
        "lido em outro aparelho"
    );
}

#[tokio::test]
async fn leitura_no_celular_atualiza_contador() {
    let pelo_lid = OrigemMensagem {
        chat: jid(LIA_LID),
        remetente: jid(TELEFONE_PROPRIO),
        de_mim: true,
        remetente_alt: Some(jid(TELEFONE_PROPRIO)),
        destinatario_alt: Some(jid(LIA_PN)),
        ..OrigemMensagem::default()
    };
    let casos = [
        (
            "grupo com confirmações",
            TipoRecibo::Lida,
            no_grupo(TELEFONE_PROPRIO, true),
            GRUPO,
        ),
        (
            "grupo sem confirmações",
            TipoRecibo::LidaPorMim,
            no_grupo(TELEFONE_PROPRIO, true),
            GRUPO,
        ),
        (
            "áudio ouvido no celular",
            TipoRecibo::Tocada,
            no_grupo(TELEFONE_PROPRIO, true),
            GRUPO,
        ),
        (
            "mídia aberta no celular",
            TipoRecibo::TocadaPorMim,
            no_grupo(TELEFONE_PROPRIO, true),
            GRUPO,
        ),
        (
            "direta pelo LID com endereço próprio alternativo",
            TipoRecibo::Lida,
            pelo_lid,
            LIA_PN,
        ),
    ];
    for (nome, tipo, origem, conversa) in casos {
        let mut ambiente = Ambiente::novo();
        for (id, em) in [("R1", 100), ("R2", 200)] {
            let mensagem = Mensagem {
                conversa: conversa.to_owned(),
                id: id.to_owned(),
                remetente: MARCOS.to_owned(),
                em,
                tipo: "texto".to_owned(),
                texto: "recebida".to_owned(),
                estado: "recebida".to_owned(),
                ..Mensagem::default()
            };
            ambiente.historico.salvar_mensagem(&mensagem).expect(nome);
        }
        ambiente.historico.marcar_nao_lida(conversa).expect(nome);

        ambiente
            .gravador
            .tratar(recibo(origem, "R1", tipo, 0))
            .await;

        let resumo = ambiente.historico.resumo_de(conversa).expect(nome);
        assert_eq!(
            (resumo.nao_lidas, resumo.marcada_nao_lida),
            (1, false),
            "{nome}: só a mensagem posterior deve continuar não lida"
        );
        assert_eq!(
            *ambiente.proximo("conversa"),
            Evento::Conversa(SoJid {
                jid: conversa.to_owned()
            }),
            "{nome}: o contador deve receber a conversa lida"
        );
        let r1 = ambiente
            .historico
            .mensagem_por_id(conversa, "R1")
            .expect(nome);
        assert_eq!(
            r1.estado, "recebida",
            "{nome}: leitura própria não é confirmação de envio"
        );
    }
}

#[tokio::test]
async fn desarquiva_ao_receber_conforme_configuracao() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("um")))
        .await;
    ambiente
        .historico
        .definir_arquivada(GRUPO, true)
        .expect("arquivar");

    ambiente
        .gravar(msg_grupo("A2", MARCOS, false, 110, texto("dois")))
        .await;
    assert_eq!(
        ambiente.linha("SELECT arquivada FROM conversas"),
        ["1"],
        "com 'manter arquivadas' (padrão) continua arquivada"
    );
    ambiente
        .historico
        .definir_meta("desarquivar_ao_receber", "1")
        .expect("meta");
    ambiente
        .gravar(msg_grupo("A3", TELEFONE_PROPRIO, true, 120, texto("minha")))
        .await;
    assert_eq!(
        ambiente.linha("SELECT arquivada FROM conversas"),
        ["1"],
        "mensagem minha não desarquiva"
    );
    ambiente
        .gravar(msg_grupo("A4", MARCOS, false, 130, texto("três")))
        .await;
    assert_eq!(
        ambiente.linha("SELECT arquivada FROM conversas"),
        ["0"],
        "deveria desarquivar"
    );
}

#[tokio::test]
async fn publica_mensagem_e_conversa() {
    let mut ambiente = Ambiente::novo();

    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("oi")))
        .await;

    let Evento::Mensagem(mensagem) = &*ambiente.proximo("mensagem") else {
        unreachable!("o evento de nome mensagem é Evento::Mensagem");
    };
    assert_eq!(
        (
            mensagem.id.as_str(),
            mensagem.texto.as_str(),
            mensagem.conversa.as_str()
        ),
        ("A1", "oi", GRUPO)
    );
    assert_eq!(
        *ambiente.proximo("conversa"),
        Evento::Conversa(SoJid {
            jid: GRUPO.to_owned()
        })
    );
}

#[tokio::test]
async fn presenca_so_publica() {
    let mut ambiente = Ambiente::novo();

    ambiente
        .gravador
        .tratar(EventoMotor::PresencaConversa(PresencaConversa {
            origem: no_grupo(MARCOS, false),
            estado: EstadoConversa::GravandoAudio,
        }))
        .await;
    assert_eq!(
        *ambiente.proximo("presenca"),
        Evento::Presenca(EventoPresenca {
            jid: GRUPO.to_owned(),
            autor: MARCOS.to_owned(),
            estado: "gravando".to_owned(),
            visto: 0,
        })
    );
    ambiente
        .gravador
        .tratar(EventoMotor::PresencaContato(PresencaContato {
            jid: jid(MARCOS),
            online: false,
            visto_em: Some(99),
        }))
        .await;
    assert_eq!(
        *ambiente.proximo("presenca"),
        Evento::Presenca(EventoPresenca {
            jid: MARCOS.to_owned(),
            autor: String::new(),
            estado: "offline".to_owned(),
            visto: 99,
        })
    );
}

#[tokio::test]
async fn edicao_e_revogacao_so_do_autor() {
    let ambiente = Ambiente::novo();
    let intruso = "5511000000000@s.whatsapp.net";
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("original")))
        .await;

    ambiente
        .gravar(msg_grupo(
            "E1",
            intruso,
            false,
            110,
            protocolo(TipoProtocolo::MESSAGE_EDIT, "A1", Some(texto("adulterada"))),
        ))
        .await;
    ambiente
        .gravar(msg_grupo(
            "R1",
            intruso,
            false,
            111,
            protocolo(TipoProtocolo::REVOKE, "A1", None),
        ))
        .await;
    assert_eq!(
        ambiente.linha("SELECT texto, editada, apagada FROM mensagens WHERE id = 'A1'"),
        ["original", "0", "0"],
        "outro participante não pode editar nem apagar"
    );

    // Minha mensagem editada pelo celular: o remetente pode vir como LID e o original como
    // telefone.
    ambiente
        .gravar(msg_grupo("M1", TELEFONE_PROPRIO, true, 120, texto("minha")))
        .await;
    ambiente
        .gravar(msg_grupo(
            "E2",
            "999@lid",
            true,
            130,
            protocolo(
                TipoProtocolo::MESSAGE_EDIT,
                "M1",
                Some(texto("minha, corrigida")),
            ),
        ))
        .await;
    assert_eq!(
        ambiente.linha("SELECT texto FROM mensagens WHERE id = 'M1'"),
        ["minha, corrigida"],
        "edição minha deve valer"
    );
}

#[tokio::test]
async fn minha_reacao_gravada_com_meu_telefone() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("oi")))
        .await;

    ambiente
        .gravar(msg_grupo(
            "X1",
            "999@lid",
            true,
            105,
            reacao("A1", "r", None),
        ))
        .await;

    assert_eq!(
        ambiente.linha("SELECT remetente FROM reacoes"),
        [TELEFONE_PROPRIO],
        "reação minha pelo celular (LID) deve ficar com o meu telefone"
    );
}

#[tokio::test]
async fn voto_em_enquete_gravado_pelo_nome_da_opcao() {
    let mut ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("E1", MARCOS, false, 100, enquete("Pizza?")))
        .await;
    programar_hashes(&ambiente, 1);
    ambiente
        .motor
        .programar::<Result<Vec<Vec<u8>>, ErroMotor>>("decifrar_voto", Ok(vec![vec![2; 32]]));
    let voto = com(|m| {
        let mut v = wa::message::PollUpdateMessage::default();
        v.poll_creation_message_key = MessageField::some(chave("E1"));
        m.poll_update_message = MessageField::some(v);
    });

    ambiente
        .gravar(msg_grupo("V1", MARCOS, false, 110, voto))
        .await;

    assert_eq!(
        ambiente.linha("SELECT votante, opcoes FROM votos"),
        [MARCOS, r#"["Não"]"#]
    );
    assert_eq!(
        ambiente.linha("SELECT count(*) FROM mensagens"),
        ["1"],
        "voto não vira mensagem"
    );
    let decifrar = ambiente
        .chamadas_ao_motor()
        .into_iter()
        .find(|c| c.metodo == "decifrar_voto")
        .expect("o voto passa pelo motor");
    assert!(
        decifrar.detalhe.contains(&format!("{:?}", vec![7_u8; 32])),
        "o segredo da enquete gravada vai para o motor: {decifrar:?}"
    );
    ambiente.proximo("mensagem"); // a enquete
    let Evento::Mensagem(publicada) = &*ambiente.proximo("mensagem") else {
        unreachable!("o evento de nome mensagem é Evento::Mensagem");
    };
    assert_eq!(
        (publicada.id.as_str(), publicada.votos.len()),
        ("E1", 1),
        "publica a enquete com o voto"
    );
}

/// O voto com hash que não é de nenhuma opção não vira retirada, e os lembretes param até os
/// votos voltarem a ser confiáveis.
#[tokio::test]
async fn lembrete_recusa_hash_desconhecido() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravador
        .tratar(EventoMotor::SincronizacaoOfflineConcluida { quantidade: 0 })
        .await;
    ambiente
        .gravar(msg_grupo("P", MARCOS, false, 100, enquete("Pizza?")))
        .await;
    programar_hashes(&ambiente, 1);
    ambiente
        .motor
        .programar::<Result<Vec<Vec<u8>>, ErroMotor>>("decifrar_voto", Ok(vec![vec![9; 32]]));
    let voto = com(|m| {
        let mut v = wa::message::PollUpdateMessage::default();
        v.poll_creation_message_key = MessageField::some(chave("P"));
        m.poll_update_message = MessageField::some(v);
    });

    ambiente
        .gravar(msg_grupo("V1", "2@lid", false, 110, voto))
        .await;
    let pronto = ambiente.gravador.sincronizado().await;

    assert_eq!(
        ambiente.linha("SELECT count(*) FROM votos"),
        ["0"],
        "hash desconhecido virou retirada"
    );
    assert_eq!(
        pronto.map_err(|e| e.to_string()),
        Err("votos não confiáveis: hash de voto desconhecido: P".to_owned()),
        "não fechou depois de perder voto"
    );
}

#[tokio::test]
async fn votos_que_vem_no_historico() {
    let ambiente = Ambiente::novo();
    programar_hashes(&ambiente, 2);
    let voto = |participante: Option<&str>, de_mim: bool, hash: u8, em_ms: i64| {
        let mut chave = wa::MessageKey::default();
        chave.participant = participante.map(str::to_owned);
        chave.from_me = Some(de_mim);
        let mut escolha = wa::message::PollVoteMessage::default();
        escolha.selected_options = vec![vec![hash; 32]];
        let mut voto = wa::PollUpdate::default();
        voto.poll_update_message_key = MessageField::some(chave);
        voto.vote = MessageField::some(escolha);
        voto.sender_timestamp_ms = Some(em_ms);
        voto
    };
    let lote = LoteHistorico {
        tipo: wa::history_sync::HistorySyncType::RECENT,
        id_pedido: None,
        conversas: vec![ConversaHistorico {
            jid: jid(GRUPO),
            nome: None,
            nome_exibicao: None,
            nao_lidas: None,
            mensagens: vec![MensagemHistorico {
                mensagem: msg_grupo("E1", MARCOS, false, 100, enquete("x")),
                estrelada: false,
                votos: vec![
                    voto(Some(MARCOS), false, 2, 110_000),
                    voto(None, true, 1, 120_000),
                ],
            }],
        }],
        nomes: Vec::new(),
        pares_lid: Vec::new(),
    };

    ambiente
        .gravador
        .tratar(EventoMotor::Historico(Box::new(lote)))
        .await;

    assert_eq!(
        ambiente.linha(
            "SELECT group_concat(votante || '=' || opcoes, ' ') FROM (SELECT * FROM votos ORDER BY em)"
        ),
        [format!(r#"{MARCOS}=["Não"] {TELEFONE_PROPRIO}=["Sim"]"#)]
    );
}

#[tokio::test]
async fn reentrega_nao_publica_de_novo() {
    let mut ambiente = Ambiente::novo();
    let mensagem = msg_grupo("A1", MARCOS, false, 100, texto("oi"));
    ambiente.gravar(mensagem.clone()).await;
    assert!(ambiente.publicados().contains(&"mensagem"));

    ambiente
        .gravador
        .tratar(EventoMotor::Mensagens(Arc::from([mensagem])))
        .await;

    assert_eq!(
        ambiente.publicados(),
        Vec::<&str>::new(),
        "mensagem já gravada não é publicada de novo"
    );
    assert_eq!(ambiente.linha("SELECT count(*) FROM mensagens"), ["1"]);
}

/// Gatilho que recusa a gravação da mensagem "X".
const FALHA_NA_MENSAGEM_X: &str =
    "CREATE TRIGGER falha BEFORE INSERT ON mensagens WHEN NEW.id = 'X'
	BEGIN SELECT RAISE(ABORT, 'falha injetada'); END";

#[tokio::test]
async fn lote_com_falha_desfaz_tudo_e_nao_publica() {
    let mut ambiente = Ambiente::novo();
    ambiente.executar_sql(FALHA_NA_MENSAGEM_X);

    let resultado = ambiente
        .gravador
        .gravar_lote(&[
            msg_grupo("A1", MARCOS, false, 100, texto("um")),
            msg_grupo("X", MARCOS, false, 110, texto("dois")),
        ])
        .await;

    assert!(resultado.is_err(), "a falha volta para o motor não dar ACK");
    assert_eq!(ambiente.linha("SELECT count(*) FROM mensagens"), ["0"]);
    assert_eq!(ambiente.publicados(), Vec::<&str>::new(), "nada publicado");
}

/// A regra de mensagem nova roda na transação do lote: se ela falha, a mensagem não fica
/// gravada sem a regra, e a reentrega aplica as duas.
#[tokio::test]
async fn falha_na_regra_de_mensagem_nova_desfaz_o_lote() {
    let mut ambiente = Ambiente::novo();
    ambiente
        .historico
        .definir_meta("desarquivar_ao_receber", "1")
        .expect("meta");
    ambiente
        .historico
        .definir_arquivada(GRUPO, true)
        .expect("arquivar");
    ambiente.executar_sql(
        "CREATE TRIGGER falha BEFORE UPDATE OF arquivada ON conversas
		BEGIN SELECT RAISE(ABORT, 'falha injetada'); END",
    );

    let resultado = ambiente
        .gravador
        .gravar_lote(&[msg_grupo("A1", MARCOS, false, 100, texto("um"))])
        .await;

    assert!(resultado.is_err(), "a falha da regra volta para o motor");
    assert_eq!(ambiente.linha("SELECT count(*) FROM mensagens"), ["0"]);
    assert_eq!(ambiente.publicados(), Vec::<&str>::new());
}

/// Erro de dado (não transitório) numa atualização vai para o log: as outras são aplicadas e o
/// lote é confirmado, para o ACK não ficar preso para sempre.
#[tokio::test]
async fn erro_de_dado_numa_atualizacao_nao_impede_as_outras() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("um")))
        .await;
    ambiente
        .gravar(msg_grupo("A2", MARCOS, false, 110, texto("dois")))
        .await;
    ambiente.executar_sql(
        "CREATE TRIGGER falha BEFORE UPDATE OF texto ON mensagens WHEN OLD.id = 'A1'
		BEGIN SELECT RAISE(ABORT, 'falha injetada'); END",
    );
    let editar = |id: &str, alvo: &str, novo: &str| {
        msg_grupo(
            id,
            MARCOS,
            false,
            120,
            protocolo(TipoProtocolo::MESSAGE_EDIT, alvo, Some(texto(novo))),
        )
    };

    let resultado = ambiente
        .gravador
        .gravar_lote(&[
            editar("E1", "A1", "um editado"),
            editar("E2", "A2", "dois editado"),
        ])
        .await;

    assert!(resultado.is_ok(), "{resultado:?}");
    assert_eq!(
        ambiente.linha(
            "SELECT group_concat(texto, '|') FROM (SELECT texto FROM mensagens ORDER BY id)"
        ),
        ["um|dois editado"]
    );
}
