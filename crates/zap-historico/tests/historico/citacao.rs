//! Citação de reserva tirada do próprio evento, pela API pública; os outros casos são de
//! unidade, em `src/citacao.rs`, porque exercitam funções internas.

use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;
use waproto::whatsapp::message::ExtendedTextMessage;

use zap_historico::Mensagem;

use crate::apoio::{abrir_teste, salvar};

fn texto(conversa: &str, id: &str, texto: &str) -> Mensagem {
    Mensagem {
        conversa: conversa.to_owned(),
        id: id.to_owned(),
        tipo: "texto".to_owned(),
        texto: texto.to_owned(),
        ..Mensagem::default()
    }
}

#[test]
fn citacao_fallback_seguro() {
    let b = abrir_teste();
    let mut citada = wa::Message::default();
    citada.conversation = Some("trecho no payload".to_owned());
    let mut contexto = wa::ContextInfo::default();
    contexto.stanza_id = Some("Q".to_owned());
    contexto.participant = Some("autor@s.whatsapp.net".to_owned());
    contexto.quoted_message = MessageField::some(citada);
    let mut estendida = ExtendedTextMessage::default();
    estendida.text = Some("explique".to_owned());
    estendida.context_info = MessageField::some(contexto);
    let mut bruta = wa::Message::default();
    bruta.extended_text_message = MessageField::some(estendida);
    let m = Mensagem {
        cita_id: "Q".to_owned(),
        bruto: bruta.encode_to_vec(),
        ..texto("a@s.whatsapp.net", "M", "explique")
    };
    salvar(&b.db, &m);
    // Um ID igual em outra conversa nunca deve substituir o resumo do evento atual.
    salvar(&b.db, &texto("b@s.whatsapp.net", "Q", "SEGREDO"));
    let m =
        b.db.mensagem_por_id("a@s.whatsapp.net", "M")
            .expect("mensagem");
    let cita = m.cita.expect("fallback");
    assert!(
        cita.texto.contains("trecho no payload"),
        "fallback: {cita:?}"
    );
    assert!(cita.texto.contains("não verificado"), "fallback: {cita:?}");
    assert!(!cita.texto.contains("SEGREDO"), "fallback: {cita:?}");
    salvar(&b.db, &texto("a@s.whatsapp.net", "Q", "original local"));
    let m =
        b.db.mensagem_por_id("a@s.whatsapp.net", "M")
            .expect("mensagem");
    assert_eq!(
        m.cita.expect("local").texto,
        "original local",
        "local deve vencer"
    );
    b.db.apagar_mensagem("a@s.whatsapp.net", "Q")
        .expect("apagar");
    let m =
        b.db.mensagem_por_id("a@s.whatsapp.net", "M")
            .expect("mensagem");
    assert!(
        !m.cita
            .is_some_and(|c| c.texto.contains("trecho no payload")),
        "ressuscitou apagada"
    );
}
